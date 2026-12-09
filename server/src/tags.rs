//! Tags: named, colored labels; search with `#name`.

use crate::auth::Authed;
use crate::db::now;
use crate::error::{ApiError, ApiResult, Problem};
use crate::library::new_id;
use crate::{AppState, search};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Default colors, picked in turn for new tags (M3 tonal palette, tone 40).
pub(crate) const PALETTE: [&str; 8] = [
    "#6750a4", "#b3261e", "#386a20", "#006a6a", "#7d5260", "#8c4a00", "#00639b", "#6b5778",
];

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Tag {
    #[schema(example = "t_1f2e3d4c5b6a7980")]
    pub id: String,
    #[schema(example = "reaction")]
    pub name: String,
    #[schema(example = "#6750a4")]
    pub color: String,
    /// Live memes with this tag.
    pub meme_count: i64,
}

macro_rules! select {
    () => {
        "SELECT t.id, t.name, t.color,
    (SELECT count(*) FROM meme_tags mt JOIN memes m ON m.id = mt.meme_id WHERE mt.tag_id = t.id AND m.trashed_at IS NULL) AS meme_count
    FROM tags t"
    };
}

async fn one(state: &AppState, id: &str) -> ApiResult<Tag> {
    sqlx::query_as(concat!(select!(), " WHERE t.id = ?"))
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| ApiError::not_found("No such tag."))
}

/// A tag name: no whitespace (it must work as `#name` in searches), no leading `#`.
pub(crate) fn clean_name(name: &str) -> ApiResult<String> {
    let name = name.trim().trim_start_matches('#').to_string();
    if name.is_empty() || name.chars().count() > 50 || name.chars().any(char::is_whitespace) {
        return Err(ApiError::bad_request(
            "Tag names need 1 to 50 characters and no spaces (use - or _).",
        ));
    }
    Ok(name)
}

pub(crate) fn clean_color(color: &str) -> ApiResult<String> {
    let c = color.trim().to_ascii_lowercase();
    if c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit()) {
        Ok(c)
    } else {
        Err(ApiError::bad_request("Colors are #rrggbb."))
    }
}

/// All tags, by name.
#[utoipa::path(get, operation_id = "list_tags", path = "/tags", tag = "tags", responses((status = 200, body = Vec<Tag>)))]
pub async fn list(State(state): State<AppState>, _: Authed) -> ApiResult<Json<Vec<Tag>>> {
    Ok(Json(
        sqlx::query_as(concat!(select!(), " ORDER BY t.name COLLATE NOCASE"))
            .fetch_all(&state.db)
            .await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct NewTag {
    #[schema(example = "reaction")]
    name: String,
    /// `#rrggbb`; default: the next palette color.
    #[schema(example = "#6750a4")]
    color: Option<String>,
}

/// Create a tag.
#[utoipa::path(post, operation_id = "create_tag", path = "/tags", tag = "tags", request_body = NewTag,
    responses(
        (status = 201, body = Tag),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 409, body = Problem, content_type = "application/problem+json"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    _: Authed,
    Json(req): Json<NewTag>,
) -> ApiResult<(StatusCode, Json<Tag>)> {
    let name = clean_name(&req.name)?;
    let color = match &req.color {
        Some(c) => clean_color(c)?,
        None => {
            let n: i64 = sqlx::query_scalar("SELECT count(*) FROM tags")
                .fetch_one(&state.db)
                .await?;
            PALETTE[n as usize % PALETTE.len()].to_string()
        }
    };
    let id = new_id("t");
    let res = sqlx::query("INSERT INTO tags (id, name, color, created_at) VALUES (?, ?, ?, ?)")
        .bind(&id)
        .bind(&name)
        .bind(&color)
        .bind(now())
        .execute(&state.db)
        .await;
    if let Err(sqlx::Error::Database(e)) = &res
        && e.is_unique_violation()
    {
        return Err(ApiError::conflict("A tag with that name exists."));
    }
    res?;
    Ok((StatusCode::CREATED, Json(one(&state, &id).await?)))
}

#[derive(Deserialize, ToSchema)]
pub struct TagPatch {
    name: Option<String>,
    color: Option<String>,
}

/// Rename or recolor a tag.
#[utoipa::path(patch, operation_id = "update_tag", path = "/tags/{id}", tag = "tags", params(("id" = String, Path)), request_body = TagPatch,
    responses(
        (status = 200, body = Tag),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
        (status = 409, body = Problem, content_type = "application/problem+json"),
    ))]
pub async fn update(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Json(p): Json<TagPatch>,
) -> ApiResult<Json<Tag>> {
    one(&state, &id).await?;
    if let Some(color) = &p.color {
        sqlx::query("UPDATE tags SET color = ? WHERE id = ?")
            .bind(clean_color(color)?)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(name) = &p.name {
        let res = sqlx::query("UPDATE tags SET name = ? WHERE id = ?")
            .bind(clean_name(name)?)
            .bind(&id)
            .execute(&state.db)
            .await;
        if let Err(sqlx::Error::Database(e)) = &res
            && e.is_unique_violation()
        {
            return Err(ApiError::conflict("A tag with that name exists."));
        }
        res?;
        search::reindex_tag(&state.db, &id).await?;
    }
    Ok(Json(one(&state, &id).await?))
}

/// Delete a tag (memes keep everything else).
#[utoipa::path(delete, operation_id = "delete_tag", path = "/tags/{id}", tag = "tags", params(("id" = String, Path)),
    responses((status = 204, description = "Deleted"), (status = 404, body = Problem, content_type = "application/problem+json")))]
pub async fn delete(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    one(&state, &id).await?;
    let memes: Vec<String> = sqlx::query_scalar("SELECT meme_id FROM meme_tags WHERE tag_id = ?")
        .bind(&id)
        .fetch_all(&state.db)
        .await?;
    sqlx::query("DELETE FROM tags WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    for m in memes {
        search::reindex(&state.db, &m).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}
