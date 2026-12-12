#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The connector against a simulated device on loopback, through the host calls a workflow
//! uses.

use std::net::IpAddr;
use std::time::Duration;

use connector_modbus_tcp::ModbusTcpConnector;
use connector_sdk::host::{self, ConnectFailure};
use connector_sdk::testkit::{Fixture, check};
use connector_sdk::{
    ConnectCtx, Connector, ConnectorError, Egress, ErrorClass, Health, OpCtx, Secrets, Session,
};
use modbus_sim::{Fault, Simulator};
use serde_json::{Value, json};
use shared_kernel::{OrganizationId, TenantContext};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::Instant;

fn loopback() -> IpAddr {
    "127.0.0.1".parse().unwrap()
}

fn connector() -> ModbusTcpConnector {
    ModbusTcpConnector::new().unwrap().allowing([loopback()])
}

fn op_ctx() -> OpCtx {
    OpCtx::new(
        TenantContext::from_authenticated(OrganizationId::new()),
        Instant::now() + Duration::from_secs(5),
    )
}

fn settings(sim: &Simulator) -> Value {
    json!({ "host": "127.0.0.1", "port": sim.port(), "unit_id": 1, "timeout_ms": 300 })
}

async fn open(
    connector: &ModbusTcpConnector,
    config: Value,
    egress: Egress,
) -> Result<Box<dyn Session>, ConnectFailure> {
    let ctx = op_ctx();
    let connect = ConnectCtx {
        tenant: ctx.tenant,
        secrets: Secrets::new(),
        egress,
    };
    host::connect(connector, &ctx, connect, config).await
}

async fn session(sim: &Simulator) -> (ModbusTcpConnector, Box<dyn Session>) {
    let connector = connector();
    let session = open(&connector, settings(sim), Egress::PrivateAllowed)
        .await
        .unwrap();
    (connector, session)
}

async fn read(
    connector: &ModbusTcpConnector,
    session: &dyn Session,
    input: Value,
) -> Result<Value, ConnectorError> {
    host::execute(
        connector.manifest(),
        session,
        &op_ctx(),
        "read_registers",
        input,
    )
    .await
}

async fn simulator() -> Simulator {
    let sim = Simulator::start(1).await.unwrap();
    sim.set_holding(0, &[0x1234, 0x5678, 0x41c4, 0x0000, 0x7fc0, 0x0000]);
    sim.set_input(10, &[7, 0xffff]);
    sim.set_coils(0, &[true, false, true, true]);
    sim.set_discrete(5, &[false, true]);
    sim
}

#[tokio::test]
async fn passes_the_conformance_suite() {
    let sim = simulator().await;
    let fixture = Fixture {
        config: settings(&sim),
        secrets: Secrets::new(),
        egress: Egress::PrivateAllowed,
        operations: vec![(
            "read_registers",
            json!({ "table": "holding", "address": 0, "count": 2 }),
        )],
        writes: vec![],
    };
    assert_eq!(check(&connector(), &fixture).await, Ok(()));
}

#[tokio::test]
async fn reads_every_table() {
    let sim = simulator().await;
    let (connector, session) = session(&sim).await;
    let cases = [
        ("holding", 1, 2, json!([0x5678, 0x41c4])),
        ("input", 10, 2, json!([7, 0xffff])),
        ("coils", 0, 4, json!([true, false, true, true])),
        ("discrete", 5, 2, json!([false, true])),
    ];
    for (table, address, count, raw) in cases {
        let out = read(
            &connector,
            session.as_ref(),
            json!({ "table": table, "address": address, "count": count }),
        )
        .await
        .unwrap();
        assert_eq!(
            out,
            json!({ "table": table, "address": address, "raw": raw }),
            "{table}"
        );
    }
    // One connection served all of them.
    assert_eq!(sim.connections(), 1);
}

#[tokio::test]
async fn byte_and_word_order_change_the_number() {
    let sim = Simulator::start(1).await.unwrap();
    let (connector, session) = session(&sim).await;
    let value = f64::from(0x1234_5678_u32);
    // The same number, as four devices would lay it out.
    let layouts = [
        ("big", "big", [0x1234, 0x5678]),
        ("big", "little", [0x5678, 0x1234]),
        ("little", "big", [0x3412, 0x7856]),
        ("little", "little", [0x7856, 0x3412]),
    ];
    for (bytes, words, registers) in layouts {
        sim.set_holding(20, &registers);
        let out = read(
            &connector,
            session.as_ref(),
            json!({
                "table": "holding", "address": 20, "count": 2, "data_type": "u32",
                "byte_order": bytes, "word_order": words,
            }),
        )
        .await
        .unwrap();
        assert_eq!(out["values"], json!([value]), "{bytes} {words}");
        assert_eq!(out["raw"], json!(registers));
    }

    // The default order is the standard one, and the wrong order gives another number.
    sim.set_holding(20, &[0x1234, 0x5678]);
    let standard = json!({ "table": "holding", "address": 20, "count": 2, "data_type": "u32" });
    let out = read(&connector, session.as_ref(), standard).await.unwrap();
    assert_eq!(out["values"], json!([value]));
    let swapped = json!({
        "table": "holding", "address": 20, "count": 2, "data_type": "u32", "word_order": "little",
    });
    let out = read(&connector, session.as_ref(), swapped).await.unwrap();
    assert_eq!(out["values"], json!([f64::from(0x5678_1234_u32)]));
}

#[tokio::test]
async fn decodes_types_and_scales_them() {
    let sim = simulator().await;
    let (connector, session) = session(&sim).await;
    let ask = |input: Value| {
        let (connector, session) = (&connector, &session);
        async move { read(connector, session.as_ref(), input).await.unwrap()["values"].clone() }
    };
    // 24.5 as a float, scaled and shifted.
    let input = json!({ "table": "holding", "address": 2, "count": 2, "data_type": "f32" });
    assert_eq!(ask(input).await, json!([24.5]));
    let input = json!({
        "table": "holding", "address": 2, "count": 2, "data_type": "f32",
        "scale": 2.0, "offset": -1.0,
    });
    assert_eq!(ask(input).await, json!([48.0]));
    // 0xFFFF is -1 as a signed value and 65535 as an unsigned one.
    let input = json!({ "table": "input", "address": 11, "count": 1, "data_type": "i16" });
    assert_eq!(ask(input).await, json!([-1.0]));
    let input = json!({ "table": "input", "address": 11, "count": 1, "data_type": "u16" });
    assert_eq!(ask(input).await, json!([65535.0]));
    // Two values in one read.
    let input = json!({ "table": "holding", "address": 0, "count": 4, "data_type": "u16" });
    assert_eq!(ask(input).await, json!([4660.0, 22136.0, 16836.0, 0.0]));
    // Not a number stays out of the JSON: it is null.
    let input = json!({ "table": "holding", "address": 4, "count": 2, "data_type": "f32" });
    assert_eq!(ask(input).await, json!([null]));
}

#[tokio::test]
async fn refuses_inputs_the_device_or_the_protocol_cannot_take() {
    let sim = simulator().await;
    let (connector, session) = session(&sim).await;
    let bad = [
        // Too many registers, too many bits, past the last address.
        json!({ "table": "holding", "address": 0, "count": 126 }),
        json!({ "table": "coils", "address": 0, "count": 2001 }),
        json!({ "table": "holding", "address": 65535, "count": 2 }),
        // A type that does not fit the table or the count.
        json!({ "table": "coils", "address": 0, "count": 2, "data_type": "u16" }),
        json!({ "table": "holding", "address": 0, "count": 3, "data_type": "u32" }),
        // Decoding settings with nothing to decode.
        json!({ "table": "holding", "address": 0, "count": 2, "scale": 2.0 }),
        json!({ "table": "holding", "address": 0, "count": 2, "word_order": "little" }),
        // Not in the schema.
        json!({ "table": "holding", "address": 0, "count": 1, "value": 5 }),
        json!({ "table": "holding", "address": 0 }),
        json!({ "table": "file", "address": 0, "count": 1 }),
        json!({ "table": "holding", "address": -1, "count": 1 }),
        json!({ "table": "holding", "address": 0, "count": 0 }),
        json!({ "table": "holding", "address": 0, "count": 1, "data_type": "f64" }),
    ];
    for input in bad {
        let error = read(&connector, session.as_ref(), input.clone())
            .await
            .expect_err(&input.to_string());
        assert_eq!(error.class, ErrorClass::Schema, "{input}");
    }
    // None of them reached the device.
    assert!(sim.requests().is_empty());
    // Reads that fit are still allowed up to the limits.
    sim.set_holding(0, &vec![1; 125]);
    let out = read(
        &connector,
        session.as_ref(),
        json!({ "table": "holding", "address": 0, "count": 125 }),
    )
    .await
    .unwrap();
    assert_eq!(out["raw"].as_array().unwrap().len(), 125);
}

#[tokio::test]
async fn a_device_that_says_no_is_not_a_broken_connection() {
    let sim = simulator().await;
    let (connector, session) = session(&sim).await;
    let input = json!({ "table": "holding", "address": 9000, "count": 1 });
    let error = read(&connector, session.as_ref(), input).await.unwrap_err();
    assert_eq!(error.class, ErrorClass::Schema);
    assert_eq!(error.status, Some(2));
    assert!(!error.retryable);

    let cases = [
        (1, ErrorClass::UnsupportedOperation, false),
        (3, ErrorClass::Schema, false),
        (4, ErrorClass::Internal, false),
        (6, ErrorClass::RateLimited, true),
        (11, ErrorClass::Network, true),
        (99, ErrorClass::Protocol, false),
    ];
    for (code, class, retryable) in cases {
        sim.fault(Fault::Exception(code));
        let input = json!({ "table": "holding", "address": 0, "count": 1 });
        let error = read(&connector, session.as_ref(), input).await.unwrap_err();
        assert_eq!(
            (error.class, error.retryable, error.status),
            (class, retryable, Some(u16::from(code))),
            "exception {code}"
        );
    }
    // The same connection served every refusal.
    assert_eq!(sim.connections(), 1);
    sim.fault(Fault::None);
    let input = json!({ "table": "holding", "address": 0, "count": 1 });
    assert!(read(&connector, session.as_ref(), input).await.is_ok());
    assert_eq!(sim.connections(), 1);
}

#[tokio::test]
async fn a_device_that_misbehaves_is_reported_and_the_next_call_starts_clean() {
    let sim = simulator().await;
    let (connector, session) = session(&sim).await;
    let input = || json!({ "table": "holding", "address": 0, "count": 2 });
    let cases = [
        (Fault::Silent, ErrorClass::Timeout, true),
        (Fault::Garbage, ErrorClass::Protocol, false),
        (Fault::WrongTransaction, ErrorClass::Protocol, false),
        (Fault::WrongUnit, ErrorClass::Protocol, false),
        (Fault::ShortData, ErrorClass::Protocol, false),
        (Fault::HangUp, ErrorClass::Network, true),
    ];
    for (fault, class, retryable) in cases {
        sim.fault(fault);
        let error = read(&connector, session.as_ref(), input())
            .await
            .unwrap_err();
        assert_eq!(
            (error.class, error.retryable),
            (class, retryable),
            "{fault:?}"
        );
        // Nothing the device said is repeated in the error.
        assert!(!error.message.contains("HTTP"), "{fault:?}");

        sim.fault(Fault::None);
        let out = read(&connector, session.as_ref(), input()).await.unwrap();
        assert_eq!(out["raw"], json!([0x1234, 0x5678]), "after {fault:?}");
    }
}

#[tokio::test]
async fn a_cut_off_call_never_leaves_a_stale_answer_for_the_next() {
    let sim = simulator().await;
    let (connector, session) = session(&sim).await;
    sim.fault(Fault::Delay(400));
    let mut ctx = op_ctx();
    ctx.deadline = Instant::now() + Duration::from_millis(100);
    let input = json!({ "table": "holding", "address": 0, "count": 1 });
    let error = host::execute(
        connector.manifest(),
        session.as_ref(),
        &ctx,
        "read_registers",
        input,
    )
    .await
    .unwrap_err();
    assert_eq!(error.class, ErrorClass::Timeout);
    assert!(error.retryable);

    // The late answer for address 0 arrives while the next request asks for address 2.
    sim.fault(Fault::None);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let input = json!({ "table": "holding", "address": 2, "count": 1 });
    let out = read(&connector, session.as_ref(), input).await.unwrap();
    assert_eq!(out["raw"], json!([0x41c4]));
    assert_eq!(sim.connections(), 2);
}

#[tokio::test]
async fn health_is_a_modbus_server_answering() {
    let sim = simulator().await;
    let (_, session) = session(&sim).await;
    assert_eq!(
        host::health(session.as_ref(), &op_ctx()).await,
        Health::Healthy
    );
    // A device that refuses address 0 is still there.
    sim.fault(Fault::Exception(2));
    assert_eq!(
        host::health(session.as_ref(), &op_ctx()).await,
        Health::Healthy
    );
    // A gateway that cannot reach its device, or a device that reports a failure, is not.
    for code in [4, 11] {
        sim.fault(Fault::Exception(code));
        assert!(
            matches!(
                host::health(session.as_ref(), &op_ctx()).await,
                Health::Unhealthy(error) if error.status == Some(u16::from(code))
            ),
            "exception {code}"
        );
    }
    sim.fault(Fault::Garbage);
    assert!(matches!(
        host::health(session.as_ref(), &op_ctx()).await,
        Health::Unhealthy(error) if error.class == ErrorClass::Protocol
    ));
    sim.fault(Fault::Silent);
    assert!(matches!(
        host::health(session.as_ref(), &op_ctx()).await,
        Health::Unhealthy(error) if error.class == ErrorClass::Timeout
    ));
}

#[tokio::test]
async fn concurrent_reads_are_taken_one_at_a_time() {
    let sim = simulator().await;
    let (connector, session) = session(&sim).await;
    let a = read(
        &connector,
        session.as_ref(),
        json!({ "table": "holding", "address": 0, "count": 1 }),
    );
    let b = read(
        &connector,
        session.as_ref(),
        json!({ "table": "holding", "address": 1, "count": 1 }),
    );
    let c = read(
        &connector,
        session.as_ref(),
        json!({ "table": "input", "address": 10, "count": 1 }),
    );
    let (a, b, c) = tokio::join!(a, b, c);
    assert_eq!(a.unwrap()["raw"], json!([0x1234]));
    assert_eq!(b.unwrap()["raw"], json!([0x5678]));
    assert_eq!(c.unwrap()["raw"], json!([7]));
    assert_eq!(sim.connections(), 1);
}

/// Answers one read per connection, then closes it, like a device that drops idle sessions.
async fn forgetful_device() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = [0u8; 12];
            if stream.read_exact(&mut request).await.is_err() {
                continue;
            }
            let answer = [
                request[0], request[1], 0, 0, 0, 5, request[6], 0x03, 0x02, 0x00, 0x2a,
            ];
            let _ = stream.write_all(&answer).await;
        }
    });
    port
}

#[tokio::test]
async fn a_connection_the_device_closed_is_replaced_without_an_error() {
    let port = forgetful_device().await;
    let connector = connector();
    let config = json!({ "host": "127.0.0.1", "port": port, "timeout_ms": 500 });
    let session = open(&connector, config, Egress::PrivateAllowed)
        .await
        .unwrap();
    let input = json!({ "table": "holding", "address": 0, "count": 1 });
    for _ in 0..3 {
        let out = read(&connector, session.as_ref(), input.clone())
            .await
            .unwrap();
        assert_eq!(out["raw"], json!([42]));
    }
}

#[tokio::test]
async fn only_private_addresses_are_dialled() {
    let sim = simulator().await;
    // Without the operator's exception, loopback is refused when the settings are saved.
    let plain = ModbusTcpConnector::new().unwrap();
    for host in ["127.0.0.1", "169.254.169.254", "::1", "0.0.0.0"] {
        let config = json!({ "host": host });
        let error = plain.validate(&config, &Secrets::new()).unwrap_err();
        assert_eq!(error.0[0].field, "config/host", "{host}");
        assert_eq!(error.0[0].issue, "address_not_allowed", "{host}");
    }
    // A name that resolves to loopback is refused when it is dialled.
    let config = json!({ "host": "localhost", "port": sim.port(), "timeout_ms": 500 });
    let Err(ConnectFailure::Connector(error)) = open(&plain, config, Egress::PrivateAllowed).await
    else {
        panic!("localhost must be refused");
    };
    assert_eq!(error.class, ErrorClass::Authorization);
    // A public address is never dialled, even where private networks are open, and it is
    // refused when the settings are saved.
    let error = plain
        .validate(&json!({ "host": "8.8.8.8" }), &Secrets::new())
        .unwrap_err();
    assert_eq!(error.0[0].field, "config/host");
    assert_eq!(error.0[0].issue, "address_not_allowed");
    // Without private egress nothing is dialled, the operator's exception included.
    let Err(ConnectFailure::Connector(error)) =
        open(&connector(), settings(&sim), Egress::Public).await
    else {
        panic!("public egress must be refused");
    };
    assert_eq!(error.class, ErrorClass::Authorization);
    assert_eq!(sim.connections(), 0);
}

#[tokio::test]
async fn refuses_settings_that_are_not_valid() {
    let c = connector();
    let ok = |config: Value| c.validate(&config, &Secrets::new());
    assert!(ok(json!({ "host": "plc-1.plant" })).is_ok());
    assert!(ok(json!({ "host": "10.0.0.5", "port": 1502, "unit_id": 0 })).is_ok());
    for config in [
        json!({}),
        json!({ "host": "" }),
        json!({ "host": "a b" }),
        json!({ "host": "http://a" }),
        json!({ "host": "a:502" }),
        json!({ "host": "plc", "port": 0 }),
        json!({ "host": "plc", "port": 65536 }),
        json!({ "host": "plc", "unit_id": 256 }),
        json!({ "host": "plc", "timeout_ms": 50 }),
        json!({ "host": "plc", "timeout_ms": 60000 }),
        json!({ "host": "plc", "extra": 1 }),
    ] {
        assert!(ok(config.clone()).is_err(), "{config}");
    }
    // There is nothing to sign in to.
    let error = c
        .validate(
            &json!({ "host": "plc" }),
            &Secrets::new().with("password", "x"),
        )
        .unwrap_err();
    assert_eq!(error.0[0].field, "auth/password");
}

#[tokio::test]
async fn a_device_that_is_not_there_is_a_network_error() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let config = json!({ "host": "127.0.0.1", "port": port, "timeout_ms": 5000 });
    let Err(ConnectFailure::Connector(error)) =
        open(&connector(), config, Egress::PrivateAllowed).await
    else {
        panic!("nothing listens there");
    };
    assert_eq!(error.class, ErrorClass::Network);
    assert!(error.retryable);
}

#[tokio::test]
async fn the_connector_cannot_write() {
    let sim = simulator().await;
    let (connector, session) = session(&sim).await;
    let manifest = connector.manifest().spec();
    assert!(
        manifest
            .operations
            .iter()
            .all(|op| { op.kind == connector_sdk::OperationKind::Read })
    );
    assert_eq!(manifest.security.writes, connector_sdk::Writes::None);

    // Anything that looks like a write is not an operation, whoever asks.
    for op in [
        "write_register",
        "write_registers",
        "write_coil",
        "send",
        "read_registers ",
    ] {
        let error = host::execute(
            connector.manifest(),
            session.as_ref(),
            &op_ctx(),
            op,
            json!({ "table": "holding", "address": 0, "count": 1, "value": 1 }),
        )
        .await
        .unwrap_err();
        assert_eq!(error.class, ErrorClass::UnsupportedOperation, "{op}");
    }
    // The adapter itself refuses too, with the host out of the way.
    let error = session
        .execute(&op_ctx(), "write_register", json!({}))
        .await
        .unwrap_err();
    assert_eq!(error.class, ErrorClass::UnsupportedOperation);

    // After all that, and some real reads, the device saw only the four read functions.
    let _ = read(
        &connector,
        session.as_ref(),
        json!({ "table": "holding", "address": 0, "count": 1 }),
    )
    .await
    .unwrap();
    let functions: Vec<u8> = sim.requests().iter().map(|seen| seen.function).collect();
    assert!(!functions.is_empty());
    assert!(
        functions.iter().all(|f| (1..=4).contains(f)),
        "{functions:?}"
    );
}

#[tokio::test]
async fn closing_ends_the_connection() {
    let sim = simulator().await;
    let (connector, session) = session(&sim).await;
    let input = json!({ "table": "holding", "address": 0, "count": 1 });
    read(&connector, session.as_ref(), input.clone())
        .await
        .unwrap();
    host::close(session.as_ref()).await.unwrap();
    // A session that is closed dials again if it is used.
    read(&connector, session.as_ref(), input).await.unwrap();
    assert_eq!(sim.connections(), 2);
}

#[tokio::test]
async fn a_silent_device_is_asked_once_and_within_the_timeout() {
    let sim = simulator().await;
    let (connector, session) = session(&sim).await;
    let input = json!({ "table": "holding", "address": 0, "count": 1 });
    // The connection is in use, then the device goes quiet without closing it.
    read(&connector, session.as_ref(), input.clone())
        .await
        .unwrap();
    sim.fault(Fault::Silent);
    let before = Instant::now();
    let error = read(&connector, session.as_ref(), input).await.unwrap_err();
    assert_eq!(error.class, ErrorClass::Timeout);
    // `timeout_ms` is 300: one wait, not two, and one request, not two.
    assert!(
        before.elapsed() < Duration::from_millis(500),
        "{:?}",
        before.elapsed()
    );
    assert_eq!(sim.requests().len(), 2);
    assert_eq!(sim.connections(), 1);
}

/// A session that counts what reaches it, to see what the host lets through.
struct Counting(std::sync::atomic::AtomicUsize);

#[connector_sdk::async_trait]
impl Session for Counting {
    async fn health(&self, _ctx: &OpCtx) -> Health {
        Health::Healthy
    }

    async fn execute(
        &self,
        _ctx: &OpCtx,
        _op: &str,
        _input: Value,
    ) -> Result<Value, ConnectorError> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(json!({ "table": "holding", "address": 0, "raw": [] }))
    }
}

#[tokio::test]
async fn the_manifest_alone_keeps_register_counts_within_the_protocol() {
    let counting = Counting(std::sync::atomic::AtomicUsize::new(0));
    let connector = connector();
    let ctx = op_ctx();
    let ask = |table: &str, count: u32| {
        let input = json!({ "table": table, "address": 0, "count": count });
        host::execute(
            connector.manifest(),
            &counting,
            &ctx,
            "read_registers",
            input,
        )
    };
    for (table, count) in [("holding", 126), ("input", 2000), ("coils", 2001)] {
        assert!(ask(table, count).await.is_err(), "{table} {count}");
    }
    for (table, count) in [
        ("holding", 125),
        ("input", 1),
        ("coils", 2000),
        ("discrete", 1),
    ] {
        assert!(ask(table, count).await.is_ok(), "{table} {count}");
    }
    // Only the four that fit reached the adapter.
    assert_eq!(counting.0.load(std::sync::atomic::Ordering::SeqCst), 4);
}
