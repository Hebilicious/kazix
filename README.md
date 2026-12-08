# Kazix

Release notes, semantic versions, changelogs, and agent-authored or deterministic releases for single-product and multi-package repositories.

## Architecture

- **`crates/kazix-core`**: Pure Rust domain engine — `kazix.pkl` / `kazix.json` config loading, path-to-package ownership, format-preserving multi-file version sync (`json`, `toml`, `cargo-lock`, `pattern`), internal dependency bump cascades, structured notes (`.kazix/notes/*.json`), `authored` and `deterministic` release engines, per-package `CHANGELOG.md` sync, and atomic file commits with rollback.
- **`crates/kazix-cli`**: Single static `kazix` CLI binary powered by AcidCat (`core-rust`).
- **`crates/kazix-app`**: Cloudflare Worker GitHub App (installed once on `All repositories`, strictly file-gated by repo-committed `kazix.pkl` / `kazix.json`) providing deterministic webhook Release PRs and GitHub Actions OIDC token exchange with zero per-repo secrets.
- **`pkl/`**: Published `Kazix.pkl` schema package (`npmPackage`, `jsrPackage`, `cargoPackage`, `webApp` presets).
- **`action/`**: Composite GitHub Action (`Hebilicious/kazix@v1`) that downloads the pinned `kazix` binary and runs `kazix ci release-pr`.
