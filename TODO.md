# Pre-mainnet checklist

## Verification & security

- [x] Run full host symbolic Kani verification across all 52 harnesses (`cargo kani --manifest-path kani/Cargo.toml -p ballista-kani -j 8 --output-format=terse`, Kani `0.68.0` / CBMC `6.11.0`: `52/52` verified, `58,039` checks, `0` failures, `9m 11s` wall time) and record per-harness timings in `kani/README.md` + CI enforcement in `.github/workflows/kani.yml`.
- [ ] Run full cloud Certora Solana Prover verification across all 92 rules (`certoraSolanaProver` across `run.conf`, `run-candidates.conf`, `run-twins.conf`, and `run-blocked.conf`) with `CERTORAKEY` and record report URLs in `certora/README.md`.
- [ ] Complete dual Tier-1 independent security audits covering `common/src/kernel.rs`, `common/src/template/{account,verify,wire,trailer}.rs`, `programs/ballista/src/**`, `clients/js`, `clients/rust`, and `studio`.
- [ ] Deploy the mainnet release under a fresh program ID once audits and formal proofs finish, initialize `FeeConfig` with a funded treasury (`>= 890,880` lamports), and revoke the BPF Loader v3 upgrade authority (`--final`) once launch parameters are settled.

## Package publication

- [ ] Publish `@jac0xb/ballista` (npm) and `ballista-sdk` (crates.io), then replace build-from-repo install commands in `README.md`, `docs/guide/getting-started.md`, `docs/reference/rust.md`, `clients/js/README.md`, `clients/rust/README.md`, and `clients/rust/examples/getting-started/Cargo.toml`.
- [ ] Verify no stale pre-publish instructions remain:
  `grep -rniE 'not published|not on crates|npm pack|\.tgz|--git https://github.com/Jac0xb/ballista' docs clients README.md`

## Future DX

- [ ] Add token-account expression helpers (`token.amount`, `token.owner`, `token.mint`) so templates do not repeat raw offsets `0`, `32`, and `64`.
- [ ] Review inline code contrast in `docs/.vitepress/theme/style.css` for math formulas.
