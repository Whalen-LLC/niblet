use std::sync::Arc;

use niblet_core::Store;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = niblet_server::bind_addr();
    let data_dir = niblet_server::data_dir();
    let store = Arc::new(Store::open(&data_dir)?);

    let listener = TcpListener::bind(&addr).await?;
    eprintln!(
        "niblet-server listening on http://{addr} (data_dir={})",
        data_dir.display()
    );

    axum::serve(listener, niblet_server::router_with_store(store))
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
