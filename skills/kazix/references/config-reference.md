# `kazix.pkl` configuration reference

Kazix evaluates `kazix.pkl` natively in pure Rust and WebAssembly with no external `pkl` binary. Network and environment reads are disabled during evaluation; repo-relative `.pkl` imports are supported.

## Header

Amend the canonical schema package (or `"kazix:/Kazix.pkl"` for bundled resolution):

```pkl
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.5.1#/Kazix.pkl"
```

## Package presets

Package matching runs in declaration order, so place narrower or `tooling` packages before a catch-all `**` package.

| Preset | Signature | Defaults |
| --- | --- | --- |
| `module.npmPackage` | `(dir: String)` | `<dir>/**`, `package.json` (`release` bump), `CHANGELOG.md` |
| `module.jsrPackage` | `(dir: String)` | `<dir>/**`, `jsr.json` (`release` bump), `CHANGELOG.md` |
| `module.cargoPackage` | `(dir: String, crateName: String)` | `src/**` + `Cargo.toml`, `Cargo.toml` (`release` bump) and optional `<dir>/Cargo.lock`, `CHANGELOG.md` |
| `module.cargoWorkspacePackage` | `(dir: String, crateName: String, lockfile: String)` | `src/**` + `Cargo.toml`, updates `Cargo.toml` and `Cargo.lock`, `CHANGELOG.md` |
| `module.pythonPackage` | `(dir: String)` | `<dir>/**`, `pyproject.toml` (`[project] version`, `release` bump), `CHANGELOG.md` |
| `module.goModule` | `(dir: String)` | `<dir>/**`, tag-derived version (`<dir>/v{version}`, `release` bump), `CHANGELOG.md` |
| `module.webApp` | `(dir: String)` | `<dir>/**`, `package.json` (`release` bump), no `CHANGELOG.md` |
| `module.toolingPackage` | `(globs: Listing<String>)` | Unversioned package; notes fold into `### Internal` on the next release |

### Extending a preset

- **Dependencies:** Add `dependsOn { "core" }` to cascade `patch` bumps when `"core"` releases.
- **Branch-time bumps:** Override `version { bump = "branch" }` when a package's version must rise on the feature branch itself.
- **Extra version files:** Add extra targets via `version { extraFiles { ... } }` so the preset's default manifest is not duplicated. To replace the default list completely, assign `version { files = new { ... } }`.
- **Per-package overrides:** Set `changelog = null`, `tag = "{package}@{version}"`, or `releaseMode = "authored" | "deterministic"`.

### Version file types

| Class | Required fields | Example target |
| --- | --- | --- |
| `JsonVersionFile` | `path`, `key` (dotted path) | `package.json`, `jsr.json` |
| `TomlVersionFile` | `path`, `table`, `key` | `Cargo.toml` (`table = "package"`) |
| `CargoLockVersionFile` | `path`, `` `package` `` (optional: `optional = true` skips when absent) | `Cargo.lock` |
| `YamlVersionFile` | `path`, `key` (dotted path) | `action.yml`, YAML manifests |
| `XmlVersionFile` | `path`, `xpath` | XML manifests |
| `PatternVersionFile` | `path`, `pattern` (must contain `(?<version>...)`) | Version constants in source files |

## Publication

Set `release.publish` to `none` (versions and notes), `tag` (create only the ref), `draft` or `release` (default). Packages and tagged groups can override `publish` independently. Replace legacy `draft = true` with `publish = "draft"` before adding a repository policy. Untagged groups publish nothing. Tagged groups need combined PRs. Only fixed groups can replace package tags. Keep a tag publisher for tag-derived versions and commit cutoffs.

## Top-level blocks

```pkl
base = "origin/main"
notes = ".kazix/notes"
releases = ".kazix/releases"

derived {
  "generated/**"
}

release {
  `package` = "app"           // single-release mode (omit for multi-package)
  mode = "deterministic"      // "authored" | "deterministic"
  source = "notes"            // "notes" | "commits" | "notes-or-commits"
  commitTypes {               // optional overrides/extensions for Conventional Commit types
    ["refactor"] { bump = "patch"; kind = "improvement"; section = "Code Refactoring" }
    ["perf"] { bump = "none" }
  }
  tag = "v{version}"          // or "{package}@{version}"
  modules = "src/releases"    // optional TS release module output directory
  areas { "CLI"; "API" }      // optional required bold prefixes in authored lists
  languages {
    new ReleaseLanguage { tag = "fr"; since = "0.5.1" }
  }
  postVersionCommand = "cargo fmt --all"
}

branchCheck {
  enabled = true
  skipUnversionedOnly = true
  skipBranches { "renovate/**"; "dependabot/**" }
  skipAuthors { "dependabot[bot]" }
  prComment = false
}

app {
  enabled = true
  webhookReleasePr = false    // disable webhook PR writer when Actions runs kazix ci release-pr
  oidcToken = true
  allowedRefs { "refs/heads/main" }
  allowedWorkflows { ".github/workflows/kazix-release.yml" }
}
```

## Choosing webhook mode vs Actions + OIDC

Run only one release PR writer per repository:

- **Webhook mode (`app.webhookReleasePr = true`, default):** Use for private repositories (zero GitHub Actions minutes) and standard repositories that need no `postVersionCommand`. Do not run `kazix ci release-pr` in GitHub Actions while `webhookReleasePr = true`.
- **Actions + OIDC (`app.webhookReleasePr = false`, `app.oidcToken = true`):** Use for repositories that need `postVersionCommand`, overlapping path globs, or full local git history. Setting `webhookReleasePr = false` disables both push release-PR updates and merged-PR tag/release publication in `kazix-app` while keeping `POST /token` and PR branch checks active; run `kazix ci release-pr` and `kazix github release` from Actions.
- **Webhook release PRs + tag-triggered OIDC workflows:** Keep `webhookReleasePr = true` and `oidcToken = true`, add the tag glob to `allowedRefs` (for example `"refs/tags/v*"`, since `allowedRefs` defaults to the default branch only) and gate `allowedWorkflows` to the tag-triggered release workflow (for example `.github/workflows/release.yml`), and do not run `kazix ci release-pr` in Actions.

Note: `package` is a Pkl keyword and must be backticked as `` `package` `` in `release` and `CargoLockVersionFile`.
