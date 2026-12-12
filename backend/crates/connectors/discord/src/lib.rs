//! Discord as a notification provider, through a channel webhook.
//!
//! The webhook URL is the credential: whoever has it can post to the channel. It is stored as a
//! secret, only Discord's own hosts match its pattern, and it never appears in an error, which
//! carries fixed text only. A message cannot mention anyone: `allowed_mentions` is empty, so
//! `@everyone` or a role id in a device name or an alert text pings nobody.

use std::net::IpAddr;
use std::time::Duration;

use connector_sdk::{
    ConnectCtx, Connector, ConnectorError, ErrorClass, Health, Manifest, ManifestError, OpCtx,
    Session, async_trait,
};
use net_guard::{EgressError, Guard, GuardedClient, Method, Reach};
use serde_json::{Value, json};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE: usize = 64 * 1024;
const OFFICIAL_HOST: &str = "https://discord.com";

#[derive(Debug)]
pub struct DiscordConnector {
    manifest: Manifest,
    host: String,
    allowed: Vec<IpAddr>,
}

impl DiscordConnector {
    pub fn new() -> Result<Self, ManifestError> {
        Ok(Self {
            manifest: Manifest::parse(include_str!("../manifest.json"))?,
            host: OFFICIAL_HOST.to_string(),
            allowed: Vec::new(),
        })
    }

    /// Sends what would go to Discord to another server, which the operator chose and a tenant
    /// cannot. The webhook's path is kept; its host is replaced. For tests.
    pub fn at(
        mut self,
        host: impl Into<String>,
        allowed: impl IntoIterator<Item = IpAddr>,
    ) -> Self {
        self.host = host.into().trim_end_matches('/').to_string();
        self.allowed.extend(allowed);
        self
    }
}

#[async_trait]
impl Connector for DiscordConnector {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    async fn connect(
        &self,
        ctx: ConnectCtx,
        config: Value,
    ) -> Result<Box<dyn Session>, ConnectorError> {
        let full = ctx
            .secrets
            .get("webhook_url")
            .map(|s| s.expose().to_string())
            .ok_or_else(|| ConnectorError::new(ErrorClass::Authentication, "no webhook URL"))?;
        // `https://host/api/...`: keep the part from `/api`, which the pattern guarantees.
        let path = full.find("/api").map(|at| &full[at..]).ok_or_else(|| {
            ConnectorError::new(ErrorClass::Schema, "the webhook URL is not valid")
        })?;
        let guard = Guard::new(Reach::Public).allowing(self.allowed.iter().copied());
        let client = GuardedClient::new(guard, CONNECT_TIMEOUT).map_err(|_| {
            ConnectorError::new(ErrorClass::Internal, "the HTTP client could not be built")
        })?;
        Ok(Box::new(DiscordSession {
            client,
            url: format!("{}{path}", self.host),
            username: config["username"].as_str().map(str::to_string),
        }))
    }
}

struct DiscordSession {
    client: GuardedClient,
    /// The webhook's address. It holds the credential.
    url: String,
    username: Option<String>,
}

fn egress(error: EgressError) -> ConnectorError {
    let (class, message) = match error {
        EgressError::BadUrl | EgressError::BadRequest => {
            (ErrorClass::Schema, "the request cannot be built")
        }
        EgressError::Blocked => (ErrorClass::Network, "the address is not allowed"),
        EgressError::Dns => (ErrorClass::Dns, "the host name could not be resolved"),
        EgressError::Tls => (ErrorClass::Tls, "the secure connection failed"),
        EgressError::Timeout => (ErrorClass::Timeout, "Discord did not answer in time"),
        EgressError::Network => (ErrorClass::Network, "the connection to Discord failed"),
        EgressError::TooLarge => (ErrorClass::Protocol, "the answer is too large"),
    };
    let failure = ConnectorError::new(class, message);
    if error == EgressError::Blocked {
        failure.retryable(false)
    } else {
        failure
    }
}

/// What a status means. The body is not read: Discord's text can quote the
/// request.
fn refused(status: u16) -> ConnectorError {
    let (class, message, retryable) = match status {
        // A deleted webhook is answered 404: its credential is no longer any good.
        401 | 404 => (
            ErrorClass::Authentication,
            "Discord does not accept this webhook",
            false,
        ),
        403 => (
            ErrorClass::Authorization,
            "the webhook may not post to this channel",
            false,
        ),
        400 => (ErrorClass::Protocol, "Discord refused the message", false),
        429 => (ErrorClass::RateLimited, "Discord asked to slow down", true),
        500..=599 => (ErrorClass::Protocol, "Discord reported a failure", true),
        _ => (
            ErrorClass::Protocol,
            "Discord answered something unexpected",
            false,
        ),
    };
    ConnectorError::new(class, message)
        .retryable(retryable)
        .with_status(status)
}

#[async_trait]
impl Session for DiscordSession {
    /// Reading the webhook proves the URL still works and posts nothing.
    async fn health(&self, _ctx: &OpCtx) -> Health {
        let result = async {
            let reply = self
                .client
                .request(Method::GET, &self.url)
                .map_err(egress)?
                .header("accept", "application/json")
                .send(MAX_RESPONSE)
                .await
                .map_err(egress)?;
            if reply.status == 200 {
                Ok(())
            } else {
                Err(refused(reply.status))
            }
        };
        match result.await {
            Ok(()) => Health::Healthy,
            Err(error) => Health::Unhealthy(error),
        }
    }

    async fn execute(&self, _ctx: &OpCtx, op: &str, input: Value) -> Result<Value, ConnectorError> {
        if op != "send_message" {
            return Err(ConnectorError::new(
                ErrorClass::UnsupportedOperation,
                "the connector has no such operation",
            ));
        }
        let mut body = json!({
            "content": input["text"],
            // Nothing in the text may ping a person, a role or the channel.
            "allowed_mentions": { "parse": [] },
        });
        if let Some(name) = &self.username {
            body["username"] = json!(name);
        }
        // `wait` makes Discord answer with the message, so a send that did not happen is not
        // taken for one that did.
        let url = format!("{}?wait=true", self.url);
        let reply = self
            .client
            .request(Method::POST, &url)
            .map_err(egress)?
            .header("accept", "application/json")
            .json(&body)
            .send(MAX_RESPONSE)
            .await
            .map_err(egress)?;
        if reply.status != 200 {
            return Err(refused(reply.status));
        }
        let answer: Value = serde_json::from_slice(&reply.body).map_err(|_| {
            ConnectorError::new(ErrorClass::Protocol, "the answer is not valid JSON")
                .with_status(reply.status)
        })?;
        let id = answer["id"].as_str().ok_or_else(|| {
            ConnectorError::new(ErrorClass::Protocol, "the answer has no message id")
        })?;
        Ok(json!({ "message_id": id }))
    }
}
