use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use niblet_core::{
    ApiKeyInfo, ApiKeyScope, ColumnDef, DocSummary, Error, Event, EventQuery, MintedApiKey,
    NewEvent, NewWakeup, QueryResult, ReadSqlOptions, Row, RowQuery, SmartDoc, Store, TableDef,
    TableInfo, UpdateWakeup, Wakeup, WakeupRun, clamp_sql_rows,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<Store>,
}

#[derive(Clone)]
struct AuthContext {
    doc: Arc<SmartDoc>,
    key: ApiKeyInfo,
}

impl AuthContext {
    fn require(&self, scope: ApiKeyScope) -> Result<(), ApiError> {
        if self.key.allows(scope) {
            Ok(())
        } else {
            Err(ApiError::new(StatusCode::FORBIDDEN, "insufficient scope"))
        }
    }
}

#[derive(Debug)]
pub(crate) struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub(crate) fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub(crate) fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, message)
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorBody {
                error: self.message,
            }),
        )
            .into_response()
    }
}

impl From<Error> for ApiError {
    fn from(err: Error) -> Self {
        match err {
            Error::InvalidSlug(_) => Self::new(StatusCode::BAD_REQUEST, "invalid smart doc slug"),
            Error::InvalidIdentifier(_) => Self::new(StatusCode::BAD_REQUEST, "invalid identifier"),
            Error::ProtectedTable(table) => Self::new(
                StatusCode::FORBIDDEN,
                format!("table '{table}' is protected"),
            ),
            Error::InvalidPath(_, reason) => Self::new(
                StatusCode::BAD_REQUEST,
                format!("invalid file path: {reason}"),
            ),
            Error::DocAlreadyExists(_) => {
                Self::new(StatusCode::CONFLICT, "smart doc already exists")
            }
            Error::DocNotFound(_) => Self::new(StatusCode::NOT_FOUND, "smart doc not found"),
            Error::FileNotFound(_) => Self::new(StatusCode::NOT_FOUND, "file not found"),
            Error::FileAlreadyExists(_) => Self::new(StatusCode::CONFLICT, "file already exists"),
            Error::TableAlreadyExists(_) => Self::new(StatusCode::CONFLICT, "table already exists"),
            Error::TableNotFound(_) => Self::new(StatusCode::NOT_FOUND, "table not found"),
            Error::ColumnNotFound(_, _) => Self::new(StatusCode::BAD_REQUEST, "column not found"),
            Error::InvalidSchema(msg) => Self::new(StatusCode::BAD_REQUEST, msg),
            Error::InvalidQuery(msg) => {
                let safe = if msg.contains('/') || msg.contains('\\') {
                    "invalid SQL query".to_string()
                } else {
                    msg
                };
                Self::new(StatusCode::BAD_REQUEST, safe)
            }
            Error::MultiStatementSql => Self::new(
                StatusCode::BAD_REQUEST,
                "multi-statement SQL is not allowed",
            ),
            Error::ReadOnlyViolation(_) => Self::new(
                StatusCode::FORBIDDEN,
                "SQL statement is not permitted in read-only mode",
            ),
            Error::QueryTimeout => Self::new(StatusCode::GATEWAY_TIMEOUT, "SQL query timed out"),
            Error::ResponseTooLarge { max_bytes } => Self::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("SQL response exceeds {max_bytes} byte limit"),
            ),
            Error::NotFound => Self::new(StatusCode::NOT_FOUND, "record not found"),
            Error::InvalidInput(msg) => Self::new(StatusCode::BAD_REQUEST, msg),
            Error::Conflict(msg) => Self::new(StatusCode::CONFLICT, msg),
            Error::InvalidApiKey(msg) => Self::new(StatusCode::BAD_REQUEST, msg),
            Error::Unauthorized => Self::unauthorized("unauthorized"),
            Error::KeyRevoked => Self::unauthorized("API key has been revoked"),
            Error::UnsupportedSchemaVersion { .. } => Self::internal("unsupported schema version"),
            Error::Sqlite(_) if err.is_constraint_violation() => {
                Self::new(StatusCode::CONFLICT, "database constraint violation")
            }
            Error::Sqlite(_) => Self::internal("database error"),
            Error::Io(_) => Self::internal("storage error"),
            Error::Json(_) => Self::new(StatusCode::BAD_REQUEST, "invalid JSON payload"),
        }
    }
}

pub(crate) async fn run_blocking<T, F>(f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| ApiError::internal("background task failed"))?
}

pub(crate) fn scoped_routes(state: AppState) -> Router {
    Router::new()
        .route("/api/v1/docs/{slug}", get(get_doc))
        .route("/api/v1/docs/{slug}/files", get(list_files))
        .route(
            "/api/v1/docs/{slug}/files/{*path}",
            get(read_file).put(write_file),
        )
        .route(
            "/api/v1/docs/{slug}/tables",
            get(list_tables).post(create_table),
        )
        .route("/api/v1/docs/{slug}/tables/{table}", delete(drop_table))
        .route(
            "/api/v1/docs/{slug}/tables/{table}/columns",
            post(add_column),
        )
        .route(
            "/api/v1/docs/{slug}/tables/{table}/rows",
            get(query_rows).post(insert_row),
        )
        .route(
            "/api/v1/docs/{slug}/tables/{table}/rows/{id}",
            get(get_row).patch(update_row).delete(delete_row),
        )
        .route("/api/v1/docs/{slug}/sql", post(read_sql))
        .route(
            "/api/v1/docs/{slug}/events",
            get(list_events).post(append_event),
        )
        .route(
            "/api/v1/docs/{slug}/wakeups",
            get(list_wakeups).post(create_wakeup),
        )
        .route("/api/v1/docs/{slug}/wakeups/due", get(list_due_wakeups))
        .route(
            "/api/v1/docs/{slug}/wakeups/{id}",
            patch(update_wakeup).delete(delete_wakeup),
        )
        .route(
            "/api/v1/docs/{slug}/wakeups/{id}/runs",
            get(list_wakeup_runs),
        )
        .route(
            "/api/v1/docs/{slug}/wakeups/{id}/claim",
            post(claim_wakeup_run),
        )
        .route(
            "/api/v1/docs/{slug}/wakeup-runs/{run_id}/complete",
            post(complete_wakeup_run),
        )
        .route(
            "/api/v1/docs/{slug}/wakeup-runs/{run_id}/fail",
            post(fail_wakeup_run),
        )
        .route("/api/v1/docs/{slug}/keys", get(list_keys).post(mint_key))
        .route("/api/v1/docs/{slug}/keys/{id}", delete(revoke_key))
        .route_layer(middleware::from_fn_with_state(state.clone(), bearer_auth))
        .with_state(state)
}

async fn bearer_auth(
    State(state): State<AppState>,
    Path(params): Path<HashMap<String, String>>,
    mut req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let token = extract_bearer_token(&req).ok_or_else(|| ApiError::unauthorized("unauthorized"))?;
    let slug = params
        .get("slug")
        .cloned()
        .ok_or_else(|| ApiError::unauthorized("unauthorized"))?;

    let store = Arc::clone(&state.store);
    let auth = run_blocking(move || {
        let doc = match store.open_cached(&slug) {
            Ok(doc) => doc,
            Err(Error::DocNotFound(_) | Error::InvalidSlug(_)) => {
                return Err(ApiError::unauthorized("unauthorized"));
            }
            Err(err) => return Err(ApiError::from(err)),
        };
        let key = doc.verify_api_key(&token)?;
        Ok(AuthContext { doc, key })
    })
    .await?;

    req.extensions_mut().insert(auth);
    Ok(next.run(req).await)
}

pub(crate) fn extract_bearer_token(req: &Request) -> Option<String> {
    let raw = req.headers().get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = raw.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Bearer") {
        return None;
    }
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    Some(token.to_string())
}

async fn get_doc(Extension(auth): Extension<AuthContext>) -> Result<Json<DocSummary>, ApiError> {
    auth.require(ApiKeyScope::Read)?;
    let doc = auth.doc;
    let summary = run_blocking(move || Ok(doc.metadata()?)).await?;
    Ok(Json(summary))
}

#[derive(Serialize)]
pub(crate) struct FilesResponse {
    pub(crate) files: Vec<String>,
}

async fn list_files(
    Extension(auth): Extension<AuthContext>,
) -> Result<Json<FilesResponse>, ApiError> {
    auth.require(ApiKeyScope::Read)?;
    let doc = auth.doc;
    let files = run_blocking(move || Ok(doc.list_files()?)).await?;
    Ok(Json(FilesResponse { files }))
}

#[derive(Deserialize)]
struct FilePathParams {
    path: String,
}

#[derive(Serialize)]
pub(crate) struct FileContentResponse {
    pub(crate) path: String,
    pub(crate) content: String,
}

async fn read_file(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<FilePathParams>,
) -> Result<Json<FileContentResponse>, ApiError> {
    auth.require(ApiKeyScope::Read)?;
    let doc = auth.doc;
    let path = params.path;
    let resp = run_blocking(move || {
        let content = doc.read_file(&path)?;
        Ok(FileContentResponse { path, content })
    })
    .await?;
    Ok(Json(resp))
}

#[derive(Deserialize)]
pub(crate) struct WriteFileRequest {
    pub(crate) content: String,
}

#[derive(Serialize)]
pub(crate) struct WriteFileResponse {
    pub(crate) path: String,
    pub(crate) bytes: usize,
}

async fn write_file(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<FilePathParams>,
    Json(body): Json<WriteFileRequest>,
) -> Result<Json<WriteFileResponse>, ApiError> {
    auth.require(ApiKeyScope::Write)?;
    let doc = auth.doc;
    let path = params.path;
    let resp = run_blocking(move || {
        let bytes = body.content.len();
        doc.write_file(&path, &body.content)?;
        Ok(WriteFileResponse { path, bytes })
    })
    .await?;
    Ok(Json(resp))
}

#[derive(Deserialize, Default)]
struct ListTablesQuery {
    #[serde(default)]
    include_internal: bool,
}

#[derive(Serialize)]
pub(crate) struct TablesResponse {
    pub(crate) tables: Vec<TableInfo>,
}

async fn list_tables(
    Extension(auth): Extension<AuthContext>,
    Query(query): Query<ListTablesQuery>,
) -> Result<Json<TablesResponse>, ApiError> {
    auth.require(ApiKeyScope::Read)?;
    let doc = auth.doc;
    let tables = run_blocking(move || Ok(doc.list_tables(query.include_internal)?)).await?;
    Ok(Json(TablesResponse { tables }))
}

async fn create_table(
    Extension(auth): Extension<AuthContext>,
    Json(def): Json<TableDef>,
) -> Result<(StatusCode, Json<TableInfo>), ApiError> {
    auth.require(ApiKeyScope::Admin)?;
    let doc = auth.doc;
    let info = run_blocking(move || {
        let name = def.name.clone();
        doc.create_table(&def)?;
        let table = doc
            .list_tables(false)?
            .into_iter()
            .find(|t| t.name == name)
            .ok_or(Error::TableNotFound(name))?;
        Ok(table)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(info)))
}

#[derive(Deserialize)]
struct TablePathParams {
    table: String,
}

async fn add_column(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<TablePathParams>,
    Json(col): Json<ColumnDef>,
) -> Result<Json<TableInfo>, ApiError> {
    auth.require(ApiKeyScope::Admin)?;
    let doc = auth.doc;
    let table_name = params.table;
    let info = run_blocking(move || {
        doc.add_column(&table_name, &col)?;
        let table = doc
            .list_tables(false)?
            .into_iter()
            .find(|t| t.name == table_name)
            .ok_or(Error::TableNotFound(table_name))?;
        Ok(table)
    })
    .await?;
    Ok(Json(info))
}

async fn drop_table(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<TablePathParams>,
) -> Result<StatusCode, ApiError> {
    auth.require(ApiKeyScope::Admin)?;
    let doc = auth.doc;
    let table_name = params.table;
    run_blocking(move || {
        doc.drop_table(&table_name)?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Default)]
pub(crate) struct QueryRowsParams {
    pub(crate) order_by: Option<String>,
    #[serde(default)]
    pub(crate) descending: bool,
    pub(crate) limit: Option<usize>,
    pub(crate) offset: Option<usize>,
}

#[derive(Serialize)]
pub(crate) struct RowsResponse {
    pub(crate) rows: Vec<Row>,
}

async fn query_rows(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<TablePathParams>,
    Query(query): Query<QueryRowsParams>,
) -> Result<Json<RowsResponse>, ApiError> {
    auth.require(ApiKeyScope::Read)?;
    let doc = auth.doc;
    let table_name = params.table;
    let row_query = RowQuery {
        filters: Vec::new(),
        order_by: query.order_by,
        descending: query.descending,
        limit: Some(clamp_sql_rows(query.limit)),
        offset: query.offset,
    };
    let rows = run_blocking(move || Ok(doc.query_rows(&table_name, &row_query)?)).await?;
    Ok(Json(RowsResponse { rows }))
}

async fn insert_row(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<TablePathParams>,
    Json(values): Json<Row>,
) -> Result<(StatusCode, Json<Row>), ApiError> {
    auth.require(ApiKeyScope::Write)?;
    let doc = auth.doc;
    let table_name = params.table;
    let row = run_blocking(move || Ok(doc.insert_row(&table_name, &values)?)).await?;
    Ok((StatusCode::CREATED, Json(row)))
}

#[derive(Deserialize)]
struct RowPathParams {
    table: String,
    id: String,
}

async fn get_row(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<RowPathParams>,
) -> Result<Json<Row>, ApiError> {
    auth.require(ApiKeyScope::Read)?;
    let doc = auth.doc;
    let row = run_blocking(move || Ok(doc.get_row(&params.table, params.id)?)).await?;
    Ok(Json(row))
}

async fn update_row(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<RowPathParams>,
    Json(patch): Json<Row>,
) -> Result<Json<Row>, ApiError> {
    auth.require(ApiKeyScope::Write)?;
    let doc = auth.doc;
    let row = run_blocking(move || Ok(doc.update_row(&params.table, params.id, &patch)?)).await?;
    Ok(Json(row))
}

async fn delete_row(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<RowPathParams>,
) -> Result<StatusCode, ApiError> {
    auth.require(ApiKeyScope::Write)?;
    let doc = auth.doc;
    run_blocking(move || {
        doc.delete_row(&params.table, params.id)?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub(crate) struct SqlRequest {
    pub(crate) sql: String,
    #[serde(default)]
    pub(crate) params: Vec<Value>,
    pub(crate) max_rows: Option<usize>,
    pub(crate) timeout_ms: Option<u64>,
}

async fn read_sql(
    Extension(auth): Extension<AuthContext>,
    Json(req): Json<SqlRequest>,
) -> Result<Json<QueryResult>, ApiError> {
    auth.require(ApiKeyScope::Sql)?;
    let doc = auth.doc;
    let options = ReadSqlOptions::from_request(req.max_rows, req.timeout_ms);
    let result =
        run_blocking(move || Ok(doc.read_sql_with_options(&req.sql, &req.params, options)?))
            .await?;
    Ok(Json(result))
}

#[derive(Deserialize, Default)]
pub(crate) struct ListEventsParams {
    pub(crate) subject: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) limit: Option<usize>,
    pub(crate) offset: Option<usize>,
    #[serde(default)]
    pub(crate) descending: Option<bool>,
}

#[derive(Serialize)]
pub(crate) struct EventsResponse {
    pub(crate) events: Vec<Event>,
}

async fn list_events(
    Extension(auth): Extension<AuthContext>,
    Query(query): Query<ListEventsParams>,
) -> Result<Json<EventsResponse>, ApiError> {
    auth.require(ApiKeyScope::Read)?;
    let doc = auth.doc;
    let event_query = EventQuery {
        subject: query.subject,
        source: query.source,
        limit: Some(clamp_sql_rows(query.limit)),
        offset: query.offset,
        descending: query.descending.unwrap_or(false),
    };
    let events = run_blocking(move || Ok(doc.list_events(&event_query)?)).await?;
    Ok(Json(EventsResponse { events }))
}

async fn append_event(
    Extension(auth): Extension<AuthContext>,
    Json(new_event): Json<NewEvent>,
) -> Result<(StatusCode, Json<Event>), ApiError> {
    auth.require(ApiKeyScope::Write)?;
    let doc = auth.doc;
    let event = run_blocking(move || Ok(doc.append_event(new_event)?)).await?;
    Ok((StatusCode::CREATED, Json(event)))
}

#[derive(Serialize)]
pub(crate) struct WakeupsResponse {
    pub(crate) wakeups: Vec<Wakeup>,
}

#[derive(Serialize)]
pub(crate) struct WakeupRunsResponse {
    pub(crate) runs: Vec<WakeupRun>,
}

#[derive(Deserialize, Default)]
pub(crate) struct DueWakeupsQuery {
    pub(crate) now: Option<String>,
}

#[derive(Deserialize, Default)]
pub(crate) struct ListWakeupRunsQuery {
    pub(crate) limit: Option<usize>,
}

#[derive(Deserialize)]
pub(crate) struct ClaimWakeupRunRequest {
    pub(crate) lease_seconds: i64,
    pub(crate) now: Option<String>,
}

#[derive(Deserialize, Default)]
pub(crate) struct CompleteWakeupRunRequest {
    pub(crate) next_run_at: Option<String>,
    pub(crate) now: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct FailWakeupRunRequest {
    pub(crate) error: String,
    pub(crate) retry_at: Option<String>,
    pub(crate) now: Option<String>,
}

async fn list_wakeups(
    Extension(auth): Extension<AuthContext>,
) -> Result<Json<WakeupsResponse>, ApiError> {
    auth.require(ApiKeyScope::Read)?;
    let doc = auth.doc;
    let wakeups = run_blocking(move || Ok(doc.list_wakeups()?)).await?;
    Ok(Json(WakeupsResponse { wakeups }))
}

async fn list_due_wakeups(
    Extension(auth): Extension<AuthContext>,
    Query(query): Query<DueWakeupsQuery>,
) -> Result<Json<WakeupsResponse>, ApiError> {
    auth.require(ApiKeyScope::Read)?;
    let doc = auth.doc;
    let wakeups = run_blocking(move || Ok(doc.list_due_wakeups(query.now.as_deref())?)).await?;
    Ok(Json(WakeupsResponse { wakeups }))
}

async fn create_wakeup(
    Extension(auth): Extension<AuthContext>,
    Json(new_wakeup): Json<NewWakeup>,
) -> Result<(StatusCode, Json<Wakeup>), ApiError> {
    auth.require(ApiKeyScope::Write)?;
    let doc = auth.doc;
    let wakeup = run_blocking(move || Ok(doc.create_wakeup(new_wakeup)?)).await?;
    Ok((StatusCode::CREATED, Json(wakeup)))
}

#[derive(Deserialize)]
struct IdPathParams {
    id: String,
}

#[derive(Deserialize)]
struct RunIdPathParams {
    run_id: String,
}

async fn update_wakeup(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<IdPathParams>,
    Json(patch): Json<UpdateWakeup>,
) -> Result<Json<Wakeup>, ApiError> {
    auth.require(ApiKeyScope::Write)?;
    let doc = auth.doc;
    let wakeup = run_blocking(move || Ok(doc.update_wakeup(&params.id, patch)?)).await?;
    Ok(Json(wakeup))
}

async fn delete_wakeup(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<IdPathParams>,
) -> Result<StatusCode, ApiError> {
    auth.require(ApiKeyScope::Write)?;
    let doc = auth.doc;
    run_blocking(move || {
        doc.delete_wakeup(&params.id)?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_wakeup_runs(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<IdPathParams>,
    Query(query): Query<ListWakeupRunsQuery>,
) -> Result<Json<WakeupRunsResponse>, ApiError> {
    auth.require(ApiKeyScope::Read)?;
    let doc = auth.doc;
    let runs = run_blocking(move || Ok(doc.list_wakeup_runs(&params.id, query.limit)?)).await?;
    Ok(Json(WakeupRunsResponse { runs }))
}

async fn claim_wakeup_run(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<IdPathParams>,
    Json(req): Json<ClaimWakeupRunRequest>,
) -> Result<(StatusCode, Json<WakeupRun>), ApiError> {
    auth.require(ApiKeyScope::Write)?;
    let doc = auth.doc;
    let run = run_blocking(move || {
        Ok(doc.claim_wakeup_run(&params.id, req.lease_seconds, req.now.as_deref())?)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(run)))
}

async fn complete_wakeup_run(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<RunIdPathParams>,
    Json(req): Json<CompleteWakeupRunRequest>,
) -> Result<Json<WakeupRun>, ApiError> {
    auth.require(ApiKeyScope::Write)?;
    let doc = auth.doc;
    let run = run_blocking(move || {
        Ok(doc.complete_wakeup_run(
            &params.run_id,
            req.next_run_at.as_deref(),
            req.now.as_deref(),
        )?)
    })
    .await?;
    Ok(Json(run))
}

async fn fail_wakeup_run(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<RunIdPathParams>,
    Json(req): Json<FailWakeupRunRequest>,
) -> Result<Json<WakeupRun>, ApiError> {
    auth.require(ApiKeyScope::Write)?;
    let doc = auth.doc;
    let run = run_blocking(move || {
        Ok(doc.fail_wakeup_run(
            &params.run_id,
            &req.error,
            req.retry_at.as_deref(),
            req.now.as_deref(),
        )?)
    })
    .await?;
    Ok(Json(run))
}

#[derive(Serialize)]
pub(crate) struct KeysResponse {
    pub(crate) keys: Vec<ApiKeyInfo>,
}

async fn list_keys(
    Extension(auth): Extension<AuthContext>,
) -> Result<Json<KeysResponse>, ApiError> {
    auth.require(ApiKeyScope::Admin)?;
    let doc = auth.doc;
    let keys = run_blocking(move || Ok(doc.list_api_keys()?)).await?;
    Ok(Json(KeysResponse { keys }))
}

#[derive(Deserialize)]
pub(crate) struct MintKeyRequest {
    pub(crate) name: String,
    pub(crate) scopes: Vec<ApiKeyScope>,
}

async fn mint_key(
    Extension(auth): Extension<AuthContext>,
    Json(req): Json<MintKeyRequest>,
) -> Result<(StatusCode, Json<MintedApiKey>), ApiError> {
    auth.require(ApiKeyScope::Admin)?;
    let doc = auth.doc;
    let minted = run_blocking(move || Ok(doc.mint_api_key(&req.name, &req.scopes)?)).await?;
    Ok((StatusCode::CREATED, Json(minted)))
}

async fn revoke_key(
    Extension(auth): Extension<AuthContext>,
    Path(params): Path<IdPathParams>,
) -> Result<Json<ApiKeyInfo>, ApiError> {
    auth.require(ApiKeyScope::Admin)?;
    let doc = auth.doc;
    let info = run_blocking(move || Ok(doc.revoke_api_key(&params.id)?)).await?;
    Ok(Json(info))
}
