//! A whole gateway on loopback: the real HTTP surface, the real `v0200`
//! provider, and a mock upstream speaking the wire format. Synthetic data only.
#![allow(dead_code, unused_imports)]

pub mod rail;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use bytes::Bytes;
use knz_core::testkit::NOW_MS;
use nav_gateway::clock::ManualClock;
use nav_gateway::config::{PipelineConfig, Secret, V0200Config};
use nav_gateway::demo::{self, DemoStation};
use nav_gateway::gateway::Gateway;
use nav_gateway::http::{self, AdminAuth, AppState};
use nav_gateway::repo::{MemoryRepository, Repository};
use nav_gateway::signing::{CatalogSigner, TrustedKeys};
use nav_gateway::store::{Artifact, ArtifactKey, MemoryStore, SnapshotStore, Staged, StoreError, StoreLock};
use nav_gateway::upstream::mock::{self, Fault, MockControl};
use nav_gateway::upstream::v0200::V0200Provider;
use serde_json::Value;

pub use nav_gateway::demo::{AOBA_NORTH, SAKURAMACHI_CENTRAL};

/// The caller id and base-URL path the gateway is configured with. Both are
/// distinctive strings, so a leak anywhere is findable by plain search.
pub const SENTINEL_API_USER_ID: &str = "SENTINEL-CALLER-7f3a91c2e5";
pub const SENTINEL_BASE_PATH: &str = "sentinel-base-51d0c8";

pub const OPERATOR: &str = "mika";
pub const TOKEN: &str = "test-token-for-mika-0001";
pub const SECOND_OPERATOR: &str = "ken";
pub const SECOND_TOKEN: &str = "test-token-for-ken-00002";

/// How long the gateway waits for an upstream that is going to answer.
pub const PATIENT: Duration = Duration::from_secs(15);

/// A store whose writes can be made to fail or to take their time.
pub struct FaultyStore {
    inner: Arc<dyn SnapshotStore>,
    /// Nothing can be written, removed or locked.
    pub read_only: Mutex<bool>,
    /// The same for what is published of a rail feed, but not for `private/`.
    pub rail_read_only: Mutex<bool>,
    /// The artifact at this path cannot be staged.
    pub unwritable: Mutex<Option<String>>,
    /// The artifact at this path can be staged, and then not promoted. Nor can it be removed.
    pub stuck: Mutex<Option<String>>,
    /// How long every promotion takes.
    pub delay: Mutex<Duration>,
}

impl Default for FaultyStore {
    fn default() -> Self {
        Self::over(Arc::new(MemoryStore::new()))
    }
}

impl FaultyStore {
    pub fn over(inner: Arc<dyn SnapshotStore>) -> Self {
        Self {
            inner,
            read_only: Mutex::default(),
            rail_read_only: Mutex::default(),
            unwritable: Mutex::default(),
            stuck: Mutex::default(),
            delay: Mutex::default(),
        }
    }

    fn writable(&self) -> Result<(), StoreError> {
        if *self.read_only.lock().unwrap() {
            return Err(StoreError::Io(std::io::ErrorKind::PermissionDenied.into()));
        }
        Ok(())
    }

    fn writable_at(&self, key: &ArtifactKey) -> Result<(), StoreError> {
        if key.is_rail_feed() && *self.rail_read_only.lock().unwrap() {
            return Err(StoreError::Io(std::io::ErrorKind::PermissionDenied.into()));
        }
        self.writable()
    }

    fn check(fault: &Mutex<Option<String>>, key: &ArtifactKey) -> Result<(), StoreError> {
        if fault.lock().unwrap().as_ref() == Some(&key.path()) {
            return Err(StoreError::Io(std::io::ErrorKind::ReadOnlyFilesystem.into()));
        }
        Ok(())
    }
}

struct FaultyStaged<'a> {
    store: &'a FaultyStore,
    key: ArtifactKey,
    inner: Box<dyn Staged + 'a>,
}

#[async_trait::async_trait]
impl Staged for FaultyStaged<'_> {
    async fn promote(self: Box<Self>) -> Result<String, StoreError> {
        let delay = *self.store.delay.lock().unwrap();
        tokio::time::sleep(delay).await;
        FaultyStore::check(&self.store.stuck, &self.key)?;
        self.inner.promote().await
    }
}

#[async_trait::async_trait]
impl SnapshotStore for FaultyStore {
    async fn stage<'a>(&'a self, key: &ArtifactKey, bytes: Bytes) -> Result<Box<dyn Staged + 'a>, StoreError> {
        self.writable_at(key)?;
        Self::check(&self.unwritable, key)?;
        Ok(Box::new(FaultyStaged { store: self, key: key.clone(), inner: self.inner.stage(key, bytes).await? }))
    }

    async fn get(&self, key: &ArtifactKey) -> Result<Option<Artifact>, StoreError> {
        self.inner.get(key).await
    }

    async fn remove(&self, key: &ArtifactKey) -> Result<(), StoreError> {
        self.writable_at(key)?;
        Self::check(&self.stuck, key)?;
        self.inner.remove(key).await
    }

    async fn rail_feed_keys(&self) -> Result<Vec<ArtifactKey>, StoreError> {
        self.inner.rail_feed_keys().await
    }

    async fn lock_rail_feed(&self) -> Result<StoreLock, StoreError> {
        self.writable()?;
        self.inner.lock_rail_feed().await
    }

    async fn calibrated_packages(&self) -> Result<std::collections::BTreeSet<String>, StoreError> {
        self.inner.calibrated_packages().await
    }

    async fn lock_releases(&self) -> Result<StoreLock, StoreError> {
        self.writable()?;
        self.inner.lock_releases().await
    }

    async fn exists(&self, key: &ArtifactKey) -> Result<bool, StoreError> {
        self.inner.exists(key).await
    }
}

/// A SQLite file that is gone when the test is.
pub struct TempDb(pub std::path::PathBuf);

impl TempDb {
    pub fn new(name: &str) -> Self {
        let db = Self(std::env::temp_dir().join(format!("nav-gateway-{name}-{}.db", std::process::id())));
        db.delete();
        db
    }

    fn delete(&self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
        }
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        self.delete();
    }
}

pub struct Options {
    pub repo: Arc<dyn Repository>,
    pub store: Arc<dyn SnapshotStore>,
    pub signer: CatalogSigner,
    /// Roll both demo stations out before returning.
    pub roll_out: bool,
    pub config: PipelineConfig,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            repo: Arc::new(MemoryRepository::new()),
            store: Arc::new(MemoryStore::new()),
            signer: CatalogSigner::ephemeral(),
            roll_out: true,
            config: PipelineConfig::default(),
        }
    }
}

pub struct Reply {
    pub status: u16,
    pub headers: reqwest::header::HeaderMap,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|error| panic!("not JSON ({error}): {}", self.text()))
    }

    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default()
    }

    /// `error.code` of the gateway's error envelope.
    pub fn error_code(&self) -> String {
        self.json()["error"]["code"].as_str().unwrap_or_default().to_owned()
    }
}

pub struct Harness {
    pub gateway: Arc<Gateway>,
    pub clock: Arc<ManualClock>,
    pub mock: Arc<MockControl>,
    pub mock_address: SocketAddr,
    pub store: Arc<dyn SnapshotStore>,
    pub repo: Arc<dyn Repository>,
    pub stations: Vec<DemoStation>,
    pub trusted: TrustedKeys,
    pub address: SocketAddr,
    http: reqwest::Client,
    /// Every response the gateway has given this harness: `(request, raw response)`.
    pub transcript: Mutex<Vec<(String, Vec<u8>)>>,
}

impl Harness {
    pub async fn start() -> Self {
        Self::start_with(Options::default()).await
    }

    pub async fn start_with(options: Options) -> Self {
        let stations = demo::stations();
        let mock = Arc::new(MockControl::new(SENTINEL_API_USER_ID, demo::feeds(&stations)));
        let mock_address = serve(Router::new().nest(&format!("/{SENTINEL_BASE_PATH}"), mock::router(mock.clone()))).await;

        let clock = Arc::new(ManualClock::new(NOW_MS));
        let store = options.store;
        let signer = options.signer;
        let trusted = signer.trusted_keys();
        let gateway = Arc::new(Gateway::new(options.repo.clone(), store.clone(), signer, clock.clone(), options.config));
        let harness_stations: Vec<&DemoStation> = stations.iter().collect();
        for station in &harness_stations {
            gateway.set_upstream(station.id, Arc::new(provider(mock_address, station.id, SENTINEL_API_USER_ID, PATIENT)));
        }

        let tokens = [(OPERATOR.to_owned(), Secret::new(TOKEN)), (SECOND_OPERATOR.to_owned(), Secret::new(SECOND_TOKEN))];
        let state = AppState { gateway: gateway.clone(), auth: Arc::new(AdminAuth::new(&tokens)), demo_upstream: Some(mock.clone()) };
        let address = serve(http::router(state, &["http://localhost:3000".to_owned()])).await;

        let harness = Self {
            gateway,
            clock,
            mock,
            mock_address,
            store,
            repo: options.repo,
            stations,
            trusted,
            address,
            http: reqwest::Client::builder().timeout(Duration::from_secs(20)).build().expect("client"),
            transcript: Mutex::default(),
        };
        if options.roll_out {
            for station in &harness.stations {
                demo::roll_out(&harness.gateway, station, OPERATOR).await.expect("demo station rolls out");
            }
        }
        harness
    }

    pub fn station(&self, id: &str) -> &DemoStation {
        self.stations.iter().find(|station| station.id == id).expect("a demo station")
    }

    /// Makes the upstream fail, or work again. Only one that hangs is given up
    /// soon: a busy machine must not look like an outage.
    pub fn set_fault(&self, fault: Fault) {
        let timeout = if fault == Fault::Hang { Duration::from_millis(400) } else { PATIENT };
        for station in &self.stations {
            self.gateway.set_upstream(station.id, Arc::new(provider(self.mock_address, station.id, SENTINEL_API_USER_ID, timeout)));
        }
        self.mock.set_fault(fault);
    }

    /// Sends one request to the gateway. `body` is `(content type, bytes)`.
    pub async fn request(&self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<(&str, Vec<u8>)>) -> Reply {
        let method = reqwest::Method::from_bytes(method.as_bytes()).expect("method");
        let mut request = self.http.request(method.clone(), format!("http://{}{path}", self.address));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if let Some((content_type, bytes)) = body {
            request = request.header("content-type", content_type).body(bytes);
        }
        let response = request.send().await.expect("the gateway answers");
        let (status, headers) = (response.status().as_u16(), response.headers().clone());
        let body = response.bytes().await.expect("body").to_vec();
        let mut raw = format!("{status}\n{headers:?}\n").into_bytes();
        raw.extend_from_slice(&body);
        self.transcript.lock().expect("transcript").push((format!("{method} {path}"), raw));
        Reply { status, headers, body }
    }

    /// An anonymous `GET`.
    pub async fn get(&self, path: &str) -> Reply {
        self.request("GET", path, &[], None).await
    }

    /// A call to `/api/admin{path}` as [`OPERATOR`].
    pub async fn admin(&self, method: &str, path: &str, body: Option<Value>) -> Reply {
        self.admin_as(TOKEN, method, path, body).await
    }

    pub async fn admin_as(&self, token: &str, method: &str, path: &str, body: Option<Value>) -> Reply {
        let bearer = format!("Bearer {token}");
        let body = body.map(|value| ("application/json", serde_json::to_vec(&value).expect("json")));
        self.request(method, &format!("/api/admin{path}"), &[("authorization", &bearer)], body).await
    }

    /// The audit log, newest first, optionally narrowed by a query string.
    pub async fn audit(&self, query: &str) -> Vec<Value> {
        let reply = self.admin("GET", &format!("/audit{query}"), None).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
        reply.json()["entries"].as_array().expect("entries").clone()
    }
}

/// A `v0200` provider aimed at `station_id` on the mock upstream.
pub fn provider(mock: SocketAddr, station_id: &str, api_user_id: &str, timeout: Duration) -> V0200Provider {
    let mut config = V0200Config::new(Secret::new(format!("http://{mock}/{SENTINEL_BASE_PATH}/{station_id}/")), Secret::new(api_user_id));
    config.timeout = timeout;
    V0200Provider::new(config)
}

/// Serves `app` on an ephemeral loopback port for the life of the test runtime.
pub async fn serve(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let address = listener.local_addr().expect("address");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    address
}

pub fn find<'a>(items: &'a Value, key: &str, wanted: &str) -> &'a Value {
    items.as_array().into_iter().flatten().find(|item| item[key] == wanted).unwrap_or_else(|| panic!("no item with {key} = {wanted}"))
}
