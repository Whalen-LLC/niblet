use rusqlite::{Connection, params, params_from_iter, types::Value as SqlValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::error::Result;
use crate::now_rfc3339;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub captured_at: String,
    pub effective_at: Option<String>,
    pub source: String,
    pub subject: String,
    pub raw_text: String,
    pub payload: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewEvent {
    pub captured_at: Option<String>,
    pub effective_at: Option<String>,
    pub source: String,
    pub subject: String,
    pub raw_text: String,
    pub payload: Option<Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EventQuery {
    pub subject: Option<String>,
    pub source: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    #[serde(default)]
    pub descending: bool,
}

pub(crate) fn append_event(conn: &Connection, new: NewEvent) -> Result<Event> {
    let id = Uuid::now_v7().to_string();
    let created_at = now_rfc3339();
    let captured_at = new.captured_at.unwrap_or_else(|| created_at.clone());
    let payload = new.payload.unwrap_or_else(|| serde_json::json!({}));
    let payload_json = serde_json::to_string(&payload)?;

    conn.execute(
        "INSERT INTO _niblet_events \
         (id, captured_at, effective_at, source, subject, raw_text, payload_json, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            captured_at,
            new.effective_at,
            new.source,
            new.subject,
            new.raw_text,
            payload_json,
            created_at
        ],
    )?;

    Ok(Event {
        id,
        captured_at,
        effective_at: new.effective_at,
        source: new.source,
        subject: new.subject,
        raw_text: new.raw_text,
        payload,
        created_at,
    })
}

pub(crate) fn list_events(conn: &Connection, query: &EventQuery) -> Result<Vec<Event>> {
    let mut sql = String::from(
        "SELECT id, captured_at, effective_at, source, subject, raw_text, payload_json, created_at \
         FROM _niblet_events",
    );
    let mut conditions = Vec::new();
    let mut values: Vec<SqlValue> = Vec::new();

    if let Some(subject) = &query.subject {
        conditions.push(format!("subject = ?{}", values.len() + 1));
        values.push(SqlValue::Text(subject.clone()));
    }
    if let Some(source) = &query.source {
        conditions.push(format!("source = ?{}", values.len() + 1));
        values.push(SqlValue::Text(source.clone()));
    }
    if !conditions.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&conditions.join(" AND "));
    }

    if query.descending {
        sql.push_str(" ORDER BY captured_at DESC, id DESC");
    } else {
        sql.push_str(" ORDER BY captured_at ASC, id ASC");
    }

    match (query.limit, query.offset) {
        (Some(limit), Some(offset)) => {
            sql.push_str(&format!(
                " LIMIT ?{} OFFSET ?{}",
                values.len() + 1,
                values.len() + 2
            ));
            values.push(SqlValue::Integer(limit as i64));
            values.push(SqlValue::Integer(offset as i64));
        }
        (Some(limit), None) => {
            sql.push_str(&format!(" LIMIT ?{}", values.len() + 1));
            values.push(SqlValue::Integer(limit as i64));
        }
        (None, Some(offset)) => {
            sql.push_str(&format!(" LIMIT -1 OFFSET ?{}", values.len() + 1));
            values.push(SqlValue::Integer(offset as i64));
        }
        (None, None) => {}
    }

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(values), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, String>(7)?,
        ))
    })?;

    let mut events = Vec::new();
    for row in rows {
        let (id, captured_at, effective_at, source, subject, raw_text, payload_json, created_at) =
            row?;
        let payload: Value = serde_json::from_str(&payload_json)?;
        events.push(Event {
            id,
            captured_at,
            effective_at,
            source,
            subject,
            raw_text,
            payload,
            created_at,
        });
    }
    Ok(events)
}
