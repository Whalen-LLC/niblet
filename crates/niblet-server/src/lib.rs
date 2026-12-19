use axum::{Json, Router, routing::get};
use serde::Serialize;

pub const DEFAULT_BIND: &str = "0.0.0.0:8787";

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

pub fn router() -> Router {
    Router::new().route("/healthz", get(healthz))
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
