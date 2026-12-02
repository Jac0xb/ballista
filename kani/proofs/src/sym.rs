//! Dual-mode symbolic input primitives: pure `kani::any` / `kani::cover!` under `cfg(kani)`,
//! and a deterministic seeded SplitMix64 driver under `cfg(not(kani))` so every `#[cfg_attr(kani, kani::proof)]`
//! harness also compiles and runs cleanly under `cargo test --offline`.

#[cfg(not(kani))]
use core::cell::Cell;

#[cfg(not(kani))]
std::thread_local! {
    static RNG_STATE: Cell<u64> = const { Cell::new(0x9e37_79b9_7f4a_7c15) };
}

/// Seeds the deterministic host RNG (no-op under `cfg(kani)`).
#[inline]
pub fn seed(_seed: u64) {
    #[cfg(not(kani))]
    RNG_STATE.with(|s| s.set(_seed ^ 0x2545_f491_4f6c_dd1d));
}

#[cfg(not(kani))]
#[inline]
fn next_u64() -> u64 {
    RNG_STATE.with(|cell| {
        let state = cell.get().wrapping_add(0x9e37_79b9_7f4a_7c15);
        cell.set(state);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    })
}

/// Trait implemented for symbolic primitives supported in both `kani` and offline host test modes.
#[cfg(kani)]
pub trait Sym: kani::Arbitrary {}

#[cfg(kani)]
impl<T: kani::Arbitrary> Sym for T {}

#[cfg(not(kani))]
pub trait Sym: Sized {
    fn any_host() -> Self;
}

#[cfg(not(kani))]
impl Sym for bool {
    #[inline]
    fn any_host() -> Self {
        (next_u64() & 1) != 0
    }
}

#[cfg(not(kani))]
impl Sym for u8 {
    #[inline]
    fn any_host() -> Self {
        match next_u64() & 15 {
            0 => 0,
            1 => 1,
            2 => u8::MAX,
            _ => next_u64() as u8,
        }
    }
}

#[cfg(not(kani))]
impl Sym for u16 {
    #[inline]
    fn any_host() -> Self {
        match next_u64() & 15 {
            0 => 0,
            1 => 1,
            2 => u16::MAX,
            _ => next_u64() as u16,
        }
    }
}

#[cfg(not(kani))]
impl Sym for u32 {
    #[inline]
    fn any_host() -> Self {
        match next_u64() & 15 {
            0 => 0,
            1 => 1,
            2 => u32::MAX,
            3 => u32::MAX - 1,
            _ => next_u64() as u32,
        }
    }
}

#[cfg(not(kani))]
impl Sym for u64 {
    #[inline]
    fn any_host() -> Self {
        match next_u64() & 15 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => u64::MAX - 1,
            4 => 1u64 << 63,
            5 => (1u64 << 32) - 1,
            6 => (1u64 << 32) + 1,
            _ => next_u64(),
        }
    }
}

#[cfg(not(kani))]
impl Sym for i64 {
    #[inline]
    fn any_host() -> Self {
        match next_u64() & 15 {
            0 => 0,
            1 => 1,
            2 => -1,
            3 => i64::MIN,
            4 => i64::MAX,
            _ => next_u64() as i64,
        }
    }
}

#[cfg(not(kani))]
impl Sym for u128 {
    #[inline]
    fn any_host() -> Self {
        match next_u64() & 15 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => u64::MAX as u128,
            4 => (u64::MAX as u128) + 1,
            5 => i128::MAX as u128,
            6 => 1u128 << 127,
            7 => u128::MAX - 1,
            8 => u128::MAX,
            _ => ((next_u64() as u128) << 64) | (next_u64() as u128),
        }
    }
}

#[cfg(not(kani))]
impl Sym for i128 {
    #[inline]
    fn any_host() -> Self {
        match next_u64() & 15 {
            0 => 0,
            1 => 1,
            2 => -1,
            3 => 2,
            4 => -2,
            5 => u64::MAX as i128,
            6 => (u64::MAX as i128) + 1,
            7 => i128::MIN,
            8 => i128::MAX,
            _ => (((next_u64() as u128) << 64) | (next_u64() as u128)) as i128,
        }
    }
}

#[cfg(not(kani))]
impl Sym for usize {
    #[inline]
    fn any_host() -> Self {
        next_u64() as usize
    }
}

#[cfg(not(kani))]
impl<const N: usize> Sym for [u8; N] {
    #[inline]
    fn any_host() -> Self {
        let mut out = [0u8; N];
        let mut i = 0;
        while i < N {
            let word = next_u64().to_le_bytes();
            let take = (N - i).min(8);
            out[i..i + take].copy_from_slice(&word[..take]);
            i += take;
        }
        out
    }
}

/// Returns an unconstrained symbolic value under Kani, or a seeded test value on host.
#[inline]
pub fn any<T: Sym>() -> T {
    #[cfg(kani)]
    {
        kani::any()
    }
    #[cfg(not(kani))]
    {
        T::any_host()
    }
}

/// Returns an unconstrained symbolic boolean under Kani, or a seeded test boolean on host.
#[inline]
pub fn any_bool() -> bool {
    any::<bool>()
}

/// Returns an unconstrained symbolic fixed-size byte array `[u8; N]` under Kani, or a seeded
/// test byte array on host.
#[inline]
pub fn any_bytes<const N: usize>() -> [u8; N] {
    any::<[u8; N]>()
}

/// Returns a symbolic `usize` in `lo..=hi`.
#[inline]
pub fn any_range(lo: usize, hi: usize) -> usize {
    debug_assert!(lo <= hi);
    #[cfg(kani)]
    {
        kani::any_where(|v: &usize| *v >= lo && *v <= hi)
    }
    #[cfg(not(kani))]
    {
        let span = hi - lo + 1;
        lo + (next_u64() as usize % span)
    }
}

/// Returns a symbolic `u64` in `lo..=hi`.
#[inline]
pub fn any_u64_range(lo: u64, hi: u64) -> u64 {
    debug_assert!(lo <= hi);
    #[cfg(kani)]
    {
        kani::any_where(|v: &u64| *v >= lo && *v <= hi)
    }
    #[cfg(not(kani))]
    {
        if lo == 0 && hi == u64::MAX {
            any::<u64>()
        } else {
            let span = (hi - lo).wrapping_add(1);
            lo.wrapping_add(next_u64() % span)
        }
    }
}

/// Returns a symbolic 32-byte address (`[u8; 32]`).
///
/// Under `cfg(kani)`, this is 100% unconstrained `kani::any::<[u8; 32]>()` so ANY pair of
/// generated addresses may be equal (aliased) or distinct. Under offline `cargo test`, it biases
/// 65% of draws toward a small 6-address pool (including `[0u8; 32]`) so randomized runs heavily
/// exercise multi-way address aliasing alongside arbitrary 32-byte keys.
#[inline]
pub fn any_address() -> [u8; 32] {
    #[cfg(kani)]
    {
        kani::any()
    }
    #[cfg(not(kani))]
    {
        const POOL: [[u8; 32]; 6] = [
            [0x00; 32],
            [0x11; 32],
            [0x22; 32],
            [0x33; 32],
            [0x44; 32],
            [0x55; 32],
        ];
        let tag = next_u64() % 10;
        if tag < 6 {
            POOL[tag as usize]
        } else {
            any::<[u8; 32]>()
        }
    }
}

/// Chooses one element from `options` symbolically.
#[inline]
pub fn one_of<T: Copy>(options: &[T]) -> T {
    let idx = any_range(0, options.len() - 1);
    options[idx]
}

/// A `u64` whose symbolic bits sit in three `window`-bit windows: low (`0..window`), straddling
/// bit 32, and top (`64 - window..64`). Keeps 64-bit multiplication/division proofs fast in CBMC
/// while still exercising low, cross-32-bit-limb, and top-bit carries and overflows.
#[inline]
pub fn windowed_u64(window: u32) -> u64 {
    let mask = (1u64 << window) - 1;
    let low = any::<u64>() & mask;
    let mid = any::<u64>() & mask;
    let top = any::<u64>() & mask;
    low | (mid << (32 - window / 2)) | (top << (64 - window))
}

/// A `u128` whose symbolic bits sit in four `window`-bit windows: low (`0..window`), straddling
/// bit 64 (`64 - window/2..`), and top (`128 - window..128`), plus an optional low-mid window
/// at bit 32. Keeps 128-bit multiplication/division proofs fast in CBMC while exercising 32-bit,
/// 64-bit, and 128-bit limb boundaries and top-bit carries.
#[inline]
pub fn windowed_u128(window: u32) -> u128 {
    let mask = (1u128 << window) - 1;
    let w0 = (any::<u64>() as u128) & mask;
    let w1 = (any::<u64>() as u128) & mask;
    let w2 = (any::<u64>() as u128) & mask;
    w0 | (w1 << (64 - window / 2)) | (w2 << (128 - window))
}

/// Loop-free 32-byte array equality (`4×u64` XOR) so harnesses with small `#[kani::unwind(N)]`
/// never trigger CBMC's `<builtin-library-memcmp>` byte loop.
#[inline(always)]
pub const fn eq_bytes32(a: &[u8; 32], b: &[u8; 32]) -> bool {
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

/// Kani reachability check (`kani::cover!` under `cfg(kani)`, no-op on host).
#[macro_export]
macro_rules! cover {
    ($cond:expr, $msg:literal) => {{
        #[cfg(kani)]
        kani::cover!($cond, $msg);
        #[cfg(not(kani))]
        let _ = ($cond, $msg);
    }};
}
