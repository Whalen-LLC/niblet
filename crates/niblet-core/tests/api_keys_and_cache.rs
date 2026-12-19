use std::fs;
use std::sync::Arc;
use std::time::Duration;

use niblet_core::{ApiKeyScope, ColumnDef, ColumnType, DB_FILE, Error, Row, Store, TableDef};
use serde_json::{Value, json};
use tempfile::tempdir;

fn make_row(pairs: &[(&str, Value)]) -> Row {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

#[test]
fn api_key_mint_verify_list_revoke_and_never_stored_plaintext() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("vault", "Vault", "Secrets").unwrap();

    assert!(matches!(
        doc.mint_api_key("", &[ApiKeyScope::Read]),
        Err(Error::InvalidApiKey(_))
    ));
    assert!(matches!(
        doc.mint_api_key("   ", &[ApiKeyScope::Read]),
        Err(Error::InvalidApiKey(_))
    ));
    assert!(matches!(
        doc.mint_api_key("empty-scopes", &[]),
        Err(Error::InvalidApiKey(_))
    ));

    let minted = doc
        .mint_api_key(
            "reader-key",
            &[ApiKeyScope::Sql, ApiKeyScope::Read, ApiKeyScope::Read],
        )
        .unwrap();

    assert!(minted.token.starts_with("nbl_"));
    assert!(
        minted
            .token
            .starts_with(&format!("{}_", minted.key.key_prefix))
    );
    assert_eq!(minted.key.name, "reader-key");
    assert_eq!(minted.key.scopes, vec![ApiKeyScope::Read, ApiKeyScope::Sql]);
    assert!(!minted.key.is_revoked());
    assert!(minted.key.last_used_at.is_none());
    assert!(minted.key.allows(ApiKeyScope::Read));
    assert!(minted.key.allows(ApiKeyScope::Sql));
    assert!(!minted.key.allows(ApiKeyScope::Write));
    assert!(!minted.key.allows(ApiKeyScope::Admin));

    let debug_repr = format!("{minted:?}");
    assert!(!debug_repr.contains(&minted.token));
    assert!(debug_repr.contains("<redacted>"));

    let db_bytes = fs::read(doc.db_path()).unwrap();
    assert!(
        !db_bytes
            .windows(minted.token.len())
            .any(|w| w == minted.token.as_bytes()),
        "plaintext token must never be stored in SQLite database"
    );

    let listed = doc.list_api_keys().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, minted.key.id);
    assert_eq!(listed[0].key_prefix, minted.key.key_prefix);
    assert!(listed[0].last_used_at.is_none());

    let verified = doc.verify_api_key(&minted.token).unwrap();
    assert_eq!(verified.id, minted.key.id);
    assert!(verified.last_used_at.is_some());

    let listed_after = doc.list_api_keys().unwrap();
    assert_eq!(listed_after[0].last_used_at, verified.last_used_at);

    for bad_token in [
        "",
        "not-a-token",
        "nbl_short_secret",
        &format!("{}_wrongsecret", minted.key.key_prefix),
        &format!(
            "{}_{}",
            minted.key.key_prefix,
            "A".repeat(minted.token.len() - minted.key.key_prefix.len() - 1)
        ),
    ] {
        assert!(
            matches!(doc.verify_api_key(bad_token), Err(Error::Unauthorized)),
            "expected Unauthorized for {bad_token:?}"
        );
    }

    let revoked = doc.revoke_api_key(&minted.key.id).unwrap();
    assert!(revoked.is_revoked());
    assert!(!revoked.allows(ApiKeyScope::Read));
    assert!(!revoked.allows(ApiKeyScope::Admin));

    let revoked_again = doc.revoke_api_key(&minted.key.id).unwrap();
    assert_eq!(revoked_again.revoked_at, revoked.revoked_at);

    assert!(matches!(
        doc.verify_api_key(&minted.token),
        Err(Error::KeyRevoked)
    ));
    assert!(matches!(
        doc.revoke_api_key("nonexistent-id"),
        Err(Error::NotFound)
    ));
}

#[test]
fn api_keys_are_strictly_scoped_per_smart_doc_and_admin_implies_all() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc_a = store.create_doc("doc-a", "Doc A", "").unwrap();
    let doc_b = store.create_doc("doc-b", "Doc B", "").unwrap();

    let admin_a = doc_a
        .mint_api_key("admin-a", &[ApiKeyScope::Admin])
        .unwrap();
    assert!(admin_a.key.allows(ApiKeyScope::Read));
    assert!(admin_a.key.allows(ApiKeyScope::Write));
    assert!(admin_a.key.allows(ApiKeyScope::Sql));
    assert!(admin_a.key.allows(ApiKeyScope::Admin));

    assert!(doc_a.verify_api_key(&admin_a.token).is_ok());
    assert!(matches!(
        doc_b.verify_api_key(&admin_a.token),
        Err(Error::Unauthorized)
    ));
}

#[test]
fn store_list_docs_is_read_only_and_propagates_unexpected_io_errors() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    store.create_doc("healthy", "Healthy", "").unwrap();

    let incomplete_dir = store.root().join("incomplete");
    fs::create_dir(&incomplete_dir).unwrap();
    let incomplete_db = incomplete_dir.join(DB_FILE);
    fs::write(&incomplete_db, b"").unwrap();

    let docs = store.list_docs().unwrap();
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].slug, "healthy");

    assert_eq!(fs::metadata(&incomplete_db).unwrap().len(), 0);
    assert!(!incomplete_dir.join("data.sqlite-wal").exists());
    assert!(!incomplete_dir.join("data.sqlite-shm").exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let unreadable_dir = store.root().join("unreadable");
        fs::create_dir(&unreadable_dir).unwrap();
        let unreadable_db = unreadable_dir.join(DB_FILE);
        fs::write(&unreadable_db, b"some bytes").unwrap();
        fs::set_permissions(&unreadable_db, fs::Permissions::from_mode(0o000)).unwrap();

        let can_still_read = fs::File::open(&unreadable_db).is_ok();
        let res = store.list_docs();

        fs::set_permissions(&unreadable_db, fs::Permissions::from_mode(0o600)).unwrap();

        if !can_still_read {
            assert!(
                matches!(res, Err(Error::Io(_))),
                "expected I/O error to propagate, got {res:?}"
            );
        }
    }
}

#[test]
fn store_open_cached_reuses_handles_and_invalidates_on_delete() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("cached", "Original", "").unwrap();
    let old_key = doc.mint_api_key("k1", &[ApiKeyScope::Read]).unwrap();
    drop(doc);

    let h1 = store.open_cached("cached").unwrap();
    let h2 = store.open_cached("cached").unwrap();
    assert!(Arc::ptr_eq(&h1, &h2));
    assert_eq!(h1.metadata().unwrap().title, "Original");
    assert!(h1.verify_api_key(&old_key.token).is_ok());

    drop(h1);
    drop(h2);
    store.delete_doc("cached").unwrap();
    assert!(matches!(
        store.open_cached("cached"),
        Err(Error::DocNotFound(_))
    ));

    let recreated = store.create_doc("cached", "Recreated", "").unwrap();
    drop(recreated);

    let h3 = store.open_cached("cached").unwrap();
    assert_eq!(h3.metadata().unwrap().title, "Recreated");
    assert!(matches!(
        h3.verify_api_key(&old_key.token),
        Err(Error::Unauthorized)
    ));
}

#[test]
fn read_sql_with_params_supports_bound_values_and_rejects_bad_params() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let doc = store.create_doc("params-doc", "Params", "").unwrap();

    doc.create_table(&TableDef {
        name: "notes".to_string(),
        columns: vec![
            ColumnDef::new("id", ColumnType::Integer).primary_key(),
            ColumnDef::new("tag", ColumnType::Text).not_null(),
            ColumnDef::new("body", ColumnType::Text).not_null(),
        ],
    })
    .unwrap();

    doc.insert_row(
        "notes",
        &make_row(&[("tag", json!("work")), ("body", json!("ship m2"))]),
    )
    .unwrap();
    doc.insert_row(
        "notes",
        &make_row(&[("tag", json!("home")), ("body", json!("buy coffee"))]),
    )
    .unwrap();

    let res = doc
        .read_sql_with_params(
            "SELECT tag, body FROM notes WHERE tag = ?1",
            &[json!("work")],
            Some(10),
            Duration::from_secs(2),
        )
        .unwrap();
    assert_eq!(res.columns, vec!["tag", "body"]);
    assert_eq!(res.rows, vec![vec![json!("work"), json!("ship m2")]]);
    assert!(!res.truncated);

    let bad_count = doc.read_sql_with_params(
        "SELECT tag FROM notes WHERE tag = ?1",
        &[json!("work"), json!("extra")],
        Some(10),
        Duration::from_secs(2),
    );
    assert!(matches!(bad_count, Err(Error::InvalidQuery(_))));
}
