use std::collections::HashSet;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::validate::{is_protected_table_name, validate_identifier, validate_user_table_name};

pub const DB_FILE: &str = "data.sqlite";
pub const CURRENT_SCHEMA_VERSION: u32 = 2;

const MIGRATION_V1_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS _niblet_meta (
    id TEXT PRIMARY KEY NOT NULL,
    slug TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    schema_version INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS _niblet_events (
    id TEXT PRIMARY KEY NOT NULL,
    captured_at TEXT NOT NULL,
    effective_at TEXT,
    source TEXT NOT NULL,
    subject TEXT NOT NULL,
    raw_text TEXT NOT NULL,
    payload_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_niblet_events_captured_at
    ON _niblet_events (captured_at, id);
CREATE INDEX IF NOT EXISTS idx_niblet_events_subject
    ON _niblet_events (subject, captured_at);
CREATE INDEX IF NOT EXISTS idx_niblet_events_source
    ON _niblet_events (source, captured_at);

CREATE TRIGGER IF NOT EXISTS trg_niblet_events_no_update
BEFORE UPDATE ON _niblet_events
BEGIN
    SELECT RAISE(ABORT, '_niblet_events is append-only');
END;

CREATE TRIGGER IF NOT EXISTS trg_niblet_events_no_delete
BEFORE DELETE ON _niblet_events
BEGIN
    SELECT RAISE(ABORT, '_niblet_events is append-only');
END;

CREATE TABLE IF NOT EXISTS _niblet_wakeups (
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

CREATE TABLE IF NOT EXISTS _niblet_api_keys (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    key_prefix TEXT NOT NULL,
    key_hash TEXT NOT NULL UNIQUE,
    scopes_json TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL,
    revoked_at TEXT,
    last_used_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_niblet_api_keys_prefix
    ON _niblet_api_keys (key_prefix);
"#;

const MIGRATION_V2_SQL: &str = r#"
CREATE TABLE _niblet_wakeups_v2 (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    schedule_kind TEXT NOT NULL DEFAULT 'cron' CHECK (schedule_kind IN ('cron', 'dynamic')),
    schedule TEXT,
    directive_text TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    last_run_at TEXT,
    next_run_at TEXT,
    max_retries INTEGER NOT NULL DEFAULT 3 CHECK (max_retries >= 0),
    consecutive_failures INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
    last_status TEXT CHECK (last_status IN ('running', 'succeeded', 'failed', 'missed')),
    last_error TEXT,
    lease_until TEXT,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (
        (schedule_kind = 'cron' AND schedule IS NOT NULL)
        OR (schedule_kind = 'dynamic' AND schedule IS NULL)
    )
);

INSERT INTO _niblet_wakeups_v2 (
    id,
    name,
    schedule_kind,
    schedule,
    directive_text,
    enabled,
    last_run_at,
    next_run_at,
    max_retries,
    consecutive_failures,
    last_status,
    last_error,
    lease_until,
    metadata_json,
    created_at,
    updated_at
)
SELECT
    id,
    name,
    'cron',
    schedule,
    directive_text,
    enabled,
    last_run_at,
    next_run_at,
    3,
    0,
    NULL,
    NULL,
    NULL,
    metadata_json,
    created_at,
    updated_at
FROM _niblet_wakeups;

DROP TABLE _niblet_wakeups;
ALTER TABLE _niblet_wakeups_v2 RENAME TO _niblet_wakeups;

CREATE TABLE IF NOT EXISTS _niblet_wakeup_runs (
    id TEXT PRIMARY KEY NOT NULL,
    wakeup_id TEXT NOT NULL REFERENCES _niblet_wakeups(id) ON DELETE CASCADE,
    scheduled_for TEXT,
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    status TEXT NOT NULL CHECK (status IN ('running', 'succeeded', 'failed', 'missed')),
    started_at TEXT NOT NULL,
    finished_at TEXT,
    error TEXT,
    next_run_at_set TEXT
);

CREATE INDEX IF NOT EXISTS idx_niblet_wakeup_runs_wakeup_started
    ON _niblet_wakeup_runs (wakeup_id, started_at DESC);
CREATE INDEX IF NOT EXISTS idx_niblet_wakeup_runs_status_started
    ON _niblet_wakeup_runs (status, started_at);

UPDATE _niblet_meta SET schema_version = 2;
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ColumnType {
    Text,
    Integer,
    Real,
    Blob,
}

impl ColumnType {
    pub fn as_sql(self) -> &'static str {
        match self {
            Self::Text => "TEXT",
            Self::Integer => "INTEGER",
            Self::Real => "REAL",
            Self::Blob => "BLOB",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnDef {
    pub name: String,
    pub col_type: ColumnType,
    #[serde(default)]
    pub not_null: bool,
    #[serde(default)]
    pub primary_key: bool,
    #[serde(default)]
    pub unique: bool,
    #[serde(default)]
    pub default: Option<Value>,
}

impl ColumnDef {
    pub fn new(name: impl Into<String>, col_type: ColumnType) -> Self {
        Self {
            name: name.into(),
            col_type,
            not_null: false,
            primary_key: false,
            unique: false,
            default: None,
        }
    }

    pub fn not_null(mut self) -> Self {
        self.not_null = true;
        self
    }

    pub fn primary_key(mut self) -> Self {
        self.primary_key = true;
        self
    }

    pub fn unique(mut self) -> Self {
        self.unique = true;
        self
    }

    pub fn default(mut self, value: Value) -> Self {
        self.default = Some(value);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableDef {
    pub name: String,
    pub columns: Vec<ColumnDef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnInfo {
    pub name: String,
    pub col_type: String,
    pub nullable: bool,
    pub primary_key: bool,
    pub default_value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableInfo {
    pub name: String,
    pub internal: bool,
    pub columns: Vec<ColumnInfo>,
}

pub(crate) fn quote_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

pub(crate) fn open_rw_connection(db_path: &Path) -> Result<Connection> {
    let mut conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;

    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;\n\
         PRAGMA journal_mode = WAL;\n\
         PRAGMA foreign_keys = ON;",
    )?;

    migrate(&mut conn)?;
    Ok(conn)
}

pub(crate) fn migrate(conn: &mut Connection) -> Result<u32> {
    let version = read_user_version(conn)?;
    if version > CURRENT_SCHEMA_VERSION {
        return Err(Error::UnsupportedSchemaVersion {
            found: version,
            supported: CURRENT_SCHEMA_VERSION,
        });
    }
    if version == CURRENT_SCHEMA_VERSION {
        return Ok(version);
    }

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = read_user_version(&tx)?;
    if current > CURRENT_SCHEMA_VERSION {
        return Err(Error::UnsupportedSchemaVersion {
            found: current,
            supported: CURRENT_SCHEMA_VERSION,
        });
    }

    if current < 1 {
        tx.execute_batch(MIGRATION_V1_SQL)?;
        tx.pragma_update(None, "user_version", 1u32)?;
    }

    if current < 2 {
        tx.execute_batch(MIGRATION_V2_SQL)?;
        tx.pragma_update(None, "user_version", 2u32)?;
    }

    tx.commit()?;
    Ok(CURRENT_SCHEMA_VERSION)
}

pub(crate) fn read_user_version(conn: &Connection) -> Result<u32> {
    let version: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    Ok(version)
}

pub(crate) fn table_exists(conn: &Connection, name: &str) -> Result<bool> {
    let exists: i64 = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |row| row.get(0),
    )?;
    Ok(exists != 0)
}

pub(crate) fn table_columns(conn: &Connection, table: &str) -> Result<Vec<ColumnInfo>> {
    let sql = format!("PRAGMA table_info({})", quote_ident(table));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |row| {
        let name: String = row.get(1)?;
        let col_type: String = row.get(2)?;
        let notnull: i64 = row.get(3)?;
        let default_value: Option<String> = row.get(4)?;
        let pk: i64 = row.get(5)?;
        Ok(ColumnInfo {
            name,
            col_type,
            nullable: notnull == 0,
            primary_key: pk > 0,
            default_value,
        })
    })?;

    let mut cols = Vec::new();
    for col in rows {
        cols.push(col?);
    }
    Ok(cols)
}

pub(crate) fn list_tables(conn: &Connection, include_internal: bool) -> Result<Vec<TableInfo>> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master \
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
         ORDER BY name ASC",
    )?;
    let names = stmt.query_map([], |row| row.get::<_, String>(0))?;

    let mut tables = Vec::new();
    for name in names {
        let name = name?;
        let internal = is_protected_table_name(&name);
        if !include_internal && internal {
            continue;
        }
        let columns = table_columns(conn, &name)?;
        tables.push(TableInfo {
            name,
            internal,
            columns,
        });
    }
    Ok(tables)
}

fn validate_column_name(name: &str) -> Result<()> {
    if matches!(
        name.to_ascii_lowercase().as_str(),
        "rowid" | "oid" | "_rowid_"
    ) {
        return Err(Error::InvalidSchema(format!(
            "column name '{name}' is reserved"
        )));
    }
    validate_identifier(name)
}

pub(crate) fn create_table(conn: &Connection, def: &TableDef) -> Result<()> {
    validate_user_table_name(&def.name)?;
    if def.columns.is_empty() {
        return Err(Error::InvalidSchema(
            "table must define at least one column".to_string(),
        ));
    }
    if table_exists(conn, &def.name)? {
        return Err(Error::TableAlreadyExists(def.name.clone()));
    }

    let mut seen = HashSet::with_capacity(def.columns.len());
    let mut pk_cols = Vec::new();
    for col in &def.columns {
        validate_column_name(&col.name)?;
        if !seen.insert(col.name.as_str()) {
            return Err(Error::InvalidSchema(format!(
                "duplicate column '{}'",
                col.name
            )));
        }
        if col.primary_key {
            pk_cols.push(col.name.as_str());
        }
    }

    let inline_pk = pk_cols.len() == 1;
    let mut parts = Vec::with_capacity(def.columns.len() + 1);
    for col in &def.columns {
        parts.push(render_column_sql(col, inline_pk)?);
    }
    if pk_cols.len() > 1 {
        let quoted: Vec<String> = pk_cols.iter().map(|c| quote_ident(c)).collect();
        parts.push(format!("PRIMARY KEY ({})", quoted.join(", ")));
    }

    let sql = format!(
        "CREATE TABLE {} ({})",
        quote_ident(&def.name),
        parts.join(", ")
    );
    conn.execute(&sql, [])?;
    Ok(())
}

pub(crate) fn add_column(conn: &Connection, table: &str, col: &ColumnDef) -> Result<()> {
    validate_user_table_name(table)?;
    validate_column_name(&col.name)?;

    if !table_exists(conn, table)? {
        return Err(Error::TableNotFound(table.to_string()));
    }
    if col.primary_key {
        return Err(Error::InvalidSchema(
            "cannot add a PRIMARY KEY column with ALTER TABLE".to_string(),
        ));
    }
    if col.unique {
        return Err(Error::InvalidSchema(
            "cannot add a UNIQUE column with ALTER TABLE".to_string(),
        ));
    }
    if col.not_null && matches!(col.default, None | Some(Value::Null)) {
        return Err(Error::InvalidSchema(
            "NOT NULL column added to existing table must specify a non-null default".to_string(),
        ));
    }

    let existing = table_columns(conn, table)?;
    if existing.iter().any(|c| c.name == col.name) {
        return Err(Error::InvalidSchema(format!(
            "column '{}' already exists in table '{}'",
            col.name, table
        )));
    }

    let col_sql = render_column_sql(col, false)?;
    let sql = format!("ALTER TABLE {} ADD COLUMN {}", quote_ident(table), col_sql);
    conn.execute(&sql, [])?;
    Ok(())
}

pub(crate) fn drop_table(conn: &Connection, table: &str) -> Result<()> {
    validate_user_table_name(table)?;
    if !table_exists(conn, table)? {
        return Err(Error::TableNotFound(table.to_string()));
    }
    let sql = format!("DROP TABLE {}", quote_ident(table));
    conn.execute(&sql, [])?;
    Ok(())
}

fn render_column_sql(col: &ColumnDef, inline_pk: bool) -> Result<String> {
    let mut sql = format!("{} {}", quote_ident(&col.name), col.col_type.as_sql());
    if inline_pk && col.primary_key {
        sql.push_str(" PRIMARY KEY");
    }
    if col.not_null {
        sql.push_str(" NOT NULL");
    }
    if col.unique && !(inline_pk && col.primary_key) {
        sql.push_str(" UNIQUE");
    }
    if let Some(default) = &col.default {
        sql.push_str(" DEFAULT ");
        sql.push_str(&format_default_literal(default)?);
    }
    Ok(sql)
}

fn format_default_literal(val: &Value) -> Result<String> {
    match val {
        Value::Null => Ok("NULL".to_string()),
        Value::Bool(b) => Ok(if *b { "1" } else { "0" }.to_string()),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i.to_string())
            } else if let Some(f) = n.as_f64() {
                if !f.is_finite() {
                    return Err(Error::InvalidSchema(
                        "default numeric value must be finite".to_string(),
                    ));
                }
                Ok(f.to_string())
            } else {
                Err(Error::InvalidSchema(
                    "default numeric value out of SQLite range".to_string(),
                ))
            }
        }
        Value::String(s) => {
            if s.contains('\0') {
                return Err(Error::InvalidSchema(
                    "default string value must not contain NUL bytes".to_string(),
                ));
            }
            Ok(format!("'{}'", s.replace('\'', "''")))
        }
        Value::Array(_) | Value::Object(_) => Err(Error::InvalidSchema(
            "default value must be a scalar (null, bool, number, or string)".to_string(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn connection_sets_wal_foreign_keys_busy_timeout_and_user_version() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join(DB_FILE);
        let conn = open_rw_connection(&db_path).unwrap();

        let journal_mode: String = conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        assert_eq!(journal_mode.to_ascii_lowercase(), "wal");

        let foreign_keys: i64 = conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();
        assert_eq!(foreign_keys, 1);

        let busy_timeout: i64 = conn
            .pragma_query_value(None, "busy_timeout", |row| row.get(0))
            .unwrap();
        assert_eq!(busy_timeout, 5000);

        assert_eq!(read_user_version(&conn).unwrap(), CURRENT_SCHEMA_VERSION);
    }

    #[test]
    fn rejects_unsupported_future_schema_version() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join(DB_FILE);
        let conn = open_rw_connection(&db_path).unwrap();
        conn.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION + 5)
            .unwrap();
        drop(conn);

        let err = open_rw_connection(&db_path).unwrap_err();
        assert!(matches!(
            err,
            Error::UnsupportedSchemaVersion {
                found,
                supported: CURRENT_SCHEMA_VERSION
            } if found == CURRENT_SCHEMA_VERSION + 5
        ));
    }

    #[test]
    fn events_table_rejects_update_and_delete_via_triggers() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join(DB_FILE);
        let conn = open_rw_connection(&db_path).unwrap();

        conn.execute(
            "INSERT INTO _niblet_events \
             (id, captured_at, effective_at, source, subject, raw_text, payload_json, created_at) \
             VALUES ('e1', '2026-01-01T00:00:00Z', NULL, 'email', 'inbox', 'hello', '{}', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();

        let upd = conn.execute(
            "UPDATE _niblet_events SET raw_text = 'tampered' WHERE id = 'e1'",
            [],
        );
        assert!(upd.is_err());

        let del = conn.execute("DELETE FROM _niblet_events WHERE id = 'e1'", []);
        assert!(del.is_err());
    }
}
