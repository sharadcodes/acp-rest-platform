mod acp;
mod config;
mod repos;
mod routes;
mod state;

use crate::config::AppConfig;
use crate::routes::build_router;
use crate::state::AppState;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = match AppConfig::load() {
        Ok(cfg) => Arc::new(cfg),
        Err(e) => {
            eprintln!("Configuration error: {e}");
            std::process::exit(1);
        }
    };

    if let Err(e) = std::fs::create_dir_all(&config.workspaces_dir) {
        eprintln!(
            "Failed to create workspaces directory '{}': {e}",
            config.workspaces_dir.display()
        );
        std::process::exit(1);
    }

    let bind_addr = config.bind_addr.clone();
    let agents = Arc::new(RwLock::new(config.agents.clone()));
    let state = AppState {
        config,
        agents,
        sessions: Arc::new(RwLock::new(HashMap::new())),
        logins: Arc::new(RwLock::new(HashMap::new())),
    };

    let app = build_router(state)
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(&bind_addr)
        .await
        .unwrap_or_else(|e| {
            eprintln!("Failed to bind to {bind_addr}: {e}");
            std::process::exit(1);
        });

    info!("ACP REST platform listening on http://{bind_addr}");
    axum::serve(listener, app).await.unwrap();
}
