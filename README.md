<div align="center">

<p>
  <img src="docs/assets/kazix-banner.jpg" alt="Kazix: a matte white-ceramic biomechanical stalker with massive dark curved triple scythe-blades crouched on a calibrated release build plate inside a vast precision atelier lined with library volumes, hanging change notes, brass semver counters, and violet dependency prisms." width="100%">
</p>

<h1>Kazix</h1>

<p><strong>Release notes, semantic versions, changelogs, and CI release automation for single-product repositories and monorepos.</strong></p>

<p>
  <a href="https://github.com/Hebilicious/kazix/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/Hebilicious/kazix/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/Hebilicious/kazix/releases"><img alt="Release" src="https://img.shields.io/github/v/release/Hebilicious/kazix?label=release"></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-a855f7"></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-b7410e?logo=rust&logoColor=white">
  <img alt="Pkl" src="https://img.shields.io/badge/config-Pkl-6b9543">
  <img alt="Cloudflare Workers" src="https://img.shields.io/badge/Cloudflare-Workers-f38020?logo=cloudflare&logoColor=white">
</p>

<p>
  <a href="#quick-start">Quick start</a> ·
  <a href="#release-modes">Release modes</a> ·
  <a href="#choose-who-publishes-each-release">Publication</a> ·
  <a href="#configuration">Configuration</a> ·
  <a href="#github-action">GitHub Action</a> ·
  <a href="#hosted-github-app">Hosted GitHub App</a> ·
  <a href="#feature-comparison">Feature comparison</a> ·
  <a href="#workspace">Workspace</a>
</p>

</div>

Kazix tracks package changes as structured notes under `.kazix/notes/*.json`, calculates semantic bumps and internal dependency cascades, writes release artifacts, and publishes GitHub Releases. You configure it once with typed [Pkl](https://pkl-lang.org) presets in `kazix.pkl` — evaluated natively in Rust and WebAssembly with no external `pkl` binary required.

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
kazix = "0.5.1"

[plugins.tools]
kazix = "https://raw.githubusercontent.com/Hebilicious/kazix/main/proto/kazix.toml"
```

### 2. Configure your repository

Use typed presets in [`kazix.pkl`](pkl/README.md):

```pkl
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.5.1#/Kazix.pkl"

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
  "tags": ["core@0.2.0", "cli@0.1.1"],
  "publications": [
    {"kind":"package","target":"core","version":"0.2.0","previousVersion":"0.1.0","tag":"core@0.2.0","policy":"release","packages":[["core","0.2.0"]]},
    {"kind":"package","target":"cli","version":"0.1.1","previousVersion":"0.1.0","tag":"cli@0.1.1","policy":"release","packages":[["cli","0.1.1"]]}
  ],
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

`kazix release notes` defaults to Markdown and `kazix schema` defaults to Pkl; both accept `--json`. Other commands emit JSON on stdout and exit `0` on success or `1` with `{ "_tag": "refused", "problems": [...] }` when a check fails. See [`crates/kazix-cli`](crates/kazix-cli/README.md) for all capabilities and aliases.

## How releases flow

```text
feature branch ──(kazix note add / kazix check)──▶ main
                                                     │
        ┌────────────────────────────────────────────┴───────────────────────────────────────────┐
        ▼                                                                                        ▼
  kazix-app Worker (webhook on push)                                    Hebilicious/kazix@v1 Action (OIDC /token)
  evaluates kazix.pkl natively in WASM                                  runs kazix ci release-pr + postVersionCommand
        │                                                                                        │
        └────────────────────────────────────────────┬───────────────────────────────────────────┘
                                                     ▼
                                     opens / updates kazix-release/<base>
                                                     │
                                         merge release PR ──▶ App or kazix github release
```

### Choose webhook mode or Actions + OIDC

Run only one release PR writer per repository. Running `kazix ci release-pr` in GitHub Actions while `app.webhookReleasePr = true` causes `kazix-app` and Actions to race on the same `kazix-release/<base>` branch.

| Mode | `kazix.pkl` setting | Release PR and merge publication | Best for |
| --- | --- | --- | --- |
| **Webhook mode** (default) | `app { webhookReleasePr = true }` | `kazix-app` updates `kazix-release/<base>` on push and publishes tags and GitHub Releases when it merges | Private repositories (zero Actions minutes) and standard repositories that need no post-version commands or custom workflow YAML |
| **Actions + OIDC** | `app { webhookReleasePr = false; oidcToken = true; allowedRefs { ... }; allowedWorkflows { ... } }` | GitHub Actions runs `kazix ci release-pr` and `kazix github release` using a token from `POST /token` | Repositories that need `postVersionCommand` (`cargo fmt`, lockfile regeneration, codegen), overlapping path globs, or full local git history |

Setting `app.webhookReleasePr = false` disables both webhook release PR updates and webhook tag/release publication on merged release PRs, while keeping `POST /token` OIDC exchange and PR branch checks active. You can still combine `webhookReleasePr = true` with `oidcToken = true` when Actions only uses `/token` for tag-triggered asset uploads or floating tags (include the matching tag glob in `app.allowedRefs`, such as `"refs/tags/v*"`, since `allowedRefs` defaults to the default branch only), not for `kazix ci release-pr`.

<a id="release-modes"></a>

## Release modes

Choose `authored` or `deterministic` in `release.mode` or override per package with `package.releaseMode`.

| Mode | Source of truth | Outputs produced | Best for |
| --- | --- | --- | --- |
| `authored` | `.kazix/releases/<version>/release.md` (or `<pkg>/<version>/release.md`) | Synced `CHANGELOG.md`, media validation, optional translated `release.<lang>.md` with source fingerprints, TypeScript release modules, GitHub Release body + assets | User-facing products with rich changelogs, media, and localized release notes |
| `deterministic` | `.kazix/notes/*.json`, Conventional Commits, and `dependsOn` cascades | Generated `CHANGELOG.md` entries (`### Features`, `### Improvements`, `### Fixes`, `### Updated dependencies`, `### Internal`), consumed notes, GitHub Release notes | Libraries, CLIs, and automated `kazix-release/<base>` PRs |

### Breaking changes

Generated changelogs, release PRs, and GitHub releases start each affected package with **⚠ BREAKING CHANGES**. Kazix lists migration instructions from each `BREAKING CHANGE:` or `BREAKING-CHANGE:` footer there. With a header like `feat(cli)!: rename call` and no footer, it uses the summary. The summary also stays in its usual category, including custom sections.

The default is `release.breakingChanges = "section"`. To show each entry once with a **Breaking** label and any footer text beneath it, set

```pkl
release {
  breakingChanges = "inline"
}
```

- Commits need `!` or a breaking footer. A `commitTypes` rule that only sets `bump = "major"` changes the version without declaring a break. Hidden commits stay hidden.
- JSON notes use the original bump for each package. For example, `"changes": {"api": "major", "cli": "patch"}` warns only API readers, even in a fixed group or with `preMajor.majorAsMinor`. A single release configured with `release.package` collects warnings from all versioned packages. With `notes-or-commits`, record the break in the explicit note because it takes precedence.
- In changelog templates, `{{default_sections}}` follows the configured layout. A standalone `{{entry}}` includes the inline label. To format the raw summary yourself, use `{{#breaking}}**Breaking** · {{/breaking}}{{summary}}` inside a note list. Include `{{section}}` in the PR template's `{{#packages}}` block to show those entries.
- For authored releases, write the warning in the release body.

## Choose who publishes each release

Use `release.mode` to choose how to write notes. Use `release.publish` to choose what happens on a merged release PR or when you run `kazix github release`.

| `publish` | Version and notes | Git tag | GitHub Release |
| --- | --- | --- | --- |
| `none` | Yes | No | None |
| `tag` | Yes | Yes | None |
| `draft` | Yes | Yes | Draft |
| `release` | Yes | Yes | Published |

A package and a tagged version group each inherit the repository default independently. In this example, an external consumer owns the CLI release, Kazix drafts the SDK release, and the site only gets version and changelog updates.

```pkl
amends "kazix:/Kazix.pkl"

packages {
  ["cli"] = (module.npmPackage("cli")) { publish = "tag" }
  ["sdk"] = (module.npmPackage("sdk")) { publish = "draft" }
  ["site"] = module.npmPackage("site")
}
release {
  mode = "deterministic"
  publish = "none"
}
```

A group without a tag only coordinates version bumps. A tagged group needs combined release PRs. Set `replacePackageTags = true` on a fixed group to publish only its group tag. The group tag then supplies the version and commit cutoff for members. Linked packages can advance separately and must keep their own baselines. A package with empty `version.files` reads its version from tags. That setting is independent of `publish = "tag"`. Tag-derived versions and commit-based note sources require an effective tag publisher.

### Migrate an existing repository

1. Upgrade the CLI, schema and any publishing App or Action together. The Action downloads a separate binary. Pin a build that supports `publish` before enabling the policy.
2. Omit both settings to keep published releases. Replace legacy `release.draft = true` with `release.publish = "draft"` or explicit `false` with `"release"`. Setting both is an error. The CLI flag `--draft` only changes `release` to `draft`.
3. Run `kazix release plan` with a pending note. Check `publications` for the intended targets, policies and tags. Use distinct tag patterns across products. A collision fails before publication.
4. Choose one writer for each tag. The hosted App handles merged release PRs. For CLI publication, check out full history and tags, then run `kazix github release --commit "$RELEASE_SHA"`. Retry the same revision after a failure. Kazix refuses conflicting refs and leaves unmarked GitHub Releases alone, including releases created before ownership markers.

### Consume a tag from another workflow

The CLI and merged webhook return `publications`. The composite Action exports it as JSON. Each record includes `kind`, `target`, `version`, `tag`, `sha`, `policy`, `packages` and `result`. A known prior version appears as `previousVersion`. Release metadata can include `releaseId` and `releaseUrl`. Results are `skipped`, `tagged`, `created`, `updated` or `unchanged`. A skipped tag is only a proposed name. Use the tag and SHA as a replay key, including on unchanged results.

For a same-workflow handoff, pass the Action's `publications` output through the `PUBLICATIONS` environment variable. Run the consumer in a full checkout with read access to the repository.

```sh
set -eu
record=$(printf '%s' "$PUBLICATIONS" | jq -ce '.[] | select(.kind == "package" and .target == "cli" and .policy == "tag")')
tag=$(printf '%s' "$record" | jq -r .tag)
sha=$(printf '%s' "$record" | jq -r .sha)
git fetch origin "refs/tags/$tag:refs/tags/$tag"
test "$(git rev-parse "refs/tags/$tag^{commit}")" = "$sha"
kazix release notes --tag "$tag" > notes.md
kazix release notes --tag "$tag" --json > notes.json
```

Build from the verified SHA. The notes command reads the tagged configuration and authored, deterministic or grouped notes offline. It fails for missing or ambiguous notes. The external consumer decides how to distribute artifacts and whether to create a GitHub Release.

Grant the writer `contents: write`. Opening PRs also needs `pull-requests: write`, and exchanging OIDC credentials needs `id-token: write`. A tag push made with the workflow's `GITHUB_TOKEN` does not trigger a second push workflow. Use the same workflow's outputs or a GitHub App installation token for tag-triggered automation. Filter tag events by product and fetch the tagged revision before reading notes.

<a id="configuration"></a>

## Configuration

Kazix supports six format-preserving version target types in any combination per package:

| Format | Target field | Typical file |
| --- | --- | --- |
| `json` | Dotted key path (`key: "version"`) | `package.json`, `jsr.json` |
| `toml` | Table and key (`table: "package"`, `key: "version"`) | `Cargo.toml` |
| `cargo-lock` | Package stanza (`package: "my-crate"`) | `Cargo.lock` |
| `yaml` | Key path | YAML manifest |
| `xml` | Element or attribute XPath | XML manifest |
| `pattern` | Regex with `(?<version>...)` capture | Version constants in `.ts`, `.rs`, or config files |

Optional `branchCheck` policy controls (`enabled`, `skipUnversionedOnly`, `skipBranches`, `skipAuthors`, `prComment`) keep branch enforcement scoped strictly to the repositories and branches that want it. Run `kazix schema` (or read [`pkl/Kazix.pkl`](pkl/Kazix.pkl)) for all presets and config fields.

<a id="github-action"></a>

## GitHub Action

Run `kazix ci release-pr` (and `kazix github release` when `app.webhookReleasePr = false`) on pushes to `main` using the composite action in [`action.yml`](action.yml):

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
          version: "0.5.1"
          command: github release
          oidc-url: https://<your-kazix-app>.workers.dev

      - uses: Hebilicious/kazix@v1
        with:
          version: "0.5.1"
          oidc-url: https://<your-kazix-app>.workers.dev
          post-version-command: cargo fmt --all
```

Set `app.webhookReleasePr = false` in `kazix.pkl` when using this workflow so `kazix-app` does not race on the release PR or duplicate publication. See [`action/`](action/README.md) for all action inputs and outputs.

<a id="hosted-github-app"></a>

## Hosted GitHub App

[`crates/kazix-app`](crates/kazix-app/README.md) runs Kazix on Cloudflare Workers as a GitHub App compiled from the same `kazix-core` crate (`default-features = false`, `wasm32-unknown-unknown`). Install it once on `All repositories`:

- Repositories without `kazix.pkl` return an instant `200` no-op after a single read-only tree check.
- When `app.webhookReleasePr = true` (default), deterministic repositories get automatic `kazix-release/<base>` PR updates via the Git Data API on pushes to configured release branches.
- `POST /token` exchanges a GitHub Actions OIDC JWT (verified via RS256 JWKS) for a short-lived single-repository installation token, scoped to `allowedRefs` (default branch only unless opted in) and `allowedWorkflows`.
- `kazix.pkl` and its repo-relative `.pkl` imports are evaluated directly inside the Worker in pure Rust/WASM using the bundled `Kazix.pkl` schema, with no JSON snapshot files or external `pkl` binary needed.

<a id="feature-comparison"></a>

## Feature comparison

Each tool optimizes for a different workflow: `release-please` is commit-driven across many languages, Changesets is built around JS/TS workspaces with interactive prompts and npm publishing, and Kazix is agent-first with explicit config, authored releases, and a zero-secret Cloudflare Worker GitHub App.

**Legend:** ✅ Supported · 🟡 Partial (subset, plugin, or separate step) · ➖ Intentional non-goal (Kazix) · ❌ Not supported

| Feature | Kazix | release-please | Changesets |
| --- | :---: | :---: | :---: |
| Automated release PRs | ✅ | ✅ | ✅ |
| Structured change note files | ✅ | ❌ | ✅ |
| Strict file-ownership and PR branch checks | ✅ | ❌ | ❌ |
| Branch-time version bumping | ✅ | ❌ | ❌ |
| Marker-free regex version targets | ✅ | ❌ | ❌ |
| Unversioned packages and `### Internal` note folding | ✅ | ❌ | ❌ |
| Authored narrative releases (media, translations, fingerprints) and TS app modules | ✅ | ❌ | ❌ |
| Zero-secret hosted GitHub App and Actions OIDC token broker | ✅ | ❌ | ❌ |
| Single static native binary with JSON verdicts (no Node.js) | ✅ | ❌ | ❌ |
| Typed config schema with presets (`kazix.pkl`, native Rust/WASM eval) | ✅ | ❌ | ❌ |
| JSON, TOML, YAML and XML updates, Python presets and Go module tags | ✅ | ✅ | ❌ |
| Internal dependency cascades and manifest range rewrites | ✅ | ✅ | ✅ |
| Rich Markdown changelogs, commit/PR links, and custom templates | ✅ | ✅ | ✅ |
| Conventional Commits as change source | ✅ | ✅ | ❌ |
| `0.x` pre-major semver, prereleases, and version overrides | ✅ | ✅ | 🟡 |
| Snapshot / canary releases | ✅ | ❌ | ✅ |
| Linked and fixed version groups | ✅ | ✅ | ✅ |
| Automatic tags and (draft) GitHub Releases on release PR merge | ✅ | ✅ | 🟡 |
| Separate per-package release PRs and non-default release branches | ✅ | ✅ | ❌ |
| PR status comment bot | ✅ | ❌ | ✅ |
| Explicit workspace config sync | ✅ | ❌ | ❌ |
| Interactive TUI prompt for authoring notes | ➖ | ❌ | ✅ |
| Runtime workspace auto-discovery (`pnpm`, `npm`, `yarn`) | ➖ | 🟡 | ✅ |
| Built-in package-manager registry publishing | ➖ | ❌ | ✅ |

### Intentional non-goals

- **No interactive TUI.** Kazix is designed for automation and coding agents; commands take explicit flags and emit structured JSON verdicts.
- **No built-in registry publisher.** Kazix stops at release PRs, git tags, and GitHub Releases so package publishing stays in tag-triggered CI workflows instead of wrapping package managers.
- **No runtime workspace auto-discovery.** Packages and dependencies stay explicit in `kazix.pkl` so the CLI and Cloudflare Worker evaluate the same configuration.

<a id="workspace"></a>

## Workspace

| Component | Role | Guide |
| --- | --- | --- |
| [`crates/kazix-core`](crates/kazix-core) | Pure Rust domain engine (config parsing, ownership, version rewriters, cascades, changelogs, release validation) | [crates/kazix-core/README.md](crates/kazix-core/README.md) |
| [`crates/kazix-cli`](crates/kazix-cli) | Single static `kazix` binary powered by AcidCat (`acid-cat-core`) | [crates/kazix-cli/README.md](crates/kazix-cli/README.md) |
| [`crates/kazix-app`](crates/kazix-app) | Cloudflare Worker GitHub App (`POST /webhook`, `POST /token`, `GET /health`) | [crates/kazix-app/README.md](crates/kazix-app/README.md) |
| [`pkl/`](pkl) | Typed `Kazix.pkl` schema package and presets (`npmPackage`, `jsrPackage`, `cargoPackage`, `cargoWorkspacePackage`, `pythonPackage`, `goModule`, `webApp`, `toolingPackage`) | [pkl/README.md](pkl/README.md) |
| [`action/`](action) | Composite GitHub Action (`Hebilicious/kazix@v1`), installer, and `proto` plugin manifest | [action/README.md](action/README.md) |
| [`skills/kazix/`](skills/kazix) | Repo-distributable coding-agent skill covering deterministic notes and authored releases | [skills/kazix/SKILL.md](skills/kazix/SKILL.md) |
| [`evals/`](evals) | Repeatable coding-agent evaluation harness verifying Kazix workflows in isolated git fixtures | [evals/README.md](evals/README.md) |
| [`brand/`](brand) | Cohesive brand identity: SVGs, favicons, `kazix-release` GitHub App avatars, and WebGPU/WebGL2 `LivingPlate` hero | [brand/README.md](brand/README.md) |

## Development

[proto](https://moonrepo.dev/proto) installs all toolchains from `.prototools`, and [Moon](https://moonrepo.dev) runs every workspace check:

```sh
proto install
moon run root:check root:test root:wasm pkl:test action:lint action:test
```

## License

[MIT](LICENSE)
