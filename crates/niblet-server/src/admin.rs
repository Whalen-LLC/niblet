use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use niblet_core::{
    ApiKeyInfo, DocSummary, EventQuery, MintedApiKey, NewWakeup, QueryResult, ReadSqlOptions, Row,
    RowQuery, SmartDoc, Store, UpdateWakeup, Wakeup, WakeupRun, clamp_sql_rows,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::api::{
    ApiError, ClaimWakeupRunRequest, CompleteWakeupRunRequest, DueWakeupsQuery, EventsResponse,
    FailWakeupRunRequest, FileContentResponse, FilesResponse, KeysResponse, ListEventsParams,
    ListWakeupRunsQuery, MintKeyRequest, QueryRowsParams, RowsResponse, SqlRequest, TablesResponse,
    WakeupRunsResponse, WakeupsResponse, WriteFileRequest, WriteFileResponse, extract_bearer_token,
    run_blocking,
};

#[derive(Clone)]
pub enum AdminAuthConfig {
    Disabled,
    Token { hash: [u8; 32] },
    DevInsecure,
}

impl fmt::Debug for AdminAuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disabled => f.write_str("AdminAuthConfig::Disabled"),
            Self::Token { .. } => f
                .debug_struct("AdminAuthConfig::Token")
                .field("hash", &"<redacted>")
                .finish(),
            Self::DevInsecure => f.write_str("AdminAuthConfig::DevInsecure"),
        }
    }
}

impl AdminAuthConfig {
    pub fn from_token(token: &str) -> Self {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return Self::Disabled;
        }
        Self::Token {
            hash: sha256_bytes(trimmed),
        }
    }

    pub fn resolve(token: Option<&str>, dev_insecure: Option<&str>) -> Self {
        if let Some(raw) = token
            && !raw.trim().is_empty()
        {
            return Self::from_token(raw);
        }
        if dev_insecure.is_some_and(is_truthy_env) {
            return Self::DevInsecure;
        }
        Self::Disabled
    }

    pub fn from_env() -> Self {
        let token = std::env::var("NIBLET_ADMIN_TOKEN").ok();
        let dev_insecure = std::env::var("NIBLET_DEV_INSECURE_ADMIN").ok();
        Self::resolve(token.as_deref(), dev_insecure.as_deref())
    }

    pub fn is_dev_insecure(&self) -> bool {
        matches!(self, Self::DevInsecure)
    }

    pub fn mode_label(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Token { .. } => "token",
            Self::DevInsecure => "dev-insecure",
        }
    }

    pub(crate) fn verify(&self, provided_token: Option<&str>) -> Result<(), ApiError> {
        match self {
            Self::DevInsecure => Ok(()),
            Self::Disabled => Err(ApiError::unauthorized("unauthorized")),
            Self::Token { hash } => {
                let Some(token) = provided_token else {
                    return Err(ApiError::unauthorized("unauthorized"));
                };
                let provided_hash = sha256_bytes(token);
                if bool::from(provided_hash.ct_eq(hash)) {
                    Ok(())
                } else {
                    Err(ApiError::unauthorized("unauthorized"))
                }
            }
        }
    }
}

fn sha256_bytes(value: &str) -> [u8; 32] {
    let digest = Sha256::digest(value.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn is_truthy_env(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed == "1" || trimmed.eq_ignore_ascii_case("true")
}

pub fn is_loopback_bind(addr: &str) -> bool {
    let trimmed = addr.trim();
    if let Ok(socket_addr) = trimmed.parse::<SocketAddr>() {
        return socket_addr.ip().is_loopback();
    }
    if let Some((host, port)) = trimmed.rsplit_once(':') {
        return host.eq_ignore_ascii_case("localhost") && port.parse::<u16>().is_ok();
    }
    false
}

pub fn validate_bind_for_admin_auth(addr: &str, auth: &AdminAuthConfig) -> Result<(), String> {
    if auth.is_dev_insecure() && !is_loopback_bind(addr) {
        return Err(format!(
            "refusing to start with NIBLET_DEV_INSECURE_ADMIN enabled on non-loopback bind address '{addr}'; bind to a loopback address (e.g. 127.0.0.1:8787 or [::1]:8787) or set NIBLET_ADMIN_TOKEN"
        ));
    }
    Ok(())
}

#[derive(Clone)]
struct AdminState {
    store: Arc<Store>,
    auth: AdminAuthConfig,
}

pub(crate) fn admin_routes(store: Arc<Store>, auth: AdminAuthConfig) -> Router {
    let state = AdminState { store, auth };
    Router::new()
        .route("/api/v1/admin/docs", get(list_docs).post(create_doc))
        .route("/api/v1/admin/docs/{slug}", get(get_doc).delete(delete_doc))
        .route("/api/v1/admin/docs/{slug}/files", get(list_files))
        .route(
            "/api/v1/admin/docs/{slug}/files/{*path}",
            get(read_file).put(write_file),
        )
        .route("/api/v1/admin/docs/{slug}/tables", get(list_tables))
        .route(
            "/api/v1/admin/docs/{slug}/tables/{table}/rows",
            get(query_rows),
        )
        .route("/api/v1/admin/docs/{slug}/sql", post(read_sql))
        .route("/api/v1/admin/docs/{slug}/events", get(list_events))
        .route(
            "/api/v1/admin/docs/{slug}/wakeups",
            get(list_wakeups).post(create_wakeup),
        )
        .route(
            "/api/v1/admin/docs/{slug}/wakeups/due",
            get(list_due_wakeups),
        )
        .route(
            "/api/v1/admin/docs/{slug}/wakeups/{id}",
            patch(update_wakeup).delete(delete_wakeup),
        )
        .route(
            "/api/v1/admin/docs/{slug}/wakeups/{id}/runs",
            get(list_wakeup_runs),
        )
        .route(
            "/api/v1/admin/docs/{slug}/wakeups/{id}/claim",
            post(claim_wakeup_run),
        )
        .route(
            "/api/v1/admin/docs/{slug}/wakeup-runs/{run_id}/complete",
            post(complete_wakeup_run),
        )
        .route(
            "/api/v1/admin/docs/{slug}/wakeup-runs/{run_id}/fail",
            post(fail_wakeup_run),
        )
        .route(
            "/api/v1/admin/docs/{slug}/keys",
            get(list_keys).post(mint_key),
        )
        .route("/api/v1/admin/docs/{slug}/keys/{id}", delete(revoke_key))
        .route_layer(middleware::from_fn_with_state(state.clone(), admin_auth))
        .with_state(state)
}

async fn admin_auth(
    State(state): State<AdminState>,
    req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let token = extract_bearer_token(&req);
    state.auth.verify(token.as_deref())?;
    Ok(next.run(req).await)
}

#[derive(Serialize)]
struct DocsResponse {
    docs: Vec<DocSummary>,
}

async fn list_docs(State(state): State<AdminState>) -> Result<Json<DocsResponse>, ApiError> {
    let store = Arc::clone(&state.store);
    let docs = run_blocking(move || Ok(store.list_docs()?)).await?;
    Ok(Json(DocsResponse { docs }))
}

#[derive(Deserialize)]
struct CreateDocRequest {
    slug: String,
    title: String,
    #[serde(default)]
    description: String,
}

async fn create_doc(
    State(state): State<AdminState>,
    Json(req): Json<CreateDocRequest>,
) -> Result<(StatusCode, Json<DocSummary>), ApiError> {
    let title = req.title.trim().to_string();
    if title.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "title must not be empty",
        ));
    }
    let store = Arc::clone(&state.store);
    let summary = run_blocking(move || {
        let doc = store.create_doc(&req.slug, &title, &req.description)?;
        Ok(doc.metadata()?)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(summary)))
}

async fn get_doc(
    State(state): State<AdminState>,
    Path(slug): Path<String>,
) -> Result<Json<DocSummary>, ApiError> {
    let store = Arc::clone(&state.store);
    let summary = run_blocking(move || {
        let doc = store.open_cached(&slug)?;
        Ok(doc.metadata()?)
    })
    .await?;
    Ok(Json(summary))
}

async fn delete_doc(
    State(state): State<AdminState>,
    Path(slug): Path<String>,
) -> Result<StatusCode, ApiError> {
    let store = Arc::clone(&state.store);
    run_blocking(move || {
        store.delete_doc(&slug)?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_files(
    State(state): State<AdminState>,
    Path(slug): Path<String>,
) -> Result<Json<FilesResponse>, ApiError> {
    let store = Arc::clone(&state.store);
    let files = run_blocking(move || {
        let doc = store.open_cached(&slug)?;
        Ok(doc.list_files()?)
    })
    .await?;
    Ok(Json(FilesResponse { files }))
}

#[derive(Deserialize)]
struct DocFilePathParams {
    slug: String,
    path: String,
}

async fn read_file(
    State(state): State<AdminState>,
    Path(params): Path<DocFilePathParams>,
) -> Result<Json<FileContentResponse>, ApiError> {
    let store = Arc::clone(&state.store);
    let resp = run_blocking(move || {
        let doc = store.open_cached(&params.slug)?;
        let content = doc.read_file(&params.path)?;
        Ok(FileContentResponse {
            path: params.path,
            content,
        })
    })
    .await?;
    Ok(Json(resp))
}

async fn write_file(
    State(state): State<AdminState>,
    Path(params): Path<DocFilePathParams>,
    headers: HeaderMap,
    Json(body): Json<WriteFileRequest>,
) -> Result<Json<WriteFileResponse>, ApiError> {
    let create_only = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim() == "*");
    let store = Arc::clone(&state.store);
    let resp = run_blocking(move || {
        let doc = store.open_cached(&params.slug)?;
        let bytes = body.content.len();
        if create_only {
            doc.create_file(&params.path, &body.content)?;
        } else {
            doc.write_file(&params.path, &body.content)?;
        }
        Ok(WriteFileResponse {
            path: params.path,
            bytes,
        })
    })
    .await?;
    Ok(Json(resp))
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
struct AdminListTablesQuery {
    #[serde(default = "default_true")]
    include_internal: bool,
}

async fn list_tables(
    State(state): State<AdminState>,
    Path(slug): Path<String>,
    Query(query): Query<AdminListTablesQuery>,
) -> Result<Json<TablesResponse>, ApiError> {
    let store = Arc::clone(&state.store);
    let tables = run_blocking(move || {
        let doc = store.open_cached(&slug)?;
        Ok(doc.list_tables(query.include_internal)?)
    })
    .await?;
    Ok(Json(TablesResponse { tables }))
}

#[derive(Deserialize)]
struct DocTablePathParams {
    slug: String,
    table: String,
}

async fn query_rows(
    State(state): State<AdminState>,
    Path(params): Path<DocTablePathParams>,
    Query(query): Query<QueryRowsParams>,
) -> Result<Json<RowsResponse>, ApiError> {
    let store = Arc::clone(&state.store);
    let limit = clamp_sql_rows(query.limit);
    let rows = run_blocking(move || {
        let doc = store.open_cached(&params.slug)?;
        let rows = match params.table.as_str() {
            "_niblet_meta" | "_niblet_events" | "_niblet_wakeups" | "_niblet_wakeup_runs" => {
                read_safe_internal_rows(&doc, &params.table, limit, query.offset.unwrap_or(0))?
            }
            _ => {
                let row_query = RowQuery {
                    filters: Vec::new(),
                    order_by: query.order_by,
                    descending: query.descending,
                    limit: Some(limit),
                    offset: query.offset,
                };
                doc.query_rows(&params.table, &row_query)?
            }
        };
        Ok(rows)
    })
    .await?;
    Ok(Json(RowsResponse { rows }))
}

fn read_safe_internal_rows(
    doc: &SmartDoc,
    table: &str,
    limit: usize,
    offset: usize,
) -> Result<Vec<Row>, niblet_core::Error> {
    let sql = format!("SELECT * FROM \"{table}\" ORDER BY rowid LIMIT ?1 OFFSET ?2");
    let params = [
        Value::from(limit as i64),
        Value::from(offset.min(i64::MAX as usize) as i64),
    ];
    let options = ReadSqlOptions::from_request(Some(limit), None);
    let result = doc.read_sql_with_options(&sql, &params, options)?;
    let rows = result
        .rows
        .into_iter()
        .map(|vals| result.columns.iter().cloned().zip(vals).collect::<Row>())
        .collect();
    Ok(rows)
}

async fn read_sql(
    State(state): State<AdminState>,
    Path(slug): Path<String>,
    Json(req): Json<SqlRequest>,
) -> Result<Json<QueryResult>, ApiError> {
    let store = Arc::clone(&state.store);
    let options = ReadSqlOptions::from_request(req.max_rows, req.timeout_ms);
    let result = run_blocking(move || {
        let doc = store.open_cached(&slug)?;
        Ok(doc.read_sql_with_options(&req.sql, &req.params, options)?)
    })
    .await?;
    Ok(Json(result))
}

async fn list_events(
    State(state): State<AdminState>,
    Path(slug): Path<String>,
    Query(query): Query<ListEventsParams>,
) -> Result<Json<EventsResponse>, ApiError> {
    let store = Arc::clone(&state.store);
    let event_query = EventQuery {
        subject: query.subject,
        source: query.source,
        limit: Some(clamp_sql_rows(query.limit)),
        offset: query.offset,
        descending: query.descending.unwrap_or(false),
    };
    let events = run_blocking(move || {
        let doc = store.open_cached(&slug)?;
        Ok(doc.list_events(&event_query)?)
    })
    .await?;
    Ok(Json(EventsResponse { events }))
}

async fn list_wakeups(
    State(state): State<AdminState>,
    Path(slug): Path<String>,
) -> Result<Json<WakeupsResponse>, ApiError> {
    let store = Arc::clone(&state.store);
    let wakeups = run_blocking(move || {
        let doc = store.open_cached(&slug)?;
        Ok(doc.list_wakeups()?)
    })
    .await?;
    Ok(Json(WakeupsResponse { wakeups }))
}

async fn list_due_wakeups(
    State(state): State<AdminState>,
    Path(slug): Path<String>,
    Query(query): Query<DueWakeupsQuery>,
) -> Result<Json<WakeupsResponse>, ApiError> {
    let store = Arc::clone(&state.store);
    let wakeups = run_blocking(move || {
        let doc = store.open_cached(&slug)?;
        Ok(doc.list_due_wakeups(query.now.as_deref())?)
    })
    .await?;
    Ok(Json(WakeupsResponse { wakeups }))
}

async fn create_wakeup(
    State(state): State<AdminState>,
    Path(slug): Path<String>,
    Json(new_wakeup): Json<NewWakeup>,
) -> Result<(StatusCode, Json<Wakeup>), ApiError> {
    let store = Arc::clone(&state.store);
    let wakeup = run_blocking(move || {
        let doc = store.open_cached(&slug)?;
        Ok(doc.create_wakeup(new_wakeup)?)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(wakeup)))
}

#[derive(Deserialize)]
struct DocIdPathParams {
    slug: String,
    id: String,
}

#[derive(Deserialize)]
struct DocRunIdPathParams {
    slug: String,
    run_id: String,
}

async fn update_wakeup(
    State(state): State<AdminState>,
    Path(params): Path<DocIdPathParams>,
    Json(patch): Json<UpdateWakeup>,
) -> Result<Json<Wakeup>, ApiError> {
    let store = Arc::clone(&state.store);
    let wakeup = run_blocking(move || {
        let doc = store.open_cached(&params.slug)?;
        Ok(doc.update_wakeup(&params.id, patch)?)
    })
    .await?;
    Ok(Json(wakeup))
}

async fn delete_wakeup(
    State(state): State<AdminState>,
    Path(params): Path<DocIdPathParams>,
) -> Result<StatusCode, ApiError> {
    let store = Arc::clone(&state.store);
    run_blocking(move || {
        let doc = store.open_cached(&params.slug)?;
        doc.delete_wakeup(&params.id)?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_wakeup_runs(
    State(state): State<AdminState>,
    Path(params): Path<DocIdPathParams>,
    Query(query): Query<ListWakeupRunsQuery>,
) -> Result<Json<WakeupRunsResponse>, ApiError> {
    let store = Arc::clone(&state.store);
    let runs = run_blocking(move || {
        let doc = store.open_cached(&params.slug)?;
        Ok(doc.list_wakeup_runs(&params.id, query.limit)?)
    })
    .await?;
    Ok(Json(WakeupRunsResponse { runs }))
}

async fn claim_wakeup_run(
    State(state): State<AdminState>,
    Path(params): Path<DocIdPathParams>,
    Json(req): Json<ClaimWakeupRunRequest>,
) -> Result<(StatusCode, Json<WakeupRun>), ApiError> {
    let store = Arc::clone(&state.store);
    let run = run_blocking(move || {
        let doc = store.open_cached(&params.slug)?;
        Ok(doc.claim_wakeup_run(&params.id, req.lease_seconds, req.now.as_deref())?)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(run)))
}

async fn complete_wakeup_run(
    State(state): State<AdminState>,
    Path(params): Path<DocRunIdPathParams>,
    Json(req): Json<CompleteWakeupRunRequest>,
) -> Result<Json<WakeupRun>, ApiError> {
    let store = Arc::clone(&state.store);
    let run = run_blocking(move || {
        let doc = store.open_cached(&params.slug)?;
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
    State(state): State<AdminState>,
    Path(params): Path<DocRunIdPathParams>,
    Json(req): Json<FailWakeupRunRequest>,
) -> Result<Json<WakeupRun>, ApiError> {
    let store = Arc::clone(&state.store);
    let run = run_blocking(move || {
        let doc = store.open_cached(&params.slug)?;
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

async fn list_keys(
    State(state): State<AdminState>,
    Path(slug): Path<String>,
) -> Result<Json<KeysResponse>, ApiError> {
    let store = Arc::clone(&state.store);
    let keys = run_blocking(move || {
        let doc = store.open_cached(&slug)?;
        Ok(doc.list_api_keys()?)
    })
    .await?;
    Ok(Json(KeysResponse { keys }))
}

async fn mint_key(
    State(state): State<AdminState>,
    Path(slug): Path<String>,
    Json(req): Json<MintKeyRequest>,
) -> Result<(StatusCode, Json<MintedApiKey>), ApiError> {
    let store = Arc::clone(&state.store);
    let minted = run_blocking(move || {
        let doc = store.open_cached(&slug)?;
        Ok(doc.mint_api_key(&req.name, &req.scopes)?)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(minted)))
}

async fn revoke_key(
    State(state): State<AdminState>,
    Path(params): Path<DocIdPathParams>,
) -> Result<Json<ApiKeyInfo>, ApiError> {
    let store = Arc::clone(&state.store);
    let info = run_blocking(move || {
        let doc = store.open_cached(&params.slug)?;
        Ok(doc.revoke_api_key(&params.id)?)
    })
    .await?;
    Ok(Json(info))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_auth_config_precedence_and_fail_closed() {
        assert!(matches!(
            AdminAuthConfig::resolve(None, None),
            AdminAuthConfig::Disabled
        ));
        assert!(matches!(
            AdminAuthConfig::resolve(Some(""), Some("")),
            AdminAuthConfig::Disabled
        ));
        assert!(matches!(
            AdminAuthConfig::resolve(Some("   "), Some("0")),
            AdminAuthConfig::Disabled
        ));
        assert!(matches!(
            AdminAuthConfig::resolve(Some("   "), Some("false")),
            AdminAuthConfig::Disabled
        ));
        assert!(matches!(
            AdminAuthConfig::resolve(None, Some("1")),
            AdminAuthConfig::DevInsecure
        ));
        assert!(matches!(
            AdminAuthConfig::resolve(None, Some("TRUE")),
            AdminAuthConfig::DevInsecure
        ));
        assert!(matches!(
            AdminAuthConfig::resolve(Some("secret"), Some("1")),
            AdminAuthConfig::Token { .. }
        ));
    }

    #[test]
    fn verify_token_and_redacted_debug() {
        let cfg = AdminAuthConfig::from_token("top-secret-token");
        assert!(cfg.verify(Some("top-secret-token")).is_ok());
        assert!(cfg.verify(Some("top-secret-toke")).is_err());
        assert!(cfg.verify(Some("wrong")).is_err());
        assert!(cfg.verify(None).is_err());
        assert!(!format!("{cfg:?}").contains("top-secret-token"));
    }

    #[test]
    fn dev_insecure_requires_loopback_bind() {
        assert!(is_loopback_bind("127.0.0.1:8787"));
        assert!(is_loopback_bind("[::1]:8787"));
        assert!(is_loopback_bind("localhost:8787"));
        assert!(!is_loopback_bind("0.0.0.0:8787"));
        assert!(!is_loopback_bind("[::]:8787"));
        assert!(!is_loopback_bind("192.168.1.10:8787"));

        assert!(
            validate_bind_for_admin_auth("127.0.0.1:8787", &AdminAuthConfig::DevInsecure).is_ok()
        );
        assert!(validate_bind_for_admin_auth("[::1]:8787", &AdminAuthConfig::DevInsecure).is_ok());
        assert!(
            validate_bind_for_admin_auth("localhost:8787", &AdminAuthConfig::DevInsecure).is_ok()
        );
        assert!(
            validate_bind_for_admin_auth("0.0.0.0:8787", &AdminAuthConfig::DevInsecure).is_err()
        );
        assert!(validate_bind_for_admin_auth("0.0.0.0:8787", &AdminAuthConfig::Disabled).is_ok());
        assert!(
            validate_bind_for_admin_auth("0.0.0.0:8787", &AdminAuthConfig::from_token("secret"))
                .is_ok()
        );
    }
}
