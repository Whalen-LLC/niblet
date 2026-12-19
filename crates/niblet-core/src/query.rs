use std::path::Path;

use rusqlite::{
    Connection, ErrorCode, OpenFlags,
    hooks::{AuthAction, AuthContext, Authorization},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::rows::sql_ref_to_json;

pub const DEFAULT_MAX_ROWS: usize = 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub truncated: bool,
}

pub(crate) fn read_sql(db_path: &Path, sql: &str, max_rows: Option<usize>) -> Result<QueryResult> {
    if sql.trim().is_empty() {
        return Err(Error::InvalidQuery(
            "SQL statement must not be empty".to_string(),
        ));
    }

    let mut conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;

    conn.execute_batch(
        "PRAGMA query_only = ON;\n\
         PRAGMA busy_timeout = 5000;",
    )?;

    conn.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Select | AuthAction::Read { .. } | AuthAction::Recursive => {
            Authorization::Allow
        }
        AuthAction::Function { function_name }
            if !function_name.eq_ignore_ascii_case("load_extension") =>
        {
            Authorization::Allow
        }
        _ => Authorization::Deny,
    }))?;

    let mut stmt = conn.prepare(sql).map_err(map_read_sql_error)?;
    if !stmt.readonly() {
        return Err(Error::ReadOnlyViolation(
            "statement is not read-only".to_string(),
        ));
    }

    let col_count = stmt.column_count();
    let columns: Vec<String> = (0..col_count)
        .map(|i| stmt.column_name(i).unwrap_or("").to_string())
        .collect();

    let limit = max_rows.unwrap_or(DEFAULT_MAX_ROWS);
    let mut rows = Vec::new();
    let mut truncated = false;

    let mut cursor = stmt.query([]).map_err(map_read_sql_error)?;
    while let Some(row) = cursor.next().map_err(map_read_sql_error)? {
        if rows.len() >= limit {
            truncated = true;
            break;
        }
        let mut values = Vec::with_capacity(col_count);
        for idx in 0..col_count {
            values.push(sql_ref_to_json(row.get_ref(idx)?));
        }
        rows.push(values);
    }

    Ok(QueryResult {
        columns,
        rows,
        truncated,
    })
}

fn map_read_sql_error(err: rusqlite::Error) -> Error {
    match err {
        rusqlite::Error::MultipleStatement => Error::MultiStatementSql,
        rusqlite::Error::Empty => {
            Error::InvalidQuery("SQL statement must not be empty".to_string())
        }
        rusqlite::Error::SqliteFailure(sqlite_err, msg)
            if matches!(
                sqlite_err.code,
                ErrorCode::AuthorizationForStatementDenied | ErrorCode::ReadOnly
            ) =>
        {
            Error::ReadOnlyViolation(msg.unwrap_or_else(|| {
                "statement is not authorized for read-only execution".to_string()
            }))
        }
        other => Error::Sqlite(other),
    }
}
