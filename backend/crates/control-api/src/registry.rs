//! The connectors this build ships. Adding one is a new crate and a line here.

use std::sync::Arc;

use connector_sdk::{Connector, ManifestError};

pub fn connectors() -> Result<Vec<Arc<dyn Connector>>, ManifestError> {
    Ok(vec![
        Arc::new(connector_rest::RestConnector::new()?),
        Arc::new(connector_modbus_tcp::ModbusTcpConnector::new()?),
        Arc::new(connector_telegram::TelegramConnector::new()?),
        Arc::new(connector_discord::DiscordConnector::new()?),
    ])
}
