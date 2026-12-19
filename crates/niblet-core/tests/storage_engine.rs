use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::time::Duration;

use niblet_core::{
    CURRENT_SCHEMA_VERSION, ColumnDef, ColumnType, DB_FILE, DEFAULT_MAX_RETRIES, Error, EventQuery,
    FilterOp, NewEvent, NewWakeup, README_FILE, Row, RowFilter, RowQuery, SOUL_FILE, ScheduleKind,
    SmartDoc, Store, TableDef, UpdateWakeup, VIEW_FILE, validate_identifier, validate_slug,
};
use serde_json::{Value, json};
use tempfile::tempdir;

fn assert_send_sync<T: Send + Sync>() {}

fn make_row(pairs: &[(&str, Value)]) -> Row {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

#[test]
fn store_and_smart_doc_are_send_and_sync() {
    assert_send_sync::<Store>();
    assert_send_sync::<SmartDoc>();
}

#[test]
fn store_doc_lifecycle_create_list_open_delete() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path().join("data")).unwrap();

    assert!(store.list_docs().unwrap().is_empty());

    let doc_b = store
        .create_doc("zebra-notes", "Zebra Notes", "Tracks zebra sightings")
        .unwrap();
    assert_eq!(doc_b.slug(), "zebra-notes");
    assert_eq!(doc_b.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);

    let meta_b = doc_b.metadata().unwrap();
    assert_eq!(meta_b.slug, "zebra-notes");
    assert_eq!(meta_b.title, "Zebra Notes");
    assert_eq!(meta_b.description, "Tracks zebra sightings");
    assert_eq!(meta_b.schema_version, CURRENT_SCHEMA_VERSION);

    let _doc_a = store
        .create_doc("alpha", "Alpha", "First alphabetically")
        .unwrap();

    let dup_err = store
        .create_doc("alpha", "Duplicate", "Should fail")
        .err()
        .expect("duplicate slug should fail");
    assert!(matches!(dup_err, Error::DocAlreadyExists(s) if s == "alpha"));

    let docs = store.list_docs().unwrap();
    let slugs: Vec<&str> = docs.iter().map(|d| d.slug.as_str()).collect();
    assert_eq!(slugs, vec!["alpha", "zebra-notes"]);

    let reopened = store.open_doc("zebra-notes").unwrap();
    assert_eq!(reopened.metadata().unwrap().title, "Zebra Notes");

    let missing_err = store
        .open_doc("does-not-exist")
        .err()
        .expect("missing doc should fail");
    assert!(matches!(missing_err, Error::DocNotFound(s) if s == "does-not-exist"));

    store.delete_doc("alpha").unwrap();
    let remaining: Vec<String> = store
        .list_docs()
        .unwrap()
        .into_iter()
        .map(|d| d.slug)
        .collect();
    assert_eq!(remaining, vec!["zebra-notes"]);

    let del_missing = store.delete_doc("alpha").unwrap_err();
    assert!(matches!(del_missing, Error::DocNotFound(s) if s == "alpha"));
}

#[test]
fn slug_validation_and_path_traversal_rejection() {
    for valid in ["a", "0", "my-doc", "a1-b2-c3", &"a".repeat(64)] {
        assert!(validate_slug(valid).is_ok(), "expected valid slug: {valid}");
    }

    let long_slug = "a".repeat(65);
    let invalid_slugs = [
        "",
        "-leading",
        "trailing-",
        "double--hyphen",
        "UpperCase",
        "under_score",
        "has space",
        ".",
        "..",
        "../escape",
        "a/b",
        "a\\b",
        "foo.bar",
        &long_slug,
    ];

    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    for bad in invalid_slugs {
        assert!(
            matches!(validate_slug(bad), Err(Error::InvalidSlug(_))),
            "expected invalid slug: {bad}"
        );
        assert!(matches!(
            store.create_doc(bad, "T", "D"),
            Err(Error::InvalidSlug(_))
        ));
        assert!(matches!(store.open_doc(bad), Err(Error::InvalidSlug(_))));
        assert!(matches!(store.delete_doc(bad), Err(Error::InvalidSlug(_))));
    }
}

#[test]
fn markdown_file_operations_and_path_safety() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store
        .create_doc("journal", "Daily Journal", "Personal notes")
        .unwrap();

    let files = doc.list_files().unwrap();
    assert_eq!(files, vec![README_FILE, SOUL_FILE, VIEW_FILE]);

    assert!(doc.read_file(SOUL_FILE).unwrap().contains("Daily Journal"));
    assert!(doc.read_file(README_FILE).unwrap().contains("journal"));
    assert!(doc.read_file(VIEW_FILE).unwrap().contains("Personal notes"));

    doc.write_file(VIEW_FILE, "# Updated View\n\nAll caught up.\n")
        .unwrap();
    assert_eq!(
        doc.read_file(VIEW_FILE).unwrap(),
        "# Updated View\n\nAll caught up.\n"
    );

    doc.write_file("notes/2026/entry.md", "# Entry 1\n")
        .unwrap();
    assert_eq!(doc.read_file("notes/2026/entry.md").unwrap(), "# Entry 1\n");
    assert_eq!(
        doc.list_files().unwrap(),
        vec![README_FILE, SOUL_FILE, VIEW_FILE, "notes/2026/entry.md"]
    );

    assert!(matches!(
        doc.read_file("missing.md"),
        Err(Error::FileNotFound(_))
    ));

    let forbidden_paths = [
        "",
        "/etc/passwd.md",
        "../outside.md",
        "notes/../../outside.md",
        "./SOUL.md",
        "notes\\entry.md",
        "data.sqlite",
        "data.sqlite-wal",
        "data.sqlite-shm",
        "notes.txt",
        "script.sh",
        ".md",
        ".mdx",
        "SOUL.md\0.txt",
    ];
    for bad in forbidden_paths {
        assert!(
            matches!(doc.read_file(bad), Err(Error::InvalidPath(_, _))),
            "read_file should reject {bad:?}"
        );
        assert!(
            matches!(doc.write_file(bad, "x"), Err(Error::InvalidPath(_, _))),
            "write_file should reject {bad:?}"
        );
    }

    #[cfg(unix)]
    {
        let outside_dir = tempdir().unwrap();
        let outside_file = outside_dir.path().join("secret.md");
        fs::write(&outside_file, "top secret").unwrap();

        symlink(&outside_file, doc.dir().join("escape.md")).unwrap();
        assert!(matches!(
            doc.read_file("escape.md"),
            Err(Error::InvalidPath(_, _))
        ));
        assert!(matches!(
            doc.write_file("escape.md", "overwrite"),
            Err(Error::InvalidPath(_, _))
        ));
        assert_eq!(fs::read_to_string(&outside_file).unwrap(), "top secret");

        symlink(outside_dir.path(), doc.dir().join("linked-dir")).unwrap();
        assert!(matches!(
            doc.write_file("linked-dir/pwn.md", "bad"),
            Err(Error::InvalidPath(_, _))
        ));
        assert!(!outside_dir.path().join("pwn.md").exists());

        symlink(
            outside_dir.path().join("dangling.md"),
            doc.dir().join("dangling.md"),
        )
        .unwrap();
        assert!(matches!(
            doc.write_file("dangling.md", "bad"),
            Err(Error::InvalidPath(_, _))
        ));
        assert!(!outside_dir.path().join("dangling.md").exists());

        let listed = doc.list_files().unwrap();
        assert!(!listed.contains(&"escape.md".to_string()));
        assert!(!listed.contains(&"dangling.md".to_string()));
    }
}

#[test]
fn base_schema_tables_and_custom_table_evolution() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("crm", "CRM", "Contacts").unwrap();

    assert_eq!(doc.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);

    let internal_tables = doc.list_tables(true).unwrap();
    let names: Vec<&str> = internal_tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "_niblet_api_keys",
            "_niblet_events",
            "_niblet_meta",
            "_niblet_wakeup_runs",
            "_niblet_wakeups"
        ]
    );
    assert!(internal_tables.iter().all(|t| t.internal));
    assert!(doc.list_tables(false).unwrap().is_empty());

    doc.create_table(&TableDef {
        name: "contacts".to_string(),
        columns: vec![
            ColumnDef::new("id", ColumnType::Integer).primary_key(),
            ColumnDef::new("name", ColumnType::Text).not_null(),
            ColumnDef::new("score", ColumnType::Real).default(json!(0.0)),
            ColumnDef::new("avatar", ColumnType::Blob),
        ],
    })
    .unwrap();

    assert!(matches!(
        doc.create_table(&TableDef {
            name: "contacts".to_string(),
            columns: vec![ColumnDef::new("id", ColumnType::Integer).primary_key()],
        }),
        Err(Error::TableAlreadyExists(_))
    ));

    doc.add_column(
        "contacts",
        &ColumnDef::new("status", ColumnType::Text)
            .not_null()
            .default(json!("active")),
    )
    .unwrap();

    let user_tables = doc.list_tables(false).unwrap();
    assert_eq!(user_tables.len(), 1);
    let contacts = &user_tables[0];
    assert_eq!(contacts.name, "contacts");
    assert!(!contacts.internal);

    let col_names: Vec<&str> = contacts.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(col_names, vec!["id", "name", "score", "avatar", "status"]);
    assert!(contacts.columns[0].primary_key);
    assert!(!contacts.columns[1].nullable);
    assert!(contacts.columns[2].nullable);
    assert_eq!(
        contacts.columns[4].default_value.as_deref(),
        Some("'active'")
    );

    for protected in [
        "_niblet_meta",
        "_niblet_custom",
        "sqlite_master",
        "sqlite_foo",
    ] {
        assert!(matches!(
            doc.create_table(&TableDef {
                name: protected.to_string(),
                columns: vec![ColumnDef::new("id", ColumnType::Integer)],
            }),
            Err(Error::ProtectedTable(_))
        ));
        assert!(matches!(
            doc.add_column(protected, &ColumnDef::new("x", ColumnType::Text)),
            Err(Error::ProtectedTable(_))
        ));
        assert!(matches!(
            doc.drop_table(protected),
            Err(Error::ProtectedTable(_))
        ));
    }

    for bad_ident in [
        "",
        "1abc",
        "Upper",
        "has-dash",
        "has space",
        "a;DROP",
        &"a".repeat(65),
    ] {
        assert!(matches!(
            validate_identifier(bad_ident),
            Err(Error::InvalidIdentifier(_))
        ));
    }

    doc.drop_table("contacts").unwrap();
    assert!(doc.list_tables(false).unwrap().is_empty());
}

#[test]
fn events_append_only_and_query_filters() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("coflect", "Coflect", "Stream").unwrap();

    let e1 = doc
        .append_event(NewEvent {
            captured_at: Some("2026-06-01T10:00:00.000Z".to_string()),
            effective_at: Some("2026-06-01T09:00:00.000Z".to_string()),
            source: "email".to_string(),
            subject: "receipt".to_string(),
            raw_text: "Coffee $4.50".to_string(),
            payload: Some(json!({"amount": 4.5})),
        })
        .unwrap();

    let e2 = doc
        .append_event(NewEvent {
            captured_at: Some("2026-06-01T11:00:00.000Z".to_string()),
            effective_at: None,
            source: "voice".to_string(),
            subject: "receipt".to_string(),
            raw_text: "Lunch $12".to_string(),
            payload: Some(json!({"amount": 12})),
        })
        .unwrap();

    let e3 = doc
        .append_event(NewEvent {
            captured_at: Some("2026-06-01T12:00:00.000Z".to_string()),
            effective_at: None,
            source: "email".to_string(),
            subject: "idea".to_string(),
            raw_text: "Build a smart doc".to_string(),
            payload: None,
        })
        .unwrap();

    assert_eq!(e3.payload, json!({}));

    let all = doc.list_events(&EventQuery::default()).unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].id, e1.id);
    assert_eq!(all[1].id, e2.id);
    assert_eq!(all[2].id, e3.id);

    let by_subject = doc
        .list_events(&EventQuery {
            subject: Some("receipt".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(by_subject.len(), 2);

    let by_both = doc
        .list_events(&EventQuery {
            subject: Some("receipt".to_string()),
            source: Some("voice".to_string()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(by_both.len(), 1);
    assert_eq!(by_both[0].id, e2.id);

    let paged = doc
        .list_events(&EventQuery {
            limit: Some(1),
            offset: Some(1),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(paged.len(), 1);
    assert_eq!(paged[0].id, e2.id);
}

#[test]
fn wakeups_full_crud() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("ops", "Ops", "Recurring checks").unwrap();

    let w1 = doc
        .create_wakeup(NewWakeup {
            name: "daily-digest".to_string(),
            schedule_kind: ScheduleKind::Cron,
            schedule: Some("0 9 * * *".to_string()),
            directive_text: "Summarize new events into VIEW.mdx".to_string(),
            enabled: true,
            next_run_at: Some("2026-06-02T09:00:00Z".to_string()),
            max_retries: None,
            metadata: Some(json!({"channel": "email"})),
        })
        .unwrap();
    assert_eq!(w1.schedule_kind, ScheduleKind::Cron);
    assert_eq!(w1.schedule.as_deref(), Some("0 9 * * *"));
    assert_eq!(w1.max_retries, DEFAULT_MAX_RETRIES);
    assert_eq!(w1.next_run_at.as_deref(), Some("2026-06-02T09:00:00.000Z"));

    let w2 = doc
        .create_wakeup(NewWakeup {
            name: "audit".to_string(),
            schedule_kind: ScheduleKind::Cron,
            schedule: Some("0 0 * * 0".to_string()),
            directive_text: "Audit open tasks".to_string(),
            enabled: false,
            next_run_at: None,
            max_retries: Some(5),
            metadata: None,
        })
        .unwrap();
    assert_eq!(w2.max_retries, 5);

    let fetched = doc.get_wakeup(&w1.id).unwrap();
    assert_eq!(fetched, w1);

    let listed = doc.list_wakeups().unwrap();
    let names: Vec<&str> = listed.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, vec!["audit", "daily-digest"]);

    let updated = doc
        .update_wakeup(
            &w1.id,
            UpdateWakeup {
                enabled: Some(false),
                last_run_at: Some(Some("2026-06-02T09:00:01Z".to_string())),
                next_run_at: Some(None),
                metadata: Some(json!({"channel": "slack"})),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!updated.enabled);
    assert_eq!(
        updated.last_run_at.as_deref(),
        Some("2026-06-02T09:00:01.000Z")
    );
    assert_eq!(updated.next_run_at, None);
    assert_eq!(updated.metadata, json!({"channel": "slack"}));

    doc.delete_wakeup(&w2.id).unwrap();
    assert!(matches!(doc.get_wakeup(&w2.id), Err(Error::NotFound)));
    assert!(matches!(doc.delete_wakeup(&w2.id), Err(Error::NotFound)));
    assert_eq!(doc.list_wakeups().unwrap().len(), 1);
}

#[test]
fn user_table_crud_and_sql_injection_safety() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("tasks", "Tasks", "Task tracker").unwrap();

    doc.create_table(&TableDef {
        name: "tasks".to_string(),
        columns: vec![
            ColumnDef::new("id", ColumnType::Integer).primary_key(),
            ColumnDef::new("title", ColumnType::Text).not_null(),
            ColumnDef::new("priority", ColumnType::Integer).default(json!(1)),
            ColumnDef::new("done", ColumnType::Integer).default(json!(0)),
            ColumnDef::new("note", ColumnType::Text),
        ],
    })
    .unwrap();

    let injection_title = "Buy milk'); DROP TABLE tasks; --";
    let r1 = doc
        .insert_row(
            "tasks",
            &make_row(&[("title", json!(injection_title)), ("priority", json!(2))]),
        )
        .unwrap();
    let id1 = r1.get("id").unwrap().clone();
    assert_eq!(r1.get("title"), Some(&json!(injection_title)));
    assert_eq!(r1.get("done"), Some(&json!(0)));

    let r2 = doc
        .insert_row(
            "tasks",
            &make_row(&[
                ("title", json!("Ship M1")),
                ("priority", json!(3)),
                ("note", json!("high impact")),
            ]),
        )
        .unwrap();
    let id2 = r2.get("id").unwrap().clone();

    let fetched = doc.get_row("tasks", id1.clone()).unwrap();
    assert_eq!(fetched.get("title"), Some(&json!(injection_title)));

    let filtered = doc
        .query_rows(
            "tasks",
            &RowQuery {
                filters: vec![
                    RowFilter::eq("title", injection_title),
                    RowFilter {
                        column: "note".to_string(),
                        op: FilterOp::IsNull,
                        value: None,
                    },
                ],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].get("id"), Some(&id1));

    let ordered = doc
        .query_rows(
            "tasks",
            &RowQuery {
                filters: vec![RowFilter {
                    column: "priority".to_string(),
                    op: FilterOp::Gte,
                    value: Some(json!(2)),
                }],
                order_by: Some("priority".to_string()),
                descending: true,
                limit: Some(1),
                offset: Some(0),
            },
        )
        .unwrap();
    assert_eq!(ordered.len(), 1);
    assert_eq!(ordered[0].get("id"), Some(&id2));

    let updated = doc
        .update_row("tasks", id1.clone(), &make_row(&[("done", json!(1))]))
        .unwrap();
    assert_eq!(updated.get("done"), Some(&json!(1)));

    doc.delete_row("tasks", id1.clone()).unwrap();
    assert!(matches!(
        doc.get_row("tasks", id1.clone()),
        Err(Error::NotFound)
    ));
    assert!(matches!(doc.delete_row("tasks", id1), Err(Error::NotFound)));

    assert!(matches!(
        doc.insert_row("_niblet_meta", &make_row(&[("title", json!("x"))])),
        Err(Error::ProtectedTable(_))
    ));
    assert!(matches!(
        doc.query_rows("sqlite_master", &RowQuery::default()),
        Err(Error::ProtectedTable(_))
    ));
    assert!(matches!(
        doc.insert_row(
            "tasks; DROP TABLE tasks",
            &make_row(&[("title", json!("x"))])
        ),
        Err(Error::InvalidIdentifier(_))
    ));
    assert!(matches!(
        doc.insert_row("tasks", &make_row(&[("title\" OR 1=1", json!("x"))])),
        Err(Error::InvalidIdentifier(_))
    ));
    assert!(matches!(
        doc.insert_row("tasks", &make_row(&[("unknown_col", json!("x"))])),
        Err(Error::ColumnNotFound(_, _))
    ));
}

#[test]
fn read_sql_allows_select_enforces_limits_and_blocks_mutations() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("metrics", "Metrics", "Numbers").unwrap();

    doc.create_table(&TableDef {
        name: "items".to_string(),
        columns: vec![
            ColumnDef::new("id", ColumnType::Integer).primary_key(),
            ColumnDef::new("label", ColumnType::Text).not_null(),
        ],
    })
    .unwrap();

    for i in 1..=5 {
        doc.insert_row(
            "items",
            &make_row(&[("id", json!(i)), ("label", json!(format!("item-{i}")))]),
        )
        .unwrap();
    }

    let res = doc
        .read_sql("SELECT id, label FROM items ORDER BY id ASC;", Some(3))
        .unwrap();
    assert_eq!(res.columns, vec!["id", "label"]);
    assert_eq!(res.rows.len(), 3);
    assert_eq!(res.rows[0], vec![json!(1), json!("item-1")]);
    assert!(res.truncated);

    let full = doc
        .read_sql(
            "SELECT id, label FROM items ORDER BY id ASC -- comment",
            Some(5),
        )
        .unwrap();
    assert_eq!(full.rows.len(), 5);
    assert!(!full.truncated);

    let zero = doc.read_sql("SELECT id FROM items", Some(0)).unwrap();
    assert!(zero.rows.is_empty());
    assert!(zero.truncated);

    let cte = doc
        .read_sql(
            "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM cnt WHERE x < 4) \
             SELECT x FROM cnt",
            None,
        )
        .unwrap();
    assert_eq!(
        cte.rows,
        vec![
            vec![json!(1)],
            vec![json!(2)],
            vec![json!(3)],
            vec![json!(4)]
        ]
    );
    assert!(!cte.truncated);

    assert!(matches!(
        doc.read_sql("SELECT 1; SELECT 2", None),
        Err(Error::MultiStatementSql)
    ));

    let blocked_statements = [
        "INSERT INTO items (id, label) VALUES (99, 'evil')",
        "UPDATE items SET label = 'evil' WHERE id = 1",
        "DELETE FROM items WHERE id = 1",
        "DROP TABLE items",
        "CREATE TABLE evil (id INTEGER)",
        "ALTER TABLE items ADD COLUMN extra TEXT",
        "ATTACH DATABASE ':memory:' AS aux",
        "PRAGMA query_only = OFF",
        "PRAGMA user_version = 99",
        "PRAGMA wal_checkpoint(TRUNCATE)",
        "VACUUM",
        "SELECT 1; DROP TABLE items",
    ];
    for sql in blocked_statements {
        let err = doc
            .read_sql(sql, None)
            .expect_err(&format!("expected read_sql to reject: {sql}"));
        assert!(
            matches!(err, Error::ReadOnlyViolation(_) | Error::MultiStatementSql),
            "unexpected error for {sql}: {err:?}"
        );
    }

    let count = doc
        .read_sql("SELECT COUNT(*) AS n FROM items", None)
        .unwrap();
    assert_eq!(count.rows, vec![vec![json!(5)]]);

    drop(doc);
    let reopened = store.open_doc("metrics").unwrap();
    let persisted = reopened
        .read_sql("SELECT COUNT(*) AS n FROM items", None)
        .unwrap();
    assert_eq!(persisted.rows, vec![vec![json!(5)]]);
}

#[test]
fn schema_edge_cases_and_json_serialization() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store
        .create_doc("edge", "Edge Cases", "Schema checks")
        .unwrap();

    doc.create_table(&TableDef {
        name: "group".to_string(),
        columns: vec![
            ColumnDef::new("order", ColumnType::Integer).not_null(),
            ColumnDef::new("select", ColumnType::Text).not_null(),
        ],
    })
    .unwrap();

    let inserted = doc
        .insert_row(
            "group",
            &make_row(&[("order", json!(1)), ("select", json!("ok"))]),
        )
        .unwrap();
    assert_eq!(inserted.get("select"), Some(&json!("ok")));
    assert_eq!(
        doc.get_row("group", 1).unwrap().get("order"),
        Some(&json!(1))
    );

    assert!(matches!(
        doc.add_column(
            "group",
            &ColumnDef::new("pk", ColumnType::Integer).primary_key()
        ),
        Err(Error::InvalidSchema(_))
    ));
    assert!(matches!(
        doc.add_column("group", &ColumnDef::new("req", ColumnType::Text).not_null()),
        Err(Error::InvalidSchema(_))
    ));
    assert!(matches!(
        doc.add_column("missing_table", &ColumnDef::new("x", ColumnType::Text)),
        Err(Error::TableNotFound(_))
    ));

    let meta_json = serde_json::to_string(&doc.metadata().unwrap()).unwrap();
    assert!(meta_json.contains("\"slug\":\"edge\""));
    let tables_json = serde_json::to_string(&doc.list_tables(true).unwrap()).unwrap();
    assert!(tables_json.contains("\"_niblet_wakeups\""));

    for reserved in ["rowid", "oid", "_rowid_"] {
        assert!(matches!(
            doc.create_table(&TableDef {
                name: "bad_cols".to_string(),
                columns: vec![ColumnDef::new(reserved, ColumnType::Integer)],
            }),
            Err(Error::InvalidSchema(_))
        ));
        assert!(matches!(
            doc.add_column("group", &ColumnDef::new(reserved, ColumnType::Integer)),
            Err(Error::InvalidSchema(_))
        ));
    }
}

#[test]
fn read_sql_blocks_api_keys_and_enforces_resource_bounds() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("guarded", "Guarded", "Hardening").unwrap();

    for sql in [
        "SELECT * FROM _niblet_api_keys",
        "SELECT key_hash FROM _NIBLET_API_KEYS",
        "SELECT COUNT(*) FROM _niblet_api_keys",
        "SELECT * FROM sqlite_temp_master",
        "SELECT * FROM sqlite_temp_schema",
    ] {
        assert!(
            matches!(doc.read_sql(sql, None), Err(Error::ReadOnlyViolation(_))),
            "expected read_sql to reject {sql}"
        );
    }

    for sql in [
        "SELECT * FROM sqlite_dbpage",
        "SELECT * FROM sqlite_dbdata",
        "SELECT * FROM dbstat",
        "SELECT * FROM sqlite_stmt",
    ] {
        let err = doc
            .read_sql(sql, None)
            .expect_err(&format!("expected read_sql to reject {sql}"));
        assert!(
            matches!(err, Error::ReadOnlyViolation(_) | Error::InvalidQuery(_)),
            "unexpected error for {sql}: {err:?}"
        );
    }

    assert!(doc.read_sql("SELECT name FROM sqlite_master", None).is_ok());
    assert!(doc.read_sql("SELECT name FROM sqlite_schema", None).is_ok());

    assert!(matches!(
        doc.read_sql("SELECT zeroblob(500000000)", None),
        Err(Error::InvalidQuery(_))
    ));

    let started = std::time::Instant::now();
    let recursive_big_blob = "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM r) SELECT zeroblob(16000000) FROM r";
    assert!(matches!(
        doc.read_sql(recursive_big_blob, None),
        Err(Error::InvalidQuery(_) | Error::ResponseTooLarge { .. })
    ));
    assert!(started.elapsed() < Duration::from_secs(1));

    let started = std::time::Instant::now();
    let multi_row_blob = "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM r) SELECT zeroblob(200000) FROM r";
    assert!(matches!(
        doc.read_sql(multi_row_blob, None),
        Err(Error::ResponseTooLarge {
            max_bytes: niblet_core::MAX_SQL_RESPONSE_BYTES
        })
    ));
    assert!(started.elapsed() < Duration::from_secs(1));

    assert!(matches!(
        doc.read_sql("SELECT zeroblob(600000)", None),
        Err(Error::ResponseTooLarge {
            max_bytes: niblet_core::MAX_SQL_RESPONSE_BYTES
        })
    ));

    let multi_row_text = "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM r WHERE n < 200) SELECT hex(zeroblob(5000)) FROM r";
    assert!(matches!(
        doc.read_sql(multi_row_text, None),
        Err(Error::ResponseTooLarge {
            max_bytes: niblet_core::MAX_SQL_RESPONSE_BYTES
        })
    ));

    let oversized_sql = format!("SELECT '{}'", "a".repeat(120_000));
    assert!(matches!(
        doc.read_sql(&oversized_sql, None),
        Err(Error::InvalidQuery(_))
    ));

    let deep_expr = format!("SELECT 1{}", " + 1".repeat(150));
    assert!(doc.read_sql(&deep_expr, None).is_err());

    let infinite_cte = "WITH RECURSIVE inf(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM inf) SELECT COUNT(*) FROM inf";
    assert!(matches!(
        doc.read_sql_with_timeout(infinite_cte, None, Duration::from_millis(50)),
        Err(Error::QueryTimeout)
    ));
}

#[test]
fn list_docs_skips_corrupt_incomplete_and_mismatched_dirs() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();

    let valid = store
        .create_doc("valid-doc", "Valid Doc", "Healthy")
        .unwrap();
    let valid_db = valid.db_path().to_path_buf();
    drop(valid);

    let corrupt_dir = store.root().join("corrupt-doc");
    fs::create_dir(&corrupt_dir).unwrap();
    fs::write(corrupt_dir.join(DB_FILE), b"not a sqlite database").unwrap();

    let incomplete_dir = store.root().join("incomplete-doc");
    fs::create_dir(&incomplete_dir).unwrap();
    fs::write(incomplete_dir.join(DB_FILE), b"").unwrap();

    let mismatched_dir = store.root().join("mismatched-doc");
    fs::create_dir(&mismatched_dir).unwrap();
    fs::copy(&valid_db, mismatched_dir.join(DB_FILE)).unwrap();

    let stray_dir = store.root().join("stray-dir");
    fs::create_dir(&stray_dir).unwrap();
    fs::write(stray_dir.join("README.md"), "stray").unwrap();

    let docs = store.list_docs().unwrap();
    let slugs: Vec<&str> = docs.iter().map(|d| d.slug.as_str()).collect();
    assert_eq!(slugs, vec!["valid-doc"]);
}
