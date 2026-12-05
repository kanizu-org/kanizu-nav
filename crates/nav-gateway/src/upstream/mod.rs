//! The upstream seam of the strangler (ADR-04).
//!
//! Everything downstream of [`UpstreamProvider`] — alignment, snapping, the
//! published artifacts, the clients — sees only the provider-neutral types
//! in this module. Replacing `v0200` with `vNext` means writing one new
//! implementation of the trait; nothing else changes.

pub mod hours;
#[cfg(feature = "demo")]
pub mod mock;
pub mod v0200;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::clock::UnixMillis;
use crate::model::L10n;
pub use hours::{Day, HoursWindow};

/// A coordinate as the upstream published it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SourcePoint {
    /// Web Mercator (`EPSG:3857`) metres. A provider whose feed uses another
    /// CRS converts on the way in.
    pub x: f64,
    pub y: f64,
    /// Resolution the record declares: `1.0` for whole metres, `0.01` for
    /// two decimals. Coarse records are snapped rather than trusted.
    pub quantum_m: f64,
}

/// One facility or store, free of any upstream wire convention.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpstreamEntity {
    pub id: String,
    pub name: L10n,
    /// Normalised category ids (`restroom`, `coin_locker`, `restaurant`, …).
    pub categories: Vec<String>,
    /// The upstream's own floor code; resolved to a level by the pipeline.
    pub floor_code: String,
    pub point: Option<SourcePoint>,
    /// The upstream fare-area flag, undecoded (contract §3.6).
    pub fare_flag: Option<i32>,
    pub area: Option<L10n>,
    pub hours: Vec<HoursWindow>,
    pub website: Option<String>,
    /// Live occupancy / availability page, when the upstream offers one.
    pub availability_url: Option<String>,
    /// `[lon, lat]` of a record outside the station, which has no indoor position.
    pub external_lon_lat: Option<[f64; 2]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationStatus {
    Normal,
    Delayed,
    Suspended,
    /// Anything else the operator announces.
    Notice,
}

/// Service status of one railway line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpstreamOperation {
    pub line_code: String,
    pub line_name: L10n,
    pub status: OperationStatus,
    pub status_label: L10n,
    pub message: L10n,
    /// As the upstream stamped it; not parsed.
    pub updated_at: Option<String>,
}

/// Everything one fetch yields.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UpstreamData {
    pub facilities: Vec<UpstreamEntity>,
    pub stores: Vec<UpstreamEntity>,
    pub operations: Vec<UpstreamOperation>,
    /// Records the provider had to repair or drop.
    pub warnings: Vec<String>,
}

/// The last-known-good copy of a station's upstream data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpstreamSnapshot {
    /// [`UpstreamProvider::kind`] of the provider that fetched it.
    pub provider: String,
    pub fetched_at_ms: UnixMillis,
    /// Operation info is polled more often than the directory.
    pub operations_at_ms: UnixMillis,
    pub data: UpstreamData,
}

/// Why a fetch failed. Variants carry a status code or an endpoint name and
/// nothing else: no URL, no request body, no response body. An upstream that
/// echoes the caller id back in an error page cannot leak it through here.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpstreamError {
    #[error("the upstream did not answer in time")]
    Timeout,
    #[error("the upstream could not be reached")]
    Unreachable,
    #[error("the upstream is unavailable (HTTP {0})")]
    Unavailable(u16),
    #[error("the upstream rejected the request (HTTP {0})")]
    Rejected(u16),
    #[error("the upstream answer to {0} could not be decoded")]
    Decode(&'static str),
    #[error("no upstream is configured for this station")]
    NotConfigured,
}

impl UpstreamError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Unreachable => "unreachable",
            Self::Unavailable(_) => "unavailable",
            Self::Rejected(_) => "rejected",
            Self::Decode(_) => "decode",
            Self::NotConfigured => "not_configured",
        }
    }
}

/// One station's upstream data source.
#[async_trait]
pub trait UpstreamProvider: Send + Sync {
    /// Short name recorded with each snapshot: `v0200`, `vnext`.
    fn kind(&self) -> &'static str;

    /// Facilities, stores, opening hours and line status, in both languages.
    /// All-or-nothing: a partial answer would silently drop stores from the
    /// directory, so any failed request fails the fetch and the pipeline
    /// falls back to the last-known-good snapshot.
    async fn fetch(&self) -> Result<UpstreamData, UpstreamError>;

    /// Line status only; cheap enough to poll.
    async fn fetch_operations(&self) -> Result<Vec<UpstreamOperation>, UpstreamError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    /// Never contacted since the process started.
    #[default]
    Unknown,
    Ok,
    Degraded,
}

/// What the gateway knows about one station's upstream.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct UpstreamHealth {
    pub status: HealthStatus,
    pub last_attempt_at_ms: Option<UnixMillis>,
    pub last_success_at_ms: Option<UnixMillis>,
    /// [`UpstreamError::code`] of the most recent failure.
    pub last_error: Option<&'static str>,
    pub last_error_message: Option<String>,
    pub consecutive_failures: u32,
}

impl UpstreamHealth {
    pub fn record<T>(&mut self, now_ms: UnixMillis, outcome: &Result<T, UpstreamError>) {
        self.last_attempt_at_ms = Some(now_ms);
        match outcome {
            Ok(_) => {
                self.status = HealthStatus::Ok;
                self.last_success_at_ms = Some(now_ms);
                self.consecutive_failures = 0;
            }
            Err(error) => {
                self.status = HealthStatus::Degraded;
                self.last_error = Some(error.code());
                self.last_error_message = Some(error.to_string());
                self.consecutive_failures += 1;
            }
        }
    }
}
