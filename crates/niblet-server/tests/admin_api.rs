use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use niblet_core::{ColumnDef, ColumnType, NewEvent, Store, TableDef};
use niblet_server::{
    AdminAuthConfig, MAX_SQL_ROWS, router_with_store, router_with_store_and_admin_auth,
    validate_bind_for_admin_auth,
};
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
async fn admin_api_fails_closed_by_default() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let app = router_with_store(store);

    let (status, body) = send(&app, Method::GET, "/api/v1/admin/docs", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "unauthorized");

    let (status, body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs",
        Some("any-token"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "unauthorized");

    let (status, body) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs",
        None,
        Some(json!({ "slug": "demo", "title": "Demo" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body["error"].is_string());

    let (status, body) = send(&app, Method::GET, "/healthz", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
}

#[tokio::test]
async fn admin_token_auth_enforces_constant_time_bearer_token() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let auth = AdminAuthConfig::from_token("operator-secret-123");
    let app = router_with_store_and_admin_auth(store, auth);

    let (status, body) = send(&app, Method::GET, "/api/v1/admin/docs", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body["error"].is_string());

    let req_bad_scheme = Request::builder()
        .uri("/api/v1/admin/docs")
        .header(header::AUTHORIZATION, "Basic dXNlcjpwYXNz")
        .body(Body::empty())
        .unwrap();
    let resp = app.clone().oneshot(req_bad_scheme).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    for bad in ["wrong", "operator-secret-124", "operator-secret-1234", ""] {
        let (status, body) = send(&app, Method::GET, "/api/v1/admin/docs", Some(bad), None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(body["error"].is_string());
    }

    let (status, body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs",
        Some("operator-secret-123"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["docs"], json!([]));
}

#[tokio::test]
async fn admin_dev_insecure_mode_allows_unauthenticated_access() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let app = router_with_store_and_admin_auth(store, AdminAuthConfig::DevInsecure);

    let (status, body) = send(&app, Method::GET, "/api/v1/admin/docs", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["docs"], json!([]));

    let (status, created) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs",
        None,
        Some(json!({ "slug": "local-dev", "title": "Local Dev" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["slug"], "local-dev");
    assert_eq!(created["description"], "");
}

#[tokio::test]
async fn admin_full_round_trip_and_delete_cache_invalidation() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let auth = AdminAuthConfig::from_token("op-token");
    let app = router_with_store_and_admin_auth(Arc::clone(&store), auth);
    let tok = Some("op-token");

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs",
        tok,
        Some(json!({ "slug": "notes", "title": "   " })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, created) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs",
        tok,
        Some(json!({
            "slug": "notes",
            "title": "Field Notes",
            "description": "Research log"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["slug"], "notes");
    assert_eq!(created["title"], "Field Notes");
    assert_eq!(created["description"], "Research log");

    let (status, docs_body) = send(&app, Method::GET, "/api/v1/admin/docs", tok, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(docs_body["docs"].as_array().unwrap().len(), 1);
    assert_eq!(docs_body["docs"][0]["slug"], "notes");

    let (status, summary) = send(&app, Method::GET, "/api/v1/admin/docs/notes", tok, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(summary["title"], "Field Notes");

    let (status, _) = send(&app, Method::GET, "/api/v1/admin/docs/missing", tok, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, files_body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/notes/files",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        files_body["files"],
        json!(["README.md", "SOUL.md", "VIEW.mdx"])
    );

    let (status, write_body) = send(
        &app,
        Method::PUT,
        "/api/v1/admin/docs/notes/files/journal/day-1.md",
        tok,
        Some(json!({ "content": "# Day 1\n\nObserved progress.\n" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(write_body["path"], "journal/day-1.md");

    let (status, read_body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/notes/files/journal/day-1.md",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read_body["content"], "# Day 1\n\nObserved progress.\n");

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/notes/files/data.sqlite",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    {
        let doc = store.open_cached("notes").unwrap();
        doc.create_table(&TableDef {
            name: "entries".to_string(),
            columns: vec![
                ColumnDef::new("id", ColumnType::Integer).primary_key(),
                ColumnDef::new("topic", ColumnType::Text).not_null(),
            ],
        })
        .unwrap();
        for topic in ["alpha", "beta", "gamma"] {
            let mut row = std::collections::BTreeMap::new();
            row.insert("topic".to_string(), json!(topic));
            doc.insert_row("entries", &row).unwrap();
        }
        doc.append_event(NewEvent {
            source: "cli".to_string(),
            subject: "sync".to_string(),
            raw_text: "First event".to_string(),
            payload: Some(json!({ "ok": true })),
            ..Default::default()
        })
        .unwrap();
        doc.append_event(NewEvent {
            source: "cli".to_string(),
            subject: "sync".to_string(),
            raw_text: "Second event".to_string(),
            payload: Some(json!({ "n": 2 })),
            ..Default::default()
        })
        .unwrap();
    }

    let (status, tables_body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/notes/tables",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let table_names: Vec<&str> = tables_body["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(table_names.contains(&"entries"));
    assert!(table_names.contains(&"_niblet_meta"));
    assert!(table_names.contains(&"_niblet_events"));

    let (status, custom_only) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/notes/tables?include_internal=false",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(custom_only["tables"].as_array().unwrap().len(), 1);
    assert_eq!(custom_only["tables"][0]["name"], "entries");

    let (status, rows_body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/notes/tables/entries/rows?limit=2&offset=1",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let rows = rows_body["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["topic"], "beta");
    assert_eq!(rows[1]["topic"], "gamma");

    let (status, meta_rows) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/notes/tables/_niblet_meta/rows?limit=5",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(meta_rows["rows"][0]["slug"], "notes");

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/notes/tables/_niblet_api_keys/rows",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, sql_body) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs/notes/sql",
        tok,
        Some(json!({
            "sql": "SELECT topic FROM entries ORDER BY id ASC",
            "max_rows": 2
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sql_body["columns"], json!(["topic"]));
    assert_eq!(sql_body["rows"], json!([["alpha"], ["beta"]]));
    assert_eq!(sql_body["truncated"], true);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs/notes/sql",
        tok,
        Some(json!({ "sql": "DELETE FROM entries" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs/notes/sql",
        tok,
        Some(json!({ "sql": "SELECT * FROM _niblet_api_keys" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, events_body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/notes/events?limit=1",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(events_body["events"].as_array().unwrap().len(), 1);
    assert_eq!(events_body["events"][0]["raw_text"], "First event");

    let (status, wakeup) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs/notes/wakeups",
        tok,
        Some(json!({
            "name": "daily-summary",
            "schedule": "0 9 * * *",
            "directive_text": "Summarize notes"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let wakeup_id = wakeup["id"].as_str().unwrap().to_string();
    assert_eq!(wakeup["enabled"], true);

    let (status, wakeups_body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/notes/wakeups",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(wakeups_body["wakeups"].as_array().unwrap().len(), 1);

    let (status, patched_wakeup) = send(
        &app,
        Method::PATCH,
        &format!("/api/v1/admin/docs/notes/wakeups/{wakeup_id}"),
        tok,
        Some(json!({
            "enabled": false,
            "schedule": "30 9 * * *"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched_wakeup["enabled"], false);
    assert_eq!(patched_wakeup["schedule"], "30 9 * * *");

    let (status, _) = send(
        &app,
        Method::DELETE,
        &format!("/api/v1/admin/docs/notes/wakeups/{wakeup_id}"),
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, minted) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs/notes/keys",
        tok,
        Some(json!({ "name": "agent", "scopes": ["read", "sql"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let key_id = minted["key"]["id"].as_str().unwrap().to_string();
    let key_token = minted["token"].as_str().unwrap().to_string();

    let (status, keys_body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/notes/keys",
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(keys_body["keys"].as_array().unwrap().len(), 1);
    assert!(!keys_body.to_string().contains(&key_token));

    let (status, scoped_doc) = send(
        &app,
        Method::GET,
        "/api/v1/docs/notes",
        Some(&key_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(scoped_doc["slug"], "notes");

    let (status, revoked) = send(
        &app,
        Method::DELETE,
        &format!("/api/v1/admin/docs/notes/keys/{key_id}"),
        tok,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(revoked["revoked_at"].is_string());

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/notes",
        Some(&key_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, active_key) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs/notes/keys",
        tok,
        Some(json!({ "name": "before-delete", "scopes": ["read"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let old_token = active_key["token"].as_str().unwrap().to_string();

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/notes",
        Some(&old_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = send(&app, Method::DELETE, "/api/v1/admin/docs/notes", tok, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/notes",
        Some(&old_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = send(&app, Method::GET, "/api/v1/admin/docs/notes", tok, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs",
        tok,
        Some(json!({ "slug": "notes", "title": "Reborn" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/docs/notes",
        Some(&old_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

async fn send_with_headers(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    extra_headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    for &(name, value) in extra_headers {
        builder = builder.header(name, value);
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
async fn admin_put_file_if_none_match_prevents_overwrite() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let app = router_with_store_and_admin_auth(store, AdminAuthConfig::DevInsecure);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs",
        None,
        Some(json!({ "slug": "docs-test", "title": "Docs Test" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, created) = send_with_headers(
        &app,
        Method::PUT,
        "/api/v1/admin/docs/docs-test/files/notes/fresh.md",
        None,
        &[("If-None-Match", "*")],
        Some(json!({ "content": "# Fresh\n" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["path"], "notes/fresh.md");

    let (status, conflict) = send_with_headers(
        &app,
        Method::PUT,
        "/api/v1/admin/docs/docs-test/files/notes/fresh.md",
        None,
        &[("If-None-Match", "*")],
        Some(json!({ "content": "# Overwritten\n" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["error"], "file already exists");

    let (status, conflict_default) = send_with_headers(
        &app,
        Method::PUT,
        "/api/v1/admin/docs/docs-test/files/README.md",
        None,
        &[("If-None-Match", "*")],
        Some(json!({ "content": "# Clobber\n" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict_default["error"], "file already exists");

    let (status, read_body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/docs-test/files/notes/fresh.md",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read_body["content"], "# Fresh\n");
}

#[tokio::test]
async fn admin_duplicate_slug_returns_conflict() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let app = router_with_store_and_admin_auth(store, AdminAuthConfig::DevInsecure);

    let payload = json!({ "slug": "dup-doc", "title": "First" });
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs",
        None,
        Some(payload.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, body) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs",
        None,
        Some(payload),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].is_string());
}

#[tokio::test]
async fn admin_rejects_encoded_path_traversal() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let app = router_with_store_and_admin_auth(store, AdminAuthConfig::DevInsecure);

    let (status, _) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs",
        None,
        Some(json!({ "slug": "safe-doc", "title": "Safe Doc" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/safe-doc/files/%2e%2e/escape.md",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send(
        &app,
        Method::PUT,
        "/api/v1/admin/docs/safe-doc/files/%2e%2e/escape.md",
        None,
        Some(json!({ "content": "# Nope\n" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn admin_events_descending_returns_newest_first() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let app = router_with_store_and_admin_auth(Arc::clone(&store), AdminAuthConfig::DevInsecure);

    let doc = store.create_doc("ev-doc", "Events", "").unwrap();
    doc.append_event(NewEvent {
        captured_at: Some("2026-01-01T00:00:01Z".to_string()),
        source: "cli".to_string(),
        subject: "log".to_string(),
        raw_text: "oldest".to_string(),
        ..Default::default()
    })
    .unwrap();
    doc.append_event(NewEvent {
        captured_at: Some("2026-01-01T00:00:02Z".to_string()),
        source: "cli".to_string(),
        subject: "log".to_string(),
        raw_text: "middle".to_string(),
        ..Default::default()
    })
    .unwrap();
    doc.append_event(NewEvent {
        captured_at: Some("2026-01-01T00:00:03Z".to_string()),
        source: "cli".to_string(),
        subject: "log".to_string(),
        raw_text: "newest".to_string(),
        ..Default::default()
    })
    .unwrap();

    let (status, desc_body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/ev-doc/events?descending=true&limit=2",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let desc_events = desc_body["events"].as_array().unwrap();
    assert_eq!(desc_events.len(), 2);
    assert_eq!(desc_events[0]["raw_text"], "newest");
    assert_eq!(desc_events[1]["raw_text"], "middle");

    let (status, asc_body) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/ev-doc/events?limit=2",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let asc_events = asc_body["events"].as_array().unwrap();
    assert_eq!(asc_events.len(), 2);
    assert_eq!(asc_events[0]["raw_text"], "oldest");
    assert_eq!(asc_events[1]["raw_text"], "middle");
}

#[tokio::test]
async fn admin_sql_clamps_max_rows_above_limit() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let app = router_with_store_and_admin_auth(Arc::clone(&store), AdminAuthConfig::DevInsecure);
    store.create_doc("sql-clamp", "SQL Clamp", "").unwrap();

    let total_rows = MAX_SQL_ROWS + 5;
    let query = format!(
        "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < {total_rows}) SELECT x FROM cnt"
    );

    let (status, body) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs/sql-clamp/sql",
        None,
        Some(json!({
            "sql": query,
            "max_rows": MAX_SQL_ROWS + 500
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["rows"].as_array().unwrap().len(), MAX_SQL_ROWS);
    assert_eq!(body["truncated"], true);
}

#[test]
fn dev_insecure_loopback_validation_rules() {
    assert!(validate_bind_for_admin_auth("0.0.0.0:8787", &AdminAuthConfig::DevInsecure).is_err());
    assert!(validate_bind_for_admin_auth("[::]:8787", &AdminAuthConfig::DevInsecure).is_err());
    assert!(validate_bind_for_admin_auth("127.0.0.1:8787", &AdminAuthConfig::DevInsecure).is_ok());
    assert!(validate_bind_for_admin_auth("[::1]:8787", &AdminAuthConfig::DevInsecure).is_ok());
    assert!(validate_bind_for_admin_auth("localhost:8787", &AdminAuthConfig::DevInsecure).is_ok());
    assert!(
        validate_bind_for_admin_auth("0.0.0.0:8787", &AdminAuthConfig::from_token("tok")).is_ok()
    );
}

#[tokio::test]
async fn admin_dynamic_wakeup_lifecycle_and_runs_table_inspection() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path()).unwrap());
    let app = router_with_store_and_admin_auth(Arc::clone(&store), AdminAuthConfig::DevInsecure);

    store.create_doc("ops", "Ops", "").unwrap();

    let (status, wakeup) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs/ops/wakeups",
        None,
        Some(json!({
            "name": "check-reminders",
            "schedule_kind": "dynamic",
            "directive_text": "Check reminders and reschedule",
            "next_run_at": "2020-01-01T09:00:00Z",
            "max_retries": 2
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let wakeup_id = wakeup["id"].as_str().unwrap().to_string();

    let (status, _) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/ops/wakeups/due",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);

    let (status, due) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs/ops/wakeups/due",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(due["wakeups"].as_array().unwrap().len(), 1);

    let (status, run1) = send(
        &app,
        Method::POST,
        &format!("/api/v1/admin/docs/ops/wakeups/{wakeup_id}/claim"),
        None,
        Some(json!({ "lease_seconds": 30 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let run1_id = run1["id"].as_str().unwrap().to_string();

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/v1/admin/docs/ops/wakeups/{wakeup_id}/claim"),
        None,
        Some(json!({ "lease_seconds": 30 })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, failed) = send(
        &app,
        Method::POST,
        &format!("/api/v1/admin/docs/ops/wakeup-runs/{run1_id}/fail"),
        None,
        Some(json!({
            "error": "network hiccup",
            "retry_at": "2020-01-01T09:02:00Z"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(failed["status"], "failed");

    let (status, run2) = send(
        &app,
        Method::POST,
        &format!("/api/v1/admin/docs/ops/wakeups/{wakeup_id}/claim"),
        None,
        Some(json!({ "lease_seconds": 60 })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let run2_id = run2["id"].as_str().unwrap().to_string();

    let (status, completed) = send(
        &app,
        Method::POST,
        &format!("/api/v1/admin/docs/ops/wakeup-runs/{run2_id}/complete"),
        None,
        Some(json!({
            "next_run_at": "2099-01-01T18:00:00Z"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(completed["status"], "succeeded");

    let (status, due_after) = send(
        &app,
        Method::POST,
        "/api/v1/admin/docs/ops/wakeups/due",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(due_after["wakeups"].as_array().unwrap().is_empty());

    let (status, _) = send(
        &app,
        Method::POST,
        &format!("/api/v1/admin/docs/ops/wakeups/{wakeup_id}/claim"),
        None,
        Some(json!({ "lease_seconds": 60 })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, runs) = send(
        &app,
        Method::GET,
        &format!("/api/v1/admin/docs/ops/wakeups/{wakeup_id}/runs"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(runs["runs"].as_array().unwrap().len(), 2);

    let (status, table_rows) = send(
        &app,
        Method::GET,
        "/api/v1/admin/docs/ops/tables/_niblet_wakeup_runs/rows?limit=10",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(table_rows["rows"].as_array().unwrap().len(), 2);
}
