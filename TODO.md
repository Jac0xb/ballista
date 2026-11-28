# Pre-mainnet checklist

## Verification & security

- [ ] Run full host symbolic Kani verification (`cargo kani setup && cd kani && cargo kani -p ballista-kani -j`) outside the offline sandbox and record commit-stamped timings in `kani/README.md`.
- [ ] Run full cloud Certora Solana Prover verification (`certoraSolanaProver` across `run.conf`, `run-candidates.conf`, `run-twins.conf`, and `run-blocked.conf`) with `CERTORAKEY` and record report URLs in `certora/README.md`.
- [ ] Complete dual Tier-1 independent security audits covering `common/src/kernel.rs`, `common/src/template/{account,verify,wire,trailer}.rs`, `programs/ballista/src/**`, `clients/js`, `clients/rust`, and `studio`.
- [ ] Deploy the immutable mainnet release (`--final`, upgrade authority revoked) under a fresh program ID once audits and formal proofs are finalized.

## Package publication

- [ ] Publish `@jac0xb/ballista` (npm) and `ballista-sdk` (crates.io), then replace build-from-repo install commands in `README.md`, `docs/guide/getting-started.md`, `docs/reference/rust.md`, `clients/js/README.md`, `clients/rust/README.md`, and `clients/rust/examples/getting-started/Cargo.toml`.
- [ ] Verify no stale pre-publish instructions remain:
  `grep -rniE 'not published|not on crates|npm pack|\.tgz|--git https://github.com/Jac0xb/ballista' docs clients README.md`

## Future DX

- [ ] Add token-account expression helpers (`token.amount`, `token.owner`, `token.mint`) so templates do not repeat raw offsets `0`, `32`, and `64`.
- [ ] Review inline code contrast in `docs/.vitepress/theme/style.css` for math formulas.
