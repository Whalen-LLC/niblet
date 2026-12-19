use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::{
    Connection, ErrorCode, OpenFlags,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    params_from_iter,
    types::ValueRef,
};
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};

use crate::error::{Error, Result};
use crate::rows::json_to_sql;

pub const MAX_SQL_ROWS: usize = 1000;
pub const MAX_SQL_TIMEOUT_MS: u64 = 5_000;
pub const MAX_SQL_RESPONSE_BYTES: usize = 1024 * 1024;
pub const DEFAULT_MAX_ROWS: usize = MAX_SQL_ROWS;
pub const DEFAULT_QUERY_TIMEOUT: Duration = Duration::from_millis(MAX_SQL_TIMEOUT_MS);

const MAX_SQL_LENGTH: i32 = 100_000;
const MAX_EXPR_DEPTH: i32 = 100;
const PROGRESS_HANDLER_STEPS: i32 = 10_000;
const RESPONSE_ENVELOPE_OVERHEAD: usize = 40;

pub fn clamp_sql_rows(max_rows: Option<usize>) -> usize {
    max_rows.unwrap_or(MAX_SQL_ROWS).min(MAX_SQL_ROWS)
}

pub fn clamp_sql_timeout(timeout_ms: Option<u64>) -> Duration {
    Duration::from_millis(
        timeout_ms
            .unwrap_or(MAX_SQL_TIMEOUT_MS)
            .clamp(1, MAX_SQL_TIMEOUT_MS),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadSqlOptions {
    pub max_rows: usize,
    pub timeout: Duration,
    pub max_bytes: usize,
}

impl Default for ReadSqlOptions {
    fn default() -> Self {
        Self {
            max_rows: MAX_SQL_ROWS,
            timeout: DEFAULT_QUERY_TIMEOUT,
            max_bytes: MAX_SQL_RESPONSE_BYTES,
        }
    }
}

impl ReadSqlOptions {
    pub fn from_request(max_rows: Option<usize>, timeout_ms: Option<u64>) -> Self {
        Self {
            max_rows: clamp_sql_rows(max_rows),
            timeout: clamp_sql_timeout(timeout_ms),
            max_bytes: MAX_SQL_RESPONSE_BYTES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub truncated: bool,
}

pub(crate) fn read_sql(db_path: &Path, sql: &str, max_rows: Option<usize>) -> Result<QueryResult> {
    read_sql_with_options(
        db_path,
        sql,
        &[],
        ReadSqlOptions {
            max_rows: clamp_sql_rows(max_rows),
            ..ReadSqlOptions::default()
        },
    )
}

pub(crate) fn read_sql_with_timeout(
    db_path: &Path,
    sql: &str,
    max_rows: Option<usize>,
    timeout: Duration,
) -> Result<QueryResult> {
    read_sql_with_options(
        db_path,
        sql,
        &[],
        ReadSqlOptions {
            max_rows: clamp_sql_rows(max_rows),
            timeout,
            ..ReadSqlOptions::default()
        },
    )
}

pub(crate) fn read_sql_with_params(
    db_path: &Path,
    sql: &str,
    params: &[Value],
    max_rows: Option<usize>,
    timeout: Duration,
) -> Result<QueryResult> {
    read_sql_with_options(
        db_path,
        sql,
        params,
        ReadSqlOptions {
            max_rows: clamp_sql_rows(max_rows),
            timeout,
            ..ReadSqlOptions::default()
        },
    )
}

pub(crate) fn read_sql_with_options(
    db_path: &Path,
    sql: &str,
    params: &[Value],
    options: ReadSqlOptions,
) -> Result<QueryResult> {
    if sql.trim().is_empty() {
        return Err(Error::InvalidQuery(
            "SQL statement must not be empty".to_string(),
        ));
    }

    let max_rows = options.max_rows.min(MAX_SQL_ROWS);
    let timeout = options
        .timeout
        .clamp(Duration::from_millis(1), DEFAULT_QUERY_TIMEOUT);
    let max_bytes = options.max_bytes.min(MAX_SQL_RESPONSE_BYTES);

    let sql_params = params.iter().map(json_to_sql).collect::<Result<Vec<_>>>()?;

    let mut conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;

    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;\n\
         PRAGMA query_only = ON;",
    )?;

    let max_value_len = max_bytes.clamp(1, i32::MAX as usize) as i32;
    conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, max_value_len)?;
    conn.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, MAX_SQL_LENGTH)?;
    conn.set_limit(Limit::SQLITE_LIMIT_EXPR_DEPTH, MAX_EXPR_DEPTH)?;

    conn.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
        AuthAction::Read { table_name, .. } if is_denied_read_table(table_name) => {
            Authorization::Deny
        }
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

    let start = Instant::now();
    conn.progress_handler(
        PROGRESS_HANDLER_STEPS,
        Some(move || start.elapsed() >= timeout),
    )?;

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

    let columns_json_len = serde_json::to_vec(&columns)?.len();
    let mut used_bytes = RESPONSE_ENVELOPE_OVERHEAD.saturating_add(columns_json_len);
    if used_bytes > max_bytes {
        return Err(Error::ResponseTooLarge { max_bytes });
    }

    let mut rows = Vec::new();
    let mut truncated = false;

    let mut cursor = stmt
        .query(params_from_iter(sql_params))
        .map_err(map_read_sql_error)?;
    while let Some(row) = cursor.next().map_err(map_read_sql_error)? {
        if start.elapsed() >= timeout {
            return Err(Error::QueryTimeout);
        }
        if rows.len() >= max_rows {
            truncated = true;
            break;
        }

        let row_overhead = 2 + usize::from(!rows.is_empty()) + col_count.saturating_sub(1);
        charge_bytes(&mut used_bytes, row_overhead, max_bytes)?;

        let mut values = Vec::with_capacity(col_count);
        for idx in 0..col_count {
            let val = convert_and_charge_value(row.get_ref(idx)?, &mut used_bytes, max_bytes)?;
            values.push(val);
        }
        rows.push(values);
    }

    Ok(QueryResult {
        columns,
        rows,
        truncated,
    })
}

fn is_denied_read_table(table_name: &str) -> bool {
    let lower = table_name.to_ascii_lowercase();
    lower == "_niblet_api_keys"
        || lower == "dbstat"
        || (lower.starts_with("sqlite_") && lower != "sqlite_master" && lower != "sqlite_schema")
}

fn charge_bytes(used_bytes: &mut usize, add: usize, max_bytes: usize) -> Result<()> {
    let next = used_bytes.saturating_add(add);
    if next > max_bytes {
        return Err(Error::ResponseTooLarge { max_bytes });
    }
    *used_bytes = next;
    Ok(())
}

fn convert_and_charge_value(
    val: ValueRef<'_>,
    used_bytes: &mut usize,
    max_bytes: usize,
) -> Result<Value> {
    match val {
        ValueRef::Null => {
            charge_bytes(used_bytes, 4, max_bytes)?;
            Ok(Value::Null)
        }
        ValueRef::Integer(i) => {
            charge_bytes(used_bytes, json_int_len(i), max_bytes)?;
            Ok(Value::Number(i.into()))
        }
        ValueRef::Real(f) => match Number::from_f64(f) {
            Some(n) => {
                charge_bytes(used_bytes, n.to_string().len(), max_bytes)?;
                Ok(Value::Number(n))
            }
            None => {
                charge_bytes(used_bytes, 4, max_bytes)?;
                Ok(Value::Null)
            }
        },
        ValueRef::Text(bytes) => {
            let min_len = bytes.len().saturating_add(2);
            if used_bytes.saturating_add(min_len) > max_bytes {
                return Err(Error::ResponseTooLarge { max_bytes });
            }
            let text = String::from_utf8_lossy(bytes);
            charge_bytes(used_bytes, json_string_len(&text), max_bytes)?;
            Ok(Value::String(text.into_owned()))
        }
        ValueRef::Blob(bytes) => {
            let min_len = if bytes.is_empty() {
                2
            } else {
                bytes.len().saturating_mul(2).saturating_add(1)
            };
            if used_bytes.saturating_add(min_len) > max_bytes {
                return Err(Error::ResponseTooLarge { max_bytes });
            }
            charge_bytes(used_bytes, json_blob_len(bytes), max_bytes)?;
            Ok(Value::Array(
                bytes.iter().map(|b| Value::from(*b)).collect(),
            ))
        }
    }
}

fn json_int_len(i: i64) -> usize {
    if i == 0 {
        return 1;
    }
    let neg = usize::from(i < 0);
    let abs = i.unsigned_abs();
    neg + (abs.ilog10() as usize) + 1
}

fn json_string_len(s: &str) -> usize {
    let mut len = 2;
    for b in s.bytes() {
        len += match b {
            b'"' | b'\\' | b'\x08' | b'\x0c' | b'\n' | b'\r' | b'\t' => 2,
            0x00..=0x1f => 6,
            _ => 1,
        };
    }
    len
}

fn json_blob_len(bytes: &[u8]) -> usize {
    if bytes.is_empty() {
        return 2;
    }
    let mut len = 2 + (bytes.len() - 1);
    for &b in bytes {
        len += if b < 10 {
            1
        } else if b < 100 {
            2
        } else {
            3
        };
    }
    len
}

fn map_read_sql_error(err: rusqlite::Error) -> Error {
    match err {
        rusqlite::Error::MultipleStatement => Error::MultiStatementSql,
        rusqlite::Error::Empty => {
            Error::InvalidQuery("SQL statement must not be empty".to_string())
        }
        rusqlite::Error::InvalidParameterCount(expected, got) => Error::InvalidQuery(format!(
            "invalid parameter count: expected {expected}, got {got}"
        )),
        rusqlite::Error::InvalidParameterName(name) => {
            Error::InvalidQuery(format!("invalid parameter name '{name}'"))
        }
        rusqlite::Error::SqliteFailure(sqlite_err, _)
            if sqlite_err.code == ErrorCode::OperationInterrupted =>
        {
            Error::QueryTimeout
        }
        rusqlite::Error::SqliteFailure(sqlite_err, _) if sqlite_err.code == ErrorCode::TooBig => {
            Error::InvalidQuery("SQL statement or value exceeds size limit".to_string())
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
        rusqlite::Error::SqlInputError { error, msg, .. } => match error.code {
            ErrorCode::AuthorizationForStatementDenied | ErrorCode::ReadOnly => {
                Error::ReadOnlyViolation(msg)
            }
            ErrorCode::TooBig => {
                Error::InvalidQuery("SQL statement or value exceeds size limit".to_string())
            }
            _ => Error::InvalidQuery(msg),
        },
        rusqlite::Error::SqliteFailure(sqlite_err, msg)
            if sqlite_err.code == ErrorCode::Unknown =>
        {
            Error::InvalidQuery(msg.unwrap_or_else(|| "invalid SQL statement".to_string()))
        }
        other => Error::Sqlite(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorizer_table_filter_blocks_internal_tables_and_allows_schema() {
        for denied in [
            "_niblet_api_keys",
            "_NIBLET_API_KEYS",
            "dbstat",
            "DBSTAT",
            "sqlite_dbpage",
            "SQLITE_DBPAGE",
            "sqlite_dbdata",
            "sqlite_stmt",
            "sqlite_sequence",
            "sqlite_temp_master",
        ] {
            assert!(
                is_denied_read_table(denied),
                "expected {denied} to be denied"
            );
        }

        for allowed in [
            "sqlite_master",
            "SQLITE_MASTER",
            "sqlite_schema",
            "SQLITE_SCHEMA",
            "_niblet_meta",
            "_niblet_events",
            "_niblet_wakeups",
            "_niblet_wakeup_runs",
            "contacts",
        ] {
            assert!(
                !is_denied_read_table(allowed),
                "expected {allowed} to be allowed"
            );
        }
    }

    #[test]
    fn json_size_estimators_match_serde_json_output() {
        for i in [i64::MIN, -100, -1, 0, 1, 9, 10, 99, 100, i64::MAX] {
            assert_eq!(json_int_len(i), serde_json::to_string(&i).unwrap().len());
        }
        for s in ["", "hello", "a\"b\\c\n\t\r\x08\x0c\x01\x1f", "café 🚀"] {
            assert_eq!(json_string_len(s), serde_json::to_string(s).unwrap().len());
        }
        for blob in [vec![], vec![0], vec![0, 9, 10, 99, 100, 255]] {
            let val = Value::Array(blob.iter().map(|b| Value::from(*b)).collect());
            assert_eq!(
                json_blob_len(&blob),
                serde_json::to_string(&val).unwrap().len()
            );
        }
    }
}
