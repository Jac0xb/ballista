//! Shared CVLR helpers for `BVM2` specifications.

use cvlr_pinocchio::nondet_address;

/// One of the listed values, chosen nondeterministically via a branch chain (no table lookup).
macro_rules! pick {
    ($first:expr $(, $rest:expr)* $(,)?) => {{
        let mut chosen = $first;
        $(
            if cvlr::nondet::nondet::<bool>() {
                chosen = $rest;
            }
        )*
        chosen
    }};
}
pub(crate) use pick;

/// Returns an unconstrained symbolic 32-byte address (`CVT_nondet_pubkey`), modeling **full
/// symbolic `Address` equality**: any two calls may yield equal (aliased) or distinct addresses.
#[inline(always)]
pub fn nondet_pubkey() -> [u8; 32] {
    nondet_address().to_bytes()
}

/// Word-aligned 4×`u64` equality comparison matching SBF load width.
#[inline(always)]
pub fn pubkey_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let w = |k: &[u8; 32], off: usize| -> u64 {
        u64::from_le_bytes([
            k[off],
            k[off + 1],
            k[off + 2],
            k[off + 3],
            k[off + 4],
            k[off + 5],
            k[off + 6],
            k[off + 7],
        ])
    };
    w(a, 0) == w(b, 0) && w(a, 8) == w(b, 8) && w(a, 16) == w(b, 16) && w(a, 24) == w(b, 24)
}

/// Returns `true` iff all 32 bytes are zero, read as four `u64` words.
#[inline(always)]
pub fn is_zero_pubkey(k: &[u8; 32]) -> bool {
    pubkey_eq(k, &[0u8; 32])
}

/// Word-aligned 4×`u64` equality comparison between `slice[off..off + 32]` and `pk`.
#[inline(always)]
pub fn slice32_eq_pubkey(slice: &[u8], off: usize, pk: &[u8; 32]) -> bool {
    if slice.len() < off + 32 {
        return false;
    }
    let w_slice = |o: usize| -> u64 {
        u64::from_le_bytes([
            slice[o],
            slice[o + 1],
            slice[o + 2],
            slice[o + 3],
            slice[o + 4],
            slice[o + 5],
            slice[o + 6],
            slice[o + 7],
        ])
    };
    let w_pk = |o: usize| -> u64 {
        u64::from_le_bytes([
            pk[o],
            pk[o + 1],
            pk[o + 2],
            pk[o + 3],
            pk[o + 4],
            pk[o + 5],
            pk[o + 6],
            pk[o + 7],
        ])
    };
    w_slice(off) == w_pk(0)
        && w_slice(off + 8) == w_pk(8)
        && w_slice(off + 16) == w_pk(16)
        && w_slice(off + 24) == w_pk(24)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_pubkey_helpers_match_slice_equality() {
        let a = [0x11; 32];
        let mut b = [0x11; 32];
        assert!(pubkey_eq(&a, &b));
        b[31] = 0x12;
        assert!(!pubkey_eq(&a, &b));
        assert!(is_zero_pubkey(&[0u8; 32]));
        assert!(!is_zero_pubkey(&a));
        assert_eq!(pick!(7u8, 8, 9), 7);
    }
}
