//! The connectors this build ships. Adding one is a new crate and a line here.

use std::net::SocketAddr;
use std::sync::Arc;

use connector_sdk::{Connector, ManifestError};

pub fn connectors() -> Result<Vec<Arc<dyn Connector>>, ManifestError> {
    connectors_with(None)
}

/// The same, with Telegram pointed at a Bot API server at a private address, which the operator
/// chose (see `TELEGRAM_API_ADDR`).
pub fn connectors_with(
    telegram: Option<SocketAddr>,
) -> Result<Vec<Arc<dyn Connector>>, ManifestError> {
    let mut bot = connector_telegram::TelegramConnector::new()?;
    if let Some(address) = telegram {
        bot = bot.at(format!("http://{address}"), [address.ip()]);
    }
    Ok(vec![
        Arc::new(connector_rest::RestConnector::new()?),
        Arc::new(connector_modbus_tcp::ModbusTcpConnector::new()?),
        Arc::new(bot),
        Arc::new(connector_discord::DiscordConnector::new()?),
    ])
}
