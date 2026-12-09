//! Folders: they are directories under `library/` (renames and moves happen on disk).

use crate::auth::Authed;
use crate::error::{ApiResult, Problem};
use crate::{AppState, patch};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use utoipa::{IntoParams, ToSchema};

#[derive(Serialize, ToSchema)]
pub struct Folder {
    #[schema(example = "f_0a1b2c3d4e5f6071")]
    pub id: String,
    #[schema(example = "dogs")]
    pub name: String,
    /// Relative to the library, '/'-separated.
    #[schema(example = "reactions/dogs")]
    pub path: String,
    /// `null` for top-level folders.
    pub parent_id: Option<String>,
    /// Live memes directly in this folder.
    pub meme_count: i64,
}

async fn all(state: &AppState) -> ApiResult<Vec<Folder>> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT f.id, f.path, (SELECT count(*) FROM memes m WHERE m.folder_id = f.id AND m.trashed_at IS NULL)
         FROM folders f ORDER BY f.path COLLATE NOCASE",
    )
    .fetch_all(&state.db)
    .await?;
    let ids: HashMap<String, String> = rows
        .iter()
        .map(|(id, path, _)| (path.clone(), id.clone()))
        .collect();
    Ok(rows
        .into_iter()
        .map(|(id, path, meme_count)| {
            let (parent, name) = path
                .rsplit_once('/')
                .map_or((None, path.as_str()), |(p, n)| (Some(p), n));
            Folder {
                name: name.to_string(),
                parent_id: parent.and_then(|p| ids.get(p).cloned()),
                id,
                path: path.clone(),
                meme_count,
            }
        })
        .collect())
}

async fn one(state: &AppState, id: &str) -> ApiResult<Folder> {
    all(state)
        .await?
        .into_iter()
        .find(|f| f.id == id)
        .ok_or_else(|| crate::error::ApiError::not_found("No such folder."))
}

/// All folders, sorted by path (build the tree from `parent_id`).
#[utoipa::path(get, operation_id = "list_folders", path = "/folders", tag = "folders", responses((status = 200, body = Vec<Folder>)))]
pub async fn list(State(state): State<AppState>, _: Authed) -> ApiResult<Json<Vec<Folder>>> {
    Ok(Json(all(&state).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct NewFolder {
    #[schema(example = "dogs")]
    name: String,
    /// Parent folder (default: the library root).
    parent_id: Option<String>,
}

/// Create a folder (and its directory).
#[utoipa::path(post, operation_id = "create_folder", path = "/folders", tag = "folders", request_body = NewFolder,
    responses((status = 201, body = Folder), (status = 409, body = Problem, content_type = "application/problem+json")))]
pub async fn create(
    State(state): State<AppState>,
    _: Authed,
    Json(req): Json<NewFolder>,
) -> ApiResult<(StatusCode, Json<Folder>)> {
    let id = state
        .library
        .create_folder(req.parent_id.as_deref(), &req.name)
        .await?;
    Ok((StatusCode::CREATED, Json(one(&state, &id).await?)))
}

#[derive(Deserialize, ToSchema)]
pub struct FolderPatch {
    /// Renames the directory.
    name: Option<String>,
    /// Moves the directory; `null` moves it to the library root.
    #[serde(default, deserialize_with = "patch::nullable")]
    #[schema(value_type = Option<String>, nullable = true)]
    parent_id: Option<Option<String>>,
}

/// Rename or move a folder with everything in it.
#[utoipa::path(patch, operation_id = "update_folder", path = "/folders/{id}", tag = "folders", params(("id" = String, Path)), request_body = FolderPatch,
    responses(
        (status = 200, body = Folder),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 409, body = Problem, content_type = "application/problem+json"),
    ))]
pub async fn update(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Json(p): Json<FolderPatch>,
) -> ApiResult<Json<Folder>> {
    state
        .library
        .update_folder(&id, p.name.as_deref(), p.parent_id.as_ref().map(|p| p.as_deref()))
        .await?;
    Ok(Json(one(&state, &id).await?))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeleteParams {
    /// Required for a non-empty folder: its memes go to the trash, subfolders are removed.
    #[serde(default)]
    recursive: bool,
}

#[derive(Serialize, ToSchema)]
pub struct FolderDeleted {
    /// Memes moved to the trash.
    pub trashed: u64,
}

/// Delete a folder and its directory.
#[utoipa::path(delete, operation_id = "delete_folder", path = "/folders/{id}", tag = "folders", params(("id" = String, Path), DeleteParams),
    responses((status = 200, body = FolderDeleted), (status = 409, description = "Not empty", body = Problem, content_type = "application/problem+json")))]
pub async fn delete(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Query(p): Query<DeleteParams>,
) -> ApiResult<Json<FolderDeleted>> {
    let trashed = state.library.delete_folder(&id, p.recursive).await?;
    Ok(Json(FolderDeleted { trashed }))
}
