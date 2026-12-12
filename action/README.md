# Kazix Composite GitHub Action

Composite GitHub Action (`Hebilicious/kazix@v1`) that downloads and caches the pinned static `kazix` binary, verifies its `SHA256SUMS.txt` digest, exchanges GitHub Actions OIDC tokens with [`kazix-app`](../crates/kazix-app/README.md) when configured, and runs `kazix ci release-pr` (or any subcommand) with zero Node.js or `proto` setup.

## Usage with OIDC token exchange

```yaml
name: Release PR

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

      - id: kazix
        uses: Hebilicious/kazix@v1
        with:
          version: "0.2.0"
          oidc-url: https://<your-kazix-app>.workers.dev
          post-version-command: cargo fmt --all
```

When `oidc-url` is omitted, pass an explicit `token` input or let the action fall back to `github.token`.

## Inputs

| Input | Default | Description |
| --- | --- | --- |
| `version` | `"0.3.0"` | Kazix release version without leading `v`, or `"latest"` |
| `command` | `"ci release-pr"` | Kazix command and subcommand to run |
| `base` | `""` | Base branch override forwarded via `--base` |
| `token` | `""` | Explicit GitHub token (takes precedence over `oidc-url`) |
| `oidc-url` | `""` | Base URL of the `kazix-app` Worker for `/token` exchange |
| `oidc-audience` | `"kazix-app"` | Audience requested from GitHub Actions OIDC |
| `post-version-command` | `""` | Command run after bumping versions in `ci release-pr` |
| `args` | `""` | Extra CLI arguments appended after built-in flags |
| `working-directory` | `"."` | Directory in which to run Kazix |

## Outputs

| Output | Description |
| --- | --- |
| `has_pending` | `"true"` or `"false"` indicating whether releasable notes remain |
| `bumped_packages` | JSON array of bumped package names exported by `ci release-pr` |
| `pr_url` | Created or updated Release PR URL when `has_pending` is `"true"` |
| `released` | Whether publication changed any target |
| `tags` | JSON array of changed tags |
| `packages` | JSON array of changed package, version and tag records |
| `publications` | JSON array of [per-target results](../README.md#consume-a-tag-from-another-workflow), including unchanged and skipped targets |
| `binary` | Cached path to the downloaded `kazix` executable |

Both `uses: Hebilicious/kazix@v1` (root [`action.yml`](../action.yml)) and `uses: Hebilicious/kazix/action@v1` ([`action/action.yml`](action.yml)) point to the identical composite definition.

## Entry commands

```sh
moon run action:lint
moon run action:test
```
