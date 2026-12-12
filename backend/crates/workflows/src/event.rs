//! The canonical event: what a reading becomes before a workflow sees it, whatever protocol it
//! came from. The envelope follows docs/06-data-model.md.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use shared_kernel::{AssetId, ConnectionId, DataPointId, EventId, OrganizationId};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub const TELEMETRY_SCHEMA: &str = "axtrelia.telemetry/1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub schema: String,
    pub organization_id: String,
    pub source: Source,
    pub occurred_at: String,
    pub received_at: String,
    pub decoded: Decoded,
    /// What the protocol said, kept for diagnosis; no workflow needs it.
    pub native: Value,
    /// The same reading delivered twice carries the same key.
    pub idempotency_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub connection_id: String,
    pub asset_id: String,
    pub data_point_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decoded {
    pub value: Value,
    pub unit: String,
    pub quality: Quality,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Good,
    /// There is no value: the device answered with something that holds none.
    Bad,
}

pub struct Reading<'a> {
    pub organization: OrganizationId,
    pub connection: ConnectionId,
    pub asset: AssetId,
    pub data_point: DataPointId,
    pub value: Value,
    pub unit: &'a str,
    pub native: Value,
    pub occurred_at: OffsetDateTime,
    pub idempotency_key: &'a str,
}

impl Event {
    pub fn telemetry(reading: Reading<'_>) -> Event {
        let stamp = |at: OffsetDateTime| at.format(&Rfc3339).unwrap_or_default();
        let quality = if reading.value.is_null() {
            Quality::Bad
        } else {
            Quality::Good
        };
        Event {
            id: EventId::new().public(),
            schema: TELEMETRY_SCHEMA.to_string(),
            organization_id: reading.organization.public(),
            source: Source {
                connection_id: reading.connection.public(),
                asset_id: reading.asset.public(),
                data_point_id: reading.data_point.public(),
            },
            occurred_at: stamp(reading.occurred_at),
            received_at: stamp(OffsetDateTime::now_utc()),
            decoded: Decoded {
                value: reading.value,
                unit: reading.unit.to_string(),
                quality,
            },
            native: reading.native,
            idempotency_key: reading.idempotency_key.to_string(),
        }
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}
