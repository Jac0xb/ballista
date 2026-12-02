#!/usr/bin/env bash
# Builds the specification binary with Certora's platform tools (v1.53) and fails if the compiler
# reports an SBF stack frame over 4 KiB.
#
# SBPF version 0 gives every function a fixed 4 KiB frame. Certora's LLVM reports a function that
# needs more as "Error: ... overflows the maximum allowed frame space ...", but `cargo certora-sbf`
# still exits 0. This script turns that report into a hard failure.
#
# Usage, from anywhere: certora/build-sbf.sh [extra cargo certora-sbf arguments]
set -euo pipefail

cd "$(dirname "$0")/ballista-specs"
log="$(mktemp)"
trap 'rm -f "$log"' EXIT

# Drop fingerprints of this workspace's own crates so frames are always re-checked; deps stay cached.
rm -rf ../target/sbpf-solana-solana/release/.fingerprint/{ballista,ballista-common,ballista-specs,cvlr-pinocchio}-*

cargo certora-sbf --tools-version v1.53 "$@" 2>&1 | tee "$log"

if grep -Eq "overflows the maximum allowed frame space|Stack offset of .* exceeded max offset of 4096" "$log"; then
  echo >&2
  echo "error: an SBF stack frame exceeds 4 KiB:" >&2
  grep -E "overflows the maximum allowed frame space|Stack offset of .* exceeded max offset of 4096" "$log" >&2
  exit 1
fi
