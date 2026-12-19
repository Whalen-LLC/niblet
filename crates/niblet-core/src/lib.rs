pub mod api_keys;
pub mod error;
pub mod events;
pub mod query;
pub mod rows;
pub mod schema;
pub mod store;
pub mod templates;
pub mod validate;
pub mod wakeups;

pub use api_keys::{ApiKeyInfo, ApiKeyScope, MintedApiKey};
pub use error::{Error, Result};
pub use events::{Event, EventQuery, NewEvent};
pub use query::{
    DEFAULT_MAX_ROWS, DEFAULT_QUERY_TIMEOUT, MAX_SQL_RESPONSE_BYTES, MAX_SQL_ROWS,
    MAX_SQL_TIMEOUT_MS, QueryResult, ReadSqlOptions, clamp_sql_rows, clamp_sql_timeout,
};
pub use rows::{FilterOp, Row, RowFilter, RowQuery};
pub use schema::{
    CURRENT_SCHEMA_VERSION, ColumnDef, ColumnInfo, ColumnType, DB_FILE, TableDef, TableInfo,
};
pub use store::{DocSummary, SmartDoc, Store};
pub use templates::{README_FILE, SOUL_FILE, VIEW_FILE};
pub use validate::{
    is_protected_table_name, validate_identifier, validate_markdown_rel_path, validate_slug,
    validate_user_table_name,
};
pub use wakeups::{
    DEFAULT_MAX_RETRIES, DEFAULT_WAKEUP_RUNS_LIMIT, MAX_LEASE_SECONDS, MAX_WAKEUP_RUNS_LIMIT,
    NewWakeup, ScheduleKind, UpdateWakeup, Wakeup, WakeupRun, WakeupRunStatus,
};

pub const APP_NAME: &str = "niblet";

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub(crate) fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_is_non_empty() {
        assert_eq!(APP_NAME, "niblet");
        assert!(!version().is_empty());
    }
}
