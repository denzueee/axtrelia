//! Telegram as a notification provider: one bot token, one chat, plain text.
//!
//! The text goes out without a `parse_mode`, so nothing in it can be read as markup and a
//! message built from device values cannot break or hijack its own formatting. The bot token
//! is part of the Bot API's address; it is never put in an error, which carries fixed text only.

use std::net::IpAddr;
use std::time::Duration;

use connector_sdk::{
    ConnectCtx, Connector, ConnectorError, ErrorClass, Health, Manifest, ManifestError, OpCtx,
    Session, async_trait,
};
use net_guard::{EgressError, Guard, GuardedClient, Method, Reach};
use serde_json::{Value, json};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// A Bot API answer is a few hundred bytes.
const MAX_RESPONSE: usize = 64 * 1024;
const OFFICIAL_API: &str = "https://api.telegram.org";

#[derive(Debug)]
pub struct TelegramConnector {
    manifest: Manifest,
    api: String,
    allowed: Vec<IpAddr>,
}

impl TelegramConnector {
    pub fn new() -> Result<Self, ManifestError> {
        Ok(Self {
            manifest: Manifest::parse(include_str!("../manifest.json"))?,
            api: OFFICIAL_API.to_string(),
            allowed: Vec::new(),
        })
    }

    /// Points the connector at another Bot API server, which the operator chose and a tenant
    /// cannot: this is for tests, and for a self-hosted Bot API server on a private address.
    pub fn at(mut self, api: impl Into<String>, allowed: impl IntoIterator<Item = IpAddr>) -> Self {
        self.api = api.into().trim_end_matches('/').to_string();
        self.allowed.extend(allowed);
        self
    }
}

#[async_trait]
impl Connector for TelegramConnector {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    async fn connect(
        &self,
        ctx: ConnectCtx,
        config: Value,
    ) -> Result<Box<dyn Session>, ConnectorError> {
        let token = ctx
            .secrets
            .get("bot_token")
            .map(|s| s.expose().to_string())
            .ok_or_else(|| ConnectorError::new(ErrorClass::Authentication, "no bot token"))?;
        let guard = Guard::new(Reach::Public).allowing(self.allowed.iter().copied());
        let client = GuardedClient::new(guard, CONNECT_TIMEOUT).map_err(|_| {
            ConnectorError::new(ErrorClass::Internal, "the HTTP client could not be built")
        })?;
        Ok(Box::new(TelegramSession {
            client,
            base: format!("{}/bot{token}", self.api),
            chat: config["chat_id"].as_str().unwrap_or_default().to_string(),
        }))
    }
}

struct TelegramSession {
    client: GuardedClient,
    /// The Bot API address up to the method name. It holds the token.
    base: String,
    chat: String,
}

fn egress(error: EgressError) -> ConnectorError {
    let (class, message) = match error {
        EgressError::BadUrl | EgressError::BadRequest => {
            (ErrorClass::Schema, "the request cannot be built")
        }
        EgressError::Blocked => (ErrorClass::Network, "the address is not allowed"),
        EgressError::Dns => (ErrorClass::Dns, "the host name could not be resolved"),
        EgressError::Tls => (ErrorClass::Tls, "the secure connection failed"),
        EgressError::Timeout => (ErrorClass::Timeout, "Telegram did not answer in time"),
        EgressError::Network => (ErrorClass::Network, "the connection to Telegram failed"),
        EgressError::TooLarge => (ErrorClass::Protocol, "the answer is too large"),
    };
    let failure = ConnectorError::new(class, message);
    if error == EgressError::Blocked {
        failure.retryable(false)
    } else {
        failure
    }
}

/// What a Bot API status means. Only the status is read: the description Telegram sends could
/// name the chat or repeat part of the request.
fn refused(status: u16) -> ConnectorError {
    let (class, message, retryable) = match status {
        // An unknown token is answered 401, and sometimes 404.
        401 | 404 => (
            ErrorClass::Authentication,
            "Telegram refused the bot token",
            false,
        ),
        403 => (
            ErrorClass::Authorization,
            "the bot may not write to this chat",
            false,
        ),
        // A bad chat, or a message Telegram will not take.
        400 => (
            ErrorClass::Protocol,
            "Telegram refused the message or the chat",
            false,
        ),
        // Flood control: the answer says how long to wait, and the engine backs off.
        429 => (ErrorClass::RateLimited, "Telegram asked to slow down", true),
        500..=599 => (ErrorClass::Protocol, "Telegram reported a failure", true),
        _ => (
            ErrorClass::Protocol,
            "Telegram answered something unexpected",
            false,
        ),
    };
    ConnectorError::new(class, message)
        .retryable(retryable)
        .with_status(status)
}

impl TelegramSession {
    /// Calls a Bot API method and returns its `result`.
    async fn call(&self, method: &str, body: Option<Value>) -> Result<Value, ConnectorError> {
        let url = format!("{}/{method}", self.base);
        let mut call = self
            .client
            .request(Method::POST, &url)
            .map_err(egress)?
            .header("accept", "application/json");
        if let Some(body) = &body {
            call = call.json(body);
        }
        let reply = call.send(MAX_RESPONSE).await.map_err(egress)?;
        if reply.status != 200 {
            return Err(refused(reply.status));
        }
        let answer: Value = serde_json::from_slice(&reply.body).map_err(|_| {
            ConnectorError::new(ErrorClass::Protocol, "the answer is not valid JSON")
                .with_status(reply.status)
        })?;
        if answer["ok"] != json!(true) {
            return Err(ConnectorError::new(
                ErrorClass::Protocol,
                "Telegram did not accept the request",
            )
            .retryable(false)
            .with_status(reply.status));
        }
        Ok(answer["result"].clone())
    }
}

#[async_trait]
impl Session for TelegramSession {
    /// `getMe` is the Bot API's way to check a token. It reaches Telegram and sends nothing to
    /// the chat.
    async fn health(&self, _ctx: &OpCtx) -> Health {
        match self.call("getMe", None).await {
            Ok(_) => Health::Healthy,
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
        let result = self
            .call(
                "sendMessage",
                Some(json!({
                    "chat_id": self.chat,
                    "text": input["text"],
                    "disable_web_page_preview": true,
                })),
            )
            .await?;
        let id = result["message_id"].as_i64().ok_or_else(|| {
            ConnectorError::new(ErrorClass::Protocol, "the answer has no message id")
        })?;
        Ok(json!({ "message_id": id }))
    }
}
