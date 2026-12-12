//! Turns registers into numbers.
//!
//! Devices disagree on how a 32-bit value is laid out in 16-bit registers, so both orders
//! are chosen per read. Take the value 0x12345678 as the registers `[0x1234, 0x5678]`:
//!
//! | byte order | word order | registers | bytes on the wire |
//! |---|---|---|---|
//! | big | big | `[0x1234, 0x5678]` | 12 34 56 78 |
//! | big | little | `[0x5678, 0x1234]` | 56 78 12 34 |
//! | little | big | `[0x3412, 0x7856]` | 34 12 78 56 |
//! | little | little | `[0x7856, 0x3412]` | 78 56 34 12 |

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DataType {
    U16,
    I16,
    U32,
    I32,
    F32,
}

impl DataType {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "u16" => Some(Self::U16),
            "i16" => Some(Self::I16),
            "u32" => Some(Self::U32),
            "i32" => Some(Self::I32),
            "f32" => Some(Self::F32),
            _ => None,
        }
    }

    /// How many registers one value takes.
    pub(crate) fn words(self) -> usize {
        match self {
            Self::U16 | Self::I16 => 1,
            Self::U32 | Self::I32 | Self::F32 => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    Big,
    Little,
}

impl Order {
    pub(crate) fn parse(name: Option<&str>) -> Option<Self> {
        match name {
            None | Some("big") => Some(Self::Big),
            Some("little") => Some(Self::Little),
            Some(_) => None,
        }
    }
}

/// How a value is laid out. The default is the one the specification describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) bytes: Order,
    pub(crate) words: Order,
}

/// Decodes consecutive values. `registers` must hold a whole number of values.
pub(crate) fn decode(registers: &[u16], kind: DataType, layout: Layout) -> Vec<f64> {
    let register = |word: u16| match layout.bytes {
        Order::Big => word,
        Order::Little => word.swap_bytes(),
    };
    registers
        .chunks_exact(kind.words())
        .map(|chunk| match kind {
            DataType::U16 => f64::from(register(chunk[0])),
            DataType::I16 => f64::from(register(chunk[0]) as i16),
            DataType::U32 | DataType::I32 | DataType::F32 => {
                let (high, low) = match layout.words {
                    Order::Big => (chunk[0], chunk[1]),
                    Order::Little => (chunk[1], chunk[0]),
                };
                let bits = u32::from(register(high)) << 16 | u32::from(register(low));
                match kind {
                    DataType::U32 => f64::from(bits),
                    DataType::I32 => f64::from(bits as i32),
                    _ => f64::from(f32::from_bits(bits)),
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn layout(bytes: Order, words: Order) -> Layout {
        Layout { bytes, words }
    }
    const STANDARD: Layout = layout(Order::Big, Order::Big);

    #[test]
    fn sixteen_bit_values_in_both_byte_orders() {
        assert_eq!(decode(&[0x0102], DataType::U16, STANDARD), [258.0]);
        let swapped = layout(Order::Little, Order::Big);
        assert_eq!(decode(&[0x0102], DataType::U16, swapped), [513.0]);
        assert_eq!(decode(&[0xffff], DataType::I16, STANDARD), [-1.0]);
        assert_eq!(decode(&[0x8000], DataType::I16, STANDARD), [-32768.0]);
        assert_eq!(decode(&[0x8000], DataType::U16, STANDARD), [32768.0]);
    }

    #[test]
    fn the_four_layouts_of_a_32_bit_value() {
        let value = 0x1234_5678_u32 as f64;
        let cases = [
            (Order::Big, Order::Big, [0x1234, 0x5678]),
            (Order::Big, Order::Little, [0x5678, 0x1234]),
            (Order::Little, Order::Big, [0x3412, 0x7856]),
            (Order::Little, Order::Little, [0x7856, 0x3412]),
        ];
        for (bytes, words, registers) in cases {
            let found = decode(&registers, DataType::U32, layout(bytes, words));
            assert_eq!(found, [value], "{bytes:?} {words:?}");
        }
    }

    #[test]
    fn a_wrong_guess_gives_a_different_number() {
        // The reason both orders are settings: reading the wrong one is silent.
        let registers = [0x1234, 0x5678];
        let right = decode(&registers, DataType::U32, STANDARD);
        let wrong = decode(&registers, DataType::U32, layout(Order::Big, Order::Little));
        assert_ne!(right, wrong);
        assert_eq!(wrong, [f64::from(0x5678_1234_u32)]);
    }

    #[test]
    fn signed_and_floating_point_values() {
        assert_eq!(decode(&[0xffff, 0xfffe], DataType::I32, STANDARD), [-2.0]);
        assert_eq!(
            decode(&[0x8000, 0x0000], DataType::I32, STANDARD),
            [-2147483648.0]
        );
        // 24.5 is 0x41C4_0000 as a 32-bit float.
        assert_eq!(decode(&[0x41c4, 0x0000], DataType::F32, STANDARD), [24.5]);
        assert_eq!(
            decode(
                &[0x0000, 0x41c4],
                DataType::F32,
                layout(Order::Big, Order::Little)
            ),
            [24.5]
        );
        assert_eq!(
            decode(
                &[0xc441, 0x0000],
                DataType::F32,
                layout(Order::Little, Order::Big)
            ),
            [24.5]
        );
        // -0.5 is 0xBF00_0000.
        assert_eq!(decode(&[0xbf00, 0x0000], DataType::F32, STANDARD), [-0.5]);
    }

    #[test]
    fn several_values_are_decoded_in_turn() {
        let found = decode(&[0, 1, 0, 2, 0xffff, 0xffff], DataType::U32, STANDARD);
        assert_eq!(found, [1.0, 2.0, f64::from(u32::MAX)]);
        assert!(decode(&[], DataType::U16, STANDARD).is_empty());
    }

    #[test]
    fn not_a_number_survives_decoding() {
        let found = decode(&[0x7fc0, 0x0000], DataType::F32, STANDARD);
        assert!(found[0].is_nan());
    }

    #[test]
    fn names_are_parsed_or_refused() {
        assert_eq!(Order::parse(None), Some(Order::Big));
        assert_eq!(Order::parse(Some("little")), Some(Order::Little));
        assert_eq!(Order::parse(Some("middle")), None);
        assert_eq!(DataType::parse("f32"), Some(DataType::F32));
        assert_eq!(DataType::parse("f64"), None);
    }
}
