# kazix-core

Pure Rust domain engine for Kazix configuration validation, path-to-package ownership, format-preserving version synchronization, internal dependency cascades, structured release notes, changelog generation, and atomic file commits.

## Design and boundaries

- **Portable core.** Pure-Rust `kazix.pkl` evaluation (`pklr`, bundled `Kazix.pkl` schema, virtual relative-import reader), configuration validation, semantic bump resolution, dependency cascade math, branch checking, and in-memory changelog/module rendering run without filesystem, clock, or subprocess dependencies so `kazix-app` compiles cleanly to `wasm32-unknown-unknown` with `default-features = false`.
- **Native adapter.** Git range discovery, directory scans, local `kazix.pkl` file evaluation, media dimension inspection (`png`, `jpg`, `webp`, `mp4`), and rollback-safe file writes live behind the default `native` feature flag.
- **Rollback-safe commits.** File batches stage reads, create parent directories on demand, and restore prior bytes if any write fails.
- **Testable state.** Both Gherkin behavior suites and property tests verify format-preserving writers (`json`, `toml`, `cargo-lock`, `pattern`), dependency cascades, authored translation fingerprints, and `Internal` note folding.

## Entry commands

```sh
moon run kazix-core:check
moon run kazix-core:test
cargo check -p kazix-core --no-default-features --target wasm32-unknown-unknown
```
