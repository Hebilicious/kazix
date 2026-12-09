# Kazix Pkl schema

Typed [Pkl](https://pkl-lang.org) configuration package (`Kazix.pkl`) evaluated into the canonical Kazix JSON schema via `pkl eval -f json`.

## Presets

| Preset | Signature | Configures |
| --- | --- | --- |
| `npmPackage` | `(dir: String) -> Package` | `<dir>/**`, release bump on `package.json`, `CHANGELOG.md` |
| `jsrPackage` | `(dir: String) -> Package` | `<dir>/**`, release bump on `jsr.json`, `CHANGELOG.md` |
| `cargoPackage` | `(dir: String, crateName: String) -> Package` | `src/**` + `Cargo.toml`, release bump on `Cargo.toml`, `CHANGELOG.md` |
| `cargoWorkspacePackage` | `(dir: String, crateName: String, lockfile: String) -> Package` | `src/**` + `Cargo.toml`, updates both `Cargo.toml` and workspace `Cargo.lock`, `CHANGELOG.md` |
| `webApp` | `(dir: String) -> Package` | `<dir>/**`, release bump on `package.json` without `CHANGELOG.md` |
| `toolingPackage` | `(globs: Listing<String>) -> Package` | Unversioned package that folds `internal` notes into the next release |

## Monorepo example

```pkl
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.0#/Kazix.pkl"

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

If you also use the hosted [`kazix-app`](../crates/kazix-app/README.md) Worker with a `kazix.pkl` repository, commit the evaluated snapshot alongside `kazix.pkl`:

```sh
pkl eval -f json kazix.pkl > .kazix/config.json
```

More examples live in [`examples/`](examples).

## Entry commands

```sh
moon run pkl:test
```
