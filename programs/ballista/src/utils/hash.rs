//! Direct `sol_sha256` wrappers for SBF and `solana-sha256-hasher` fallbacks for host tests.
//!
//! Calling `sol_sha256` directly on `target_os = "solana"` avoids linking software SHA-256 into
//! the SBF binary and lets multi-slice inputs (Merkle steps, token authority snapshots, and
//! `callee_set_hash`) hash without intermediate buffer copies.

use ballista_common::template::MAX_CPI_DESCRIPTORS;

/// C-layout slice descriptor matching Solana's `sol_sha256` ABI (`SolBytes`).
#[cfg(target_os = "solana")]
#[repr(C)]
#[derive(Clone, Copy)]
struct SolSlice {
    ptr: *const u8,
    len: u64,
}

#[cfg(target_os = "solana")]
impl SolSlice {
    #[inline(always)]
    const fn from_slice(bytes: &[u8]) -> Self {
        Self {
            ptr: bytes.as_ptr(),
            len: bytes.len() as u64,
        }
    }
}

/// SHA-256 of a single contiguous byte slice.
#[inline(always)]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    #[cfg(target_os = "solana")]
    {
        let input = SolSlice::from_slice(bytes);
        let mut digest = [0u8; 32];
        // SAFETY: `input` points to `bytes` which is valid for `bytes.len()` bytes, and `digest`
        // is a valid 32-byte output buffer.
        unsafe {
            pinocchio::syscalls::sol_sha256(
                (&input as *const SolSlice).cast(),
                1,
                digest.as_mut_ptr(),
            );
        }
        digest
    }
    #[cfg(not(target_os = "solana"))]
    {
        solana_sha256_hasher::hash(bytes).to_bytes()
    }
}

/// SHA-256 of two concatenated byte slices without copying them together (used by Merkle proofs).
#[inline(always)]
pub fn sha256_pair(a: &[u8], b: &[u8]) -> [u8; 32] {
    #[cfg(target_os = "solana")]
    {
        let inputs = [SolSlice::from_slice(a), SolSlice::from_slice(b)];
        let mut digest = [0u8; 32];
        // SAFETY: both `SolSlice` descriptors point to live borrowed slices and `digest` is 32B.
        unsafe {
            pinocchio::syscalls::sol_sha256(inputs.as_ptr().cast(), 2, digest.as_mut_ptr());
        }
        digest
    }
    #[cfg(not(target_os = "solana"))]
    {
        solana_sha256_hasher::hashv(&[a, b]).to_bytes()
    }
}

/// SHA-256 of three concatenated byte slices without copying (used by `PC_TOKEN_AUTHORITY_UNCHANGED`).
#[inline(always)]
pub fn sha256_slices3(a: &[u8], b: &[u8], c: &[u8]) -> [u8; 32] {
    #[cfg(target_os = "solana")]
    {
        let inputs = [
            SolSlice::from_slice(a),
            SolSlice::from_slice(b),
            SolSlice::from_slice(c),
        ];
        let mut digest = [0u8; 32];
        // SAFETY: all three `SolSlice` descriptors point to live borrowed slices and `digest` is 32B.
        unsafe {
            pinocchio::syscalls::sol_sha256(inputs.as_ptr().cast(), 3, digest.as_mut_ptr());
        }
        digest
    }
    #[cfg(not(target_os = "solana"))]
    {
        solana_sha256_hasher::hashv(&[a, b, c]).to_bytes()
    }
}

/// SHA-256 of a slice list (up to `MAX_CPI_DESCRIPTORS + 1 = 65` entries for `callee_set_hash`).
/// Kept out of line so its 1 KiB descriptor array gets its own stack frame.
#[inline(never)]
pub fn sha256_slice_list(slices: &[&[u8]]) -> [u8; 32] {
    const MAX_STACK_SLICES: usize = MAX_CPI_DESCRIPTORS + 1;
    #[cfg(target_os = "solana")]
    {
        if slices.len() <= MAX_STACK_SLICES {
            let mut inputs = [SolSlice {
                ptr: core::ptr::null(),
                len: 0,
            }; MAX_STACK_SLICES];
            for (dst, &src) in inputs.iter_mut().zip(slices.iter()) {
                *dst = SolSlice::from_slice(src);
            }
            let mut digest = [0u8; 32];
            // SAFETY: the first `slices.len()` entries point to live slices and `digest` is 32B.
            unsafe {
                pinocchio::syscalls::sol_sha256(
                    inputs.as_ptr().cast(),
                    slices.len() as u64,
                    digest.as_mut_ptr(),
                );
            }
            return digest;
        }
        // Fallback for callers beyond 65 slices: flatten once.
        let total: usize = slices.iter().map(|s| s.len()).sum();
        let mut buf = Vec::with_capacity(total);
        for s in slices {
            buf.extend_from_slice(s);
        }
        sha256(&buf)
    }
    #[cfg(not(target_os = "solana"))]
    {
        let _ = MAX_STACK_SLICES;
        solana_sha256_hasher::hashv(slices).to_bytes()
    }
}

/// Fast 4×`u64` constant-size pubkey equality without `bcmp` calls or `unsafe`.
#[inline(always)]
pub fn pubkey_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let w0 = u64::from_ne_bytes([a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]])
        ^ u64::from_ne_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
    let w1 = u64::from_ne_bytes([a[8], a[9], a[10], a[11], a[12], a[13], a[14], a[15]])
        ^ u64::from_ne_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]);
    let w2 = u64::from_ne_bytes([a[16], a[17], a[18], a[19], a[20], a[21], a[22], a[23]])
        ^ u64::from_ne_bytes([b[16], b[17], b[18], b[19], b[20], b[21], b[22], b[23]]);
    let w3 = u64::from_ne_bytes([a[24], a[25], a[26], a[27], a[28], a[29], a[30], a[31]])
        ^ u64::from_ne_bytes([b[24], b[25], b[26], b[27], b[28], b[29], b[30], b[31]]);
    (w0 | w1 | w2 | w3) == 0
}
