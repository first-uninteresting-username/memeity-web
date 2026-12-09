//! M3: the OCR job queue. Most tests use a fake engine (tests/common); `real_engine_reads_text`
//! runs PaddleOCR when the models are present (`scripts/fetch-models.sh`).

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{Value, json};

fn png(width: u32, seed: u8) -> Vec<u8> {
    let img = image::RgbImage::from_fn(width, 30, |x, y| image::Rgb([seed, x as u8, y as u8]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

struct T {
    i: Instance,
    auth: String,
}

impl T {
    async fn new() -> Self {
        Self::with(instance(Some(PASSWORD)).await)
    }

    fn with(i: Instance) -> Self {
        Self { i, auth: basic() }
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

    async fn add(&self, name: &str, bytes: Vec<u8>) -> String {
        let r = upload(&self.i.app, &self.auth, &[(name, bytes)], None).await;
        assert_eq!(r.body[0]["status"], "created", "{}", r.text);
        r.body[0]["meme"]["id"].as_str().unwrap().to_string()
    }

    async fn meme(&self, id: &str) -> Value {
        self.call(Method::GET, &format!("/api/v1/memes/{id}"), None)
            .await
            .body
    }

    async fn jobs(&self, query: &str) -> Value {
        let r = self
            .call(Method::GET, &format!("/api/v1/jobs?{query}"), None)
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        r.body
    }

    async fn run(&self) -> usize {
        self.i.state.jobs.run_queued().await.unwrap()
    }
}

#[tokio::test]
async fn new_memes_are_read_and_become_searchable() {
    let t = T::new().await;
    let id = t.add("drake.png", png(40, 1)).await;
    let m = t.meme(&id).await;
    assert_eq!(m["ocr_state"], "pending");

    let jobs = t.jobs("").await;
    assert_eq!(jobs["queued"], 1);
    assert_eq!(jobs["items"][0]["kind"], "ocr");
    assert_eq!(jobs["items"][0]["meme_id"], id.as_str());
    let job_id = jobs["items"][0]["id"].as_str().unwrap().to_string();

    assert_eq!(t.run().await, 1);
    let m = t.meme(&id).await;
    assert_eq!(m["ocr_state"], "done");
    assert_eq!(m["ocr_text"], "fake text 40x30");

    let job = t.call(Method::GET, &format!("/api/v1/jobs/{job_id}"), None).await;
    assert_eq!(job.body["state"], "done");
    assert!(job.body["finished_at"].is_i64());
    assert_eq!(t.jobs("").await["queued"], 0);
    assert_eq!(t.jobs("state=done").await["items"].as_array().unwrap().len(), 1);
    assert_eq!(t.jobs("state=queued").await["items"].as_array().unwrap().len(), 0);

    let found = t.call(Method::GET, "/api/v1/memes?q=fake%20text", None).await;
    assert_eq!(found.body["total"], 1);

    // Nothing left to do.
    assert_eq!(t.run().await, 0);
    let missing = t.call(Method::GET, "/api/v1/jobs/j_nope", None).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn hand_corrections_win() {
    let t = T::new().await;
    let id = t.add("a.png", png(40, 2)).await;
    // Corrected before OCR got to it.
    let r = t
        .call(
            Method::PATCH,
            &format!("/api/v1/memes/{id}"),
            Some(json!({ "ocr_text": "my words" })),
        )
        .await;
    assert_eq!(r.body["ocr_state"], "manual");
    t.run().await;
    let m = t.meme(&id).await;
    assert_eq!(m["ocr_state"], "manual");
    assert_eq!(m["ocr_text"], "my words");

    // Re-running is refused without force…
    let uri = format!("/api/v1/memes/{id}/ocr");
    let r = t.call(Method::POST, &uri, None).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text);
    // …and replaces the text with it.
    let r = t.call(Method::POST, &format!("{uri}?force=true"), None).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text);
    assert_eq!(r.body["state"], "queued");
    assert_eq!(t.meme(&id).await["ocr_state"], "pending");
    // Asking twice doesn't queue twice.
    let again = t.call(Method::POST, &uri, None).await;
    assert_eq!(again.body["id"], r.body["id"]);
    assert_eq!(t.run().await, 1);
    let m = t.meme(&id).await;
    assert_eq!(m["ocr_state"], "done");
    assert_eq!(m["ocr_text"], "fake text 40x30");
}

#[tokio::test]
async fn failures_are_reported_and_can_be_retried() {
    let t = T::new().await;
    let id = t.add("bad.png", png(13, 3)).await;
    t.run().await;
    let m = t.meme(&id).await;
    assert_eq!(m["ocr_state"], "failed");
    let jobs = t.jobs(&format!("meme_id={id}")).await;
    assert_eq!(jobs["items"][0]["state"], "failed");
    assert!(
        jobs["items"][0]["error"]
            .as_str()
            .unwrap()
            .contains("fake OCR failure")
    );

    let r = t
        .call(Method::POST, &format!("/api/v1/memes/{id}/ocr"), None)
        .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(t.meme(&id).await["ocr_state"], "pending");
}

#[tokio::test]
async fn trashed_memes_are_skipped() {
    let t = T::new().await;
    let id = t.add("gone.png", png(40, 4)).await;
    t.call(Method::DELETE, &format!("/api/v1/memes/{id}"), None).await;
    t.run().await;
    let jobs = t.jobs("state=failed").await;
    assert_eq!(jobs["items"][0]["meme_id"], id.as_str());
    // Restoring it queues OCR again.
    t.call(Method::POST, &format!("/api/v1/trash/{id}/restore"), None)
        .await;
    assert_eq!(t.jobs("").await["queued"], 1);
    t.run().await;
    assert_eq!(t.meme(&id).await["ocr_state"], "done");
}

#[tokio::test]
async fn files_added_on_disk_and_bulk_rerun() {
    let t = T::new().await;
    std::fs::write(t.i.library().join("outside.png"), png(50, 5)).unwrap();
    let r = t.call(Method::POST, "/api/v1/library/rescan", None).await;
    assert_eq!(r.body["added"], 1);
    assert_eq!(t.jobs("").await["queued"], 1);
    t.run().await;

    let list = t.call(Method::GET, "/api/v1/memes", None).await;
    let a = list.body["items"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(list.body["items"][0]["ocr_text"], "fake text 50x30");
    let b = t.add("b.png", png(40, 6)).await;
    t.call(
        Method::PATCH,
        &format!("/api/v1/memes/{b}"),
        Some(json!({ "ocr_text": "mine" })),
    )
    .await;

    // Bulk re-run skips hand-corrected text.
    let r = t
        .call(
            Method::POST,
            "/api/v1/memes/bulk",
            Some(json!({ "ids": [a, b], "action": "ocr" })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.body["updated"], 1);
    assert_eq!(t.run().await, 1);
    assert_eq!(t.meme(&b).await["ocr_text"], "mine");
}

#[tokio::test]
async fn interrupted_jobs_run_again_after_a_restart() {
    let t = T::new().await;
    let id = t.add("a.png", png(40, 7)).await;
    // Simulate a crash mid-job, and a meme that never got a job.
    sqlx::query("UPDATE jobs SET state = 'running'")
        .execute(&t.i.state.db)
        .await
        .unwrap();
    let other = t.add("b.png", png(41, 8)).await;
    sqlx::query("DELETE FROM jobs WHERE meme_id = ?")
        .bind(&other)
        .execute(&t.i.state.db)
        .await
        .unwrap();

    t.i.state.jobs.recover().await.unwrap();
    assert_eq!(t.jobs("").await["queued"], 2);
    assert_eq!(t.run().await, 2);
    assert_eq!(t.meme(&id).await["ocr_state"], "done");
    assert_eq!(t.meme(&other).await["ocr_state"], "done");
}

#[tokio::test]
async fn jobs_need_auth_and_page() {
    let t = T::new().await;
    let anon = call(&t.i.app, Method::GET, "/api/v1/jobs", None, None).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    for n in 0..3 {
        t.add(&format!("{n}.png"), png(40, 10 + n)).await;
    }
    let page = t.jobs("limit=2").await;
    assert_eq!(page["items"].as_array().unwrap().len(), 2);
    let cursor = page["next_cursor"].as_str().unwrap();
    let rest = t.jobs(&format!("limit=2&cursor={cursor}")).await;
    assert_eq!(rest["items"].as_array().unwrap().len(), 1);
    assert!(rest["next_cursor"].is_null());
}

/// The real PaddleOCR engine on a rendered caption. Needs the models: set MEMEITY_MODELS or
/// run `scripts/fetch-models.sh` (CI does). Skipped, with a note, when they're missing.
#[tokio::test]
async fn real_engine_reads_text() {
    let dir = std::env::var("MEMEITY_MODELS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../models"));
    if !dir.join(memeity_server::ocr::MODEL_FILES[0]).is_file() {
        eprintln!("skipping: no OCR models in {}", dir.display());
        return;
    }
    let t = T::with(instance_with_ocr(Some(PASSWORD), memeity_server::ocr::paddle(dir, 1)).await);
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/caption.png")).unwrap();
    let id = t.add("caption.png", bytes).await;
    t.run().await;
    let m = t.meme(&id).await;
    assert_eq!(m["ocr_state"], "done", "{m}");
    let text = m["ocr_text"].as_str().unwrap().to_uppercase();
    for word in ["WHEN", "OCR", "FINALLY", "WORKS"] {
        assert!(text.contains(word), "{word} not in {text:?}");
    }
}
