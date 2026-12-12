# kazix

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
