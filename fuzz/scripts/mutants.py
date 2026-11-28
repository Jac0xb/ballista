#!/usr/bin/env python3
"""Mutation score for the BVM2 verifier fuzz harness: does it notice a deleted verifier rule?

    python3 fuzz/scripts/mutants.py [SECONDS] [MUTANT ...]

For each mutant, in a throwaway `git worktree` of HEAD: delete one rule from
common/src/template/verify.rs or common/src/kernel.rs, then run the support crate's stable tests
and optionally the `structured` fuzz target.
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
VERIFY = "common/src/template/verify.rs"

MUTANTS = {
    "verify-cpi-privilege": (
        "            if !authorize_cpi_account_flags_static(constraint.flags, rec.flags) {\n                return Err(TemplateError::InvalidCpiAccount(rec_idx));",
        "            if false && !authorize_cpi_account_flags_static(constraint.flags, rec.flags) {\n                return Err(TemplateError::InvalidCpiAccount(rec_idx));",
    ),
    "verify-cpi-group": (
        "            if group >= self.header.account_group_count() {\n                return Err(TemplateError::InvalidCpi(cpi_idx));",
        "            if false && group >= self.header.account_group_count() {\n                return Err(TemplateError::InvalidCpi(cpi_idx));",
    ),
    "verify-cpi-program-executable": (
        "        if (program.flags & ACCOUNT_EXECUTABLE) == 0 {\n            return Err(TemplateError::InvalidCpi(cpi_idx));",
        "        if false && (program.flags & ACCOUNT_EXECUTABLE) == 0 {\n            return Err(TemplateError::InvalidCpi(cpi_idx));",
    ),
    "verify-cpi-count": (
        "        if expanded_cpis > MAX_EXPANDED_CPIS {",
        "        if false && expanded_cpis > MAX_EXPANDED_CPIS {",
    ),
    "verify-wc-cu": (
        "        if worst_case_vm_cu > MAX_WORST_CASE_VM_CU {",
        "        if false && worst_case_vm_cu > MAX_WORST_CASE_VM_CU {",
    ),
    "verify-read-before-write": (
        "        env.get(bank, reg)\n            .ok_or(TemplateError::RegisterNotInitialized(reg))",
        "        Ok(env.get(bank, reg).unwrap_or(SlotInfo { reg_type: RegType::Bool, bytes_max_len: 0, tainted: false }))",
    ),
    "verify-read-bounds": (
        "                        if end > constraint.min_data_len() {\n                            return Err(TemplateError::ReadOutOfBounds(pc));",
        "                        if false && end > constraint.min_data_len() {\n                            return Err(TemplateError::ReadOutOfBounds(pc));",
    ),
    "verify-emit-tag": (
        "                if tag.starts_with(&RUN_EVENT_TAG_FAMILY) {\n                    return Err(TemplateError::InvalidOutput(pc));",
        "                if false && tag.starts_with(&RUN_EVENT_TAG_FAMILY) {\n                    return Err(TemplateError::InvalidOutput(pc));",
    ),
    "verify-introspection-pin": (
        "            .is_some_and(|pk| pk.bytes == INSTRUCTIONS_SYSVAR_ID);",
        "            .is_some_and(|_| true);",
    ),
    "verify-return-data-before-invoke": (
        "                if env.has_set_return_data {\n                    return Err(TemplateError::InvalidOutput(pc));",
        "                if false && env.has_set_return_data {\n                    return Err(TemplateError::InvalidOutput(pc));",
    ),
    "verify-unreferenced-cpi": (
        "        if let Some(i) = first_unmarked(&cpis_used, self.cpis.len()) {",
        "        if let Some(i) = first_unmarked(&cpis_used, 0) {",
    ),
    "verify-unreferenced-cpi-account": (
        "        if let Some(i) = first_unmarked(&cpi_accts_used, self.cpi_accounts.len()) {",
        "        if let Some(i) = first_unmarked(&cpi_accts_used, 0) {",
    ),
    "verify-unreferenced-segment": (
        "        if let Some(i) = first_unmarked(&segs_used, self.data_segments.len()) {",
        "        if let Some(i) = first_unmarked(&segs_used, 0) {",
    ),
    "verify-unreferenced-const": (
        "        if let Some(i) = first_unmarked(&consts_used, self.consts_u64.len()) {",
        "        if let Some(i) = first_unmarked(&consts_used, 0) {",
    ),
    "verify-unreferenced-pubkey": (
        "        if let Some(i) = first_unmarked(&pubkeys_used, self.pubkeys.len()) {",
        "        if let Some(i) = first_unmarked(&pubkeys_used, 0) {",
    ),
}


def run(command, cwd, log, timeout=None, env=None):
    with open(log, "w") as out:
        try:
            return subprocess.run(command, cwd=cwd, stdout=out, stderr=subprocess.STDOUT, timeout=timeout, env=env).returncode
        except subprocess.TimeoutExpired:
            return None


def main():
    args = sys.argv[1:]
    seconds = int(args.pop(0)) if args and args[0].isdigit() else 120
    names = args or list(MUTANTS)
    toolchain = os.environ.get("FUZZ_TOOLCHAIN", "nightly")
    scratch = Path(os.environ.get("MUTANTS_DIR") or tempfile.mkdtemp(prefix="ballista-mutants-"))
    tree = scratch / "tree"
    logs = scratch / "logs"
    logs.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "worktree", "add", "--detach", str(tree), "HEAD"], cwd=ROOT, check=True, capture_output=True)
    rows = []
    try:
        source = (tree / VERIFY).read_text()
        for name in names:
            old, new = MUTANTS[name]
            assert source.count(old) == 1, f"{name}: the snippet appears {source.count(old)} times"
            (tree / VERIFY).write_text(source.replace(old, new))
            built = run(["cargo", f"+{toolchain}", "fuzz", "build", "-s", "none", "structured"], tree, logs / f"{name}.build.log")
            if built != 0:
                rows.append((name, "does not build", "-"))
                continue
            tests = run(["cargo", "test", "--release", "--manifest-path", "fuzz/support/Cargo.toml"], tree, logs / f"{name}.tests.log")
            failed = re.findall(r"^test (\S+) \.\.\. FAILED", (logs / f"{name}.tests.log").read_text(), re.M)
            corpus = scratch / "corpus" / name
            shutil.rmtree(corpus, ignore_errors=True)
            corpus.mkdir(parents=True)
            binary = next((tree / "fuzz/target").glob("*/release/structured"))
            start = time.time()
            fuzzed = run(
                [str(binary), str(corpus), f"-max_total_time={seconds}", "-max_len=11000", "-timeout=5",
                 f"-artifact_prefix={scratch}/{name}-"],
                tree, logs / f"{name}.fuzz.log", timeout=seconds + 60,
            )
            elapsed = time.time() - start
            log = (logs / f"{name}.fuzz.log").read_text()
            lines = log.splitlines()
            panic = next((lines[i + 1] for i, line in enumerate(lines[:-1]) if "panicked at" in line), "")
            found = f"crash in {elapsed:.0f} s: {panic[:90]}" if fuzzed not in (0, None) else f"survived {seconds} s"
            rows.append((name, f"{len(failed)} failing" if tests != 0 else "all pass", found))
            print(f"{name:34} tests: {rows[-1][1]:12} fuzz: {found}", flush=True)
    finally:
        subprocess.run(["git", "worktree", "remove", "--force", str(tree)], cwd=ROOT, capture_output=True)
    survivors = [name for name, tests, found in rows if tests == "all pass" and found.startswith("survived")]
    if any(tests == "does not build" for _, tests, _ in rows):
        return 2
    if survivors:
        print(f"survived every check: {', '.join(survivors)}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
