mod advisor;
mod agent;
mod api;
mod apps;
mod backends;
mod backup;
mod budgets;
mod cloud;
mod cf_oauth;
mod cloudflare;
mod config;
mod db;
mod downloader;
mod generation;
mod canvas;
mod gguf;
mod graft_mod;
mod hardware;
mod hf;
mod inference;
mod kv_cache;
mod engines;
mod launch;
mod mcp;
mod media;
mod pairing;
mod providers;
mod pipelines;
mod rag;
mod remote;
mod scheduler;
mod secrets;
mod sites;
mod projects;
mod skills;
mod timers;
mod tool_binaries;
mod trust;
mod updater;
mod voice;
mod vca;
mod runtime_updates;
mod webfetch;
mod workspaces;

use crate::api::{build_router, sync_lan_listener, AppState, HostEvent};
use crate::backends::BackendManager;
use crate::cloud::Cloud;
use crate::config::{default_data_dir, HostPaths};
use crate::db::Database;
use crate::hardware::probe_hardware;
use crate::pairing::PairingManager;
use crate::secrets::SecretStore;
use anyhow::Result;
use reqwest::Client;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::broadcast;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let mut bind_host = "127.0.0.1".to_string();
    let mut bind_port: u16 = 11435;
    let mut data_dir: Option<PathBuf> = None;

    let mut desktop_control = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--desktop-control" => desktop_control = true,
            "--host" => {
                if let Some(h) = args.next() {
                    bind_host = h;
                }
            }
            "--port" => {
                if let Some(p) = args.next() {
                    if let Ok(parsed) = p.parse::<u16>() {
                        bind_port = parsed;
                    }
                }
            }
            "--data-dir" => {
                if let Some(d) = args.next() {
                    data_dir = Some(PathBuf::from(d));
                }
            }
            _ => {}
        }
    }

    let paths = HostPaths::from_data_dir(data_dir.unwrap_or_else(default_data_dir))?;
    media::init(paths.data_dir.join("media"));
    let db = Database::open(&paths.db_path)?;
    let settings = db.load_settings().unwrap_or_default();

    // Primary listener stays on bind_host (default 127.0.0.1); LAN interface is managed live via sync_lan_listener
    // so enabling/disabling LAN remote access takes effect immediately without restarting the daemon.
    let primary_is_wildcard = bind_host == "0.0.0.0" || bind_host == "::";

    let http = Client::builder()
        .user_agent(format!("{}{}", updater::SELF_AGENT, updater::APP_VERSION))
        .build()?;

    let initial_hw = probe_hardware(&paths.data_dir);
    let host_id = format!(
        "vetro-host-{}",
        std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "local".into())
    );
    let (events_tx, _) = broadcast::channel::<HostEvent>(128);

    let state = Arc::new(AppState {
        cloud: Cloud::new(bind_host.parse::<std::net::IpAddr>()?.is_loopback() && !settings.lan_remote_enabled)?,
        backends: BackendManager::new(http.clone(), paths.engines_dir.clone()),
        mcp: crate::mcp::McpPool::new(paths.data_dir.join("tools")),
        paths,
        bind_port,
        primary_is_wildcard,
        db,
        secrets: SecretStore::os_default(),
        http: http.clone(),
        pairing: PairingManager::new(host_id),
        hardware: RwLock::new(initial_hw),
        download_cancels: Mutex::new(HashMap::new()),
        events_tx,
        lan_listener: tokio::sync::Mutex::new(None),
        remote: Default::default(),
        agent: Default::default(),
        sites: Default::default(),
        gateway: Default::default(),
        voice: Default::default(),
        engine_install: Default::default(),
        inference: Default::default(),
    });
    if let Some(key) = crate::mcp::vault::existing_key(&state.secrets) {
        state.mcp.unlock(key);
    }

    // iroh and the Cloudflare agent come up in the background; their state is what the setup screen reports.
    if let Ok(overdue) = timers::mark_overdue_on_startup(&state.db, chrono::Utc::now().timestamp_millis()) {
        if overdue > 0 {
            tracing::info!(overdue, "Marked missed scheduled timers as overdue after startup");
        }
    }
    workspaces::recover_on_startup(&state.db, &state.paths.data_dir);
    tokio::spawn(timers::monitor(state.clone()));
    tokio::spawn(runtime_updates::monitor(state.clone()));
    let remote_state = state.clone();
    tokio::spawn(async move { remote::start(&remote_state).await });

    if settings.lan_remote_enabled {
        sync_lan_listener(&state, true).await;
    }

    // Books a phone asked for before the daemon was last closed carry on.
    vca::kick(state.clone());

    state.backends.scheduler.configure(
        settings.do_not_disturb,
        state.hardware.read().unwrap().memory_pressure(),
    );

    // Фоновая задача: телеметрия железа, автовыгрузка простаивающих моделей и контроль лимитов Cloud GPU
    let bg_state = state.clone();
    tokio::spawn(async move {
        let mut tick_count: u64 = 0;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            tick_count += 1;

            let path = bg_state.paths.data_dir.clone();
            if let Ok(snap) = tokio::task::spawn_blocking(move || probe_hardware(&path)).await {
                let pressure = snap.memory_pressure();
                *bg_state.hardware.write().unwrap() = snap.clone();
                let _ = bg_state
                    .events_tx
                    .send(HostEvent::HardwareTick { snapshot: snap });
                if let Ok(settings) = bg_state.db.load_settings() {
                    bg_state.voice.sweep(pressure, settings.module_voice_enabled);
                    bg_state
                        .backends
                        .scheduler
                        .configure(settings.do_not_disturb, pressure);
                    // Under pressure check at every sample, respecting the user's idle timeout.
                    if pressure || tick_count % 12 == 0 {
                        bg_state
                            .backends
                            .unload_idle_models(settings.auto_unload_minutes)
                            .await;
                        bg_state.mcp.evict_idle().await;
                    }
                }
            }
        }
    });

    // Keep provider network timeouts independent of hardware telemetry.
    let bg_state = state.clone();
    tokio::spawn(async move {
        loop {
            if let Err(e) = bg_state.cloud.tick(&bg_state, false).await {
                tracing::warn!("Cloud control: {e}");
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let alerts = cloud::alerts(&bg_state.db.list_cloud_sessions().unwrap_or_default());
            for a in alerts {
                if a.warning_3m_active {
                    let _ = bg_state.events_tx.send(HostEvent::CloudAlert {
                        session_id: a.session_id,
                        minutes_remaining: a.minutes_remaining,
                        warning_3m_active: true,
                    });
                }
            }
        }
    });

    let app = build_router(state.clone());
    let addr: SocketAddr = format!("{bind_host}:{bind_port}").parse()?;
    tracing::info!("Vetro Mind {} Inference Host daemon listening on http://{addr}", updater::APP_VERSION);
    tracing::info!("Data directory: {}", state.paths.data_dir.display());

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = desktop_shutdown(), if desktop_control => {},
                _ = api::STOP.notified() => {},
            }
            tracing::info!(
                "Shutting down Vetro Mind Host daemon, stopping active inference backends..."
            );
            sync_lan_listener(&state, false).await;
            if let Err(e) = state.cloud.tick(&state, true).await {
                tracing::warn!("Cloud cleanup: {e}");
            }
            state.mcp.shutdown_all().await;
            state.sites.stop_all().await;
            state.backends.stop_all().await;
            // A phone's live connection would otherwise keep the finished process, and its files, around.
            tokio::spawn(async {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                std::process::exit(0);
            });
        })
        .await?;

    Ok(())
}

// The desktop may stop only its own child. EOF means the UI exited and
// detached. Never expose process control through the network API.
async fn desktop_shutdown() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_ok() && line.trim() == "shutdown" {
            let _ = tx.send(());
        }
    });
    if rx.await.is_err() {
        std::future::pending::<()>().await;
    }
}
