//! M6: share links — public, expiring, revocable links to one meme's image.

mod common;

use axum::http::{Method, StatusCode, header};
use common::*;
use serde_json::{Value, json};

fn png() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 30, 30]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

async fn authed(i: &Instance, method: Method, uri: &str, body: Option<Value>) -> Res {
    call(&i.app, method, uri, Some(("authorization", &basic())), body).await
}

async fn public(i: &Instance, url: &str) -> Res {
    call(&i.app, Method::GET, url, None, None).await
}

#[tokio::test]
async fn share_links_expire_and_can_be_revoked() {
    let i = instance(Some(PASSWORD)).await;
    let bytes = png();
    let r = upload(&i.app, &basic(), &[("red.png", bytes.clone())], None).await;
    let meme = r.body[0]["meme"]["id"].as_str().unwrap().to_string();

    // Default: 7 days. The link works without credentials and serves the file as stored.
    let r = authed(&i, Method::POST, &format!("/api/v1/memes/{meme}/share"), None).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    let share = r.body;
    let token = share["token"].as_str().unwrap().to_string();
    assert!(token.len() >= 22, "unguessable: {token}");
    assert_eq!(share["url"], format!("/s/{token}"));
    assert_eq!(share["meme_id"], meme.as_str());
    assert_eq!(share["expired"], false);
    let ttl = share["expires_at"].as_i64().unwrap() - share["created_at"].as_i64().unwrap();
    assert_eq!(ttl, 7 * 86400);
    let r = public(&i, &format!("/s/{token}")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.bytes, bytes);
    assert_eq!(r.headers[header::CONTENT_TYPE], "image/png");
    assert_eq!(r.headers["x-robots-tag"], "noindex");

    // Expiry bounds.
    for bad in [59, 366 * 86400] {
        let r = authed(
            &i,
            Method::POST,
            &format!("/api/v1/memes/{meme}/share"),
            Some(json!({ "expires_in": bad })),
        )
        .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let short = authed(
        &i,
        Method::POST,
        &format!("/api/v1/memes/{meme}/share"),
        Some(json!({ "expires_in": 60 })),
    )
    .await;
    assert_eq!(short.status, StatusCode::CREATED);
    let short = short.body["token"].as_str().unwrap().to_string();

    // Expired: 410, hidden from the list unless asked for.
    sqlx::query("UPDATE shares SET expires_at = ? WHERE token = ?")
        .bind(memeity_server::db::now() - 1)
        .bind(&short)
        .execute(&i.state.db)
        .await
        .unwrap();
    let r = public(&i, &format!("/s/{short}")).await;
    assert_eq!(r.status, StatusCode::GONE);
    assert_eq!(r.headers[header::CONTENT_TYPE], "application/problem+json");
    let list = authed(&i, Method::GET, &format!("/api/v1/shares?meme_id={meme}"), None)
        .await
        .body;
    assert_eq!(list.as_array().unwrap().len(), 1);
    let all = authed(&i, Method::GET, "/api/v1/shares?expired=true", None)
        .await
        .body;
    assert_eq!(all.as_array().unwrap().len(), 2);
    assert!(
        all.as_array()
            .unwrap()
            .iter()
            .any(|s| s["token"] == short.as_str() && s["expired"] == true)
    );

    // Cleaned up a month after expiry; then it's just unknown.
    assert_eq!(memeity_server::shares::prune(&i.state).await.unwrap(), 0);
    sqlx::query("UPDATE shares SET expires_at = ? WHERE token = ?")
        .bind(memeity_server::db::now() - 31 * 86400)
        .bind(&short)
        .execute(&i.state.db)
        .await
        .unwrap();
    assert_eq!(memeity_server::shares::prune(&i.state).await.unwrap(), 1);
    assert_eq!(
        public(&i, &format!("/s/{short}")).await.status,
        StatusCode::NOT_FOUND
    );

    // Trashed memes aren't served (and can't be shared); restoring brings the link back.
    authed(&i, Method::DELETE, &format!("/api/v1/memes/{meme}"), None).await;
    assert_eq!(
        public(&i, &format!("/s/{token}")).await.status,
        StatusCode::NOT_FOUND
    );
    let r = authed(&i, Method::POST, &format!("/api/v1/memes/{meme}/share"), None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    authed(&i, Method::POST, &format!("/api/v1/trash/{meme}/restore"), None).await;
    assert_eq!(public(&i, &format!("/s/{token}")).await.status, StatusCode::OK);

    // Revoking stops it at once.
    let r = authed(&i, Method::DELETE, &format!("/api/v1/shares/{token}"), None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(
        public(&i, &format!("/s/{token}")).await.status,
        StatusCode::NOT_FOUND
    );
    let r = authed(&i, Method::DELETE, &format!("/api/v1/shares/{token}"), None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(public(&i, "/s/nonsense").await.status, StatusCode::NOT_FOUND);

    // Purging the meme deletes its links.
    authed(&i, Method::POST, &format!("/api/v1/memes/{meme}/share"), None).await;
    authed(&i, Method::DELETE, &format!("/api/v1/memes/{meme}"), None).await;
    authed(&i, Method::DELETE, &format!("/api/v1/trash/{meme}"), None).await;
    let all = authed(&i, Method::GET, "/api/v1/shares?expired=true", None)
        .await
        .body;
    assert_eq!(all, json!([]));
}
