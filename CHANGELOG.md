# kazix

## 0.2.1 (2026-12-12)

### Improvements

- Explain how to verify optional post-version commands in CI when migrating to Kazix.

### Fixes

- Preserve external dependencies whose names match a Kazix package key by resolving internal dependencies from manifest names.

### Internal

- Isolate CLI test output from the surrounding GitHub Actions step.
- Use Kazix to prepare release pull requests for its own workspace.
