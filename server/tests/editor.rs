//! M4: documents, layers, history, rendering and saving; M5: templates. Render snapshots live in
//! `tests/snapshots/`; regenerate them with `UPDATE_SNAPSHOTS=1 cargo test --test editor`.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use common::*;
use serde_json::{Value, json};

struct T {
    i: Instance,
    auth: String,
}

impl T {
    async fn new() -> Self {
        Self {
            i: instance(Some(PASSWORD)).await,
            auth: basic(),
        }
    }

    async fn call(&self, method: Method, uri: &str, body: Option<Value>) -> Res {
        call(
            &self.i.app,
            method,
            uri,
            Some(("authorization", &self.auth)),
            body,
        )
        .await
    }

    async fn ok(&self, method: Method, uri: &str, body: Option<Value>) -> Value {
        let r = self.call(method, uri, body).await;
        assert!(r.status.is_success(), "{uri}: {} {}", r.status, r.text);
        r.body
    }

    /// An image meme with a gradient, so renders show where it is.
    async fn meme(&self, name: &str, w: u32, h: u32) -> String {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 160])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        let r = upload(&self.i.app, &self.auth, &[(name, out.into_inner())], None).await;
        r.body[0]["meme"]["id"].as_str().unwrap().to_string()
    }

    async fn render(&self, content: Value) -> Vec<u8> {
        let r = self.call(Method::POST, "/api/v1/render", Some(content)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        assert_eq!(r.headers[header::CONTENT_TYPE], "image/png");
        r.bytes
    }
}

/// Compares a render with `tests/snapshots/<name>.png`. Anti-aliasing may differ slightly
/// between CPUs, so up to 0.5% of pixels may differ by more than 32/255.
fn snapshot(name: &str, png: &[u8]) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/snapshots/{name}.png"));
    if std::env::var("UPDATE_SNAPSHOTS").is_ok() || !path.exists() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, png).unwrap();
        if std::env::var("UPDATE_SNAPSHOTS").is_err() {
            panic!("snapshot {name} was missing; wrote it. Check it and commit it.");
        }
        return;
    }
    let got = image::load_from_memory(png).unwrap().into_rgba8();
    let want = image::open(&path).unwrap().into_rgba8();
    assert_eq!(got.dimensions(), want.dimensions(), "{name}: size");
    let differ = got
        .pixels()
        .zip(want.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0.iter()).any(|(x, y)| x.abs_diff(*y) > 32))
        .count();
    let share = differ as f64 / (got.width() * got.height()) as f64;
    assert!(
        share <= 0.005,
        "{name}: {:.2}% of pixels differ from the snapshot",
        share * 100.0
    );
}

fn canvas() -> Value {
    json!({ "width": 320, "height": 200, "background": "#ffffff" })
}

#[tokio::test]
async fn every_layer_type_renders() {
    let t = T::new().await;
    let meme = t.meme("base.png", 64, 40).await;
    let cases = [
        (
            "image",
            json!({ "type": "image", "source": { "meme": meme }, "transform": { "x": 20, "y": 20, "width": 280, "height": 160, "rotation": 0 } }),
        ),
        (
            "text",
            json!({ "type": "text", "text": "When it renders on the server 🎉", "size": 40 }),
        ),
        (
            "shapes",
            json!({ "type": "shape", "shape": "rect", "fill": "#facc15", "corner_radius": 12, "transform": { "x": 30, "y": 40, "width": 120, "height": 80, "rotation": 15 } }),
        ),
        (
            "ellipse",
            json!({ "type": "shape", "shape": "ellipse", "fill": "#38bdf8", "stroke": null }),
        ),
        (
            "arrow",
            json!({ "type": "shape", "shape": "arrow", "stroke": "#e11d48", "stroke_width": 10, "transform": { "x": 40, "y": 70, "width": 240, "height": 60, "rotation": -20 } }),
        ),
        (
            "drawing",
            json!({ "type": "drawing", "strokes": [
            { "points": [[20, 100], [100, 40], [180, 160], [300, 60]], "color": "#2563eb", "width": 12 }
        ], "erase": [{ "points": [[150, 0], [150, 200]], "width": 40 }] }),
        ),
        (
            "svg",
            json!({ "type": "svg", "markup": "<svg viewBox='0 0 100 100'><defs><linearGradient id='g'><stop offset='0' stop-color='#22c55e'/><stop offset='1' stop-color='#0ea5e9'/></linearGradient></defs><circle cx='50' cy='50' r='45' fill='url(#g)'/></svg>",
            "transform": { "x": 110, "y": 50, "width": 100, "height": 100, "rotation": 0 } }),
        ),
    ];
    for (name, layer) in cases {
        let png = t.render(json!({ "canvas": canvas(), "layers": [layer] })).await;
        snapshot(name, &png);
    }

    // Opacity, hidden layers, canvas rotation and scale.
    let png = t
        .render(json!({
            "canvas": { "width": 200, "height": 100, "background": "#000000", "rotation": 90 },
            "layers": [
                { "type": "shape", "shape": "rect", "fill": "#ffffff", "stroke": null, "opacity": 0.5,
                  "transform": { "x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0 } },
                { "type": "shape", "shape": "rect", "fill": "#ff0000", "visible": false }
            ],
            "scale": 0.5
        }))
        .await;
    let img = image::load_from_memory(&png).unwrap().into_rgba8();
    assert_eq!(img.dimensions(), (50, 100), "rotated 90° and scaled by half");
    assert_eq!(
        img.get_pixel(25, 25).0,
        [128, 128, 128, 255],
        "half-transparent white on black, top after rotation"
    );
    assert_eq!(img.get_pixel(25, 75).0, [0, 0, 0, 255], "hidden layer not drawn");

    // Formats.
    for (format, mime) in [("webp", "image/webp"), ("jpeg", "image/jpeg")] {
        let r = t
            .call(
                Method::POST,
                "/api/v1/render",
                Some(json!({ "canvas": canvas(), "format": format })),
            )
            .await;
        assert_eq!(r.headers[header::CONTENT_TYPE], mime);
        assert!(image::load_from_memory(&r.bytes).is_ok());
    }
}

#[tokio::test]
async fn documents_from_memes_and_layer_editing() {
    let t = T::new().await;
    let meme = t.meme("drake.png", 300, 200).await;
    let r = t
        .call(
            Method::POST,
            "/api/v1/documents",
            Some(json!({ "base_meme_id": meme })),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(r.headers[header::ETAG], "\"1\"");
    let doc = r.body;
    let id = doc["id"].as_str().unwrap().to_string();
    assert_eq!(doc["canvas"]["width"], 300);
    assert_eq!(doc["title"], "drake");
    assert_eq!(doc["layers"][0]["source"]["meme"], meme.as_str());
    assert_eq!(doc["layers"][0]["locked"], true);
    assert_eq!(doc["can_undo"], false);

    // A caption with defaults: spans the canvas, height from its lines.
    let r = t
        .call(Method::POST, &format!("/api/v1/documents/{id}/layers"), Some(json!({ "type": "text", "text": "top text that is long enough to wrap onto lines", "size": 30 })))
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let text = r.body["layer"].clone();
    let tid = text["id"].as_str().unwrap().to_string();
    assert_eq!(text["transform"]["width"], 270.0);
    let h1 = text["transform"]["height"].as_f64().unwrap();
    assert!(h1 > 60.0, "wrapped onto several lines: {h1}");
    assert_eq!(r.body["document"]["revision"], 2);

    // Merge patch: shorter text → shorter box.
    let doc = t
        .ok(
            Method::PATCH,
            &format!("/api/v1/documents/{id}/layers/{tid}"),
            Some(json!({ "text": "short" })),
        )
        .await;
    let h2 = doc["layers"][1]["transform"]["height"].as_f64().unwrap();
    assert!(h2 < h1, "{h2} < {h1}");
    assert_eq!(doc["layers"][1]["size"], 30.0, "other fields kept");
    let r = t
        .call(
            Method::PATCH,
            &format!("/api/v1/documents/{id}/layers/{tid}"),
            Some(json!({ "type": "shape" })),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // The SVG has every layer, fonts for the browser, and the meme's file URL.
    let svg = t
        .call(Method::GET, &format!("/api/v1/documents/{id}/svg"), None)
        .await;
    assert_eq!(svg.headers[header::CONTENT_TYPE], "image/svg+xml");
    assert!(svg.text.contains(&format!(r#"data-layer="{tid}""#)) && svg.text.contains("SHORT"));
    assert!(svg.text.contains(&format!("/api/v1/memes/{meme}/file")) && svg.text.contains("@font-face"));

    // Render at scale.
    let r = t
        .call(
            Method::GET,
            &format!("/api/v1/documents/{id}/render?format=webp&scale=0.5"),
            None,
        )
        .await;
    assert_eq!(r.headers[header::CONTENT_TYPE], "image/webp");
    let img = image::load_from_memory(&r.bytes).unwrap();
    assert_eq!((img.width(), img.height()), (150, 100));

    // Move, delete, raw SVG is cleaned on write.
    let doc = t
        .ok(
            Method::POST,
            &format!("/api/v1/documents/{id}/layers/{tid}/move"),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(doc["layers"][0]["id"], tid.as_str());
    let r = t
        .ok(
            Method::POST,
            &format!("/api/v1/documents/{id}/layers"),
            Some(json!({ "type": "svg", "markup": "<svg viewBox='0 0 10 10' onload='alert(1)'><script>alert(1)</script><rect width='5' height='5'/></svg>" })),
        )
        .await;
    let markup = r["layer"]["markup"].as_str().unwrap();
    assert!(
        markup.contains("<rect") && !markup.contains("script") && !markup.contains("onload"),
        "{markup}"
    );
    let r = t
        .call(
            Method::POST,
            &format!("/api/v1/documents/{id}/layers"),
            Some(json!({ "type": "svg", "markup": "<p>hi</p>" })),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let doc = t
        .ok(
            Method::DELETE,
            &format!("/api/v1/documents/{id}/layers/{tid}"),
            None,
        )
        .await;
    assert!(
        doc["layers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["id"] != tid.as_str())
    );

    // Image sources must exist.
    let r = t
        .call(
            Method::POST,
            &format!("/api/v1/documents/{id}/layers"),
            Some(json!({ "type": "image", "source": { "meme": "m_nope" } })),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // Listing and renaming.
    let list = t
        .ok(Method::GET, &format!("/api/v1/documents?meme_id={meme}"), None)
        .await;
    assert_eq!(list["items"][0]["id"], id.as_str());
    let doc = t
        .ok(
            Method::PATCH,
            &format!("/api/v1/documents/{id}"),
            Some(json!({ "title": "my edit" })),
        )
        .await;
    assert_eq!(doc["title"], "my edit");
}

#[tokio::test]
async fn undo_redo_and_stale_writes() {
    let t = T::new().await;
    let doc = t
        .ok(
            Method::POST,
            "/api/v1/documents",
            Some(json!({ "width": 400, "height": 300 })),
        )
        .await;
    let id = doc["id"].as_str().unwrap().to_string();
    let base = |p: &str| format!("/api/v1/documents/{id}{p}");

    // Every layer type survives undo and redo unchanged.
    let layers = [
        json!({ "type": "text", "text": "hello" }),
        json!({ "type": "shape", "shape": "arrow" }),
        json!({ "type": "drawing", "strokes": [{ "points": [[1, 1], [50, 60]] }] }),
        json!({ "type": "svg", "markup": "<svg viewBox='0 0 4 4'><rect width='4' height='4'/></svg>" }),
    ];
    for layer in layers {
        let added = t.ok(Method::POST, &base("/layers"), Some(layer)).await;
        let after = added["document"]["layers"].clone();
        let undone = t.ok(Method::POST, &base("/undo"), None).await;
        assert_eq!(
            undone["layers"].as_array().unwrap().len(),
            after.as_array().unwrap().len() - 1
        );
        assert_eq!(undone["can_redo"], true);
        let redone = t.ok(Method::POST, &base("/redo"), None).await;
        assert_eq!(redone["layers"], after);
        assert_eq!(redone["can_redo"], false);
    }

    let doc = t.ok(Method::GET, &base(""), None).await;
    let rev = doc["revision"].as_i64().unwrap();
    assert_eq!(rev, 5);

    // A write from an older revision is refused.
    let stale = Request::builder()
        .method(Method::PATCH)
        .uri(base("/canvas"))
        .header("authorization", &t.auth)
        .header(header::IF_MATCH, "\"3\"")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "background": "#000000" }).to_string()))
        .unwrap();
    let r = send(&t.i.app, stale).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
    assert!(r.body["detail"].as_str().unwrap().contains("revision 5"));
    let fresh = Request::builder()
        .method(Method::PATCH)
        .uri(base("/canvas"))
        .header("authorization", &t.auth)
        .header(header::IF_MATCH, "5")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "background": "#000000" }).to_string()))
        .unwrap();
    assert_eq!(send(&t.i.app, fresh).await.status, StatusCode::OK);

    // A change after an undo drops the redo branch.
    t.ok(Method::POST, &base("/undo"), None).await;
    t.ok(
        Method::PATCH,
        &base("/canvas"),
        Some(json!({ "background": "#ff0000" })),
    )
    .await;
    let r = t.call(Method::POST, &base("/redo"), None).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let revs = t.ok(Method::GET, &base("/revisions"), None).await;
    assert_eq!(revs["current"], 6);
    assert_eq!(revs["items"].as_array().unwrap().len(), 6);

    // Undo all the way back, then nothing more.
    for _ in 0..5 {
        t.ok(Method::POST, &base("/undo"), None).await;
    }
    let r = t.call(Method::POST, &base("/undo"), None).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let doc = t.ok(Method::GET, &base(""), None).await;
    assert_eq!(doc["layers"], json!([]));

    // Replacing everything at once is one revision.
    let doc = t
        .ok(Method::PUT, &base(""), Some(json!({ "canvas": { "width": 100, "height": 100 }, "layers": [{ "type": "text", "text": "x" }] })))
        .await;
    assert_eq!(doc["canvas"]["background"], Value::Null);
    assert_eq!(doc["layers"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn canvas_extend_crop_and_limits() {
    let t = T::new().await;
    let doc = t
        .ok(
            Method::POST,
            "/api/v1/documents",
            Some(json!({ "width": 400, "height": 300, "layers": [{ "type": "shape", "shape": "rect", "transform": { "x": 10, "y": 20, "width": 50, "height": 50, "rotation": 0 } }] })),
        )
        .await;
    let id = doc["id"].as_str().unwrap();
    let uri = format!("/api/v1/documents/{id}/canvas");
    // Caption bar on top: everything moves down.
    let doc = t
        .ok(Method::PATCH, &uri, Some(json!({ "extend": { "top": 100 } })))
        .await;
    assert_eq!(doc["canvas"]["height"], 400);
    assert_eq!(doc["layers"][0]["transform"]["y"], 120.0);
    // Crop the left 10 px.
    let doc = t
        .ok(Method::PATCH, &uri, Some(json!({ "extend": { "left": -10 } })))
        .await;
    assert_eq!(doc["canvas"]["width"], 390);
    assert_eq!(doc["layers"][0]["transform"]["x"], 0.0);
    for bad in [
        json!({ "extend": { "left": -1000 } }),
        json!({ "rotation": 45 }),
        json!({ "width": 0 }),
        json!({ "background": "red\" onload=\"x" }),
    ] {
        let r = t.call(Method::PATCH, &uri, Some(bad.clone())).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.text);
    }
}

#[tokio::test]
async fn saving_makes_and_updates_a_meme() {
    let t = T::new().await;
    let base = t.meme("cat.png", 120, 80).await;
    let original = t.ok(Method::GET, &format!("/api/v1/memes/{base}"), None).await;
    let doc = t
        .ok(
            Method::POST,
            "/api/v1/documents",
            Some(json!({ "base_meme_id": base })),
        )
        .await;
    let id = doc["id"].as_str().unwrap().to_string();
    t.ok(
        Method::POST,
        &format!("/api/v1/documents/{id}/layers"),
        Some(json!({ "type": "text", "text": "hi", "size": 30 })),
    )
    .await;

    let r = t
        .call(Method::POST, &format!("/api/v1/documents/{id}/save"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.body["created"], true);
    let saved = r.body["meme"].clone();
    let saved_id = saved["id"].as_str().unwrap().to_string();
    assert_eq!(saved["title"], "cat (edit)");
    assert_eq!(saved["mime"], "image/webp");
    assert_eq!(saved["document_id"], id.as_str());
    assert_eq!(saved["ocr_state"], "pending");
    assert!(t.i.library().join("cat (edit).webp").exists());

    // Saving again updates that meme in place; the original never changes.
    t.ok(
        Method::PATCH,
        &format!("/api/v1/documents/{id}/canvas"),
        Some(json!({ "extend": { "bottom": 40 } })),
    )
    .await;
    let again = t
        .ok(
            Method::POST,
            &format!("/api/v1/documents/{id}/save"),
            Some(json!({})),
        )
        .await;
    assert_eq!(again["created"], false);
    assert_eq!(again["meme"]["id"], saved_id.as_str());
    assert_eq!(again["meme"]["height"], 120);
    let now = t.ok(Method::GET, &format!("/api/v1/memes/{base}"), None).await;
    assert_eq!(now["updated_at"], original["updated_at"]);
    assert_eq!(now["size"], original["size"]);
    assert_eq!(now["document_id"], Value::Null);

    // Or as a new meme, in a folder.
    t.ok(
        Method::PATCH,
        &format!("/api/v1/documents/{id}/canvas"),
        Some(json!({ "background": "#123456" })),
    )
    .await;
    let folder = t
        .ok(Method::POST, "/api/v1/folders", Some(json!({ "name": "edits" })))
        .await;
    let copy = t
        .ok(
            Method::POST,
            &format!("/api/v1/documents/{id}/save"),
            Some(json!({ "as_new": true, "title": "cat v2", "folder_id": folder["id"] })),
        )
        .await;
    assert_eq!(copy["created"], true);
    assert_eq!(copy["meme"]["folder_path"], "edits");
    assert_eq!(
        copy["meme"]["document_id"],
        Value::Null,
        "the document still points at its first meme"
    );

    // Deleting the document keeps its memes.
    t.ok(Method::DELETE, &format!("/api/v1/documents/{id}"), None)
        .await;
    let m = t
        .ok(Method::GET, &format!("/api/v1/memes/{saved_id}"), None)
        .await;
    assert_eq!(m["document_id"], Value::Null);
}

#[tokio::test]
async fn assets_fonts_and_auth() {
    let t = T::new().await;
    let img = image::RgbaImage::from_pixel(10, 10, image::Rgba([255, 0, 0, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let boundary = "XassetX";
    let mut body = format!(
        "--{boundary}\r\ncontent-disposition: form-data; name=\"file\"; filename=\"dot.png\"\r\n\r\n"
    )
    .into_bytes();
    body.extend(png.into_inner());
    body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/assets")
        .header("authorization", &t.auth)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .unwrap();
    let r = send(&t.i.app, req).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let asset = r.body[0]["id"].as_str().unwrap().to_string();
    assert_eq!(r.body[0]["name"], "dot");

    // An asset as an image layer renders.
    let png = t
        .render(json!({
            "canvas": { "width": 20, "height": 20, "background": "#ffffff" },
            "layers": [{ "type": "image", "source": { "asset": asset }, "transform": { "x": 0, "y": 0, "width": 10, "height": 10, "rotation": 0 } }]
        }))
        .await;
    let img = image::load_from_memory(&png).unwrap().into_rgba8();
    assert_eq!(img.get_pixel(5, 5).0, [255, 0, 0, 255]);
    assert_eq!(img.get_pixel(15, 15).0, [255, 255, 255, 255]);
    assert_eq!(
        t.ok(Method::GET, "/api/v1/assets", None)
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        t.call(Method::GET, &format!("/api/v1/assets/{asset}/file"), None)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        t.call(Method::DELETE, &format!("/api/v1/assets/{asset}"), None)
            .await
            .status,
        StatusCode::NO_CONTENT
    );

    // Fonts for the preview.
    let r = t.call(Method::GET, "/api/v1/fonts/Anton-Regular.ttf", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.headers[header::CONTENT_TYPE], "font/ttf");
    assert_eq!(
        t.call(Method::GET, "/api/v1/fonts/..%2Fsecret", None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    let anon = call(&t.i.app, Method::GET, "/api/v1/documents", None, None).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn renders_cannot_read_local_files() {
    let t = T::new().await;
    std::fs::write(t.i.dir.path().join("secret.png"), b"not really").unwrap();
    let svg = format!(
        "<svg viewBox='0 0 10 10'><image width='10' height='10' href='{}'/></svg>",
        t.i.dir.path().join("secret.png").display()
    );
    let r = t
        .call(
            Method::POST,
            "/api/v1/render",
            Some(json!({ "canvas": canvas(), "layers": [{ "type": "svg", "markup": svg }] })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
}

// ---------------------------------------------------------------------------------------
// M5: templates

/// A template with a fixed picture from the library, an image slot and two text slots.
async fn template(t: &T, meme: &str) -> Value {
    let r = t
        .call(
            Method::POST,
            "/api/v1/templates",
            Some(json!({
                "name": "  Two panel ",
                "canvas": { "width": 400, "height": 300, "background": "#ffffff" },
                "layers": [
                    { "type": "image", "source": { "meme": meme },
                      "transform": { "x": 0, "y": 0, "width": 200, "height": 300, "rotation": 0 } },
                    { "type": "image", "slot": "image", "source": { "meme": meme },
                      "transform": { "x": 200, "y": 0, "width": 200, "height": 300, "rotation": 0 } },
                    { "type": "text", "slot": "top", "text": "TOP TEXT", "size": 30 },
                    { "type": "text", "slot": "bottom", "text": "BOTTOM", "size": 30,
                      "transform": { "x": 0, "y": 250, "width": 400, "height": 0, "rotation": 0 } }
                ]
            })),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    r.body
}

#[tokio::test]
async fn templates_store_slots_and_render_previews() {
    let t = T::new().await;
    let meme = t.meme("base.png", 64, 40).await;
    let tpl = template(&t, &meme).await;
    let id = tpl["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("tpl_"), "{id}");
    assert_eq!(tpl["name"], "Two panel");
    assert_eq!(
        (tpl["width"].clone(), tpl["height"].clone()),
        (json!(400), json!(300))
    );
    assert_eq!(tpl["thumb_url"], format!("/api/v1/templates/{id}/thumb"));
    let layers = tpl["layers"].as_array().unwrap();
    assert_eq!(
        tpl["slots"],
        json!([
            { "name": "image", "type": "image", "layer_id": layers[1]["id"], "text": null },
            { "name": "top", "type": "text", "layer_id": layers[2]["id"], "text": "TOP TEXT" },
            { "name": "bottom", "type": "text", "layer_id": layers[3]["id"], "text": "BOTTOM" },
        ])
    );
    // The library picture became an asset; the image slot is stored empty.
    let asset = layers[0]["source"]["asset"]
        .as_str()
        .expect("copied into an asset")
        .to_string();
    assert_eq!(layers[1]["source"], Value::Null);
    let assets = t.ok(Method::GET, "/api/v1/assets", None).await;
    assert_eq!(assets.as_array().unwrap().len(), 1);
    assert_eq!(assets[0]["name"], "base");

    // The empty slot renders as a placeholder.
    let png = t
        .render(json!({ "canvas": tpl["canvas"], "layers": tpl["layers"] }))
        .await;
    snapshot("template", &png);

    // The list leaves out the layers.
    let list = t.ok(Method::GET, "/api/v1/templates", None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], id.as_str());
    assert!(list[0].get("layers").is_none());

    // Thumbnails: WebP at the requested width, cached by ETag.
    let r = t
        .call(Method::GET, &format!("/api/v1/templates/{id}/thumb?w=150"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.headers[header::CONTENT_TYPE], "image/webp");
    let img = image::load_from_memory(&r.bytes).unwrap();
    assert_eq!((img.width(), img.height()), (160, 120));
    let etag = r.headers[header::ETAG].to_str().unwrap().to_string();
    let req = Request::builder()
        .uri(format!("/api/v1/templates/{id}/thumb?w=150"))
        .header("authorization", &t.auth)
        .header(header::IF_NONE_MATCH, &etag)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&t.i.app, req).await.status, StatusCode::NOT_MODIFIED);

    // Purging the meme doesn't break the template.
    t.ok(Method::DELETE, &format!("/api/v1/memes/{meme}"), None).await;
    t.ok(Method::DELETE, &format!("/api/v1/trash/{meme}"), None).await;
    let r = t
        .call(Method::GET, &format!("/api/v1/templates/{id}/thumb"), None)
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        t.call(Method::GET, &format!("/api/v1/assets/{asset}/file"), None)
            .await
            .status,
        StatusCode::OK
    );

    // An asset a template uses can't be deleted.
    let r = t
        .call(Method::DELETE, &format!("/api/v1/assets/{asset}"), None)
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert!(
        r.body["detail"].as_str().unwrap().contains("Two panel"),
        "{}",
        r.text
    );

    // Renaming; slot rules.
    let renamed = t
        .ok(
            Method::PATCH,
            &format!("/api/v1/templates/{id}"),
            Some(json!({ "name": "Renamed" })),
        )
        .await;
    assert_eq!(renamed["name"], "Renamed");
    assert_eq!(renamed["layers"], tpl["layers"]);
    for (layers, why) in [
        (
            json!([{ "type": "shape", "shape": "rect", "slot": "x" }]),
            "only image and text",
        ),
        (
            json!([{ "type": "text", "text": "a", "slot": "x" }, { "type": "text", "text": "b", "slot": "x" }]),
            "Two layers",
        ),
        (
            json!([{ "type": "text", "text": "a", "slot": "a b" }]),
            "slot names",
        ),
        (json!([{ "type": "image" }]), "needs a source"),
    ] {
        let r = t
            .call(
                Method::PATCH,
                &format!("/api/v1/templates/{id}"),
                Some(json!({ "layers": layers })),
            )
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{layers}");
        assert!(r.body["detail"].as_str().unwrap().contains(why), "{}", r.text);
    }
    let r = t
        .call(
            Method::PATCH,
            &format!("/api/v1/templates/{id}"),
            Some(json!({ "name": " " })),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // Deleting it frees the asset.
    let r = t
        .call(Method::DELETE, &format!("/api/v1/templates/{id}"), None)
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = t
        .call(Method::GET, &format!("/api/v1/templates/{id}"), None)
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = t
        .call(Method::DELETE, &format!("/api/v1/assets/{asset}"), None)
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn documents_from_templates() {
    let t = T::new().await;
    let meme = t.meme("wide.png", 64, 40).await;
    let tpl = template(&t, &meme).await;
    let tid = tpl["id"].as_str().unwrap().to_string();
    let asset = tpl["layers"][0]["source"]["asset"].as_str().unwrap().to_string();
    // 64×40 fitted into the 200×300 slot at x=200: 200×125, centered vertically.
    let fitted = json!({ "x": 200.0, "y": 87.5, "width": 200.0, "height": 125.0, "rotation": 0.0 });

    // Filled in one call.
    let r = t
        .call(
            Method::POST,
            "/api/v1/documents",
            Some(json!({ "template_id": tid, "fill": { "top": "hello", "image": meme } })),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let doc = r.body;
    assert_eq!(doc["title"], "Two panel");
    assert_eq!(doc["template_id"], tid.as_str());
    assert_eq!(doc["base_meme_id"], Value::Null);
    let layers = doc["layers"].as_array().unwrap();
    let ids: Vec<&Value> = layers.iter().map(|l| &l["id"]).collect();
    let tpl_ids: Vec<&Value> = tpl["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| &l["id"])
        .collect();
    assert_eq!(ids, tpl_ids, "layer ids are kept");
    assert_eq!(layers[1]["source"], json!({ "meme": meme }));
    assert_eq!(layers[1]["slot"], "image");
    assert_eq!(layers[1]["transform"], fitted);
    assert_eq!(
        (layers[2]["text"].clone(), layers[2]["name"].clone()),
        (json!("hello"), json!("hello"))
    );
    assert_eq!(
        layers[3]["text"], "BOTTOM",
        "slots left out keep the template's text"
    );
    let docs = t.ok(Method::GET, "/api/v1/documents", None).await;
    assert_eq!(docs["items"][0]["template_id"], tid.as_str());

    // An image slot also takes an asset id.
    let d = t
        .ok(
            Method::POST,
            "/api/v1/documents",
            Some(json!({ "template_id": tid, "fill": { "image": asset }, "title": "mine" })),
        )
        .await;
    assert_eq!(d["layers"][1]["source"], json!({ "asset": asset }));
    assert_eq!(d["title"], "mine");

    // Mistakes.
    for (body, status, why) in [
        (
            json!({ "template_id": tid, "fill": { "nope": "x" } }),
            400,
            "Its slots: image, top, bottom.",
        ),
        (
            json!({ "template_id": tid, "fill": { "top": { "meme": meme } } }),
            400,
            "is text",
        ),
        (
            json!({ "template_id": tid, "fill": { "image": "m_0000000000000000" } }),
            400,
            "No meme",
        ),
        (
            json!({ "template_id": tid, "base_meme_id": meme }),
            400,
            "leave out",
        ),
        (json!({ "fill": { "top": "x" } }), 400, "needs a template_id"),
        (
            json!({ "template_id": "tpl_0000000000000000" }),
            404,
            "No such template",
        ),
    ] {
        let r = t
            .call(Method::POST, "/api/v1/documents", Some(body.clone()))
            .await;
        assert_eq!(r.status.as_u16(), status, "{body}: {}", r.text);
        assert!(
            r.body["detail"].as_str().unwrap().contains(why),
            "{body}: {}",
            r.text
        );
    }

    // Unfilled: the image slot is empty, and saving says so.
    let doc = t
        .ok(
            Method::POST,
            "/api/v1/documents",
            Some(json!({ "template_id": tid })),
        )
        .await;
    let id = doc["id"].as_str().unwrap().to_string();
    let slot = doc["layers"][1]["id"].as_str().unwrap().to_string();
    assert_eq!(doc["layers"][1]["source"], Value::Null);
    let r = t
        .call(Method::POST, &format!("/api/v1/documents/{id}/save"), None)
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert!(
        r.body["detail"].as_str().unwrap().contains("image slot image"),
        "{}",
        r.text
    );

    // Picking a picture for the empty slot fits it into the slot's box; undo empties it again.
    let d = t
        .ok(
            Method::PATCH,
            &format!("/api/v1/documents/{id}/layers/{slot}"),
            Some(json!({ "source": { "meme": meme } })),
        )
        .await;
    assert_eq!(d["layers"][1]["transform"], fitted);
    let d = t
        .ok(Method::POST, &format!("/api/v1/documents/{id}/undo"), None)
        .await;
    assert_eq!(d["layers"][1]["source"], Value::Null);
    assert_eq!(d["layers"][1]["transform"]["width"], 200.0);
    assert_eq!(d["layers"][1]["transform"]["height"], 300.0);
    let d = t
        .ok(Method::POST, &format!("/api/v1/documents/{id}/redo"), None)
        .await;
    assert_eq!(d["layers"][1]["transform"], fitted);
    let saved = t
        .ok(Method::POST, &format!("/api/v1/documents/{id}/save"), None)
        .await;
    assert_eq!(saved["created"], true);
    assert_eq!(saved["meme"]["title"], "Two panel");

    // Save the document as a new template: the image slot is emptied again.
    let r = t
        .call(
            Method::POST,
            &format!("/api/v1/documents/{id}/save-as-template"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let copy = r.body;
    let copy_id = copy["id"].as_str().unwrap().to_string();
    assert_ne!(copy_id, tid);
    assert_eq!(copy["name"], "Two panel");
    assert_eq!(copy["slots"], tpl["slots"]);
    assert_eq!(copy["layers"][1]["source"], Value::Null);
    assert_eq!(copy["layers"][1]["transform"], fitted, "the box is kept as it is");
    let d = t.ok(Method::GET, &format!("/api/v1/documents/{id}"), None).await;
    assert_eq!(d["template_id"], copy_id.as_str());

    // …or over an existing one.
    let r = t
        .call(
            Method::POST,
            &format!("/api/v1/documents/{id}/save-as-template"),
            Some(json!({ "template_id": copy_id, "name": "v2" })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.body["id"], copy_id.as_str());
    assert_eq!(r.body["name"], "v2");
    assert_eq!(
        t.ok(Method::GET, "/api/v1/templates", None)
            .await
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let r = t
        .call(
            Method::POST,
            &format!("/api/v1/documents/{id}/save-as-template"),
            Some(json!({ "template_id": "tpl_0000000000000000" })),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Deleting a template keeps the documents started from it.
    t.ok(Method::DELETE, &format!("/api/v1/templates/{copy_id}"), None)
        .await;
    let d = t.ok(Method::GET, &format!("/api/v1/documents/{id}"), None).await;
    assert_eq!(d["template_id"], Value::Null);
    assert_eq!(d["layers"].as_array().unwrap().len(), 4);
}
