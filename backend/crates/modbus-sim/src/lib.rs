//! A Modbus TCP device that lives in memory, for tests and demonstrations.
//!
//! It reads like a real one (coils, discrete inputs, holding and input registers), answers
//! with the exceptions a real one gives, and can misbehave on purpose with a [`Fault`]. It
//! never accepts a write: every function code other than 1 to 4 is "illegal function", so a
//! client that sent one would be seen in [`Simulator::requests`].
//!
//! The wire format is written out here on its own, not shared with any client, so a mistake
//! in a client's codec is not repeated by its stand-in.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// How the device misbehaves, for the next and every following request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fault {
    #[default]
    None,
    /// Accepts the request and never answers.
    Silent,
    /// Closes the connection without answering.
    HangUp,
    /// Answers with bytes that are not Modbus.
    Garbage,
    /// Answers for another transaction.
    WrongTransaction,
    /// Answers as another unit.
    WrongUnit,
    /// Says the byte count is one more than the bytes that follow.
    ShortData,
    /// Answers every request with this exception code.
    Exception(u8),
    /// Answers after this many milliseconds.
    Delay(u64),
}

/// One request the device received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub unit: u8,
    pub function: u8,
    pub address: u16,
    pub quantity: u16,
}

#[derive(Default)]
struct State {
    coils: BTreeMap<u16, bool>,
    discrete: BTreeMap<u16, bool>,
    holding: BTreeMap<u16, u16>,
    input: BTreeMap<u16, u16>,
    fault: Fault,
    seen: Vec<Seen>,
    connections: usize,
}

type Shared = Arc<Mutex<State>>;

fn lock(state: &Shared) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Simulator {
    address: SocketAddr,
    state: Shared,
    task: JoinHandle<()>,
}

impl Simulator {
    /// Starts a device with this unit id on a free port of the loopback address.
    pub async fn start(unit: u8) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let state: Shared = Arc::default();
        let shared = state.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                lock(&shared).connections += 1;
                tokio::spawn(serve(stream, shared.clone(), unit));
            }
        });
        Ok(Self {
            address,
            state,
            task,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    pub fn set_holding(&self, start: u16, words: &[u16]) {
        fill(&mut lock(&self.state).holding, start, words);
    }

    pub fn set_input(&self, start: u16, words: &[u16]) {
        fill(&mut lock(&self.state).input, start, words);
    }

    pub fn set_coils(&self, start: u16, bits: &[bool]) {
        fill(&mut lock(&self.state).coils, start, bits);
    }

    pub fn set_discrete(&self, start: u16, bits: &[bool]) {
        fill(&mut lock(&self.state).discrete, start, bits);
    }

    pub fn fault(&self, fault: Fault) {
        lock(&self.state).fault = fault;
    }

    /// Every request received so far, in order.
    pub fn requests(&self) -> Vec<Seen> {
        lock(&self.state).seen.clone()
    }

    /// How many connections were accepted.
    pub fn connections(&self) -> usize {
        lock(&self.state).connections
    }
}

impl Drop for Simulator {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn fill<T: Copy>(map: &mut BTreeMap<u16, T>, start: u16, values: &[T]) {
    for (offset, value) in values.iter().enumerate() {
        if let Some(address) = u16::try_from(offset)
            .ok()
            .and_then(|offset| start.checked_add(offset))
        {
            map.insert(address, *value);
        }
    }
}

async fn serve(mut stream: TcpStream, state: Shared, unit: u8) {
    loop {
        let mut head = [0u8; 7];
        if stream.read_exact(&mut head).await.is_err() {
            return;
        }
        let length = usize::from(u16::from_be_bytes([head[4], head[5]]));
        if length < 2 {
            return;
        }
        let mut pdu = vec![0u8; length - 1];
        if stream.read_exact(&mut pdu).await.is_err() {
            return;
        }
        let transaction = [head[0], head[1]];
        let asked_unit = head[6];
        // Remembered before anything else, so a device that stays silent still counts it.
        let function = pdu.first().copied().unwrap_or(0);
        let (address, quantity) = match pdu.as_slice() {
            [_, a1, a2, q1, q2] => (
                u16::from_be_bytes([*a1, *a2]),
                u16::from_be_bytes([*q1, *q2]),
            ),
            _ => (0, 0),
        };
        let fault = {
            let mut state = lock(&state);
            state.seen.push(Seen {
                unit: asked_unit,
                function,
                address,
                quantity,
            });
            state.fault
        };
        let reply = match fault {
            Fault::Silent => continue,
            Fault::HangUp => return,
            Fault::Garbage => b"HTTP/1.1 400 Bad Request\r\n\r\n".to_vec(),
            Fault::Delay(ms) => {
                tokio::time::sleep(Duration::from_millis(ms)).await;
                answer(&state, unit, asked_unit, &pdu, fault)
            }
            _ => answer(&state, unit, asked_unit, &pdu, fault),
        };
        let reply = if fault == Fault::Garbage {
            reply
        } else {
            let transaction = if fault == Fault::WrongTransaction {
                [transaction[0] ^ 0xff, transaction[1]]
            } else {
                transaction
            };
            let unit = if fault == Fault::WrongUnit {
                asked_unit ^ 0xff
            } else {
                asked_unit
            };
            frame(transaction, unit, &reply)
        };
        if stream.write_all(&reply).await.is_err() {
            return;
        }
    }
}

fn frame(transaction: [u8; 2], unit: u8, pdu: &[u8]) -> Vec<u8> {
    let length = u16::try_from(pdu.len() + 1).unwrap_or(u16::MAX);
    let mut out = Vec::with_capacity(7 + pdu.len());
    out.extend_from_slice(&transaction);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&length.to_be_bytes());
    out.push(unit);
    out.extend_from_slice(pdu);
    out
}

fn exception(function: u8, code: u8) -> Vec<u8> {
    vec![function | 0x80, code]
}

/// The PDU of the answer.
fn answer(state: &Shared, unit: u8, asked_unit: u8, pdu: &[u8], fault: Fault) -> Vec<u8> {
    let function = pdu.first().copied().unwrap_or(0);
    let (address, quantity) = match pdu {
        [_, a1, a2, q1, q2] => (
            u16::from_be_bytes([*a1, *a2]),
            u16::from_be_bytes([*q1, *q2]),
        ),
        _ => (0, 0),
    };
    let state = lock(state);
    if let Fault::Exception(code) = fault {
        return exception(function, code);
    }
    // 0x0B: gateway target device failed to respond.
    if asked_unit != unit {
        return exception(function, 0x0b);
    }
    let bits = matches!(function, 1 | 2);
    let registers = matches!(function, 3 | 4);
    if !bits && !registers || pdu.len() != 5 {
        return exception(function, 1);
    }
    let limit = if bits { 2000 } else { 125 };
    let end = u32::from(address) + u32::from(quantity);
    if quantity == 0 || quantity > limit || end > 0x1_0000 {
        return exception(function, 3);
    }
    let range = address..=(address + (quantity - 1));
    if bits {
        let map = if function == 1 {
            &state.coils
        } else {
            &state.discrete
        };
        let mut bytes = vec![0u8; usize::from(quantity).div_ceil(8)];
        for (index, at) in range.enumerate() {
            match map.get(&at) {
                Some(true) => bytes[index / 8] |= 1 << (index % 8),
                Some(false) => {}
                None => return exception(function, 2),
            }
        }
        data(function, bytes, fault)
    } else {
        let map = if function == 3 {
            &state.holding
        } else {
            &state.input
        };
        let mut bytes = Vec::with_capacity(usize::from(quantity) * 2);
        for at in range {
            match map.get(&at) {
                Some(word) => bytes.extend_from_slice(&word.to_be_bytes()),
                None => return exception(function, 2),
            }
        }
        data(function, bytes, fault)
    }
}

fn data(function: u8, bytes: Vec<u8>, fault: Fault) -> Vec<u8> {
    let count = u8::try_from(bytes.len()).unwrap_or(u8::MAX);
    let count = if fault == Fault::ShortData {
        count.wrapping_add(1)
    } else {
        count
    };
    let mut out = vec![function, count];
    out.extend_from_slice(&bytes);
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    async fn ask(sim: &Simulator, unit: u8, pdu: &[u8]) -> Vec<u8> {
        let mut stream = TcpStream::connect(sim.address()).await.unwrap();
        let request = frame([0, 7], unit, pdu);
        stream.write_all(&request).await.unwrap();
        let mut head = [0u8; 7];
        stream.read_exact(&mut head).await.unwrap();
        assert_eq!(&head[..4], &[0, 7, 0, 0]);
        let length = usize::from(u16::from_be_bytes([head[4], head[5]]));
        let mut rest = vec![0u8; length - 1];
        stream.read_exact(&mut rest).await.unwrap();
        rest
    }

    // The example of the Modbus application protocol specification: read three holding
    // registers from 108 (0x6B) and get 555, 0 and 100.
    #[tokio::test]
    async fn answers_the_example_of_the_specification() {
        let sim = Simulator::start(1).await.unwrap();
        sim.set_holding(0x6b, &[0x022b, 0x0000, 0x0064]);
        let answer = ask(&sim, 1, &[0x03, 0x00, 0x6b, 0x00, 0x03]).await;
        assert_eq!(answer, [0x03, 0x06, 0x02, 0x2b, 0x00, 0x00, 0x00, 0x64]);
    }

    // The example of the specification: read 19 coils from address 19 and get CD 6B 05.
    // Bits are packed from the least significant bit, the first coil in bit 0.
    #[tokio::test]
    async fn packs_bits_from_the_low_end() {
        let sim = Simulator::start(1).await.unwrap();
        let bits = [
            true, false, true, true, false, false, true, true, // 0xCD
            true, true, false, true, false, true, true, false, // 0x6B
            true, false, true, // 0x05
        ];
        sim.set_coils(19, &bits);
        let answer = ask(&sim, 1, &[0x01, 0x00, 0x13, 0x00, 0x13]).await;
        assert_eq!(answer, [0x01, 0x03, 0xcd, 0x6b, 0x05]);
    }

    #[tokio::test]
    async fn gives_the_exceptions_of_a_real_device() {
        let sim = Simulator::start(1).await.unwrap();
        sim.set_holding(0, &[1]);
        assert_eq!(ask(&sim, 1, &[0x03, 0, 9, 0, 1]).await, [0x83, 2]);
        assert_eq!(ask(&sim, 1, &[0x03, 0, 0, 0, 0]).await, [0x83, 3]);
        assert_eq!(ask(&sim, 1, &[0x03, 0, 0, 0, 126]).await, [0x83, 3]);
        assert_eq!(ask(&sim, 1, &[0x03, 0xff, 0xff, 0, 2]).await, [0x83, 3]);
        assert_eq!(ask(&sim, 2, &[0x03, 0, 0, 0, 1]).await, [0x83, 0x0b]);
    }

    #[tokio::test]
    async fn refuses_every_write_and_remembers_the_attempt() {
        let sim = Simulator::start(1).await.unwrap();
        sim.set_holding(0, &[1]);
        for function in [5, 6, 15, 16, 22, 23] {
            let answer = ask(&sim, 1, &[function, 0, 0, 0xff, 0]).await;
            assert_eq!(answer, [function | 0x80, 1]);
        }
        assert_eq!(sim.requests().len(), 6);
        assert_eq!(ask(&sim, 1, &[0x03, 0, 0, 0, 1]).await, [0x03, 2, 0, 1]);
    }
}
