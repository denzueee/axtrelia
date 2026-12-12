//! One configured REST target.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use connector_sdk::{ConnectorError, ErrorClass, Health, OpCtx, Secrets, Session, async_trait};
use net_guard::{Call, EgressError, GuardedClient, Method, Reply};
use serde_json::{Value, json};
use url::Url;

use crate::config::path_is_safe;

/// The largest answer read from a target.
const MAX_RESPONSE: usize = 1024 * 1024;
/// Shorter secrets are not blanked out of answers: they would match ordinary text.
const MIN_REDACTED: usize = 6;

enum Auth {
    None,
    Bearer(String),
    Basic(String, String),
    ApiKey(String, String),
}

pub(crate) struct RestSession {
    client: GuardedClient,
    base: Url,
    health_path: String,
    headers: Vec<(String, String)>,
    auth: Auth,
    /// Texts an answer must not repeat.
    hidden: Vec<String>,
}

impl RestSession {
    pub(crate) fn new(client: GuardedClient, base: Url, config: &Value, secrets: &Secrets) -> Self {
        let secret = |name: &str| {
            secrets
                .get(name)
                .map(|s| s.expose().to_string())
                .unwrap_or_default()
        };
        let auth = match config["auth_type"].as_str().unwrap_or("none") {
            "bearer" => Auth::Bearer(secret("token")),
            "basic" => Auth::Basic(secret("username"), secret("password")),
            "api_key" => Auth::ApiKey(
                config["api_key_header"].as_str().unwrap_or_default().into(),
                secret("api_key"),
            ),
            _ => Auth::None,
        };
        let mut hidden = vec![secret("token"), secret("password"), secret("api_key")];
        if let Auth::Basic(user, password) = &auth {
            hidden.push(STANDARD.encode(format!("{user}:{password}")));
        }
        hidden.retain(|text| text.len() >= MIN_REDACTED);
        let headers = config["headers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect();
        Self {
            client,
            base,
            health_path: config["health_path"].as_str().unwrap_or("/").into(),
            headers,
            auth,
            hidden,
        }
    }

    /// The path appended to the base URL, never leaving it.
    fn target(&self, path: &str, query: Option<&Value>) -> Result<Url, ConnectorError> {
        let refused = || ConnectorError::new(ErrorClass::Schema, "the path is not allowed");
        if !path_is_safe(path) {
            return Err(refused());
        }
        let base_path = self.base.path().trim_end_matches('/');
        let joined = format!("{}{path}", self.base.as_str().trim_end_matches('/'));
        let mut url = Url::parse(&joined).map_err(|_| refused())?;
        // Checked again on the parsed result: it must still be below the base.
        let inside = url.origin() == self.base.origin()
            && url
                .path()
                .strip_prefix(base_path)
                .is_some_and(|rest| rest.starts_with('/'));
        if !inside {
            return Err(refused());
        }
        if let Some(query) = query.and_then(Value::as_object).filter(|q| !q.is_empty()) {
            url.query_pairs_mut().extend_pairs(
                query
                    .iter()
                    .filter_map(|(k, v)| Some((k.as_str(), v.as_str()?))),
            );
        }
        Ok(url)
    }

    fn call(&self, method: Method, url: &Url) -> Result<Call, ConnectorError> {
        let mut call = self
            .client
            .request(method, url.as_str())
            .map_err(egress_error)?;
        let chosen_accept = self
            .headers
            .iter()
            .map(|(name, _)| name)
            .chain(match &self.auth {
                Auth::ApiKey(name, _) => Some(name),
                _ => None,
            })
            .any(|name| name.eq_ignore_ascii_case("accept"));
        if !chosen_accept {
            call = call.header("accept", "application/json");
        }
        for (name, value) in &self.headers {
            call = call.header(name, value);
        }
        Ok(match &self.auth {
            Auth::None => call,
            Auth::Bearer(token) => call.bearer(token),
            Auth::Basic(user, password) => call.basic(user, password),
            Auth::ApiKey(header, key) => call.header(header, key),
        })
    }

    fn redact(&self, value: &mut Value) {
        match value {
            Value::String(text) => {
                for secret in &self.hidden {
                    if text.contains(secret.as_str()) {
                        *text = text.replace(secret.as_str(), "***");
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| self.redact(item)),
            Value::Object(map) => {
                let entries = std::mem::take(map);
                for (key, mut item) in entries {
                    let mut key = Value::String(key);
                    self.redact(&mut key);
                    self.redact(&mut item);
                    map.insert(key.as_str().unwrap_or_default().to_string(), item);
                }
            }
            _ => {}
        }
    }

    fn output(&self, reply: Reply) -> Result<Value, ConnectorError> {
        let is_json = reply
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .is_some_and(|kind| {
                let kind = kind.trim().to_ascii_lowercase();
                kind == "application/json" || kind.ends_with("+json")
            });
        let mut body = if reply.body.is_empty() {
            Value::Null
        } else if is_json {
            serde_json::from_slice(&reply.body).map_err(|_| {
                ConnectorError::new(ErrorClass::Protocol, "the answer is not valid JSON")
                    .with_status(reply.status)
            })?
        } else {
            Value::String(String::from_utf8_lossy(&reply.body).into_owned())
        };
        self.redact(&mut body);
        Ok(json!({ "status": reply.status, "body": body }))
    }

    async fn run(&self, call: Call) -> Result<Value, ConnectorError> {
        let reply = call.send(MAX_RESPONSE).await.map_err(egress_error)?;
        match status_error(reply.status) {
            Some(error) => Err(error),
            None => self.output(reply),
        }
    }
}

fn egress_error(error: EgressError) -> ConnectorError {
    let (class, message) = match error {
        EgressError::BadUrl | EgressError::BadRequest => {
            (ErrorClass::Schema, "the request cannot be built")
        }
        EgressError::Blocked => (ErrorClass::Network, "the address is not allowed"),
        EgressError::Dns => (ErrorClass::Dns, "the host name could not be resolved"),
        EgressError::Tls => (ErrorClass::Tls, "the secure connection failed"),
        EgressError::Timeout => (ErrorClass::Timeout, "the server did not answer in time"),
        EgressError::Network => (ErrorClass::Network, "the connection failed"),
        EgressError::TooLarge => (ErrorClass::Protocol, "the response is too large"),
    };
    let failure = ConnectorError::new(class, message);
    // Policy does not change by trying again.
    if error == EgressError::Blocked {
        failure.retryable(false)
    } else {
        failure
    }
}

fn status_error(status: u16) -> Option<ConnectorError> {
    let (class, message, retryable) = match status {
        200..=299 => return None,
        300..=399 => (ErrorClass::Protocol, "redirects are not followed", false),
        401 => (
            ErrorClass::Authentication,
            "the server refused the credentials",
            false,
        ),
        403 => (ErrorClass::Authorization, "the server denied access", false),
        408 | 504 => (
            ErrorClass::Timeout,
            "the server did not answer in time",
            true,
        ),
        429 => (
            ErrorClass::RateLimited,
            "the server asked to slow down",
            true,
        ),
        500..=599 => (ErrorClass::Protocol, "the server reported a failure", true),
        _ => (
            ErrorClass::Protocol,
            "the server refused the request",
            false,
        ),
    };
    Some(
        ConnectorError::new(class, message)
            .retryable(retryable)
            .with_status(status),
    )
}

#[async_trait]
impl Session for RestSession {
    async fn health(&self, _ctx: &OpCtx) -> Health {
        let result = async {
            let url = self.target(&self.health_path, None)?;
            self.run(self.call(Method::GET, &url)?).await
        };
        match result.await {
            Ok(_) => Health::Healthy,
            Err(error) => Health::Unhealthy(error),
        }
    }

    async fn execute(&self, _ctx: &OpCtx, op: &str, input: Value) -> Result<Value, ConnectorError> {
        let method = match op {
            "get" => Method::GET,
            "send" => match input["method"].as_str() {
                Some("POST") => Method::POST,
                Some("PUT") => Method::PUT,
                Some("PATCH") => Method::PATCH,
                Some("DELETE") => Method::DELETE,
                _ => {
                    return Err(ConnectorError::new(
                        ErrorClass::Schema,
                        "the method is not allowed",
                    ));
                }
            },
            _ => {
                return Err(ConnectorError::new(
                    ErrorClass::UnsupportedOperation,
                    "the connector has no such operation",
                ));
            }
        };
        let url = self.target(
            input["path"].as_str().unwrap_or_default(),
            input.get("query"),
        )?;
        let key = input["idempotency_key"].as_str();
        // Sending a POST or PATCH again may do the thing twice, unless the target can tell.
        let repeatable = key.is_some() || !matches!(method, Method::POST | Method::PATCH);
        let mut call = self.call(method, &url)?;
        if let Some(key) = key {
            call = call.header("idempotency-key", key);
        }
        if let Some(body) = input.get("body") {
            call = call.json(body);
        }
        self.run(call).await.map_err(|error| {
            let retryable = error.retryable && repeatable;
            error.retryable(retryable)
        })
    }
}
