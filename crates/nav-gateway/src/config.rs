//! Runtime configuration. Everything secret enters the process here, from
//! the environment, and leaves only as the bytes of an upstream request.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use knz_transit::DataMode;
use serde::Deserialize;
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::artifacts::world_index::WorldConfig;
use crate::transit::{Dataset, FeedEntitlement, HostTier};

/// A value that must never be printed, logged or serialised.
///
/// There is deliberately no `Display`, `Serialize` or `Clone`-to-`String`:
/// the only way to the plaintext is [`expose`](Self::expose), which is called
/// in exactly one place per secret. The bytes are overwritten with zeros when
/// the value is dropped, so a secret does not outlive its owner in freed
/// heap memory, and two secrets are compared without an early exit.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl Zeroize for Secret {
    /// Overwrites the whole allocation, spare capacity included.
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for Secret {}

impl PartialEq for Secret {
    /// Constant-time in the contents; only the lengths can be told apart.
    fn eq(&self, other: &Self) -> bool {
        self.0.as_bytes().ct_eq(other.0.as_bytes()).into()
    }
}

impl Eq for Secret {}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// Connection settings for one station's `v0200` upstream. Both the endpoint
/// and the caller id are secrets: neither may reach a response, a log line
/// or an error message.
#[derive(Debug, Clone)]
pub struct V0200Config {
    pub base_url: Secret,
    pub api_user_id: Secret,
    /// The `api_version` wire value.
    pub api_version: String,
    pub timeout: Duration,
    /// Facility categories to list. Defaults to every category of the contract.
    pub facility_categories: Vec<String>,
    /// Store categories to list; empty lists the stores in one unfiltered request.
    pub store_categories: Vec<String>,
    pub max_concurrent_requests: usize,
}

impl V0200Config {
    pub const DEFAULT_FACILITY_CATEGORIES: [&'static str; 12] =
        ["mv", "gate", "home", "locker", "toilet", "rest", "bus", "highlight", "info", "atm", "hospital", "police"];

    pub fn new(base_url: Secret, api_user_id: Secret) -> Self {
        Self {
            base_url,
            api_user_id,
            api_version: "00001".to_owned(),
            timeout: Duration::from_secs(8),
            facility_categories: Self::DEFAULT_FACILITY_CATEGORIES.map(str::to_owned).to_vec(),
            store_categories: Vec::new(),
            max_concurrent_requests: 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoConfig {
    Memory,
    Sqlite(PathBuf),
}

impl RepoConfig {
    fn for_deployment(challenge: bool, db: Option<String>, challenge_db: Option<String>) -> Result<Self, ConfigError> {
        let (variable, value) = if challenge {
            if db.is_some() {
                return Err(ConfigError::Invalid("NAV_GATEWAY_DB", "production DB setting refused in Challenge"));
            }
            ("NAV_GATEWAY_CHALLENGE_DB", challenge_db.ok_or(ConfigError::Missing("NAV_GATEWAY_CHALLENGE_DB"))?)
        } else {
            if challenge_db.is_some() {
                return Err(ConfigError::Invalid("NAV_GATEWAY_CHALLENGE_DB", "Challenge DB setting refused in production"));
            }
            ("NAV_GATEWAY_DB", db.unwrap_or_else(|| "memory".to_owned()))
        };
        if value == "memory" {
            return Ok(Self::Memory);
        }
        // Use a file marker inside SQLite, not a filename convention: aliases and copies keep it.
        // Do not let SQLite reinterpret a URI differently from the path checked here.
        let path = value
            .strip_prefix("sqlite:")
            .filter(|p| !p.is_empty() && !p.starts_with("file:"))
            .ok_or(ConfigError::Invalid(variable, "expected `memory` or `sqlite:<path>`"))?;
        let path = PathBuf::from(path);
        let invalid = ConfigError::Invalid(variable, "database deployment marker is missing, unreadable or for the wrong tier");
        if challenge || path.try_exists().map_err(|_| invalid.clone())? {
            const CHALLENGE_ID: i32 = i32::from_be_bytes(*b"KNZC");
            let id: i32 = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .and_then(|c| c.query_row("PRAGMA application_id", [], |r| r.get(0)))
                .map_err(|_| invalid.clone())?;
            if (id == CHALLENGE_ID) != challenge {
                return Err(invalid);
            }
        }
        Ok(Self::Sqlite(path))
    }
}

/// Tunables of the publish pipeline.
#[derive(Debug, Clone)]
pub struct PipelineConfig {
    /// `overlay.json` is valid this long after it is generated. Kept under
    /// the ten minutes after which `knz-core` stops trusting outage data.
    pub overlay_ttl: Duration,
    /// Declared coordinate resolution at or above which a record is snapped.
    pub snap_precision_threshold_m: f64,
    /// A record never moves farther than this when it snaps.
    pub snap_max_distance_m: f64,
    pub default_override_ttl: Duration,
    pub max_override_ttl: Duration,
    /// Railway lines and non-indoor stations of the world index.
    pub world: WorldConfig,
    /// Whether a calibration may rest on synthetic evidence. Only a demo gateway's may.
    pub data_mode: DataMode,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            overlay_ttl: Duration::from_secs(5 * 60),
            snap_precision_threshold_m: 0.5,
            snap_max_distance_m: 25.0,
            default_override_ttl: Duration::from_secs(4 * 3_600),
            max_override_ttl: Duration::from_secs(7 * 86_400),
            world: WorldConfig::default(),
            data_mode: DataMode::Production,
        }
    }
}

/// One operator on one host. There are deliberately no pre-approved feeds.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransitConfig {
    pub entitlements: Vec<FeedEntitlement>,
    /// Comes from the environment; a file that holds one is refused.
    #[serde(skip)]
    pub api_key: Option<Secret>,
    /// Local directory or GTFS zip; not a URL and never sent the ODPT key.
    pub gtfs_path: PathBuf,
    /// GTFS service_id → ODPT calendar id, for feeds that don't use the ODPT names.
    #[serde(default)]
    pub calendar_ids: BTreeMap<String, String>,
    /// Seconds after JST midnight at which the preceding service day ends.
    pub rollover_s: u32,
}

impl TransitConfig {
    /// Reads the file named by `NAV_GATEWAY_TRANSIT_CONFIG`.
    pub fn parse(bytes: &[u8], api_key: Option<Secret>) -> Result<Self, ConfigError> {
        // serde's message can quote a value, and someone may have pasted a key into the file.
        let config: Self = serde_json::from_slice(bytes).map_err(|error| {
            tracing::error!(line = error.line(), column = error.column(), "the transit config does not parse at this position");
            ConfigError::Invalid("NAV_GATEWAY_TRANSIT_CONFIG", "not a transit config")
        })?;
        Ok(Self { api_key, ..config })
    }

    /// Whether every dataset is listed and may be redistributed. Otherwise the
    /// feed is switched off, which is a state and not a mistake.
    pub fn switched_on(&self) -> bool {
        Dataset::ALL.iter().all(|dataset| self.entitlements.iter().any(|e| &e.dataset == dataset))
            && self.entitlements.iter().all(|e| e.may_redistribute_normalized)
    }

    pub(crate) fn validate(&self, server: &ServerConfig) -> Result<(), ConfigError> {
        let denied = ConfigError::Invalid("transit feed", "each dataset needs a matching redistribution review");
        let first = self.entitlements.first().ok_or(denied.clone())?;
        if self.entitlements.len() != Dataset::ALL.len()
            || !Dataset::ALL.iter().all(|d| self.entitlements.iter().any(|e| &e.dataset == d))
            || !self
                .entitlements
                .iter()
                .all(|e| e.reviewed() && e.tier == first.tier && e.operator == first.operator && e.attribution_id == first.attribution_id)
        {
            return Err(denied);
        }
        if (first.tier == HostTier::Challenge) != server.challenge || self.rollover_s >= 86_400 || self.gtfs_path.as_os_str().is_empty() {
            return Err(ConfigError::Invalid("transit feed", "wrong deployment, rollover or GTFS path"));
        }
        match (first.tier, &self.api_key) {
            (HostTier::Public, None) => Ok(()),
            (HostTier::Registered | HostTier::Challenge, Some(key)) if !key.expose().trim().is_empty() => Ok(()),
            _ => Err(ConfigError::Invalid("transit feed", "wrong credentials for host tier")),
        }
    }
}

/// Process configuration, read once at startup.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Only set after the separate audience, store and signing key have passed the startup gate.
    challenge: bool,
    pub bind: SocketAddr,
    /// Where published artifacts are written. `None` keeps them in memory.
    pub data_dir: Option<PathBuf>,
    pub repo: RepoConfig,
    /// `(actor, token)` pairs for the admin API.
    pub admin_tokens: Vec<(String, Secret)>,
    /// 32-byte Ed25519 seed, hex.
    pub signing_seed: Option<Secret>,
    pub cors_origins: Vec<String>,
    /// Seed synthetic stations and serve a mock upstream in-process.
    pub demo: bool,
    /// Upstream used for stations without an entry of their own.
    pub default_upstream: Option<V0200Config>,
    /// Per-station upstreams, keyed by station id.
    pub station_upstreams: BTreeMap<String, V0200Config>,
    pub refresh_interval: Duration,
    /// JSON file read into [`PipelineConfig::world`].
    pub world_config: Option<PathBuf>,
    /// JSON file read into [`TransitConfig`]. `None`: no trains.
    pub transit_config: Option<PathBuf>,
    /// [`TransitConfig::api_key`].
    pub odpt_key: Option<Secret>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("{0} is not valid: {1}")]
    Invalid(&'static str, &'static str),
    #[error("{0} is required outside demo mode")]
    Missing(&'static str),
}

// Provisioned out of band. An arbitrary production directory is never initialised as a Challenge store.
const CHALLENGE_MARKER: &str = ".nav-gateway-challenge-key-id";
const UPSTREAM_BASE_URL: &str = "NAV_GATEWAY_V0200_BASE_URL";
const UPSTREAM_USER_ID: &str = "NAV_GATEWAY_V0200_API_USER_ID";

impl ServerConfig {
    /// Whether anything outlives the process. Trains need it: clients refuse a
    /// `live_seq` that starts over, and misread a station list that does.
    pub fn is_persistent(&self) -> bool {
        self.data_dir.is_some() || matches!(&self.repo, RepoConfig::Sqlite(path) if path.as_os_str() != ":memory:")
    }

    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Reads the configuration through `lookup`. Variables:
    ///
    /// | Variable | Meaning |
    /// |---|---|
    /// | `NAV_GATEWAY_BIND` | Listen address; default `127.0.0.1:8787` |
    /// | `NAV_GATEWAY_DATA_DIR` | Directory for published artifacts; unset keeps them in memory |
    /// | `NAV_GATEWAY_DB` | `memory` (default) or `sqlite:<path>`; forbidden for Challenge |
    /// | `NAV_GATEWAY_CHALLENGE_DB` | Required only in Challenge: `memory` or `sqlite:<path>` to a separate DB preprovisioned with `PRAGMA application_id = 0x4b4e5a43` (`KNZC`) |
    /// | `NAV_GATEWAY_ADMIN_TOKENS` | `actor=token,actor=token` |
    /// | `NAV_GATEWAY_SIGNING_KEY` | Ed25519 seed, 64 hex digits |
    /// | `NAV_GATEWAY_TRANSIT_TIER` | `challenge` requires `NAV_GATEWAY_TRANSIT_AUDIENCE=challenge` and dedicated `NAV_GATEWAY_CHALLENGE_DATA_DIR` and `NAV_GATEWAY_CHALLENGE_SIGNING_KEY` instead of the production variables |
    /// | `NAV_GATEWAY_PRODUCTION_KEY_ID` | In Challenge deployments, the public production signing key id. The dedicated directory must contain `.nav-gateway-challenge-key-id` with a different id matching its own signing key. |
    /// | `NAV_GATEWAY_CORS_ORIGINS` | Comma-separated origins allowed to call the admin API |
    /// | `NAV_GATEWAY_DEMO` | `1` seeds synthetic stations and a mock upstream |
    /// | `NAV_GATEWAY_V0200_BASE_URL`, `NAV_GATEWAY_V0200_API_USER_ID` | Default upstream |
    /// | `…_BASE_URL__<STATION>`, `…_API_USER_ID__<STATION>` | Upstream of one station (`aoba-north` → `AOBA_NORTH`) |
    /// | `NAV_GATEWAY_STATIONS` | Station ids to read per-station upstream variables for |
    /// | `NAV_GATEWAY_WORLD_CONFIG` | JSON file of [`WorldConfig`]: railway lines and non-indoor stations |
    /// | `NAV_GATEWAY_TRANSIT_CONFIG` | JSON file of [`TransitConfig`]: the rail feed and its entitlements; unset publishes no trains |
    /// | `NAV_GATEWAY_ODPT_KEY` | Consumer key of a registered or challenge feed; a public one has none |
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let get = |key: &str| lookup(key).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let demo = get("NAV_GATEWAY_DEMO").is_some_and(|v| v != "0" && v != "false");

        let bind = get("NAV_GATEWAY_BIND").unwrap_or_else(|| "127.0.0.1:8787".to_owned());
        let bind = bind.parse().map_err(|_| ConfigError::Invalid("NAV_GATEWAY_BIND", "expected host:port"))?;

        let mut admin_tokens = Vec::new();
        for pair in get("NAV_GATEWAY_ADMIN_TOKENS").unwrap_or_default().split(',').filter(|p| !p.trim().is_empty()) {
            let (actor, token) = pair.split_once('=').ok_or(ConfigError::Invalid("NAV_GATEWAY_ADMIN_TOKENS", "expected actor=token pairs"))?;
            let (actor, token) = (actor.trim(), token.trim());
            if actor.is_empty() || token.len() < 16 {
                return Err(ConfigError::Invalid("NAV_GATEWAY_ADMIN_TOKENS", "actor must be named and tokens at least 16 characters"));
            }
            admin_tokens.push((actor.to_owned(), Secret::new(token)));
        }
        if admin_tokens.is_empty() && !demo {
            return Err(ConfigError::Missing("NAV_GATEWAY_ADMIN_TOKENS"));
        }

        let challenge = match get("NAV_GATEWAY_TRANSIT_TIER").as_deref() {
            Some("challenge") => true,
            None | Some("public" | "registered") => false,
            _ => return Err(ConfigError::Invalid("NAV_GATEWAY_TRANSIT_TIER", "unknown tier")),
        };
        let repo = RepoConfig::for_deployment(challenge, get("NAV_GATEWAY_DB"), get("NAV_GATEWAY_CHALLENGE_DB"))?;
        let (data_dir, signing_seed) = if challenge {
            // Fail before main opens either resource. Never inherit production defaults, even in demo mode.
            if get("NAV_GATEWAY_DATA_DIR").is_some()
                || get("NAV_GATEWAY_SIGNING_KEY").is_some()
                || get("NAV_GATEWAY_TRANSIT_AUDIENCE").as_deref() != Some("challenge")
            {
                return Err(ConfigError::Invalid("NAV_GATEWAY_TRANSIT_TIER", "challenge needs an isolated store, key and audience"));
            }
            let path = PathBuf::from(get("NAV_GATEWAY_CHALLENGE_DATA_DIR").ok_or(ConfigError::Missing("NAV_GATEWAY_CHALLENGE_DATA_DIR"))?);
            let key = Secret::new(get("NAV_GATEWAY_CHALLENGE_SIGNING_KEY").ok_or(ConfigError::Missing("NAV_GATEWAY_CHALLENGE_SIGNING_KEY"))?);
            let production = get("NAV_GATEWAY_PRODUCTION_KEY_ID").ok_or(ConfigError::Missing("NAV_GATEWAY_PRODUCTION_KEY_ID"))?;
            let invalid = ConfigError::Invalid("NAV_GATEWAY_TRANSIT_TIER", "unmarked challenge store, shared or mismatched signing key");
            let signer = crate::signing::CatalogSigner::from_seed_hex(key.expose()).map_err(|_| invalid.clone())?;
            let id = signer.public_key().key_id;
            if production.len() != 16
                || !production.bytes().all(|b| b.is_ascii_hexdigit())
                || id.eq_ignore_ascii_case(&production)
                || !std::fs::read_to_string(path.join(CHALLENGE_MARKER)).is_ok_and(|text| text.trim() == id)
            {
                return Err(invalid);
            }
            (Some(path), Some(key))
        } else {
            let seed = get("NAV_GATEWAY_SIGNING_KEY").map(Secret::new);
            if seed.is_none() && !demo {
                return Err(ConfigError::Missing("NAV_GATEWAY_SIGNING_KEY"));
            }
            let root = get("NAV_GATEWAY_DATA_DIR").map(PathBuf::from);
            if root.as_ref().is_some_and(|p| p.join(CHALLENGE_MARKER).exists()) {
                return Err(ConfigError::Invalid("NAV_GATEWAY_DATA_DIR", "challenge store refused in production"));
            }
            (root, seed)
        };

        let upstream = |suffix: &str| -> Result<Option<V0200Config>, ConfigError> {
            match (get(&format!("{UPSTREAM_BASE_URL}{suffix}")), get(&format!("{UPSTREAM_USER_ID}{suffix}"))) {
                (Some(base_url), Some(user_id)) => Ok(Some(V0200Config::new(Secret::new(base_url), Secret::new(user_id)))),
                (None, None) => Ok(None),
                _ => Err(ConfigError::Invalid(UPSTREAM_BASE_URL, "base URL and API user id must be set together")),
            }
        };
        let mut station_upstreams = BTreeMap::new();
        for station in get("NAV_GATEWAY_STATIONS").unwrap_or_default().split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !crate::model::is_valid_station_id(station) {
                return Err(ConfigError::Invalid("NAV_GATEWAY_STATIONS", "not a station id"));
            }
            if let Some(config) = upstream(&format!("__{}", station.to_ascii_uppercase().replace('-', "_")))? {
                station_upstreams.insert(station.to_owned(), config);
            }
        }

        Ok(Self {
            challenge,
            bind,
            data_dir,
            repo,
            admin_tokens,
            signing_seed,
            cors_origins: get("NAV_GATEWAY_CORS_ORIGINS")
                .unwrap_or_else(|| "http://localhost:3000,http://127.0.0.1:3000".to_owned())
                .split(',')
                .map(|o| o.trim().to_owned())
                .filter(|o| !o.is_empty())
                .collect(),
            demo,
            default_upstream: upstream("")?,
            station_upstreams,
            refresh_interval: Duration::from_secs(60),
            world_config: get("NAV_GATEWAY_WORLD_CONFIG").map(PathBuf::from),
            transit_config: get("NAV_GATEWAY_TRANSIT_CONFIG").map(PathBuf::from),
            odpt_key: get("NAV_GATEWAY_ODPT_KEY").map(Secret::new),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| pairs.iter().find(|(k, _)| *k == key).map(|(_, v)| (*v).to_owned())
    }

    #[test]
    fn secrets_do_not_print() {
        let config = V0200Config::new(Secret::new("https://api.example.invalid/station-guide/"), Secret::new("RUNTIME-USER-0001"));
        let printed = format!("{config:?}");
        assert!(!printed.contains("example.invalid") && !printed.contains("RUNTIME-USER-0001"), "{printed}");
        assert!(printed.contains("<redacted>"));
    }

    #[test]
    fn secrets_are_wiped_when_dropped() {
        fn wiped_on_drop<T: ZeroizeOnDrop>() {}
        wiped_on_drop::<Secret>();

        // `Drop` runs exactly this `zeroize`. It is called on a live value
        // here, because reading the buffer after the drop would be reading
        // freed memory.
        let mut secret = Secret::new(String::from("RUNTIME-USER-0001-and-some-more"));
        let (start, capacity) = (secret.0.as_ptr(), secret.0.capacity());
        assert!(capacity >= 31);
        secret.zeroize();
        assert_eq!(secret.expose(), "");
        assert_eq!(secret.0.as_ptr(), start, "wiped in place, not reallocated");
        // SAFETY: the allocation is still owned by `secret`, and `zeroize` has just written every byte of it.
        let buffer = unsafe { std::slice::from_raw_parts(start, capacity) };
        assert!(buffer.iter().all(|byte| *byte == 0), "plaintext left behind: {buffer:?}");

        // A clone owns its own buffer; wiping one leaves the other usable.
        let original = Secret::new("token-for-mika-0001");
        let mut copy = original.clone();
        copy.zeroize();
        assert_eq!(original.expose(), "token-for-mika-0001");
    }

    #[test]
    fn secrets_compare_by_content() {
        let token = Secret::new("token-for-mika-0001");
        assert!(token == Secret::new("token-for-mika-0001"));
        // First byte, last byte, a prefix and an extension all differ.
        for other in ["Xoken-for-mika-0001", "token-for-mika-000X", "token-for-mika-000", "token-for-mika-00011", ""] {
            assert!(token != Secret::new(other), "{other}");
        }
        assert!(Secret::new("") == Secret::new(""));
    }

    #[test]
    fn fails_closed_without_tokens_or_signing_key() {
        assert_eq!(ServerConfig::from_lookup(env(&[])).unwrap_err(), ConfigError::Missing("NAV_GATEWAY_ADMIN_TOKENS"));
        let tokens = [("NAV_GATEWAY_ADMIN_TOKENS", "mika=0123456789abcdef0123")];
        assert_eq!(ServerConfig::from_lookup(env(&tokens)).unwrap_err(), ConfigError::Missing("NAV_GATEWAY_SIGNING_KEY"));
        assert!(ServerConfig::from_lookup(env(&[("NAV_GATEWAY_ADMIN_TOKENS", "mika=short")])).is_err());
        assert!(ServerConfig::from_lookup(env(&[("NAV_GATEWAY_DEMO", "1")])).unwrap().demo);
    }

    #[test]
    fn reads_per_station_upstreams() {
        let config = ServerConfig::from_lookup(env(&[
            ("NAV_GATEWAY_DEMO", "1"),
            ("NAV_GATEWAY_DB", "sqlite:/tmp/gw.db"),
            ("NAV_GATEWAY_WORLD_CONFIG", "/etc/nav-gateway/world.json"),
            ("NAV_GATEWAY_STATIONS", "aoba-north, sakuramachi-central"),
            ("NAV_GATEWAY_V0200_BASE_URL__AOBA_NORTH", "https://api.example.invalid/aoba/"),
            ("NAV_GATEWAY_V0200_API_USER_ID__AOBA_NORTH", "RUNTIME-USER-0002"),
        ]))
        .unwrap();
        assert_eq!(config.repo, RepoConfig::Sqlite("/tmp/gw.db".into()));
        assert_eq!(config.world_config, Some("/etc/nav-gateway/world.json".into()));
        assert_eq!(config.station_upstreams.keys().collect::<Vec<_>>(), ["aoba-north"]);
        assert!(config.default_upstream.is_none());
        // Half an upstream is a misconfiguration, not a silent no-op.
        assert!(ServerConfig::from_lookup(env(&[("NAV_GATEWAY_DEMO", "1"), ("NAV_GATEWAY_V0200_BASE_URL", "https://api.example.invalid/")])).is_err());
    }
}
