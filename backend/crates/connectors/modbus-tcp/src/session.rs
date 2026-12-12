//! One configured Modbus device.
//!
//! The session keeps one TCP connection and sends one request at a time, as most devices
//! expect. Cancel-safety comes from taking the connection out of its slot while a request is
//! in flight: a call that is cut off drops the connection, and the next call dials a new one
//! rather than reading a stale answer.

use std::time::Duration;

use connector_sdk::{ConnectorError, ErrorClass, Health, OpCtx, Session, async_trait};
use net_guard::{EgressError, Guard, connect_tcp};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio::time::{Instant, timeout_at};

use crate::decode::{DataType, Layout, Order, decode};
use crate::protocol::{Data, Failure, FrameError, Request, Table, parse, read_frame};

struct Link {
    stream: Option<TcpStream>,
    next_transaction: u16,
}

pub(crate) struct ModbusSession {
    guard: Guard,
    host: String,
    port: u16,
    unit: u8,
    patience: Duration,
    link: Mutex<Link>,
}

/// How a request failed before an answer could be judged.
enum Trouble {
    /// The connection is unusable: closed, reset, silent or not Modbus.
    Link(ConnectorError),
    /// A device that answered properly said no.
    Refused(ConnectorError),
}

impl ModbusSession {
    pub(crate) fn new(guard: Guard, host: String, port: u16, unit: u8, patience: Duration) -> Self {
        Self {
            guard,
            host,
            port,
            unit,
            patience,
            link: Mutex::new(Link {
                stream: None,
                next_transaction: 1,
            }),
        }
    }

    /// Dials the device once, to prove it can be reached. Used when the session opens.
    pub(crate) async fn dial(&self) -> Result<(), ConnectorError> {
        let stream = self.dial_stream(Instant::now() + self.patience).await?;
        self.link.lock().await.stream = Some(stream);
        Ok(())
    }

    async fn dial_stream(&self, until: Instant) -> Result<TcpStream, ConnectorError> {
        let left = until.saturating_duration_since(Instant::now());
        connect_tcp(&self.guard, &self.host, self.port, left)
            .await
            .map_err(egress_error)
    }

    /// One request and its answer, within `timeout_ms` in all: dialling, sending and waiting
    /// share one deadline. A connection that was reused may have been closed by the device
    /// meanwhile, which shows as a network failure at once; a read changes nothing, so one
    /// fresh connection is tried then. A device that is silent or sends garbage is not asked
    /// twice.
    async fn read(&self, table: Table, address: u16, count: u16) -> Result<Data, ConnectorError> {
        let mut link = self.link.lock().await;
        let until = Instant::now() + self.patience;
        for attempt in 0..2 {
            let reused = link.stream.is_some();
            let mut stream = match link.stream.take() {
                Some(stream) => stream,
                None => self.dial_stream(until).await?,
            };
            let request = Request {
                transaction: link.next_transaction,
                unit: self.unit,
                table,
                address,
                count,
            };
            link.next_transaction = link.next_transaction.wrapping_add(1);
            match self.exchange(&mut stream, &request, until).await {
                Ok(data) => {
                    link.stream = Some(stream);
                    return Ok(data);
                }
                // The device answered, so the connection is fine.
                Err(Trouble::Refused(error)) => {
                    link.stream = Some(stream);
                    return Err(error);
                }
                Err(Trouble::Link(error)) => {
                    // The connection is dropped here. Retry only when it was an old one that
                    // failed outright.
                    if !(reused && attempt == 0 && error.class == ErrorClass::Network) {
                        return Err(error);
                    }
                }
            }
        }
        Err(ConnectorError::new(
            ErrorClass::Network,
            "the connection to the device failed",
        ))
    }

    async fn exchange(
        &self,
        stream: &mut TcpStream,
        request: &Request,
        until: Instant,
    ) -> Result<Data, Trouble> {
        let bytes = request.encode();
        match timeout_at(until, stream.write_all(&bytes)).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => return Err(Trouble::Link(network())),
            Err(_) => return Err(Trouble::Link(timed_out())),
        }
        let frame = match timeout_at(until, read_frame(stream)).await {
            Err(_) => return Err(Trouble::Link(timed_out())),
            Ok(Err(FrameError::Io)) => return Err(Trouble::Link(network())),
            Ok(Err(FrameError::Malformed)) => return Err(Trouble::Link(not_modbus())),
            Ok(Ok(frame)) => frame,
        };
        match parse(request, &frame) {
            Ok(data) => Ok(data),
            Err(Failure::Malformed) => Err(Trouble::Link(not_modbus())),
            Err(Failure::Exception(code)) => Err(Trouble::Refused(exception_error(code))),
        }
    }
}

fn network() -> ConnectorError {
    ConnectorError::new(ErrorClass::Network, "the connection to the device failed")
}

fn timed_out() -> ConnectorError {
    ConnectorError::new(ErrorClass::Timeout, "the device did not answer in time")
}

fn not_modbus() -> ConnectorError {
    ConnectorError::new(
        ErrorClass::Protocol,
        "the device answered with something that is not valid Modbus",
    )
}

fn egress_error(error: EgressError) -> ConnectorError {
    match error {
        EgressError::Blocked => ConnectorError::new(
            ErrorClass::Authorization,
            "the address is not allowed for this connection",
        ),
        EgressError::Dns => {
            ConnectorError::new(ErrorClass::Dns, "the host name could not be resolved")
        }
        EgressError::Timeout => timed_out(),
        _ => network(),
    }
}

/// The exception codes of the specification, in the shared taxonomy. The code itself is kept
/// as the status.
fn exception_error(code: u8) -> ConnectorError {
    let (class, message, retryable) = match code {
        1 => (
            ErrorClass::UnsupportedOperation,
            "the device does not support this function",
            false,
        ),
        2 => (
            ErrorClass::Schema,
            "the device has no register at this address",
            false,
        ),
        3 => (
            ErrorClass::Schema,
            "the device refused this quantity of values",
            false,
        ),
        4 => (ErrorClass::Internal, "the device reported a failure", false),
        // Acknowledge, busy: the device is working on it, try again later.
        5 | 6 => (ErrorClass::RateLimited, "the device is busy", true),
        // A gateway could not reach the device behind it.
        10 | 11 => (
            ErrorClass::Network,
            "the gateway could not reach the device",
            true,
        ),
        _ => (
            ErrorClass::Protocol,
            "the device refused the request",
            false,
        ),
    };
    ConnectorError::new(class, message)
        .retryable(retryable)
        .with_status(u16::from(code))
}

fn schema(message: &'static str) -> ConnectorError {
    ConnectorError::new(ErrorClass::Schema, message)
}

/// What a read operation was asked for, checked against what the table and type allow.
struct Read {
    table: Table,
    address: u16,
    count: u16,
    decoding: Option<(DataType, Layout)>,
    scale: f64,
    offset: f64,
}

impl Read {
    fn parse(input: &Value) -> Result<Self, ConnectorError> {
        let number = |key: &str| input[key].as_u64().and_then(|n| u16::try_from(n).ok());
        let table = input["table"]
            .as_str()
            .and_then(Table::parse)
            .ok_or_else(|| schema("the table is not known"))?;
        let address = number("address").ok_or_else(|| schema("the address is not valid"))?;
        let count = number("count").ok_or_else(|| schema("the count is not valid"))?;
        if count == 0 || count > table.max_count() {
            return Err(schema("the count is not allowed for this table"));
        }
        if u32::from(address) + u32::from(count) > 0x1_0000 {
            return Err(schema("the range passes the last address"));
        }
        let kind = input["data_type"].as_str();
        let decoding = match kind {
            None => None,
            Some(name) => {
                let kind =
                    DataType::parse(name).ok_or_else(|| schema("the data type is not known"))?;
                if table.is_bits() {
                    return Err(schema("a data type applies to registers, not bits"));
                }
                if !usize::from(count).is_multiple_of(kind.words()) {
                    return Err(schema("the count does not hold a whole number of values"));
                }
                let bytes = Order::parse(input["byte_order"].as_str())
                    .ok_or_else(|| schema("the byte order is not known"))?;
                let words = Order::parse(input["word_order"].as_str())
                    .ok_or_else(|| schema("the word order is not known"))?;
                Some((kind, Layout { bytes, words }))
            }
        };
        if kind.is_none()
            && ["byte_order", "word_order", "scale", "offset"]
                .iter()
                .any(|key| input.get(key).is_some())
        {
            return Err(schema("decoding settings need a data type"));
        }
        Ok(Self {
            table,
            address,
            count,
            decoding,
            scale: input["scale"].as_f64().unwrap_or(1.0),
            offset: input["offset"].as_f64().unwrap_or(0.0),
        })
    }

    fn output(&self, data: Data) -> Value {
        let (raw, values) = match data {
            Data::Bits(bits) => (json!(bits), None),
            Data::Registers(words) => {
                let values = self.decoding.map(|(kind, layout)| {
                    decode(&words, kind, layout)
                        .into_iter()
                        // JSON has no NaN or infinity: a reading that is not a number is null.
                        .map(|v| Some(v * self.scale + self.offset).filter(|n| n.is_finite()))
                        .collect::<Vec<_>>()
                });
                (json!(words), values)
            }
        };
        let mut out = json!({
            "table": self.table.name(),
            "address": self.address,
            "raw": raw,
        });
        if let Some(values) = values {
            out["values"] = json!(values);
        }
        out
    }
}

#[async_trait]
impl Session for ModbusSession {
    /// Healthy means the device answers. A reading is not needed: a device that refuses
    /// address 0 (illegal function, address or quantity) is still there. A gateway that cannot
    /// reach its device (10, 11), a device that reports a failure (4) or is busy (5, 6) is not
    /// healthy.
    async fn health(&self, _ctx: &OpCtx) -> Health {
        match self.read(Table::Holding, 0, 1).await {
            Ok(_) => Health::Healthy,
            Err(error) if matches!(error.status, Some(1..=3)) => Health::Healthy,
            Err(error) => Health::Unhealthy(error),
        }
    }

    async fn execute(&self, _ctx: &OpCtx, op: &str, input: Value) -> Result<Value, ConnectorError> {
        if op != "read_registers" {
            return Err(ConnectorError::new(
                ErrorClass::UnsupportedOperation,
                "the connector has no such operation",
            ));
        }
        let read = Read::parse(&input)?;
        let data = self.read(read.table, read.address, read.count).await?;
        Ok(read.output(data))
    }

    async fn close(&self) {
        if let Some(mut stream) = self.link.lock().await.stream.take() {
            let _ = stream.shutdown().await;
        }
    }
}
