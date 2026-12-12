//! The one HTTP client for addresses that users configure.
//!
//! Addresses are checked where they are used: a literal in the URL before the request, and a
//! name's answers inside the resolver the connection dials from, so a second DNS answer cannot
//! slip past. Redirects are returned, never followed, and no proxy is used.

use std::error::Error as StdError;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

pub use reqwest::Method;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
pub use reqwest::header::HeaderMap;
use url::{Host, Url};

use crate::address::Guard;

/// Why an outbound request failed. No variant carries the URL or anything the server sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EgressError {
    #[error("the address is not a usable http or https URL")]
    BadUrl,
    #[error("the request cannot be built")]
    BadRequest,
    #[error("the address is not allowed")]
    Blocked,
    #[error("the host name could not be resolved")]
    Dns,
    #[error("the secure connection failed")]
    Tls,
    #[error("the server did not answer in time")]
    Timeout,
    #[error("the connection failed")]
    Network,
    #[error("the response is too large")]
    TooLarge,
}

struct GuardedResolver(Arc<Guard>);

impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let guard = self.0.clone();
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0))
                .await
                .map_err(|_| Box::new(EgressError::Dns) as Box<dyn StdError + Send + Sync>)?;
            let allowed: Vec<SocketAddr> = found.filter(|a| guard.permits(a.ip())).collect();
            if allowed.is_empty() {
                return Err(Box::new(EgressError::Blocked) as Box<dyn StdError + Send + Sync>);
            }
            Ok(Box::new(allowed.into_iter()) as Addrs)
        })
    }
}

#[derive(Debug, Clone)]
pub struct GuardedClient {
    client: reqwest::Client,
    guard: Arc<Guard>,
}

impl GuardedClient {
    pub fn new(guard: Guard, connect_timeout: Duration) -> Result<Self, EgressError> {
        let guard = Arc::new(guard);
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .dns_resolver(Arc::new(GuardedResolver(guard.clone())))
            .connect_timeout(connect_timeout)
            .build()
            .map_err(|_| EgressError::Tls)?;
        Ok(Self { client, guard })
    }

    /// Checks a URL without sending anything. A name is checked again when it is dialled.
    pub fn check_url(&self, url: &str) -> Result<Url, EgressError> {
        let url = Url::parse(url).map_err(|_| EgressError::BadUrl)?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(EgressError::BadUrl);
        }
        // Credentials belong in the secrets of a connection, not in its address.
        if !url.username().is_empty() || url.password().is_some() {
            return Err(EgressError::BadUrl);
        }
        let literal = match url.host() {
            Some(Host::Ipv4(ip)) => Some(ip.into()),
            Some(Host::Ipv6(ip)) => Some(ip.into()),
            Some(Host::Domain(_)) => None,
            None => return Err(EgressError::BadUrl),
        };
        if literal.is_some_and(|ip| !self.guard.permits(ip)) {
            return Err(EgressError::Blocked);
        }
        Ok(url)
    }

    pub fn request(&self, method: Method, url: &str) -> Result<Call, EgressError> {
        let url = self.check_url(url)?;
        Ok(Call {
            builder: self.client.request(method, url),
            content_type: None,
            body: None,
        })
    }
}

/// A request to an address that has passed the guard.
pub struct Call {
    builder: reqwest::RequestBuilder,
    content_type: Option<String>,
    body: Option<String>,
}

/// Shows nothing: the address and the headers can both carry credentials.
impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Call { .. }")
    }
}

#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Call {
    /// Adds a header. `content-type` is held once: the last one set wins.
    pub fn header(mut self, name: &str, value: &str) -> Self {
        if name.eq_ignore_ascii_case("content-type") {
            self.content_type = Some(value.to_string());
        } else {
            self.builder = self.builder.header(name, value);
        }
        self
    }

    pub fn bearer(mut self, token: &str) -> Self {
        self.builder = self.builder.bearer_auth(token);
        self
    }

    pub fn basic(mut self, user: &str, password: &str) -> Self {
        self.builder = self.builder.basic_auth(user, Some(password));
        self
    }

    /// Sends `body` as JSON, as `application/json` unless another content type is set.
    pub fn json(mut self, body: &serde_json::Value) -> Self {
        self.body = Some(body.to_string());
        self
    }

    /// Sends the request and reads at most `max_body` bytes of the answer. The caller bounds
    /// the total time.
    pub async fn send(self, max_body: usize) -> Result<Reply, EgressError> {
        let mut builder = self.builder;
        let content_type = self
            .content_type
            .or_else(|| self.body.as_ref().map(|_| "application/json".to_string()));
        if let Some(value) = content_type {
            builder = builder.header("content-type", value);
        }
        if let Some(body) = self.body {
            builder = builder.body(body);
        }
        let mut response = builder.send().await.map_err(|e| classify(&e))?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| classify(&e))? {
            if body.len() + chunk.len() > max_body {
                return Err(EgressError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Reply {
            status,
            headers,
            body,
        })
    }
}

fn classify(error: &reqwest::Error) -> EgressError {
    if error.is_builder() {
        return EgressError::BadRequest;
    }
    let mut cause: Option<&(dyn StdError + 'static)> = Some(error);
    while let Some(current) = cause {
        if let Some(known) = current.downcast_ref::<EgressError>() {
            return *known;
        }
        if current.is::<rustls::Error>() {
            return EgressError::Tls;
        }
        // `io::Error::source` skips the error it wraps, so step into it by hand.
        cause = match current
            .downcast_ref::<std::io::Error>()
            .and_then(|e| e.get_ref())
        {
            Some(inner) => Some(inner),
            None => current.source(),
        };
    }
    if error.is_timeout() {
        EgressError::Timeout
    } else {
        EgressError::Network
    }
}
