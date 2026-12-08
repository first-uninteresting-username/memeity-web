//! memeity server: the HTTP API (spec generated from these handlers) plus the web SPA.

pub mod auth;
pub mod config;
pub mod db;
pub mod error;
mod system;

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
}

impl AppState {
    /// Opens the database and applies `MEMEITY_PASSWORD`.
    pub async fn new(config: Config) -> anyhow::Result<Self> {
        let db = db::open(&config.data_dir).await?;
        let state = Self {
            db,
            config: Arc::new(config),
            auth: Default::default(),
        };
        auth::init_password(&state).await?;
        Ok(state)
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "memeity",
        description = "Self-hosted meme library. Every capability of the web UI is available \
            here. Authenticate with a session cookie (`POST /api/v1/auth/login`), \
            `Authorization: Bearer <token>`, or HTTP Basic with the password \
            (`curl -u :password`). Errors are RFC 9457 problem details.",
        license(name = "AGPL-3.0-only", identifier = "AGPL-3.0-only"),
    ),
    modifiers(&Security),
    security(("bearer" = []), ("basic" = []), ("cookie" = [])),
    tags(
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
        .routes(routes!(auth::delete_token));
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .nest("/api/v1", v1)
        .routes(routes!(system::health))
}

/// The OpenAPI document, as committed in `docs/openapi.json`.
pub fn openapi() -> utoipa::openapi::OpenApi {
    api().split_for_parts().1
}

pub fn openapi_json() -> String {
    openapi().to_pretty_json().expect("spec serializes") + "\n"
}

/// Pinned Scalar release for the interactive docs (loaded by the visitor's browser).
const SCALAR: &str = "https://cdn.jsdelivr.net/npm/@scalar/api-reference@1.82.1";

pub fn app(state: AppState) -> Router {
    let (api, _) = api().split_for_parts();
    let spec: Arc<str> = openapi_json().into();
    let web = &state.config.web_dir;
    let spa = ServeDir::new(web).fallback(ServeFile::new(web.join("200.html")));
    api.route(
        "/api/openapi.json",
        get(move || async move { ([(header::CONTENT_TYPE, HeaderValue::from_static("application/json"))], spec.to_string()) }),
    )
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
