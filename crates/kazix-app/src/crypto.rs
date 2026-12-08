//! Cryptographic primitives for webhook HMAC verification, GitHub App JWT minting, and OIDC JWT verification.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use rsa::pkcs1::der::Encode;
use rsa::pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey, RsaPublicKey, UintRef};
use rsa::pkcs1v15::{Signature, SigningKey, VerifyingKey};
use rsa::pkcs8::DecodePrivateKey;
use rsa::sha2::Sha256 as RsaSha256;
use rsa::signature::{SignatureEncoding, Signer, Verifier};
use rsa::{PrivateKey, PublicKey};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::error::AppError;

pub const GITHUB_OIDC_ISSUER: &str = "https://token.actions.githubusercontent.com";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct JwkKey {
    pub kty: String,
    pub kid: String,
    #[serde(default)]
    pub alg: Option<String>,
    #[serde(rename = "use", default)]
    pub key_use: Option<String>,
    pub n: String,
    pub e: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct JwtHeader {
    alg: String,
    #[serde(default)]
    kid: Option<String>,
    #[serde(default)]
    typ: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum JwtAudience {
    Single(String),
    Many(Vec<String>),
}

impl JwtAudience {
    pub fn contains(&self, expected: &str) -> bool {
        match self {
            Self::Single(s) => s == expected,
            Self::Many(list) => list.iter().any(|s| s == expected),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OidcClaims {
    pub iss: String,
    #[serde(default)]
    pub sub: Option<String>,
    pub aud: JwtAudience,
    pub exp: u64,
    #[serde(default)]
    pub nbf: Option<u64>,
    pub repository: String,
    #[serde(default)]
    pub repository_owner: Option<String>,
    #[serde(rename = "ref")]
    pub git_ref: String,
    #[serde(default)]
    pub sha: Option<String>,
    #[serde(default)]
    pub workflow_ref: Option<String>,
    #[serde(default)]
    pub job_workflow_ref: Option<String>,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub event_name: Option<String>,
}

pub fn verify_webhook_signature(
    secret: &str,
    signature_header: &str,
    payload: &[u8],
) -> Result<(), AppError> {
    let hex_digest = signature_header
        .trim()
        .strip_prefix("sha256=")
        .ok_or_else(|| {
            AppError::Unauthorized("missing or malformed X-Hub-Signature-256".to_owned())
        })?;
    let provided = hex::decode(hex_digest)
        .map_err(|_| AppError::Unauthorized("invalid X-Hub-Signature-256 hex".to_owned()))?;

    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|_| AppError::Internal("invalid webhook secret key".to_owned()))?;
    mac.update(payload);
    let expected = mac.finalize().into_bytes();

    if expected.len() != provided.len() || expected.as_slice().ct_eq(&provided).unwrap_u8() != 1 {
        return Err(AppError::Unauthorized(
            "webhook signature verification failed".to_owned(),
        ));
    }
    Ok(())
}

pub fn decode_app_private_key(pem: &str) -> Result<PrivateKey, AppError> {
    let normalized = normalize_pem(pem);
    if let Ok(key) = PrivateKey::from_pkcs1_pem(&normalized) {
        return Ok(key);
    }
    PrivateKey::from_pkcs8_pem(&normalized).map_err(|e| {
        AppError::Internal(format!(
            "failed to decode GitHub App private key (PKCS#1 or PKCS#8 PEM expected): {e}"
        ))
    })
}

fn normalize_pem(pem: &str) -> String {
    let trimmed = pem.trim();
    if trimmed.contains('\n') {
        trimmed.to_owned()
    } else {
        trimmed.replace("\\n", "\n")
    }
}

pub fn mint_app_jwt(
    app_id: &str,
    private_key_pem: &str,
    now_secs: u64,
) -> Result<String, AppError> {
    let key = decode_app_private_key(private_key_pem)?;
    let header = JwtHeader {
        alg: "RS256".to_owned(),
        kid: None,
        typ: Some("JWT".to_owned()),
    };
    let claims = serde_json::json!({
        "iat": now_secs.saturating_sub(60),
        "exp": now_secs + 540,
        "iss": app_id,
    });

    let header_json = serde_json::to_vec(&header)
        .map_err(|e| AppError::Internal(format!("JWT header encode error: {e}")))?;
    let claims_json = serde_json::to_vec(&claims)
        .map_err(|e| AppError::Internal(format!("JWT claims encode error: {e}")))?;

    let signing_input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header_json),
        URL_SAFE_NO_PAD.encode(claims_json)
    );
    let signing_key = SigningKey::<RsaSha256>::new(key);
    let sig = signing_key.sign(signing_input.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());
    Ok(format!("{signing_input}.{sig_b64}"))
}

pub fn verify_oidc_jwt(
    token: &str,
    expected_audience: &str,
    jwks: &[JwkKey],
    now_secs: u64,
) -> Result<OidcClaims, AppError> {
    let mut parts = token.trim().split('.');
    let (Some(header_b64), Some(claims_b64), Some(sig_b64), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(AppError::Unauthorized("malformed JWT structure".to_owned()));
    };

    let header_bytes = URL_SAFE_NO_PAD
        .decode(header_b64)
        .map_err(|_| AppError::Unauthorized("invalid JWT header encoding".to_owned()))?;
    let header: JwtHeader = serde_json::from_slice(&header_bytes)
        .map_err(|_| AppError::Unauthorized("invalid JWT header JSON".to_owned()))?;
    if header.alg != "RS256" {
        return Err(AppError::Unauthorized(format!(
            "unsupported OIDC JWT algorithm: {}",
            header.alg
        )));
    }
    let kid = header
        .kid
        .as_deref()
        .ok_or_else(|| AppError::Unauthorized("OIDC JWT missing kid header".to_owned()))?;

    let jwk = jwks
        .iter()
        .find(|k| k.kty == "RSA" && k.kid == kid)
        .ok_or_else(|| AppError::Unauthorized(format!("unknown OIDC signing key {kid}")))?;

    let public_key = public_key_from_jwk(jwk)?;
    let sig_bytes = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .map_err(|_| AppError::Unauthorized("invalid JWT signature encoding".to_owned()))?;
    let signature = Signature::try_from(sig_bytes.as_slice())
        .map_err(|_| AppError::Unauthorized("invalid RSA signature length".to_owned()))?;

    let signing_input = format!("{header_b64}.{claims_b64}");
    let verifying_key = VerifyingKey::<RsaSha256>::new(public_key);
    verifying_key
        .verify(signing_input.as_bytes(), &signature)
        .map_err(|_| AppError::Unauthorized("OIDC JWT signature verification failed".to_owned()))?;

    let claims_bytes = URL_SAFE_NO_PAD
        .decode(claims_b64)
        .map_err(|_| AppError::Unauthorized("invalid JWT claims encoding".to_owned()))?;
    let claims: OidcClaims = serde_json::from_slice(&claims_bytes)
        .map_err(|e| AppError::Unauthorized(format!("invalid OIDC claims JSON: {e}")))?;

    if claims.iss != GITHUB_OIDC_ISSUER {
        return Err(AppError::Unauthorized(format!(
            "unexpected OIDC issuer: {}",
            claims.iss
        )));
    }
    if !claims.aud.contains(expected_audience) {
        return Err(AppError::Unauthorized(format!(
            "OIDC token audience mismatch: expected {expected_audience}"
        )));
    }
    if claims.exp <= now_secs {
        return Err(AppError::Unauthorized("OIDC token is expired".to_owned()));
    }
    if let Some(nbf) = claims.nbf
        && now_secs < nbf
    {
        return Err(AppError::Unauthorized(
            "OIDC token is not active yet".to_owned(),
        ));
    }

    Ok(claims)
}

fn public_key_from_jwk(jwk: &JwkKey) -> Result<PublicKey, AppError> {
    let n_bytes = URL_SAFE_NO_PAD
        .decode(&jwk.n)
        .map_err(|_| AppError::Unauthorized("invalid JWK modulus base64".to_owned()))?;
    let e_bytes = URL_SAFE_NO_PAD
        .decode(&jwk.e)
        .map_err(|_| AppError::Unauthorized("invalid JWK exponent base64".to_owned()))?;

    let modulus = UintRef::new(&n_bytes)
        .map_err(|e| AppError::Unauthorized(format!("invalid JWK modulus ASN.1: {e}")))?;
    let exponent = UintRef::new(&e_bytes)
        .map_err(|e| AppError::Unauthorized(format!("invalid JWK exponent ASN.1: {e}")))?;
    let der = RsaPublicKey {
        modulus,
        public_exponent: exponent,
    }
    .to_der()
    .map_err(|e| AppError::Unauthorized(format!("failed to encode JWK public key: {e}")))?;

    PublicKey::from_pkcs1_der(&der)
        .map_err(|e| AppError::Unauthorized(format!("invalid RSA public key: {e}")))
}
