mod common;

use axum::Router;
use axum::http::{Method, StatusCode, header};
use common::*;
use memeity_server::{AppState, app};
use serde_json::{Value, json};

async fn login(app: &Router) -> String {
    let res = call(
        app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "password": PASSWORD })),
    )
    .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text);
    res.body["token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn first_run_setup() {
    let i = instance(None).await;
    let s = call(&i.app, Method::GET, "/api/v1/auth/session", None, None).await;
    assert_eq!(s.body, json!({ "authenticated": false, "setup_required": true }));

    let short = call(
        &i.app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "password": "short" })),
    )
    .await;
    assert_eq!(short.status, StatusCode::BAD_REQUEST);
    assert_eq!(short.headers[header::CONTENT_TYPE], "application/problem+json");

    let ok = call(
        &i.app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "password": PASSWORD })),
    )
    .await;
    assert_eq!(ok.status, StatusCode::OK);
    let cookie = ok.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(
        cookie.starts_with("memeity_session=") && cookie.contains("HttpOnly"),
        "{cookie}"
    );

    let again = call(
        &i.app,
        Method::POST,
        "/api/v1/auth/setup",
        None,
        Some(json!({ "password": PASSWORD })),
    )
    .await;
    assert_eq!(again.status, StatusCode::CONFLICT);

    let token = ok.body["token"].as_str().unwrap();
    let s = call(
        &i.app,
        Method::GET,
        "/api/v1/auth/session",
        Some(("authorization", &bearer(token))),
        None,
    )
    .await;
    assert_eq!(s.body, json!({ "authenticated": true, "setup_required": false }));
}

#[tokio::test]
async fn login_and_every_credential_kind() {
    let i = instance(Some(PASSWORD)).await;
    let anon = call(&i.app, Method::GET, "/api/v1/info", None, None).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    assert_eq!(anon.headers[header::WWW_AUTHENTICATE], "Bearer");
    assert_eq!(anon.body["status"], 401);

    let wrong = call(
        &i.app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "password": "nope nope nope" })),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);

    let token = login(&i.app).await;
    let by_bearer = call(
        &i.app,
        Method::GET,
        "/api/v1/info",
        Some(("authorization", &bearer(&token))),
        None,
    )
    .await;
    assert_eq!(by_bearer.status, StatusCode::OK);
    assert_eq!(by_bearer.body["name"], "memeity");

    let cookie = format!("memeity_session={token}");
    let by_cookie = call(
        &i.app,
        Method::GET,
        "/api/v1/info",
        Some(("cookie", &cookie)),
        None,
    )
    .await;
    assert_eq!(by_cookie.status, StatusCode::OK);

    use base64::Engine as _;
    let basic = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!(":{PASSWORD}"))
    );
    for _ in 0..2 {
        let by_basic = call(
            &i.app,
            Method::GET,
            "/api/v1/info",
            Some(("authorization", &basic)),
            None,
        )
        .await;
        assert_eq!(by_basic.status, StatusCode::OK);
    }
    let bad_basic = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(":wrong password")
    );
    let res = call(
        &i.app,
        Method::GET,
        "/api/v1/info",
        Some(("authorization", &bad_basic)),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED);

    let res = call(
        &i.app,
        Method::GET,
        "/api/v1/info",
        Some(("authorization", "Bearer memeity_bogus")),
        None,
    )
    .await;
    assert_eq!(res.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn failed_logins_are_rate_limited() {
    let i = instance(Some(PASSWORD)).await;
    for _ in 0..5 {
        let r = call(
            &i.app,
            Method::POST,
            "/api/v1/auth/login",
            None,
            Some(json!({ "password": "wrong password" })),
        )
        .await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    }
    // Even the right password is refused until the window passes.
    let r = call(
        &i.app,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "password": PASSWORD })),
    )
    .await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(r.headers.contains_key(header::RETRY_AFTER));
    assert!(r.body["retry_after"].as_u64().unwrap() <= 61);
}

#[tokio::test]
async fn api_tokens_and_logout() {
    let i = instance(Some(PASSWORD)).await;
    let session = bearer(&login(&i.app).await);
    let auth = Some(("authorization", session.as_str()));

    let created = call(
        &i.app,
        Method::POST,
        "/api/v1/auth/tokens",
        auth,
        Some(json!({ "name": "scripts" })),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let api_token = bearer(created.body["token"].as_str().unwrap());
    let id = created.body["id"].as_str().unwrap().to_string();

    let list = call(
        &i.app,
        Method::GET,
        "/api/v1/auth/tokens",
        Some(("authorization", &api_token)),
        None,
    )
    .await;
    assert_eq!(list.body.as_array().unwrap().len(), 1);
    assert_eq!(list.body[0]["name"], "scripts");
    assert!(list.body[0].get("token").is_none(), "secret must not be listed");

    let empty = call(
        &i.app,
        Method::POST,
        "/api/v1/auth/tokens",
        auth,
        Some(json!({ "name": "  " })),
    )
    .await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);

    let del = call(
        &i.app,
        Method::DELETE,
        &format!("/api/v1/auth/tokens/{id}"),
        auth,
        None,
    )
    .await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    let gone = call(
        &i.app,
        Method::GET,
        "/api/v1/info",
        Some(("authorization", &api_token)),
        None,
    )
    .await;
    assert_eq!(gone.status, StatusCode::UNAUTHORIZED);
    let del = call(
        &i.app,
        Method::DELETE,
        &format!("/api/v1/auth/tokens/{id}"),
        auth,
        None,
    )
    .await;
    assert_eq!(del.status, StatusCode::NOT_FOUND);

    let out = call(&i.app, Method::POST, "/api/v1/auth/logout", auth, None).await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    let after = call(&i.app, Method::GET, "/api/v1/info", auth, None).await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn changing_the_password_env_signs_out_sessions() {
    let i = instance(Some(PASSWORD)).await;
    let session = bearer(&login(&i.app).await);
    let mut config = (*i.state.config).clone();
    config.password = Some("a brand new password".into());
    let restarted = app(AppState::new(config).await.unwrap());
    let r = call(
        &restarted,
        Method::GET,
        "/api/v1/info",
        Some(("authorization", &session)),
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = call(
        &restarted,
        Method::POST,
        "/api/v1/auth/login",
        None,
        Some(json!({ "password": "a brand new password" })),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
}

/// Every operation in the spec needs credentials unless it is deliberately public.
#[tokio::test]
async fn every_operation_requires_auth_unless_public() {
    const PUBLIC: &[(&str, &str)] = &[
        ("get", "/health"),
        ("get", "/s/{token}"),
        ("get", "/api/v1/auth/session"),
        ("post", "/api/v1/auth/setup"),
        ("post", "/api/v1/auth/login"),
    ];
    let i = instance(Some(PASSWORD)).await;
    let spec: Value = serde_json::from_str(&memeity_server::openapi_json()).unwrap();
    let mut checked = 0;
    for (path, item) in spec["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            let is_public = PUBLIC.contains(&(method.as_str(), path.as_str()));
            let declared_public = op["security"] == json!([{}]);
            assert_eq!(
                is_public, declared_public,
                "{method} {path}: spec security doesn't match PUBLIC"
            );
            if is_public {
                continue;
            }
            let uri = path.replace("{id}", "x");
            let m = Method::from_bytes(method.to_uppercase().as_bytes()).unwrap();
            let r = call(&i.app, m, &uri, None, Some(json!({}))).await;
            assert_eq!(
                r.status,
                StatusCode::UNAUTHORIZED,
                "{method} {path} without credentials"
            );
            checked += 1;
        }
    }
    assert!(checked >= 5);
}

#[tokio::test]
async fn health_docs_spa_and_unknown_api_paths() {
    let i = instance(Some(PASSWORD)).await;
    let h = call(&i.app, Method::GET, "/health", None, None).await;
    assert_eq!(h.body, json!({ "status": "ok" }));

    let spec = call(&i.app, Method::GET, "/api/openapi.json", None, None).await;
    assert_eq!(spec.body["openapi"], "3.1.0");
    let docs = call(&i.app, Method::GET, "/api/docs", None, None).await;
    assert!(docs.text.contains("/api/openapi.json"));
    let share = call(&i.app, Method::POST, "/share-target", None, None).await;
    assert_eq!(share.status, StatusCode::SEE_OTHER);
    assert!(
        share.headers[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("/?shared=error")
    );
    let guide = call(&i.app, Method::GET, "/llms.txt", None, None).await;
    assert_eq!(guide.status, StatusCode::OK);
    assert!(guide.text.starts_with("# memeity for agents"));

    let spa = call(&i.app, Method::GET, "/library/some/folder", None, None).await;
    assert_eq!(spa.status, StatusCode::OK);
    assert!(spa.text.contains("spa"));

    let missing = call(&i.app, Method::GET, "/api/v1/nope", None, None).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.headers[header::CONTENT_TYPE], "application/problem+json");
}

/// `docs/openapi.json` must match the code. Regenerate with:
/// `UPDATE_OPENAPI=1 cargo test -p memeity-server --test api openapi_spec_is_committed`
#[test]
fn openapi_spec_is_committed() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/openapi.json");
    let generated = memeity_server::openapi_json();
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        std::fs::write(path, &generated).unwrap();
    }
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    assert!(
        committed == generated,
        "docs/openapi.json is out of date: run UPDATE_OPENAPI=1 cargo test -p memeity-server --test api openapi_spec_is_committed"
    );
}

/// Every `$ref` in the spec points at a schema that exists (generated clients need this).
#[test]
fn openapi_refs_resolve() {
    let spec: Value = serde_json::from_str(&memeity_server::openapi_json()).unwrap();
    let schemas = spec["components"]["schemas"].as_object().unwrap();
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                if let Some(Value::String(r)) = m.get("$ref") {
                    out.push(r.clone());
                }
                m.values().for_each(|x| walk(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut refs = Vec::new();
    walk(&spec, &mut refs);
    for r in refs {
        let name = r
            .strip_prefix("#/components/schemas/")
            .unwrap_or_else(|| panic!("unexpected $ref {r}"));
        assert!(schemas.contains_key(name), "unresolved $ref {r}");
    }
}

/// Operation ids are unique (generated clients key types by them).
#[test]
fn operation_ids_are_unique() {
    let spec: Value = serde_json::from_str(&memeity_server::openapi_json()).unwrap();
    let mut seen = std::collections::HashSet::new();
    for item in spec["paths"].as_object().unwrap().values() {
        for op in item.as_object().unwrap().values() {
            let id = op["operationId"].as_str().unwrap();
            assert!(seen.insert(id.to_string()), "duplicate operationId {id}");
        }
    }
}
