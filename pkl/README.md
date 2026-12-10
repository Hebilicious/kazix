# Kazix Pkl schema

Typed [Pkl](https://pkl-lang.org) configuration package (`Kazix.pkl`) embedded directly in `kazix-core` and evaluated natively in pure Rust and `wasm32-unknown-unknown` via `pklr` (no external `pkl` binary required).

## Presets

| Preset | Signature | Configures |
| --- | --- | --- |
| `npmPackage` | `(dir: String) -> Package` | `<dir>/**`, release bump on `package.json`, `CHANGELOG.md` |
| `jsrPackage` | `(dir: String) -> Package` | `<dir>/**`, release bump on `jsr.json`, `CHANGELOG.md` |
| `cargoPackage` | `(dir: String, crateName: String) -> Package` | `src/**` + `Cargo.toml`, release bump on `Cargo.toml`, `CHANGELOG.md` |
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
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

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

## Entry commands

```sh
moon run pkl:test
```
