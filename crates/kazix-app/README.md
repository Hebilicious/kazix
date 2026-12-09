# kazix-app

Cloudflare Worker GitHub App implementing file-gated Release PR automation and GitHub Actions OIDC token exchange. It depends on `kazix-core` with `default-features = false` so webhook evaluation, dependency cascades, and changelog rendering run natively inside `wasm32-unknown-unknown`.

## Design and security boundaries

- **Zero per-repo secrets.** Install one GitHub App across `All repositories`. Non-Kazix repositories receive an immediate `200 OK` after a read-only contents check; write-scoped tokens are minted only when a repository has releasable packages.
- **Fail-closed Pkl handling.** `kazix.pkl` cannot be evaluated inside Workers. Repositories using `kazix.pkl` must commit `.kazix/config.json` (`pkl eval -f json kazix.pkl > .kazix/config.json`) so the Worker enforces `app` policy and deterministic release rules accurately. If only `kazix.pkl` is present without `.kazix/config.json`, `POST /token` refuses with `403` and push webhooks return a `skipped` status.
- **Scoped OIDC brokering.** `POST /token` verifies RS256 GitHub Actions OIDC tokens against GitHub JWKS before reading repo policy, defaults `allowedRefs` to the repository default branch, checks `allowedWorkflows` against `job_workflow_ref`, and mints a single-repository installation token scoped to `contents: write` and `pull_requests: write`.

## Endpoints

| Route | Auth | Purpose |
| --- | --- | --- |
| `GET /health` | None | Returns `{ "ok": true, "service": "kazix-app", "version": "..." }` |
| `POST /webhook` | `X-Hub-Signature-256` HMAC-SHA256 | Evaluates `push` events and updates `kazix-release/<base>` via the Git Data API |
| `POST /token` | `Authorization: Bearer <oidc-jwt>` | Brokers a repo-scoped installation token matching `.kazix/config.json` / `kazix.json` |

## GitHub App configuration

Create the GitHub App with:

- **Webhook URL:** `https://<your-kazix-app>.workers.dev/webhook`
- **Webhook events:** `Push`
- **Repository permissions:** `Contents: Read and write`, `Pull requests: Read and write`, `Metadata: Read-only`

Deploy with Wrangler after populating the Worker secrets defined in [`.env.schema`](.env.schema):

```sh
pnpm dlx wrangler deploy
```

Set `GITHUB_APP_ID`, `GITHUB_WEBHOOK_SECRET`, and `GITHUB_APP_PRIVATE_KEY` (PKCS#1 or PKCS#8 PEM) as Worker secrets via `pnpm dlx wrangler secret put <NAME>`.

## Entry commands

```sh
moon run kazix-app:check
moon run kazix-app:test
cargo check -p kazix-app --target wasm32-unknown-unknown
```
