//! The `nav-gateway` server. Configuration comes from the environment; see
//! [`nav_gateway::config::ServerConfig::from_lookup`].

use std::io::IsTerminal;
use std::process::ExitCode;
use std::sync::Arc;

use knz_transit::DataMode;
use nav_gateway::artifacts::world_index::WorldConfig;
use nav_gateway::clock::SystemClock;
use nav_gateway::config::{PipelineConfig, RepoConfig, Secret, ServerConfig, TransitConfig};
use nav_gateway::gateway::Gateway;
use nav_gateway::http::{self, AdminAuth, AppState};
use nav_gateway::repo::{MemoryRepository, Repository, SqliteRepository};
use nav_gateway::signing::CatalogSigner;
use nav_gateway::store::{LocalFsStore, MemoryStore, SnapshotStore};
use nav_gateway::transit::{withdraw_rail_feed, OdptSource, TransitRunner};
use nav_gateway::upstream::v0200::V0200Provider;
use tracing_subscriber::util::SubscriberInitExt;

type Failure = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> ExitCode {
    let directives = std::env::var("RUST_LOG").ok();
    nav_gateway::logging::subscriber(directives.as_deref(), std::io::stderr, std::io::stderr().is_terminal()).init();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "nav-gateway could not start");
            ExitCode::FAILURE
        }
    }
}

/// The rail feed's jobs, if a feed is configured and switched on.
fn rail_feed(config: &mut ServerConfig, gateway: &Arc<Gateway>) -> Result<Option<Arc<TransitRunner>>, Failure> {
    let Some(path) = &config.transit_config else { return Ok(None) };
    let bytes = std::fs::read(path).map_err(|e| format!("NAV_GATEWAY_TRANSIT_CONFIG ({}): {e}", path.display()))?;
    let feed = TransitConfig::parse(&bytes, config.odpt_key.take())?;
    if !feed.switched_on() {
        tracing::warn!("the rail feed is switched off: not every dataset may be redistributed");
        return Ok(None);
    }
    if !config.demo && !config.is_persistent() {
        return Err("a rail feed needs NAV_GATEWAY_DATA_DIR or NAV_GATEWAY_DB: clients would refuse its trains after a restart".into());
    }
    let entitlement = feed.entitlements[0].clone();
    let source = OdptSource::new(config, feed, Arc::new(SystemClock))?;
    Ok(Some(Arc::new(TransitRunner::new(gateway.clone(), Arc::new(source), &entitlement))))
}

async fn run() -> Result<(), Failure> {
    let mut config = ServerConfig::from_env()?;

    let repo: Arc<dyn Repository> = match &config.repo {
        RepoConfig::Memory => Arc::new(MemoryRepository::new()),
        RepoConfig::Sqlite(path) => Arc::new(SqliteRepository::open(path)?),
    };
    let store: Arc<dyn SnapshotStore> = match &config.data_dir {
        Some(root) => Arc::new(LocalFsStore::new(root.clone())),
        None => Arc::new(MemoryStore::new()),
    };
    let signer = match &config.signing_seed {
        Some(seed) => CatalogSigner::from_seed_hex(seed.expose())?,
        None => {
            tracing::warn!("no signing key configured: using a throwaway key, which no client will trust after a restart");
            CatalogSigner::ephemeral()
        }
    };
    tracing::info!(key_id = %signer.public_key().key_id, "catalog signing key loaded");

    let world = match &config.world_config {
        Some(path) => std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| WorldConfig::parse(&bytes).map_err(|e| e.to_string()))
            .map_err(|e| format!("NAV_GATEWAY_WORLD_CONFIG ({}): {e}", path.display()))?,
        None => WorldConfig::default(),
    };
    let data_mode = if config.demo { DataMode::Demo } else { DataMode::Production };
    let gateway = Arc::new(Gateway::new(repo, store, signer, Arc::new(SystemClock), PipelineConfig { world, data_mode, ..PipelineConfig::default() }));
    if let Some(upstream) = config.default_upstream.take() {
        gateway.set_default_upstream(Arc::new(V0200Provider::new(upstream)));
    }
    for (station_id, upstream) in std::mem::take(&mut config.station_upstreams) {
        gateway.set_upstream(&station_id, Arc::new(V0200Provider::new(upstream)));
    }

    let rail = rail_feed(&mut config, &gateway)?;

    #[cfg(feature = "demo")]
    let demo_upstream = if config.demo { Some(start_demo(&gateway, &mut config).await?) } else { None };
    #[cfg(not(feature = "demo"))]
    if config.demo {
        return Err("NAV_GATEWAY_DEMO is set, but this binary was built without the `demo` feature".into());
    }

    let state = AppState {
        gateway: gateway.clone(),
        auth: Arc::new(AdminAuth::new(&config.admin_tokens)),
        #[cfg(feature = "demo")]
        demo_upstream,
    };
    let app = http::router(state, &config.cors_origins);

    // The overlay's `generated_at` is what tells a client the gateway is
    // alive, so it is rewritten on a timer whether or not anything changed.
    let refresher = gateway.clone();
    let period = config.refresh_interval;
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(period);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticks.tick().await;
        refresher.finish_release().await;
        loop {
            ticks.tick().await;
            refresher.refresh_all().await;
        }
    });

    match rail {
        Some(rail) => rail.start(),
        // None of them is served in any case, so nothing waits for this.
        None => {
            tokio::spawn(async move {
                if let Err(error) = withdraw_rail_feed(gateway.store().as_ref()).await {
                    tracing::error!(%error, "files of a rail feed that is switched off could not be removed");
                }
            });
        }
    }

    let listener = tokio::net::TcpListener::bind(config.bind).await?;
    tracing::info!(address = %listener.local_addr()?, demo = config.demo, "nav-gateway listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("shutting down");
        })
        .await?;
    Ok(())
}

/// Demo mode: an in-process mock upstream, the synthetic stations rolled out
/// against it, and a well-known operator token if none was configured.
#[cfg(feature = "demo")]
async fn start_demo(gateway: &Arc<Gateway>, config: &mut ServerConfig) -> Result<Arc<nav_gateway::upstream::mock::MockControl>, Failure> {
    use nav_gateway::demo;
    use nav_gateway::upstream::mock::{self, MockControl};

    let stations = demo::stations();
    let control = Arc::new(MockControl::new(demo::MOCK_API_USER_ID, demo::feeds(&stations)));
    let address = mock::spawn(control.clone()).await?;
    for station in &stations {
        gateway.set_upstream(station.id, Arc::new(demo::provider(address, station.id, demo::MOCK_API_USER_ID)));
    }
    if config.admin_tokens.is_empty() {
        config.admin_tokens.push((demo::DEMO_OPERATOR.to_owned(), Secret::new(demo::DEMO_ADMIN_TOKEN)));
        tracing::warn!(operator = demo::DEMO_OPERATOR, token = demo::DEMO_ADMIN_TOKEN, "demo mode: accepting the built-in demo operator token");
    }
    demo::seed(gateway, &stations, demo::DEMO_OPERATOR).await.map_err(|error| format!("demo seed failed: {error}"))?;
    tracing::info!(stations = stations.len(), "demo stations published against the in-process mock upstream");
    Ok(control)
}
