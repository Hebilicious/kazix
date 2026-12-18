# `kazix-config-wasm`

Thin `cdylib` WebAssembly bindings over `kazix-core`'s pure-Rust Pkl evaluator (`pklr` + bundled `Kazix.pkl`).

## Design

- Depends on `kazix-core` with `default-features = false` (no extra feature split in `kazix-core`; LTO dead-strips unused release-engine crates from the `.wasm` binary).
- Passes UTF-8 JSON strings across the WASM boundary and imports a synchronous host file reader (`./host.js`) so Node.js callers resolve repo-relative and `...` Pkl imports lazily with exact parity against `kazix-core`.
- Ships as the compiled WebAssembly core inside `@kazix/config` (`packages/kazix-config`).

## Entry commands

```sh
moon run kazix-config-wasm:check
moon run kazix-config-wasm:test
```
