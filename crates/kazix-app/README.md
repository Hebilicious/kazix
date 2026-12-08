# kazix-app

Cloudflare Worker implementing the hosted `kazix` GitHub App, installed once across `All repositories` and strictly file-gated by repository-committed `kazix.pkl` or `kazix.json`.

## Boundaries

- Depends on `kazix-core` with `default-features = false` so all core logic compiles cleanly to `wasm32-unknown-unknown`.
- Non-Kazix repositories receive an immediate `200 OK` no-op with zero per-repo secrets or configuration.

## Entry commands

```sh
moon run kazix-app:check
moon run kazix-app:test
```
