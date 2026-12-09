//! Single-user auth (PLAN.md §5): one Argon2-hashed password, session cookies for the
//! browser, Bearer tokens (sessions and long-lived API tokens) and HTTP Basic for scripts.
//!
//! Handlers opt in by taking an [`Authed`] argument. `tests/api.rs` checks that every
//! operation in the spec is either listed as public or rejects anonymous requests.

use crate::AppState;
use crate::db::{self, now};
use crate::error::{ApiError, ApiResult};
use argon2::Argon2;
use argon2::password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash};
use axum::Json;
use axum::extract::{FromRequestParts, Path, State};
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use utoipa::ToSchema;

pub const SESSION_COOKIE: &str = "memeity_session";
const SESSION_TTL: i64 = 30 * 24 * 3600;
const PASSWORD_KEY: &str = "password_hash";
const MIN_PASSWORD_LEN: usize = 8;
/// Failed logins allowed per window, across all clients (there is one user).
const MAX_FAILURES: u32 = 5;
const FAILURE_WINDOW: Duration = Duration::from_secs(60);

// ---------------------------------------------------------------------------------------
// Password

async fn hash_password(password: String) -> anyhow::Result<String> {
    tokio::task::spawn_blocking(move || {
        Ok(Argon2::default()
            .hash_password(password.as_bytes())
            .map_err(|e| anyhow::anyhow!("hashing password: {e}"))?
            .to_string())
    })
    .await?
}

async fn verify_password(hash: String, password: String) -> bool {
    tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash)
            .is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
    })
    .await
    .unwrap_or(false)
}

/// Stores a new password and signs out every browser session (API tokens stay valid).
async fn set_password(state: &AppState, password: &str) -> anyhow::Result<()> {
    let hash = hash_password(password.to_string()).await?;
    db::set_setting(&state.db, PASSWORD_KEY, &hash).await?;
    sqlx::query("DELETE FROM tokens WHERE kind = 'session'")
        .execute(&state.db)
        .await?;
    *state.auth.basic_cache.lock().unwrap() = None;
    Ok(())
}

/// Applies `MEMEITY_PASSWORD` at startup: sets the password if it isn't the stored one.
pub async fn init_password(state: &AppState) -> anyhow::Result<()> {
    let Some(password) = state.config.password.clone() else {
        if db::get_setting(&state.db, PASSWORD_KEY).await?.is_none() {
            tracing::warn!("no password set: the first visitor sets one (POST /api/v1/auth/setup)");
        }
        return Ok(());
    };
    let current = db::get_setting(&state.db, PASSWORD_KEY).await?;
    let same = match current {
        Some(hash) => verify_password(hash, password.clone()).await,
        None => false,
    };
    if !same {
        anyhow::ensure!(
            password.len() >= MIN_PASSWORD_LEN,
            "MEMEITY_PASSWORD is shorter than {MIN_PASSWORD_LEN} characters"
        );
        set_password(state, &password).await?;
        tracing::info!("password set from MEMEITY_PASSWORD");
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Rate limit and Basic-auth cache

#[derive(Default)]
pub struct AuthState {
    failures: Mutex<Option<(Instant, u32)>>,
    /// SHA-256 of the last password that passed Argon2 via HTTP Basic, so scripts don't pay
    /// for Argon2 on every request.
    basic_cache: Mutex<Option<[u8; 32]>>,
}

impl AuthState {
    fn check(&self) -> ApiResult<()> {
        let guard = self.failures.lock().unwrap();
        if let Some((start, count)) = *guard {
            let elapsed = start.elapsed();
            if elapsed < FAILURE_WINDOW && count >= MAX_FAILURES {
                return Err(ApiError::too_many_requests(
                    (FAILURE_WINDOW - elapsed).as_secs() + 1,
                ));
            }
        }
        Ok(())
    }

    fn fail(&self) {
        let mut guard = self.failures.lock().unwrap();
        *guard = match *guard {
            Some((start, count)) if start.elapsed() < FAILURE_WINDOW => Some((start, count + 1)),
            _ => Some((Instant::now(), 1)),
        };
    }
}

/// Checks the password against the stored hash, with rate limiting.
async fn check_password(state: &AppState, password: &str) -> ApiResult<()> {
    state.auth.check()?;
    let hash = db::get_setting(&state.db, PASSWORD_KEY)
        .await?
        .ok_or_else(|| ApiError::conflict("No password is set yet. Use POST /api/v1/auth/setup."))?;
    if verify_password(hash, password.to_string()).await {
        Ok(())
    } else {
        state.auth.fail();
        Err(ApiError::unauthorized("Wrong password."))
    }
}

// ---------------------------------------------------------------------------------------
// Tokens

fn new_secret() -> String {
    format!("memeity_{}", URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()))
}

fn digest(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", hex::encode(rand::random::<[u8; 8]>()))
}

/// Creates a token and returns `(id, secret)`. Only the secret's hash is stored.
async fn insert_token(
    db: &SqlitePool,
    kind: &str,
    name: Option<&str>,
    expires_at: Option<i64>,
) -> sqlx::Result<(String, String)> {
    let (id, secret) = (new_id(if kind == "api" { "tok" } else { "ses" }), new_secret());
    sqlx::query(
        "INSERT INTO tokens (id, kind, name, token_hash, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(kind)
    .bind(name)
    .bind(digest(&secret))
    .bind(now())
    .bind(expires_at)
    .execute(db)
    .await?;
    Ok((id, secret))
}

/// Looks up a token secret; returns its id if valid. Touches `last_used_at` at most once a minute.
async fn lookup_token(db: &SqlitePool, secret: &str) -> sqlx::Result<Option<String>> {
    let t = now();
    let row: Option<(String, Option<i64>)> = sqlx::query_as(
        "SELECT id, last_used_at FROM tokens WHERE token_hash = ? AND (expires_at IS NULL OR expires_at > ?)",
    )
    .bind(digest(secret))
    .bind(t)
    .fetch_optional(db)
    .await?;
    let Some((id, last_used)) = row else {
        return Ok(None);
    };
    if last_used.is_none_or(|l| t - l >= 60) {
        sqlx::query("UPDATE tokens SET last_used_at = ? WHERE id = ?")
            .bind(t)
            .bind(&id)
            .execute(db)
            .await?;
    }
    Ok(Some(id))
}

// ---------------------------------------------------------------------------------------
// Extractor

/// Proof that the request is authenticated. `token_id` is set for cookie/Bearer auth.
pub struct Authed {
    pub token_id: Option<String>,
}

impl FromRequestParts<AppState> for Authed {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        authenticate(&parts.headers, state).await
    }
}

pub(crate) async fn authenticate(headers: &HeaderMap, state: &AppState) -> ApiResult<Authed> {
    let header = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
    if let Some(token) = header.and_then(|h| h.strip_prefix("Bearer ")) {
        return match lookup_token(&state.db, token.trim()).await? {
            Some(id) => Ok(Authed { token_id: Some(id) }),
            None => Err(ApiError::unauthorized("Invalid or expired token.")),
        };
    }
    if let Some(encoded) = header.and_then(|h| h.strip_prefix("Basic ")) {
        let decoded = STANDARD
            .decode(encoded.trim())
            .ok()
            .and_then(|b| String::from_utf8(b).ok());
        let Some((_, password)) = decoded.as_deref().and_then(|d| d.split_once(':')) else {
            return Err(ApiError::unauthorized("Malformed Basic credentials."));
        };
        let fingerprint: [u8; 32] = Sha256::digest(password.as_bytes()).into();
        if *state.auth.basic_cache.lock().unwrap() == Some(fingerprint) {
            return Ok(Authed { token_id: None });
        }
        check_password(state, password).await?;
        *state.auth.basic_cache.lock().unwrap() = Some(fingerprint);
        return Ok(Authed { token_id: None });
    }
    let jar = CookieJar::from_headers(headers);
    if let Some(cookie) = jar.get(SESSION_COOKIE)
        && let Some(id) = lookup_token(&state.db, cookie.value()).await?
    {
        return Ok(Authed { token_id: Some(id) });
    }
    Err(ApiError::unauthorized(
        "Log in, or send a Bearer token or HTTP Basic credentials.",
    ))
}

// ---------------------------------------------------------------------------------------
// Handlers

#[derive(Deserialize, ToSchema)]
pub struct PasswordRequest {
    #[schema(example = "correct horse battery staple", min_length = 8)]
    pub password: String,
}

/// A new browser/script session. The token is also set as an HttpOnly cookie.
#[derive(Serialize, ToSchema)]
pub struct SessionToken {
    /// Send as `Authorization: Bearer <token>`. Shown only once.
    #[schema(example = "memeity_3q2-7wX…")]
    pub token: String,
    /// Unix seconds.
    pub expires_at: i64,
}

#[derive(Serialize, ToSchema)]
pub struct SessionStatus {
    /// Whether this request carries valid credentials.
    pub authenticated: bool,
    /// True until a password is set (then `POST /auth/setup` is allowed).
    pub setup_required: bool,
}

async fn start_session(state: &AppState, jar: CookieJar) -> ApiResult<(CookieJar, Json<SessionToken>)> {
    let expires_at = now() + SESSION_TTL;
    let (_, token) = insert_token(&state.db, "session", None, Some(expires_at)).await?;
    let cookie = Cookie::build((SESSION_COOKIE, token.clone()))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(state.config.secure_cookies())
        .max_age(time::Duration::seconds(SESSION_TTL))
        .build();
    Ok((jar.add(cookie), Json(SessionToken { token, expires_at })))
}

/// Whether the caller is logged in and whether the instance still needs a password.
#[utoipa::path(get, path = "/auth/session", tag = "auth", security(()),
    responses((status = 200, body = SessionStatus)))]
pub async fn session(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<SessionStatus>> {
    let setup_required = db::get_setting(&state.db, PASSWORD_KEY).await?.is_none();
    let authenticated = authenticate(&headers, &state).await.is_ok();
    Ok(Json(SessionStatus {
        authenticated,
        setup_required,
    }))
}

/// First-run setup: set the password while none is set, and log in.
#[utoipa::path(post, path = "/auth/setup", tag = "auth", security(()), request_body = PasswordRequest,
    responses(
        (status = 200, body = SessionToken),
        (status = 400, description = "Password too short", body = crate::error::Problem, content_type = "application/problem+json"),
        (status = 409, description = "A password is already set", body = crate::error::Problem, content_type = "application/problem+json"),
    ))]
pub async fn setup(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(req): Json<PasswordRequest>,
) -> ApiResult<(CookieJar, Json<SessionToken>)> {
    if db::get_setting(&state.db, PASSWORD_KEY).await?.is_some() {
        return Err(ApiError::conflict("A password is already set."));
    }
    if req.password.chars().count() < MIN_PASSWORD_LEN {
        return Err(ApiError::bad_request(format!(
            "The password needs at least {MIN_PASSWORD_LEN} characters."
        )));
    }
    set_password(&state, &req.password).await?;
    start_session(&state, jar).await
}

/// Log in with the password. Returns a session token and sets it as a cookie.
#[utoipa::path(post, path = "/auth/login", tag = "auth", security(()), request_body = PasswordRequest,
    responses(
        (status = 200, body = SessionToken),
        (status = 401, description = "Wrong password", body = crate::error::Problem, content_type = "application/problem+json"),
        (status = 429, description = "Too many failed attempts", body = crate::error::Problem, content_type = "application/problem+json"),
    ))]
pub async fn login(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(req): Json<PasswordRequest>,
) -> ApiResult<(CookieJar, Json<SessionToken>)> {
    check_password(&state, &req.password).await?;
    start_session(&state, jar).await
}

/// Log out: revoke the session or token used for this request and clear the cookie.
#[utoipa::path(post, path = "/auth/logout", tag = "auth",
    responses((status = 204, description = "Logged out")))]
pub async fn logout(
    State(state): State<AppState>,
    auth: Authed,
    jar: CookieJar,
) -> ApiResult<(StatusCode, CookieJar)> {
    if let Some(id) = auth.token_id {
        sqlx::query("DELETE FROM tokens WHERE id = ? AND kind = 'session'")
            .bind(id)
            .execute(&state.db)
            .await?;
    }
    Ok((
        StatusCode::NO_CONTENT,
        jar.remove(Cookie::build(SESSION_COOKIE).path("/")),
    ))
}

/// A long-lived API token (the secret is never shown again).
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ApiToken {
    #[schema(example = "tok_5f2c9a0e1b3d4c6a")]
    pub id: String,
    #[schema(example = "laptop scripts")]
    pub name: String,
    /// Unix seconds.
    pub created_at: i64,
    /// Unix seconds, to the minute.
    pub last_used_at: Option<i64>,
}

#[derive(Deserialize, ToSchema)]
pub struct CreateToken {
    #[schema(example = "laptop scripts", min_length = 1, max_length = 100)]
    pub name: String,
}

#[derive(Serialize, ToSchema)]
pub struct CreatedToken {
    #[serde(flatten)]
    pub info: ApiToken,
    /// Send as `Authorization: Bearer <token>`. Shown only once.
    pub token: String,
}

/// List API tokens.
#[utoipa::path(get, path = "/auth/tokens", tag = "auth", responses((status = 200, body = Vec<ApiToken>)))]
pub async fn list_tokens(State(state): State<AppState>, _: Authed) -> ApiResult<Json<Vec<ApiToken>>> {
    let tokens = sqlx::query_as(
        "SELECT id, name, created_at, last_used_at FROM tokens WHERE kind = 'api' ORDER BY created_at DESC",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(tokens))
}

/// Create a long-lived API token with full permissions.
#[utoipa::path(post, path = "/auth/tokens", tag = "auth", request_body = CreateToken,
    responses((status = 201, body = CreatedToken)))]
pub async fn create_token(
    State(state): State<AppState>,
    _: Authed,
    Json(req): Json<CreateToken>,
) -> ApiResult<(StatusCode, Json<CreatedToken>)> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ApiError::bad_request("The name needs 1 to 100 characters."));
    }
    let (id, token) = insert_token(&state.db, "api", Some(name), None).await?;
    let info = ApiToken {
        id,
        name: name.to_string(),
        created_at: now(),
        last_used_at: None,
    };
    Ok((StatusCode::CREATED, Json(CreatedToken { info, token })))
}

/// Revoke an API token.
#[utoipa::path(delete, path = "/auth/tokens/{id}", tag = "auth",
    params(("id" = String, Path, description = "Token id")),
    responses(
        (status = 204, description = "Revoked"),
        (status = 404, body = crate::error::Problem, content_type = "application/problem+json"),
    ))]
pub async fn delete_token(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let done = sqlx::query("DELETE FROM tokens WHERE id = ? AND kind = 'api'")
        .bind(id)
        .execute(&state.db)
        .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::not_found("No such token."));
    }
    Ok(StatusCode::NO_CONTENT)
}
