//! Native-`mul64` integer arithmetic for `BVM2`: exact 256-bit `mul_div`, overflow-checked 128-bit
//! multiplication without compiler-rt `__multi3` calls, checked shifts, and powers of ten.

use super::execute::RunResult;
use crate::error::BallistaError;

/// `a × b` as `u64`s widened to 128 bits (`(high, low)`), using only native 32×32→64 wrapping
/// multiplies. Never lowers to compiler-rt's `__multi3` even under `overflow-checks = true`.
#[inline(always)]
pub fn mul64(a: u64, b: u64) -> (u64, u64) {
    const MASK: u64 = u32::MAX as u64;
    let (a1, a0) = (a >> 32, a & MASK);
    let (b1, b0) = (b >> 32, b & MASK);
    // Every factor is <= u32::MAX, so none of these four products can overflow u64.
    let p00 = a0.wrapping_mul(b0);
    let p01 = a0.wrapping_mul(b1);
    let p10 = a1.wrapping_mul(b0);
    let p11 = a1.wrapping_mul(b1);
    let middle = (p00 >> 32)
        .wrapping_add(p01 & MASK)
        .wrapping_add(p10 & MASK);
    let low = (p00 & MASK) | (middle << 32);
    let high = p11
        .wrapping_add(p01 >> 32)
        .wrapping_add(p10 >> 32)
        .wrapping_add(middle >> 32);
    (high, low)
}

#[inline(always)]
fn mul64_u128(a: u64, b: u64) -> u128 {
    let (hi, lo) = mul64(a, b);
    ((hi as u128) << 64) | (lo as u128)
}

/// The 256-bit product of `a` and `b`, as its high and low 128-bit halves: `(high, low)`.
/// Routes every 64×64→128 product through native [`mul64`] (zero `__multi3` calls).
pub fn full_product(a: u128, b: u128) -> (u128, u128) {
    const WORD: u128 = u64::MAX as u128;
    let (a_high, a_low) = ((a >> 64) as u64, a as u64);
    let (b_high, b_low) = ((b >> 64) as u64, b as u64);
    let low_low = mul64_u128(a_low, b_low);
    let low_high = mul64_u128(a_low, b_high);
    let high_low = mul64_u128(a_high, b_low);
    let high_high = mul64_u128(a_high, b_high);
    let middle = (low_low >> 64) + (low_high & WORD) + (high_low & WORD);
    let low = (low_low & WORD) | (middle << 64);
    let high = high_high + (low_high >> 64) + (high_low >> 64) + (middle >> 64);
    (high, low)
}

/// Overflow-checked `u128` multiplication using native [`mul64`] (zero `__multi3`).
#[inline(always)]
pub fn checked_mul_u128(a: u128, b: u128) -> RunResult<u128> {
    let (a_hi, a_lo) = ((a >> 64) as u64, a as u64);
    let (b_hi, b_lo) = ((b >> 64) as u64, b as u64);
    if a_hi != 0 && b_hi != 0 {
        return Err(BallistaError::ArithmeticOverflow.into());
    }
    let (p_hi, p_lo) = mul64(a_lo, b_lo);
    let (c1_hi, c1_lo) = if a_hi != 0 {
        mul64(a_hi, b_lo)
    } else {
        (0, 0)
    };
    let (c2_hi, c2_lo) = if b_hi != 0 {
        mul64(a_lo, b_hi)
    } else {
        (0, 0)
    };
    if c1_hi != 0 || c2_hi != 0 {
        return Err(BallistaError::ArithmeticOverflow.into());
    }
    let hi = p_hi
        .checked_add(c1_lo)
        .and_then(|v| v.checked_add(c2_lo))
        .ok_or(BallistaError::ArithmeticOverflow)?;
    Ok(((hi as u128) << 64) | (p_lo as u128))
}

/// Overflow-checked `i128` multiplication using native [`checked_mul_u128`] (zero `__multi3`).
#[inline(always)]
pub fn checked_mul_i128(a: i128, b: i128) -> RunResult<i128> {
    let neg = (a < 0) ^ (b < 0);
    let prod = checked_mul_u128(a.unsigned_abs(), b.unsigned_abs())?;
    if neg {
        const MIN_ABS: u128 = 1u128 << 127;
        if prod > MIN_ABS {
            return Err(BallistaError::ArithmeticOverflow.into());
        }
        Ok(prod.wrapping_neg() as i128)
    } else {
        if prod > i128::MAX as u128 {
            return Err(BallistaError::ArithmeticOverflow.into());
        }
        Ok(prod as i128)
    }
}

/// `a × b ÷ c` for three `u64`s, entirely in native 64-bit arithmetic.
#[inline(never)]
pub fn mul_div_u64(a: u64, b: u64, c: u64, round_up: bool) -> RunResult<u64> {
    if c == 0 {
        return Err(BallistaError::DivisionByZero.into());
    }
    let (high, low) = mul64(a, b);
    let (quotient, remainder) = if high == 0 {
        (low / c, low % c)
    } else if high < c {
        divlu(high, low, c)
    } else {
        return Err(BallistaError::ArithmeticOverflow.into());
    };
    if round_up && remainder != 0 {
        quotient
            .checked_add(1)
            .ok_or_else(|| BallistaError::ArithmeticOverflow.into())
    } else {
        Ok(quotient)
    }
}

/// `a × b ÷ c` over `u128`, with an exact 256-bit product via native [`mul64`] and Knuth D.
#[inline(never)]
pub fn mul_div_u128(a: u128, b: u128, c: u128, round_up: bool) -> RunResult<u128> {
    if c == 0 {
        return Err(BallistaError::DivisionByZero.into());
    }
    let (high, low) = if (a | b) >> 64 == 0 {
        (0, mul64_u128(a as u64, b as u64))
    } else {
        full_product(a, b)
    };
    let (quotient, inexact) = if high == 0 {
        if (low | c) >> 64 == 0 {
            let (low, c) = (low as u64, c as u64);
            ((low / c) as u128, round_up && low % c != 0)
        } else {
            let (q, r) = divide_wide(0, low, c);
            (q, round_up && r != 0)
        }
    } else if high < c {
        let (quotient, remainder) = divide_wide(high, low, c);
        (quotient, round_up && remainder != 0)
    } else {
        return Err(BallistaError::ArithmeticOverflow.into());
    };
    if inexact {
        quotient
            .checked_add(1)
            .ok_or_else(|| BallistaError::ArithmeticOverflow.into())
    } else {
        Ok(quotient)
    }
}

/// `(high × 2^64 + low) ÷ divisor` and remainder, given `high < divisor`.
/// Hacker's Delight's `divlu`: native 64-bit operations only.
#[inline(always)]
fn divlu(high: u64, low: u64, divisor: u64) -> (u64, u64) {
    debug_assert!(high < divisor, "the quotient must fit u64");
    const HALF: u64 = 1 << 32;
    const MASK: u64 = HALF - 1;
    let shift = divisor.leading_zeros();
    let divisor = divisor << shift;
    let (d1, d0) = (divisor >> 32, divisor & MASK);
    let n32 = if shift == 0 {
        high
    } else {
        (high << shift) | (low >> (64 - shift))
    };
    let n10 = low << shift;
    let (n1, n0) = (n10 >> 32, n10 & MASK);

    let mut q1 = n32 / d1;
    let mut rhat = n32.wrapping_sub(q1.wrapping_mul(d1));
    while q1 >= HALF || q1.wrapping_mul(d0) > (rhat << 32) | n1 {
        q1 -= 1;
        rhat += d1;
        if rhat >= HALF {
            break;
        }
    }
    let n21 = (n32 << 32)
        .wrapping_add(n1)
        .wrapping_sub(q1.wrapping_mul(divisor));
    let mut q0 = n21 / d1;
    rhat = n21.wrapping_sub(q0.wrapping_mul(d1));
    while q0 >= HALF || q0.wrapping_mul(d0) > (rhat << 32) | n0 {
        q0 -= 1;
        rhat += d1;
        if rhat >= HALF {
            break;
        }
    }
    let remainder = (n21 << 32)
        .wrapping_add(n0)
        .wrapping_sub(q0.wrapping_mul(divisor))
        >> shift;
    ((q1 << 32) | q0, remainder)
}

/// One 3-by-2 step of Knuth's Algorithm D with 64-bit digits.
#[inline(always)]
fn divide_3by2(rem: u128, digit: u64, divisor: u128) -> (u64, u128) {
    debug_assert!(rem < divisor, "the quotient digit must fit u64");
    let (d1, d0) = ((divisor >> 64) as u64, divisor as u64);
    let (r1, r0) = ((rem >> 64) as u64, rem as u64);
    let mut q = if r1 >= d1 {
        u64::MAX
    } else {
        divlu(r1, r0, d1).0
    };
    let (p1_hi, p1_lo) = mul64(q, d1);
    let (p0_hi, p0_lo) = mul64(q, d0);
    let (mid, carry) = p1_lo.overflowing_add(p0_hi);
    let mut top = p1_hi.wrapping_add(carry as u64);
    let mut bottom = ((mid as u128) << 64) | p0_lo as u128;
    let (n_top, n_bottom) = (r1, ((r0 as u128) << 64) | digit as u128);
    while top > n_top || (top == n_top && bottom > n_bottom) {
        q -= 1;
        let (b, borrow) = bottom.overflowing_sub(divisor);
        bottom = b;
        top -= borrow as u64;
    }
    (q, n_bottom.wrapping_sub(bottom))
}

/// `(high × 2^128 + low) ÷ divisor` and remainder, given `high < divisor`.
pub(crate) fn divide_wide(high: u128, low: u128, divisor: u128) -> (u128, u128) {
    debug_assert!(high < divisor, "the quotient must fit 128 bits");
    if divisor >> 64 == 0 {
        let divisor = divisor as u64;
        let (q1, remainder) = divlu(high as u64, (low >> 64) as u64, divisor);
        let (q0, remainder) = divlu(remainder, low as u64, divisor);
        let quotient = ((q1 as u128) << 64) | q0 as u128;
        return (quotient, remainder as u128);
    }
    let shift = ((divisor >> 64) as u64).leading_zeros();
    let divisor = divisor << shift;
    let high = if shift == 0 {
        high
    } else {
        (high << shift) | (low >> (128 - shift))
    };
    let low = low << shift;
    let (q1, remainder) = divide_3by2(high, (low >> 64) as u64, divisor);
    let (q0, remainder) = divide_3by2(remainder, low as u64, divisor);
    let quotient = ((q1 as u128) << 64) | q0 as u128;
    (quotient, remainder >> shift)
}

/// Unsigned 128-bit division/remainder via native 64-bit / Knuth D path (avoids `__udivti3`).
#[inline(always)]
pub fn div_rem_u128(a: u128, b: u128) -> RunResult<(u128, u128)> {
    if b == 0 {
        return Err(BallistaError::DivisionByZero.into());
    }
    if (a | b) >> 64 == 0 {
        let (a64, b64) = (a as u64, b as u64);
        Ok(((a64 / b64) as u128, (a64 % b64) as u128))
    } else {
        Ok(divide_wide(0, a, b))
    }
}

/// Signed 128-bit division/remainder via [`div_rem_u128`] (matches Rust truncating division and
/// rejects `i128::MIN / -1` with `ArithmeticOverflow`).
#[inline(always)]
pub fn div_rem_i128(a: i128, b: i128) -> RunResult<(i128, i128)> {
    if b == 0 {
        return Err(BallistaError::DivisionByZero.into());
    }
    if a == i128::MIN && b == -1 {
        return Err(BallistaError::ArithmeticOverflow.into());
    }
    let (uq, ur) = div_rem_u128(a.unsigned_abs(), b.unsigned_abs())?;
    let q = if (a < 0) ^ (b < 0) {
        uq.wrapping_neg() as i128
    } else {
        uq as i128
    };
    let r = if a < 0 {
        ur.wrapping_neg() as i128
    } else {
        ur as i128
    };
    Ok((q, r))
}

/// Checked `u64` left shift: fails with `ArithmeticOverflow` if any set bit would be shifted out.
#[inline(always)]
pub fn shl_u64(value: u64, bits: u64) -> RunResult<u64> {
    if bits >= 64 {
        if value != 0 {
            return Err(BallistaError::ArithmeticOverflow.into());
        }
        Ok(0)
    } else {
        let result = value << bits;
        if result >> bits != value {
            return Err(BallistaError::ArithmeticOverflow.into());
        }
        Ok(result)
    }
}

/// Logical `u64` right shift: shifts `>= 64` yield `0`.
#[inline(always)]
pub const fn shr_u64(value: u64, bits: u64) -> u64 {
    if bits >= 64 {
        0
    } else {
        value >> bits
    }
}

/// Checked `u128` left shift: fails with `ArithmeticOverflow` if any set bit would be shifted out.
#[inline(always)]
pub fn shl_u128(value: u128, bits: u64) -> RunResult<u128> {
    if bits >= 128 {
        if value != 0 {
            return Err(BallistaError::ArithmeticOverflow.into());
        }
        Ok(0)
    } else {
        let result = value << bits;
        if result >> bits != value {
            return Err(BallistaError::ArithmeticOverflow.into());
        }
        Ok(result)
    }
}

/// Logical `u128` right shift: shifts `>= 128` yield `0`.
#[inline(always)]
pub const fn shr_u128(value: u128, bits: u64) -> u128 {
    if bits >= 128 {
        0
    } else {
        value >> bits
    }
}

/// `10^0` through `10^38`, the largest power of ten a `u128` holds.
const POWERS_OF_TEN: [u128; 39] = {
    let mut table = [1u128; 39];
    let mut index = 1;
    while index < table.len() {
        table[index] = table[index - 1] * 10;
        index += 1;
    }
    table
};

/// `10^exp` as `u128` (`0..=38`).
#[inline(always)]
pub fn pow10_u128(exp: u64) -> RunResult<u128> {
    usize::try_from(exp)
        .ok()
        .and_then(|i| POWERS_OF_TEN.get(i))
        .copied()
        .ok_or_else(|| BallistaError::ArithmeticOverflow.into())
}

/// `10^exp` as `u64` (`0..=19`).
#[inline(always)]
pub fn pow10_u64(exp: u64) -> RunResult<u64> {
    if exp > 19 {
        return Err(BallistaError::ArithmeticOverflow.into());
    }
    Ok(POWERS_OF_TEN[exp as usize] as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processor::execute::RunError;

    fn err(error: BallistaError) -> RunError {
        error.into()
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn wide(&mut self) -> u128 {
            let value = ((self.next() as u128) << 64) | self.next() as u128;
            match self.next() % 4 {
                0 => value >> (self.next() % 128),
                1 => value,
                2 => value & u64::MAX as u128,
                _ => u128::MAX - (self.next() as u128),
            }
        }
    }

    fn slow_mul(a: u128, b: u128) -> (u128, u128) {
        let (mut high, mut low) = (0u128, 0u128);
        for bit in 0..128 {
            if b >> bit & 1 == 1 {
                let add_low = if bit == 0 { a } else { a << bit };
                let add_high = if bit == 0 { 0 } else { a >> (128 - bit) };
                let (sum, carry) = low.overflowing_add(add_low);
                low = sum;
                high = high + add_high + u128::from(carry);
            }
        }
        (high, low)
    }

    #[test]
    fn full_product_matches_shift_and_add() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..20_000 {
            let (a, b) = (rng.wide(), rng.wide());
            assert_eq!(full_product(a, b), slow_mul(a, b), "{a} × {b}");
        }
        assert_eq!(full_product(u128::MAX, u128::MAX), (u128::MAX - 1, 1));
        assert_eq!(full_product(u128::MAX, 1), (0, u128::MAX));
        assert_eq!(full_product(1 << 64, 1 << 64), (1, 0));
    }

    #[test]
    fn checked_mul_128_matches_rust() {
        let mut rng = Rng(0x55aa_1122_3344_5566);
        for _ in 0..20_000 {
            let a = rng.wide();
            let b = rng.wide();
            assert_eq!(
                checked_mul_u128(a, b),
                a.checked_mul(b).ok_or_else(|| err(BallistaError::ArithmeticOverflow))
            );
            let sa = a as i128;
            let sb = b as i128;
            assert_eq!(
                checked_mul_i128(sa, sb),
                sa.checked_mul(sb)
                    .ok_or_else(|| err(BallistaError::ArithmeticOverflow))
            );
        }
        assert_eq!(checked_mul_i128(i128::MIN, 1), Ok(i128::MIN));
        assert_eq!(
            checked_mul_i128(i128::MIN, -1),
            Err(err(BallistaError::ArithmeticOverflow))
        );
        assert_eq!(checked_mul_i128(1 << 64, -(1 << 63)), Ok(i128::MIN));
    }

    #[test]
    fn div_rem_128_matches_rust() {
        let mut rng = Rng(0x7777_8888_9999_aaaa);
        for _ in 0..20_000 {
            let a = rng.wide();
            let b = rng.wide().max(1);
            assert_eq!(div_rem_u128(a, b), Ok((a / b, a % b)));
            let sa = a as i128;
            let sb = b as i128;
            if sb != 0 && !(sa == i128::MIN && sb == -1) {
                assert_eq!(div_rem_i128(sa, sb), Ok((sa / sb, sa % sb)));
            }
        }
        assert_eq!(div_rem_u128(1, 0), Err(err(BallistaError::DivisionByZero)));
        assert_eq!(div_rem_i128(1, 0), Err(err(BallistaError::DivisionByZero)));
        assert_eq!(
            div_rem_i128(i128::MIN, -1),
            Err(err(BallistaError::ArithmeticOverflow))
        );
    }

    fn is_floor_division(a: u128, b: u128, c: u128, q: u128) -> bool {
        let (product_high, product_low) = slow_mul(a, b);
        let (qc_high, qc_low) = full_product(q, c);
        let (r_low, borrow) = product_low.overflowing_sub(qc_low);
        let Some(r_high) = product_high.checked_sub(qc_high + u128::from(borrow)) else {
            return false;
        };
        r_high == 0 && r_low < c
    }

    #[test]
    fn mul_div_is_the_exact_floor_or_ceiling() {
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        let mut wide_cases = 0;
        for _ in 0..50_000 {
            let (a, b) = (rng.wide(), rng.wide());
            let c = rng.wide().max(1);
            let (high, _) = full_product(a, b);
            match mul_div_u128(a, b, c, false) {
                Ok(q) => {
                    assert!(is_floor_division(a, b, c, q), "{a} × {b} ÷ {c} gave {q}");
                    let exact = full_product(q, c) == slow_mul(a, b);
                    let expected_ceiling = if exact {
                        Ok(q)
                    } else {
                        q.checked_add(1).ok_or(())
                    };
                    match (mul_div_u128(a, b, c, true), expected_ceiling) {
                        (Ok(ceiling), Ok(expected)) => assert_eq!(ceiling, expected),
                        (Err(error), Err(())) => {
                            assert_eq!(error, err(BallistaError::ArithmeticOverflow))
                        }
                        (got, expected) => {
                            panic!("ceiling of {a} × {b} ÷ {c}: {got:?} vs {expected:?}")
                        }
                    }
                    if high != 0 {
                        wide_cases += 1;
                    }
                }
                Err(error) => {
                    assert_eq!(error, err(BallistaError::ArithmeticOverflow));
                    assert!(high >= c, "{a} × {b} ÷ {c} overflowed but fits");
                    assert_eq!(
                        mul_div_u128(a, b, c, true),
                        Err(err(BallistaError::ArithmeticOverflow))
                    );
                }
            }
        }
        assert!(wide_cases > 1_000);
    }

    #[test]
    fn mul_div_u64_matches_u128_and_prover_counterexample() {
        let (a, b, c) = ((1u64 << 32) + 1, (1u64 << 32) - 1, 0xffff_ffff_0000_0001u64);
        assert_eq!(mul_div_u64(a, b, c, true), Ok(2));
        assert_eq!(mul_div_u64(a, b, c, false), Ok(1));

        let mut rng = Rng(0x1111_2222_3333_4444);
        for _ in 0..30_000 {
            let a = rng.next() >> (rng.next() % 64);
            let b = rng.next() >> (rng.next() % 64);
            let c = rng.next().max(1);
            let round_up = rng.next().is_multiple_of(2);
            let via_u128 = mul_div_u128(a as u128, b as u128, c as u128, round_up)
                .and_then(|q| u64::try_from(q).map_err(|_| err(BallistaError::ArithmeticOverflow)));
            assert_eq!(mul_div_u64(a, b, c, round_up), via_u128);
        }
        assert_eq!(mul_div_u64(0, u64::MAX, 7, true), Ok(0));
        assert_eq!(mul_div_u64(0, 0, 0, false), Err(err(BallistaError::DivisionByZero)));
    }

    #[test]
    fn shifts_and_pow10_cover_all_boundaries() {
        assert_eq!(shl_u64(1, 63), Ok(1 << 63));
        assert_eq!(shl_u64(2, 63), Err(err(BallistaError::ArithmeticOverflow)));
        assert_eq!(shl_u64(0, 500), Ok(0));
        assert_eq!(shl_u64(1, 64), Err(err(BallistaError::ArithmeticOverflow)));
        assert_eq!(shr_u64(0xabcd, 8), 0xab);
        assert_eq!(shr_u64(u64::MAX, 64), 0);

        assert_eq!(shl_u128(1, 127), Ok(1 << 127));
        assert_eq!(shl_u128(3, 127), Err(err(BallistaError::ArithmeticOverflow)));
        assert_eq!(shl_u128(0, 200), Ok(0));
        assert_eq!(shr_u128(u128::MAX, 128), 0);

        assert_eq!(pow10_u64(0), Ok(1));
        assert_eq!(pow10_u64(19), Ok(10_000_000_000_000_000_000));
        assert_eq!(pow10_u64(20), Err(err(BallistaError::ArithmeticOverflow)));

        assert_eq!(pow10_u128(0), Ok(1));
        assert_eq!(pow10_u128(38), Ok(10u128.pow(38)));
        assert_eq!(pow10_u128(39), Err(err(BallistaError::ArithmeticOverflow)));
    }
}
