//! Cloudflare Worker GitHub App providing file-gated webhook Release PRs and Actions OIDC token exchange.

pub mod crypto;
pub mod error;
pub mod github_api;
pub mod service;

pub fn app_core_version() -> &'static str {
    kazix_core::crate_version()
}

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use worker::{Context, Env, Request, Response, Result, Router, event};

    use crate::error::AppError;
    use crate::github_api::{AppEnvConfig, GITHUB_JWKS_URL, WorkerHttpClient};
    use crate::service::{AppRuntime, handle_oidc_token_exchange, handle_webhook};

    fn load_env_config(env: &Env) -> std::result::Result<AppEnvConfig, AppError> {
        let app_id = env
            .secret("GITHUB_APP_ID")
            .or_else(|_| env.var("GITHUB_APP_ID"))
            .map(|v| v.to_string().trim().to_owned())
            .ok()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| AppError::Internal("missing GITHUB_APP_ID".to_owned()))?;
        let webhook_secret = env
            .secret("GITHUB_WEBHOOK_SECRET")
            .map(|v| v.to_string())
            .map_err(|_| AppError::Internal("missing GITHUB_WEBHOOK_SECRET secret".to_owned()))?;
        let private_key_pem = env
            .secret("GITHUB_APP_PRIVATE_KEY")
            .map(|v| v.to_string())
            .map_err(|_| AppError::Internal("missing GITHUB_APP_PRIVATE_KEY secret".to_owned()))?;
        let oidc_audience = env
            .var("OIDC_AUDIENCE")
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "kazix-app".to_owned());
        let jwks_url = env
            .var("GITHUB_JWKS_URL")
            .map(|v| v.to_string())
            .unwrap_or_else(|_| GITHUB_JWKS_URL.to_owned());

        Ok(AppEnvConfig {
            app_id,
            webhook_secret,
            private_key_pem,
            oidc_audience,
            jwks_url,
        })
    }

    fn json_error_response(err: &AppError) -> Result<Response> {
        worker::console_error!("{err}");
        let body = serde_json::json!({ "error": err.public_message() });
        Ok(Response::from_json(&body)?.with_status(err.status_code()))
    }

    #[event(fetch)]
    pub async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
        Router::new()
            .get("/health", |_, _| {
                Response::from_json(&serde_json::json!({
                    "ok": true,
                    "service": "kazix-app",
                    "version": env!("CARGO_PKG_VERSION"),
                }))
            })
            .post_async("/webhook", |mut req, ctx| async move {
                let env_cfg = match load_env_config(&ctx.env) {
                    Ok(c) => c,
                    Err(e) => return json_error_response(&e),
                };
                let event = req
                    .headers()
                    .get("X-GitHub-Event")
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let signature = req
                    .headers()
                    .get("X-Hub-Signature-256")
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let body = req.bytes().await?;
                let client = WorkerHttpClient::new();
                let now_secs = (worker::Date::now().as_millis() / 1000) as u64;
                let rt = AppRuntime {
                    env: env_cfg,
                    github: &client,
                    jwks: &client,
                    now_secs,
                };
                match handle_webhook(&rt, &event, &signature, &body).await {
                    Ok(resp) => {
                        worker::console_log!(
                            "POST /webhook event={} status={}",
                            event,
                            resp.status
                        );
                        Response::from_json(&resp)
                    }
                    Err(e) => json_error_response(&e),
                }
            })
            .post_async("/token", |mut req, ctx| async move {
                let env_cfg = match load_env_config(&ctx.env) {
                    Ok(c) => c,
                    Err(e) => return json_error_response(&e),
                };
                let auth = req
                    .headers()
                    .get("Authorization")
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let body = req.bytes().await?;
                let client = WorkerHttpClient::new();
                let now_secs = (worker::Date::now().as_millis() / 1000) as u64;
                let rt = AppRuntime {
                    env: env_cfg,
                    github: &client,
                    jwks: &client,
                    now_secs,
                };
                match handle_oidc_token_exchange(&rt, &auth, &body).await {
                    Ok(resp) => {
                        worker::console_log!(
                            "POST /token ok repo={} ref={} expires_at={}",
                            resp.repository,
                            resp.git_ref,
                            resp.expires_at
                        );
                        Response::from_json(&resp)
                    }
                    Err(e) => json_error_response(&e),
                }
            })
            .run(req, env)
            .await
    }
}
