//! Assets: images used in documents that aren't memes (stickers, template parts). They live
//! in `.memeity/assets/`, outside the library folder, and never appear in search.

use crate::AppState;
use crate::auth::Authed;
use crate::db::now;
use crate::error::{ApiError, ApiResult, Problem};
use crate::library::{MAX_FILE_BYTES, hash, names, new_id, probe};
use axum::Json;
use axum::extract::{Multipart, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use std::path::PathBuf;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Asset {
    #[schema(example = "a_1a2b3c4d5e6f7081")]
    pub id: String,
    #[schema(example = "sunglasses")]
    pub name: String,
    #[schema(example = "image/png")]
    pub mime: String,
    pub width: i64,
    pub height: i64,
    pub size: i64,
    pub created_at: i64,
    /// Use as an image layer's source: `{"asset": "<id>"}`.
    #[sqlx(skip)]
    #[schema(example = "/api/v1/assets/a_1a2b3c4d5e6f7081/file")]
    pub file_url: String,
}

fn with_url(mut a: Asset) -> Asset {
    a.file_url = format!("/api/v1/assets/{}/file", a.id);
    a
}

/// Where an asset's file is.
pub async fn path(state: &AppState, id: &str) -> ApiResult<PathBuf> {
    let mime: String = sqlx::query_scalar("SELECT mime FROM assets WHERE id = ?")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| ApiError::not_found("No such asset."))?;
    Ok(state
        .library
        .assets
        .join(format!("{id}.{}", names::ext_for_mime(&mime))))
}

/// Stores an image as an asset, or returns the asset that already has exactly these bytes.
pub async fn store(state: &AppState, name: &str, bytes: &[u8]) -> ApiResult<Asset> {
    let (mime, w, h) = probe(bytes)?;
    let hash = hash(bytes);
    let existing: Option<Asset> = sqlx::query_as("SELECT * FROM assets WHERE hash = ?")
        .bind(&hash)
        .fetch_optional(&state.db)
        .await?;
    if let Some(a) = existing {
        return Ok(with_url(a));
    }
    let id = new_id("a");
    let file = state
        .library
        .assets
        .join(format!("{id}.{}", names::ext_for_mime(mime)));
    tokio::fs::write(&file, bytes)
        .await
        .map_err(anyhow::Error::from)?;
    sqlx::query("INSERT INTO assets (id, hash, name, mime, width, height, size, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(&hash)
        .bind(name)
        .bind(mime)
        .bind(w as i64)
        .bind(h as i64)
        .bind(bytes.len() as i64)
        .bind(now())
        .execute(&state.db)
        .await?;
    Ok(with_url(
        sqlx::query_as("SELECT * FROM assets WHERE id = ?")
            .bind(&id)
            .fetch_one(&state.db)
            .await?,
    ))
}

/// Multipart form for asset uploads.
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct AssetForm {
    /// One or more images (PNG, JPEG, WebP). The file name becomes the asset's name.
    #[schema(value_type = Vec<String>, format = Binary)]
    file: Vec<Vec<u8>>,
}

/// Upload images for use in documents. An image that is already an asset returns the
/// existing one.
#[utoipa::path(post, operation_id = "upload_assets", path = "/assets", tag = "editor",
    request_body(content = AssetForm, content_type = "multipart/form-data"),
    responses((status = 201, body = Vec<Asset>), (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 415, body = Problem, content_type = "application/problem+json")))]
pub async fn upload(
    State(state): State<AppState>,
    _: Authed,
    mut form: Multipart,
) -> ApiResult<(StatusCode, Json<Vec<Asset>>)> {
    let mut out = Vec::new();
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.body_text()))?
    {
        if field.name() != Some("file") {
            continue;
        }
        let name = names::split(field.file_name().unwrap_or("asset")).0.to_string();
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError::bad_request(e.body_text()))?;
        if bytes.len() > MAX_FILE_BYTES {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Images can be at most 25 MiB.",
            ));
        }
        out.push(store(&state, &name, &bytes).await?);
    }
    if out.is_empty() {
        return Err(ApiError::bad_request("Send at least one `file` field."));
    }
    Ok((StatusCode::CREATED, Json(out)))
}

/// All assets, newest first.
#[utoipa::path(get, operation_id = "list_assets", path = "/assets", tag = "editor", responses((status = 200, body = Vec<Asset>)))]
pub async fn list(State(state): State<AppState>, _: Authed) -> ApiResult<Json<Vec<Asset>>> {
    let rows: Vec<Asset> = sqlx::query_as("SELECT * FROM assets ORDER BY created_at DESC, id")
        .fetch_all(&state.db)
        .await?;
    Ok(Json(rows.into_iter().map(with_url).collect()))
}

/// An asset's image file.
#[utoipa::path(get, operation_id = "get_asset_file", path = "/assets/{id}/file", tag = "editor", params(("id" = String, Path)),
    responses((status = 200, description = "The image", content(("image/png"), ("image/jpeg"), ("image/webp"))),
        (status = 404, body = Problem, content_type = "application/problem+json")))]
pub async fn file(State(state): State<AppState>, _: Authed, Path(id): Path<String>) -> ApiResult<Response> {
    let mime: String = sqlx::query_scalar("SELECT mime FROM assets WHERE id = ?")
        .bind(&id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| ApiError::not_found("No such asset."))?;
    let bytes = tokio::fs::read(path(&state, &id).await?)
        .await
        .map_err(|_| ApiError::not_found("The file is missing."))?;
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "private, max-age=86400".into()),
        ],
        bytes,
    )
        .into_response())
}

/// Delete an asset. Documents that use it show nothing in its place. An asset a template
/// uses can't be deleted (409); change or delete the template first.
#[utoipa::path(delete, operation_id = "delete_asset", path = "/assets/{id}", tag = "editor", params(("id" = String, Path)),
    responses((status = 204, description = "Deleted"), (status = 404, body = Problem, content_type = "application/problem+json"),
        (status = 409, body = Problem, content_type = "application/problem+json", description = "A template uses it")))]
pub async fn delete(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let p = path(&state, &id).await?;
    if let Some(name) = crate::templates::using_asset(&state, &id).await? {
        return Err(ApiError::conflict(format!(
            "The template “{name}” uses this asset. Change or delete the template first."
        )));
    }
    sqlx::query("DELETE FROM assets WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    let _ = tokio::fs::remove_file(p).await;
    Ok(StatusCode::NO_CONTENT)
}
