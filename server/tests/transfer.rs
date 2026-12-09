//! M6: export the whole library as a zip, and import it into another instance.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use common::*;
use serde_json::{Value, json};
use std::io::Read;

fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

async fn req(i: &Instance, method: Method, uri: &str, body: Option<Value>) -> Value {
    let r = call(&i.app, method, uri, Some(("authorization", &basic())), body).await;
    assert!(r.status.is_success(), "{uri}: {} {}", r.status, r.text);
    r.body
}

/// `POST /api/v1/import` with a zip.
async fn import(i: &Instance, zip: Vec<u8>) -> Res {
    let boundary = "XzipX";
    let mut body = format!(
        "--{boundary}\r\ncontent-disposition: form-data; name=\"file\"; filename=\"export.zip\"\r\ncontent-type: application/zip\r\n\r\n"
    )
    .into_bytes();
    body.extend(zip);
    body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
    let r = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/import")
        .header("authorization", basic())
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .unwrap();
    send(&i.app, r).await
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[tokio::test]
async fn export_and_import_round_trip() {
    // A library with folders, tags, read text, notes, an edited meme, a template and a sticker.
    let a = instance(Some(PASSWORD)).await;
    let nested = req(
        &a,
        Method::POST,
        "/api/v1/folders",
        Some(json!({ "name": "reactions" })),
    )
    .await;
    let nested = req(
        &a,
        Method::POST,
        "/api/v1/folders",
        Some(json!({ "name": "cats", "parent_id": nested["id"] })),
    )
    .await;
    let up = upload(
        &a.app,
        &basic(),
        &[("grumpy.png", png(40, 30, [200, 0, 0]))],
        nested["id"].as_str(),
    )
    .await;
    let grumpy = up.body[0]["meme"]["id"].as_str().unwrap().to_string();
    let up = upload(
        &a.app,
        &basic(),
        &[
            ("top level.png", png(50, 50, [0, 200, 0])),
            ("trashed.png", png(20, 20, [9, 9, 9])),
        ],
        None,
    )
    .await;
    let top = up.body[0]["meme"]["id"].as_str().unwrap().to_string();
    let trashed = up.body[1]["meme"]["id"].as_str().unwrap().to_string();
    a.state.jobs.run_queued().await.unwrap();
    let tag = req(
        &a,
        Method::POST,
        "/api/v1/tags",
        Some(json!({ "name": "cat", "color": "#386a20" })),
    )
    .await;
    req(
        &a,
        Method::PATCH,
        &format!("/api/v1/memes/{grumpy}"),
        Some(json!({ "tags": [tag["id"]], "notes": "classic", "favorite": true, "ocr_text": "NO" })),
    )
    .await;
    req(&a, Method::POST, &format!("/api/v1/memes/{top}/copied"), None).await;
    req(&a, Method::DELETE, &format!("/api/v1/memes/{trashed}"), None).await;
    let doc = req(
        &a,
        Method::POST,
        "/api/v1/documents",
        Some(json!({ "base_meme_id": top })),
    )
    .await;
    let doc_id = doc["id"].as_str().unwrap().to_string();
    req(
        &a,
        Method::POST,
        &format!("/api/v1/documents/{doc_id}/layers"),
        Some(json!({ "type": "text", "text": "edited", "slot": "top" })),
    )
    .await;
    let edited = req(
        &a,
        Method::POST,
        &format!("/api/v1/documents/{doc_id}/save"),
        None,
    )
    .await;
    let edited = edited["meme"]["id"].as_str().unwrap().to_string();
    a.state.jobs.run_queued().await.unwrap();
    let tpl = req(
        &a,
        Method::POST,
        &format!("/api/v1/documents/{doc_id}/save-as-template"),
        Some(json!({ "name": "Captioned" })),
    )
    .await;
    assert!(tpl["layers"][0]["source"]["asset"].is_string());

    // Export.
    let r = call(
        &a.app,
        Method::GET,
        "/api/v1/export",
        Some(("authorization", &basic())),
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.headers[header::CONTENT_TYPE], "application/zip");
    assert!(
        r.headers[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .starts_with("attachment; filename=\"memeity-")
    );
    let zip_bytes = r.bytes;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes.clone())).unwrap();
    let mut names: Vec<String> = zip.file_names().map(String::from).collect();
    names.sort();
    assert!(names.contains(&"memeity.json".to_string()));
    assert!(
        names.contains(&"library/reactions/cats/grumpy.png".to_string()),
        "{names:?}"
    );
    assert!(names.contains(&"library/top level.png".to_string()), "{names:?}");
    assert!(
        !names.iter().any(|n| n.contains("trashed")),
        "the trash isn't exported"
    );
    assert_eq!(names.iter().filter(|n| n.starts_with("assets/")).count(), 1);
    let mut grumpy_bytes = Vec::new();
    zip.by_name("library/reactions/cats/grumpy.png")
        .unwrap()
        .read_to_end(&mut grumpy_bytes)
        .unwrap();
    assert_eq!(
        grumpy_bytes,
        png(40, 30, [200, 0, 0]),
        "images are exported byte for byte"
    );

    // Import into a fresh instance: everything arrives, and no image is read again.
    let b = instance(Some(PASSWORD)).await;
    let r = import(&b, zip_bytes.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(
        r.body,
        json!({ "memes_created": 3, "memes_existing": 0, "folders_created": 2, "tags_created": 1,
                "assets": 1, "templates": 1, "documents": 1, "errors": [] })
    );
    let jobs = req(&b, Method::GET, "/api/v1/jobs", None).await;
    assert_eq!(jobs["queued"], 0, "text isn't read again: {jobs}");
    assert!(b.library().join("reactions/cats/grumpy.png").exists());

    let found = req(&b, Method::GET, "/api/v1/memes?q=%23cat", None).await;
    assert_eq!(found["total"], 1);
    let g = &found["items"][0];
    assert_eq!(g["title"], "grumpy");
    assert_eq!(g["folder_path"], "reactions/cats");
    assert_eq!(g["notes"], "classic");
    assert_eq!(g["favorite"], true);
    assert_eq!(
        (g["ocr_text"].clone(), g["ocr_state"].clone()),
        (json!("NO"), json!("manual"))
    );
    let t = req(&b, Method::GET, "/api/v1/memes?q=top%20level", None).await;
    assert_eq!(t["items"][0]["times_copied"], 1);
    assert_eq!(t["items"][0]["ocr_state"], "done");
    let top_b = t["items"][0]["id"].as_str().unwrap().to_string();
    assert_ne!(top_b, top, "new ids on the new instance");

    // The document points at the new memes and still owns the edited meme.
    let docs = req(&b, Method::GET, "/api/v1/documents", None).await;
    let d = &docs["items"][0];
    assert_eq!(d["base_meme_id"], top_b.as_str());
    let made = d["meme_id"].as_str().expect("keeps its saved meme").to_string();
    let made_meme = req(&b, Method::GET, &format!("/api/v1/memes/{made}"), None).await;
    assert_eq!(made_meme["document_id"], d["id"]);
    assert_ne!(made, edited);
    let full = req(
        &b,
        Method::GET,
        &format!("/api/v1/documents/{}", d["id"].as_str().unwrap()),
        None,
    )
    .await;
    assert_eq!(full["layers"][0]["source"]["meme"], top_b.as_str());
    let r = call(
        &b.app,
        Method::GET,
        &format!("/api/v1/documents/{}/render", d["id"].as_str().unwrap()),
        Some(("authorization", &basic())),
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);

    // The template uses the imported asset and renders.
    let tpls = req(&b, Method::GET, "/api/v1/templates", None).await;
    assert_eq!(tpls[0]["name"], "Captioned");
    assert_eq!(tpls[0]["slots"][0]["name"], "top");
    let r = call(
        &b.app,
        Method::GET,
        &format!("/api/v1/templates/{}/thumb", tpls[0]["id"].as_str().unwrap()),
        Some(("authorization", &basic())),
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);

    // Importing again merges: the memes, folders and tags exist already.
    let r = import(&b, zip_bytes).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.body["memes_created"], 0);
    assert_eq!(r.body["memes_existing"], 3);
    assert_eq!(r.body["folders_created"], 0);
    assert_eq!(r.body["tags_created"], 0);
    assert_eq!(req(&b, Method::GET, "/api/v1/memes", None).await["total"], 3);

    // Scratch files are gone.
    for i in [&a, &b] {
        let left: Vec<_> = std::fs::read_dir(i.dir.path().join("data/.memeity"))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(".memeity-tmp-"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

#[tokio::test]
async fn bad_imports_are_refused() {
    let i = instance(Some(PASSWORD)).await;
    let r = import(&i, b"not a zip".to_vec()).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.body["detail"].as_str().unwrap().contains("isn't a zip"));

    let r = import(&i, zip_of(&[("hello.txt", b"hi")])).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(
        r.body["detail"]
            .as_str()
            .unwrap()
            .contains("isn't a memeity export")
    );

    let r = import(
        &i,
        zip_of(&[("memeity.json", br#"{"format": "something-else", "version": 1}"#)]),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);

    // Items that can't be read are reported; the rest is imported.
    let manifest = json!({
        "format": "memeity-export", "version": 1, "exported_at": 0,
        "folders": [], "tags": [], "assets": [], "templates": [], "documents": [],
        "memes": [
            { "id": "m_1", "file": "library/ok.png", "title": "ok", "folder_id": null, "tags": [], "ocr_text": "",
              "ocr_state": "pending", "notes": "", "source_url": null, "favorite": false, "times_copied": 0, "created_at": 5 },
            { "id": "m_2", "file": "library/missing.png", "title": "missing", "folder_id": null, "tags": [], "ocr_text": "",
              "ocr_state": "bogus", "notes": "", "source_url": null, "favorite": false, "times_copied": 0, "created_at": 5 },
            { "id": "m_3", "file": "../../etc/passwd", "title": "sneaky", "folder_id": null, "tags": [], "ocr_text": "",
              "ocr_state": "done", "notes": "", "source_url": null, "favorite": false, "times_copied": 0, "created_at": 5 }
        ]
    });
    let ok = png(10, 10, [1, 2, 3]);
    let r = import(
        &i,
        zip_of(&[
            ("memeity.json", manifest.to_string().as_bytes()),
            ("library/ok.png", &ok),
        ]),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.body["memes_created"], 1);
    assert_eq!(r.body["errors"].as_array().unwrap().len(), 2, "{}", r.text);
    let m = req(&i, Method::GET, "/api/v1/memes", None).await;
    assert_eq!(m["items"][0]["ocr_state"], "pending", "unknown text gets read");
    assert_eq!(m["items"][0]["created_at"], 5);
}
