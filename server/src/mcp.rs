//! MCP endpoint (PLAN.md §5): Streamable HTTP at `/mcp`, stateless, with the same auth as the
//! REST API. The tools are a curated, agent-friendly subset of the REST API: each one calls
//! the REST handlers in-process with the caller's credentials, so validation, auth and
//! behavior are exactly the REST API's and can't drift from it.

use crate::AppState;
use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header, request::Parts};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::Extension;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, ServerHandler, schemars, tool, tool_handler, tool_router};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::Arc;
use tower::ServiceExt;

const INSTRUCTIONS: &str = "memeity is a meme library. Find memes with search_memes (words match \
the title, tags, text in the image and notes; #tag filters). To make a meme: create_document \
from a meme (base_meme_id), from a template (template_id + fill; see list_templates), or an \
empty canvas; add or change layers; look at it with render_document; then save_document to put \
it in the library. Every layer is a box (transform: x, y, width, height, rotation in canvas \
pixels). The REST API (documented at /api/docs) can do everything these tools do and more.";

/// The `/mcp` service. `api` is the REST router the tools call.
pub fn service(api: Router) -> StreamableHttpService<Memeity, NeverSessionManager> {
    StreamableHttpService::new(
        move || Ok(Memeity::new(api.clone())),
        Arc::new(NeverSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_sse_keep_alive(None)
            // rmcp's DNS-rebinding guard only allows loopback hosts by default, which would
            // reject every request behind a reverse proxy. Every /mcp request is authenticated
            // (see `require_auth`; a rebinding page gets no credentials), so it isn't needed.
            .disable_allowed_hosts(),
    )
}

/// Rejects requests without valid credentials, like every REST endpoint.
pub async fn require_auth(State(state): State<AppState>, req: Request, next: Next) -> Response {
    match crate::auth::authenticate(req.headers(), &state).await {
        Ok(_) => next.run(req).await,
        Err(e) => e.into_response(),
    }
}

#[derive(Clone)]
pub struct Memeity {
    api: Router,
    tool_router: ToolRouter<Self>,
}

/// A REST response.
struct Reply {
    status: StatusCode,
    content_type: String,
    bytes: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap_or(Value::Null)
    }

    /// The problem detail of an error response, as a tool error the model can read.
    fn error(&self) -> CallToolResult {
        let v = self.json();
        let msg = v["detail"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| String::from_utf8_lossy(&self.bytes).into_owned());
        CallToolResult::error(vec![ContentBlock::text(format!(
            "{} {}: {msg}",
            self.status.as_u16(),
            self.status.canonical_reason().unwrap_or("")
        ))])
    }

    /// JSON body as text, or the error.
    fn into_result(self) -> CallToolResult {
        if !self.status.is_success() {
            return self.error();
        }
        CallToolResult::success(vec![ContentBlock::text(
            String::from_utf8_lossy(&self.bytes).into_owned(),
        )])
    }

    fn image(&self) -> ContentBlock {
        ContentBlock::image(STANDARD.encode(&self.bytes), self.content_type.clone())
    }
}

fn internal(e: impl std::fmt::Display) -> ErrorData {
    ErrorData::internal_error(e.to_string(), None)
}

/// A query string from pairs, skipping `None`.
fn query(pairs: &[(&str, Option<String>)]) -> String {
    let set: Vec<(&str, &str)> = pairs
        .iter()
        .filter_map(|(k, v)| v.as_deref().map(|v| (*k, v)))
        .collect();
    if set.is_empty() {
        String::new()
    } else {
        format!("?{}", serde_urlencoded::to_string(set).unwrap_or_default())
    }
}

/// A path segment from an id; ids are letters, digits and `_`, so anything else is refused.
fn id(v: &str) -> Result<&str, CallToolResult> {
    if !v.is_empty()
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        Ok(v)
    } else {
        Err(CallToolResult::error(vec![ContentBlock::text(format!(
            "“{v}” isn't a valid id."
        ))]))
    }
}

macro_rules! ids {
    ($($v:expr),+) => {
        ($(match id(&$v) { Ok(v) => v, Err(e) => return Ok(e) }),+)
    };
}

// ---------------------------------------------------------------------------------------
// Parameters

#[derive(Deserialize, schemars::JsonSchema)]
pub struct SearchParams {
    /// Words and "quoted phrases" that must all match (substrings of title, tags, text in
    /// the image, notes). `#name` filters by tag. Empty: all memes.
    query: Option<String>,
    /// Only this folder (id), or `root` for the top level.
    folder_id: Option<String>,
    /// Only memes with this tag (id).
    tag_id: Option<String>,
    /// Only favorites.
    favorite: Option<bool>,
    /// relevance, newest, oldest, most_copied, title or random (pages from `cursor` keep
    /// the shuffle).
    sort: Option<String>,
    /// 1–200, default 20.
    limit: Option<u32>,
    /// `next_cursor` from the previous page.
    cursor: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct MemeParams {
    meme_id: String,
    /// Include a 640 px preview image (default true).
    image: Option<bool>,
}

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
pub struct LinkParams {
    /// A post on X, Reddit or Bluesky, or an Imgur image link.
    url: String,
    /// Folder for the new memes (default: the top level).
    #[serde(skip_serializing_if = "Option::is_none")]
    folder_id: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct ShareParams {
    meme_id: String,
    /// Seconds until the link stops working (60 to a year; default 7 days).
    expires_in: Option<i64>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UpdateMemeParams {
    meme_id: String,
    /// Any of: title, folder_id (null = top level), tags (tag ids; replaces the set),
    /// ocr_text, notes, favorite, source_url.
    changes: Map<String, Value>,
}

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
pub struct CreateDocumentParams {
    /// Start from this meme: it becomes the locked bottom layer and sets the canvas size.
    #[serde(skip_serializing_if = "Option::is_none")]
    base_meme_id: Option<String>,
    /// Start from this template (see list_templates).
    #[serde(skip_serializing_if = "Option::is_none")]
    template_id: Option<String>,
    /// With template_id: slot name → text (text slots) or meme/asset id (image slots).
    #[serde(skip_serializing_if = "Option::is_none")]
    fill: Option<Map<String, Value>>,
    /// Empty canvas size (default 1080×1080).
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
    /// Empty canvas color (CSS color; default white).
    #[serde(skip_serializing_if = "Option::is_none")]
    background: Option<String>,
    /// Layers to add on top (same objects as add_layer).
    #[serde(skip_serializing_if = "Option::is_none")]
    layers: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct DocumentParams {
    document_id: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct AddLayerParams {
    document_id: String,
    /// The layer, e.g. {"type": "text", "text": "…"}, {"type": "image", "source": {"meme":
    /// "m_…"}}, {"type": "shape", "shape": "rect|ellipse|line|arrow", "fill": "#fc0"},
    /// {"type": "svg", "markup": "<svg viewBox='0 0 100 100'>…</svg>"} or {"type": "drawing",
    /// "strokes": [{"points": [[x, y], …], "color": "#000", "width": 6}]}. Optional for all:
    /// transform {x, y, width, height, rotation}, name, opacity, visible, locked, slot.
    layer: Map<String, Value>,
    /// Position in the stack (0 = bottom). Default: on top.
    index: Option<usize>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct UpdateLayerParams {
    document_id: String,
    layer_id: String,
    /// A JSON merge patch: only the fields to change, e.g. {"text": "new"} or
    /// {"transform": {"y": 900}}. null resets a field to its default.
    changes: Map<String, Value>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct LayerParams {
    document_id: String,
    layer_id: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct MoveLayerParams {
    document_id: String,
    layer_id: String,
    /// New position (0 = bottom).
    index: usize,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct CanvasParams {
    document_id: String,
    /// Any of: background (CSS color or null), rotation (0/90/180/270), width, height, and
    /// extend {top, right, bottom, left} to grow (caption bar: {"top": 250}) or crop
    /// (negative) while layers keep their place on the picture.
    changes: Map<String, Value>,
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct RenderParams {
    document_id: String,
    /// Size multiplier 0.05–4. Default: the longer side becomes at most 1024 px.
    scale: Option<f32>,
}

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
pub struct SaveParams {
    #[serde(skip_serializing)]
    document_id: String,
    /// Title of a new meme (default: the document's).
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    /// Folder of a new meme (default: the base meme's).
    #[serde(skip_serializing_if = "Option::is_none")]
    folder_id: Option<String>,
    /// Make another meme even if this document was saved before (default: update that one).
    #[serde(skip_serializing_if = "Option::is_none")]
    as_new: Option<bool>,
}

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
pub struct SaveTemplateParams {
    #[serde(skip_serializing)]
    document_id: String,
    /// Name of the template (default: the document's title).
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// Replace this template's layers instead of making a new one.
    #[serde(skip_serializing_if = "Option::is_none")]
    template_id: Option<String>,
}

// ---------------------------------------------------------------------------------------
// Tools

type ToolResult = Result<CallToolResult, ErrorData>;

#[tool_router]
impl Memeity {
    pub fn new(api: Router) -> Self {
        Self {
            api,
            tool_router: Self::tool_router(),
        }
    }

    /// Calls the REST API as the MCP caller (same credentials).
    async fn call(
        &self,
        parts: &Parts,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> Result<Reply, ErrorData> {
        let mut req = Request::builder().method(method).uri(format!("/api/v1{uri}"));
        for h in [header::AUTHORIZATION, header::COOKIE] {
            if let Some(v) = parts.headers.get(&h) {
                req = req.header(h, v);
            }
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .map_err(internal)?;
        let res = self.api.clone().oneshot(req).await.map_err(internal)?;
        let status = res.status();
        let content_type = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .map_err(internal)?
            .to_vec();
        Ok(Reply {
            status,
            content_type,
            bytes,
        })
    }

    async fn json(&self, parts: &Parts, method: Method, uri: &str, body: Option<Value>) -> ToolResult {
        Ok(self.call(parts, method, uri, body).await?.into_result())
    }

    #[tool(
        description = "Search the library. Returns memes (id, title, folder, tags, ocr_text, …) and next_cursor.",
        annotations(read_only_hint = true)
    )]
    async fn search_memes(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<SearchParams>,
    ) -> ToolResult {
        let q = query(&[
            ("q", p.query),
            ("folder", p.folder_id),
            ("tag", p.tag_id),
            ("favorite", p.favorite.map(|f| f.to_string())),
            ("sort", p.sort),
            ("limit", Some(p.limit.unwrap_or(20).to_string())),
            ("cursor", p.cursor),
        ]);
        self.json(&parts, Method::GET, &format!("/memes{q}"), None).await
    }

    #[tool(
        description = "A meme's details (title, tags, OCR text, notes, size, …) and a preview image.",
        annotations(read_only_hint = true)
    )]
    async fn get_meme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<MemeParams>,
    ) -> ToolResult {
        let m = ids!(p.meme_id);
        let meta = self
            .call(&parts, Method::GET, &format!("/memes/{m}"), None)
            .await?;
        if !meta.status.is_success() || p.image == Some(false) {
            return Ok(meta.into_result());
        }
        let thumb = self
            .call(&parts, Method::GET, &format!("/memes/{m}/thumb?w=640"), None)
            .await?;
        let mut content = vec![ContentBlock::text(
            String::from_utf8_lossy(&meta.bytes).into_owned(),
        )];
        if thumb.status.is_success() {
            content.push(thumb.image());
        }
        Ok(CallToolResult::success(content))
    }

    #[tool(
        description = "Change a meme's title (renames the file), folder, tags, OCR text, notes, favorite or source URL."
    )]
    async fn update_meme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<UpdateMemeParams>,
    ) -> ToolResult {
        let m = ids!(p.meme_id);
        self.json(
            &parts,
            Method::PATCH,
            &format!("/memes/{m}"),
            Some(Value::Object(p.changes)),
        )
        .await
    }

    #[tool(
        description = "Save every picture in a post on X, Reddit, Bluesky or Imgur into the library, named after the post. Returns one result per picture (created, duplicate or rejected, with the meme)."
    )]
    async fn import_from_link(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<LinkParams>,
    ) -> ToolResult {
        let body = serde_json::to_value(&p).map_err(internal)?;
        self.json(&parts, Method::POST, "/memes/import", Some(body)).await
    }

    #[tool(
        description = "Make a public link to a meme's image that anyone can open until it expires (default 7 days). Returns the link (url)."
    )]
    async fn share_meme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<ShareParams>,
    ) -> ToolResult {
        let m = ids!(p.meme_id);
        let body = serde_json::json!({ "expires_in": p.expires_in });
        self.json(&parts, Method::POST, &format!("/memes/{m}/share"), Some(body))
            .await
    }

    #[tool(
        description = "All folders (id, name, parent_id, …).",
        annotations(read_only_hint = true)
    )]
    async fn list_folders(&self, Extension(parts): Extension<Parts>) -> ToolResult {
        self.json(&parts, Method::GET, "/folders", None).await
    }

    #[tool(
        description = "All tags (id, name, color, meme_count).",
        annotations(read_only_hint = true)
    )]
    async fn list_tags(&self, Extension(parts): Extension<Parts>) -> ToolResult {
        self.json(&parts, Method::GET, "/tags", None).await
    }

    #[tool(
        description = "Templates with their slots (name, type text|image, default text). Use with create_document(template_id, fill).",
        annotations(read_only_hint = true)
    )]
    async fn list_templates(&self, Extension(parts): Extension<Parts>) -> ToolResult {
        self.json(&parts, Method::GET, "/templates", None).await
    }

    #[tool(
        description = "Start editing: a document from a meme (base_meme_id), from a template (template_id + fill), or an empty canvas. Originals are never changed. Returns the document (id, canvas, layers)."
    )]
    async fn create_document(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<CreateDocumentParams>,
    ) -> ToolResult {
        let body = serde_json::to_value(&p).map_err(internal)?;
        self.json(&parts, Method::POST, "/documents", Some(body)).await
    }

    #[tool(
        description = "A document's canvas and layers (bottom to top).",
        annotations(read_only_hint = true)
    )]
    async fn get_document(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<DocumentParams>,
    ) -> ToolResult {
        let d = ids!(p.document_id);
        self.json(&parts, Method::GET, &format!("/documents/{d}"), None)
            .await
    }

    #[tool(
        description = "Add a layer (text, image, shape, drawing or svg). Omitted fields get defaults: text spans the canvas near the top, an image fits the canvas. Returns the new layer and the document."
    )]
    async fn add_layer(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<AddLayerParams>,
    ) -> ToolResult {
        let d = ids!(p.document_id);
        let q = query(&[("index", p.index.map(|i| i.to_string()))]);
        self.json(
            &parts,
            Method::POST,
            &format!("/documents/{d}/layers{q}"),
            Some(Value::Object(p.layer)),
        )
        .await
    }

    #[tool(
        description = "Change a layer with a JSON merge patch (only the fields to change). Returns the document."
    )]
    async fn update_layer(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<UpdateLayerParams>,
    ) -> ToolResult {
        let (d, l) = ids!(p.document_id, p.layer_id);
        self.json(
            &parts,
            Method::PATCH,
            &format!("/documents/{d}/layers/{l}"),
            Some(Value::Object(p.changes)),
        )
        .await
    }

    #[tool(description = "Remove a layer. Returns the document.")]
    async fn delete_layer(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<LayerParams>,
    ) -> ToolResult {
        let (d, l) = ids!(p.document_id, p.layer_id);
        self.json(
            &parts,
            Method::DELETE,
            &format!("/documents/{d}/layers/{l}"),
            None,
        )
        .await
    }

    #[tool(description = "Move a layer up or down the stack. Returns the document.")]
    async fn move_layer(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<MoveLayerParams>,
    ) -> ToolResult {
        let (d, l) = ids!(p.document_id, p.layer_id);
        self.json(
            &parts,
            Method::POST,
            &format!("/documents/{d}/layers/{l}/move"),
            Some(serde_json::json!({ "index": p.index })),
        )
        .await
    }

    #[tool(
        description = "Crop, extend (e.g. add a caption bar), resize, rotate or recolor the canvas. Returns the document."
    )]
    async fn update_canvas(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<CanvasParams>,
    ) -> ToolResult {
        let d = ids!(p.document_id);
        self.json(
            &parts,
            Method::PATCH,
            &format!("/documents/{d}/canvas"),
            Some(Value::Object(p.changes)),
        )
        .await
    }

    #[tool(description = "Undo the document's last change. Returns the document.")]
    async fn undo(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<DocumentParams>,
    ) -> ToolResult {
        let d = ids!(p.document_id);
        self.json(&parts, Method::POST, &format!("/documents/{d}/undo"), None)
            .await
    }

    #[tool(description = "Redo the last undone change. Returns the document.")]
    async fn redo(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<DocumentParams>,
    ) -> ToolResult {
        let d = ids!(p.document_id);
        self.json(&parts, Method::POST, &format!("/documents/{d}/redo"), None)
            .await
    }

    #[tool(
        description = "Render the document to a PNG image to look at it. Nothing is saved.",
        annotations(read_only_hint = true)
    )]
    async fn render_document(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<RenderParams>,
    ) -> ToolResult {
        let d = ids!(p.document_id);
        let scale = match p.scale {
            Some(s) => s,
            None => {
                let doc = self
                    .call(&parts, Method::GET, &format!("/documents/{d}"), None)
                    .await?;
                if !doc.status.is_success() {
                    return Ok(doc.error());
                }
                let v = doc.json();
                let (w, h) = (
                    v["canvas"]["width"].as_f64().unwrap_or(1.0),
                    v["canvas"]["height"].as_f64().unwrap_or(1.0),
                );
                (1024.0 / w.max(h)).clamp(0.05, 1.0) as f32
            }
        };
        let img = self
            .call(
                &parts,
                Method::GET,
                &format!("/documents/{d}/render?format=png&scale={scale}"),
                None,
            )
            .await?;
        if !img.status.is_success() {
            return Ok(img.error());
        }
        Ok(CallToolResult::success(vec![img.image()]))
    }

    #[tool(
        description = "Save the document into the library as a meme (the first save creates one; later saves update it unless as_new). Fails while an image slot is empty. Returns the meme."
    )]
    async fn save_document(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<SaveParams>,
    ) -> ToolResult {
        let d = ids!(p.document_id);
        let body = serde_json::to_value(&p).map_err(internal)?;
        self.json(&parts, Method::POST, &format!("/documents/{d}/save"), Some(body))
            .await
    }

    #[tool(
        description = "Store the document as a template: layers with a `slot` name (set with update_layer) become the places to fill. Returns the template."
    )]
    async fn save_as_template(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(p): Parameters<SaveTemplateParams>,
    ) -> ToolResult {
        let d = ids!(p.document_id);
        let body = serde_json::to_value(&p).map_err(internal)?;
        self.json(
            &parts,
            Method::POST,
            &format!("/documents/{d}/save-as-template"),
            Some(body),
        )
        .await
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Memeity {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("memeity", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}
