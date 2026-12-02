//! Thin `RunResult` adapters delegating all `BVM2` arithmetic to the `#![forbid(unsafe_code)]`
//! canonical implementation in `ballista_common::math`.

use ballista_common::math::{self as common_math, MathError};

use super::execute::{RunError, RunResult};
use crate::error::BallistaError;

#[inline(always)]
pub(crate) fn map_math_error(err: MathError) -> RunError {
    match err {
        MathError::DivisionByZero => BallistaError::DivisionByZero.into(),
        MathError::ArithmeticOverflow => BallistaError::ArithmeticOverflow.into(),
    }
}

/// Overflow-checked `u128` multiplication using native `mul64` (zero `__multi3`).
#[inline(always)]
pub fn checked_mul_u128(a: u128, b: u128) -> RunResult<u128> {
    common_math::checked_mul_u128(a, b).map_err(map_math_error)
}

/// Overflow-checked `i128` multiplication using native `checked_mul_u128` (zero `__multi3`).
#[inline(always)]
pub fn checked_mul_i128(a: i128, b: i128) -> RunResult<i128> {
    common_math::checked_mul_i128(a, b).map_err(map_math_error)
}

/// `a × b ÷ c` for three `u64`s, kept out of line to preserve SBF stack and code-size profile.
#[inline(never)]
pub fn mul_div_u64(a: u64, b: u64, c: u64, round_up: bool) -> RunResult<u64> {
    common_math::mul_div_u64(a, b, c, round_up).map_err(map_math_error)
}

/// `a × b ÷ c` over `u128`, kept out of line to preserve SBF stack and code-size profile.
#[inline(never)]
pub fn mul_div_u128(a: u128, b: u128, c: u128, round_up: bool) -> RunResult<u128> {
    common_math::mul_div_u128(a, b, c, round_up).map_err(map_math_error)
}

/// Unsigned 128-bit division/remainder via native 64-bit / Knuth D path (avoids `__udivti3`).
#[inline(always)]
pub fn div_rem_u128(a: u128, b: u128) -> RunResult<(u128, u128)> {
    common_math::div_rem_u128(a, b).map_err(map_math_error)
}

/// Signed 128-bit division/remainder via [`div_rem_u128`].
#[inline(always)]
pub fn div_rem_i128(a: i128, b: i128) -> RunResult<(i128, i128)> {
    common_math::div_rem_i128(a, b).map_err(map_math_error)
}

/// Checked `u64` left shift.
#[inline(always)]
pub fn shl_u64(value: u64, bits: u64) -> RunResult<u64> {
    common_math::shl_u64(value, bits).map_err(map_math_error)
}

/// Logical `u64` right shift.
#[inline(always)]
pub const fn shr_u64(value: u64, bits: u64) -> u64 {
    common_math::shr_u64(value, bits)
}

/// Checked `u128` left shift.
#[inline(always)]
pub fn shl_u128(value: u128, bits: u64) -> RunResult<u128> {
    common_math::shl_u128(value, bits).map_err(map_math_error)
}

/// Logical `u128` right shift.
#[inline(always)]
pub const fn shr_u128(value: u128, bits: u64) -> u128 {
    common_math::shr_u128(value, bits)
}

/// `10^exp` as `u128` (`0..=38`).
#[inline(always)]
pub fn pow10_u128(exp: u64) -> RunResult<u128> {
    common_math::pow10_u128(exp).map_err(map_math_error)
}

/// `10^exp` as `u64` (`0..=19`).
#[inline(always)]
pub fn pow10_u64(exp: u64) -> RunResult<u64> {
    common_math::pow10_u64(exp).map_err(map_math_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrappers_map_math_errors_to_ballista_errors() {
        assert_eq!(mul_div_u64(10, 20, 3, false), Ok(66));
        assert_eq!(mul_div_u64(10, 20, 3, true), Ok(67));
        assert_eq!(
            mul_div_u64(1, 1, 0, false),
            Err(BallistaError::DivisionByZero.into())
        );
        assert_eq!(
            mul_div_u128(u128::MAX, 2, 1, false),
            Err(BallistaError::ArithmeticOverflow.into())
        );
        assert_eq!(
            checked_mul_i128(i128::MIN, -1),
            Err(BallistaError::ArithmeticOverflow.into())
        );
        assert_eq!(
            div_rem_i128(i128::MIN, -1),
            Err(BallistaError::ArithmeticOverflow.into())
        );
        assert_eq!(
            pow10_u64(20),
            Err(BallistaError::ArithmeticOverflow.into())
        );
        assert_eq!(
            pow10_u128(39),
            Err(BallistaError::ArithmeticOverflow.into())
        );
    }
}
