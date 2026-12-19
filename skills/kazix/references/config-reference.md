# `kazix.pkl` configuration notes

Kazix evaluates `kazix.pkl` natively in pure Rust and WebAssembly with no external `pkl` binary. Network and environment reads are disabled during evaluation; repo-relative `.pkl` imports are supported.

## Live schema and version URI

Do not guess preset signatures, `*VersionFile` classes, or config fields. Read them directly from the installed binary:

```sh
kazix schema        # prints the exact bundled Kazix.pkl schema (presets, classes, defaults)
kazix schema --json # includes version and canonical packageUri for the header
```

Amend the `packageUri` returned by `kazix schema --json`, or `"kazix:/Kazix.pkl"` for bundled resolution without a pinned URL.

## Package matching and extending presets

- **Declaration order wins:** Package path matching runs in declaration order. Place narrower or `tooling` packages before a catch-all `**` package.
- **Dependencies:** Add `dependsOn { "core" }` to cascade `patch` bumps when `"core"` releases (override with `cascadeBump`).
- **Branch-time bumps:** Override `version { bump = "branch" }` when a package's version must rise on the feature branch itself.
- **Extra version files:** Add extra targets via `version { extraFiles { ... } }` so the preset's default manifest is not duplicated. To replace the default list completely, assign `version { files = new { ... } }`.
- **Per-package overrides:** Override `changelog = null`, `tag = "{package}@{version}"`, `publish`, or `releaseMode = "authored" | "deterministic"` on any package.
- **Pkl keyword:** `package` is a Pkl keyword and must be backticked as `` `package` `` in `release` and `CargoLockVersionFile`.

## Publication

Set `release.publish` to `none` (versions and notes), `tag` (create only the ref), `draft`, or `release` (default). Packages and tagged groups can override `publish` independently. Replace legacy `draft = true` with `publish = "draft"` before adding a repository policy. Untagged groups publish nothing. Tagged groups need combined PRs. Only fixed groups can replace package tags (`replacePackageTags = true`). Keep a tag publisher for tag-derived versions (such as `module.goModule`) and commit-based note sources.

## Choosing webhook mode vs Actions + OIDC

Run only one release PR writer per repository:

- **Webhook mode (`app.webhookReleasePr = true`, default):** Use for private repositories (zero GitHub Actions minutes) and standard repositories that need no `postVersionCommand`. Do not run `kazix ci release-pr` in GitHub Actions while `webhookReleasePr = true`.
- **Actions + OIDC (`app.webhookReleasePr = false`, `app.oidcToken = true`):** Use for repositories that need `postVersionCommand` (such as `cargo fmt`, lockfile regeneration, or codegen), overlapping path globs, or full local git history. Setting `webhookReleasePr = false` disables both push release-PR updates and merged-PR tag/release publication in `kazix-app` while keeping `POST /token` and PR branch checks active; run `kazix ci release-pr` and `kazix github release` from Actions.
- **Webhook release PRs + tag-triggered OIDC workflows:** Keep `webhookReleasePr = true` and `oidcToken = true`, add the tag glob to `allowedRefs` (for example `"refs/tags/v*"`, since `allowedRefs` defaults to the default branch only) and gate `allowedWorkflows` to the tag-triggered release workflow (for example `.github/workflows/release.yml`), and do not run `kazix ci release-pr` in Actions.
