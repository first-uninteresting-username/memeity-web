//! Health check and instance info.

use crate::AppState;
use crate::auth::Authed;
use crate::error::ApiResult;
use axum::Json;
use axum::extract::State;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct Health {
    #[schema(example = "ok")]
    pub status: &'static str,
}

/// Liveness and database check. Unauthenticated.
#[utoipa::path(get, path = "/health", tag = "system", security(()),
    responses((status = 200, body = Health), (status = 500, description = "Database unavailable")))]
pub async fn health(State(state): State<AppState>) -> ApiResult<Json<Health>> {
    sqlx::query("SELECT 1").execute(&state.db).await?;
    Ok(Json(Health { status: "ok" }))
}

#[derive(Serialize, ToSchema)]
pub struct Info {
    #[schema(example = "memeity")]
    pub name: &'static str,
    /// Server version.
    #[schema(example = "0.1.0")]
    pub version: &'static str,
    #[schema(example = "v1")]
    pub api_version: &'static str,
    /// `MEMEITY_PUBLIC_URL`, if set.
    #[schema(example = "https://memes.example.com")]
    pub public_url: Option<String>,
}

/// Instance info.
#[utoipa::path(get, path = "/info", tag = "system", responses((status = 200, body = Info)))]
pub async fn info(State(state): State<AppState>, _: Authed) -> Json<Info> {
    Json(Info {
        name: "memeity",
        version: env!("CARGO_PKG_VERSION"),
        api_version: "v1",
        public_url: state.config.public_url.clone(),
    })
}
