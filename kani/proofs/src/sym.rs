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
