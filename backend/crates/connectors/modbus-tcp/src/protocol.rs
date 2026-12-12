//! The Modbus TCP wire format, for reads only.
//!
//! No write function code exists here. A client built on this module cannot send one, which
//! is stronger than a check that refuses it.
//!
//! A frame is the MBAP header (transaction id, protocol id 0, length, unit id) followed by the
//! PDU (function code and data). Numbers are big-endian.

use tokio::io::{AsyncRead, AsyncReadExt};

/// The registers a device can hold, named as the application sees them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Table {
    Coils,
    Discrete,
    Holding,
    Input,
}

impl Table {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "coils" => Some(Self::Coils),
            "discrete" => Some(Self::Discrete),
            "holding" => Some(Self::Holding),
            "input" => Some(Self::Input),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Coils => "coils",
            Self::Discrete => "discrete",
            Self::Holding => "holding",
            Self::Input => "input",
        }
    }

    /// The function codes 1 to 4 of the specification.
    fn function(self) -> u8 {
        match self {
            Self::Coils => 1,
            Self::Discrete => 2,
            Self::Holding => 3,
            Self::Input => 4,
        }
    }

    pub(crate) fn is_bits(self) -> bool {
        matches!(self, Self::Coils | Self::Discrete)
    }

    /// The most a single request may ask for.
    pub(crate) fn max_count(self) -> u16 {
        if self.is_bits() { 2000 } else { 125 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) transaction: u16,
    pub(crate) unit: u8,
    pub(crate) table: Table,
    pub(crate) address: u16,
    pub(crate) count: u16,
}

impl Request {
    pub(crate) fn encode(&self) -> [u8; 12] {
        let [t1, t2] = self.transaction.to_be_bytes();
        let [a1, a2] = self.address.to_be_bytes();
        let [c1, c2] = self.count.to_be_bytes();
        // The length counts the unit id and the five bytes of the PDU.
        [
            t1,
            t2,
            0,
            0,
            0,
            6,
            self.unit,
            self.table.function(),
            a1,
            a2,
            c1,
            c2,
        ]
    }
}

/// What a read returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Data {
    Registers(Vec<u16>),
    Bits(Vec<bool>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Frame {
    transaction: u16,
    unit: u8,
    pdu: [u8; 253],
    len: usize,
}

impl Frame {
    fn pdu(&self) -> &[u8] {
        &self.pdu[..self.len]
    }
}

/// Why an answer is not data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The device understood the request and refused it, with this exception code.
    Exception(u8),
    /// The bytes are not a valid answer to this request.
    Malformed,
}

#[derive(Debug)]
pub(crate) enum FrameError {
    Io,
    Malformed,
}

/// Reads one frame. The length field is checked before anything is allocated for it.
pub(crate) async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Frame, FrameError> {
    let mut head = [0u8; 7];
    reader
        .read_exact(&mut head)
        .await
        .map_err(|_| FrameError::Io)?;
    let length = usize::from(u16::from_be_bytes([head[4], head[5]]));
    // Protocol id 0; a PDU holds at least a function code and at most 253 bytes.
    if head[2] != 0 || head[3] != 0 || !(2..=254).contains(&length) {
        return Err(FrameError::Malformed);
    }
    let mut frame = Frame {
        transaction: u16::from_be_bytes([head[0], head[1]]),
        unit: head[6],
        pdu: [0; 253],
        len: length - 1,
    };
    reader
        .read_exact(&mut frame.pdu[..length - 1])
        .await
        .map_err(|_| FrameError::Io)?;
    Ok(frame)
}

/// Checks an answer against the request it should answer and unpacks it.
pub(crate) fn parse(request: &Request, frame: &Frame) -> Result<Data, Failure> {
    if frame.transaction != request.transaction || frame.unit != request.unit {
        return Err(Failure::Malformed);
    }
    let pdu = frame.pdu();
    let function = request.table.function();
    match pdu {
        [f, code] if *f == function | 0x80 => Err(Failure::Exception(*code)),
        [f, count, data @ ..] if *f == function => {
            let count = usize::from(*count);
            let wanted = usize::from(request.count);
            let expected = if request.table.is_bits() {
                wanted.div_ceil(8)
            } else {
                wanted * 2
            };
            if count != expected || data.len() != expected {
                return Err(Failure::Malformed);
            }
            if request.table.is_bits() {
                let bits = (0..wanted)
                    .map(|i| data[i / 8] >> (i % 8) & 1 == 1)
                    .collect();
                Ok(Data::Bits(bits))
            } else {
                let words = data
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_be_bytes(*pair))
                    .collect();
                Ok(Data::Registers(words))
            }
        }
        _ => Err(Failure::Malformed),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    fn request(table: Table, address: u16, count: u16) -> Request {
        Request {
            transaction: 0x0001,
            unit: 0x11,
            table,
            address,
            count,
        }
    }

    fn answer(request: &Request, pdu: &[u8]) -> Frame {
        let mut frame = Frame {
            transaction: request.transaction,
            unit: request.unit,
            pdu: [0; 253],
            len: pdu.len(),
        };
        frame.pdu[..pdu.len()].copy_from_slice(pdu);
        frame
    }

    // The example of the Modbus application protocol specification: unit 0x11, read three
    // holding registers from address 0x006B.
    #[test]
    fn encodes_the_specification_example() {
        let bytes = request(Table::Holding, 0x006b, 3).encode();
        assert_eq!(
            bytes,
            [
                0x00, 0x01, 0x00, 0x00, 0x00, 0x06, 0x11, 0x03, 0x00, 0x6b, 0x00, 0x03
            ]
        );
    }

    #[test]
    fn each_table_has_its_function_code() {
        let codes: Vec<u8> = [Table::Coils, Table::Discrete, Table::Holding, Table::Input]
            .map(|table| request(table, 0, 1).encode()[7])
            .to_vec();
        assert_eq!(codes, [1, 2, 3, 4]);
        // No other function code can be produced from a request.
        assert!(Table::parse("write").is_none());
    }

    #[test]
    fn unpacks_registers_and_bits() {
        let r = request(Table::Holding, 0x6b, 3);
        let frame = answer(&r, &[0x03, 0x06, 0x02, 0x2b, 0x00, 0x00, 0x00, 0x64]);
        assert_eq!(
            parse(&r, &frame),
            Ok(Data::Registers(vec![0x022b, 0x0000, 0x0064]))
        );

        let r = request(Table::Coils, 19, 19);
        let frame = answer(&r, &[0x01, 0x03, 0xcd, 0x6b, 0x05]);
        let Ok(Data::Bits(bits)) = parse(&r, &frame) else {
            panic!("not bits");
        };
        assert_eq!(bits.len(), 19);
        assert_eq!(
            &bits[..8],
            [true, false, true, true, false, false, true, true]
        );
        assert_eq!(&bits[16..], [true, false, true]);
    }

    #[test]
    fn an_exception_is_told_apart_from_garbage() {
        let r = request(Table::Input, 0, 1);
        assert_eq!(
            parse(&r, &answer(&r, &[0x84, 0x02])),
            Err(Failure::Exception(2))
        );
        // The exception of another function is not an answer to this request.
        assert_eq!(
            parse(&r, &answer(&r, &[0x83, 0x02])),
            Err(Failure::Malformed)
        );
        assert_eq!(parse(&r, &answer(&r, &[0x84])), Err(Failure::Malformed));
        assert_eq!(
            parse(&r, &answer(&r, &[0x84, 0x02, 0x00])),
            Err(Failure::Malformed)
        );
    }

    #[test]
    fn refuses_an_answer_that_does_not_fit_the_request() {
        let r = request(Table::Holding, 0, 2);
        // Wrong byte count, too little data, too much data, another function.
        for pdu in [
            &[0x03, 0x02, 0x00, 0x01][..],
            &[0x03, 0x04, 0x00, 0x01],
            &[0x03, 0x04, 0x00, 0x01, 0x00, 0x02, 0x00],
            &[0x04, 0x04, 0x00, 0x01, 0x00, 0x02],
            &[],
        ] {
            assert_eq!(parse(&r, &answer(&r, pdu)), Err(Failure::Malformed));
        }
        let mut other = answer(&r, &[0x03, 0x04, 0, 1, 0, 2]);
        other.transaction ^= 1;
        assert_eq!(parse(&r, &other), Err(Failure::Malformed));
        let mut other = answer(&r, &[0x03, 0x04, 0, 1, 0, 2]);
        other.unit ^= 1;
        assert_eq!(parse(&r, &other), Err(Failure::Malformed));
    }

    async fn frame_of(bytes: &[u8]) -> Result<Frame, FrameError> {
        let mut reader = bytes;
        read_frame(&mut reader).await
    }

    #[tokio::test]
    async fn reads_a_frame_and_refuses_a_bad_header() {
        let good = [0, 1, 0, 0, 0, 5, 0x11, 0x03, 0x02, 0x00, 0x01];
        let frame = frame_of(&good).await.unwrap();
        assert_eq!((frame.transaction, frame.unit), (1, 0x11));
        assert_eq!(frame.pdu(), [0x03, 0x02, 0x00, 0x01]);

        // Protocol id not 0 (an HTTP answer, for one), a length of 0, 1 and 255.
        for head in [
            *b"HTTP/1.",
            [0, 1, 0, 0, 0, 0, 1],
            [0, 1, 0, 0, 0, 1, 1],
            [0, 1, 0, 0, 0, 255, 1],
            [0, 1, 0, 1, 0, 3, 1],
        ] {
            assert!(matches!(frame_of(&head).await, Err(FrameError::Malformed)));
        }
    }

    #[tokio::test]
    async fn a_short_stream_is_an_io_error() {
        assert!(matches!(frame_of(&[0, 1, 0]).await, Err(FrameError::Io)));
        let cut = [0, 1, 0, 0, 0, 5, 0x11, 0x03];
        assert!(matches!(frame_of(&cut).await, Err(FrameError::Io)));
    }
}
