<div align="center">

<h1>Kazix</h1>

<p><strong>Release notes, semantic versions, changelogs, and CI release automation for single-product repositories and monorepos.</strong></p>

<p>
  <a href="https://github.com/Hebilicious/kazix/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/Hebilicious/kazix/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/Hebilicious/kazix/releases"><img alt="Release" src="https://img.shields.io/github/v/release/Hebilicious/kazix?label=release"></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-a855f7"></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-b7410e?logo=rust&logoColor=white">
  <img alt="Pkl" src="https://img.shields.io/badge/config-Pkl_%7C_JSON-6b9543">
  <img alt="Cloudflare Workers" src="https://img.shields.io/badge/Cloudflare-Workers-f38020?logo=cloudflare&logoColor=white">
</p>

<p>
  <a href="#quick-start">Quick start</a> ·
  <a href="#release-modes">Release modes</a> ·
  <a href="#configuration">Configuration</a> ·
  <a href="#github-action">GitHub Action</a> ·
  <a href="#hosted-github-app">Hosted GitHub App</a> ·
  <a href="#feature-comparison">Feature comparison</a> ·
  <a href="#workspace">Workspace</a>
</p>

</div>

Kazix tracks package changes as structured notes under `.kazix/notes/*.json`, calculates semantic bumps and internal dependency cascades, writes release artifacts, and publishes GitHub Releases. You configure it once with typed [Pkl](https://pkl-lang.org) presets in `kazix.pkl` or plain `kazix.json`.

## Why Kazix

- **Authored and deterministic releases.** Publish curated narrative releases with screenshots, videos, translations, and generated TypeScript modules, or render `CHANGELOG.md` directly from `.kazix/notes/*.json`.
- **Internal work never triggers phantom versions.** Unversioned packages accumulate `internal` notes and fold into an `### Internal` section on the next package release before being consumed.
- **Format-preserving version sync.** Kazix updates `package.json`, `Cargo.toml`, `Cargo.lock`, and regex-matched source constants in place while preserving indentation, comments, and line endings, rolling back every file if any write fails.
- **Opt-in branch checks.** Keep PR checks silent by default, or enable `branchCheck` per repository with `skipBranches` and `skipAuthors` rules for bot PRs and tooling-only changes.
- **Single static binary and Composite Action.** Install one native binary with shell or `proto`, or invoke `Hebilicious/kazix@v1` in GitHub Actions without Node.js or `proto`.
- **Zero-secret hosted automation.** Install the [kazix-app](crates/kazix-app/README.md) Cloudflare Worker once across an account and gate every webhook and Actions OIDC token exchange strictly on repo-committed configuration.

<a id="quick-start"></a>

## Quick start

### 1. Install `kazix`

Shell installer (Linux `x86_64` / `aarch64`, macOS `aarch64`):

```sh
curl -fsSL https://github.com/Hebilicious/kazix/releases/latest/download/install.sh | sh
```

Or pin it in `.prototools` via the [proto plugin](proto/kazix.toml):

```toml
kazix = "0.1.0"

[plugins.tools]
kazix = "https://raw.githubusercontent.com/Hebilicious/kazix/main/proto/kazix.toml"
```

### 2. Configure your repository

Use typed presets in [`kazix.pkl`](pkl/README.md):

```pkl
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.0#/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = (module.npmPackage("packages/cli")) {
    dependsOn { "core" }
  }
  ["tooling"] = module.toolingPackage(new { ".github/**"; "docs/**"; "*.md" })
}

release {
  mode = "deterministic"
  tag = "{package}@{version}"
}
```

Or use `kazix.json` when you want zero extra tools at runtime:

```json
{
  "base": "origin/main",
  "packages": {
    "core": {
      "paths": ["packages/core/**"],
      "changelog": "packages/core/CHANGELOG.md",
      "version": {
        "bump": "release",
        "files": [{ "format": "json", "path": "packages/core/package.json", "key": "version" }]
      }
    },
    "cli": {
      "paths": ["packages/cli/**"],
      "dependsOn": ["core"],
      "changelog": "packages/cli/CHANGELOG.md",
      "version": {
        "bump": "release",
        "files": [{ "format": "json", "path": "packages/cli/package.json", "key": "version" }]
      }
    },
    "tooling": {
      "paths": [".github/**", "docs/**", "*.md"]
    }
  },
  "release": {
    "mode": "deterministic",
    "tag": "{package}@{version}"
  }
}
```

### 3. Add notes, preview bumps, and cut a release

```sh
kazix note add --name add-streaming --kind feature --summary "Add streaming API." --changes core:minor
kazix check
kazix release plan
kazix release accept
```

`kazix release plan` prints the computed package versions, dependency cascade, and folded internal notes as JSON:

```json
{
  "hasRelease": true,
  "packages": [
    {
      "package": "core",
      "currentVersion": "0.1.0",
      "nextVersion": "0.2.0",
      "bump": "minor",
      "tag": "core@0.2.0",
      "mode": "deterministic",
      "releasePath": ".kazix/releases/core/0.2.0/release.md",
      "changelogPath": "packages/core/CHANGELOG.md",
      "notes": ["add-streaming"],
      "updatedDependencies": []
    },
    {
      "package": "cli",
      "currentVersion": "0.1.0",
      "nextVersion": "0.1.1",
      "bump": "patch",
      "tag": "cli@0.1.1",
      "mode": "deterministic",
      "releasePath": ".kazix/releases/cli/0.1.1/release.md",
      "changelogPath": "packages/cli/CHANGELOG.md",
      "notes": [],
      "updatedDependencies": ["core@0.2.0"]
    }
  ],
  "internalNotes": [],
  "consumedNotes": ["add-streaming"]
}
```

Every `kazix` command emits machine-readable JSON on stdout and exits `0` on success or `1` with `{ "_tag": "refused", "problems": [...] }` when a check fails. See [`crates/kazix-cli`](crates/kazix-cli/README.md) for all 14 capabilities and 6 aliases.

## How releases flow

```text
feature branch ──(kazix note add / kazix check)──▶ main
                                                     │
        ┌────────────────────────────────────────────┴───────────────────────────────────────────┐
        ▼                                                                                        ▼
  kazix-app Worker (webhook on push)                                    Hebilicious/kazix@v1 Action (OIDC /token)
  reads .kazix/config.json or kazix.json                                runs kazix ci release-pr + postVersionCommand
        │                                                                                        │
        └────────────────────────────────────────────┬───────────────────────────────────────────┘
                                                     ▼
                                     opens / updates kazix-release/<base>
                                                     │
                                         merge release PR ──▶ kazix github release
```

<a id="release-modes"></a>

## Release modes

Choose `authored` or `deterministic` in `release.mode` or override per package with `package.releaseMode`.

| Mode | Source of truth | Outputs produced | Best for |
| --- | --- | --- | --- |
| `authored` | `.kazix/releases/<version>/release.md` (or `<pkg>/<version>/release.md`) | Synced `CHANGELOG.md`, media validation, optional translated `release.<lang>.md` with source fingerprints, TypeScript release modules, GitHub Release body + assets | User-facing products with rich changelogs, media, and localized release notes |
| `deterministic` | `.kazix/notes/*.json` and `dependsOn` cascades | Generated `CHANGELOG.md` entries (`### Features`, `### Improvements`, `### Fixes`, `### Updated dependencies`, `### Internal`), consumed notes, GitHub Release notes | Libraries, CLIs, and automated `kazix-release/<base>` PRs |

<a id="configuration"></a>

## Configuration

Kazix supports four format-preserving version target types in any combination per package:

| Format | Target field | Typical file |
| --- | --- | --- |
| `json` | Dotted key path (`key: "version"`) | `package.json`, `jsr.json` |
| `toml` | Table and key (`table: "package"`, `key: "version"`) | `Cargo.toml` |
| `cargo-lock` | Package stanza (`package: "my-crate"`) | `Cargo.lock` |
| `pattern` | Regex with `(?<version>...)` capture | Version constants in `.ts`, `.rs`, or config files |

Optional `branchCheck` policy controls (`enabled`, `skipUnversionedOnly`, `skipBranches`, `skipAuthors`, `prComment`) keep branch enforcement scoped strictly to the repositories and branches that want it. Full schema presets live in [`pkl/Kazix.pkl`](pkl/Kazix.pkl).

<a id="github-action"></a>

## GitHub Action

Run `kazix ci release-pr` on pushes to `main` using the composite action in [`action.yml`](action.yml):

```yaml
on:
  push:
    branches: [main]

permissions:
  contents: write
  pull-requests: write
  id-token: write

jobs:
  release-pr:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0

      - uses: Hebilicious/kazix@v1
        with:
          version: "0.1.0"
          oidc-url: https://<your-kazix-app>.workers.dev
          post-version-command: cargo fmt --all
```

See [`action/`](action/README.md) for all action inputs and outputs.

<a id="hosted-github-app"></a>

## Hosted GitHub App

[`crates/kazix-app`](crates/kazix-app/README.md) runs Kazix on Cloudflare Workers as a GitHub App compiled from the same `kazix-core` crate (`default-features = false`, `wasm32-unknown-unknown`). Install it once on `All repositories`:

- Repositories without `.kazix/config.json` or `kazix.json` return an instant `200` no-op after a single read-only tree check.
- Deterministic repositories get automatic `kazix-release/<base>` PR updates via the Git Data API on every push.
- `POST /token` exchanges a GitHub Actions OIDC JWT (verified via RS256 JWKS) for a short-lived single-repository installation token, scoped to `allowedRefs` (default branch only unless opted in) and `allowedWorkflows`.
- Repositories configured with `kazix.pkl` commit `.kazix/config.json` (generated by `pkl eval -f json kazix.pkl > .kazix/config.json`) so the Worker can enforce their exact policy without executing Pkl at the edge.

<a id="feature-comparison"></a>

## Feature comparison

Kazix targets agent-driven repositories and polyglot monorepos. It combines structured change notes with authored narrative releases, a zero-secret Cloudflare Worker GitHub App, and a single static Rust binary, while leaving registry publishing to tag-triggered CI workflows.

| Capability | Kazix | release-please | Changesets |
| --- | --- | --- | --- |
| Structured change notes (`.kazix/notes/*.json`) | Yes | No | Yes (`.changeset/*.md`) |
| Conventional Commits fallback | Planned | Yes | No |
| Strict file ownership and PR branch checks (`kazix check`) | Yes | No | No |
| Branch-time version bumping (`bump: "branch"`) | Yes | No | No |
| Unversioned packages and `### Internal` note folding | Yes | No | No |
| Authored releases (media validation, translations, fingerprints) | Yes | No | No |
| In-app TypeScript release modules and build verification | Yes | No | No |
| JSON, TOML, `Cargo.lock`, and marker-free regex version sync | Yes | Partial (markers / JSONPath / TOML) | No (`package.json` only) |
| YAML, XML, and tag-only (Go) version targets | Planned | Yes | No |
| `0.x` pre-major semver, prereleases, snapshots, and version overrides | Planned | Partial (no snapshots) | Partial (prereleases, snapshots) |
| Internal dependency cascades | Yes (`patch` cascade) | Yes (workspace plugins) | Yes |
| Rewrite internal dependency ranges and configurable cascade levels | Planned | Yes (workspace plugins) | Yes |
| Linked and fixed version groups with optional group tags | Planned | Yes (`linked-versions`) | Partial (no group tags) |
| Automated release PR (`kazix-release/<base>`) | Yes | Yes | Yes (`changesets/action`) |
| Unified release-PR merge to git tags and optional draft GitHub Releases | Planned (`kazix github release` runs separately) | Yes | Partial (tags on publish; no drafts) |
| Configurable per-package release PRs and non-default release branches | Planned | Yes | No |
| Rich Markdown note details, commit/PR links, and changelog templates | Planned (full Markdown in `authored` mode) | Yes | Yes |
| Stack-aware PR status comment (`branchCheck.prComment`) | Planned | No | Partial (Changeset Bot) |
| Workspace manifest sync (`pnpm`, `npm`, `yarn`, `Cargo`) | Planned (explicit config sync) | Partial (workspace plugins) | Yes (runtime auto-discovery) |
| Zero-secret Cloudflare Worker GitHub App and Actions OIDC broker | Yes (`kazix-app`) | No | No |
| Typed Pkl config with presets and JSON fallback | Yes | No (JSON only) | No (JSON only) |
| Single static Rust binary with uniform JSON verdicts | Yes | No (Node.js) | No (Node.js) |
| Interactive TUI note prompt | Out of scope (agent-first CLI) | No | Yes |
| Built-in package-manager registry publisher | Out of scope (tag-triggered CI) | No | Yes (`changeset publish`) |

### Parity roadmap checklist

Tick items off here and flip their table status from `Planned` to `Yes` as each capability ships:

- [ ] `0.x` pre-major semver rules, prerelease channels, snapshots, and explicit version overrides
- [ ] Linked and fixed version groups with optional group tags (for example `npm/v{version}`)
- [ ] Format-preserving internal dependency range rewrites (`package.json`, `Cargo.toml`, `jsr.json`) and configurable cascade levels (`patch`, `minor`, `none`)
- [ ] Conventional Commits fallback source (`notes`, `commits`, `notes-or-commits`) with `bootstrapSha`
- [ ] Unified release-PR merge to git tags and optional `draft: true` GitHub Releases with structured JSON outputs
- [ ] Tag-only versioned packages (Go modules), format-preserving `yaml` and `xml` version files, and `pythonPackage` / `goModule` Pkl presets
- [ ] `kazix workspace sync` and drift checks for `pnpm`, `npm`, `yarn`, and `Cargo` workspaces
- [ ] Multi-paragraph Markdown `note.details`, commit/PR links, and configurable changelog templates
- [ ] Stack-aware PR status comments in `kazix-app` for `branchCheck.prComment`
- [ ] Configurable release PR strategy (`combined` vs `per-package`) and `app.releaseBranches`

<a id="workspace"></a>

## Workspace

| Component | Role | Guide |
| --- | --- | --- |
| [`crates/kazix-core`](crates/kazix-core) | Pure Rust domain engine (config parsing, ownership, version rewriters, cascades, changelogs, release validation) | [crates/kazix-core/README.md](crates/kazix-core/README.md) |
| [`crates/kazix-cli`](crates/kazix-cli) | Single static `kazix` binary powered by AcidCat (`acid-cat-core`) | [crates/kazix-cli/README.md](crates/kazix-cli/README.md) |
| [`crates/kazix-app`](crates/kazix-app) | Cloudflare Worker GitHub App (`POST /webhook`, `POST /token`, `GET /health`) | [crates/kazix-app/README.md](crates/kazix-app/README.md) |
| [`pkl/`](pkl) | Typed `Kazix.pkl` schema package and presets (`npmPackage`, `jsrPackage`, `cargoPackage`, `cargoWorkspacePackage`, `webApp`, `toolingPackage`) | [pkl/README.md](pkl/README.md) |
| [`action/`](action) | Composite GitHub Action (`Hebilicious/kazix@v1`), installer, and `proto` plugin manifest | [action/README.md](action/README.md) |

## Development

[proto](https://moonrepo.dev/proto) installs all toolchains from `.prototools`, and [Moon](https://moonrepo.dev) runs every workspace check:

```sh
proto install
moon run root:check root:test root:wasm pkl:test action:lint action:test
```

## License

[MIT](LICENSE)
