//! M2: upload, files, folders, tags, search, trash and rescans (disk and DB stay in sync).

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use common::*;
use serde_json::{Value, json};
use std::path::Path;

/// A small PNG whose pixels depend on `seed` (so hashes differ).
fn png(seed: u8) -> Vec<u8> {
    let img = image::RgbImage::from_fn(40, 30, |x, y| image::Rgb([seed, x as u8 * 6, y as u8 * 8]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn jpeg(seed: u8) -> Vec<u8> {
    let img = image::RgbImage::from_fn(64, 48, |x, _| image::Rgb([seed, x as u8 * 4, 100]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

struct Lib {
    i: Instance,
    auth: String,
}

impl Lib {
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

    async fn upload(&self, files: &[(&str, Vec<u8>)], folder: Option<&str>) -> Res {
        upload(&self.i.app, &self.auth, files, folder).await
    }

    /// Uploads one image and returns its id.
    async fn add(&self, name: &str, bytes: Vec<u8>, folder: Option<&str>) -> String {
        let r = self.upload(&[(name, bytes)], folder).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        assert_eq!(r.body[0]["status"], "created", "{}", r.text);
        r.body[0]["meme"]["id"].as_str().unwrap().to_string()
    }

    async fn meme(&self, id: &str) -> Value {
        self.call(Method::GET, &format!("/api/v1/memes/{id}"), None)
            .await
            .body
    }

    async fn search(&self, query: &str) -> Vec<String> {
        let r = self
            .call(Method::GET, &format!("/api/v1/memes?{query}"), None)
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        r.body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["title"].as_str().unwrap().to_string())
            .collect()
    }

    async fn folder(&self, name: &str, parent: Option<&str>) -> String {
        let r = self
            .call(
                Method::POST,
                "/api/v1/folders",
                Some(json!({ "name": name, "parent_id": parent })),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        r.body["id"].as_str().unwrap().to_string()
    }

    async fn tag(&self, name: &str) -> String {
        let r = self
            .call(Method::POST, "/api/v1/tags", Some(json!({ "name": name })))
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        r.body["id"].as_str().unwrap().to_string()
    }

    async fn rescan(&self) -> Value {
        let r = self.call(Method::POST, "/api/v1/library/rescan", None).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        r.body
    }

    fn lib(&self) -> std::path::PathBuf {
        self.i.library()
    }
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    v.sort();
    v
}

#[tokio::test]
async fn upload_files_thumbs_and_duplicates() {
    let l = Lib::new().await;
    let r = l
        .upload(
            &[
                ("this is fine.png", png(1)),
                ("photo.jpeg", jpeg(2)),
                ("notes.txt", b"hello".to_vec()),
            ],
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let statuses: Vec<&str> = r
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["created", "created", "rejected"]);
    assert!(
        r.body[2]["error"]
            .as_str()
            .unwrap()
            .contains("PNG, JPEG and WebP")
    );
    let fine = &r.body[0]["meme"];
    assert_eq!(fine["title"], "this is fine");
    assert_eq!(fine["file_name"], "this is fine.png");
    assert_eq!(
        (fine["width"].as_i64(), fine["height"].as_i64()),
        (Some(40), Some(30))
    );
    assert_eq!(fine["ocr_state"], "pending");
    assert_eq!(r.body[1]["meme"]["file_name"], "photo.jpg");
    assert_eq!(files_in(&l.lib()), ["photo.jpg", "this is fine.png"]);

    // The same bytes again: a duplicate, pointing at the existing meme.
    let dup = l.upload(&[("again.png", png(1))], None).await;
    assert_eq!(dup.body[0]["status"], "duplicate");
    assert_eq!(dup.body[0]["meme"]["id"], fine["id"]);

    let id = fine["id"].as_str().unwrap();
    let f = l
        .call(Method::GET, &format!("/api/v1/memes/{id}/file"), None)
        .await;
    assert_eq!(f.headers[header::CONTENT_TYPE], "image/png");
    assert_eq!(f.bytes, png(1), "originals are served unchanged");
    let etag = f.headers[header::ETAG].to_str().unwrap().to_string();
    let req = Request::builder()
        .uri(format!("/api/v1/memes/{id}/file"))
        .header("authorization", &l.auth)
        .header(header::IF_NONE_MATCH, &etag)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&l.i.app, req).await.status, StatusCode::NOT_MODIFIED);

    let jpg_id = r.body[1]["meme"]["id"].as_str().unwrap();
    let as_png = l
        .call(
            Method::GET,
            &format!("/api/v1/memes/{jpg_id}/file?format=png"),
            None,
        )
        .await;
    assert_eq!(as_png.headers[header::CONTENT_TYPE], "image/png");
    assert_eq!(image::load_from_memory(&as_png.bytes).unwrap().width(), 64);

    let t = l
        .call(Method::GET, &format!("/api/v1/memes/{jpg_id}/thumb?w=10"), None)
        .await;
    assert_eq!(t.status, StatusCode::OK);
    assert_eq!(t.headers[header::CONTENT_TYPE], "image/jpeg");
    // Smaller than the snapped width (160) → not upscaled.
    assert_eq!(image::load_from_memory(&t.bytes).unwrap().width(), 64);
}

#[tokio::test]
async fn titles_rename_and_move_files() {
    let l = Lib::new().await;
    let a = l.add("cat.png", png(1), None).await;
    let b = l.add("cat.png", png(2), None).await;
    assert_eq!(l.meme(&b).await["file_name"], "cat (2).png");

    let r = l
        .call(
            Method::PATCH,
            &format!("/api/v1/memes/{b}"),
            Some(json!({ "title": "cat: the sequel?" })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.body["title"], "cat: the sequel?");
    assert_eq!(r.body["file_name"], "cat the sequel.png");
    assert_eq!(files_in(&l.lib()), ["cat the sequel.png", "cat.png"]);

    let reactions = l.folder("reactions", None).await;
    let dogs = l.folder("dogs", Some(&reactions)).await;
    let r = l
        .call(
            Method::PATCH,
            &format!("/api/v1/memes/{a}"),
            Some(json!({ "folder_id": dogs })),
        )
        .await;
    assert_eq!(r.body["folder_path"], "reactions/dogs");
    assert!(l.lib().join("reactions/dogs/cat.png").is_file());

    // Renaming a folder moves everything inside it.
    let r = l
        .call(
            Method::PATCH,
            &format!("/api/v1/folders/{reactions}"),
            Some(json!({ "name": "faces" })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert!(l.lib().join("faces/dogs/cat.png").is_file());
    assert_eq!(l.meme(&a).await["folder_path"], "faces/dogs");
    let folders = l.call(Method::GET, "/api/v1/folders", None).await.body;
    let dogs_row = folders
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == dogs.as_str())
        .unwrap();
    assert_eq!(dogs_row["path"], "faces/dogs");
    assert_eq!(dogs_row["parent_id"], reactions.as_str());
    assert_eq!(dogs_row["meme_count"], 1);

    // Can't move a folder into itself.
    let r = l
        .call(
            Method::PATCH,
            &format!("/api/v1/folders/{reactions}"),
            Some(json!({ "parent_id": dogs })),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // Back to the root with null.
    let r = l
        .call(
            Method::PATCH,
            &format!("/api/v1/memes/{a}"),
            Some(json!({ "folder_id": null })),
        )
        .await;
    assert_eq!(r.body["folder_id"], Value::Null);
    // "cat.png" is free again at the root.
    assert_eq!(r.body["file_name"], "cat.png");
}

#[tokio::test]
async fn tags_and_search() {
    let l = Lib::new().await;
    let drake = l.add("drake.png", png(1), None).await;
    let cat = l.add("woman yelling at cat.png", png(2), None).await;
    let _brain = l.add("expanding brain.png", png(3), None).await;

    // OCR text corrections are searchable as substrings, even glued words.
    let r = l
        .call(
            Method::PATCH,
            &format!("/api/v1/memes/{drake}"),
            Some(json!({ "ocr_text": "Peoplewith commonsense" })),
        )
        .await;
    assert_eq!(r.body["ocr_state"], "manual");
    assert_eq!(l.search("q=people").await, ["drake"]);
    assert_eq!(l.search("q=COMMON%20drake").await, ["drake"]);
    assert_eq!(l.search("q=%22yelling%20at%22").await, ["woman yelling at cat"]);
    assert!(l.search("q=nothing-matches").await.is_empty());
    // Short words use LIKE.
    assert_eq!(l.search("q=at").await, ["woman yelling at cat"]);

    let reaction = l.tag("reaction").await;
    let r = l
        .call(Method::POST, "/api/v1/tags", Some(json!({ "name": "has space" })))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = l
        .call(Method::POST, "/api/v1/tags", Some(json!({ "name": "REACTION" })))
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);

    let r = l
        .call(
            Method::POST,
            "/api/v1/memes/bulk",
            Some(json!({ "ids": [drake, cat], "action": "tag", "tag_ids": [reaction] })),
        )
        .await;
    assert_eq!(r.body["updated"], 2, "{}", r.text);
    assert_eq!(
        l.search("q=%23reaction&sort=title").await,
        ["drake", "woman yelling at cat"]
    );
    assert_eq!(
        l.search(&format!("tag={reaction}&q=cat")).await,
        ["woman yelling at cat"]
    );
    // Tag names are searchable text too.
    assert_eq!(
        l.search("q=reacti&sort=title").await,
        ["drake", "woman yelling at cat"]
    );

    // Renaming a tag updates the index.
    l.call(
        Method::PATCH,
        &format!("/api/v1/tags/{reaction}"),
        Some(json!({ "name": "mood", "color": "#FF0000" })),
    )
    .await;
    assert_eq!(l.search("q=%23mood&sort=title").await.len(), 2);
    let tags = l.call(Method::GET, "/api/v1/tags", None).await.body;
    assert_eq!(tags[0]["color"], "#ff0000");
    assert_eq!(tags[0]["meme_count"], 2);

    l.call(
        Method::POST,
        "/api/v1/memes/bulk",
        Some(json!({ "ids": [cat], "action": "untag", "tag_ids": [reaction] })),
    )
    .await;
    assert_eq!(l.search("q=%23mood").await, ["drake"]);
    assert_eq!(l.meme(&drake).await["tags"][0]["name"], "mood");

    // Pagination and sorts.
    let page = l
        .call(Method::GET, "/api/v1/memes?sort=title&limit=2", None)
        .await
        .body;
    assert_eq!(page["total"], 3);
    let next = page["next_cursor"].as_str().unwrap();
    let page2 = l
        .call(
            Method::GET,
            &format!("/api/v1/memes?sort=title&limit=2&cursor={next}"),
            None,
        )
        .await
        .body;
    assert_eq!(page2["items"][0]["title"], "woman yelling at cat");
    assert_eq!(page2["next_cursor"], Value::Null);

    for _ in 0..3 {
        l.call(Method::POST, &format!("/api/v1/memes/{cat}/copied"), None)
            .await;
    }
    let r = l
        .call(Method::POST, &format!("/api/v1/memes/{drake}/copied"), None)
        .await;
    assert_eq!(r.body["times_copied"], 1);
    assert_eq!(
        l.search("sort=most_copied").await[..2],
        ["woman yelling at cat", "drake"]
    );

    l.call(
        Method::PATCH,
        &format!("/api/v1/memes/{drake}"),
        Some(json!({ "favorite": true })),
    )
    .await;
    assert_eq!(l.search("favorite=true").await, ["drake"]);

    // Random order: pages from the cursor keep one shuffle and cover every match once.
    let ids = |page: &Value| -> Vec<String> {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_string())
            .collect()
    };
    let first = l
        .call(Method::GET, "/api/v1/memes?sort=random&limit=2", None)
        .await
        .body;
    assert_eq!(first["total"], 3);
    let next = first["next_cursor"].as_str().unwrap();
    let rest = l
        .call(
            Method::GET,
            &format!("/api/v1/memes?sort=random&limit=2&cursor={next}"),
            None,
        )
        .await
        .body;
    assert_eq!(rest["next_cursor"], Value::Null);
    let mut all = [ids(&first), ids(&rest)].concat();
    all.sort();
    let mut expected = vec![drake.clone(), cat.clone(), _brain.clone()];
    expected.sort();
    assert_eq!(all, expected);
    // The same seed gives the same order; filters still apply.
    let mut orders = std::collections::HashMap::new();
    for seed in [7, 7, 1, 2, 3, 4, 5, 6, 8, 9] {
        let order = ids(&l
            .call(
                Method::GET,
                &format!("/api/v1/memes?sort=random&seed={seed}"),
                None,
            )
            .await
            .body);
        assert_eq!(orders.entry(seed).or_insert_with(|| order.clone()), &order);
    }
    let orders: std::collections::HashSet<_> = orders.into_values().collect();
    assert!(orders.len() > 1, "9 seeds gave one order");
    assert_eq!(l.search("favorite=true&sort=random").await, ["drake"]);
    let bad = l.call(Method::GET, "/api/v1/memes?cursor=bm9wZQ", None).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    // Default sort is a setting.
    let s = l
        .call(
            Method::PATCH,
            "/api/v1/settings",
            Some(json!({ "default_sort": "title" })),
        )
        .await;
    assert_eq!(s.body["default_sort"], "title");
    assert_eq!(
        l.search("").await,
        ["drake", "expanding brain", "woman yelling at cat"]
    );
}

#[tokio::test]
async fn trash_restore_and_purge() {
    let l = Lib::new().await;
    let f = l.folder("old", None).await;
    let id = l.add("bye.png", png(1), Some(&f)).await;
    let r = l.call(Method::DELETE, &format!("/api/v1/memes/{id}"), None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(files_in(&l.lib().join("old")).is_empty());
    assert!(l.search("").await.is_empty());
    assert_eq!(l.search("q=bye").await.len(), 0);

    let trash = l.call(Method::GET, "/api/v1/trash", None).await.body;
    assert_eq!(trash[0]["id"], id.as_str());
    assert_eq!(trash[0]["restorable"], true);
    assert!(trash[0]["purge_at"].as_i64().unwrap() > trash[0]["trashed_at"].as_i64().unwrap());
    // The file is still served from the trash.
    assert_eq!(
        l.call(Method::GET, &format!("/api/v1/memes/{id}/file"), None)
            .await
            .status,
        StatusCode::OK
    );

    let r = l
        .call(Method::POST, &format!("/api/v1/trash/{id}/restore"), None)
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
    assert_eq!(files_in(&l.lib().join("old")), ["bye.png"]);
    assert_eq!(l.search("q=bye").await, ["bye"]);

    l.call(Method::DELETE, &format!("/api/v1/memes/{id}"), None).await;
    // Uploading a trashed image brings it back (with its metadata).
    let r = l.upload(&[("renamed.png", png(1))], None).await;
    assert_eq!(r.body[0]["status"], "created");
    assert_eq!(r.body[0]["meme"]["id"], id.as_str());

    l.call(Method::DELETE, &format!("/api/v1/memes/{id}"), None).await;
    let r = l.call(Method::DELETE, &format!("/api/v1/trash/{id}"), None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(
        l.call(Method::GET, &format!("/api/v1/memes/{id}"), None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    let a = l.add("a.png", png(5), None).await;
    l.call(Method::DELETE, &format!("/api/v1/memes/{a}"), None).await;
    let r = l.call(Method::DELETE, "/api/v1/trash", None).await;
    assert_eq!(r.body["purged"], 1);
    let trash_dir = l.i.dir.path().join("data/.memeity/trash");
    assert!(files_in(&trash_dir).is_empty());
}

#[tokio::test]
async fn deleting_folders() {
    let l = Lib::new().await;
    let top = l.folder("top", None).await;
    let sub = l.folder("sub", Some(&top)).await;
    l.add("inner.png", png(1), Some(&sub)).await;

    let r = l
        .call(Method::DELETE, &format!("/api/v1/folders/{top}"), None)
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);

    // A file memeity doesn't manage blocks deletion, before anything changes.
    std::fs::write(l.lib().join("top/sub/readme.txt"), "mine").unwrap();
    let r = l
        .call(
            Method::DELETE,
            &format!("/api/v1/folders/{top}?recursive=true"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert!(l.lib().join("top/sub/inner.png").is_file());
    std::fs::remove_file(l.lib().join("top/sub/readme.txt")).unwrap();

    let r = l
        .call(
            Method::DELETE,
            &format!("/api/v1/folders/{top}?recursive=true"),
            None,
        )
        .await;
    assert_eq!(r.body["trashed"], 1, "{}", r.text);
    assert!(!l.lib().join("top").exists());
    assert_eq!(l.call(Method::GET, "/api/v1/folders", None).await.body, json!([]));
    // Restoring puts it at the root, since its folder is gone.
    let trash = l.call(Method::GET, "/api/v1/trash", None).await.body;
    let id = trash[0]["id"].as_str().unwrap();
    l.call(Method::POST, &format!("/api/v1/trash/{id}/restore"), None)
        .await;
    assert!(l.lib().join("inner.png").is_file());
}

#[tokio::test]
async fn rescan_picks_up_outside_changes() {
    let l = Lib::new().await;
    let id = l.add("keep.png", png(1), None).await;
    let tag = l.tag("kept").await;
    l.call(
        Method::PATCH,
        &format!("/api/v1/memes/{id}"),
        Some(json!({ "tags": [tag], "notes": "remember me" })),
    )
    .await;
    assert_eq!(l.rescan().await["added"], 0);

    // New directory and file, a move+rename, a junk file and a duplicate copy.
    std::fs::create_dir_all(l.lib().join("from outside/deeper")).unwrap();
    std::fs::write(l.lib().join("from outside/new meme.png"), png(2)).unwrap();
    std::fs::rename(
        l.lib().join("keep.png"),
        l.lib().join("from outside/deeper/moved.png"),
    )
    .unwrap();
    std::fs::write(l.lib().join("junk.txt"), "not an image").unwrap();
    std::fs::write(l.lib().join("from outside/copy.png"), png(2)).unwrap();
    std::fs::write(l.lib().join(".hidden.png"), png(9)).unwrap();

    let report = l.rescan().await;
    assert_eq!(report["added"], 1, "{report}");
    assert_eq!(report["moved"], 1, "{report}");
    assert_eq!(report["missing"], 0, "{report}");
    assert_eq!(report["folders_changed"], 2, "{report}");
    assert_eq!(report["skipped"], 2, "{report}"); // junk.txt + the duplicate copy
    let m = l.meme(&id).await;
    assert_eq!(m["folder_path"], "from outside/deeper");
    assert_eq!(m["title"], "moved");
    assert_eq!(m["tags"][0]["name"], "kept", "metadata follows the file");
    assert_eq!(m["notes"], "remember me");
    assert_eq!(l.search("q=moved").await, ["moved"]);

    // Nothing changed → nothing to do.
    assert_eq!(
        l.rescan().await,
        json!({ "added": 0, "moved": 0, "missing": 0, "restored": 0, "folders_changed": 0, "skipped": 2 })
    );

    // Deleted outside → trash, not restorable; the image coming back restores it.
    std::fs::remove_file(l.lib().join("from outside/deeper/moved.png")).unwrap();
    assert_eq!(l.rescan().await["missing"], 1);
    let trash = l.call(Method::GET, "/api/v1/trash", None).await.body;
    assert_eq!(trash[0]["restorable"], false);
    let r = l
        .call(Method::POST, &format!("/api/v1/trash/{id}/restore"), None)
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    std::fs::write(l.lib().join("back.png"), png(1)).unwrap();
    assert_eq!(l.rescan().await["restored"], 1);
    let m = l.meme(&id).await;
    assert_eq!(m["trashed_at"], Value::Null);
    assert_eq!(m["tags"][0]["name"], "kept");

    // A directory removed outside the app disappears from the folder list.
    std::fs::remove_dir_all(l.lib().join("from outside")).unwrap();
    let report = l.rescan().await;
    assert_eq!(report["folders_changed"], 2, "{report}");
    assert_eq!(report["missing"], 1, "{report}"); // "new meme"
    let folders = l.call(Method::GET, "/api/v1/folders", None).await.body;
    assert_eq!(folders, json!([]));
}
