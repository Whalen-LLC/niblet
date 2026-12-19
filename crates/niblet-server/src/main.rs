use std::sync::Arc;

use niblet_core::Store;
use niblet_server::AdminAuthConfig;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = niblet_server::bind_addr();
    let data_dir = niblet_server::data_dir();
    let admin_auth = AdminAuthConfig::from_env();
    niblet_server::validate_bind_for_admin_auth(&addr, &admin_auth)?;
    let store = Arc::new(Store::open(&data_dir)?);

    let listener = TcpListener::bind(&addr).await?;
    if admin_auth.is_dev_insecure() {
        eprintln!(
            "WARNING: NIBLET_DEV_INSECURE_ADMIN is enabled; /api/v1/admin/* is unauthenticated (local development only)"
        );
    }
    eprintln!(
        "niblet-server listening on http://{addr} (data_dir={}, admin_auth={})",
        data_dir.display(),
        admin_auth.mode_label()
    );

    axum::serve(
        listener,
        niblet_server::router_with_store_and_admin_auth(store, admin_auth),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
