//! The decision of a condition node.

use serde_json::Value;

use crate::definition::Op;

/// Why a comparison could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotComparable;

/// Compares two values. Equality works on any JSON; ordering only on numbers, because an order
/// between text or structures would be a guess.
pub fn compare(left: &Value, op: Op, right: &Value) -> Result<bool, NotComparable> {
    match op {
        Op::Eq => Ok(equal(left, right)),
        Op::Ne => Ok(!equal(left, right)),
        _ => {
            let (Some(a), Some(b)) = (left.as_f64(), right.as_f64()) else {
                return Err(NotComparable);
            };
            Ok(match op {
                Op::Gt => a > b,
                Op::Gte => a >= b,
                Op::Lt => a < b,
                _ => a <= b,
            })
        }
    }
}

/// `1` and `1.0` are the same number; everything else is compared as JSON.
fn equal(left: &Value, right: &Value) -> bool {
    match (left.as_f64(), right.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => left == right,
    }
}
