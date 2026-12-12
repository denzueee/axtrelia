//! The REST connector: read with GET, and send changes on connections opened for writes.
//!
//! Every request goes through `net-guard`, stays below the configured base URL and follows no
//! redirect. Credentials are blanked out of answers that repeat them.

mod config;
mod session;

use std::net::IpAddr;
use std::time::Duration;

use connector_sdk::{
    ConfigError, ConnectCtx, Connector, ConnectorError, Egress, ErrorClass, Manifest,
    ManifestError, Secrets, Session, async_trait,
};
use net_guard::{Guard, GuardedClient, Reach};
use serde_json::Value;
use url::Url;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub struct RestConnector {
    manifest: Manifest,
    allowed: Vec<IpAddr>,
}

impl RestConnector {
    pub fn new() -> Result<Self, ManifestError> {
        Ok(Self {
            manifest: Manifest::parse(include_str!("../manifest.json"))?,
            allowed: Vec::new(),
        })
    }

    /// Opens single addresses the operator chose, which are closed otherwise.
    pub fn allowing(mut self, addresses: impl IntoIterator<Item = IpAddr>) -> Self {
        self.allowed.extend(addresses);
        self
    }
}

#[async_trait]
impl Connector for RestConnector {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn validate(&self, config: &Value, secrets: &Secrets) -> Result<(), ConfigError> {
        self.manifest
            .validate_settings(config, &secrets.to_value())?;
        config::check(config, secrets, &self.allowed)
    }

    async fn connect(
        &self,
        ctx: ConnectCtx,
        config: Value,
    ) -> Result<Box<dyn Session>, ConnectorError> {
        let base = Url::parse(config["base_url"].as_str().unwrap_or_default())
            .map_err(|_| ConnectorError::new(ErrorClass::Schema, "the base URL is not valid"))?;
        // Credentials in clear text must not cross the internet, so then only private
        // addresses are dialled, whatever a name resolves to.
        let clear_credentials =
            base.scheme() != "https" && config["auth_type"].as_str().is_some_and(|t| t != "none");
        let needs_https = || {
            ConnectorError::new(
                ErrorClass::Tls,
                "credentials need https on a public address",
            )
        };
        let reach = match (ctx.egress, clear_credentials) {
            (Egress::Public, false) => Reach::Public,
            (Egress::Public, true) => return Err(needs_https()),
            (Egress::PrivateAllowed, false) => Reach::Private,
            (Egress::PrivateAllowed, true) => Reach::PrivateOnly,
        };
        let guard = Guard::new(reach).allowing(self.allowed.iter().copied());
        let client = GuardedClient::new(guard, CONNECT_TIMEOUT).map_err(|_| {
            ConnectorError::new(ErrorClass::Internal, "the HTTP client could not be built")
        })?;
        if clear_credentials && client.check_url(base.as_str()).is_err() {
            return Err(needs_https());
        }
        Ok(Box::new(session::RestSession::new(
            client,
            base,
            &config,
            &ctx.secrets,
        )))
    }
}
