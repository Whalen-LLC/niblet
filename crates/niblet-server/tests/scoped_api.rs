use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use niblet_core::{ApiKeyScope, Store};
use niblet_server::router_with_store;
use serde_json::{Value, json};
use tempfile::tempdir;
use tower::ServiceExt;

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    let req = match body {
        Some(val) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&val).unwrap()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };

    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, parsed)
}

#[tokio::test]
async fn healthz_remains_unauthenticated_with_store() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let app = router_with_store(store);

    let (status, body) = send(&app, Method::GET, "/healthz", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["service"], niblet_core::APP_NAME);
}

#[tokio::test]
async fn auth_and_scope_enforcement_and_cross_doc_isolation() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let doc_a = store.create_doc("alpha", "Alpha", "Doc A").unwrap();
    let doc_b = store.create_doc("beta", "Beta", "Doc B").unwrap();

    let read_key = doc_a.mint_api_key("reader", &[ApiKeyScope::Read]).unwrap();
    let write_key = doc_a.mint_api_key("writer", &[ApiKeyScope::Write]).unwrap();
    let sql_key = doc_a.mint_api_key("sql", &[ApiKeyScope::Sql]).unwrap();
    let admin_key = doc_a.mint_api_key("admin", &[ApiKeyScope::Admin]).unwrap();
    let revokable = doc_a.mint_api_key("temp", &[ApiKeyScope::Read]).unwrap();
    doc_a.revoke_api_key(&revokable.key.id).unwrap();
    drop(doc_a);
    drop(doc_b);

    let app = router_with_store(store);

    let (status, body) = send(&app, Method::GET, "/api/v1/docs/alpha", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body["error"].is_string());

    let req_bad_scheme = Request::builder()
        .uri("/api/v1/docs/alpha")
        .header(header::AUTHORIZATION, "Basic dXNlcjpwYXNz")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req_bad_scheme).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/alpha",
        Some("nbl_00000000_invalid"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/alpha",
        Some(&revokable.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/beta",
        Some(&admin_key.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/nonexistent",
        Some(&admin_key.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = send(&app, Method::GET, "/api/v1/docs/nonexistent", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, body) = send(
        &app,
        Method::GET,
        "/api/v1/docs/alpha",
        Some(&read_key.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["slug"], "alpha");

    let (status, _) = send(
        &app,
        Method::PUT,
        "/api/v1/docs/alpha/files/VIEW.mdx",
        Some(&read_key.token),
        Some(json!({ "content": "# Nope" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/docs/alpha/sql",
        Some(&read_key.token),
        Some(json!({ "sql": "SELECT 1" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/alpha/keys",
        Some(&read_key.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/alpha/files",
        Some(&write_key.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/docs/alpha/tables",
        Some(&write_key.token),
        Some(json!({
            "name": "items",
            "columns": [{ "name": "id", "col_type": "INTEGER", "primary_key": true }]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, body) = send(
        &app,
        Method::POST,
        "/api/v1/docs/alpha/sql",
        Some(&sql_key.token),
        Some(json!({ "sql": "SELECT 1 AS one" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rows"], json!([[1]]));
}

#[tokio::test]
async fn full_crud_files_tables_rows_events_wakeups_and_keys() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let doc = store
        .create_doc("workspace", "Workspace", "Main doc")
        .unwrap();
    let admin = doc.mint_api_key("root", &[ApiKeyScope::Admin]).unwrap();
    drop(doc);

    let app = router_with_store(store);
    let tok = Some(admin.token.as_str());

    let (status, body) = send(&app, Method::GET, "/api/v1/docs/workspace/files", tok, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["files"], json!(["README.md", "SOUL.md", "VIEW.mdx"]));

    let (status, body) = send(
        &app,
        Method::PUT,
        "/api/v1/docs/workspace/files/notes/daily.md",
        tok,
        Some(json!({ "content": "# Day 1\n" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["path"], "notes/daily.md");

    let (status, body) = send(
        &app,
        Method::GET,
        "/api/v1/docs/workspace/files/notes/daily.md",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["content"], "# Day 1\n");

    let (status, body) = send(
        &app,
        Method::GET,
        "/api/v1/docs/workspace/files/data.sqlite",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!body.to_string().contains(&dir.path().display().to_string()));

    let (status, body) = send(
        &app,
        Method::POST,
        "/api/v1/docs/workspace/tables",
        tok,
        Some(json!({
            "name": "tasks",
            "columns": [
                { "name": "id", "col_type": "INTEGER", "primary_key": true },
                { "name": "title", "col_type": "TEXT", "not_null": true },
                { "name": "done", "col_type": "INTEGER", "default": 0 }
            ]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body["name"], "tasks");

    let (status, body) = send(
        &app,
        Method::GET,
        "/api/v1/docs/workspace/tables",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["tables"].as_array().unwrap().len(), 1);

    let (status, row1) = send(
        &app,
        Method::POST,
        "/api/v1/docs/workspace/tables/tasks/rows",
        tok,
        Some(json!({ "title": "First task" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let row_id = row1["id"].as_i64().unwrap();
    assert_eq!(row1["title"], "First task");
    assert_eq!(row1["done"], 0);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/docs/workspace/tables/tasks/rows",
        tok,
        Some(json!({ "title": "Second task" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, list_body) = send(
        &app,
        Method::GET,
        "/api/v1/docs/workspace/tables/tasks/rows?order_by=id&descending=true&limit=1&offset=0",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list_body["rows"].as_array().unwrap().len(), 1);
    assert_eq!(list_body["rows"][0]["title"], "Second task");

    let (status, patched) = send(
        &app,
        Method::PATCH,
        &format!("/api/v1/docs/workspace/tables/tasks/rows/{row_id}"),
        tok,
        Some(json!({ "done": 1 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["done"], 1);

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/v1/docs/workspace/tables/tasks/rows/{row_id}"),
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _) = send(
        &app,
        Method::GET,
        &format!("/api/v1/docs/workspace/tables/tasks/rows/{row_id}"),
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, event) = send(
        &app,
        Method::POST,
        "/api/v1/docs/workspace/events",
        tok,
        Some(json!({
            "source": "email",
            "subject": "receipt",
            "raw_text": "Tea $3.00",
            "payload": { "amount": 3 }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(event["source"], "email");

    let (status, events_body) = send(
        &app,
        Method::GET,
        "/api/v1/docs/workspace/events?subject=receipt",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(events_body["events"].as_array().unwrap().len(), 1);

    let (status, wakeup) = send(
        &app,
        Method::POST,
        "/api/v1/docs/workspace/wakeups",
        tok,
        Some(json!({
            "name": "morning-sync",
            "schedule": "0 8 * * *",
            "directive_text": "Refresh VIEW.mdx",
            "next_run_at": "2026-12-20T08:00:00Z"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let wakeup_id = wakeup["id"].as_str().unwrap().to_string();

    let (status, updated_wakeup) = send(
        &app,
        Method::PATCH,
        &format!("/api/v1/docs/workspace/wakeups/{wakeup_id}"),
        tok,
        Some(json!({ "enabled": false, "next_run_at": null })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated_wakeup["enabled"], false);
    assert!(updated_wakeup["next_run_at"].is_null());

    let (status, wakeups_body) = send(
        &app,
        Method::GET,
        "/api/v1/docs/workspace/wakeups",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(wakeups_body["wakeups"].as_array().unwrap().len(), 1);

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/v1/docs/workspace/wakeups/{wakeup_id}"),
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, minted) = send(
        &app,
        Method::POST,
        "/api/v1/docs/workspace/keys",
        tok,
        Some(json!({ "name": "ci-reader", "scopes": ["read"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let new_key_id = minted["key"]["id"].as_str().unwrap().to_string();
    let new_token = minted["token"].as_str().unwrap().to_string();

    let (status, keys_body) =
        send(&app, Method::GET, "/api/v1/docs/workspace/keys", tok, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(keys_body["keys"].as_array().unwrap().len(), 2);
    assert!(!keys_body.to_string().contains(&new_token));

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/workspace",
        Some(&new_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, revoked) = send(
        &app,
        Method::DELETE,
        &format!("/api/v1/docs/workspace/keys/{new_key_id}"),
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(revoked["revoked_at"].is_string());

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/workspace",
        Some(&new_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn read_sql_http_parameterized_hardening_and_response_cap() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let doc = store.create_doc("analytics", "Analytics", "").unwrap();
    let admin = doc.mint_api_key("admin", &[ApiKeyScope::Admin]).unwrap();
    drop(doc);

    let app = router_with_store(store);
    let tok = Some(admin.token.as_str());
    let dir_str = dir.path().display().to_string();

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/docs/analytics/tables",
        tok,
        Some(json!({
            "name": "metrics",
            "columns": [
                { "name": "id", "col_type": "INTEGER", "primary_key": true },
                { "name": "name", "col_type": "TEXT", "not_null": true },
                { "name": "val", "col_type": "INTEGER", "not_null": true }
            ]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    for (name, val) in [("cpu", 42), ("mem", 80)] {
        let (status, _) = send(
            &app,
            Method::POST,
            "/api/v1/docs/analytics/tables/metrics/rows",
            tok,
            Some(json!({ "name": name, "val": val })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }

    let (status, body) = send(
        &app,
        Method::POST,
        "/api/v1/docs/analytics/sql",
        tok,
        Some(json!({
            "sql": "SELECT name, val FROM metrics WHERE name = ?1 AND val >= ?2",
            "params": ["cpu", 40],
            "max_rows": 5000,
            "timeout_ms": 60000
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["columns"], json!(["name", "val"]));
    assert_eq!(body["rows"], json!([["cpu", 42]]));
    assert_eq!(body["truncated"], false);

    for (sql, expected_statuses) in [
        (
            "INSERT INTO metrics (name, val) VALUES ('x', 1)",
            vec![StatusCode::FORBIDDEN],
        ),
        ("DELETE FROM metrics", vec![StatusCode::FORBIDDEN]),
        (
            "SELECT * FROM _niblet_api_keys",
            vec![StatusCode::FORBIDDEN],
        ),
        (
            "SELECT load_extension('evil')",
            vec![StatusCode::FORBIDDEN, StatusCode::BAD_REQUEST],
        ),
        ("SELECT 1; SELECT 2", vec![StatusCode::BAD_REQUEST]),
        (
            "SELECT 1; DROP TABLE metrics",
            vec![StatusCode::BAD_REQUEST, StatusCode::FORBIDDEN],
        ),
    ] {
        let (status, body) = send(
            &app,
            Method::POST,
            "/api/v1/docs/analytics/sql",
            tok,
            Some(json!({ "sql": sql })),
        )
        .await;
        assert!(
            expected_statuses.contains(&status),
            "unexpected status {status} for {sql}: {body}"
        );
        let serialized = body.to_string();
        assert!(
            !serialized.contains(&dir_str),
            "leaked path in {serialized}"
        );
        assert!(
            !serialized.contains("data.sqlite"),
            "leaked db filename in {serialized}"
        );
    }

    let (status, body) = send(
        &app,
        Method::POST,
        "/api/v1/docs/analytics/sql",
        tok,
        Some(json!({
            "sql": "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 200) SELECT hex(zeroblob(5000)) FROM r",
            "max_rows": 200
        })),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(body["error"].is_string());

    let (status, body) = send(
        &app,
        Method::POST,
        "/api/v1/docs/analytics/sql",
        tok,
        Some(json!({
            "sql": "WITH RECURSIVE inf(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM inf) SELECT COUNT(*) FROM inf",
            "timeout_ms": 50
        })),
    )
    .await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT);
    assert!(body["error"].is_string());
}

#[tokio::test]
async fn delete_doc_invalidates_cached_http_handles() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let doc = store.create_doc("ephemeral", "Ephemeral", "").unwrap();
    let key = doc.mint_api_key("k", &[ApiKeyScope::Read]).unwrap();
    drop(doc);

    let app = router_with_store(Arc::clone(&store));

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/ephemeral",
        Some(&key.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    store.delete_doc("ephemeral").unwrap();

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/ephemeral",
        Some(&key.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let doc2 = store.create_doc("ephemeral", "Reborn", "").unwrap();
    let key2 = doc2.mint_api_key("k2", &[ApiKeyScope::Read]).unwrap();
    drop(doc2);

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/ephemeral",
        Some(&key.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, body) = send(
        &app,
        Method::GET,
        "/api/v1/docs/ephemeral",
        Some(&key2.token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["title"], "Reborn");
}

#[tokio::test]
async fn scoped_dynamic_wakeups_lifecycle_scopes_and_conflicts() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let doc = store.create_doc("runner", "Runner", "").unwrap();
    let read_key = doc.mint_api_key("r", &[ApiKeyScope::Read]).unwrap();
    let write_key = doc.mint_api_key("w", &[ApiKeyScope::Write]).unwrap();
    let rw_key = doc
        .mint_api_key("rw", &[ApiKeyScope::Read, ApiKeyScope::Write])
        .unwrap();
    drop(doc);

    let app = router_with_store(store);
    let r_tok = Some(read_key.token.as_str());
    let w_tok = Some(write_key.token.as_str());
    let rw_tok = Some(rw_key.token.as_str());

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/docs/runner/wakeups",
        rw_tok,
        Some(json!({
            "name": "bad-dynamic",
            "schedule_kind": "dynamic",
            "schedule": "0 9 * * *",
            "directive_text": "nope"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, wakeup) = send(
        &app,
        Method::POST,
        "/api/v1/docs/runner/wakeups",
        w_tok,
        Some(json!({
            "name": "ai-agent-loop",
            "schedule_kind": "dynamic",
            "directive_text": "Decide next wakeup",
            "next_run_at": "2020-01-01T12:00:00Z",
            "max_retries": 2
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let wakeup_id = wakeup["id"].as_str().unwrap().to_string();
    assert_eq!(wakeup["schedule_kind"], "dynamic");
    assert!(wakeup["schedule"].is_null());

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/runner/wakeups/due",
        rw_tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/docs/runner/wakeups/due",
        r_tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, due) = send(
        &app,
        Method::POST,
        "/api/v1/docs/runner/wakeups/due",
        w_tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(due["wakeups"].as_array().unwrap().len(), 1);
    assert_eq!(due["wakeups"][0]["id"], wakeup_id);

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeups/{wakeup_id}/claim"),
        r_tok,
        Some(json!({ "lease_seconds": 60 })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeups/{wakeup_id}/claim"),
        w_tok,
        Some(json!({ "lease_seconds": i64::MAX })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, run1) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeups/{wakeup_id}/claim"),
        w_tok,
        Some(json!({ "lease_seconds": 60 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let run1_id = run1["id"].as_str().unwrap().to_string();
    assert_eq!(run1["status"], "running");
    assert_eq!(run1["attempt"], 1);

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeups/{wakeup_id}/claim"),
        w_tok,
        Some(json!({ "lease_seconds": 60 })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, _) = send(
        &app,
        Method::PATCH,
        &format!("/api/v1/docs/runner/wakeups/{wakeup_id}"),
        w_tok,
        Some(json!({ "next_run_at": "2099-01-01T00:00:00Z" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeup-runs/{run1_id}/fail"),
        r_tok,
        Some(json!({ "error": "forbidden" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, failed) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeup-runs/{run1_id}/fail"),
        w_tok,
        Some(json!({
            "error": "transient error",
            "retry_at": "2020-01-01T12:05:00Z"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(failed["status"], "failed");

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeup-runs/{run1_id}/complete"),
        w_tok,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, run2) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeups/{wakeup_id}/claim"),
        rw_tok,
        Some(json!({ "lease_seconds": 60 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let run2_id = run2["id"].as_str().unwrap().to_string();
    assert_eq!(run2["attempt"], 2);

    let (status, completed) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeup-runs/{run2_id}/complete"),
        rw_tok,
        Some(json!({
            "next_run_at": "2099-01-01T09:00:00Z"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(completed["status"], "succeeded");
    assert_eq!(completed["next_run_at_set"], "2099-01-01T09:00:00.000Z");

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeups/{wakeup_id}/claim"),
        w_tok,
        Some(json!({ "lease_seconds": 60 })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, cron_w) = send(
        &app,
        Method::POST,
        "/api/v1/docs/runner/wakeups",
        w_tok,
        Some(json!({
            "name": "cron-job",
            "schedule_kind": "cron",
            "schedule": "0 9 * * *",
            "directive_text": "Daily cron",
            "next_run_at": "2020-01-01T09:00:00Z"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let cron_id = cron_w["id"].as_str().unwrap().to_string();

    let (status, cron_run) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeups/{cron_id}/claim"),
        w_tok,
        Some(json!({ "lease_seconds": 60 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let cron_run_id = cron_run["id"].as_str().unwrap().to_string();

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeup-runs/{cron_run_id}/complete"),
        w_tok,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/v1/docs/runner/wakeup-runs/{cron_run_id}/complete"),
        w_tok,
        Some(json!({ "next_run_at": "2099-01-02T09:00:00Z" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = send(
        &app,
        Method::GET,
        &format!("/api/v1/docs/runner/wakeups/{wakeup_id}/runs"),
        w_tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, runs) = send(
        &app,
        Method::GET,
        &format!("/api/v1/docs/runner/wakeups/{wakeup_id}/runs?limit=5"),
        r_tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list = runs["runs"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["id"], run2_id);
    assert_eq!(list[1]["id"], run1_id);

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/runner/wakeups/missing-id/runs",
        r_tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
