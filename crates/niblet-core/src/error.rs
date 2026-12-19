use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error(
        "invalid slug '{0}': must be 1-64 lowercase ASCII alphanumeric characters or single hyphens, not starting or ending with '-'"
    )]
    InvalidSlug(String),

    #[error(
        "invalid SQL identifier '{0}': must match [a-z][a-z0-9_]* and be at most 64 characters"
    )]
    InvalidIdentifier(String),

    #[error("table '{0}' is protected and cannot be modified directly")]
    ProtectedTable(String),

    #[error("invalid file path '{0}': {1}")]
    InvalidPath(String, String),

    #[error("smart doc '{0}' already exists")]
    DocAlreadyExists(String),

    #[error("smart doc '{0}' not found")]
    DocNotFound(String),

    #[error("file '{0}' not found")]
    FileNotFound(String),

    #[error("file '{0}' already exists")]
    FileAlreadyExists(String),

    #[error("table '{0}' already exists")]
    TableAlreadyExists(String),

    #[error("table '{0}' not found")]
    TableNotFound(String),

    #[error("column '{1}' not found in table '{0}'")]
    ColumnNotFound(String, String),

    #[error("invalid schema definition: {0}")]
    InvalidSchema(String),

    #[error("invalid query: {0}")]
    InvalidQuery(String),

    #[error("multi-statement SQL is not allowed")]
    MultiStatementSql,

    #[error("read-only SQL violation: {0}")]
    ReadOnlyViolation(String),

    #[error("SQL query timed out")]
    QueryTimeout,

    #[error("SQL response exceeds {max_bytes} byte limit")]
    ResponseTooLarge { max_bytes: usize },

    #[error("record not found")]
    NotFound,

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("invalid API key: {0}")]
    InvalidApiKey(String),

    #[error("unauthorized")]
    Unauthorized,

    #[error("API key has been revoked")]
    KeyRevoked,

    #[error("unsupported schema version {found} (maximum supported: {supported})")]
    UnsupportedSchemaVersion { found: u32, supported: u32 },

    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

impl Error {
    pub fn is_constraint_violation(&self) -> bool {
        matches!(
            self,
            Self::Sqlite(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::ConstraintViolation
        )
    }
}
