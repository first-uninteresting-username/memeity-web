//! M6: import from a link, with a fake fetcher standing in for the sites.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use memeity_server::links::{Fetched, Fetcher};
use reqwest::Url;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

/// Answers from a map of URL prefix → body, and records what was asked for.
struct Fake {
    answers: HashMap<&'static str, Vec<u8>>,
    asked: Mutex<Vec<String>>,
}

impl Fetcher for Fake {
    fn get(
        &self,
        url: Url,
        limit: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Fetched, String>> + Send + '_>> {
        self.asked.lock().unwrap().push(url.to_string());
        let found = self
            .answers
            .iter()
            .find(|(k, _)| url.as_str().starts_with(*k))
            .map(|(_, v)| v.clone());
        Box::pin(async move {
            match found {
                Some(b) if b.len() > limit => Err("too large".into()),
                Some(bytes) => Ok(Fetched { bytes, url }),
                None => Err("That post doesn't exist or isn't public.".into()),
            }
        })
    }
}

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(12, 9, image::Rgb(rgb));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

async fn with_fake(answers: HashMap<&'static str, Vec<u8>>) -> (Instance, Arc<Fake>) {
    let mut i = instance(Some(PASSWORD)).await;
    let fake = Arc::new(Fake {
        answers,
        asked: Mutex::new(Vec::new()),
    });
    i.state.fetcher = fake.clone();
    i.app = memeity_server::app(i.state.clone());
    (i, fake)
}

async fn import(i: &Instance, body: Value) -> Res {
    call(
        &i.app,
        Method::POST,
        "/api/v1/memes/import",
        Some(("authorization", &basic())),
        Some(body),
    )
    .await
}

#[tokio::test]
async fn imports_every_picture_in_a_post() {
    let tweet = json!({
        "text": "when the build passes https://t.co/x",
        "mediaDetails": [
            { "type": "photo", "media_url_https": "https://pbs.twimg.com/media/A.jpg" },
            { "type": "photo", "media_url_https": "https://pbs.twimg.com/media/B.jpg" }
        ]
    });
    let (i, fake) = with_fake(HashMap::from([
        (
            "https://cdn.syndication.twimg.com/tweet-result?id=1349129669258448897&token=39qeyy97t9wsjr4",
            tweet.to_string().into_bytes(),
        ),
        ("https://pbs.twimg.com/media/A.jpg?name=orig", png([255, 0, 0])),
        ("https://pbs.twimg.com/media/B.jpg?name=orig", png([0, 0, 255])),
    ]))
    .await;
    let folder = call(
        &i.app,
        Method::POST,
        "/api/v1/folders",
        Some(("authorization", &basic())),
        Some(json!({ "name": "from x" })),
    )
    .await;
    let link = "https://x.com/someone/status/1349129669258448897?s=20";

    let r = import(&i, json!({ "url": link, "folder_id": folder.body["id"] })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let items = r.body.as_array().unwrap();
    assert_eq!(items.len(), 2);
    for (n, item) in items.iter().enumerate() {
        assert_eq!(item["status"], "created", "{item}");
        assert_eq!(item["meme"]["title"], "when the build passes");
        assert_eq!(item["meme"]["source_url"], link);
        assert_eq!(item["meme"]["folder_path"], "from x");
        assert_eq!(
            item["file_name"],
            [
                "https://pbs.twimg.com/media/A.jpg?name=orig",
                "https://pbs.twimg.com/media/B.jpg?name=orig"
            ][n]
        );
    }
    assert!(i.library().join("from x/when the build passes.png").exists());
    assert!(i.library().join("from x/when the build passes (2).png").exists());

    // Again: the same pictures are duplicates.
    let r = import(&i, json!({ "url": link })).await;
    assert!(
        r.body
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["status"] == "duplicate"),
        "{}",
        r.text
    );

    // One photo of the post.
    let asked_before = fake.asked.lock().unwrap().len();
    let r = import(
        &i,
        json!({ "url": "https://x.com/someone/status/1349129669258448897/photo/2" }),
    )
    .await;
    assert_eq!(r.body.as_array().unwrap().len(), 1);
    let asked = fake.asked.lock().unwrap();
    assert_eq!(asked.len() - asked_before, 2, "the post, then one picture");
    assert_eq!(
        asked.last().unwrap(),
        "https://pbs.twimg.com/media/B.jpg?name=orig"
    );
}

#[tokio::test]
async fn explains_what_it_cannot_import() {
    let (i, _) = with_fake(HashMap::from([
        (
            "https://public.api.bsky.app/xrpc/app.bsky.feed.getPostThread",
            json!({ "thread": { "post": { "record": { "text": "a video" }, "embed": { "$type": "app.bsky.embed.video#view" } } } })
                .to_string()
                .into_bytes(),
        ),
        ("https://i.imgur.com/AbCdEfG.png", b"GIF89a not really".to_vec()),
    ]))
    .await;
    for (url, status, says) in [
        (
            "https://example.com/meme.png",
            400,
            "X, Reddit, Bluesky and Imgur",
        ),
        ("not a link", 400, "isn't a link"),
        ("https://imgur.com/a/AbCdEfG", 400, "albums"),
        (
            "https://bsky.app/profile/someone/post/3k2a4b5c6d7e8",
            422,
            "video",
        ),
        ("https://x.com/someone/status/42", 502, "doesn't exist"),
    ] {
        let r = import(&i, json!({ "url": url })).await;
        assert_eq!(r.status.as_u16(), status, "{url}: {}", r.text);
        assert!(
            r.body["detail"].as_str().unwrap().contains(says),
            "{url}: {}",
            r.text
        );
    }
    // A picture that turns out not to be one is reported like a bad upload.
    let r = import(&i, json!({ "url": "https://imgur.com/AbCdEfG" })).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body[0]["status"], "rejected");
    assert!(
        r.body[0]["error"]
            .as_str()
            .unwrap()
            .contains("PNG, JPEG and WebP")
    );

    let r = import(
        &i,
        json!({ "url": "https://imgur.com/AbCdEfG", "folder_id": "f_nope" }),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}
