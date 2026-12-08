# kazix-core

Pure Rust domain engine for Kazix configuration loading, package ownership, format-preserving version synchronization, internal dependency bump cascades, structured release notes, authored and deterministic release generation, and atomic file commits.

## Boundaries

- Core parsing, validation, version rewriting, cascade calculation, branch checking, and in-memory release generation avoid OS filesystem and subprocess calls so `kazix-app` can reuse them with `default-features = false` on `wasm32-unknown-unknown`.
- Filesystem discovery, git subprocess execution, `pkl eval`, and atomic file commits are gated behind the default `native` feature.

## Entry commands

```sh
moon run kazix-core:check
moon run kazix-core:test
```
