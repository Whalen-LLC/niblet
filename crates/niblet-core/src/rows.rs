use std::collections::{BTreeMap, HashSet};

use rusqlite::{
    Connection, OptionalExtension, params_from_iter,
    types::{Value as SqlValue, ValueRef},
};
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};

use crate::error::{Error, Result};
use crate::schema::{ColumnInfo, quote_ident, table_columns, table_exists};
use crate::validate::{validate_identifier, validate_user_table_name};

pub type Row = BTreeMap<String, Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    Eq,
    Ne,
    Lt,
    Lte,
    Gt,
    Gte,
    Like,
    IsNull,
    IsNotNull,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowFilter {
    pub column: String,
    pub op: FilterOp,
    #[serde(default)]
    pub value: Option<Value>,
}

impl RowFilter {
    pub fn eq(column: impl Into<String>, value: impl Into<Value>) -> Self {
        Self {
            column: column.into(),
            op: FilterOp::Eq,
            value: Some(value.into()),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RowQuery {
    #[serde(default)]
    pub filters: Vec<RowFilter>,
    pub order_by: Option<String>,
    #[serde(default)]
    pub descending: bool,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

pub(crate) fn json_to_sql(val: &Value) -> Result<SqlValue> {
    match val {
        Value::Null => Ok(SqlValue::Null),
        Value::Bool(b) => Ok(SqlValue::Integer(if *b { 1 } else { 0 })),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(SqlValue::Integer(i))
            } else if let Some(f) = n.as_f64() {
                if !f.is_finite() {
                    return Err(Error::InvalidQuery(
                        "numeric value must be finite".to_string(),
                    ));
                }
                Ok(SqlValue::Real(f))
            } else {
                Err(Error::InvalidQuery(
                    "numeric value out of SQLite range".to_string(),
                ))
            }
        }
        Value::String(s) => Ok(SqlValue::Text(s.clone())),
        Value::Array(_) | Value::Object(_) => Ok(SqlValue::Text(serde_json::to_string(val)?)),
    }
}

pub(crate) fn sql_ref_to_json(val: ValueRef<'_>) -> Value {
    match val {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Number(i.into()),
        ValueRef::Real(f) => Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        ValueRef::Text(bytes) => Value::String(String::from_utf8_lossy(bytes).into_owned()),
        ValueRef::Blob(bytes) => Value::Array(bytes.iter().map(|b| Value::from(*b)).collect()),
    }
}

fn row_from_sqlite(row: &rusqlite::Row<'_>, col_names: &[String]) -> rusqlite::Result<Row> {
    let mut map = BTreeMap::new();
    for (idx, name) in col_names.iter().enumerate() {
        let val = sql_ref_to_json(row.get_ref(idx)?);
        map.insert(name.clone(), val);
    }
    Ok(map)
}

fn load_user_table_columns(conn: &Connection, table: &str) -> Result<Vec<ColumnInfo>> {
    validate_user_table_name(table)?;
    if !table_exists(conn, table)? {
        return Err(Error::TableNotFound(table.to_string()));
    }
    table_columns(conn, table)
}

fn resolve_pk_column(columns: &[ColumnInfo], table: &str) -> Result<String> {
    let pks: Vec<&str> = columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.as_str())
        .collect();
    match pks.len() {
        0 => Ok("rowid".to_string()),
        1 => Ok(pks[0].to_string()),
        _ => Err(Error::InvalidQuery(format!(
            "table '{table}' has a composite primary key; use query_rows instead"
        ))),
    }
}

fn id_to_sql(columns: &[ColumnInfo], pk: &str, id: &Value) -> Result<SqlValue> {
    if let Value::String(s) = id {
        let is_int_pk = pk == "rowid"
            || columns
                .iter()
                .find(|c| c.name == pk)
                .is_some_and(|c| c.col_type.eq_ignore_ascii_case("INTEGER"));
        if is_int_pk && let Ok(i) = s.parse::<i64>() {
            return Ok(SqlValue::Integer(i));
        }
    }
    json_to_sql(id)
}

fn ensure_known_column(table: &str, known: &HashSet<&str>, col: &str) -> Result<()> {
    validate_identifier(col)?;
    if !known.contains(col) {
        return Err(Error::ColumnNotFound(table.to_string(), col.to_string()));
    }
    Ok(())
}

pub(crate) fn insert_row(conn: &Connection, table: &str, values: &Row) -> Result<Row> {
    let columns = load_user_table_columns(conn, table)?;
    if values.is_empty() {
        return Err(Error::InvalidQuery(
            "cannot insert an empty row".to_string(),
        ));
    }

    let known: HashSet<&str> = columns.iter().map(|c| c.name.as_str()).collect();
    let mut col_sql = Vec::with_capacity(values.len());
    let mut placeholders = Vec::with_capacity(values.len());
    let mut params = Vec::with_capacity(values.len());

    for (idx, (col, val)) in values.iter().enumerate() {
        ensure_known_column(table, &known, col)?;
        col_sql.push(quote_ident(col));
        placeholders.push(format!("?{}", idx + 1));
        params.push(json_to_sql(val)?);
    }

    let sql = format!(
        "INSERT INTO {} ({}) VALUES ({}) RETURNING *",
        quote_ident(table),
        col_sql.join(", "),
        placeholders.join(", ")
    );
    let mut stmt = conn.prepare(&sql)?;
    let out_cols: Vec<String> = (0..stmt.column_count())
        .map(|i| stmt.column_name(i).unwrap_or("").to_string())
        .collect();
    let inserted = stmt.query_row(params_from_iter(params), |row| {
        row_from_sqlite(row, &out_cols)
    })?;
    Ok(inserted)
}

pub(crate) fn query_rows(conn: &Connection, table: &str, query: &RowQuery) -> Result<Vec<Row>> {
    let columns = load_user_table_columns(conn, table)?;
    let known: HashSet<&str> = columns.iter().map(|c| c.name.as_str()).collect();

    let mut sql = format!("SELECT * FROM {}", quote_ident(table));
    let mut conditions = Vec::with_capacity(query.filters.len());
    let mut params: Vec<SqlValue> = Vec::new();

    for filter in &query.filters {
        ensure_known_column(table, &known, &filter.column)?;
        let col = quote_ident(&filter.column);
        match filter.op {
            FilterOp::IsNull => conditions.push(format!("{col} IS NULL")),
            FilterOp::IsNotNull => conditions.push(format!("{col} IS NOT NULL")),
            op => {
                let value = filter.value.as_ref().ok_or_else(|| {
                    Error::InvalidQuery(format!(
                        "filter on column '{}' requires a value",
                        filter.column
                    ))
                })?;
                let sql_op = match op {
                    FilterOp::Eq => "=",
                    FilterOp::Ne => "!=",
                    FilterOp::Lt => "<",
                    FilterOp::Lte => "<=",
                    FilterOp::Gt => ">",
                    FilterOp::Gte => ">=",
                    FilterOp::Like => "LIKE",
                    FilterOp::IsNull | FilterOp::IsNotNull => unreachable!(),
                };
                params.push(json_to_sql(value)?);
                conditions.push(format!("{col} {sql_op} ?{}", params.len()));
            }
        }
    }

    if !conditions.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&conditions.join(" AND "));
    }

    if let Some(order_by) = &query.order_by {
        ensure_known_column(table, &known, order_by)?;
        let dir = if query.descending { "DESC" } else { "ASC" };
        sql.push_str(&format!(" ORDER BY {} {dir}", quote_ident(order_by)));
    }

    match (query.limit, query.offset) {
        (Some(limit), Some(offset)) => {
            sql.push_str(&format!(
                " LIMIT ?{} OFFSET ?{}",
                params.len() + 1,
                params.len() + 2
            ));
            params.push(SqlValue::Integer(limit as i64));
            params.push(SqlValue::Integer(offset as i64));
        }
        (Some(limit), None) => {
            sql.push_str(&format!(" LIMIT ?{}", params.len() + 1));
            params.push(SqlValue::Integer(limit as i64));
        }
        (None, Some(offset)) => {
            sql.push_str(&format!(" LIMIT -1 OFFSET ?{}", params.len() + 1));
            params.push(SqlValue::Integer(offset as i64));
        }
        (None, None) => {}
    }

    let mut stmt = conn.prepare(&sql)?;
    let out_cols: Vec<String> = (0..stmt.column_count())
        .map(|i| stmt.column_name(i).unwrap_or("").to_string())
        .collect();
    let rows = stmt.query_map(params_from_iter(params), |row| {
        row_from_sqlite(row, &out_cols)
    })?;

    let mut result = Vec::new();
    for row in rows {
        result.push(row?);
    }
    Ok(result)
}

pub(crate) fn get_row(conn: &Connection, table: &str, id: &Value) -> Result<Row> {
    let columns = load_user_table_columns(conn, table)?;
    let pk = resolve_pk_column(&columns, table)?;
    let sql = format!(
        "SELECT * FROM {} WHERE {} = ?1 LIMIT 1",
        quote_ident(table),
        quote_ident(&pk)
    );
    let mut stmt = conn.prepare(&sql)?;
    let out_cols: Vec<String> = (0..stmt.column_count())
        .map(|i| stmt.column_name(i).unwrap_or("").to_string())
        .collect();
    let param = id_to_sql(&columns, &pk, id)?;
    stmt.query_row([param], |row| row_from_sqlite(row, &out_cols))
        .optional()?
        .ok_or(Error::NotFound)
}

pub(crate) fn update_row(conn: &Connection, table: &str, id: &Value, patch: &Row) -> Result<Row> {
    let columns = load_user_table_columns(conn, table)?;
    let pk = resolve_pk_column(&columns, table)?;
    if patch.is_empty() {
        return Err(Error::InvalidQuery(
            "cannot update row with empty patch".to_string(),
        ));
    }

    let known: HashSet<&str> = columns.iter().map(|c| c.name.as_str()).collect();
    let mut sets = Vec::with_capacity(patch.len());
    let mut params = Vec::with_capacity(patch.len() + 1);

    for (idx, (col, val)) in patch.iter().enumerate() {
        ensure_known_column(table, &known, col)?;
        sets.push(format!("{} = ?{}", quote_ident(col), idx + 1));
        params.push(json_to_sql(val)?);
    }
    params.push(id_to_sql(&columns, &pk, id)?);

    let sql = format!(
        "UPDATE {} SET {} WHERE {} = ?{} RETURNING *",
        quote_ident(table),
        sets.join(", "),
        quote_ident(&pk),
        params.len()
    );
    let mut stmt = conn.prepare(&sql)?;
    let out_cols: Vec<String> = (0..stmt.column_count())
        .map(|i| stmt.column_name(i).unwrap_or("").to_string())
        .collect();
    stmt.query_row(params_from_iter(params), |row| {
        row_from_sqlite(row, &out_cols)
    })
    .optional()?
    .ok_or(Error::NotFound)
}

pub(crate) fn delete_row(conn: &Connection, table: &str, id: &Value) -> Result<()> {
    let columns = load_user_table_columns(conn, table)?;
    let pk = resolve_pk_column(&columns, table)?;
    let sql = format!(
        "DELETE FROM {} WHERE {} = ?1",
        quote_ident(table),
        quote_ident(&pk)
    );
    let param = id_to_sql(&columns, &pk, id)?;
    let affected = conn.execute(&sql, [param])?;
    if affected == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}
