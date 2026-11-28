//! Program-derived addresses, computed from the syscalls the runtime's own PDA syscalls are made
//! of.
//!
//! `sol_try_find_program_address` and `sol_create_program_address` charge 1,500 compute units for
//! every bump they try. One attempt is a SHA-256 of `seeds || bump || program id ||
//! "ProgramDerivedAddress"` and a check that the digest is not an ed25519 point, and both steps are
//! syscalls of their own: `sol_sha256` charges 85 units plus one per two bytes of each slice (at
//! least 10 per slice), and `sol_curve_validate_point` charges 159 for an Edwards point. Calling
//! them directly makes an attempt about a fifth as expensive and yields exactly the same address:
//! the runtime's PDA syscalls hash the same bytes and reject the digest on the same test, a
//! `CompressedEdwardsY` decompression.
//!
//! The preimage is one contiguous buffer hashed as a single slice. A slice costs at least 10 units
//! however short it is, so hashing the seeds, bump, program id and marker separately would cost
//! more than their bytes do. Only the bump byte changes between attempts.
use core::mem::MaybeUninit;

pub use ballista_common::template::{
    FEE_CONFIG_SEED, GRANT_SEED, TEMPLATE_SEED, VAULT_SEED,
};
use ballista_common::template::BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS;
use solana_address::Address;

/// The marker every PDA preimage ends with.
pub const PDA_MARKER: &[u8; 21] = b"ProgramDerivedAddress";
/// Longest seed a derivation accepts, as in `create_program_address`.
pub const MAX_SEED_LEN: usize = 32;
/// Most seeds a derivation accepts, the bump included, as in `create_program_address`.
pub const MAX_SEEDS: usize = 16;
/// The bytes after the seeds in a canonical search: the bump, the program id, and the marker.
pub const PREIMAGE_SUFFIX_LEN: usize = 1 + 32 + PDA_MARKER.len();
/// Room for any seed list `create_program_address` accepts.
pub const GENERAL_PREIMAGE_LEN: usize = preimage_capacity(MAX_SEEDS * MAX_SEED_LEN);

/// Buffer length for a preimage whose seeds total at most `seed_bytes` bytes.
pub const fn preimage_capacity(seed_bytes: usize) -> usize {
    seed_bytes + PREIMAGE_SUFFIX_LEN
}

/// The bytes a derivation hashes, built in place: the seeds, then (for a search) the bump, then
/// the program id and marker. The buffer is never zeroed; every byte hashed is written first.
pub struct Preimage<const N: usize> {
    bytes: MaybeUninit<[u8; N]>,
    /// Seed bytes written so far. `push_seed` keeps `seeds_len + PREIMAGE_SUFFIX_LEN <= N`.
    seeds_len: usize,
    seed_count: usize,
}

impl<const N: usize> Preimage<N> {
    const FITS_SUFFIX: () = assert!(N >= PREIMAGE_SUFFIX_LEN);

    #[inline(always)]
    pub fn new() -> Self {
        let () = Self::FITS_SUFFIX;
        Self {
            bytes: MaybeUninit::uninit(),
            seeds_len: 0,
            seed_count: 0,
        }
    }

    #[inline(always)]
    fn base(&mut self) -> *mut u8 {
        self.bytes.as_mut_ptr().cast()
    }

    /// Appends one seed, or returns `None` when `create_program_address` would refuse it: longer
    /// than `MAX_SEED_LEN`, or past `MAX_SEEDS`. Also `None` if the buffer is too small.
    ///
    /// Offsets here and in `seal` are bounded by `N`, so they add without overflow checks, which
    /// the release profile would otherwise emit for each sum.
    #[inline(always)]
    pub fn push_seed(&mut self, seed: &[u8]) -> Option<()> {
        let len = seed.len();
        if len > MAX_SEED_LEN
            || self.seed_count >= MAX_SEEDS
            || self.seeds_len.wrapping_add(len) > N - PREIMAGE_SUFFIX_LEN
        {
            return None;
        }
        // SAFETY: the checks above keep the write inside the buffer, and a borrowed seed cannot
        // overlap a buffer this value owns. Addresses (32 bytes) and bumps (1 byte) are copied at a
        // fixed size, which avoids a `sol_memcpy_` call; any other length goes through one.
        unsafe {
            let at = self.base().add(self.seeds_len);
            if len == MAX_SEED_LEN {
                at.cast::<[u8; MAX_SEED_LEN]>()
                    .write_unaligned(seed.as_ptr().cast::<[u8; MAX_SEED_LEN]>().read_unaligned());
            } else if len == 1 {
                at.write(*seed.as_ptr());
            } else {
                core::ptr::copy_nonoverlapping(seed.as_ptr(), at, len);
            }
        }
        self.seeds_len = self.seeds_len.wrapping_add(len);
        self.seed_count = self.seed_count.wrapping_add(1);
        Some(())
    }

    /// `Address::create_program_address(seeds, program_id)` for the seeds pushed so far, the bump
    /// among them: the address, or `None` when the digest lies on the curve.
    #[inline(always)]
    pub fn create(&mut self, program_id: &Address) -> Option<Address> {
        let len = self.seal(self.seeds_len, program_id);
        let input = HashInput::new(self.base(), len);
        let mut digest = [0u8; 32];
        // SAFETY: the seeds, program id and marker fill the first `len` bytes.
        unsafe { input.off_curve(&mut digest) }.then(|| Address::new_from_array(digest))
    }

    /// `Address::try_find_program_address(seeds, program_id)` for the seeds pushed so far: the
    /// first bump from 255 down whose address is off the curve. Like the runtime it stops at 1 and
    /// never tries 0, and finds nothing when the bump would be a seventeenth seed.
    #[inline(always)]
    pub fn find(&mut self, program_id: &Address) -> Option<(Address, u8)> {
        if self.seed_count >= MAX_SEEDS {
            return None;
        }
        let bump_at = self.seeds_len;
        let len = self.seal(bump_at.wrapping_add(1), program_id);
        let base = self.base();
        let input = HashInput::new(base, len);
        let mut digest = [0u8; 32];
        let mut bump = u8::MAX as u64;
        loop {
            // SAFETY: `bump_at < len <= N`. Once the bump is written the seeds, bump, program id
            // and marker fill the first `len` bytes.
            let off_curve = unsafe {
                base.add(bump_at).write(bump as u8);
                input.off_curve(&mut digest)
            };
            if off_curve {
                return Some((Address::new_from_array(digest), bump as u8));
            }
            bump -= 1;
            if bump == 0 {
                return None;
            }
        }
    }

    /// Writes the program id and marker at `at`, which is at most `seeds_len + 1`, and returns
    /// where they end: the preimage's length.
    #[inline(always)]
    fn seal(&mut self, at: usize, program_id: &Address) -> usize {
        // SAFETY: `at + 53 <= seeds_len + PREIMAGE_SUFFIX_LEN <= N`.
        unsafe {
            let id = self.base().add(at);
            id.cast::<[u8; 32]>()
                .write_unaligned(*program_id.as_array());
            id.add(32)
                .cast::<[u8; PDA_MARKER.len()]>()
                .write_unaligned(*PDA_MARKER);
        }
        at.wrapping_add(32 + PDA_MARKER.len())
    }
}

impl<const N: usize> Default for Preimage<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// A preimage as `sol_sha256` reads its input: a list of `(pointer, length)` slices, here one.
/// Built once per derivation, so a search only rewrites the bump byte between attempts.
#[repr(C)]
struct HashInput {
    ptr: *const u8,
    len: u64,
}

impl HashInput {
    #[inline(always)]
    fn new(ptr: *const u8, len: usize) -> Self {
        Self {
            ptr,
            len: len as u64,
        }
    }

    /// One attempt: hashes the preimage into `digest` and reports whether the digest is off the
    /// curve, which is what makes it a program address.
    ///
    /// # Safety
    ///
    /// The `len` bytes at `ptr` must be initialized.
    #[inline(always)]
    unsafe fn off_curve(&self, digest: &mut [u8; 32]) -> bool {
        #[cfg(target_os = "solana")]
        {
            /// `solana-curve25519`'s id for Edwards points.
            const CURVE25519_EDWARDS: u64 = 0;
            pinocchio::syscalls::sol_sha256((self as *const Self).cast(), 1, digest.as_mut_ptr());
            // Zero means the bytes decompress to a curve point.
            pinocchio::syscalls::sol_curve_validate_point(
                CURVE25519_EDWARDS,
                digest.as_ptr(),
                core::ptr::null_mut(),
            ) != 0
        }
        #[cfg(not(target_os = "solana"))]
        {
            let preimage = core::slice::from_raw_parts(self.ptr, self.len as usize);
            *digest = solana_sha256_hasher::hashv(&[preimage]).to_bytes();
            !solana_address::bytes_are_curve_point(digest)
        }
    }
}

/// `Address::try_find_program_address`, at about 300 compute units per bump tried instead of 1,500.
///
/// Returns `None` wherever that function does, and also for more than sixteen seeds or a seed over
/// 32 bytes, where the syscall aborts the transaction instead.
#[inline(never)]
pub fn try_find_program_address(seeds: &[&[u8]], program_id: &Address) -> Option<(Address, u8)> {
    let mut preimage = Preimage::<GENERAL_PREIMAGE_LEN>::new();
    for seed in seeds {
        preimage.push_seed(seed)?;
    }
    preimage.find(program_id)
}

/// `Address::create_program_address`, at about 300 compute units instead of 1,500: the address,
/// or `None` for an on-curve digest, more than sixteen seeds, or a seed over 32 bytes.
#[inline(never)]
pub fn create_program_address(seeds: &[&[u8]], program_id: &Address) -> Option<Address> {
    let mut preimage = Preimage::<GENERAL_PREIMAGE_LEN>::new();
    for seed in seeds {
        preimage.push_seed(seed)?;
    }
    preimage.create(program_id)
}

/// Seed bytes of a template PDA: the tag, the creator, and the little-endian id.
const TEMPLATE_PREIMAGE_LEN: usize = preimage_capacity(TEMPLATE_SEED.len() + 32 + 2);
/// Seed bytes of a `PolicyVault` PDA (including explicit bump byte for `create_vault_address`):
/// `["vault", owner[32], policy_template[32], salt_le[2], bump[1]]`.
const VAULT_PREIMAGE_LEN: usize = preimage_capacity(VAULT_SEED.len() + 32 + 32 + 2 + 1);
/// Seed bytes of a `GrantAccount` PDA (including explicit bump byte for `create_grant_address`):
/// `["grant", vault_pda[32], grant_id_le[2], bump[1]]`.
const GRANT_PREIMAGE_LEN: usize = preimage_capacity(GRANT_SEED.len() + 32 + 2 + 1);
/// Seed bytes of the singleton `FeeConfig` PDA (including explicit bump byte for
/// `create_fee_config_address`): `["fee_config", bump[1]]`.
const FEE_CONFIG_PREIMAGE_LEN: usize = preimage_capacity(FEE_CONFIG_SEED.len() + 1);
/// Seed bytes of the BPF Loader Upgradeable v3 `ProgramData` PDA: `[crate::ID[32], bump[1]]`.
const PROGRAM_DATA_PREIMAGE_LEN: usize = preimage_capacity(32 + 1);

/// The template PDA and its canonical bump, matching `Address::try_find_program_address` for
/// `["template", creator, id]`. Returns `None` if no bump in `1..=255` lies off the curve
/// (never panics).
#[inline(never)]
pub fn get_template_address(creator: &Address, id: u16) -> Option<(Address, u8)> {
    let mut preimage = Preimage::<TEMPLATE_PREIMAGE_LEN>::new();
    preimage.push_seed(TEMPLATE_SEED)?;
    preimage.push_seed(creator.as_ref())?;
    preimage.push_seed(&id.to_le_bytes())?;
    preimage.find(&crate::ID)
}

/// The `PolicyVault` PDA and its canonical bump, matching `Address::try_find_program_address` for
/// `["vault", owner, policy_template, salt_le]`. Returns `None` if no bump in `1..=255` lies off
/// the curve (never panics).
#[inline(never)]
pub fn get_vault_address(
    owner: &[u8; 32],
    policy_template: &[u8; 32],
    salt: u16,
) -> Option<(Address, u8)> {
    let mut preimage = Preimage::<VAULT_PREIMAGE_LEN>::new();
    preimage.push_seed(VAULT_SEED)?;
    preimage.push_seed(owner)?;
    preimage.push_seed(policy_template)?;
    preimage.push_seed(&salt.to_le_bytes())?;
    preimage.find(&crate::ID)
}

/// Derives a `PolicyVault` PDA with an explicit `bump`, matching `Address::create_program_address`
/// for `["vault", owner, policy_template, salt_le, &[bump]]`. Returns `None` when on-curve.
#[inline(never)]
pub fn create_vault_address(
    owner: &[u8; 32],
    policy_template: &[u8; 32],
    salt: u16,
    bump: u8,
) -> Option<Address> {
    let mut preimage = Preimage::<VAULT_PREIMAGE_LEN>::new();
    preimage.push_seed(VAULT_SEED)?;
    preimage.push_seed(owner)?;
    preimage.push_seed(policy_template)?;
    preimage.push_seed(&salt.to_le_bytes())?;
    preimage.push_seed(&[bump])?;
    preimage.create(&crate::ID)
}

/// The `GrantAccount` PDA and its canonical bump, matching `Address::try_find_program_address` for
/// `["grant", vault_pda, grant_id_le]`. Returns `None` if no bump in `1..=255` lies off the curve.
#[inline(never)]
pub fn get_grant_address(vault: &[u8; 32], grant_id: u16) -> Option<(Address, u8)> {
    let mut preimage = Preimage::<GRANT_PREIMAGE_LEN>::new();
    preimage.push_seed(GRANT_SEED)?;
    preimage.push_seed(vault)?;
    preimage.push_seed(&grant_id.to_le_bytes())?;
    preimage.find(&crate::ID)
}

/// Derives a `GrantAccount` PDA with an explicit `bump`, matching `Address::create_program_address`
/// for `["grant", vault_pda, grant_id_le, &[bump]]`. Returns `None` when on-curve.
#[inline(never)]
pub fn create_grant_address(vault: &[u8; 32], grant_id: u16, bump: u8) -> Option<Address> {
    let mut preimage = Preimage::<GRANT_PREIMAGE_LEN>::new();
    preimage.push_seed(GRANT_SEED)?;
    preimage.push_seed(vault)?;
    preimage.push_seed(&grant_id.to_le_bytes())?;
    preimage.push_seed(&[bump])?;
    preimage.create(&crate::ID)
}

/// The singleton `FeeConfig` PDA and its canonical bump, matching
/// `Address::try_find_program_address` for `["fee_config"]`. Returns `None` if no bump in
/// `1..=255` lies off the curve (never panics).
#[inline(never)]
pub fn get_fee_config_address() -> Option<(Address, u8)> {
    let mut preimage = Preimage::<FEE_CONFIG_PREIMAGE_LEN>::new();
    preimage.push_seed(FEE_CONFIG_SEED)?;
    preimage.find(&crate::ID)
}

/// Derives the singleton `FeeConfig` PDA with an explicit `bump`, matching
/// `Address::create_program_address` for `["fee_config", &[bump]]`. Returns `None` when on-curve.
#[inline(never)]
pub fn create_fee_config_address(bump: u8) -> Option<Address> {
    let mut preimage = Preimage::<FEE_CONFIG_PREIMAGE_LEN>::new();
    preimage.push_seed(FEE_CONFIG_SEED)?;
    preimage.push_seed(&[bump])?;
    preimage.create(&crate::ID)
}

/// The BPF Loader Upgradeable v3 `ProgramData` PDA and its canonical bump for this program,
/// matching `Address::try_find_program_address` for `[crate::ID]` under
/// `BPFLoaderUpgradeab1e11111111111111111111111`.
#[inline(never)]
pub fn get_program_data_address() -> Option<(Address, u8)> {
    let loader_id = Address::new_from_array(BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS);
    let mut preimage = Preimage::<PROGRAM_DATA_PREIMAGE_LEN>::new();
    preimage.push_seed(crate::ID.as_ref())?;
    preimage.find(&loader_id)
}

/// Alias for [`get_vault_address`].
#[inline(always)]
pub fn find_policy_vault_address(
    owner: &[u8; 32],
    policy_template: &[u8; 32],
    salt: u16,
) -> Option<(Address, u8)> {
    get_vault_address(owner, policy_template, salt)
}

/// Alias for [`create_vault_address`].
#[inline(always)]
pub fn derive_policy_vault_address(
    owner: &[u8; 32],
    policy_template: &[u8; 32],
    salt: u16,
    bump: u8,
) -> Option<Address> {
    create_vault_address(owner, policy_template, salt, bump)
}

/// Alias for [`get_grant_address`].
#[inline(always)]
pub fn find_grant_address(vault: &[u8; 32], grant_id: u16) -> Option<(Address, u8)> {
    get_grant_address(vault, grant_id)
}

/// Alias for [`create_grant_address`].
#[inline(always)]
pub fn derive_grant_address(vault: &[u8; 32], grant_id: u16, bump: u8) -> Option<Address> {
    create_grant_address(vault, grant_id, bump)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic generator, so a failure names a reproducible case.
    struct SplitMix(u64);

    impl SplitMix {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn bytes(&mut self, len: usize) -> Vec<u8> {
            (0..len).map(|_| self.next() as u8).collect()
        }

        fn address(&mut self) -> Address {
            Address::new_from_array(self.bytes(32).try_into().unwrap())
        }
    }

    #[test]
    fn the_limits_and_marker_are_the_runtimes() {
        assert_eq!(PDA_MARKER, solana_address::PDA_MARKER);
        assert_eq!(MAX_SEED_LEN, solana_address::MAX_SEED_LEN);
        assert_eq!(MAX_SEEDS, solana_address::MAX_SEEDS);
    }

    #[test]
    fn find_and_create_match_the_address_crate() {
        let mut rng = SplitMix(0xba11_157a);
        let mut deepest = u8::MAX;
        for case in 0..1_000 {
            let count = 1 + (rng.next() % 15) as usize;
            let seeds: Vec<Vec<u8>> = (0..count)
                .map(|_| {
                    let len = (rng.next() % (MAX_SEED_LEN as u64 + 1)) as usize;
                    rng.bytes(len)
                })
                .collect();
            let program_id = rng.address();
            let slices: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();

            let expected = Address::try_find_program_address(&slices, &program_id);
            assert_eq!(
                try_find_program_address(&slices, &program_id),
                expected,
                "case {case}"
            );
            let (_, canonical) = expected.expect("a bump exists");
            deepest = deepest.min(canonical);

            let random = rng.next() as u8;
            for bump in (canonical..=u8::MAX).chain([random, 0]) {
                let bump_seed = [bump];
                let mut with_bump = slices.clone();
                with_bump.push(&bump_seed);
                assert_eq!(
                    create_program_address(&with_bump, &program_id),
                    Address::create_program_address(&with_bump, &program_id).ok(),
                    "case {case}, bump {bump}"
                );
            }
        }
        assert!(
            deepest <= 250,
            "the cases reach searches six bumps deep: {deepest}"
        );
    }

    #[test]
    fn template_addresses_match_find_program_address() {
        let mut rng = SplitMix(7);
        for _ in 0..500 {
            let creator = rng.address();
            let id = rng.next() as u16;
            assert_eq!(
                get_template_address(&creator, id),
                Some(Address::find_program_address(
                    &[TEMPLATE_SEED, creator.as_ref(), &id.to_le_bytes()],
                    &crate::ID
                ))
            );
        }
    }

    #[test]
    fn vault_and_grant_addresses_match_address_crate() {
        let mut rng = SplitMix(0xca9a_b11e);
        for case in 0..500 {
            let owner = rng.address();
            let template = rng.address();
            let salt = rng.next() as u16;
            let grant_id = rng.next() as u16;

            let expected_vault = Address::find_program_address(
                &[
                    VAULT_SEED,
                    owner.as_ref(),
                    template.as_ref(),
                    &salt.to_le_bytes(),
                ],
                &crate::ID,
            );
            assert_eq!(
                get_vault_address(owner.as_array(), template.as_array(), salt),
                Some(expected_vault),
                "vault find case {case}"
            );
            assert_eq!(
                find_policy_vault_address(owner.as_array(), template.as_array(), salt),
                Some(expected_vault),
            );
            for bump in [expected_vault.1, 255, 1, 0] {
                let bump_arr = [bump];
                let expected = Address::create_program_address(
                    &[
                        VAULT_SEED,
                        owner.as_ref(),
                        template.as_ref(),
                        &salt.to_le_bytes(),
                        &bump_arr,
                    ],
                    &crate::ID,
                )
                .ok();
                assert_eq!(
                    create_vault_address(owner.as_array(), template.as_array(), salt, bump),
                    expected,
                    "vault create case {case} bump {bump}"
                );
                assert_eq!(
                    derive_policy_vault_address(owner.as_array(), template.as_array(), salt, bump),
                    expected,
                );
            }

            let expected_grant = Address::find_program_address(
                &[GRANT_SEED, expected_vault.0.as_ref(), &grant_id.to_le_bytes()],
                &crate::ID,
            );
            assert_eq!(
                get_grant_address(expected_vault.0.as_array(), grant_id),
                Some(expected_grant),
                "grant find case {case}"
            );
            assert_eq!(
                find_grant_address(expected_vault.0.as_array(), grant_id),
                Some(expected_grant),
            );
            for bump in [expected_grant.1, 255, 1, 0] {
                let bump_arr = [bump];
                let expected = Address::create_program_address(
                    &[
                        GRANT_SEED,
                        expected_vault.0.as_ref(),
                        &grant_id.to_le_bytes(),
                        &bump_arr,
                    ],
                    &crate::ID,
                )
                .ok();
                assert_eq!(
                    create_grant_address(expected_vault.0.as_array(), grant_id, bump),
                    expected,
                    "grant create case {case} bump {bump}"
                );
                assert_eq!(
                    derive_grant_address(expected_vault.0.as_array(), grant_id, bump),
                    expected,
                );
            }
        }
    }

    #[test]
    fn seed_bounds_match_the_address_crate() {
        let program_id = Address::new_from_array([3; 32]);
        let full = [9u8; MAX_SEED_LEN];
        let long = [1u8; MAX_SEED_LEN + 1];
        for count in [0, 1, 14, 15, 16, 17] {
            let seeds: Vec<&[u8]> = vec![&full; count];
            assert_eq!(
                try_find_program_address(&seeds, &program_id),
                Address::try_find_program_address(&seeds, &program_id),
                "{count} full seeds"
            );
            assert_eq!(
                create_program_address(&seeds, &program_id),
                Address::create_program_address(&seeds, &program_id).ok(),
                "{count} full seeds"
            );
        }
        let with_long: [&[u8]; 2] = [&full, &long];
        assert_eq!(try_find_program_address(&with_long, &program_id), None);
        assert_eq!(create_program_address(&with_long, &program_id), None);
        assert!(Address::create_program_address(&with_long, &program_id).is_err());
    }

    #[test]
    fn fee_config_and_program_data_addresses_match_address_crate() {
        let expected_fee = Address::find_program_address(&[FEE_CONFIG_SEED], &crate::ID);
        assert_eq!(get_fee_config_address(), Some(expected_fee));

        for bump in 0..=u8::MAX {
            let expected =
                Address::create_program_address(&[FEE_CONFIG_SEED, &[bump]], &crate::ID).ok();
            assert_eq!(
                create_fee_config_address(bump),
                expected,
                "fee_config bump {bump}"
            );
        }

        let loader_id = Address::new_from_array(BPF_LOADER_UPGRADEABLE_PROGRAM_ADDRESS);
        let expected_program_data =
            Address::find_program_address(&[crate::ID.as_ref()], &loader_id);
        assert_eq!(get_program_data_address(), Some(expected_program_data));
    }
}
