//! Instance settings, and the trash: restore, purge, auto-purge.

use crate::AppState;
use crate::auth::Authed;
use crate::db::{self, now};
use crate::error::{ApiError, ApiResult, Problem};
use crate::library::MemeRow;
use crate::memes::{Meme, Sort, load};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct Settings {
    /// Order of the library when not searching.
    pub default_sort: Sort,
    /// Days a meme stays in the trash before it's deleted for good.
    #[schema(example = 30, minimum = 1, maximum = 3650)]
    pub trash_retention_days: i64,
}

pub async fn load_settings(db: &SqlitePool) -> ApiResult<Settings> {
    let sort = db::get_setting(db, "default_sort").await?;
    let days = db::get_setting(db, "trash_retention_days").await?;
    Ok(Settings {
        default_sort: sort
            .and_then(|s| serde_json::from_value(serde_json::Value::String(s)).ok())
            .unwrap_or_default(),
        trash_retention_days: days.and_then(|d| d.parse().ok()).unwrap_or(30),
    })
}

/// Instance settings.
#[utoipa::path(get, operation_id = "get_settings", path = "/settings", tag = "settings", responses((status = 200, body = Settings)))]
pub async fn get(State(state): State<AppState>, _: Authed) -> ApiResult<Json<Settings>> {
    Ok(Json(load_settings(&state.db).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct SettingsPatch {
    default_sort: Option<Sort>,
    #[schema(minimum = 1, maximum = 3650)]
    trash_retention_days: Option<i64>,
}

/// Change settings.
#[utoipa::path(patch, operation_id = "update_settings", path = "/settings", tag = "settings", request_body = SettingsPatch,
    responses((status = 200, body = Settings), (status = 400, body = Problem, content_type = "application/problem+json")))]
pub async fn update(
    State(state): State<AppState>,
    _: Authed,
    Json(p): Json<SettingsPatch>,
) -> ApiResult<Json<Settings>> {
    if let Some(sort) = p.default_sort {
        let s = serde_json::to_value(sort).map_err(anyhow::Error::from)?;
        db::set_setting(&state.db, "default_sort", s.as_str().unwrap_or("newest")).await?;
    }
    if let Some(days) = p.trash_retention_days {
        if !(1..=3650).contains(&days) {
            return Err(ApiError::bad_request("trash_retention_days must be 1 to 3650."));
        }
        db::set_setting(&state.db, "trash_retention_days", &days.to_string()).await?;
    }
    Ok(Json(load_settings(&state.db).await?))
}

// ---------------------------------------------------------------------------------------
// Trash

#[derive(Serialize, ToSchema)]
pub struct TrashedMeme {
    #[serde(flatten)]
    pub meme: Meme,
    /// False when the file was deleted outside memeity (it comes back only if the same image
    /// is uploaded or put in the library again).
    pub restorable: bool,
    /// When it will be deleted for good (Unix seconds).
    pub purge_at: i64,
}

/// Memes in the trash, most recently trashed first.
#[utoipa::path(get, operation_id = "list_trash", path = "/trash", tag = "trash", responses((status = 200, body = Vec<TrashedMeme>)))]
pub async fn trash_list(State(state): State<AppState>, _: Authed) -> ApiResult<Json<Vec<TrashedMeme>>> {
    let rows: Vec<MemeRow> =
        sqlx::query_as("SELECT * FROM memes WHERE trashed_at IS NOT NULL ORDER BY trashed_at DESC")
            .fetch_all(&state.db)
            .await?;
    let retention = load_settings(&state.db).await?.trash_retention_days * 86400;
    let extra: Vec<(bool, i64)> = rows
        .iter()
        .map(|r| (r.trash_file.is_some(), r.trashed_at.unwrap_or(0) + retention))
        .collect();
    let memes = load(&state, rows).await?;
    Ok(Json(
        memes
            .into_iter()
            .zip(extra)
            .map(|(meme, (restorable, purge_at))| TrashedMeme {
                meme,
                restorable,
                purge_at,
            })
            .collect(),
    ))
}

/// Put a meme back where it was (the root, if its folder is gone).
#[utoipa::path(post, operation_id = "restore_meme", path = "/trash/{id}/restore", tag = "trash", params(("id" = String, Path)),
    responses((status = 204, description = "Restored"), (status = 409, body = Problem, content_type = "application/problem+json")))]
pub async fn restore(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state.library.restore(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Delete a trashed meme for good.
#[utoipa::path(delete, operation_id = "purge_meme", path = "/trash/{id}", tag = "trash", params(("id" = String, Path)),
    responses((status = 204, description = "Deleted"), (status = 409, body = Problem, content_type = "application/problem+json")))]
pub async fn purge(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state.library.purge(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, ToSchema)]
pub struct Purged {
    pub purged: u64,
}

/// Empty the trash.
#[utoipa::path(delete, operation_id = "empty_trash", path = "/trash", tag = "trash", responses((status = 200, body = Purged)))]
pub async fn empty(State(state): State<AppState>, _: Authed) -> ApiResult<Json<Purged>> {
    Ok(Json(Purged {
        purged: state.library.purge_trash(None).await?,
    }))
}

/// Deletes memes older than the retention period, every hour.
pub fn auto_purge(state: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
        loop {
            tick.tick().await;
            let res = async {
                let days = load_settings(&state.db).await?.trash_retention_days;
                state.library.purge_trash(Some(now() - days * 86400)).await
            }
            .await;
            match res {
                Ok(0) => {}
                Ok(n) => tracing::info!("purged {n} memes from the trash"),
                Err(e) => tracing::error!("auto-purge failed: {}", e.detail),
            }
            if let Err(e) = state.jobs.prune().await {
                tracing::error!("pruning old jobs failed: {e}");
            }
            if let Err(e) = crate::shares::prune(&state).await {
                tracing::error!("pruning expired share links failed: {}", e.detail);
            }
        }
    });
}
