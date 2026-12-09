//! M5: the MCP endpoint (`/mcp`, Streamable HTTP, stateless) over the same app and auth.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::*;
use serde_json::{Value, json};

/// One JSON-RPC request to /mcp; returns the HTTP status and the JSON-RPC message.
async fn rpc(i: &Instance, auth: Option<&str>, method: &str, params: Value) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header(header::HOST, "memes.example.com")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream");
    if let Some(a) = auth {
        req = req.header(header::AUTHORIZATION, a);
    }
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let r = send(&i.app, req.body(Body::from(body.to_string())).unwrap()).await;
    let msg = if r.body.is_null() {
        // An SSE response: the message is the last `data:` line.
        r.text
            .lines()
            .rev()
            .filter_map(|l| l.strip_prefix("data:"))
            .find_map(|d| serde_json::from_str(d.trim()).ok())
            .unwrap_or(Value::Null)
    } else {
        r.body
    };
    (r.status, msg)
}

/// Calls a tool; returns (is_error, content blocks).
async fn tool(i: &Instance, auth: &str, name: &str, args: Value) -> (bool, Vec<Value>) {
    let (status, msg) = rpc(
        i,
        Some(auth),
        "tools/call",
        json!({ "name": name, "arguments": args }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{name}: {msg}");
    let result = &msg["result"];
    assert!(result.is_object(), "{name}: {msg}");
    (
        result["isError"].as_bool().unwrap_or(false),
        result["content"].as_array().cloned().unwrap_or_default(),
    )
}

/// A tool's JSON text result.
async fn ok(i: &Instance, auth: &str, name: &str, args: Value) -> Value {
    let (err, content) = tool(i, auth, name, args).await;
    assert!(!err, "{name}: {content:?}");
    serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap()
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([30, 120, 200]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[tokio::test]
async fn mcp_needs_credentials_and_lists_tools() {
    let i = instance(Some(PASSWORD)).await;
    let init = json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } });
    for auth in [None, Some("Bearer nope"), Some("Basic Ondyb25n")] {
        let (status, _) = rpc(&i, auth, "initialize", init.clone()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{auth:?}");
    }

    let (status, msg) = rpc(&i, Some(&basic()), "initialize", init).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(msg["result"]["serverInfo"]["name"], "memeity");
    assert!(msg["result"]["capabilities"]["tools"].is_object());

    // An API token works too.
    let r = call(
        &i.app,
        axum::http::Method::POST,
        "/api/v1/auth/tokens",
        Some(("authorization", &basic())),
        Some(json!({ "name": "agent" })),
    )
    .await;
    let bearer = format!("Bearer {}", r.body["token"].as_str().unwrap());
    let (status, msg) = rpc(&i, Some(&bearer), "tools/list", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let mut names: Vec<&str> = msg["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "add_layer",
            "create_document",
            "delete_layer",
            "get_document",
            "get_meme",
            "import_from_link",
            "list_folders",
            "list_tags",
            "list_templates",
            "move_layer",
            "redo",
            "render_document",
            "save_as_template",
            "save_document",
            "search_memes",
            "share_meme",
            "undo",
            "update_canvas",
            "update_layer",
            "update_meme",
        ]
    );
}

#[tokio::test]
async fn mcp_finds_edits_renders_and_saves() {
    let i = instance(Some(PASSWORD)).await;
    let auth = basic();
    let r = upload(&i.app, &auth, &[("blue sky.png", png(200, 100))], None).await;
    let meme = r.body[0]["meme"]["id"].as_str().unwrap().to_string();

    let found = ok(&i, &auth, "search_memes", json!({ "query": "sky" })).await;
    assert_eq!(found["total"], 1);
    assert_eq!(found["items"][0]["id"], meme.as_str());
    // The query is URL-encoded: an unencoded `#` or `&` would cut it short and match everything.
    for q in ["#nosuchtag", "sky & nothing", "\"blue  sky\""] {
        let none = ok(&i, &auth, "search_memes", json!({ "query": q })).await;
        assert_eq!(none["total"], 0, "{q}");
    }
    assert_eq!(
        ok(&i, &auth, "search_memes", json!({ "query": "\"blue sky\"" })).await["total"],
        1
    );

    // Details plus a preview image.
    let (err, content) = tool(&i, &auth, "get_meme", json!({ "meme_id": meme })).await;
    assert!(!err);
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["mimeType"], "image/jpeg");

    let tag = call(
        &i.app,
        axum::http::Method::POST,
        "/api/v1/tags",
        Some(("authorization", &auth)),
        Some(json!({ "name": "calm" })),
    )
    .await
    .body["id"]
        .clone();
    let m = ok(
        &i,
        &auth,
        "update_meme",
        json!({ "meme_id": meme, "changes": { "tags": [tag], "notes": "from mcp" } }),
    )
    .await;
    assert_eq!(m["notes"], "from mcp");
    assert_eq!(ok(&i, &auth, "list_tags", json!({})).await[0]["meme_count"], 1);
    let share = ok(
        &i,
        &auth,
        "share_meme",
        json!({ "meme_id": meme, "expires_in": 3600 }),
    )
    .await;
    let url = share["url"].as_str().unwrap();
    assert_eq!(
        call(&i.app, axum::http::Method::GET, url, None, None)
            .await
            .status,
        StatusCode::OK
    );

    // Edit: caption bar, caption, undo/redo, render, save.
    let doc = ok(&i, &auth, "create_document", json!({ "base_meme_id": meme })).await;
    let d = doc["id"].as_str().unwrap().to_string();
    ok(
        &i,
        &auth,
        "update_canvas",
        json!({ "document_id": d, "changes": { "extend": { "top": 60 }, "background": "#ffffff" } }),
    )
    .await;
    let added = ok(&i, &auth, "add_layer", json!({ "document_id": d, "layer": { "type": "text", "text": "hello", "fill": "#000000", "stroke": null, "size": 40 } })).await;
    let l = added["layer"]["id"].as_str().unwrap().to_string();
    let doc = ok(
        &i,
        &auth,
        "update_layer",
        json!({ "document_id": d, "layer_id": l, "changes": { "text": "calm sky" } }),
    )
    .await;
    assert_eq!(doc["layers"][1]["text"], "calm sky");
    let doc = ok(&i, &auth, "undo", json!({ "document_id": d })).await;
    assert_eq!(doc["layers"][1]["text"], "hello");
    let doc = ok(&i, &auth, "redo", json!({ "document_id": d })).await;
    assert_eq!(doc["layers"][1]["text"], "calm sky");
    assert_eq!(
        ok(&i, &auth, "get_document", json!({ "document_id": d })).await["canvas"]["height"],
        160
    );

    let (err, content) = tool(&i, &auth, "render_document", json!({ "document_id": d })).await;
    assert!(!err, "{content:?}");
    assert_eq!(content[0]["mimeType"], "image/png");
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(content[0]["data"].as_str().unwrap())
        .unwrap();
    let img = image::load_from_memory(&bytes).unwrap();
    assert_eq!(
        (img.width(), img.height()),
        (200, 160),
        "small canvases aren't scaled up"
    );

    let saved = ok(
        &i,
        &auth,
        "save_document",
        json!({ "document_id": d, "title": "calm" }),
    )
    .await;
    assert_eq!(saved["created"], true);
    assert_eq!(saved["meme"]["title"], "calm");

    // Errors come back as tool errors with the API's explanation.
    let (err, content) = tool(
        &i,
        &auth,
        "get_document",
        json!({ "document_id": "d_0000000000000000" }),
    )
    .await;
    assert!(err);
    assert!(
        content[0]["text"].as_str().unwrap().starts_with("404"),
        "{content:?}"
    );
    let (err, content) = tool(&i, &auth, "get_document", json!({ "document_id": "../memes" })).await;
    assert!(err);
    assert!(content[0]["text"].as_str().unwrap().contains("isn't a valid id"));
    let (err, content) = tool(
        &i,
        &auth,
        "delete_layer",
        json!({ "document_id": d, "layer_id": "nope" }),
    )
    .await;
    assert!(err);
    assert!(content[0]["text"].as_str().unwrap().contains("No such layer"));
}

#[tokio::test]
async fn mcp_templates() {
    let i = instance(Some(PASSWORD)).await;
    let auth = basic();
    let r = upload(&i.app, &auth, &[("pic.png", png(100, 100))], None).await;
    let meme = r.body[0]["meme"]["id"].as_str().unwrap().to_string();

    let doc = ok(&i, &auth, "create_document", json!({ "width": 400, "height": 400,
        "layers": [{ "type": "image", "source": { "meme": meme }, "slot": "image" }, { "type": "text", "text": "TOP", "slot": "top" }] })).await;
    let d = doc["id"].as_str().unwrap().to_string();
    let tpl = ok(
        &i,
        &auth,
        "save_as_template",
        json!({ "document_id": d, "name": "Simple" }),
    )
    .await;
    assert_eq!(tpl["name"], "Simple");
    let list = ok(&i, &auth, "list_templates", json!({})).await;
    assert_eq!(list[0]["slots"].as_array().unwrap().len(), 2);

    let filled = ok(
        &i,
        &auth,
        "create_document",
        json!({ "template_id": tpl["id"], "fill": { "top": "filled", "image": meme } }),
    )
    .await;
    assert_eq!(filled["layers"][1]["text"], "filled");
    assert_eq!(filled["layers"][0]["source"]["meme"], meme.as_str());

    let (err, content) = tool(
        &i,
        &auth,
        "create_document",
        json!({ "template_id": tpl["id"], "fill": { "bottom": "x" } }),
    )
    .await;
    assert!(err);
    assert!(
        content[0]["text"]
            .as_str()
            .unwrap()
            .contains("Its slots: image, top."),
        "{content:?}"
    );
}
