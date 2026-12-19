# kazix-cli

Single static `kazix` binary built on [AcidCat](https://github.com/Hebilicious/acidcat) (`acid-cat-core`). `kazix release notes` defaults to Markdown and `kazix schema` defaults to Pkl; both accept `--json`. Other commands emit JSON on stdout and exit `0` on success or `1` with `{ "_tag": "refused", "problems": [...] }` when policy or validation rejects an operation.

## Install

```sh
curl -fsSL https://github.com/Hebilicious/kazix/releases/latest/download/install.sh | sh
```

Or build from source in the workspace:

```sh
cargo run -p kazix-cli -- --help
```

## Commands and aliases

| Capability | Alias | Purpose |
| --- | --- | --- |
| `kazix repo init` | `kazix init` | Scaffold `kazix.pkl`, starter GitHub Actions workflow, and optional `.agents/skills/kazix` skill |
| `kazix schema show` | `kazix schema` | Print the bundled `Kazix.pkl` schema (default) or schema metadata with `--json` |
| `kazix workspace sync` | | Discover `pnpm`, `npm`, `yarn`, and `Cargo` workspace packages and `dependsOn` into `kazix.pkl` |
| `kazix workspace check` | | Refuse when workspace manifests drift from `kazix.pkl` |
| `kazix branch check` | `kazix check` | Validate branch notes, coverage, and versions against base (`--base`, `--head`, `--strict`) |
| `kazix note add` | | Create `.kazix/notes/<name>.json` and update touched package versions |
| `kazix notes pending` | `kazix pending` | List pending release notes in the working tree |
| `kazix notes drop` | `kazix drop` | Remove a pending note and record it in another note's `drops` |
| `kazix versions check` | | Verify all configured version files for every package agree |
| `kazix versions write` | `kazix version` | Populate branch notes from touched paths and raise branch-bumped versions |
| `kazix release plan` | | Preview upcoming package bumps, cascades, tags, modes, and folded internal notes |
| `kazix release notes --tag <tag>` | | Read tagged notes offline as Markdown or with `--json` |
| `kazix release init` | | Write empty-body YAML front matter shells for authored releases and optional translation shells |
| `kazix release accept` | `kazix release` | Bump release versions, sync changelogs and modules, and consume notes |
| `kazix release-source show` | | Print the source fingerprint for translating an authored release |
| `kazix app-modules write` | | Generate TypeScript release modules into `release.modules` |
| `kazix app-modules check` | | Verify generated TypeScript release modules match `.kazix/releases` |
| `kazix build check` | | Confirm a built output directory includes every compiled release module chunk |
| `kazix github release` | `kazix github-release` | Create or sync GitHub Releases for authored and deterministic targets |
| `kazix ci release-pr` | | Create or update `kazix-release/<base>`, run hooks, push, and export `GITHUB_OUTPUT` |

## Entry commands

```sh
moon run kazix-cli:check
moon run kazix-cli:test
cargo run -p kazix-cli -- list
```
