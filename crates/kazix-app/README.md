# kazix-app

Cloudflare Worker GitHub App implementing file-gated Release PR automation and GitHub Actions OIDC token exchange. It depends on `kazix-core` with `default-features = false` so webhook evaluation, dependency cascades, and changelog rendering run natively inside `wasm32-unknown-unknown`.

## Design and security boundaries

- **Zero per-repo secrets.** Install one GitHub App across `All repositories`. Non-Kazix repositories receive an immediate `200 OK` after a read-only contents check; write-scoped tokens are minted only when a repository has releasable packages.
- **Sandboxed native Pkl evaluation.** `kazix.pkl` and its repo-relative `.pkl` imports are fetched via the GitHub Contents API and evaluated directly inside Workers in pure Rust/WASM using the bundled `Kazix.pkl` schema, with network, environment, and arbitrary resource reads disabled. Retired `kazix.json` and `.kazix/config.json` files are refused with a `400` migration error.
- **Scoped OIDC brokering.** `POST /token` verifies RS256 GitHub Actions OIDC tokens against GitHub JWKS before reading repo policy, defaults `allowedRefs` to the repository default branch, checks `allowedWorkflows` against `job_workflow_ref`, and mints a single-repository installation token scoped to `contents: write` and `pull_requests: write`.

## Choosing webhook mode vs Actions + OIDC

Pick one release PR writer per repository so `kazix-app` and GitHub Actions do not edit the same `kazix-release/<base>` branch:

- **Webhook mode (`app.webhookReleasePr = true`, default):** Use for private repositories (zero GitHub Actions minutes) and standard repositories that need no post-version commands. `kazix-app` updates `kazix-release/<base>` on push and publishes tags and GitHub Releases when that PR merges.
- **Actions + OIDC (`app.webhookReleasePr = false`, `app.oidcToken = true`):** Use for repositories that need `postVersionCommand` (such as `cargo fmt`, lockfile regeneration, or codegen), overlapping path globs, or full local git history. Setting `webhookReleasePr = false` turns off both push release-PR webhooks and merged-PR publication in `kazix-app` while keeping `POST /token` and PR branch checks active; GitHub Actions owns `kazix ci release-pr` and `kazix github release`.

If you use webhook mode for release PRs and also need `POST /token` in a tag-triggered release workflow (for example, uploading binaries or updating a floating major tag), keep `webhookReleasePr = true` with `oidcToken = true`, add the tag glob to `app.allowedRefs` (for example `"refs/tags/v*"`, since `allowedRefs` defaults to the default branch only) and `app.allowedWorkflows`, and do not run `kazix ci release-pr` in Actions.

## Endpoints

| Route | Auth | Purpose |
| --- | --- | --- |
| `GET /health` | None | Returns `{ "ok": true, "service": "kazix-app", "version": "..." }` |
| `POST /webhook` | `X-Hub-Signature-256` HMAC-SHA256 | Updates release PRs on push and applies [publication policy](../../README.md#choose-who-publishes-each-release) on merged release PRs |
| `POST /token` | `Authorization: Bearer <oidc-jwt>` | Brokers a repo-scoped installation token matching `kazix.pkl` |

## GitHub App configuration

Create the GitHub App with:

- **Webhook URL:** `https://<your-kazix-app>.workers.dev/webhook`
- **Webhook events:** `Push` and `Pull request`
- **Repository permissions:** `Contents: Read and write`, `Pull requests: Read and write`, `Metadata: Read-only`

Deploy with `cf` after populating the Worker secrets defined in [`.env.schema`](.env.schema):

```sh
pnpm install --frozen-lockfile
pnpm exec cf deploy
```

Set `GITHUB_APP_ID`, `GITHUB_WEBHOOK_SECRET`, and `GITHUB_APP_PRIVATE_KEY` (PKCS#1 or PKCS#8 PEM) as Worker secrets via `pnpm exec cf workers secrets update <NAME>`.

In `Hebilicious/kazix`, stable releases deploy `kazix-app` automatically from [`.github/workflows/release.yml`](../../.github/workflows/release.yml) using `cf deploy` with the `CLOUDFLARE_API_TOKEN` repository secret (`Workers Scripts Write`) and `CLOUDFLARE_ACCOUNT_ID` repository variable.

## Entry commands

```sh
moon run kazix-app:check
moon run kazix-app:test
cargo check -p kazix-app --target wasm32-unknown-unknown
```
