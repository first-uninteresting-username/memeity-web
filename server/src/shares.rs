//! Share links (PLAN.md §2): a public, read-only URL for one meme's image. Every link expires
//! (default 7 days) and can be revoked early. `GET /s/{token}` needs no login; it answers 410
//! once the link has expired and 404 when it was revoked or the meme is in the trash.

use crate::AppState;
use crate::auth::Authed;
use crate::db::now;
use crate::error::{ApiError, ApiResult, Problem};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

const PROBLEM: &str = "application/problem+json";
const DEFAULT_TTL: i64 = 7 * 86400;
const MIN_TTL: i64 = 60;
const MAX_TTL: i64 = 365 * 86400;
/// Expired links keep answering 410 for this long, then they are deleted (and answer 404).
const KEEP_EXPIRED: i64 = 30 * 86400;

#[derive(sqlx::FromRow)]
struct ShareRow {
    token: String,
    meme_id: String,
    created_at: i64,
    expires_at: i64,
}

#[derive(Serialize, ToSchema)]
pub struct Share {
    #[schema(example = "q2-7wXb9LmPz0aRtY4kVfA")]
    pub token: String,
    #[schema(example = "m_8c1b2a3d4e5f6071")]
    pub meme_id: String,
    /// The public link: absolute when `MEMEITY_PUBLIC_URL` is set, else a path.
    #[schema(example = "https://memes.example.com/s/q2-7wXb9LmPz0aRtY4kVfA")]
    pub url: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub expired: bool,
}

fn to_share(state: &AppState, r: ShareRow) -> Share {
    let base = state.config.public_url.as_deref().unwrap_or("");
    Share {
        url: format!("{base}/s/{}", r.token),
        expired: r.expires_at <= now(),
        token: r.token,
        meme_id: r.meme_id,
        created_at: r.created_at,
        expires_at: r.expires_at,
    }
}

#[derive(Deserialize, ToSchema, Default)]
#[schema(example = json!({ "expires_in": 86400 }))]
pub struct NewShare {
    /// Seconds until the link stops working: 60 to 31536000 (a year). Default 604800 (7 days).
    expires_in: Option<i64>,
}

/// Create a public link to the meme's image. Anyone with the link can see the image until it
/// expires or is revoked; nothing else about the library is exposed.
#[utoipa::path(post, operation_id = "share_meme", path = "/memes/{id}/share", tag = "sharing", params(("id" = String, Path)),
    request_body(content = NewShare, description = "Optional"),
    responses((status = 201, body = Share), (status = 400, body = Problem, content_type = PROBLEM),
        (status = 404, body = Problem, content_type = PROBLEM)))]
pub async fn create(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    body: Option<Json<NewShare>>,
) -> ApiResult<(StatusCode, Json<Share>)> {
    let ttl = body.and_then(|Json(b)| b.expires_in).unwrap_or(DEFAULT_TTL);
    if !(MIN_TTL..=MAX_TTL).contains(&ttl) {
        return Err(ApiError::bad_request(format!(
            "expires_in must be {MIN_TTL} to {MAX_TTL} seconds."
        )));
    }
    let m = state.library.live_meme(&id).await?;
    let token = URL_SAFE_NO_PAD.encode(rand::random::<[u8; 16]>());
    let t = now();
    sqlx::query("INSERT INTO shares (token, meme_id, created_at, expires_at) VALUES (?, ?, ?, ?)")
        .bind(&token)
        .bind(&m.id)
        .bind(t)
        .bind(t + ttl)
        .execute(&state.db)
        .await?;
    let row = ShareRow {
        token,
        meme_id: m.id,
        created_at: t,
        expires_at: t + ttl,
    };
    Ok((StatusCode::CREATED, Json(to_share(&state, row))))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListParams {
    /// Only this meme's links.
    meme_id: Option<String>,
    /// Include links that have expired (default false).
    #[serde(default)]
    expired: bool,
}

/// Share links, newest first.
#[utoipa::path(get, operation_id = "list_shares", path = "/shares", tag = "sharing", params(ListParams),
    responses((status = 200, body = Vec<Share>)))]
pub async fn list(
    State(state): State<AppState>,
    _: Authed,
    Query(p): Query<ListParams>,
) -> ApiResult<Json<Vec<Share>>> {
    let rows: Vec<ShareRow> = sqlx::query_as(
        "SELECT * FROM shares WHERE (?1 IS NULL OR meme_id = ?1) AND (?2 OR expires_at > ?3)
         ORDER BY created_at DESC, token",
    )
    .bind(&p.meme_id)
    .bind(p.expired)
    .bind(now())
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows.into_iter().map(|r| to_share(&state, r)).collect()))
}

/// Revoke a link: it stops working at once.
#[utoipa::path(delete, operation_id = "revoke_share", path = "/shares/{token}", tag = "sharing", params(("token" = String, Path)),
    responses((status = 204, description = "Revoked"), (status = 404, body = Problem, content_type = PROBLEM)))]
pub async fn revoke(
    State(state): State<AppState>,
    _: Authed,
    Path(token): Path<String>,
) -> ApiResult<StatusCode> {
    let res = sqlx::query("DELETE FROM shares WHERE token = ?")
        .bind(&token)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::not_found("No such share link."));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The shared image. Public: no login needed.
#[utoipa::path(get, operation_id = "get_shared", path = "/s/{token}", tag = "sharing", security(()), params(("token" = String, Path)),
    responses(
        (status = 200, description = "The image", content(("image/png"), ("image/jpeg"), ("image/webp"))),
        (status = 404, body = Problem, content_type = PROBLEM, description = "No such link, revoked, or the meme is in the trash"),
        (status = 410, body = Problem, content_type = PROBLEM, description = "The link has expired"),
    ))]
pub async fn public(State(state): State<AppState>, Path(token): Path<String>) -> ApiResult<Response> {
    let gone = || ApiError::not_found("This link doesn't exist or was revoked.");
    let row: ShareRow = sqlx::query_as("SELECT * FROM shares WHERE token = ?")
        .bind(&token)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(gone)?;
    if row.expires_at <= now() {
        return Err(ApiError::new(StatusCode::GONE, "This link has expired."));
    }
    let m = state.library.live_meme(&row.meme_id).await.map_err(|_| gone())?;
    let bytes = tokio::fs::read(state.library.file_path(&m).await?)
        .await
        .map_err(|_| gone())?;
    let mime = HeaderValue::from_str(&m.mime).unwrap_or(HeaderValue::from_static("application/octet-stream"));
    // Short cache: a revoked link should stop working soon even where it was cached.
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=300"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                header::HeaderName::from_static("x-robots-tag"),
                HeaderValue::from_static("noindex"),
            ),
        ],
        bytes,
    )
        .into_response())
}

/// Deletes links that expired more than 30 days ago (run hourly).
pub async fn prune(state: &AppState) -> ApiResult<u64> {
    Ok(sqlx::query("DELETE FROM shares WHERE expires_at <= ?")
        .bind(now() - KEEP_EXPIRED)
        .execute(&state.db)
        .await?
        .rows_affected())
}
