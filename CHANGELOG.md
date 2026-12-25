# kazix

## 0.6.9 (2026-12-25)

### Fixes

- Upgrade Cloudflare Worker SDK to worker 0.10.0 (wasm-bindgen 0.2.131) and pin worker-build@^0.10 so Worker deployments do not break on major worker-build releases.

## 0.6.8 (2026-12-25)

### Fixes

- Prevent kazix-app from opening duplicate release PRs when the push webhook runs before the merged release PR webhook creates its tag, and reconcile follow-up release PRs after tagging.

## 0.6.7 (2026-12-22)

### Fixes

- List breaking changes first in generated changelogs, release PRs, and GitHub releases. Set `release.breakingChanges = "inline"` to label entries in their usual sections instead.

## 0.6.6 (2026-12-21)

### Fixes

- Recover deleted historical fixed-group members from the target release commit in kazix github release so deleting a package from a published fixed group preserves release notes and does not fail.

## 0.6.5 (2026-12-21)

### Fixes

- Validate fixed version group membership against each target release commit's kazix.pkl in kazix github release so adding a new package to a published fixed group does not fail.

## 0.6.4 (2026-12-20)

### Fixes

- Read base package versions and deleted file ownership from --base's kazix.pkl during branch checks, and skip per-file git reads and regex recompilation on large rename diffs.

## 0.6.3 (2026-12-20)

### Fixes

- Keep local git tags in sync between kazix github release and kazix ci release-pr

## [0.6.2](https://github.com/Hebilicious/kazix/compare/v0.6.1...v0.6.2) (2026-12-19)

### Fixes

- Use the version group tag in planned package tags, changelog compare links, and Release PR headers when replacePackageTags is enabled ([#79](https://github.com/Hebilicious/kazix/pull/79), [`5d3249c`](https://github.com/Hebilicious/kazix/commit/5d3249c409cbf04e7a7a9f6d97b597b61d84fb32))
- Extract only BREAKING CHANGE and BREAKING-CHANGE footers into commit-derived changelog details instead of copying full commit bodies ([#80](https://github.com/Hebilicious/kazix/pull/80), [`e822fe3`](https://github.com/Hebilicious/kazix/commit/e822fe3325fd0ee8a868b078ac0d876492202f0b))

## 0.6.1 (2026-12-19)

### Improvements

- Enable Cloudflare Workers Observability logs and non-secret request/permission logging on kazix-app

### Fixes

- Resolve OIDC tokens in-process in the composite action and include non-secret GitHub API failure headers in gh errors

## 0.6.0 (2026-12-19)

### Features

- Add kazix schema command, shrink skill config reference to behavioral rules, and document webhook mode vs Actions + OIDC

## 0.5.1 (2026-12-18)

### Improvements

- Migrate kazix-app to cf deploy and automate Worker deployment on stable releases

## 0.5.0 (2026-12-18)

### Features

- Support optional CargoLockVersionFile and automatically sync Cargo.lock in module.cargoPackage when present.
- Allow configuring Conventional Commit types, bumps, custom changelog sections, and hidden entries via release.commitTypes.
- Publish the @kazix/core pure-WASM npm package (backed by kazix-core-wasm) with Pkl config evaluation, generated TypeScript declarations, and Node.js repository loading.

### Improvements

- Query path-scoped commit history via batched GitHub GraphQL in kazix-app to eliminate the 250-commit compare truncation and 50-commit detail cap for infrequently released packages.

### Internal

- Automatically move the floating major Action tag (v1) on every non-prerelease release.

## 0.4.0 (2026-12-12)

### Features

- Render Markdown or JSON notes from the tagged revision with `kazix release notes --tag`.
- Preview package and group publication targets with `kazix release plan`.
- Configure the default publication policy and override it per package or tagged group.
- Read the exact SHA and outcome for each publication from CLI, Action and webhook results.

### Improvements

- Follow the migration guide to hand off tagged releases to an independent publisher.

### Fixes

- Reject conflicting package and group tag names before writing to GitHub.
- Tag deterministic releases at the commit that introduced each changelog version, even after later edits.
- Use replacement group tags for version discovery and commit cutoffs. Refuse split publication of a fixed group.
- Check existing tag SHAs, discover drafts on replay and preserve GitHub Releases created by other publishers.

## 0.3.0 (2026-12-12)

### Features

- Customize release PR titles and release commit messages with `release.templates.prTitle`. Use `{{package_summary}}` for package keys and next versions.

## 0.2.1 (2026-12-12)

### Improvements

- Explain how to verify optional post-version commands in CI when migrating to Kazix.

### Fixes

- Preserve external dependencies whose names match a Kazix package key by resolving internal dependencies from manifest names.

### Internal

- Isolate CLI test output from the surrounding GitHub Actions step.
- Use Kazix to prepare release pull requests for its own workspace.
