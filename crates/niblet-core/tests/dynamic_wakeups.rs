use std::fs;

use niblet_core::{
    CURRENT_SCHEMA_VERSION, DB_FILE, DEFAULT_MAX_RETRIES, Error, MAX_LEASE_SECONDS, NewWakeup,
    ScheduleKind, Store, UpdateWakeup, WakeupRunStatus,
};
use rusqlite::Connection;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn schema_v1_to_v2_migration_preserves_existing_wakeups() {
    let dir = tempdir().unwrap();
    let doc_dir = dir.path().join("legacy-doc");
    fs::create_dir_all(&doc_dir).unwrap();
    let db_path = doc_dir.join(DB_FILE);

    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            CREATE TABLE _niblet_meta (
                id TEXT PRIMARY KEY NOT NULL,
                slug TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                schema_version INTEGER NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE _niblet_events (
                id TEXT PRIMARY KEY NOT NULL,
                captured_at TEXT NOT NULL,
                effective_at TEXT,
                source TEXT NOT NULL,
                subject TEXT NOT NULL,
                raw_text TEXT NOT NULL,
                payload_json TEXT NOT NULL DEFAULT '{}',
                created_at TEXT NOT NULL
            );
            CREATE TABLE _niblet_wakeups (
                id TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL UNIQUE,
                schedule TEXT NOT NULL,
                directive_text TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
                last_run_at TEXT,
                next_run_at TEXT,
                metadata_json TEXT NOT NULL DEFAULT '{}',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE _niblet_api_keys (
                id TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                key_prefix TEXT NOT NULL,
                key_hash TEXT NOT NULL UNIQUE,
                scopes_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL,
                revoked_at TEXT,
                last_used_at TEXT
            );
            INSERT INTO _niblet_meta (id, slug, title, description, schema_version, created_at, updated_at)
            VALUES ('meta-1', 'legacy-doc', 'Legacy Doc', 'From v1', 1, '2026-01-01T00:00:00.000Z', '2026-01-01T00:00:00.000Z');
            INSERT INTO _niblet_wakeups (
                id, name, schedule, directive_text, enabled, last_run_at, next_run_at,
                metadata_json, created_at, updated_at
            ) VALUES (
                'w-v1-1', 'morning-check', '0 8 * * *', 'Check status', 1,
                '2026-01-02T08:00:00Z', '2026-01-03T08:00:00Z',
                '{"priority":1}', '2026-01-01T00:00:00.000Z', '2026-01-02T08:00:00.000Z'
            );
            PRAGMA user_version = 1;
            "#,
        )
        .unwrap();
    }

    let store = Store::open(dir.path()).unwrap();
    let doc = store.open_doc("legacy-doc").unwrap();
    assert_eq!(doc.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
    assert_eq!(doc.schema_version().unwrap(), 2);

    let meta = doc.metadata().unwrap();
    assert_eq!(meta.schema_version, 2);
    assert_eq!(meta.title, "Legacy Doc");

    let wakeups = doc.list_wakeups().unwrap();
    assert_eq!(wakeups.len(), 1);
    let w = &wakeups[0];
    assert_eq!(w.id, "w-v1-1");
    assert_eq!(w.name, "morning-check");
    assert_eq!(w.schedule_kind, ScheduleKind::Cron);
    assert_eq!(w.schedule.as_deref(), Some("0 8 * * *"));
    assert_eq!(w.directive_text, "Check status");
    assert!(w.enabled);
    assert_eq!(w.last_run_at.as_deref(), Some("2026-01-02T08:00:00Z"));
    assert_eq!(w.next_run_at.as_deref(), Some("2026-01-03T08:00:00Z"));
    assert_eq!(w.max_retries, DEFAULT_MAX_RETRIES);
    assert_eq!(w.consecutive_failures, 0);
    assert_eq!(w.last_status, None);
    assert_eq!(w.last_error, None);
    assert_eq!(w.lease_until, None);
    assert_eq!(w.metadata, json!({"priority": 1}));
    assert_eq!(w.created_at, "2026-01-01T00:00:00.000Z");
    assert_eq!(w.updated_at, "2026-01-02T08:00:00.000Z");

    let due = doc
        .list_due_wakeups(Some("2026-01-03T08:00:00.500Z"))
        .unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].id, "w-v1-1");

    let dynamic = doc
        .create_wakeup(NewWakeup {
            name: "ai-followup".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Follow up when needed".to_string(),
            enabled: true,
            next_run_at: Some("2026-01-04T10:00:00Z".to_string()),
            max_retries: Some(2),
            metadata: None,
        })
        .unwrap();
    assert_eq!(dynamic.schedule_kind, ScheduleKind::Dynamic);
    assert_eq!(dynamic.schedule, None);

    drop(doc);
    let reopened = store.open_doc("legacy-doc").unwrap();
    assert_eq!(reopened.schema_version().unwrap(), 2);
    assert_eq!(reopened.list_wakeups().unwrap().len(), 2);
}

#[test]
fn wakeup_validation_for_cron_dynamic_and_updates() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("sched", "Sched", "").unwrap();

    assert!(matches!(
        doc.create_wakeup(NewWakeup {
            name: "missing-cron".to_string(),
            schedule_kind: ScheduleKind::Cron,
            schedule: None,
            directive_text: "Do something".to_string(),
            enabled: true,
            next_run_at: None,
            max_retries: None,
            metadata: None,
        }),
        Err(Error::InvalidInput(_))
    ));

    assert!(matches!(
        doc.create_wakeup(NewWakeup {
            name: "blank-cron".to_string(),
            schedule_kind: ScheduleKind::Cron,
            schedule: Some("   ".to_string()),
            directive_text: "Do something".to_string(),
            enabled: true,
            next_run_at: None,
            max_retries: None,
            metadata: None,
        }),
        Err(Error::InvalidInput(_))
    ));

    assert!(matches!(
        doc.create_wakeup(NewWakeup {
            name: "dynamic-with-cron".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: Some("0 9 * * *".to_string()),
            directive_text: "Do something".to_string(),
            enabled: true,
            next_run_at: None,
            max_retries: None,
            metadata: None,
        }),
        Err(Error::InvalidInput(_))
    ));

    assert!(matches!(
        doc.create_wakeup(NewWakeup {
            name: "neg-retries".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Do something".to_string(),
            enabled: true,
            next_run_at: None,
            max_retries: Some(-1),
            metadata: None,
        }),
        Err(Error::InvalidInput(_))
    ));

    assert!(matches!(
        doc.create_wakeup(NewWakeup {
            name: "bad-ts".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Do something".to_string(),
            enabled: true,
            next_run_at: Some("not-a-timestamp".to_string()),
            max_retries: None,
            metadata: None,
        }),
        Err(Error::InvalidInput(_))
    ));

    let dyn_w = doc
        .create_wakeup(NewWakeup {
            name: "adaptive".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: Some("   ".to_string()),
            directive_text: "Check inbox".to_string(),
            enabled: true,
            next_run_at: Some("2026-12-20T12:00:00+02:00".to_string()),
            max_retries: Some(0),
            metadata: None,
        })
        .unwrap();
    assert_eq!(dyn_w.schedule_kind, ScheduleKind::Dynamic);
    assert_eq!(dyn_w.schedule, None);
    assert_eq!(dyn_w.max_retries, 0);
    assert_eq!(
        dyn_w.next_run_at.as_deref(),
        Some("2026-12-20T10:00:00.000Z")
    );

    assert!(matches!(
        doc.create_wakeup(NewWakeup {
            name: "adaptive".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Duplicate".to_string(),
            enabled: true,
            next_run_at: None,
            max_retries: None,
            metadata: None,
        }),
        Err(Error::Conflict(_))
    ));

    assert!(matches!(
        doc.update_wakeup(
            &dyn_w.id,
            UpdateWakeup {
                schedule_kind: Some(ScheduleKind::Cron),
                ..Default::default()
            }
        ),
        Err(Error::InvalidInput(_))
    ));

    let switched_cron = doc
        .update_wakeup(
            &dyn_w.id,
            UpdateWakeup {
                schedule_kind: Some(ScheduleKind::Cron),
                schedule: Some(Some("*/15 * * * *".to_string())),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(switched_cron.schedule_kind, ScheduleKind::Cron);
    assert_eq!(switched_cron.schedule.as_deref(), Some("*/15 * * * *"));

    assert!(matches!(
        doc.update_wakeup(
            &dyn_w.id,
            UpdateWakeup {
                schedule: Some(None),
                ..Default::default()
            }
        ),
        Err(Error::InvalidInput(_))
    ));

    let switched_back = doc
        .update_wakeup(
            &dyn_w.id,
            UpdateWakeup {
                schedule_kind: Some(ScheduleKind::Dynamic),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(switched_back.schedule_kind, ScheduleKind::Dynamic);
    assert_eq!(switched_back.schedule, None);
}

#[test]
fn dynamic_wakeup_lifecycle_retries_lease_expiry_and_exhaustion() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("agent-ops", "Agent Ops", "").unwrap();

    let w = doc
        .create_wakeup(NewWakeup {
            name: "followup".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Review open threads and choose next wake-up".to_string(),
            enabled: true,
            next_run_at: Some("2026-12-20T10:00:00Z".to_string()),
            max_retries: Some(2),
            metadata: None,
        })
        .unwrap();

    assert!(
        doc.list_due_wakeups(Some("2026-12-20T09:59:59.999Z"))
            .unwrap()
            .is_empty()
    );

    let due = doc.list_due_wakeups(Some("2026-12-20T10:00:00Z")).unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].id, w.id);

    let run1 = doc
        .claim_wakeup_run(&w.id, 60, Some("2026-12-20T10:00:01Z"))
        .unwrap();
    assert_eq!(run1.attempt, 1);
    assert_eq!(run1.status, WakeupRunStatus::Running);
    assert_eq!(
        run1.scheduled_for.as_deref(),
        Some("2026-12-20T10:00:00.000Z")
    );
    assert_eq!(run1.started_at, "2026-12-20T10:00:01.000Z");

    assert!(
        doc.list_due_wakeups(Some("2026-12-20T10:00:30Z"))
            .unwrap()
            .is_empty()
    );

    assert!(matches!(
        doc.claim_wakeup_run(&w.id, 60, Some("2026-12-20T10:00:30Z")),
        Err(Error::Conflict(_))
    ));

    let completed = doc
        .complete_wakeup_run(
            &run1.id,
            Some("2026-12-20T14:00:00Z"),
            Some("2026-12-20T10:00:10Z"),
        )
        .unwrap();
    assert_eq!(completed.status, WakeupRunStatus::Succeeded);
    assert_eq!(
        completed.finished_at.as_deref(),
        Some("2026-12-20T10:00:10.000Z")
    );
    assert_eq!(
        completed.next_run_at_set.as_deref(),
        Some("2026-12-20T14:00:00.000Z")
    );

    assert!(matches!(
        doc.complete_wakeup_run(&run1.id, None, Some("2026-12-20T10:00:11Z")),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        doc.fail_wakeup_run(&run1.id, "late err", None, Some("2026-12-20T10:00:11Z")),
        Err(Error::Conflict(_))
    ));

    let after_ok = doc.get_wakeup(&w.id).unwrap();
    assert_eq!(
        after_ok.last_run_at.as_deref(),
        Some("2026-12-20T10:00:10.000Z")
    );
    assert_eq!(
        after_ok.next_run_at.as_deref(),
        Some("2026-12-20T14:00:00.000Z")
    );
    assert_eq!(after_ok.consecutive_failures, 0);
    assert_eq!(after_ok.last_status, Some(WakeupRunStatus::Succeeded));
    assert_eq!(after_ok.last_error, None);
    assert_eq!(after_ok.lease_until, None);

    let run2 = doc
        .claim_wakeup_run(&w.id, 60, Some("2026-12-20T14:00:00Z"))
        .unwrap();
    assert_eq!(run2.attempt, 1);

    let failed2 = doc
        .fail_wakeup_run(
            &run2.id,
            "upstream timeout",
            Some("2026-12-20T14:05:00Z"),
            Some("2026-12-20T14:00:20Z"),
        )
        .unwrap();
    assert_eq!(failed2.status, WakeupRunStatus::Failed);
    assert_eq!(failed2.error.as_deref(), Some("upstream timeout"));
    assert_eq!(
        failed2.next_run_at_set.as_deref(),
        Some("2026-12-20T14:05:00.000Z")
    );

    assert!(
        doc.list_due_wakeups(Some("2026-12-20T14:04:59Z"))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        doc.list_due_wakeups(Some("2026-12-20T14:05:00Z"))
            .unwrap()
            .len(),
        1
    );

    let run3 = doc
        .claim_wakeup_run(&w.id, 30, Some("2026-12-20T14:05:00Z"))
        .unwrap();
    assert_eq!(run3.attempt, 2);

    let due_after_expiry = doc.list_due_wakeups(Some("2026-12-20T14:05:31Z")).unwrap();
    assert_eq!(due_after_expiry.len(), 1);
    assert_eq!(due_after_expiry[0].consecutive_failures, 2);
    assert_eq!(
        due_after_expiry[0].last_status,
        Some(WakeupRunStatus::Missed)
    );
    assert_eq!(
        due_after_expiry[0].last_error.as_deref(),
        Some("lease expired before completion")
    );
    assert_eq!(due_after_expiry[0].lease_until, None);

    assert!(matches!(
        doc.complete_wakeup_run(&run3.id, None, Some("2026-12-20T14:05:35Z")),
        Err(Error::Conflict(_))
    ));

    let run4 = doc
        .claim_wakeup_run(&w.id, 60, Some("2026-12-20T14:05:40Z"))
        .unwrap();
    assert_eq!(run4.attempt, 3);
    let _ = doc
        .complete_wakeup_run(
            &run4.id,
            Some("2026-12-20T15:00:00Z"),
            Some("2026-12-20T14:05:50Z"),
        )
        .unwrap();
    let recovered = doc.get_wakeup(&w.id).unwrap();
    assert_eq!(recovered.consecutive_failures, 0);
    assert_eq!(recovered.last_status, Some(WakeupRunStatus::Succeeded));
    assert_eq!(recovered.last_error, None);

    for (i, ts) in [
        "2026-12-20T15:00:00Z",
        "2026-12-20T15:01:00Z",
        "2026-12-20T15:02:00Z",
    ]
    .iter()
    .enumerate()
    {
        let r = doc.claim_wakeup_run(&w.id, 60, Some(ts)).unwrap();
        assert_eq!(r.attempt, (i + 1) as i64);
        let f = doc
            .fail_wakeup_run(&r.id, &format!("boom {i}"), None, Some(ts))
            .unwrap();
        if i < 2 {
            assert!(f.next_run_at_set.is_some());
        } else {
            assert_eq!(f.next_run_at_set, None);
        }
    }

    let exhausted = doc.get_wakeup(&w.id).unwrap();
    assert_eq!(exhausted.consecutive_failures, 3);
    assert_eq!(exhausted.next_run_at, None);
    assert!(
        doc.list_due_wakeups(Some("2026-12-20T16:00:00Z"))
            .unwrap()
            .is_empty()
    );

    let rescheduled = doc
        .update_wakeup(
            &w.id,
            UpdateWakeup {
                next_run_at: Some(Some("2026-12-20T16:30:00Z".to_string())),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(rescheduled.consecutive_failures, 0);
    assert_eq!(
        doc.list_due_wakeups(Some("2026-12-20T16:30:00Z"))
            .unwrap()
            .len(),
        1
    );

    let runs_top_3 = doc.list_wakeup_runs(&w.id, Some(3)).unwrap();
    assert_eq!(runs_top_3.len(), 3);
    assert!(runs_top_3[0].started_at >= runs_top_3[1].started_at);
    assert!(runs_top_3[1].started_at >= runs_top_3[2].started_at);

    let all_runs = doc.list_wakeup_runs(&w.id, None).unwrap();
    assert_eq!(all_runs.len(), 7);
    assert!(all_runs.iter().any(|r| r.status == WakeupRunStatus::Missed));

    let sql_runs = doc
        .read_sql(
            "SELECT COUNT(*) FROM _niblet_wakeup_runs WHERE wakeup_id = ?1",
            None,
        )
        .err();
    assert!(sql_runs.is_some());

    let sql_res = doc
        .read_sql_with_params(
            "SELECT status, COUNT(*) FROM _niblet_wakeup_runs WHERE wakeup_id = ?1 GROUP BY status ORDER BY status ASC",
            &[json!(w.id)],
            None,
            std::time::Duration::from_secs(2),
        )
        .unwrap();
    assert_eq!(
        sql_res.rows,
        vec![
            vec![json!("failed"), json!(4)],
            vec![json!("missed"), json!(1)],
            vec![json!("succeeded"), json!(2)],
        ]
    );
}

#[test]
fn claim_disabled_and_missing_wakeup_errors() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("disabled-test", "Disabled", "").unwrap();

    let w = doc
        .create_wakeup(NewWakeup {
            name: "paused".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Wait".to_string(),
            enabled: false,
            next_run_at: Some("2026-12-20T10:00:00Z".to_string()),
            max_retries: None,
            metadata: None,
        })
        .unwrap();

    assert!(
        doc.list_due_wakeups(Some("2026-12-20T11:00:00Z"))
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        doc.claim_wakeup_run(&w.id, 60, Some("2026-12-20T11:00:00Z")),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        doc.claim_wakeup_run(&w.id, 0, None),
        Err(Error::InvalidInput(_))
    ));
    assert!(matches!(
        doc.claim_wakeup_run("nonexistent", 60, None),
        Err(Error::NotFound)
    ));
    assert!(matches!(
        doc.list_wakeup_runs("nonexistent", None),
        Err(Error::NotFound)
    ));
    assert!(matches!(
        doc.complete_wakeup_run("nonexistent", None, None),
        Err(Error::NotFound)
    ));
    assert!(matches!(
        doc.fail_wakeup_run("nonexistent", "err", None, None),
        Err(Error::NotFound)
    ));
}

#[test]
fn claim_enforces_due_time_retry_budget_and_prevents_runner_race() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("gates", "Gates", "").unwrap();

    let unscheduled = doc
        .create_wakeup(NewWakeup {
            name: "unscheduled".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Wait for trigger".to_string(),
            enabled: true,
            next_run_at: None,
            max_retries: Some(1),
            metadata: None,
        })
        .unwrap();
    assert!(matches!(
        doc.claim_wakeup_run(&unscheduled.id, 60, Some("2026-12-20T10:00:00Z")),
        Err(Error::Conflict(_))
    ));

    let future = doc
        .create_wakeup(NewWakeup {
            name: "future-wakeup".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Run at 10:00".to_string(),
            enabled: true,
            next_run_at: Some("2026-12-20T10:00:00Z".to_string()),
            max_retries: Some(1),
            metadata: None,
        })
        .unwrap();
    assert!(matches!(
        doc.claim_wakeup_run(&future.id, 60, Some("2026-12-20T09:59:59.999Z")),
        Err(Error::Conflict(_))
    ));

    let due = doc.list_due_wakeups(Some("2026-12-20T10:00:00Z")).unwrap();
    assert_eq!(due.len(), 1);
    let candidate_id = due[0].id.clone();

    let runner_a = doc
        .claim_wakeup_run(&candidate_id, 60, Some("2026-12-20T10:00:01Z"))
        .unwrap();
    let _ = doc
        .complete_wakeup_run(
            &runner_a.id,
            Some("2026-12-20T11:00:00Z"),
            Some("2026-12-20T10:00:05Z"),
        )
        .unwrap();

    assert!(matches!(
        doc.claim_wakeup_run(&candidate_id, 60, Some("2026-12-20T10:00:06Z")),
        Err(Error::Conflict(_))
    ));

    let retry_budget = doc
        .create_wakeup(NewWakeup {
            name: "retry-budget".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Limited retries".to_string(),
            enabled: true,
            next_run_at: Some("2026-12-20T10:00:00Z".to_string()),
            max_retries: Some(0),
            metadata: None,
        })
        .unwrap();
    let r = doc
        .claim_wakeup_run(&retry_budget.id, 30, Some("2026-12-20T10:00:00Z"))
        .unwrap();
    assert_eq!(r.attempt, 1);

    assert!(
        doc.list_due_wakeups(Some("2026-12-20T10:00:31Z"))
            .unwrap()
            .is_empty()
    );
    let after_reap = doc.get_wakeup(&retry_budget.id).unwrap();
    assert_eq!(after_reap.consecutive_failures, 1);
    assert!(after_reap.next_run_at.is_some());
    assert!(matches!(
        doc.claim_wakeup_run(&retry_budget.id, 60, Some("2026-12-20T10:01:00Z")),
        Err(Error::Conflict(_))
    ));
}

#[test]
fn complete_cron_wakeup_requires_next_run_at_while_dynamic_may_pause() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store
        .create_doc("cron-complete", "Cron Complete", "")
        .unwrap();

    let cron_w = doc
        .create_wakeup(NewWakeup {
            name: "daily".to_string(),
            schedule_kind: ScheduleKind::Cron,
            schedule: Some("0 9 * * *".to_string()),
            directive_text: "Daily digest".to_string(),
            enabled: true,
            next_run_at: Some("2026-12-20T09:00:00Z".to_string()),
            max_retries: None,
            metadata: None,
        })
        .unwrap();
    let cron_run = doc
        .claim_wakeup_run(&cron_w.id, 60, Some("2026-12-20T09:00:05Z"))
        .unwrap();

    assert!(matches!(
        doc.complete_wakeup_run(&cron_run.id, None, Some("2026-12-20T09:00:10Z")),
        Err(Error::InvalidInput(_))
    ));

    let still_running = doc.list_wakeup_runs(&cron_w.id, None).unwrap();
    assert_eq!(still_running[0].status, WakeupRunStatus::Running);

    let completed_cron = doc
        .complete_wakeup_run(
            &cron_run.id,
            Some("2026-12-21T09:00:00Z"),
            Some("2026-12-20T09:00:15Z"),
        )
        .unwrap();
    assert_eq!(completed_cron.status, WakeupRunStatus::Succeeded);
    assert_eq!(
        completed_cron.next_run_at_set.as_deref(),
        Some("2026-12-21T09:00:00.000Z")
    );

    let dyn_w = doc
        .create_wakeup(NewWakeup {
            name: "one-shot".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Run once then pause".to_string(),
            enabled: true,
            next_run_at: Some("2026-12-20T09:00:00Z".to_string()),
            max_retries: None,
            metadata: None,
        })
        .unwrap();
    let dyn_run = doc
        .claim_wakeup_run(&dyn_w.id, 60, Some("2026-12-20T09:00:05Z"))
        .unwrap();
    let completed_dyn = doc
        .complete_wakeup_run(&dyn_run.id, None, Some("2026-12-20T09:00:10Z"))
        .unwrap();
    assert_eq!(completed_dyn.status, WakeupRunStatus::Succeeded);
    assert_eq!(completed_dyn.next_run_at_set, None);
    assert_eq!(doc.get_wakeup(&dyn_w.id).unwrap().next_run_at, None);
}

#[test]
fn claim_rejects_oversized_and_non_positive_lease_seconds() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store
        .create_doc("lease-bounds", "Lease Bounds", "")
        .unwrap();

    let w = doc
        .create_wakeup(NewWakeup {
            name: "bounded".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Check".to_string(),
            enabled: true,
            next_run_at: Some("2026-12-20T09:00:00Z".to_string()),
            max_retries: None,
            metadata: None,
        })
        .unwrap();

    for bad in [i64::MIN, -1, 0, MAX_LEASE_SECONDS + 1, i64::MAX] {
        assert!(
            matches!(
                doc.claim_wakeup_run(&w.id, bad, Some("2026-12-20T09:00:00Z")),
                Err(Error::InvalidInput(_))
            ),
            "expected InvalidInput for lease_seconds={bad}"
        );
    }

    let ok_run = doc
        .claim_wakeup_run(&w.id, MAX_LEASE_SECONDS, Some("2026-12-20T09:00:00Z"))
        .unwrap();
    assert_eq!(ok_run.status, WakeupRunStatus::Running);
}

#[test]
fn update_wakeup_rejects_schedule_mutations_during_active_lease() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store
        .create_doc("lease-update", "Lease Update", "")
        .unwrap();

    let w = doc
        .create_wakeup(NewWakeup {
            name: "active-lease".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Original".to_string(),
            enabled: true,
            next_run_at: Some("2020-01-01T00:00:00Z".to_string()),
            max_retries: None,
            metadata: None,
        })
        .unwrap();

    let run = doc.claim_wakeup_run(&w.id, 300, None).unwrap();

    assert!(matches!(
        doc.update_wakeup(
            &w.id,
            UpdateWakeup {
                next_run_at: Some(Some("2099-01-01T00:00:00Z".to_string())),
                ..Default::default()
            }
        ),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        doc.update_wakeup(
            &w.id,
            UpdateWakeup {
                next_run_at: Some(None),
                ..Default::default()
            }
        ),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        doc.update_wakeup(
            &w.id,
            UpdateWakeup {
                schedule_kind: Some(ScheduleKind::Cron),
                schedule: Some(Some("0 9 * * *".to_string())),
                ..Default::default()
            }
        ),
        Err(Error::Conflict(_))
    ));

    let updated_directive = doc
        .update_wakeup(
            &w.id,
            UpdateWakeup {
                directive_text: Some("Updated while running".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated_directive.directive_text, "Updated while running");

    let _ = doc
        .complete_wakeup_run(&run.id, Some("2020-01-01T00:00:00Z"), None)
        .unwrap();

    let updated_after_complete = doc
        .update_wakeup(
            &w.id,
            UpdateWakeup {
                next_run_at: Some(Some("2020-01-01T00:00:00Z".to_string())),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        updated_after_complete.next_run_at.as_deref(),
        Some("2020-01-01T00:00:00.000Z")
    );

    let _expired_run = doc
        .claim_wakeup_run(&w.id, 60, Some("2020-01-01T00:00:00Z"))
        .unwrap();
    let updated_after_expiry = doc
        .update_wakeup(
            &w.id,
            UpdateWakeup {
                schedule_kind: Some(ScheduleKind::Cron),
                schedule: Some(Some("0 9 * * *".to_string())),
                next_run_at: Some(Some("2099-01-01T09:00:00Z".to_string())),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated_after_expiry.schedule_kind, ScheduleKind::Cron);
    assert_eq!(
        updated_after_expiry.next_run_at.as_deref(),
        Some("2099-01-01T09:00:00.000Z")
    );
}

#[test]
fn update_wakeup_allows_unchanged_schedule_fields_during_active_lease() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store
        .create_doc("lease-noop-schedule", "Lease No-op Schedule", "")
        .unwrap();

    let w = doc
        .create_wakeup(NewWakeup {
            name: "leased-edit".to_string(),
            schedule_kind: ScheduleKind::Dynamic,
            schedule: None,
            directive_text: "Original".to_string(),
            enabled: true,
            next_run_at: Some("2020-01-01T00:00:00Z".to_string()),
            max_retries: None,
            metadata: None,
        })
        .unwrap();

    let _run = doc.claim_wakeup_run(&w.id, 300, None).unwrap();

    let updated = doc
        .update_wakeup(
            &w.id,
            UpdateWakeup {
                schedule_kind: Some(ScheduleKind::Dynamic),
                directive_text: Some("Edited via UI".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.directive_text, "Edited via UI");
    assert_eq!(updated.schedule_kind, ScheduleKind::Dynamic);

    let updated_full = doc
        .update_wakeup(
            &w.id,
            UpdateWakeup {
                schedule_kind: Some(ScheduleKind::Dynamic),
                next_run_at: Some(Some("2020-01-01T00:00:00Z".to_string())),
                directive_text: Some("Edited via full PATCH".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated_full.directive_text, "Edited via full PATCH");
    assert_eq!(
        updated_full.next_run_at.as_deref(),
        Some("2020-01-01T00:00:00.000Z")
    );

    assert!(matches!(
        doc.update_wakeup(
            &w.id,
            UpdateWakeup {
                schedule_kind: Some(ScheduleKind::Cron),
                schedule: Some(Some("0 9 * * *".to_string())),
                ..Default::default()
            }
        ),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        doc.update_wakeup(
            &w.id,
            UpdateWakeup {
                next_run_at: Some(Some("2099-01-01T00:00:00Z".to_string())),
                ..Default::default()
            }
        ),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        doc.update_wakeup(
            &w.id,
            UpdateWakeup {
                next_run_at: Some(None),
                ..Default::default()
            }
        ),
        Err(Error::Conflict(_))
    ));
}
