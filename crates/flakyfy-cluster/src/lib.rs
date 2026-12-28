//! `flakyfy cluster`: several Flakyfy or Navidrome servers behind one address. Apps see one
//! library; each song streams from the server that has it, and from another with the same song
//! when that one is down. It keeps nothing an app depends on, so it can run on several machines
//! at once, and any of them can take over from another.

pub mod cluster;
pub mod config;
pub mod ids;
pub mod index;
pub mod lists;
pub mod rest;

#[cfg(test)]
mod tests;

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use axum::Router;
use tracing::{info, warn};

use cluster::Cluster;
use config::Config;

/// How long open streams may go on after a stop.
const STOP_WAIT: Duration = Duration::from_secs(5);

pub fn router(cluster: Arc<Cluster>) -> Router {
    Router::new().fallback(rest::handle).with_state(cluster)
}

pub async fn run() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let config = Config::read(|name| std::env::var(name).ok())?;
    let port = config.port;
    for (at, server) in config.servers.iter().enumerate() {
        let main = if at == 0 { " (the main server)" } else { "" };
        info!("{}: {}{main}", server.name, server.base);
    }
    let cluster = Cluster::new(config)?;
    cluster.check_health().await;
    let watch = tokio::spawn(cluster.clone().watch());

    let address = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("binding {address}"))?;
    info!("The cluster listens on http://{address}");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router(cluster).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = stopped.await;
        })
        .await
    });
    stop_signal().await;
    let _ = stop.send(());
    if tokio::time::timeout(STOP_WAIT, server).await.is_err() {
        warn!("Streams still open were ended");
    }
    watch.abort();
    Ok(())
}

async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
