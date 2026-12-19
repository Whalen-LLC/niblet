use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = niblet_server::bind_addr();
    let listener = TcpListener::bind(&addr).await?;
    eprintln!("niblet-server listening on http://{addr}");

    axum::serve(listener, niblet_server::router())
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
