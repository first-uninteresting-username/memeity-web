//! Test helpers: a fresh instance in a temp dir, and request shortcuts.
#![allow(dead_code)]

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use memeity_server::{AppState, app, config::Config, ocr};
use serde_json::Value;
use std::path::PathBuf;
use tower::ServiceExt;

pub const PASSWORD: &str = "correct horse battery";

pub struct Instance {
    pub app: Router,
    pub state: AppState,
    pub dir: tempfile::TempDir,
}

impl Instance {
    pub fn library(&self) -> PathBuf {
        self.dir.path().join("data/library")
    }
}

/// A stand-in OCR engine: "fake text WxH" for an image of that size; fails for images 13
/// pixels wide.
pub struct FakeOcr;

impl ocr::Engine for FakeOcr {
    fn recognize(&mut self, image: image::RgbImage) -> anyhow::Result<String> {
        anyhow::ensure!(image.width() != 13, "fake OCR failure");
        Ok(format!("fake text {}x{}", image.width(), image.height()))
    }
}

pub fn fake_ocr() -> ocr::Loader {
    std::sync::Arc::new(|| Ok(Box::new(FakeOcr) as Box<dyn ocr::Engine>))
}

/// A fresh instance with the fake OCR engine.
pub async fn instance(password: Option<&str>) -> Instance {
    instance_with_ocr(password, fake_ocr()).await
}

pub async fn instance_with_ocr(password: Option<&str>, ocr: ocr::Loader) -> Instance {
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter("memeity_server=debug")
        .try_init();
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("web")).unwrap();
    std::fs::write(dir.path().join("web/200.html"), "<!doctype html>spa").unwrap();
    let config = Config {
        data_dir: dir.path().join("data"),
        web_dir: dir.path().join("web"),
        password: password.map(Into::into),
        public_url: None,
        port: 0,
        models_dir: dir.path().join("models"),
        fonts_dir: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/fonts"),
        ocr_threads: 1,
    };
    let state = AppState::with_ocr(config, ocr).await.unwrap();
    Instance {
        app: app(state.clone()),
        state,
        dir,
    }
}

pub struct Res {
    pub status: StatusCode,
    pub headers: axum::http::HeaderMap,
    pub body: Value,
    pub text: String,
    pub bytes: Vec<u8>,
}

pub async fn send(app: &Router, req: Request<Body>) -> Res {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    let text = String::from_utf8_lossy(&bytes).to_string();
    Res {
        status,
        headers,
        body: serde_json::from_str(&text).unwrap_or(Value::Null),
        text,
        bytes,
    }
}

pub async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    auth: Option<(&str, &str)>,
    body: Option<Value>,
) -> Res {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some((name, value)) = auth {
        req = req.header(name, value);
    }
    let req = match body {
        Some(b) => req
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(b.to_string())),
        None => req.body(Body::empty()),
    }
    .unwrap();
    send(app, req).await
}

/// Uploads files (name, bytes) as multipart, like the web UI.
pub async fn upload(app: &Router, auth: &str, files: &[(&str, Vec<u8>)], folder: Option<&str>) -> Res {
    let boundary = "XmemeityX";
    let mut body = Vec::new();
    if let Some(f) = folder {
        body.extend(
            format!("--{boundary}\r\ncontent-disposition: form-data; name=\"folder_id\"\r\n\r\n{f}\r\n")
                .as_bytes(),
        );
    }
    for (name, bytes) in files {
        body.extend(
            format!("--{boundary}\r\ncontent-disposition: form-data; name=\"file\"; filename=\"{name}\"\r\ncontent-type: application/octet-stream\r\n\r\n")
                .as_bytes(),
        );
        body.extend(bytes);
        body.extend(b"\r\n");
    }
    body.extend(format!("--{boundary}--\r\n").as_bytes());
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/memes")
        .header("authorization", auth)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .unwrap();
    send(app, req).await
}

pub fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

pub fn basic() -> String {
    use base64::Engine as _;
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!(":{PASSWORD}"))
    )
}
