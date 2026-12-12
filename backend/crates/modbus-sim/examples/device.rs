//! A device to point the demonstration at: `cargo run -p modbus-sim --example device [celsius]`.
//!
//! It holds one temperature as a 32-bit float, big endian, in holding registers 2 and 3, and
//! answers reads until it is stopped with Ctrl-C. It never accepts a write.

#![allow(clippy::print_stdout, clippy::expect_used)]

use modbus_sim::Simulator;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let celsius: f32 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(24.5);
    let sim = Simulator::start(1).await.expect("a port to listen on");
    let bits = celsius.to_bits();
    sim.set_holding(2, &[(bits >> 16) as u16, (bits & 0xffff) as u16]);
    println!(
        "A device at {} holds {celsius} in holding registers 2 and 3 (f32).",
        sim.address()
    );
    println!(
        "Connection settings: host 127.0.0.1, port {}, unit 1.",
        sim.port()
    );
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    }
}
