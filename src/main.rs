//! Oxydeck: dashboard for SABnzbd and qBittorrent.
mod authz;
mod clients;
mod config;
mod crypto;
mod hub;
mod i18n;
mod indexers;
mod options;
mod releases;
mod store;
mod units;
mod web;
mod webhook;

use anyhow::{Context, Result};
use tracing_subscriber::EnvFilter;

/// Displayed name; the only place to change to rename the product (along with `name` in Cargo.toml).
pub const APP_NAME: &str = "Oxydeck";
/// Displayed version, computed by build.rs: "0.2.0" for a published tag, "0.1.0-dev (5823d61)" otherwise.
pub const VERSION: &str = env!("OXYDECK_BUILD_VERSION");
/// Repository URL, set in Cargo.toml.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// Environment variable prefix.
pub const ENV_PREFIX: &str = "OXYDECK_";

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("hash-password") => {
            let pw = args.get(2).context("usage: oxydeck hash-password <password>")?;
            println!("{}", web::auth::hash_password(pw)?);
            return Ok(());
        }
        // For the Docker HEALTHCHECK: the distroless image has neither shell nor curl.
        Some("healthcheck") => std::process::exit(if healthcheck().await { 0 } else { 1 }),
        Some("gen-key") => {
            use base64::Engine;
            let mut key = [0u8; 32];
            getrandom::fill(&mut key).map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("{}", base64::engine::general_purpose::STANDARD.encode(key));
            return Ok(());
        }
        _ => {}
    }

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let cfg = config::Config::from_env()?;
    if cfg.auth_none {
        tracing::warn!("{ENV_PREFIX}AUTH=none: no sign-in required, for local development only");
    }
    std::fs::create_dir_all(&cfg.data_dir)?;
    let store = store::Store::open(&cfg.data_dir.join("oxydeck.db"), &cfg.secret_key)?;
    let saved = options::saved(&store, cfg.poll);
    let hub = hub::Hub::new(saved.refresh);
    hub.set_reannounce(saved.reannounce);
    let app_state = web::AppState::new(cfg.clone(), store, hub);
    if web::setup::needed(&app_state) {
        tracing::warn!("no local account: the first visitor to {} can create the admin account", cfg.public_url);
    }
    for inst in app_state.store.list()? {
        if inst.secret.is_empty() {
            tracing::warn!("{}: the saved API key or password can't be decrypted, enter it again", inst.name);
        }
        let id = inst.id;
        app_state.hub.upsert(inst);
        // Charts only: without them, Oxydeck works all the same.
        if let Err(e) = app_state.hub.restore(id, &app_state.store) {
            tracing::warn!(instance = id, "the readings of the charts can't be read again: {e:#}");
        }
    }
    tokio::spawn(app_state.releases.clone().watch(app_state.store.clone(), app_state.repository.clone()));
    tokio::spawn(webhook::watch(app_state.clone()));
    let (hub, store) = (app_state.hub.clone(), app_state.store.clone());
    tokio::spawn(hub.clone().keep_saving(store.clone()));
    let listen = cfg.listen;
    let public = cfg.public_url.clone();
    let app = web::router(app_state);
    let listener = tokio::net::TcpListener::bind(listen).await?;
    tracing::info!("{APP_NAME} {VERSION} listening on {listen} (public URL {public})");
    axum::serve(listener, app).with_graceful_shutdown(stopped()).await?;
    hub.save(&store)
}

/// Ctrl-C, or SIGTERM: what Docker and Kubernetes send. As PID 1, a signal without a handler is ignored.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await.ok();
    tracing::info!("stopping");
}

/// Asks this machine's Oxydeck for /healthz, on the port of `OXYDECK_LISTEN`, within 5 s; true for a 200.
async fn healthcheck() -> bool {
    let listen = std::env::var(format!("{ENV_PREFIX}LISTEN")).unwrap_or_else(|_| "0.0.0.0:8080".into());
    let Ok(mut addr) = listen.parse::<std::net::SocketAddr>() else { return false };
    if addr.ip().is_unspecified() {
        addr.set_ip(if addr.is_ipv4() {
            std::net::Ipv4Addr::LOCALHOST.into()
        } else {
            std::net::Ipv6Addr::LOCALHOST.into()
        });
    }
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(5)).no_proxy().build();
    let Ok(http) = http else { return false };
    http.get(format!("http://{addr}{}", web::HEALTH)).send().await.is_ok_and(|r| r.status() == 200)
}
