<script setup lang="ts">
// The verification gates on the Trust model page, drawn as the checks every BVM2 payload passes
// before CreateTemplate/FinalizeTemplate stamps its CapabilityManifest (or before RunInline executes).

const gates = [
  {
    title: 'Sound bytes & canonical ISA',
    short: 'Exact sections, pure-match decode, no dead tables',
    detail:
      'The payload starts with BVM2 v2, its eight precomputed section offsets tile the exact byte length, all reserved bits are zero, every instruction has canonical unused fields, and every CPI descriptor, CPI account record, data segment, constant, and pubkey entry is referenced.',
  },
  {
    title: 'Typed 4-bank registers',
    short: 'Set before read, exact bank and type, loop-partitioned',
    detail:
      'Each value lives in its typed bank (w64, w128, pk, or bytes) and must be defined on every path before use. Structured if/else branches join types at ENDIF. Loops partition registers at carry_limit_* so carried variables keep their pre-loop type with zero runtime snapshot copies.',
  },
  {
    title: 'Declared accounts & discriminators',
    short: 'Every reference declared, valid mutability & pins',
    detail:
      'Every account reference points at a declared fixed or batch-row slot (row slots inside FOREACH only). Each constraint sets at most one of writable, dynamicWritable, or strictReadonly, at most two distinct owners, and any 1–8 byte discriminator pin fits inside min_data_len.',
  },
  {
    title: 'Privileges & read-only enforcement',
    short: 'CPIs stay within declarations; STRICT_READONLY protected',
    detail:
      'No CPI passes a declared account as signer, vaultSigner, writable, or dynamicWritable unless its declaration allows it, and every CPI/PDA program account is executable. Byte-slice reads require STRICT_READONLY (or a zero-CPI non-writable slot), and runtime CPIs block writable aliases to the template, grant account, or any STRICT_READONLY slot.',
  },
  {
    title: 'Bounded reads & introspection',
    short: 'Static bounds checked; sysvar pinned',
    detail:
      'Static-offset account reads stay within min_data_len, introspection opcodes target a fixed account pinned to the Instructions sysvar, and CAPTURE_RETURN_DATA verifies a prior invoke or executable program pin.',
  },
  {
    title: 'Bounded work & static WC-CU',
    short: 'No nested loops, <= 64 CPIs, <= 400,000 VM CU',
    detail:
      'Loops are never nested (<= 8 total, IF depth <= 4), and every loop has a static pass bound. Worst-case expanded CPIs stay <= 64 and worst-case static VM compute stays <= 400,000 CU.',
  },
  {
    title: 'Outputs, Manifest & Strict Vault Gate',
    short: 'Tagged emits, manifest stamped, CAP_VAULT_ELIGIBLE enforced',
    detail:
      'SET_RETURN_DATA runs at most once outside loops with no later CPI, and every EMIT starts with a 4+ byte literal tag outside "BEV". Passing all gates stamps the 48-byte CapabilityManifest. Templates using vault signing, grant state, or OP_DUTCH_BOUNTY must satisfy all six CAP_VAULT_ELIGIBLE requirements (including CAP_IMMUTABLE and CAP_NO_CLOCK_BRANCH) or fail with VaultPolicyNotEligible (6138).',
  },
];
</script>

<template>
  <figure class="gates" aria-label="The checks a BVM2 template passes before finalization or inline execution">
    <div class="gates-end gates-start">
      <span class="gates-glyph" aria-hidden="true">⇡</span>
      <strong>Verify</strong>
      <span>BVM2 payload bytes</span>
    </div>
    <ol class="gates-list">
      <li v-for="(gate, index) in gates" :key="gate.title" class="gate">
        <details open>
          <summary>
            <span class="gate-number">{{ String(index + 1).padStart(2, '0') }}</span>
            <span class="gate-title">{{ gate.title }}</span>
            <span class="gate-short">{{ gate.short }}</span>
          </summary>
          <p>{{ gate.detail }}</p>
        </details>
      </li>
    </ol>
    <div class="gates-end gates-locked">
      <span class="gates-glyph" aria-hidden="true">🔒</span>
      <strong>Verified</strong>
      <span>CapabilityManifest stamped — closable by default, or opt-in IMMUTABLE</span>
    </div>
    <figcaption>Fail any gate and the template is rejected. Click a gate to fold it away.</figcaption>
  </figure>
</template>

<style scoped>
.gates {
  margin: 24px 0;
  display: grid;
  gap: 10px;
  font-family: var(--vp-font-family-mono);
}
.gates-end {
  display: flex;
  align-items: baseline;
  gap: 10px;
  padding: 10px 14px;
  border: 1px solid var(--ink);
  font-size: 13px;
}
.gates-end span:last-child {
  color: var(--vp-c-text-2);
}
.gates-locked {
  background: var(--ink);
  color: var(--paper);
}
.gates-locked span:last-child {
  color: var(--faint);
}
.gates-glyph {
  font-size: 15px;
}
.gates-list {
  list-style: none;
  margin: 0;
  padding: 0 0 0 22px;
  border-left: 2px dashed var(--signal);
  margin-left: 18px;
  display: grid;
  gap: 8px;
}
.gates .gate {
  position: relative;
  margin: 0;
  line-height: 1.4;
}
/* Each gate hangs off the dashed line like a checkpoint. */
.gate::before {
  content: '';
  position: absolute;
  left: -29px;
  top: 14px;
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: var(--vp-c-bg);
  border: 2px solid var(--signal);
}
.gate details {
  margin: 0;
  padding: 0;
  border: 1px solid var(--rule);
  background: var(--vp-c-bg-soft);
  transition: border-color 0.15s;
}
.gate details[open],
.gate details:hover {
  border-color: var(--signal);
}
.gate summary {
  display: grid;
  grid-template-columns: auto auto 1fr;
  align-items: baseline;
  gap: 12px;
  padding: 9px 12px;
  cursor: pointer;
  margin: 0;
  list-style: none;
  font-size: 13px;
  line-height: 1.4;
}
.gate summary::-webkit-details-marker {
  display: none;
}
.gate-number {
  color: var(--signal);
  font-weight: 600;
}
.gate-title {
  font-weight: 600;
  color: var(--vp-c-text-1);
}
.gate-short {
  color: var(--vp-c-text-2);
  text-align: right;
}
.gate details p {
  margin: 0;
  padding: 0 12px 12px 46px;
  font-family: var(--vp-font-family-base);
  font-size: 14px;
  line-height: 1.6;
  color: var(--vp-c-text-1);
}
figcaption {
  font-size: 12px;
  color: var(--vp-c-text-2);
}
@media (max-width: 640px) {
  .gate summary {
    grid-template-columns: auto 1fr;
  }
  .gate-short {
    grid-column: 2;
    text-align: left;
  }
  .gate details p {
    padding-left: 12px;
  }
}
</style>
