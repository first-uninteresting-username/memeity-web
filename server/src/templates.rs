//! Templates (PLAN.md §6): layered documents with named slots, used to start new documents.
//! A slot is an image or text layer with a `slot` name; `POST /documents {template_id, fill}`
//! copies the template and fills its slots in one call.
//!
//! Templates are self-contained: pictures from the library are copied into assets when a
//! template is stored (so trashing the meme can't break it), and image slots are always
//! empty. They have no history and are never rasterized for storage; thumbnails render on
//! request.

use crate::auth::Authed;
use crate::db::now;
use crate::documents::{fit, prepare, render_content, source_size};
use crate::editor::model::*;
use crate::editor::render::Format;
use crate::error::{ApiError, ApiResult, Problem};
use crate::library::{hash, new_id};
use crate::{AppState, assets};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use utoipa::{IntoParams, ToSchema};

const PROBLEM: &str = "application/problem+json";
const MAX_NAME: usize = 100;

#[derive(sqlx::FromRow)]
struct TemplateRow {
    id: String,
    name: String,
    content: String,
    created_at: i64,
    updated_at: i64,
}

impl TemplateRow {
    fn content(&self) -> ApiResult<Content> {
        serde_json::from_str(&self.content)
            .map_err(|e| anyhow::anyhow!("stored template {}: {e}", self.id).into())
    }
}

#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum SlotKind {
    Text,
    Image,
}

/// A place to fill when starting a document from the template.
#[derive(Serialize, ToSchema)]
pub struct Slot {
    /// The key to use in `fill`.
    #[schema(example = "top")]
    pub name: String,
    #[serde(rename = "type")]
    pub kind: SlotKind,
    /// The layer that holds it.
    #[schema(example = "l_3f2a1b0c")]
    pub layer_id: String,
    /// Text slots: the template's text, kept when `fill` leaves the slot out.
    #[schema(example = "TOP TEXT")]
    pub text: Option<String>,
}

/// Slots in stack order (bottom to top).
fn slots(content: &Content) -> Vec<Slot> {
    content
        .layers
        .iter()
        .filter_map(|l| {
            let name = l.slot.clone()?;
            let (kind, text) = match &l.kind {
                LayerKind::Text(t) => (SlotKind::Text, Some(t.text.clone())),
                LayerKind::Image(_) => (SlotKind::Image, None),
                _ => return None,
            };
            Some(Slot {
                name,
                kind,
                layer_id: l.id.clone(),
                text,
            })
        })
        .collect()
}

/// A template without its layers.
#[derive(Serialize, ToSchema)]
pub struct TemplateSummary {
    #[schema(example = "tpl_0a1b2c3d4e5f6a7b")]
    pub id: String,
    #[schema(example = "Top and bottom text")]
    pub name: String,
    pub slots: Vec<Slot>,
    /// Size of the result (after canvas rotation).
    pub width: u32,
    pub height: u32,
    pub created_at: i64,
    pub updated_at: i64,
    /// A rendered preview, `?w=160|320|640` (WebP). Empty image slots show as placeholders.
    #[schema(example = "/api/v1/templates/tpl_0a1b2c3d4e5f6a7b/thumb")]
    pub thumb_url: String,
}

/// A template: a canvas and layers like a document, some of them slots.
#[derive(Serialize, ToSchema)]
pub struct Template {
    #[serde(flatten)]
    pub summary: TemplateSummary,
    pub canvas: Canvas,
    pub layers: Vec<Layer>,
}

fn summary(row: &TemplateRow, content: &Content) -> TemplateSummary {
    let (width, height) = content.canvas.output_size();
    TemplateSummary {
        thumb_url: format!("/api/v1/templates/{}/thumb", row.id),
        id: row.id.clone(),
        name: row.name.clone(),
        slots: slots(content),
        width,
        height,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

fn to_template(row: TemplateRow) -> ApiResult<Template> {
    let content = row.content()?;
    Ok(Template {
        summary: summary(&row, &content),
        canvas: content.canvas,
        layers: content.layers,
    })
}

async fn get_row(state: &AppState, id: &str) -> ApiResult<TemplateRow> {
    sqlx::query_as("SELECT * FROM templates WHERE id = ?")
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| ApiError::not_found("No such template."))
}

fn clean_name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(ApiError::bad_request(format!(
            "Template names need 1 to {MAX_NAME} characters."
        )));
    }
    Ok(name.to_string())
}

/// Checks and normalizes content for storing as a template: image slots are emptied and
/// pictures from the library become assets.
async fn template_content(state: &AppState, mut content: Content) -> ApiResult<Content> {
    for layer in &mut content.layers {
        if layer.slot.as_deref().is_some_and(|s| !s.trim().is_empty())
            && let LayerKind::Image(img) = &mut layer.kind
        {
            img.source = None;
        }
    }
    prepare(state, &mut content).await?;
    for layer in &mut content.layers {
        let LayerKind::Image(ImageLayer { source: Some(src) }) = &mut layer.kind else {
            continue;
        };
        let ImageSource::Meme { meme } = src else {
            continue;
        };
        let meme = meme.clone();
        let m = state
            .library
            .meme(&meme)
            .await
            .map_err(|_| ApiError::bad_request(format!("No meme {meme}.")))?;
        let bytes = tokio::fs::read(state.library.file_path(&m).await?)
            .await
            .map_err(|_| ApiError::bad_request(format!("The file of meme {meme} is missing.")))?;
        let asset = assets::store(state, &m.title, &bytes).await?;
        *src = ImageSource::Asset { asset: asset.id };
    }
    state.editor.normalize(&mut content)?;
    Ok(content)
}

async fn insert(state: &AppState, name: &str, content: &Content) -> ApiResult<TemplateRow> {
    let id = new_id("tpl");
    let json = serde_json::to_string(content).map_err(anyhow::Error::from)?;
    let t = now();
    sqlx::query("INSERT INTO templates (id, name, content, created_at, updated_at) VALUES (?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(name)
        .bind(&json)
        .bind(t)
        .bind(t)
        .execute(&state.db)
        .await?;
    get_row(state, &id).await
}

async fn store_update(
    state: &AppState,
    id: &str,
    name: Option<&str>,
    content: Option<&Content>,
) -> ApiResult<TemplateRow> {
    let json = content
        .map(serde_json::to_string)
        .transpose()
        .map_err(anyhow::Error::from)?;
    sqlx::query(
        "UPDATE templates SET name = coalesce(?, name), content = coalesce(?, content), updated_at = ? WHERE id = ?",
    )
    .bind(name)
    .bind(json)
    .bind(now())
    .bind(id)
    .execute(&state.db)
    .await?;
    get_row(state, id).await
}

/// Stores a template from an import: content is normalized but not otherwise changed (its
/// image ids were already mapped to this instance's). Returns the new id.
pub(crate) async fn import(state: &AppState, name: &str, mut content: Content) -> ApiResult<String> {
    let name = clean_name(name)?;
    state.editor.normalize(&mut content)?;
    Ok(insert(state, &name, &content).await?.id)
}

/// The name of a template that uses the asset, if any.
pub async fn using_asset(state: &AppState, asset_id: &str) -> ApiResult<Option<String>> {
    let needle = serde_json::to_string(&ImageSource::Asset {
        asset: asset_id.to_string(),
    })
    .map_err(anyhow::Error::from)?;
    Ok(
        sqlx::query_scalar("SELECT name FROM templates WHERE instr(content, ?) > 0 ORDER BY name LIMIT 1")
            .bind(needle)
            .fetch_optional(&state.db)
            .await?,
    )
}

// ---------------------------------------------------------------------------------------
// Filling

/// What goes into a slot: text for a text slot; for an image slot a meme or asset id, or
/// an image source object.
#[derive(Deserialize, ToSchema, Clone, Debug)]
#[serde(untagged)]
pub enum FillValue {
    Text(String),
    Image(ImageSource),
}

/// The template's name and a copy of its content with `fill` applied.
pub async fn instantiate(
    state: &AppState,
    id: &str,
    fill: &HashMap<String, FillValue>,
) -> ApiResult<(String, Content)> {
    let row = get_row(state, id).await?;
    let mut content = row.content()?;
    let names: Vec<String> = slots(&content).into_iter().map(|s| s.name).collect();
    let mut unknown: Vec<&str> = fill
        .keys()
        .filter(|k| !names.contains(k))
        .map(String::as_str)
        .collect();
    if !unknown.is_empty() {
        unknown.sort();
        return Err(ApiError::bad_request(format!(
            "No slot {} in this template. {}",
            unknown.join(", "),
            if names.is_empty() {
                "It has no slots.".to_string()
            } else {
                format!("Its slots: {}.", names.join(", "))
            }
        )));
    }
    for layer in &mut content.layers {
        let Some(value) = layer.slot.as_ref().and_then(|s| fill.get(s)) else {
            continue;
        };
        let slot = layer.slot.clone().unwrap_or_default();
        match (&mut layer.kind, value) {
            (LayerKind::Text(t), FillValue::Text(text)) => {
                // A name made from the old text follows the new one.
                if layer.name == t.text.chars().take(30).collect::<String>() {
                    layer.name.clear();
                }
                t.text = text.clone();
            }
            (LayerKind::Text(_), FillValue::Image(_)) => {
                return Err(ApiError::bad_request(format!(
                    "Slot {slot} is text: fill it with a string."
                )));
            }
            (LayerKind::Image(img), value) => {
                let src = match value {
                    FillValue::Image(src) => src.clone(),
                    FillValue::Text(id) if id.starts_with("a_") => ImageSource::Asset { asset: id.clone() },
                    FillValue::Text(id) => ImageSource::Meme { meme: id.clone() },
                };
                let (w, h) = source_size(state, &src).await?;
                let outer = layer.transform.clone().unwrap_or_default();
                layer.transform = Some(fit(&outer, w, h));
                img.source = Some(src);
            }
            _ => {}
        }
    }
    Ok((row.name, content))
}

// ---------------------------------------------------------------------------------------
// Handlers

/// All templates, by name.
#[utoipa::path(get, operation_id = "list_templates", path = "/templates", tag = "templates",
    responses((status = 200, body = Vec<TemplateSummary>)))]
pub async fn list(State(state): State<AppState>, _: Authed) -> ApiResult<Json<Vec<TemplateSummary>>> {
    let rows: Vec<TemplateRow> = sqlx::query_as("SELECT * FROM templates ORDER BY name COLLATE NOCASE, id")
        .fetch_all(&state.db)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(summary(&row, &row.content()?));
    }
    Ok(Json(out))
}

/// A new template from content. Usually easier: build a document, then
/// `POST /documents/{id}/save-as-template`.
#[derive(Deserialize, ToSchema)]
#[schema(example = json!({
    "name": "Top and bottom text",
    "canvas": { "width": 1080, "height": 1080, "background": "#000000" },
    "layers": [
        { "type": "image", "slot": "image", "transform": { "x": 0, "y": 0, "width": 1080, "height": 1080 } },
        { "type": "text", "slot": "top", "text": "TOP TEXT" },
        { "type": "text", "slot": "bottom", "text": "BOTTOM TEXT", "transform": { "x": 54, "y": 900, "width": 972, "height": 0 } }
    ]
}))]
pub struct NewTemplate {
    name: String,
    canvas: Canvas,
    #[serde(default)]
    layers: Vec<Layer>,
}

/// Create a template. Image slots are stored empty; pictures from the library are copied
/// into assets so the template doesn't depend on them.
#[utoipa::path(post, operation_id = "create_template", path = "/templates", tag = "templates", request_body = NewTemplate,
    responses((status = 201, body = Template), (status = 400, body = Problem, content_type = PROBLEM)))]
pub async fn create(
    State(state): State<AppState>,
    _: Authed,
    Json(req): Json<NewTemplate>,
) -> ApiResult<(StatusCode, Json<Template>)> {
    let name = clean_name(&req.name)?;
    let content = template_content(
        &state,
        Content {
            canvas: req.canvas,
            layers: req.layers,
        },
    )
    .await?;
    let row = insert(&state, &name, &content).await?;
    Ok((StatusCode::CREATED, Json(to_template(row)?)))
}

/// Get a template with its layers.
#[utoipa::path(get, operation_id = "get_template", path = "/templates/{id}", tag = "templates", params(("id" = String, Path)),
    responses((status = 200, body = Template), (status = 404, body = Problem, content_type = PROBLEM)))]
pub async fn get(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
) -> ApiResult<Json<Template>> {
    Ok(Json(to_template(get_row(&state, &id).await?)?))
}

/// Fields to change; `canvas` and `layers` each replace the stored ones.
#[derive(Deserialize, ToSchema)]
#[schema(example = json!({ "name": "Drake approves" }))]
pub struct TemplatePatch {
    name: Option<String>,
    canvas: Option<Canvas>,
    layers: Option<Vec<Layer>>,
}

/// Rename a template or replace its canvas or layers.
#[utoipa::path(patch, operation_id = "update_template", path = "/templates/{id}", tag = "templates", params(("id" = String, Path)),
    request_body = TemplatePatch,
    responses((status = 200, body = Template), (status = 400, body = Problem, content_type = PROBLEM), (status = 404, body = Problem, content_type = PROBLEM)))]
pub async fn update(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Json(p): Json<TemplatePatch>,
) -> ApiResult<Json<Template>> {
    let row = get_row(&state, &id).await?;
    let name = p.name.as_deref().map(clean_name).transpose()?;
    let content = if p.canvas.is_some() || p.layers.is_some() {
        let old = row.content()?;
        let content = Content {
            canvas: p.canvas.unwrap_or(old.canvas),
            layers: p.layers.unwrap_or(old.layers),
        };
        Some(template_content(&state, content).await?)
    } else {
        None
    };
    let row = store_update(&state, &id, name.as_deref(), content.as_ref()).await?;
    Ok(Json(to_template(row)?))
}

/// Delete a template. Documents started from it stay; its assets stay too.
#[utoipa::path(delete, operation_id = "delete_template", path = "/templates/{id}", tag = "templates", params(("id" = String, Path)),
    responses((status = 204, description = "Deleted"), (status = 404, body = Problem, content_type = PROBLEM)))]
pub async fn delete(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let res = sqlx::query("DELETE FROM templates WHERE id = ?")
        .bind(&id)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::not_found("No such template."));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ThumbParams {
    /// Maximum width in pixels; rounded up to 160, 320 or 640 (default 320). Templates
    /// narrower than that render at their own size.
    w: Option<u32>,
}

/// A preview of the template (WebP). Empty image slots show as grey placeholders.
#[utoipa::path(get, operation_id = "get_template_thumb", path = "/templates/{id}/thumb", tag = "templates",
    params(("id" = String, Path), ThumbParams),
    responses(
        (status = 200, description = "The preview", content_type = "image/webp"),
        (status = 304, description = "Not modified (If-None-Match)"),
        (status = 404, body = Problem, content_type = PROBLEM),
    ))]
pub async fn thumb(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Query(p): Query<ThumbParams>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let row = get_row(&state, &id).await?;
    let w = match p.w.unwrap_or(320) {
        0..=160 => 160,
        161..=320 => 320,
        _ => 640,
    };
    let etag = format!("\"{}-{w}\"", &hash(row.content.as_bytes())[..16]);
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == etag.as_bytes())
    {
        return Ok((StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response());
    }
    let content = row.content()?;
    let (ow, _) = content.canvas.output_size();
    let scale = (w as f32 / ow as f32).clamp(0.05, 1.0);
    let bytes = render_content(&state, &content, Format::Webp, scale).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/webp".to_string()),
            (header::CACHE_CONTROL, "private, no-cache".to_string()),
            (header::ETAG, etag),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Deserialize, ToSchema, Default)]
pub struct SaveAsTemplate {
    /// Name of a new template. Default: the document's title.
    name: Option<String>,
    /// Replace this template's canvas and layers instead of making a new one (its name
    /// changes only if `name` is given).
    template_id: Option<String>,
}

/// Store the document as a template: layers with a `slot` become the places to fill. Image
/// slots are emptied and library pictures become assets. The document remembers the
/// template (`template_id`).
#[utoipa::path(post, operation_id = "save_document_as_template", path = "/documents/{id}/save-as-template", tag = "templates",
    params(("id" = String, Path)),
    request_body(content = SaveAsTemplate, description = "Optional"),
    responses(
        (status = 201, body = Template, description = "A new template"),
        (status = 200, body = Template, description = "`template_id` was updated"),
        (status = 400, body = Problem, content_type = PROBLEM),
        (status = 404, body = Problem, content_type = PROBLEM),
    ))]
pub async fn save_as_template(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    body: Option<Json<SaveAsTemplate>>,
) -> ApiResult<(StatusCode, Json<Template>)> {
    let req = body.map(|Json(b)| b).unwrap_or_default();
    let doc = state.editor.get(&id).await?;
    let name = req.name.as_deref().map(clean_name).transpose()?;
    if let Some(tid) = &req.template_id {
        get_row(&state, tid).await?;
    }
    let content = template_content(&state, doc.content()?).await?;
    let (status, row) = match &req.template_id {
        Some(tid) => (
            StatusCode::OK,
            store_update(&state, tid, name.as_deref(), Some(&content)).await?,
        ),
        None => {
            let name = name.unwrap_or_else(|| {
                let title: String = doc.title.trim().chars().take(MAX_NAME).collect();
                if title.is_empty() {
                    "Untitled template".into()
                } else {
                    title
                }
            });
            (StatusCode::CREATED, insert(&state, &name, &content).await?)
        }
    };
    state.editor.set_template(&id, &row.id).await?;
    Ok((status, Json(to_template(row)?)))
}
