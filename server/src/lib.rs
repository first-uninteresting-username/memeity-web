//! memeity server: the HTTP API (spec generated from these handlers) plus the web SPA.

pub mod assets;
pub mod auth;
pub mod config;
mod cursor;
pub mod db;
pub mod documents;
pub mod editor;
pub mod error;
pub mod folders;
pub mod jobs;
pub mod library;
pub mod links;
pub mod mcp;
pub mod memes;
pub mod ocr;
mod patch;
pub mod search;
pub mod settings;
pub mod shares;
mod system;
pub mod tags;
pub mod templates;
pub mod transfer;

use axum::Router;
use axum::http::{HeaderValue, header};
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use config::Config;
use sqlx::SqlitePool;
use std::sync::Arc;
use tower_http::services::{ServeDir, ServeFile};
use utoipa::OpenApi;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub config: Arc<Config>,
    pub auth: Arc<auth::AuthState>,
    pub library: Arc<library::Library>,
    pub jobs: Arc<jobs::Jobs>,
    pub editor: Arc<editor::Editor>,
    /// Fetches posts and pictures for import from a link (tests swap in a fake).
    pub fetcher: Arc<dyn links::Fetcher>,
}

impl AppState {
    /// Opens the database and applies `MEMEITY_PASSWORD`. OCR uses PaddleOCR with the
    /// models in `MEMEITY_MODELS`.
    pub async fn new(config: Config) -> anyhow::Result<Self> {
        let loader = ocr::paddle(config.models_dir.clone(), config.ocr_threads);
        Self::with_ocr(config, loader).await
    }

    /// Like [`AppState::new`] with another OCR engine (tests use a fake one).
    pub async fn with_ocr(config: Config, ocr: ocr::Loader) -> anyhow::Result<Self> {
        let db = db::open(&config.data_dir).await?;
        let library = Arc::new(library::Library::open(&config.data_dir, db.clone()).await?);
        let jobs = Arc::new(jobs::Jobs::new(db.clone(), library.clone(), ocr));
        let fonts = Arc::new(editor::fonts::Fonts::load(&config.fonts_dir)?);
        let editor = Arc::new(editor::Editor::new(fonts, db.clone()));
        let state = Self {
            db,
            config: Arc::new(config),
            auth: Default::default(),
            library,
            jobs,
            editor,
            fetcher: Arc::new(links::Http::new()?),
        };
        auth::init_password(&state).await?;
        Ok(state)
    }

    /// Background work for a running server: rescan the library now, then on filesystem
    /// changes and periodically; run queued jobs (OCR); purge expired trash and old jobs
    /// hourly.
    pub async fn start_background(&self) {
        if let Err(e) = self.library.rescan().await {
            tracing::error!("initial rescan failed: {}", e.detail);
        }
        if let Err(e) = self.jobs.recover().await {
            tracing::error!("can't recover the job queue: {e}");
        }
        self.library.clone().watch();
        self.jobs.clone().start();
        settings::auto_purge(self.clone());
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "memeity",
        description = "Self-hosted meme library. Every capability of the web UI is available \
            here. Authenticate with a session cookie (`POST /api/v1/auth/login`), \
            `Authorization: Bearer <token>`, or HTTP Basic with the password \
            (`curl -u :password`). Errors are RFC 9457 problem details. Agents: a \
            task-oriented guide is at `/llms.txt`, and an MCP endpoint (Streamable HTTP, same \
            credentials) is at `/mcp`.",
        license(name = "AGPL-3.0-only", identifier = "AGPL-3.0-only"),
    ),
    // Schemas used only from query parameters aren't collected automatically.
    components(schemas(memes::FileFormat, memes::Sort, editor::render::Format)),
    modifiers(&Security),
    security(("bearer" = []), ("basic" = []), ("cookie" = [])),
    tags(
        (name = "memes", description = "Upload, find, edit and copy memes"),
        (name = "folders", description = "Folders (directories in the library)"),
        (name = "tags", description = "Tags"),
        (name = "trash", description = "Deleted memes"),
        (name = "sharing", description = "Public, expiring links to a meme's image"),
        (name = "jobs", description = "Background work: OCR"),
        (name = "editor", description = "Layered documents: edit, render, save as memes"),
        (name = "templates", description = "Layered documents with slots to fill, for starting new memes"),
        (name = "settings", description = "Instance settings"),
        (name = "transfer", description = "Export the whole library as a zip, and import one"),
        (name = "auth", description = "Password, sessions and API tokens"),
        (name = "system", description = "Health and instance info"),
    ),
)]
struct ApiDoc;

struct Security;

impl utoipa::Modify for Security {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let c = openapi.components.get_or_insert_with(Default::default);
        c.add_security_scheme(
            "bearer",
            SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
        );
        c.add_security_scheme(
            "basic",
            SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Basic).build()),
        );
        c.add_security_scheme(
            "cookie",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(auth::SESSION_COOKIE))),
        );
    }
}

fn api() -> OpenApiRouter<AppState> {
    let v1 = OpenApiRouter::new()
        .routes(routes!(system::info))
        .routes(routes!(auth::session))
        .routes(routes!(auth::setup))
        .routes(routes!(auth::login))
        .routes(routes!(auth::logout))
        .routes(routes!(auth::list_tokens, auth::create_token))
        .routes(routes!(auth::delete_token))
        .routes(routes!(memes::list))
        .routes(routes!(memes::get, memes::update, memes::delete))
        .routes(routes!(memes::copied))
        .routes(routes!(memes::file))
        .routes(routes!(memes::thumb))
        .routes(routes!(memes::bulk))
        .routes(routes!(links::import))
        .routes(routes!(shares::create))
        .routes(routes!(shares::list))
        .routes(routes!(shares::revoke))
        .routes(routes!(memes::rescan))
        .routes(routes!(jobs::rerun))
        .routes(routes!(jobs::list))
        .routes(routes!(jobs::get))
        .routes(routes!(documents::list, documents::create))
        .routes(routes!(
            documents::get,
            documents::replace,
            documents::update,
            documents::delete
        ))
        .routes(routes!(documents::add_layer))
        .routes(routes!(documents::update_layer, documents::delete_layer))
        .routes(routes!(documents::move_layer))
        .routes(routes!(documents::update_canvas))
        .routes(routes!(documents::undo))
        .routes(routes!(documents::redo))
        .routes(routes!(documents::revisions))
        .routes(routes!(documents::svg))
        .routes(routes!(documents::render_document))
        .routes(routes!(documents::render_stateless))
        .routes(routes!(documents::save))
        .routes(routes!(templates::save_as_template))
        .routes(routes!(templates::list, templates::create))
        .routes(routes!(templates::get, templates::update, templates::delete))
        .routes(routes!(templates::thumb))
        .routes(routes!(documents::font))
        .routes(routes!(assets::list))
        .routes(routes!(assets::file))
        .routes(routes!(assets::delete))
        .routes(routes!(folders::list, folders::create))
        .routes(routes!(folders::update, folders::delete))
        .routes(routes!(tags::list, tags::create))
        .routes(routes!(tags::update, tags::delete))
        .routes(routes!(settings::trash_list, settings::empty))
        .routes(routes!(settings::restore))
        .routes(routes!(settings::purge))
        .routes(routes!(settings::get, settings::update))
        .routes(routes!(transfer::export));
    // Uploads get a bigger body limit than the 2 MB default for JSON.
    let uploads = OpenApiRouter::new()
        .routes(routes!(memes::upload))
        .routes(routes!(assets::upload))
        .layer(axum::extract::DefaultBodyLimit::max(200 * 1024 * 1024));
    // An export can be much larger than an upload; it's streamed to disk, not memory.
    let imports = OpenApiRouter::new()
        .routes(routes!(transfer::import))
        .layer(transfer::body_limit());
    let v1 = v1.merge(uploads).merge(imports);
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .nest("/api/v1", v1)
        .routes(routes!(system::health))
        .routes(routes!(shares::public))
}

/// The OpenAPI document, as committed in `docs/openapi.json`.
pub fn openapi() -> utoipa::openapi::OpenApi {
    api().split_for_parts().1
}

pub fn openapi_json() -> String {
    openapi().to_pretty_json().expect("spec serializes") + "\n"
}

/// The agent guide, served as `/llms.txt`.
const AGENTS_GUIDE: &str = include_str!("../../docs/agents.md");

/// Pinned Scalar release for the interactive docs (loaded by the visitor's browser).
const SCALAR: &str = "https://cdn.jsdelivr.net/npm/@scalar/api-reference@1.82.1";

pub fn app(state: AppState) -> Router {
    let (api, _) = api().split_for_parts();
    // MCP tools call the REST router in-process; /mcp requires the same credentials.
    let mcp = Router::new()
        .route_service("/mcp", mcp::service(api.clone().with_state(state.clone())))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            mcp::require_auth,
        ));
    let api = api.merge(mcp);
    let spec: Arc<str> = openapi_json().into();
    let web = &state.config.web_dir;
    let spa = ServeDir::new(web).fallback(ServeFile::new(web.join("200.html")));
    api.route(
        "/api/openapi.json",
        get(move || async move { ([(header::CONTENT_TYPE, HeaderValue::from_static("application/json"))], spec.to_string()) }),
    )
    // Sharing to the installed app is handled by its service worker; this only answers when
    // the worker isn't running yet.
    .route("/share-target", axum::routing::post(|| async {
        axum::response::Redirect::to("/?shared=error%3AOpen%20memeity%20once%2C%20then%20share%20again.")
    }))
    .route("/llms.txt", get(|| async { ([(header::CONTENT_TYPE, "text/markdown; charset=utf-8")], AGENTS_GUIDE) }))
    .route("/api/docs", get(|| async { Html(format!(
        r#"<!doctype html><html><head><title>memeity API</title><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"></head><body><script id="api-reference" data-url="/api/openapi.json"></script><script src="{SCALAR}"></script></body></html>"#
    )) }))
    .route("/api/{*rest}", get(not_found).post(not_found).put(not_found).patch(not_found).delete(not_found))
    .fallback_service(spa)
    .layer(tower_http::trace::TraceLayer::new_for_http())
    .with_state(state)
}

async fn not_found() -> impl IntoResponse {
    error::ApiError::not_found("No such endpoint. See /api/docs.")
}
