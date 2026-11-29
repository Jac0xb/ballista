# Ballista Studio

A Scratch-like visual flowchart editor, deterministic **Template → Natural-Language signing explainer**
and 4-way round-trip workbench (graph ⇄ `BVM2` bytecode ⇄ graph ⇄ `@jac0xb/ballista` TypeScript) for
Ballista `BVM2` + Lighthouse v2.

Everything in `src/` is zero-dependency TypeScript (including SHA-256 and Base58), so the same code
runs synchronously in the browser and in Node.

```
src/bvm2/       wire format, full static verifier + CapabilityManifest, disassembler, trailer, crypto
src/graph/      StudioGraph model, compiler, decompiler, auto-layout, SDK code generator, builder
src/nl/         known-Solana registry, naming heuristics, natural-language explainer
src/templates/  the 16 interactive library templates
src/state/      DOM-free editor state (undo/redo, schema, trailer builder)
src/decode.ts   paste & decode (hex / base64, raw BVM2, TemplateAccount, GrantAccount, or FeeConfig)
src/ui/         the browser studio
```

## Commands

```sh
/tmp/ballista/clients/js/node_modules/.bin/tsc --noEmit -p tsconfig.json
/tmp/ballista/clients/js/node_modules/.bin/vitest run --config vitest.config.ts
node build.mjs            # → dist/index.html, dist/assets/studio.{js,css}
```

`dist/index.html` uses relative asset paths and a classic IIFE bundle, so it opens from `file://`
or any static HTTP server.

## Fidelity

- The verifier is a line-by-line port of `common/src/template/verify.rs` + `kernel.rs`; the test
  suite cross-checks its manifest / worst-case CU and the disassembler output byte-for-byte against
  the SDK (`clients/js`) on every SDK example template.
- Library templates decompile and recompile to capability-identical (mostly byte-identical)
  bytecode, and the generated SDK code compiles with the real SDK to verified bytecode carrying the
  same capability flags.
