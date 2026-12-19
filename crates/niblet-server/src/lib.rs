mod admin;
mod api;

use std::path::PathBuf;
use std::sync::Arc;

use axum::{Json, Router, routing::get};
use niblet_core::Store;
use serde::Serialize;

pub use admin::{AdminAuthConfig, is_loopback_bind, validate_bind_for_admin_auth};
pub use api::AppState;
pub use niblet_core::{MAX_SQL_RESPONSE_BYTES, MAX_SQL_ROWS, MAX_SQL_TIMEOUT_MS};

pub const DEFAULT_BIND: &str = "0.0.0.0:8787";
pub const DEFAULT_DATA_DIR: &str = "./data";

#[derive(Debug, Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub service: &'static str,
    pub version: &'static str,
}

pub fn resolve_bind_addr(env_value: Option<&str>) -> String {
    env_value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_BIND)
        .to_owned()
}

pub fn bind_addr() -> String {
    resolve_bind_addr(std::env::var("NIBLET_BIND").ok().as_deref())
}

pub fn resolve_data_dir(env_value: Option<&str>) -> PathBuf {
    let raw = env_value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_DATA_DIR);
    PathBuf::from(raw)
}

pub fn data_dir() -> PathBuf {
    resolve_data_dir(std::env::var("NIBLET_DATA_DIR").ok().as_deref())
}

pub fn router() -> Router {
    Router::new().route("/healthz", get(healthz))
}

pub fn router_with_store(store: Arc<Store>) -> Router {
    router_with_store_and_admin_auth(store, AdminAuthConfig::Disabled)
}

pub fn router_with_store_and_admin_auth(store: Arc<Store>, admin_auth: AdminAuthConfig) -> Router {
    let state = AppState {
        store: Arc::clone(&store),
    };
    router()
        .merge(api::scoped_routes(state))
        .merge(admin::admin_routes(store, admin_auth))
}

async fn healthz() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        service: niblet_core::APP_NAME,
        version: niblet_core::version(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use http_body_util::BodyExt;
    use serde_json::Value;
    use tower::ServiceExt;

    #[test]
    fn resolve_bind_addr_uses_default_when_missing_or_blank() {
        assert_eq!(resolve_bind_addr(None), DEFAULT_BIND);
        assert_eq!(resolve_bind_addr(Some("")), DEFAULT_BIND);
        assert_eq!(resolve_bind_addr(Some("   ")), DEFAULT_BIND);
        assert_eq!(resolve_bind_addr(Some("127.0.0.1:9000")), "127.0.0.1:9000");
    }

    #[test]
    fn resolve_data_dir_uses_default_when_missing_or_blank() {
        assert_eq!(resolve_data_dir(None), PathBuf::from(DEFAULT_DATA_DIR));
        assert_eq!(resolve_data_dir(Some("")), PathBuf::from(DEFAULT_DATA_DIR));
        assert_eq!(
            resolve_data_dir(Some("   ")),
            PathBuf::from(DEFAULT_DATA_DIR)
        );
        assert_eq!(
            resolve_data_dir(Some("/var/lib/niblet")),
            PathBuf::from("/var/lib/niblet")
        );
    }

    #[tokio::test]
    async fn healthz_returns_ok_json() {
        let response = router()
            .oneshot(
                Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["service"], niblet_core::APP_NAME);
        assert_eq!(json["version"], niblet_core::version());
    }
}
