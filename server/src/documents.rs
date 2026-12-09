//! Editor API (PLAN.md §5 "editor"): layered documents, edited one change at a time, each
//! change a revision (undo/redo). Writes accept `If-Match: <revision>`; a stale one gets 409.

use crate::auth::Authed;
use crate::editor::compile::{CompileOptions, compile, referenced_files};
use crate::editor::model::*;
use crate::editor::render::{Format, render};
use crate::editor::{DocRow, sanitize};
use crate::error::{ApiError, ApiResult, Problem};
use crate::library::Imported;
use crate::memes::{Meme, load};
use crate::{AppState, cursor, patch};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use utoipa::{IntoParams, ToSchema};

const PROBLEM: &str = "application/problem+json";

// ---------------------------------------------------------------------------------------
// Response model

/// A layered document: a canvas and layers, bottom to top.
#[derive(Serialize, ToSchema)]
pub struct Document {
    #[schema(example = "d_5e6f7a8b9c0d1e2f")]
    pub id: String,
    pub title: String,
    /// Increases with every change; send it back as `If-Match` to avoid overwriting newer
    /// changes. Undo/redo move it back and forth.
    #[schema(example = 7)]
    pub revision: i64,
    pub can_undo: bool,
    pub can_redo: bool,
    /// The meme it was started from.
    pub base_meme_id: Option<String>,
    /// The meme that saving produced (saving again updates it).
    pub meme_id: Option<String>,
    /// The template it was started from or last saved as.
    pub template_id: Option<String>,
    pub canvas: Canvas,
    pub layers: Vec<Layer>,
    pub created_at: i64,
    pub updated_at: i64,
    /// The compiled SVG (what the editor previews).
    #[schema(example = "/api/v1/documents/d_5e6f7a8b9c0d1e2f/svg")]
    pub svg_url: String,
    /// A rendered image (`?format=png|webp|jpeg&scale=`).
    #[schema(example = "/api/v1/documents/d_5e6f7a8b9c0d1e2f/render")]
    pub render_url: String,
}

async fn to_document(state: &AppState, row: DocRow) -> ApiResult<Document> {
    let content = row.content()?;
    let can_undo = state.editor.can_undo(&row).await?;
    Ok(Document {
        svg_url: format!("/api/v1/documents/{}/svg", row.id),
        render_url: format!("/api/v1/documents/{}/render", row.id),
        can_undo,
        can_redo: row.revision < row.head,
        canvas: content.canvas,
        layers: content.layers,
        id: row.id,
        title: row.title,
        revision: row.revision,
        base_meme_id: row.base_meme_id,
        meme_id: row.meme_id,
        template_id: row.template_id,
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

/// The document as JSON with its revision as `ETag`.
async fn respond(state: &AppState, row: DocRow, status: StatusCode) -> ApiResult<Response> {
    let etag = format!("\"{}\"", row.revision);
    let doc = to_document(state, row).await?;
    Ok((
        status,
        [(header::ETAG, HeaderValue::from_str(&etag).expect("digits"))],
        Json(doc),
    )
        .into_response())
}

/// `If-Match: 7` or `"7"`; absent means "whatever is current".
fn if_match(headers: &HeaderMap) -> ApiResult<Option<i64>> {
    let Some(v) = headers.get(header::IF_MATCH) else {
        return Ok(None);
    };
    let s = v
        .to_str()
        .unwrap_or("")
        .trim()
        .trim_start_matches("W/")
        .trim_matches('"');
    if s == "*" {
        return Ok(None);
    }
    s.parse()
        .map(Some)
        .map_err(|_| ApiError::bad_request("If-Match must be the document's revision number."))
}

// ---------------------------------------------------------------------------------------
// Image layers: check sources and size new ones to their image

/// Natural size of an image source.
pub(crate) async fn source_size(state: &AppState, src: &ImageSource) -> ApiResult<(f64, f64)> {
    match src {
        ImageSource::Meme { meme } => {
            let m = state
                .library
                .meme(meme)
                .await
                .map_err(|_| ApiError::bad_request(format!("No meme {meme}.")))?;
            Ok((m.width as f64, m.height as f64))
        }
        ImageSource::Asset { asset } => {
            let (w, h): (i64, i64) = sqlx::query_as("SELECT width, height FROM assets WHERE id = ?")
                .bind(asset)
                .fetch_optional(&state.db)
                .await?
                .ok_or_else(|| ApiError::bad_request(format!("No asset {asset}.")))?;
            Ok((w as f64, h as f64))
        }
    }
}

/// The largest box with the image's aspect ratio that fits in `outer`, centered in it.
pub(crate) fn fit(outer: &Transform, w: f64, h: f64) -> Transform {
    if !(w > 0.0 && h > 0.0) {
        return outer.clone();
    }
    let k = (outer.width / w).min(outer.height / h);
    Transform {
        x: outer.x + (outer.width - w * k) / 2.0,
        y: outer.y + (outer.height - h * k) / 2.0,
        width: w * k,
        height: h * k,
        rotation: outer.rotation,
    }
}

/// Checks image sources exist; a new image without a box is fitted into the canvas.
pub(crate) async fn prepare(state: &AppState, content: &mut Content) -> ApiResult<()> {
    let canvas = Transform {
        x: 0.0,
        y: 0.0,
        width: content.canvas.width as f64,
        height: content.canvas.height as f64,
        rotation: 0.0,
    };
    for layer in &mut content.layers {
        if let LayerKind::Image(ImageLayer { source: Some(src) }) = &layer.kind {
            let (w, h) = source_size(state, src).await?;
            if layer.transform.is_none() {
                layer.transform = Some(fit(&canvas, w, h));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Create, list, get, replace, delete

/// How to start a document: from a meme, from a template, from an empty canvas, or from
/// full content.
#[derive(Deserialize, ToSchema, Default)]
#[schema(example = json!({ "base_meme_id": "m_8c1b2a3d4e5f6071" }))]
pub struct CreateDocument {
    /// Start from this meme: the canvas gets its size and it becomes the bottom layer.
    base_meme_id: Option<String>,
    /// Start from this template: a copy of its canvas and layers, with `fill` applied.
    template_id: Option<String>,
    /// With `template_id`: slot name → content. A text slot takes a string; an image slot
    /// takes a meme id or `{"meme": id}` / `{"asset": id}`, fitted into the slot's box
    /// (aspect ratio kept). Slots left out keep the template's text or stay empty.
    #[serde(default)]
    #[schema(example = json!({ "top": "when the tests pass", "image": "m_8c1b2a3d4e5f6071" }))]
    fill: HashMap<String, crate::templates::FillValue>,
    /// Empty canvas size (default 1080×1080 without a base meme).
    width: Option<u32>,
    height: Option<u32>,
    /// Canvas color for an empty canvas (default white).
    background: Option<String>,
    /// Layers to start with (on top of the base meme, if any).
    #[serde(default)]
    layers: Vec<Layer>,
    #[serde(default)]
    title: String,
}

/// Create a document.
#[utoipa::path(post, operation_id = "create_document", path = "/documents", tag = "editor",
    request_body(content = CreateDocument, examples(
        ("from a meme" = (value = json!({ "base_meme_id": "m_8c1b2a3d4e5f6071" }))),
        ("from a template" = (value = json!({ "template_id": "tpl_0a1b2c3d4e5f6a7b", "fill": { "top": "when the tests pass", "image": "m_8c1b2a3d4e5f6071" } }))),
        ("empty canvas" = (value = json!({ "width": 1080, "height": 1080 }))),
    )),
    responses((status = 201, body = Document), (status = 400, body = Problem, content_type = PROBLEM),
        (status = 404, body = Problem, content_type = PROBLEM, description = "No such meme or template")))]
pub async fn create(
    State(state): State<AppState>,
    _: Authed,
    Json(req): Json<CreateDocument>,
) -> ApiResult<Response> {
    if let Some(template_id) = &req.template_id {
        if req.base_meme_id.is_some()
            || req.width.is_some()
            || req.height.is_some()
            || req.background.is_some()
        {
            return Err(ApiError::bad_request(
                "With template_id, the template sets the canvas: leave out base_meme_id, width, height and background.",
            ));
        }
        let (name, mut content) = crate::templates::instantiate(&state, template_id, &req.fill).await?;
        let title = Some(req.title.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or(name);
        content.layers.extend(req.layers);
        prepare(&state, &mut content).await?;
        let row = state
            .editor
            .create(&title, None, Some(template_id), content)
            .await?;
        return respond(&state, row, StatusCode::CREATED).await;
    }
    if !req.fill.is_empty() {
        return Err(ApiError::bad_request("fill needs a template_id."));
    }
    let mut layers = Vec::new();
    let mut title = req.title.trim().to_string();
    let canvas = match &req.base_meme_id {
        Some(id) => {
            let m = state.library.live_meme(id).await?;
            if title.is_empty() {
                title = m.title.clone();
            }
            layers.push(Layer {
                id: "base".into(),
                name: "Original".into(),
                visible: true,
                locked: true,
                opacity: 1.0,
                transform: Some(Transform {
                    x: 0.0,
                    y: 0.0,
                    width: m.width as f64,
                    height: m.height as f64,
                    rotation: 0.0,
                }),
                slot: None,
                kind: LayerKind::Image(ImageLayer {
                    source: Some(ImageSource::Meme { meme: m.id.clone() }),
                }),
            });
            Canvas {
                width: req.width.unwrap_or(m.width as u32),
                height: req.height.unwrap_or(m.height as u32),
                background: req.background.clone(),
                rotation: 0,
            }
        }
        None => Canvas {
            width: req.width.unwrap_or(1080),
            height: req.height.unwrap_or(1080),
            background: Some(req.background.clone().unwrap_or_else(|| "#ffffff".into())),
            rotation: 0,
        },
    };
    layers.extend(req.layers);
    let mut content = Content { canvas, layers };
    prepare(&state, &mut content).await?;
    let row = state
        .editor
        .create(&title, req.base_meme_id.as_deref(), None, content)
        .await?;
    respond(&state, row, StatusCode::CREATED).await
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListParams {
    /// Only documents started from this meme, or that produced it.
    meme_id: Option<String>,
    cursor: Option<String>,
    /// Page size, 1–200 (default 50).
    limit: Option<u32>,
}

/// A document without its layers.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct DocumentSummary {
    pub id: String,
    pub title: String,
    pub revision: i64,
    pub base_meme_id: Option<String>,
    pub meme_id: Option<String>,
    pub template_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Serialize, ToSchema)]
pub struct DocumentPage {
    /// Most recently changed first.
    pub items: Vec<DocumentSummary>,
    pub next_cursor: Option<String>,
}

/// List documents.
#[utoipa::path(get, operation_id = "list_documents", path = "/documents", tag = "editor", params(ListParams),
    responses((status = 200, body = DocumentPage)))]
pub async fn list(
    State(state): State<AppState>,
    _: Authed,
    Query(p): Query<ListParams>,
) -> ApiResult<Json<DocumentPage>> {
    let limit = p.limit.unwrap_or(50).clamp(1, 200) as i64;
    let offset = cursor::decode(p.cursor.as_deref())?;
    let rows: Vec<DocumentSummary> = sqlx::query_as(
        "SELECT id, title, revision, base_meme_id, meme_id, template_id, created_at, updated_at FROM documents
         WHERE ?1 IS NULL OR base_meme_id = ?1 OR meme_id = ?1
         ORDER BY updated_at DESC, id LIMIT ?2 OFFSET ?3",
    )
    .bind(&p.meme_id)
    .bind(limit + 1)
    .bind(offset)
    .fetch_all(&state.db)
    .await?;
    let more = rows.len() as i64 > limit;
    let items: Vec<DocumentSummary> = rows.into_iter().take(limit as usize).collect();
    Ok(Json(DocumentPage {
        next_cursor: cursor::next(offset, limit, if more { offset + limit + 1 } else { 0 }),
        items,
    }))
}

/// Get a document. The `ETag` is its revision.
#[utoipa::path(get, operation_id = "get_document", path = "/documents/{id}", tag = "editor", params(("id" = String, Path)),
    responses((status = 200, body = Document), (status = 404, body = Problem, content_type = PROBLEM)))]
pub async fn get(State(state): State<AppState>, _: Authed, Path(id): Path<String>) -> ApiResult<Response> {
    let row = state.editor.get(&id).await?;
    respond(&state, row, StatusCode::OK).await
}

/// Replace the whole content (canvas and layers) as one change.
#[utoipa::path(put, operation_id = "replace_document", path = "/documents/{id}", tag = "editor",
    params(("id" = String, Path), ("If-Match" = Option<String>, Header, description = "The revision you edited")),
    request_body = Content,
    responses(
        (status = 200, body = Document),
        (status = 400, body = Problem, content_type = PROBLEM),
        (status = 409, body = Problem, content_type = PROBLEM, description = "Stale revision"),
    ))]
pub async fn replace(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(mut content): Json<Content>,
) -> ApiResult<Response> {
    prepare(&state, &mut content).await?;
    let row = state
        .editor
        .modify(&id, if_match(&headers)?, move |c| {
            *c = content;
            Ok(())
        })
        .await?;
    respond(&state, row, StatusCode::OK).await
}

#[derive(Deserialize, ToSchema)]
pub struct DocumentPatch {
    title: Option<String>,
}

/// Rename a document (not a revision).
#[utoipa::path(patch, operation_id = "update_document", path = "/documents/{id}", tag = "editor", params(("id" = String, Path)),
    request_body = DocumentPatch, responses((status = 200, body = Document), (status = 404, body = Problem, content_type = PROBLEM)))]
pub async fn update(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Json(p): Json<DocumentPatch>,
) -> ApiResult<Response> {
    state.editor.get(&id).await?;
    if let Some(t) = p.title {
        state.editor.set_title(&id, t.trim()).await?;
    }
    let row = state.editor.get(&id).await?;
    respond(&state, row, StatusCode::OK).await
}

/// Delete a document and its history. Memes it produced stay.
#[utoipa::path(delete, operation_id = "delete_document", path = "/documents/{id}", tag = "editor", params(("id" = String, Path)),
    responses((status = 204, description = "Deleted"), (status = 404, body = Problem, content_type = PROBLEM)))]
pub async fn delete(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state.editor.delete(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------------------
// Layers

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AddParams {
    /// Position in the stack (0 = bottom). Default: on top.
    index: Option<usize>,
}

#[derive(Serialize, ToSchema)]
pub struct LayerAdded {
    /// The new layer as stored (with its id and box).
    pub layer: Layer,
    pub document: Document,
}

/// Add a layer of any type. Omitted fields get defaults: text spans the canvas near the top,
/// an image fits the canvas, a drawing covers it.
#[utoipa::path(post, operation_id = "add_layer", path = "/documents/{id}/layers", tag = "editor",
    params(("id" = String, Path), AddParams, ("If-Match" = Option<String>, Header)),
    request_body(content = Layer, examples(
        ("text" = (value = json!({ "type": "text", "text": "When the API works on the first try" }))),
        ("shape" = (value = json!({ "type": "shape", "shape": "arrow", "stroke": "#e11d48", "transform": { "x": 100, "y": 300, "width": 400, "height": 60, "rotation": -20 } }))),
        ("svg" = (value = json!({ "type": "svg", "markup": "<svg viewBox='0 0 100 100'><circle cx='50' cy='50' r='40' fill='#22c55e'/></svg>" }))),
        ("image" = (value = json!({ "type": "image", "source": { "meme": "m_8c1b2a3d4e5f6071" } }))),
    )),
    responses(
        (status = 201, body = LayerAdded),
        (status = 400, body = Problem, content_type = PROBLEM),
        (status = 409, body = Problem, content_type = PROBLEM),
    ))]
pub async fn add_layer(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Query(p): Query<AddParams>,
    headers: HeaderMap,
    Json(mut layer): Json<Layer>,
) -> ApiResult<Response> {
    let canvas = state.editor.get(&id).await?.content()?.canvas;
    if layer.id.is_empty() {
        layer.id = crate::editor::compile::new_layer_id();
    }
    let layer_id = layer.id.clone();
    let mut probe = Content {
        canvas,
        layers: vec![layer],
    };
    prepare(&state, &mut probe).await?;
    let layer = probe.layers.remove(0);
    let row = state
        .editor
        .modify(&id, if_match(&headers)?, move |c| {
            if c.layers.iter().any(|l| l.id == layer.id) {
                return Err(ApiError::conflict(format!(
                    "A layer with id {} already exists.",
                    layer.id
                )));
            }
            let at = p.index.unwrap_or(c.layers.len()).min(c.layers.len());
            c.layers.insert(at, layer);
            Ok(())
        })
        .await?;
    let document = to_document(&state, row).await?;
    let layer = document
        .layers
        .iter()
        .find(|l| l.id == layer_id)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("added layer missing"))?;
    Ok((StatusCode::CREATED, Json(LayerAdded { layer, document })).into_response())
}

/// RFC 7396 JSON merge patch.
fn merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(t), Value::Object(p)) => {
            for (k, v) in p {
                if v.is_null() {
                    t.remove(k);
                } else {
                    merge(t.entry(k.clone()).or_insert(Value::Null), v);
                }
            }
        }
        (t, p) => *t = p.clone(),
    }
}

/// Change a layer with a JSON merge patch (RFC 7396): send only the fields to change, e.g.
/// `{"text": "new caption"}` or `{"transform": {"x": 10}}`. `null` resets a field to its
/// default. The type and id can't change.
#[utoipa::path(patch, operation_id = "update_layer", path = "/documents/{id}/layers/{layer_id}", tag = "editor",
    params(("id" = String, Path), ("layer_id" = String, Path), ("If-Match" = Option<String>, Header)),
    request_body(content = Object, example = json!({ "text": "WHEN THE TESTS PASS", "size": 110 })),
    responses(
        (status = 200, body = Document),
        (status = 400, body = Problem, content_type = PROBLEM),
        (status = 404, body = Problem, content_type = PROBLEM),
        (status = 409, body = Problem, content_type = PROBLEM),
    ))]
pub async fn update_layer(
    State(state): State<AppState>,
    _: Authed,
    Path((id, layer_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(patch): Json<Value>,
) -> ApiResult<Response> {
    if !patch.is_object() {
        return Err(ApiError::bad_request(
            "Send a JSON object with the fields to change.",
        ));
    }
    // Image sources must exist; check before taking the document lock.
    let mut new_size = None;
    if let Some(src) = patch.get("source").filter(|v| !v.is_null()) {
        let src: ImageSource =
            serde_json::from_value(src.clone()).map_err(|e| ApiError::bad_request(format!("source: {e}")))?;
        new_size = Some(source_size(&state, &src).await?);
    }
    let row = state
        .editor
        .modify(&id, if_match(&headers)?, |c| {
            let layer = c
                .layers
                .iter_mut()
                .find(|l| l.id == layer_id)
                .ok_or_else(|| ApiError::not_found("No such layer."))?;
            let was_empty = matches!(layer.kind, LayerKind::Image(ImageLayer { source: None }));
            let mut value = serde_json::to_value(&*layer).map_err(anyhow::Error::from)?;
            let kind = value["type"].clone();
            merge(&mut value, &patch);
            if value["type"] != kind {
                return Err(ApiError::bad_request(
                    "A layer's type can't change; add a new layer.",
                ));
            }
            value["id"] = Value::String(layer.id.clone());
            *layer = serde_json::from_value(value).map_err(|e| ApiError::bad_request(e.to_string()))?;
            // A picture put into an empty slot keeps its aspect ratio inside the slot's box.
            if was_empty
                && patch.get("transform").is_none()
                && let Some((w, h)) = new_size
            {
                layer.transform = Some(fit(&layer.transform(), w, h));
            }
            Ok(())
        })
        .await?;
    respond(&state, row, StatusCode::OK).await
}

/// Remove a layer.
#[utoipa::path(delete, operation_id = "delete_layer", path = "/documents/{id}/layers/{layer_id}", tag = "editor",
    params(("id" = String, Path), ("layer_id" = String, Path), ("If-Match" = Option<String>, Header)),
    responses((status = 200, body = Document), (status = 404, body = Problem, content_type = PROBLEM), (status = 409, body = Problem, content_type = PROBLEM)))]
pub async fn delete_layer(
    State(state): State<AppState>,
    _: Authed,
    Path((id, layer_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let row = state
        .editor
        .modify(&id, if_match(&headers)?, |c| {
            let before = c.layers.len();
            c.layers.retain(|l| l.id != layer_id);
            if c.layers.len() == before {
                return Err(ApiError::not_found("No such layer."));
            }
            Ok(())
        })
        .await?;
    respond(&state, row, StatusCode::OK).await
}

#[derive(Deserialize, ToSchema)]
pub struct MoveLayer {
    /// New position in the stack (0 = bottom).
    index: usize,
}

/// Move a layer up or down the stack.
#[utoipa::path(post, operation_id = "move_layer", path = "/documents/{id}/layers/{layer_id}/move", tag = "editor",
    params(("id" = String, Path), ("layer_id" = String, Path), ("If-Match" = Option<String>, Header)), request_body = MoveLayer,
    responses((status = 200, body = Document), (status = 404, body = Problem, content_type = PROBLEM), (status = 409, body = Problem, content_type = PROBLEM)))]
pub async fn move_layer(
    State(state): State<AppState>,
    _: Authed,
    Path((id, layer_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(m): Json<MoveLayer>,
) -> ApiResult<Response> {
    let row = state
        .editor
        .modify(&id, if_match(&headers)?, |c| {
            let from = c
                .layers
                .iter()
                .position(|l| l.id == layer_id)
                .ok_or_else(|| ApiError::not_found("No such layer."))?;
            let layer = c.layers.remove(from);
            let to = m.index.min(c.layers.len());
            c.layers.insert(to, layer);
            Ok(())
        })
        .await?;
    respond(&state, row, StatusCode::OK).await
}

// ---------------------------------------------------------------------------------------
// Canvas

/// Grow (positive) or crop (negative) the canvas on each side; layers keep their place on
/// the picture. Adding a caption bar is `{"top": 200}`.
#[derive(Deserialize, ToSchema, Default)]
pub struct Extend {
    #[serde(default)]
    top: f64,
    #[serde(default)]
    right: f64,
    #[serde(default)]
    bottom: f64,
    #[serde(default)]
    left: f64,
}

#[derive(Deserialize, ToSchema)]
#[schema(example = json!({ "extend": { "top": 220 }, "background": "#ffffff" }))]
pub struct CanvasPatch {
    /// Applied first. Crop with negative values.
    extend: Option<Extend>,
    /// Set the size directly (layers stay where they are).
    width: Option<u32>,
    height: Option<u32>,
    #[serde(default, deserialize_with = "patch::nullable")]
    #[schema(value_type = Option<String>, nullable = true)]
    background: Option<Option<String>>,
    /// 0, 90, 180 or 270 (clockwise, of the whole result).
    rotation: Option<u32>,
}

/// Crop, resize, rotate or recolor the canvas.
#[utoipa::path(patch, operation_id = "update_canvas", path = "/documents/{id}/canvas", tag = "editor",
    params(("id" = String, Path), ("If-Match" = Option<String>, Header)), request_body = CanvasPatch,
    responses((status = 200, body = Document), (status = 400, body = Problem, content_type = PROBLEM), (status = 409, body = Problem, content_type = PROBLEM)))]
pub async fn update_canvas(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(p): Json<CanvasPatch>,
) -> ApiResult<Response> {
    let row = state
        .editor
        .modify(&id, if_match(&headers)?, |c| {
            if let Some(e) = &p.extend {
                if ![e.top, e.right, e.bottom, e.left].iter().all(|v| v.is_finite()) {
                    return Err(ApiError::bad_request("extend needs numbers."));
                }
                let w = c.canvas.width as f64 + e.left.round() + e.right.round();
                let h = c.canvas.height as f64 + e.top.round() + e.bottom.round();
                if w < 1.0 || h < 1.0 {
                    return Err(ApiError::bad_request("That would crop away the whole canvas."));
                }
                c.canvas.width = w as u32;
                c.canvas.height = h as u32;
                for layer in &mut c.layers {
                    let mut t = layer.transform();
                    t.x += e.left.round();
                    t.y += e.top.round();
                    layer.transform = Some(t);
                }
            }
            if let Some(w) = p.width {
                c.canvas.width = w;
            }
            if let Some(h) = p.height {
                c.canvas.height = h;
            }
            if let Some(bg) = &p.background {
                c.canvas.background = bg.clone();
            }
            if let Some(r) = p.rotation {
                c.canvas.rotation = r;
            }
            Ok(())
        })
        .await?;
    respond(&state, row, StatusCode::OK).await
}

// ---------------------------------------------------------------------------------------
// History

/// Undo the last change.
#[utoipa::path(post, operation_id = "undo", path = "/documents/{id}/undo", tag = "editor",
    params(("id" = String, Path), ("If-Match" = Option<String>, Header)),
    responses((status = 200, body = Document), (status = 409, body = Problem, content_type = PROBLEM, description = "Nothing to undo, or stale")))]
pub async fn undo(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let row = state.editor.step(&id, if_match(&headers)?, -1).await?;
    respond(&state, row, StatusCode::OK).await
}

/// Redo the last undone change.
#[utoipa::path(post, operation_id = "redo", path = "/documents/{id}/redo", tag = "editor",
    params(("id" = String, Path), ("If-Match" = Option<String>, Header)),
    responses((status = 200, body = Document), (status = 409, body = Problem, content_type = PROBLEM, description = "Nothing to redo, or stale")))]
pub async fn redo(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let row = state.editor.step(&id, if_match(&headers)?, 1).await?;
    respond(&state, row, StatusCode::OK).await
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct Revision {
    pub revision: i64,
    pub created_at: i64,
}

#[derive(Serialize, ToSchema)]
pub struct RevisionList {
    /// The current revision (undo/redo move it).
    pub current: i64,
    /// Oldest first. Revisions after `current` can be redone.
    pub items: Vec<Revision>,
}

/// The document's history.
#[utoipa::path(get, operation_id = "list_revisions", path = "/documents/{id}/revisions", tag = "editor", params(("id" = String, Path)),
    responses((status = 200, body = RevisionList), (status = 404, body = Problem, content_type = PROBLEM)))]
pub async fn revisions(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
) -> ApiResult<Json<RevisionList>> {
    let doc = state.editor.get(&id).await?;
    let items = sqlx::query_as(
        "SELECT revision, created_at FROM document_revisions WHERE document_id = ? ORDER BY revision",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(RevisionList {
        current: doc.revision,
        items,
    }))
}

// ---------------------------------------------------------------------------------------
// SVG and rendering

fn svg_response(svg: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "no-store"),
            // If someone opens it directly: no scripts, only this instance's images and fonts.
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; img-src 'self' data:; font-src 'self'; style-src 'unsafe-inline'",
            ),
        ],
        svg,
    )
        .into_response()
}

/// The compiled SVG: what the editor previews and what renders export. Images refer to
/// `/api/v1/memes/{id}/file`; fonts come from `/api/v1/fonts/…` via `@font-face`.
#[utoipa::path(get, operation_id = "get_document_svg", path = "/documents/{id}/svg", tag = "editor", params(("id" = String, Path)),
    responses((status = 200, description = "SVG", content_type = "image/svg+xml"), (status = 404, body = Problem, content_type = PROBLEM)))]
pub async fn svg(State(state): State<AppState>, _: Authed, Path(id): Path<String>) -> ApiResult<Response> {
    let content = state.editor.get(&id).await?.content()?;
    Ok(svg_response(compile(
        &content,
        &state.editor.fonts,
        CompileOptions { font_faces: true },
    )))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RenderParams {
    /// Default `png`.
    format: Option<Format>,
    /// Size multiplier, 0.05–4 (default 1).
    scale: Option<f32>,
}

/// Loads the images an SVG refers to.
async fn load_images(state: &AppState, svg: &str) -> ApiResult<HashMap<String, Arc<Vec<u8>>>> {
    let mut images = HashMap::new();
    for href in referenced_files(svg) {
        let Some((kind, id)) = sanitize::instance_file(&href) else {
            continue;
        };
        let path = match kind {
            "memes" => match state.library.meme(id).await {
                Ok(m) => state.library.file_path(&m).await?,
                Err(_) => continue,
            },
            _ => match crate::assets::path(state, id).await {
                Ok(p) => p,
                Err(_) => continue,
            },
        };
        if let Ok(bytes) = tokio::fs::read(&path).await {
            images.insert(href, Arc::new(bytes));
        }
    }
    Ok(images)
}

/// Compiles and renders normalized content.
pub async fn render_content(
    state: &AppState,
    content: &Content,
    format: Format,
    scale: f32,
) -> ApiResult<Vec<u8>> {
    if !(0.05..=4.0).contains(&scale) {
        return Err(ApiError::bad_request("scale must be between 0.05 and 4."));
    }
    let svg = compile(content, &state.editor.fonts, CompileOptions::default());
    let images = load_images(state, &svg).await?;
    let fonts = state.editor.fonts.clone();
    tokio::task::spawn_blocking(move || render(&svg, &fonts, images, scale, format))
        .await
        .map_err(|e| ApiError::from(anyhow::anyhow!(e)))?
        .map_err(|e| ApiError::bad_request(e.to_string()))
}

fn image(bytes: Vec<u8>, format: Format) -> Response {
    (
        [
            (header::CONTENT_TYPE, format.mime()),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response()
}

/// Render the document to an image.
#[utoipa::path(get, operation_id = "render_document", path = "/documents/{id}/render", tag = "editor", params(("id" = String, Path), RenderParams),
    responses(
        (status = 200, description = "The image", content(("image/png"), ("image/webp"), ("image/jpeg"))),
        (status = 400, body = Problem, content_type = PROBLEM),
        (status = 404, body = Problem, content_type = PROBLEM),
    ))]
pub async fn render_document(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    Query(p): Query<RenderParams>,
) -> ApiResult<Response> {
    let content = state.editor.get(&id).await?.content()?;
    let format = p.format.unwrap_or_default();
    Ok(image(
        render_content(&state, &content, format, p.scale.unwrap_or(1.0)).await?,
        format,
    ))
}

/// Content to render without storing it.
#[derive(Deserialize, ToSchema)]
#[schema(example = json!({
    "canvas": { "width": 800, "height": 400, "background": "#1e1b4b" },
    "layers": [{ "type": "text", "text": "Rendered without saving anything", "fill": "#facc15" }],
    "format": "png"
}))]
pub struct RenderRequest {
    #[serde(flatten)]
    content: Content,
    format: Option<Format>,
    scale: Option<f32>,
}

/// Render a document given in the request (nothing is stored).
#[utoipa::path(post, operation_id = "render", path = "/render", tag = "editor", request_body = RenderRequest,
    responses(
        (status = 200, description = "The image", content(("image/png"), ("image/webp"), ("image/jpeg"))),
        (status = 400, body = Problem, content_type = PROBLEM),
    ))]
pub async fn render_stateless(
    State(state): State<AppState>,
    _: Authed,
    Json(req): Json<RenderRequest>,
) -> ApiResult<Response> {
    let mut content = req.content;
    prepare(&state, &mut content).await?;
    state.editor.normalize(&mut content)?;
    let format = req.format.unwrap_or_default();
    Ok(image(
        render_content(&state, &content, format, req.scale.unwrap_or(1.0)).await?,
        format,
    ))
}

// ---------------------------------------------------------------------------------------
// Save

#[derive(Deserialize, ToSchema, Default)]
pub struct SaveRequest {
    /// Title of a new meme. Default: the document's title, else the base meme's.
    title: Option<String>,
    /// Folder of a new meme. Default: the base meme's folder.
    #[serde(default, deserialize_with = "patch::nullable")]
    #[schema(value_type = Option<String>, nullable = true)]
    folder_id: Option<Option<String>>,
    /// Make a new meme even if this document already produced one.
    #[serde(default)]
    as_new: bool,
}

#[derive(Serialize, ToSchema)]
pub struct Saved {
    pub meme: Meme,
    /// False when an earlier save's meme was updated, or the library already had exactly this
    /// image (then `meme` is that one).
    pub created: bool,
}

/// Render the document into the library as a meme (lossless WebP). The first save creates
/// a meme; later saves update that meme's file. The original meme is never changed, and the
/// document is kept so the meme stays editable.
#[utoipa::path(post, operation_id = "save_document", path = "/documents/{id}/save", tag = "editor", params(("id" = String, Path)),
    request_body(content = SaveRequest, description = "Optional"),
    responses(
        (status = 200, body = Saved),
        (status = 404, body = Problem, content_type = PROBLEM),
        (status = 409, body = Problem, content_type = PROBLEM),
    ))]
pub async fn save(
    State(state): State<AppState>,
    _: Authed,
    Path(id): Path<String>,
    body: Option<Json<SaveRequest>>,
) -> ApiResult<Json<Saved>> {
    let req = body.map(|Json(b)| b).unwrap_or_default();
    let doc = state.editor.get(&id).await?;
    let content = doc.content()?;
    let empty: Vec<&str> = content
        .layers
        .iter()
        .filter(|l| l.visible && matches!(l.kind, LayerKind::Image(ImageLayer { source: None })))
        .map(|l| l.slot.as_deref().unwrap_or(&l.id))
        .collect();
    if !empty.is_empty() {
        return Err(ApiError::conflict(format!(
            "Fill the empty image slot{} {} first (set the layer's source), or hide or delete it.",
            if empty.len() == 1 { "" } else { "s" },
            empty.join(", ")
        )));
    }
    let bytes = render_content(&state, &content, Format::Webp, 1.0).await?;

    if !req.as_new
        && let Some(meme_id) = &doc.meme_id
        && state.library.live_meme(meme_id).await.is_ok()
    {
        state.library.replace_edit(meme_id, bytes).await?;
        let meme = load(&state, vec![state.library.meme(meme_id).await?])
            .await?
            .remove(0);
        return Ok(Json(Saved { meme, created: false }));
    }

    let base = match &doc.base_meme_id {
        Some(b) => state.library.meme(b).await.ok(),
        None => None,
    };
    let title = req
        .title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| Some(doc.title.clone()).filter(|t| !t.is_empty()))
        .unwrap_or_else(|| "untitled".into());
    let title = if base.as_ref().is_some_and(|b| b.title == title) {
        format!("{title} (edit)")
    } else {
        title
    };
    let folder = match req.folder_id {
        Some(f) => f,
        None => base
            .as_ref()
            .filter(|b| b.trashed_at.is_none())
            .and_then(|b| b.folder_id.clone()),
    };
    state.library.folder_path(folder.as_deref()).await?;
    let (meme_id, created) = match state
        .library
        .import(bytes, &title, folder.as_deref(), None, None)
        .await?
    {
        Imported::Created(m) => (m, true),
        Imported::Duplicate(m) => (m, false),
    };
    if doc.meme_id.is_none() && state.editor.produced(&meme_id).await?.is_none() {
        state.editor.set_meme(&id, &meme_id).await?;
    }
    let meme = load(&state, vec![state.library.meme(&meme_id).await?])
        .await?
        .remove(0);
    Ok(Json(Saved { meme, created }))
}

// ---------------------------------------------------------------------------------------
// Fonts

/// The bundled fonts, for `@font-face` in the SVG preview: `Anton-Regular.ttf` (text) and
/// `NotoEmoji.ttf` (emoji fallback).
#[utoipa::path(get, operation_id = "get_font", path = "/fonts/{name}", tag = "editor", params(("name" = String, Path)),
    responses((status = 200, description = "The font", content_type = "font/ttf"), (status = 404, body = Problem, content_type = PROBLEM)))]
pub async fn font(State(state): State<AppState>, _: Authed, Path(name): Path<String>) -> ApiResult<Response> {
    let path = state
        .editor
        .fonts
        .file(&name)
        .ok_or_else(|| ApiError::not_found("No such font."))?;
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| ApiError::not_found("No such font."))?;
    Ok((
        [
            (header::CONTENT_TYPE, "font/ttf"),
            (header::CACHE_CONTROL, "private, max-age=604800"),
        ],
        bytes,
    )
        .into_response())
}
