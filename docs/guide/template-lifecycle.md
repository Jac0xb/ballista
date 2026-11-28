# Template lifecycle

How to upload a `BVM2` template (in one transaction or chunks), resume an interrupted upload, choose between closable and `IMMUTABLE` mode, reclaim rent with `CloseTemplate`, or skip storage altogether with `RunInline`.

Code snippets continue [Getting started](/guide/getting-started) and reuse its `send`, `creator`, `emptyMessage`, `compiled`, and `payload`.

A stored template lives at a [PDA](/reference/glossary#pda) derived from `['template', creator, template_id_le]`, where `template_id` is a `u16` (`0..=65,535`). Once finalized, its 128-byte v3 header records its verified 48-byte [`CapabilityManifest`](/guide/capabilities), and its bytecode can never be modified in place.

## Closable vs `IMMUTABLE` templates

`BVM2` gives every stored template a single creation-time mutability flag (`TEMPLATE_FLAG_IMMUTABLE`, bit 0):

| Mode | Creation option | After finalization | Best for |
| --- | --- | --- | --- |
| **Closable** (default) | `immutable: false` | Bytecode cannot change, but `creator` can call `CloseTemplate` (`disc = 5`) to close the account and reclaim 100% of its rent | Iterating on devnet/localnet, short-lived campaigns, private keeper templates |
| **Immutable** | `immutable: true` | Bytecode can never change **and** `CloseTemplate` always fails with `TemplateImmutable` (`6005`); sets `CAP_IMMUTABLE` in the manifest | Public shared workflows, Squads v4 policies, third-party integrations |

::: tip Protect callers of closable templates with `RunChecked`
Because a creator can close a closable template and later upload different bytecode at the same `(creator, template_id)` PDA, callers should use [`RunChecked`](/guide/capabilities) to pin `expectedPayloadHash` (and optionally `CAP_IMMUTABLE`).
:::

## Upload (one-shot or chunked) {#upload}

`CreateTemplate` (`disc = 0`) creates the PDA, checks the hash, verifies `BVM2` bytecode, stamps the `CapabilityManifest`, and finalizes the template in one instruction.

Thanks to `BVM2`'s compact 4-byte ISA, **all 12 flagship protocol templates compile under 958 bytes** and upload in a single transaction. Larger templates (up to 10,240 bytes) upload in chunks:

1. **`BeginTemplate` (`disc = 1`)** allocates `128 + payload_len` bytes in state `UPLOADING`, recording `flags`, `payload_len`, and `payload_hash`.
2. **`WriteTemplateChunk` (`disc = 2`)** appends bytes sequentially; each chunk's `offset` must equal `written_len`.
3. **`FinalizeTemplate` (`disc = 3`)** verifies `written_len == payload_len`, checks `SHA-256(payload) == payload_hash`, runs `ProgramView::verify`, stamps `CapabilityManifest`, and sets state `FINALIZED`.

Each legacy or v0 transaction holds at most 1,232 bytes. With the creator as sole signer and fee payer, a legacy transaction fits up to **959 payload bytes** in `CreateTemplate` (957 bytes in v0) and up to **1,023 bytes** per `WriteTemplateChunk` (1,021 bytes in v0). See [Transaction limits](/reference/limits#transaction-ceilings).

::: code-group

<<< @/../clients/js/examples/start/template-lifecycle.ts#upload [TypeScript]

<<< @/../clients/rust/examples/docs_start.rs#chunked [Rust]

:::

## Resume an interrupted upload

If a chunked upload stops partway, the account retains the bytes already written and records `written_len`. Send only the remaining chunks and `FinalizeTemplate`:

::: code-group

<<< @/../clients/js/examples/start/template-lifecycle.ts#resume [TypeScript]

<<< @/../clients/rust/examples/docs_start.rs#resume [Rust]

:::

## Cancel, close, or replace

- **Cancel an unfinished upload (`CancelTemplate`, `disc = 4`):** While `state == UPLOADING`, the creator can call `buildKitCancelTemplateInstruction` / `cancel_template_instruction` to close the PDA and recover 100% of its rent.
- **Close a finalized non-immutable template (`CloseTemplate`, `disc = 5`):** When `state == FINALIZED` and `immutable == false`, the creator can call `buildKitCloseTemplateInstruction` / `close_template_instruction` to zero the header, close the PDA, and recover 100% of its rent. On an `IMMUTABLE` template, `CloseTemplate` fails with `TemplateImmutable` (`6005`).
- **Publish a new version:** Upload the new bytecode under a fresh `templateId` (`findFreeTemplateId` in `@jac0xb/ballista/kit`), or—if the old template was closable—close it first to reclaim rent.
- **Skip storage completely (`RunInline`, `disc = 8`):** For small or one-off workflows, skip `CreateTemplate` entirely and ship the bytecode inside the run instruction at zero rent; see [`RunInline` & Lighthouse trailers](/guide/inline-and-trailers).

See [Failure modes and recovery](/guide/failure-modes) for incident handling.
