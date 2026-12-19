use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::error::{Error, Result};
use crate::now_rfc3339;

fn default_true() -> bool {
    true
}

fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wakeup {
    pub id: String,
    pub name: String,
    pub schedule: String,
    pub directive_text: String,
    pub enabled: bool,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    pub metadata: Value,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewWakeup {
    pub name: String,
    pub schedule: String,
    pub directive_text: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub next_run_at: Option<String>,
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateWakeup {
    pub name: Option<String>,
    pub schedule: Option<String>,
    pub directive_text: Option<String>,
    pub enabled: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub last_run_at: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub next_run_at: Option<Option<String>>,
    pub metadata: Option<Value>,
}

pub(crate) fn create_wakeup(conn: &Connection, new: NewWakeup) -> Result<Wakeup> {
    let id = Uuid::now_v7().to_string();
    let now = now_rfc3339();
    let metadata = new.metadata.unwrap_or_else(|| serde_json::json!({}));
    let metadata_json = serde_json::to_string(&metadata)?;
    let enabled_int: i64 = if new.enabled { 1 } else { 0 };

    conn.execute(
        "INSERT INTO _niblet_wakeups \
         (id, name, schedule, directive_text, enabled, last_run_at, next_run_at, metadata_json, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9)",
        params![
            id,
            new.name,
            new.schedule,
            new.directive_text,
            enabled_int,
            new.next_run_at,
            metadata_json,
            now,
            now
        ],
    )?;

    Ok(Wakeup {
        id,
        name: new.name,
        schedule: new.schedule,
        directive_text: new.directive_text,
        enabled: new.enabled,
        last_run_at: None,
        next_run_at: new.next_run_at,
        metadata,
        created_at: now.clone(),
        updated_at: now,
    })
}

pub(crate) fn get_wakeup(conn: &Connection, id: &str) -> Result<Wakeup> {
    let row = conn
        .query_row(
            "SELECT id, name, schedule, directive_text, enabled, last_run_at, next_run_at, \
             metadata_json, created_at, updated_at \
             FROM _niblet_wakeups WHERE id = ?1",
            [id],
            extract_wakeup_tuple,
        )
        .optional()?;

    match row {
        Some(tuple) => decode_wakeup(tuple),
        None => Err(Error::NotFound),
    }
}

pub(crate) fn list_wakeups(conn: &Connection) -> Result<Vec<Wakeup>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, schedule, directive_text, enabled, last_run_at, next_run_at, \
         metadata_json, created_at, updated_at \
         FROM _niblet_wakeups ORDER BY name ASC, id ASC",
    )?;
    let rows = stmt.query_map([], extract_wakeup_tuple)?;

    let mut wakeups = Vec::new();
    for row in rows {
        wakeups.push(decode_wakeup(row?)?);
    }
    Ok(wakeups)
}

pub(crate) fn update_wakeup(conn: &Connection, id: &str, patch: UpdateWakeup) -> Result<Wakeup> {
    let mut current = get_wakeup(conn, id)?;

    if let Some(name) = patch.name {
        current.name = name;
    }
    if let Some(schedule) = patch.schedule {
        current.schedule = schedule;
    }
    if let Some(directive_text) = patch.directive_text {
        current.directive_text = directive_text;
    }
    if let Some(enabled) = patch.enabled {
        current.enabled = enabled;
    }
    if let Some(last_run_at) = patch.last_run_at {
        current.last_run_at = last_run_at;
    }
    if let Some(next_run_at) = patch.next_run_at {
        current.next_run_at = next_run_at;
    }
    if let Some(metadata) = patch.metadata {
        current.metadata = metadata;
    }

    current.updated_at = now_rfc3339();
    let metadata_json = serde_json::to_string(&current.metadata)?;
    let enabled_int: i64 = if current.enabled { 1 } else { 0 };

    let affected = conn.execute(
        "UPDATE _niblet_wakeups \
         SET name = ?1, schedule = ?2, directive_text = ?3, enabled = ?4, \
             last_run_at = ?5, next_run_at = ?6, metadata_json = ?7, updated_at = ?8 \
         WHERE id = ?9",
        params![
            current.name,
            current.schedule,
            current.directive_text,
            enabled_int,
            current.last_run_at,
            current.next_run_at,
            metadata_json,
            current.updated_at,
            id
        ],
    )?;

    if affected == 0 {
        return Err(Error::NotFound);
    }
    Ok(current)
}

pub(crate) fn delete_wakeup(conn: &Connection, id: &str) -> Result<()> {
    let affected = conn.execute("DELETE FROM _niblet_wakeups WHERE id = ?1", [id])?;
    if affected == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

type WakeupTuple = (
    String,
    String,
    String,
    String,
    i64,
    Option<String>,
    Option<String>,
    String,
    String,
    String,
);

fn extract_wakeup_tuple(row: &rusqlite::Row<'_>) -> rusqlite::Result<WakeupTuple> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
    ))
}

fn decode_wakeup(tuple: WakeupTuple) -> Result<Wakeup> {
    let (
        id,
        name,
        schedule,
        directive_text,
        enabled,
        last_run_at,
        next_run_at,
        metadata_json,
        created_at,
        updated_at,
    ) = tuple;
    let metadata: Value = serde_json::from_str(&metadata_json)?;
    Ok(Wakeup {
        id,
        name,
        schedule,
        directive_text,
        enabled: enabled != 0,
        last_run_at,
        next_run_at,
        metadata,
        created_at,
        updated_at,
    })
}
