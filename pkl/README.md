# Kazix Pkl schema

Typed [Pkl](https://pkl-lang.org) configuration package (`Kazix.pkl`) embedded directly in `kazix-core` and evaluated natively in pure Rust and `wasm32-unknown-unknown` via `pklr` (no external `pkl` binary required).

## Presets

| Preset | Signature | Configures |
| --- | --- | --- |
| `npmPackage` | `(dir: String) -> Package` | `<dir>/**`, release bump on `package.json`, `CHANGELOG.md` |
| `jsrPackage` | `(dir: String) -> Package` | `<dir>/**`, release bump on `jsr.json`, `CHANGELOG.md` |
| `cargoPackage` | `(dir: String, crateName: String) -> Package` | `src/**` + `Cargo.toml`, release bump on `Cargo.toml` and optional `<dir>/Cargo.lock`, `CHANGELOG.md` |
| `cargoWorkspacePackage` | `(dir: String, crateName: String, lockfile: String) -> Package` | `src/**` + `Cargo.toml`, updates both `Cargo.toml` and workspace `Cargo.lock`, `CHANGELOG.md` |
| `webApp` | `(dir: String) -> Package` | `<dir>/**`, release bump on `package.json` without `CHANGELOG.md` |
| `toolingPackage` | `(globs: Listing<String>) -> Package` | Unversioned package that folds `internal` notes into the next release |

To add extra version files to any versioned preset without duplicating its default file, populate `version.extraFiles` (or assign `version { files = new { ... } }` to replace the list explicitly):

```pkl
packages {
  ["sdk"] = (module.npmPackage("packages/sdk")) {
    version {
      extraFiles {
        new JsonVersionFile { path = "packages/sdk/jsr.json"; key = "version" }
        new PatternVersionFile {
          path = "packages/sdk/src/version.ts"
          pattern = #"export const version = "(?<version>[^"]+)""#
        }
      }
    }
  }
}
```

## Monorepo example

```pkl
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.2.0#/Kazix.pkl"

packages {
  ["core"] = module.cargoWorkspacePackage("crates/core", "my-core", "Cargo.lock")
  ["cli"] = (module.cargoWorkspacePackage("crates/cli", "my-cli", "Cargo.lock")) {
    dependsOn { "core" }
  }
  ["tooling"] = module.toolingPackage(new { ".github/**"; "*.md" })
}

release {
  mode = "deterministic"
  postVersionCommand = "cargo fmt --all"
}

app {
  allowedRefs {
    "refs/heads/main"
  }
  allowedWorkflows {
    ".github/workflows/release.yml"
  }
}
```

More examples live in [`examples/`](examples).

## Release PR titles

For deterministic releases, set `release.templates.prTitle` to a single line.
The CLI and GitHub App use the result for the PR title and release commit.
A custom `prBody` can reference it as `{{pr_title}}`.

```pkl
release {
  mode = "deterministic"
  templates {
    prTitle = "chore(release): publish {{package_summary}}"
  }
}
```

`{{package_summary}}` lists the package keys and next versions in release order.
For example, a combined PR gets `chore(release): publish cssforge 0.13.0 and unplugin 0.1.6`.
With `prStrategy = "per-package"`, the second PR gets `chore(release): publish unplugin 0.1.6`.

Omit `prTitle` to keep the default display names and formatting, such as
`Release @hebilicious/cssforge 0.13.0` or
`Release @hebilicious/cssforge@0.13.0, @hebilicious/cssforge-unplugin@0.1.6`.

## Entry commands

```sh
moon run pkl:test
```
