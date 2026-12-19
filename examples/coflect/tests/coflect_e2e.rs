use std::sync::Arc;

use axum::http::{Method, StatusCode};
use coflect_example::{
    BLOOD_PRESSURE_SLUG, BP_SUMMARY_SQL, DEMO_KEY_NAME, INBOX_TRIAGE_SLUG, MEDICATIONS_SLUG,
    MEDS_SUMMARY_SQL, SeedOptions, TRIAGE_SUMMARY_SQL, seed_coflect, send_http,
};
use niblet_core::{ApiKeyScope, ColumnDef, ColumnType, NewEvent, Row, RowQuery, Store, TableDef};
use niblet_server::router_with_store;
use serde_json::json;
use tempfile::tempdir;

#[tokio::test]
async fn coflect_end_to_end_mcp_scoped_http_isolation_and_sql() {
    let dir = tempdir().unwrap();
    let report = seed_coflect(dir.path(), SeedOptions::default())
        .await
        .unwrap();

    assert_eq!(report.docs.len(), 3);
    for doc in &report.docs {
        assert!(doc.created, "expected {} to be newly created", doc.slug);
        let token = doc.minted_token.as_deref().unwrap();
        assert!(token.starts_with("nbl_"));
    }

    let bp_tok = report.token_for(BLOOD_PRESSURE_SLUG).unwrap();
    let meds_tok = report.token_for(MEDICATIONS_SLUG).unwrap();
    let triage_tok = report.token_for(INBOX_TRIAGE_SLUG).unwrap();

    assert_eq!(
        report.summaries.blood_pressure["rows"],
        json!([[2, 130.5, 79.0, 70.0]])
    );
    assert_eq!(
        report.summaries.medications["rows"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        report.summaries.inbox_triage["rows"],
        json!([["blood-pressure", 2, 0.98], ["medications", 2, 0.95]])
    );

    let store = Arc::new(Store::open(dir.path()).unwrap());
    let app = router_with_store(Arc::clone(&store));

    let (status, soul) = send_http(
        &app,
        Method::GET,
        "/api/v1/docs/blood-pressure/files/SOUL.md",
        Some(bp_tok),
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert!(soul["content"].as_str().unwrap().contains("133 over 76"));

    let (status, bp_wakeups) = send_http(
        &app,
        Method::GET,
        "/api/v1/docs/blood-pressure/wakeups",
        Some(bp_tok),
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bp_wakeups["wakeups"][0]["name"], "weekly-bp-check");
    assert_eq!(bp_wakeups["wakeups"][0]["schedule"], "0 9 * * 1");

    let (status, meds_wakeups) = send_http(
        &app,
        Method::GET,
        "/api/v1/docs/medications/wakeups",
        Some(meds_tok),
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(meds_wakeups["wakeups"][0]["name"], "daily-med-review");

    let (status, bp_events) = send_http(
        &app,
        Method::GET,
        "/api/v1/docs/blood-pressure/events",
        Some(bp_tok),
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bp_events["events"].as_array().unwrap().len(), 2);

    let (status, meds_events) = send_http(
        &app,
        Method::GET,
        "/api/v1/docs/medications/events",
        Some(meds_tok),
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(meds_events["events"].as_array().unwrap().len(), 2);

    let (status, triage_events) = send_http(
        &app,
        Method::GET,
        "/api/v1/docs/inbox-triage/events",
        Some(triage_tok),
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(triage_events["events"].as_array().unwrap().len(), 4);

    for (method, uri, body) in [
        (Method::GET, "/api/v1/docs/medications", None),
        (
            Method::POST,
            "/api/v1/docs/medications/tables/doses/rows",
            Some(json!({
                "taken_at": "2026-12-19T20:00:00Z",
                "medication": "Aspirin",
                "dosage": "81mg"
            })),
        ),
        (
            Method::POST,
            "/api/v1/docs/medications/sql",
            Some(json!({ "sql": MEDS_SUMMARY_SQL })),
        ),
    ] {
        let (status, _) = send_http(&app, method, uri, Some(bp_tok), body)
            .await
            .unwrap();
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "blood-pressure key must be rejected on {uri}"
        );
    }

    let (status, _) = send_http(
        &app,
        Method::GET,
        "/api/v1/docs/inbox-triage/tables/routes/rows",
        Some(meds_tok),
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = send_http(
        &app,
        Method::POST,
        "/api/v1/docs/blood-pressure/sql",
        Some(bp_tok),
        Some(json!({ "sql": "DELETE FROM readings" })),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = send_http(
        &app,
        Method::POST,
        "/api/v1/docs/blood-pressure/sql",
        Some(bp_tok),
        Some(json!({ "sql": "SELECT * FROM _niblet_api_keys" })),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, sql_bp) = send_http(
        &app,
        Method::POST,
        "/api/v1/docs/blood-pressure/sql",
        Some(bp_tok),
        Some(json!({ "sql": BP_SUMMARY_SQL })),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sql_bp["rows"], json!([[2, 130.5, 79.0, 70.0]]));

    let (status, sql_triage) = send_http(
        &app,
        Method::POST,
        "/api/v1/docs/inbox-triage/sql",
        Some(triage_tok),
        Some(json!({ "sql": TRIAGE_SUMMARY_SQL })),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        sql_triage["rows"],
        json!([["blood-pressure", 2, 0.98], ["medications", 2, 0.95]])
    );
}

#[tokio::test]
async fn coflect_seed_is_idempotent() {
    let dir = tempdir().unwrap();

    let first = seed_coflect(dir.path(), SeedOptions::default())
        .await
        .unwrap();
    assert!(first.docs.iter().all(|d| d.created));
    assert!(first.docs.iter().all(|d| d.minted_token.is_some()));

    let second = seed_coflect(dir.path(), SeedOptions::default())
        .await
        .unwrap();
    assert!(second.docs.iter().all(|d| !d.created));
    assert!(second.docs.iter().all(|d| d.rows_inserted == 0));
    assert!(second.docs.iter().all(|d| d.events_appended == 0));
    assert!(second.docs.iter().all(|d| d.minted_token.is_none()));
    assert_eq!(
        second.summaries.blood_pressure,
        first.summaries.blood_pressure
    );
    assert_eq!(second.summaries.medications, first.summaries.medications);
    assert_eq!(second.summaries.inbox_triage, first.summaries.inbox_triage);

    let store = Store::open(dir.path()).unwrap();
    for (slug, table, expected_rows, expected_events) in [
        (BLOOD_PRESSURE_SLUG, "readings", 2, 2),
        (MEDICATIONS_SLUG, "doses", 3, 2),
        (INBOX_TRIAGE_SLUG, "routes", 4, 4),
    ] {
        let doc = store.open_doc(slug).unwrap();
        let rows = doc
            .read_sql(&format!("SELECT COUNT(*) FROM \"{table}\""), None)
            .unwrap();
        assert_eq!(rows.rows[0][0], json!(expected_rows));

        let events = doc.list_events(&Default::default()).unwrap();
        assert_eq!(events.len(), expected_events);

        let keys = doc.list_api_keys().unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].name, DEMO_KEY_NAME);
    }

    let third = seed_coflect(dir.path(), SeedOptions { mint_keys: true })
        .await
        .unwrap();
    assert!(third.docs.iter().all(|d| !d.created));
    assert!(third.docs.iter().all(|d| d.rows_inserted == 0));
    assert!(third.docs.iter().all(|d| d.minted_token.is_some()));

    for slug in [BLOOD_PRESSURE_SLUG, MEDICATIONS_SLUG, INBOX_TRIAGE_SLUG] {
        let doc = store.open_doc(slug).unwrap();
        let keys = doc.list_api_keys().unwrap();
        assert_eq!(keys.len(), 2);
        let active: Vec<_> = keys.iter().filter(|k| k.revoked_at.is_none()).collect();
        assert_eq!(active.len(), 1);
    }
}

#[tokio::test]
async fn coflect_seed_repairs_interrupted_seed_without_duplicates() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();

    store
        .create_doc(BLOOD_PRESSURE_SLUG, "Custom BP Title", "Placeholder")
        .unwrap();

    let custom_meds_soul = "# Medications — Custom User Soul\n\nKeep my edits.\n";
    let meds_doc = store
        .create_doc(MEDICATIONS_SLUG, "Medications", "Custom description")
        .unwrap();
    meds_doc.write_file("SOUL.md", custom_meds_soul).unwrap();
    meds_doc
        .create_table(&TableDef {
            name: "doses".to_string(),
            columns: vec![
                ColumnDef::new("id", ColumnType::Integer).primary_key(),
                ColumnDef::new("taken_at", ColumnType::Text).not_null(),
                ColumnDef::new("medication", ColumnType::Text).not_null(),
                ColumnDef::new("dosage", ColumnType::Text).not_null(),
                ColumnDef::new("notes", ColumnType::Text),
            ],
        })
        .unwrap();
    let old_meds_key = meds_doc
        .mint_api_key(
            DEMO_KEY_NAME,
            &[ApiKeyScope::Read, ApiKeyScope::Write, ApiKeyScope::Sql],
        )
        .unwrap();
    meds_doc
        .append_event(NewEvent {
            captured_at: Some("2026-12-19T08:15:00Z".to_string()),
            effective_at: None,
            source: "text".to_string(),
            subject: "dose".to_string(),
            raw_text: "took Adderall 10mg and lisinopril 10mg".to_string(),
            payload: Some(json!({ "routed_by": "coflect-router", "confidence": 0.97 })),
        })
        .unwrap();
    let mut partial_row = Row::new();
    partial_row.insert("taken_at".to_string(), json!("2026-12-19T08:15:00Z"));
    partial_row.insert("medication".to_string(), json!("Adderall"));
    partial_row.insert("dosage".to_string(), json!("10mg"));
    partial_row.insert("notes".to_string(), json!("morning dose"));
    meds_doc.insert_row("doses", &partial_row).unwrap();

    let first = seed_coflect(dir.path(), SeedOptions::default())
        .await
        .unwrap();

    let bp_status = first
        .docs
        .iter()
        .find(|d| d.slug == BLOOD_PRESSURE_SLUG)
        .unwrap();
    assert!(!bp_status.created);
    assert_eq!(bp_status.events_appended, 2);
    assert_eq!(bp_status.rows_inserted, 2);
    assert!(bp_status.minted_token.is_some());

    let meds_status = first
        .docs
        .iter()
        .find(|d| d.slug == MEDICATIONS_SLUG)
        .unwrap();
    assert!(!meds_status.created);
    assert_eq!(meds_status.events_appended, 1);
    assert_eq!(meds_status.rows_inserted, 2);
    assert!(meds_status.minted_token.is_some());

    let triage_status = first
        .docs
        .iter()
        .find(|d| d.slug == INBOX_TRIAGE_SLUG)
        .unwrap();
    assert!(triage_status.created);
    assert_eq!(triage_status.events_appended, 4);
    assert_eq!(triage_status.rows_inserted, 4);

    let bp_doc = store.open_doc(BLOOD_PRESSURE_SLUG).unwrap();
    assert!(bp_doc.read_file("SOUL.md").unwrap().contains("133 over 76"));
    assert!(
        bp_doc
            .read_file("VIEW.mdx")
            .unwrap()
            .contains("Sample Summary")
    );

    let meds_doc = store.open_doc(MEDICATIONS_SLUG).unwrap();
    assert_eq!(meds_doc.read_file("SOUL.md").unwrap(), custom_meds_soul);
    assert!(
        meds_doc
            .read_file("VIEW.mdx")
            .unwrap()
            .contains("Sample Summary")
    );
    let meds_keys = meds_doc.list_api_keys().unwrap();
    assert_eq!(meds_keys.len(), 2);
    assert_eq!(
        meds_keys.iter().filter(|k| k.revoked_at.is_none()).count(),
        1
    );
    assert!(
        meds_keys
            .iter()
            .any(|k| k.id == old_meds_key.key.id && k.revoked_at.is_some())
    );

    let triage_doc = store.open_doc(INBOX_TRIAGE_SLUG).unwrap();
    let existing_routes = triage_doc
        .query_rows("routes", &RowQuery::default())
        .unwrap();
    let deleted_id = existing_routes[0].get("id").unwrap().clone();
    triage_doc.delete_row("routes", deleted_id).unwrap();

    let second = seed_coflect(dir.path(), SeedOptions::default())
        .await
        .unwrap();
    for doc in &second.docs {
        assert!(!doc.created);
        if doc.slug == INBOX_TRIAGE_SLUG {
            assert_eq!(doc.events_appended, 0);
            assert_eq!(doc.rows_inserted, 1);
            assert!(doc.minted_token.is_some());
        } else {
            assert_eq!(doc.events_appended, 0);
            assert_eq!(doc.rows_inserted, 0);
            assert!(doc.minted_token.is_none());
        }
    }

    assert_eq!(
        second.summaries.blood_pressure["rows"],
        json!([[2, 130.5, 79.0, 70.0]])
    );
    assert_eq!(
        second.summaries.medications["rows"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        second.summaries.inbox_triage["rows"],
        json!([["blood-pressure", 2, 0.98], ["medications", 2, 0.95]])
    );

    for (slug, table, expected_rows, expected_events) in [
        (BLOOD_PRESSURE_SLUG, "readings", 2, 2),
        (MEDICATIONS_SLUG, "doses", 3, 2),
        (INBOX_TRIAGE_SLUG, "routes", 4, 4),
    ] {
        let doc = store.open_doc(slug).unwrap();
        let count = doc
            .read_sql(&format!("SELECT COUNT(*) FROM \"{table}\""), None)
            .unwrap();
        assert_eq!(count.rows[0][0], json!(expected_rows));
        assert_eq!(
            doc.list_events(&Default::default()).unwrap().len(),
            expected_events
        );
        let active_keys = doc
            .list_api_keys()
            .unwrap()
            .into_iter()
            .filter(|k| k.revoked_at.is_none())
            .count();
        assert_eq!(active_keys, 1);
    }
}
