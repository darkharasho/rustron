//! Randomness for `crypto.getRandomValues` and `crypto.randomUUID`:
//! `randomBytes(n)` is `n` bytes from the OS's secure random source.

use super::{OpError, OpRegistry, OpState, OpValue};

/// More than any caller needs at once (`getRandomValues` takes at most 65536 bytes).
const MAX_RANDOM_BYTES: f64 = (1u64 << 31) as f64;

pub(super) fn register(registry: &mut OpRegistry) {
    registry.sync("randomBytes", random_bytes);
}

fn random_bytes(_: &mut OpState, args: Vec<OpValue>) -> Result<OpValue, OpError> {
    let n = match args.first() {
        Some(OpValue::Number(n)) if n.fract() == 0.0 && (0.0..=MAX_RANDOM_BYTES).contains(n) => {
            *n as usize
        }
        _ => {
            return Err(OpError::with_code(
                "ERR_OUT_OF_RANGE",
                "randomBytes(n): n must be an integer from 0 to 2^31",
            ))
        }
    };
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).map_err(|e| OpError {
        message: format!("the OS random source failed: {e}"),
        ..OpError::default()
    })?;
    Ok(OpValue::Bytes(bytes))
}
