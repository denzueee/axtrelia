//! The Modbus TCP connector: reads coils, discrete inputs, holding and input registers.
//!
//! It cannot write. The wire module has no write function code, the manifest declares no write
//! operation, and the host refuses writes to devices before an adapter is called. Addresses go
//! through `net-guard` and only private networks are dialled: Modbus has no sign-in and no
//! encryption, so it does not belong on the internet.

mod config;
mod decode;
mod protocol;
mod session;

use std::net::IpAddr;
use std::time::Duration;

use connector_sdk::{
    ConfigError, ConnectCtx, Connector, ConnectorError, Egress, ErrorClass, Manifest,
    ManifestError, Secrets, Session, async_trait,
};
use net_guard::{Guard, Reach};
use serde_json::Value;

#[derive(Debug)]
pub struct ModbusTcpConnector {
    manifest: Manifest,
    allowed: Vec<IpAddr>,
}

impl ModbusTcpConnector {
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
impl Connector for ModbusTcpConnector {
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
        // Without private egress there is nowhere a device could be.
        if ctx.egress != Egress::PrivateAllowed {
            return Err(ConnectorError::new(
                ErrorClass::Authorization,
                "this installation does not allow connections to private networks",
            ));
        }
        let guard = Guard::new(Reach::PrivateOnly).allowing(self.allowed.iter().copied());
        let number = |key: &str, default: u64| config[key].as_u64().unwrap_or(default);
        let invalid = || ConnectorError::new(ErrorClass::Schema, "the settings are not valid");
        let session = session::ModbusSession::new(
            guard,
            config["host"].as_str().ok_or_else(invalid)?.to_string(),
            u16::try_from(number("port", 502)).map_err(|_| invalid())?,
            u8::try_from(number("unit_id", 1)).map_err(|_| invalid())?,
            Duration::from_millis(number("timeout_ms", 3000)),
        );
        // Opening a connection is a test of the settings: the device must be reachable.
        session.dial().await?;
        Ok(Box::new(session))
    }
}
