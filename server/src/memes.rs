//! Memes: upload, list/search, metadata, files and thumbnails, bulk actions.

use crate::auth::Authed;
use crate::db::now;
use crate::error::{ApiError, ApiResult, Problem};
use crate::library::{Imported, MemeRow, ScanReport, thumbs};
use crate::{AppState, cursor, jobs, patch, search, settings};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::{QueryBuilder, Sqlite};
use std::collections::HashMap;
use utoipa::{IntoParams, ToSchema};

// ---------------------------------------------------------------------------------------
// Response model

#[derive(Serialize, ToSchema, Clone)]
pub struct TagRef {
    #[schema(example = "t_1f2e3d4c5b6a7980")]
    pub id: String,
    #[schema(example = "reaction")]
    pub name: String,
    #[schema(example = "#6750a4")]
    pub color: String,
}

/// A meme: an image file in the library plus its metadata.
#[derive(Serialize, ToSchema)]
pub struct Meme {
    #[schema(example = "m_8c1b2a3d4e5f6071")]
    pub id: String,
    #[schema(example = "this is fine")]
    pub title: String,
    /// `null` for the library root.
    pub folder_id: Option<String>,
    /// Folder path relative to the library ("" for the root).
    #[schema(example = "reactions/dogs")]
    pub folder_path: String,
    /// File name on disk, inside the folder.
    #[schema(example = "this is fine.webp")]
    pub file_name: String,
    pub tags: Vec<TagRef>,
    /// Text found in the image (editable).
    pub ocr_text: String,
    /// `pending` (queued for OCR; see `GET /jobs`), `done`, `failed`, or `manual` (corrected
    /// by hand; OCR never overwrites it unless forced).
    #[schema(example = "pending")]
    pub ocr_state: String,
    pub notes: String,
    pub source_url: Option<String>,
    pub favorite: bool,
    pub times_copied: i64,
    pub width: i64,
    pub height: i64,
    /// Bytes.
    pub size: i64,
    #[schema(example = "image/webp")]
    pub mime: String,
    /// Unix seconds.
    pub created_at: i64,
    pub updated_at: i64,
    /// Set while the meme is in the trash.
    pub trashed_at: Option<i64>,
    #[schema(example = "/api/v1/memes/m_8c1b2a3d4e5f6071/file")]
    pub file_url: String,
    #[schema(example = "/api/v1/memes/m_8c1b2a3d4e5f6071/thumb")]
    pub thumb_url: String,
    /// The editor document this meme was saved from (open it to keep editing).
    pub document_id: Option<String>,
}

/// Turns rows into API objects (folder paths and tags in two queries).
pub async fn load(state: &AppState, rows: Vec<MemeRow>) -> ApiResult<Vec<Meme>> {
    let folders: HashMap<String, String> =
        sqlx::query_as::<_, (String, String)>("SELECT id, path FROM folders")
            .fetch_all(&state.db)
            .await?
            .into_iter()
            .collect();
    let mut tags: HashMap<String, Vec<TagRef>> = HashMap::new();
    if !rows.is_empty() {
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT mt.meme_id, t.id, t.name, t.color FROM meme_tags mt JOIN tags t ON t.id = mt.tag_id WHERE mt.meme_id IN (",
        );
        let mut sep = qb.separated(", ");
        for r in &rows {
            sep.push_bind(r.id.clone());
        }
        qb.push(") ORDER BY t.name COLLATE NOCASE");
        let found: Vec<(String, String, String, String)> = qb.build_query_as().fetch_all(&state.db).await?;
        for (meme, id, name, color) in found {
            tags.entry(meme).or_default().push(TagRef { id, name, color });
        }
    }
    let mut documents: HashMap<String, String> = HashMap::new();
    if !rows.is_empty() {
        let mut qb = QueryBuilder::<Sqlite>::new("SELECT meme_id, id FROM documents WHERE meme_id IN (");
        let mut sep = qb.separated(", ");
        for r in &rows {
            sep.push_bind(r.id.clone());
        }
        qb.push(")");
        let found: Vec<(String, String)> = qb.build_query_as().fetch_all(&state.db).await?;
        documents.extend(found);
    }
    Ok(rows
        .into_iter()
        .map(|r| Meme {
            folder_path: r
                .folder_id
                .as_ref()
                .and_then(|f| folders.get(f).cloned())
                .unwrap_or_default(),
            tags: tags.remove(&r.id).unwrap_or_default(),
            file_url: format!("/api/v1/memes/{}/file", r.id),
            thumb_url: format!("/api/v1/memes/{}/thumb", r.id),
            document_id: documents.remove(&r.id),
            id: r.id,
            title: r.title,
            folder_id: r.folder_id,
            file_name: r.file_name,
            ocr_text: r.ocr_text,
            ocr_state: r.ocr_state,
            notes: r.notes,
            source_url: r.source_url,
            favorite: r.favorite,
            times_copied: r.times_copied,
            width: r.width,
            height: r.height,
            size: r.size,
            mime: r.mime,
            created_at: r.created_at,
            updated_at: r.updated_at,
            trashed_at: r.trashed_at,
        })
        .collect())
}

pub(crate) async fn load_one(state: &AppState, id: &str) -> ApiResult<Meme> {
    let row = state.library.meme(id).await?;
    Ok(load(state, vec![row]).await?.remove(0))
}

// ---------------------------------------------------------------------------------------
// Upload

/// Multipart form for uploads.
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct UploadForm {
    /// Folder to upload into (default: the library root).
    folder_id: Option<String>,
    /// One or more images (PNG, JPEG, WebP; at most 25 MiB each). The file name becomes the
    /// title.
    #[schema(value_type = Vec<String>, format = Binary)]
    file: Vec<Vec<u8>>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UploadStatus {
    Created,
    /// Already in the library; `meme` is the existing one.
    Duplicate,
    /// Not imported; see `error`.
    Rejected,
}

#[derive(Serialize, ToSchema)]
pub struct UploadResult {
    /// The uploaded file's name.
    pub file_name: String,
    pub status: UploadStatus,
    pub meme: Option<Meme>,
    pub error: Option<String>,
}

/// Upload images. Each file is reported separately; one bad file doesn't fail the others.
#[utoipa::path(post, operation_id = "upload_memes", path = "/memes", tag = "memes",
    request_body(content = UploadForm, content_type = "multipart/form-data"),
    responses((status = 200, body = Vec<UploadResult>)))]
pub async fn upload(
    State(state): State<AppState>,
    _: Authed,
    mut form: Multipart,
) -> ApiResult<Json<Vec<UploadResult>>> {
    let mut folder_id: Option<String> = None;
    let mut files: Vec<(String, Bytes)> = Vec::new();
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.body_text()))?
    {
        match field.name() {
            Some("folder_id") => {
                let v = field
                    .text()
                    .await
                    .map_err(|e| ApiError::bad_request(e.body_text()))?;
                folder_id = Some(v).filter(|v| !v.is_empty());
            }
            Some("file") => {
                let name = field.file_name().unwrap_or("untitled").to_string();
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|e| ApiError::bad_request(e.body_text()))?;
                files.push((name, bytes));
            }
            _ => {}
        }
    }
    if files.is_empty() {
        return Err(ApiError::bad_request("Send at least one `file` field."));
    }
    state.library.folder_path(folder_id.as_deref()).await?;

    let mut results = Vec::new();
    for (file_name, bytes) in files {
        let title = crate::library::names::split(&file_name).0.to_string();
        let res = state
            .library
            .import(bytes.to_vec(), &title, folder_id.as_deref(), None, None)
            .await;
        results.push(match res {
            Ok(Imported::Created(id)) => UploadResult {
                file_name,
                status: UploadStatus::Created,
                meme: Some(load_one(&state, &id).await?),
                error: None,
            },
            Ok(Imported::Duplicate(id)) => UploadResult {
                file_name,
                status: UploadStatus::Duplicate,
                meme: Some(load_one(&state, &id).await?),
                error: None,
            },
            Err(e) if e.status.is_client_error() => UploadResult {
                file_name,
                status: UploadStatus::Rejected,
                meme: None,
                error: Some(e.detail),
            },
            Err(e) => return Err(e),
        });
    }
    Ok(Json(results))
}

// ---------------------------------------------------------------------------------------
// List and search

#[derive(Deserialize, Serialize, ToSchema, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    /// Best match first (only with text in `q`; otherwise newest).
    Relevance,
    #[default]
    Newest,
    Oldest,
    MostCopied,
    Title,
    /// Shuffled. Pages from `next_cursor` continue the same shuffle; `seed` picks one.
    Random,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListParams {
    /// Search: words and "quoted phrases" (all must match, substrings of title, tags, OCR
    /// text and notes) and `#tag` filters.
    #[param(example = "drake \"too slow\" #reaction")]
    q: Option<String>,
    /// Folder id, or `root`. Omit for the whole library.
    folder: Option<String>,
    /// With `folder`: include memes in its subfolders too.
    #[serde(default)]
    subfolders: bool,
    /// Only memes with this tag (id). Repeat for several (all must match).
    #[serde(default)]
    tag: Vec<String>,
    /// Only favorites.
    favorite: Option<bool>,
    /// Default: `relevance` when searching, else the `default_sort` setting.
    sort: Option<Sort>,
    /// With `sort=random`: the shuffle to use (the same seed gives the same order). Omit for
    /// a new one; `next_cursor` keeps it.
    seed: Option<u64>,
    /// From the previous page's `next_cursor`.
    cursor: Option<String>,
    /// Page size, 1–200 (default 60).
    limit: Option<u32>,
}

#[derive(Serialize, ToSchema)]
pub struct MemePage {
    pub items: Vec<Meme>,
    /// Pass as `cursor` to get the next page; `null` on the last page.
    pub next_cursor: Option<String>,
    /// Matches across all pages.
    pub total: i64,
}

/// List or search memes.
#[utoipa::path(get, operation_id = "list_memes", path = "/memes", tag = "memes", params(ListParams),
    responses((status = 200, body = MemePage), (status = 400, body = Problem, content_type = "application/problem+json")))]
pub async fn list(
    State(state): State<AppState>,
    _: Authed,
    axum_extra::extract::Query(p): axum_extra::extract::Query<ListParams>,
) -> ApiResult<Json<MemePage>> {
    let query = search::parse(p.q.as_deref().unwrap_or(""));
    let uses_fts = query.terms.iter().any(|t| t.chars().count() >= 3);
    let limit = p.limit.unwrap_or(60).clamp(1, 200) as i64;
    let (offset, cursor_seed) = cursor::decode_seeded(p.cursor.as_deref())?;
    let folder_path = match p.folder.as_deref() {
        None | Some("root") => None,
        Some(id) => Some(state.library.folder_path(Some(id)).await?),
    };

    let filters = |qb: &mut QueryBuilder<Sqlite>| {
        qb.push(" FROM memes m");
        if uses_fts {
            qb.push(" JOIN memes_fts ON memes_fts.meme_id = m.id");
        }
        qb.push(" WHERE m.trashed_at IS NULL");
        match (p.folder.as_deref(), &folder_path, p.subfolders) {
            (Some("root"), _, false) => {
                qb.push(" AND m.folder_id IS NULL");
            }
            (Some(id), Some(_), false) => {
                qb.push(" AND m.folder_id = ").push_bind(id.to_string());
            }
            (Some(_), Some(path), true) => {
                let like = format!(
                    "{}/%",
                    path.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
                );
                qb.push(" AND m.folder_id IN (SELECT id FROM folders WHERE path = ")
                    .push_bind(path.clone())
                    .push(" OR path LIKE ")
                    .push_bind(like)
                    .push(" ESCAPE '\\')");
            }
            _ => {}
        }
        if let Some(f) = p.favorite {
            qb.push(" AND m.favorite = ").push_bind(f);
        }
        for t in &p.tag {
            qb.push(" AND EXISTS (SELECT 1 FROM meme_tags mt WHERE mt.meme_id = m.id AND mt.tag_id = ")
                .push_bind(t.clone())
                .push(")");
        }
        search::push_conditions(qb, &query);
    };

    let mut count = QueryBuilder::<Sqlite>::new("SELECT count(*)");
    filters(&mut count);
    let total: i64 = count.build_query_scalar().fetch_one(&state.db).await?;

    let sort = match p.sort {
        Some(s) => s,
        None if uses_fts => Sort::Relevance,
        None => settings::load_settings(&state.db).await?.default_sort,
    };
    if sort == Sort::Random {
        // Shuffle every match (cheap at < 1k memes), then load one page of it.
        let seed = cursor_seed.or(p.seed).unwrap_or_else(rand::random);
        let mut qb = QueryBuilder::<Sqlite>::new("SELECT m.id");
        filters(&mut qb);
        qb.push(" ORDER BY m.id");
        let mut ids: Vec<String> = qb.build_query_scalar().fetch_all(&state.db).await?;
        shuffle(&mut ids, seed);
        let total = ids.len() as i64;
        let page: Vec<String> = ids
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect();
        let mut qb = QueryBuilder::<Sqlite>::new("SELECT * FROM memes WHERE id IN (");
        let mut list = qb.separated(", ");
        for id in &page {
            list.push_bind(id.clone());
        }
        qb.push(")");
        let mut rows: Vec<MemeRow> = if page.is_empty() {
            Vec::new()
        } else {
            qb.build_query_as().fetch_all(&state.db).await?
        };
        rows.sort_by_key(|r| page.iter().position(|id| *id == r.id));
        return Ok(Json(MemePage {
            items: load(&state, rows).await?,
            next_cursor: cursor::next_seeded(offset, limit, total, Some(seed)),
            total,
        }));
    }
    let mut qb = QueryBuilder::<Sqlite>::new("SELECT m.*");
    filters(&mut qb);
    qb.push(match sort {
        Sort::Relevance if uses_fts => {
            " ORDER BY bm25(memes_fts, 0.0, 3.0, 2.0, 1.0, 1.0), m.created_at DESC, m.id"
        }
        Sort::Relevance | Sort::Newest => " ORDER BY m.created_at DESC, m.id",
        Sort::Oldest => " ORDER BY m.created_at ASC, m.id",
        Sort::MostCopied => " ORDER BY m.times_copied DESC, m.created_at DESC, m.id",
        Sort::Title => " ORDER BY m.title COLLATE NOCASE, m.id",
        Sort::Random => unreachable!(),
    });
    qb.push(" LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset);
    let rows: Vec<MemeRow> = qb.build_query_as().fetch_all(&state.db).await?;
    let next_cursor = cursor::next(offset, limit, total);
    Ok(Json(MemePage {
        items: load(&state, rows).await?,
        next_cursor,
        total,
    }))
}

/// Fisher–Yates with a seeded SplitMix64, so the same seed always gives the same order.
fn shuffle<T>(items: &mut [T], seed: u64) {
    let mut state = seed;
    let mut next = || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    for i in (1..items.len()).rev() {
        let j = (next() % (i as u64 + 1)) as usize;
        items.swap(i, j);
    }
}

// ---------------------------------------------------------------------------------------
// One meme

/// Get a meme (also works for memes in the trash).
#[utoipa::path(get, operation_id = "get_meme", path = "/memes/{id}", tag = "memes", params(("id" = String, Path)),
    responses((status = 200, body = Meme), (status = 404, body = Problem, content_type = "application/problem+json")))]
pub async fn get(State(state): State<AppState>, _: Authed, Path(id): Path<String>) -> ApiResult<Json<Meme>> {
    Ok(Json(load_one(&state, &id).await?))
}

/// Fields to change; omitted fields stay as they are.
#[derive(Deserialize, ToSchema, Default)]
pub struct MemePatch {
    /// Renames the file on disk too.
    #[schema(example = "this is fine")]
    title: Option<String>,
    /// Moves the file. `null` moves it to the library root.
    #[serde(default, deserialize_with = "patch::nullable")]
    #[schema(value_type = Option<String>, nullable = true)]
    folder_id: Option<Option<String>>,
    /// Replaces the meme's tags (tag ids).
    tags: Option<Vec<String>>,
    /// Corrects the OCR text; the meme is then never re-OCR'd.
    ocr_text: Option<String>,
    notes: Option<String>,
    favorite: Option<bool>,
    #[serde(default, deserialize_with = "patch::nullable")]
    #[schema(value_type = Option<String>, nullable = true)]
    source_url: Option<Option<String>>,
}

/// Update a meme's metadata, title (renames the file) or folder (moves the file).
#[utoipa::path(patch, operation_id = "update_meme", path = "/memes/{id}", tag = "memes", params(("id" = String, Path)), request_body = MemePatch,
    responses(
        (status = 200, body = Meme),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    ))]
pub async fn update(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Json(p): Json<MemePatch>,
) -> ApiResult<Json<Meme>> {
    state.library.live_meme(&id).await?;
    if let Some(tags) = &p.tags {
        check_tags(&state, tags).await?;
    }
    if p.title.is_some() || p.folder_id.is_some() {
        if let Some(Some(f)) = &p.folder_id {
            state.library.folder_path(Some(f)).await?;
        }
        state
            .library
            .relocate(
                &id,
                p.title.as_deref(),
                p.folder_id.as_ref().map(|f| f.as_deref()),
            )
            .await?;
    }
    let t = now();
    if let Some(text) = &p.ocr_text {
        sqlx::query("UPDATE memes SET ocr_text = ?, ocr_state = 'manual', updated_at = ? WHERE id = ?")
            .bind(text.trim())
            .bind(t)
            .bind(&id)
            .execute(&state.db)
            .await?;
        // Its result would be ignored anyway.
        sqlx::query("DELETE FROM jobs WHERE meme_id = ? AND state = 'queued'")
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(notes) = &p.notes {
        sqlx::query("UPDATE memes SET notes = ?, updated_at = ? WHERE id = ?")
            .bind(notes)
            .bind(t)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(fav) = p.favorite {
        sqlx::query("UPDATE memes SET favorite = ?, updated_at = ? WHERE id = ?")
            .bind(fav)
            .bind(t)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(url) = &p.source_url {
        let url = url.as_deref().map(str::trim).filter(|u| !u.is_empty());
        sqlx::query("UPDATE memes SET source_url = ?, updated_at = ? WHERE id = ?")
            .bind(url)
            .bind(t)
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    if let Some(tags) = &p.tags {
        sqlx::query("DELETE FROM meme_tags WHERE meme_id = ?")
            .bind(&id)
            .execute(&state.db)
            .await?;
        for tag in tags {
            sqlx::query("INSERT OR IGNORE INTO meme_tags (meme_id, tag_id) VALUES (?, ?)")
                .bind(&id)
                .bind(tag)
                .execute(&state.db)
                .await?;
        }
    }
    search::reindex(&state.db, &id).await?;
    Ok(Json(load_one(&state, &id).await?))
}

async fn check_tags(state: &AppState, tags: &[String]) -> ApiResult<()> {
    for t in tags {
        let ok: Option<String> = sqlx::query_scalar("SELECT id FROM tags WHERE id = ?")
            .bind(t)
            .fetch_optional(&state.db)
            .await?;
        if ok.is_none() {
            return Err(ApiError::bad_request(format!("No tag with id {t}.")));
        }
    }
    Ok(())
}

#[derive(Serialize, ToSchema)]
pub struct Copied {
    pub times_copied: i64,
}

/// Record that the meme was copied (feeds `sort=most_copied`).
#[utoipa::path(post, operation_id = "record_copy", path = "/memes/{id}/copied", tag = "memes", params(("id" = String, Path)),
    responses((status = 200, body = Copied), (status = 404, body = Problem, content_type = "application/problem+json")))]
pub async fn copied(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
) -> ApiResult<Json<Copied>> {
    state.library.live_meme(&id).await?;
    let times_copied = sqlx::query_scalar(
        "UPDATE memes SET times_copied = times_copied + 1 WHERE id = ? RETURNING times_copied",
    )
    .bind(&id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(Copied { times_copied }))
}

/// Move a meme to the trash.
#[utoipa::path(delete, operation_id = "trash_meme", path = "/memes/{id}", tag = "memes", params(("id" = String, Path)),
    responses((status = 204, description = "In the trash"), (status = 404, body = Problem, content_type = "application/problem+json")))]
pub async fn delete(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state.library.trash(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------------------
// Files

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct FileParams {
    /// `png` converts the image (browsers can only put PNG on the clipboard). Default: the
    /// stored file as is.
    format: Option<FileFormat>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum FileFormat {
    Png,
}

fn image_response(bytes: Vec<u8>, mime: &str, etag: &str, headers: &HeaderMap) -> Response {
    let etag = format!("\"{etag}\"");
    let cache = [
        (header::ETAG, HeaderValue::from_str(&etag).expect("hex etag")),
        (
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=86400"),
        ),
    ];
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == etag.as_bytes())
    {
        return (StatusCode::NOT_MODIFIED, cache).into_response();
    }
    let mime = HeaderValue::from_str(mime).unwrap_or(HeaderValue::from_static("application/octet-stream"));
    (cache, [(header::CONTENT_TYPE, mime)], bytes).into_response()
}

/// The image file (original bytes, or converted with `format`).
#[utoipa::path(get, operation_id = "get_meme_file", path = "/memes/{id}/file", tag = "memes", params(("id" = String, Path), FileParams),
    responses(
        (status = 200, description = "The image", content(("image/png"), ("image/jpeg"), ("image/webp"))),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    ))]
pub async fn file(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Query(p): Query<FileParams>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let m = state.library.meme(&id).await?;
    let path = state.library.file_path(&m).await?;
    match p.format {
        Some(FileFormat::Png) if m.mime != "image/png" => Ok(image_response(
            thumbs::to_png(&path).await?,
            "image/png",
            &format!("{}-png", m.hash),
            &headers,
        )),
        _ => {
            let bytes = tokio::fs::read(&path)
                .await
                .map_err(|_| ApiError::not_found("The file is missing."))?;
            Ok(image_response(bytes, &m.mime, &m.hash, &headers))
        }
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ThumbParams {
    /// Maximum width in pixels; rounded up to 160, 320 or 640 (default 320).
    w: Option<u32>,
}

/// A thumbnail: JPEG, or PNG when the image has transparency.
#[utoipa::path(get, operation_id = "get_meme_thumb", path = "/memes/{id}/thumb", tag = "memes", params(("id" = String, Path), ThumbParams),
    responses(
        (status = 200, description = "The thumbnail", content(("image/jpeg"), ("image/png"))),
        (status = 404, body = Problem, content_type = "application/problem+json"),
    ))]
pub async fn thumb(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Query(p): Query<ThumbParams>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let m = state.library.meme(&id).await?;
    let w = thumbs::snap_width(p.w.unwrap_or(320));
    let etag = format!("{}-{w}", m.hash);
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == format!("\"{etag}\"").as_bytes())
    {
        return Ok(image_response(Vec::new(), "", &etag, &headers));
    }
    let (bytes, mime) = state.library.thumbnail(&m, w).await?;
    Ok(image_response(bytes, mime, &etag, &headers))
}

// ---------------------------------------------------------------------------------------
// Bulk

#[derive(Deserialize, ToSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BulkAction {
    /// Move to a folder (`null`: the root).
    Move {
        folder_id: Option<String>,
    },
    /// Add tags.
    Tag {
        tag_ids: Vec<String>,
    },
    /// Remove tags.
    Untag {
        tag_ids: Vec<String>,
    },
    Favorite {
        value: bool,
    },
    /// Move to the trash.
    Trash,
    /// Read the text in the images again (skips text corrected by hand). Poll `GET /jobs`.
    Ocr,
}

#[derive(Deserialize, ToSchema)]
#[schema(example = json!({ "ids": ["m_8c1b2a3d4e5f6071"], "action": "tag", "tag_ids": ["t_1f2e3d4c5b6a7980"] }))]
pub struct BulkRequest {
    pub ids: Vec<String>,
    #[serde(flatten)]
    pub action: BulkAction,
}

#[derive(Serialize, ToSchema)]
pub struct BulkResult {
    /// Memes changed (for `ocr`: memes queued).
    pub updated: u64,
}

/// Apply one action to many memes.
#[utoipa::path(post, operation_id = "bulk_update_memes", path = "/memes/bulk", tag = "memes", request_body = BulkRequest,
    responses((status = 200, body = BulkResult), (status = 400, body = Problem, content_type = "application/problem+json"), (status = 404, body = Problem, content_type = "application/problem+json")))]
pub async fn bulk(
    State(state): State<AppState>,
    _: Authed,
    Json(req): Json<BulkRequest>,
) -> ApiResult<Json<BulkResult>> {
    if req.ids.len() > 1000 {
        return Err(ApiError::bad_request("At most 1000 memes at a time."));
    }
    for id in &req.ids {
        state.library.live_meme(id).await?;
    }
    match &req.action {
        BulkAction::Move { folder_id } => {
            state.library.folder_path(folder_id.as_deref()).await?;
            for id in &req.ids {
                state
                    .library
                    .relocate(id, None, Some(folder_id.as_deref()))
                    .await?;
            }
        }
        BulkAction::Tag { tag_ids } | BulkAction::Untag { tag_ids } => {
            check_tags(&state, tag_ids).await?;
            let add = matches!(req.action, BulkAction::Tag { .. });
            for id in &req.ids {
                for t in tag_ids {
                    let sql = if add {
                        "INSERT OR IGNORE INTO meme_tags (meme_id, tag_id) VALUES (?, ?)"
                    } else {
                        "DELETE FROM meme_tags WHERE meme_id = ? AND tag_id = ?"
                    };
                    sqlx::query(sql).bind(id).bind(t).execute(&state.db).await?;
                }
                search::reindex(&state.db, id).await?;
            }
        }
        BulkAction::Favorite { value } => {
            for id in &req.ids {
                sqlx::query("UPDATE memes SET favorite = ? WHERE id = ?")
                    .bind(value)
                    .bind(id)
                    .execute(&state.db)
                    .await?;
            }
        }
        BulkAction::Trash => {
            for id in &req.ids {
                state.library.trash(id).await?;
            }
        }
        BulkAction::Ocr => {
            let mut queued = 0;
            for id in &req.ids {
                if state.library.meme(id).await?.ocr_state != "manual" {
                    jobs::rerun_ocr(&state, id, false).await?;
                    queued += 1;
                }
            }
            return Ok(Json(BulkResult { updated: queued }));
        }
    }
    Ok(Json(BulkResult {
        updated: req.ids.len() as u64,
    }))
}

/// Reconcile the database with the library folder now (also runs on its own after changes
/// on disk and every 10 minutes).
#[utoipa::path(post, operation_id = "rescan_library", path = "/library/rescan", tag = "memes", responses((status = 200, body = ScanReport)))]
pub async fn rescan(State(state): State<AppState>, _: Authed) -> ApiResult<Json<ScanReport>> {
    Ok(Json(state.library.rescan().await?))
}
