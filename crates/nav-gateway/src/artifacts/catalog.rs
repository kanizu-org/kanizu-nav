//! `catalog.json`: which stations exist and which package each one serves.
//!
//! Float-free by construction, so its canonical signed form is trivially
//! reproducible (see [`crate::signing`]): coordinates are integer `e7`
//! degrees — about a centimetre, far finer than a bounding box needs.

use std::collections::BTreeMap;

use knz_core::time::parse_rfc3339;
use serde::{Deserialize, Serialize};

use crate::clock::{rfc3339, UnixMillis};
use crate::model::{L10n, Station};
use crate::sha256_hex;
use crate::store::ArtifactKey;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogPackage {
    /// Relative to the catalog's own URL, so the catalog moves between CDN hosts unchanged.
    pub url: String,
    /// SHA-256 of the archive bytes; verify the download against it.
    pub sha256: String,
    /// `manifest.content_hash`, to cross-check after opening.
    pub content_hash: Option<String>,
    pub size_bytes: u64,
    pub schema_version: String,
    pub generated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogStation {
    pub station_id: String,
    pub name: L10n,
    pub package: CatalogPackage,
    /// `[lon, lat]` of `manifest.anchor`, degrees × 1e7.
    pub anchor_e7: [i64; 2],
    /// `[west, south, east, north]`, degrees × 1e7.
    pub bounds_e7: [i64; 4],
    pub directory_url: String,
    pub overlay_url: String,
    pub published_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub schema_version: u32,
    /// Clients keep the newest catalog they have verified and refuse an
    /// older one, so a replayed catalog cannot roll a station back.
    pub generated_at: String,
    pub stations: Vec<CatalogStation>,
}

/// The [`StationRevision`](crate::model::StationRevision) that each station is
/// at, which the public catalog does not say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revisions {
    /// A station that left the catalog up to this release may not be in `stations`.
    pub complete_after_ms: UnixMillis,
    /// By station id. One that is not in the catalog was withdrawn.
    pub stations: BTreeMap<String, String>,
}

/// The catalog as the gateway keeps it for itself, in `private/release.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRecord {
    #[serde(flatten)]
    pub catalog: Catalog,
    pub revisions: Revisions,
}

fn e7(degrees: f64) -> i64 {
    (degrees * 1e7).round() as i64
}

/// What the catalog says about a station. `station` has the name and the
/// package it was published with.
pub fn entry(station: &Station, published_at_ms: UnixMillis) -> Option<CatalogStation> {
    let package = station.package.as_ref()?;
    Some(CatalogStation {
        station_id: station.id.clone(),
        name: station.name.clone(),
        package: CatalogPackage {
            url: ArtifactKey::package(&package.sha256)?.path(),
            sha256: package.sha256.clone(),
            content_hash: package.content_hash.clone(),
            size_bytes: package.size_bytes,
            schema_version: package.schema_version.clone(),
            generated_at: package.generated_at.clone(),
        },
        anchor_e7: [e7(package.anchor[0]), e7(package.anchor[1])],
        bounds_e7: package.bounds.map(e7),
        directory_url: ArtifactKey::directory(&station.id)?.path(),
        overlay_url: ArtifactKey::overlay(&station.id)?.path(),
        published_at: rfc3339(published_at_ms),
    })
}

impl CatalogStation {
    /// Stands for the revision of a station whose release left no record.
    pub fn unrecorded_revision(&self) -> String {
        sha256_hex(&serde_json::to_vec(self).expect("catalog serialises"))
    }

    /// When the publication it describes was released.
    pub fn published_at_ms(&self) -> Option<UnixMillis> {
        parse_rfc3339(&self.published_at)
    }
}

/// Lists `stations` by id.
pub fn build(now_ms: UnixMillis, mut stations: Vec<CatalogStation>) -> Catalog {
    stations.sort_by(|a, b| a.station_id.cmp(&b.station_id));
    Catalog { schema_version: SCHEMA_VERSION, generated_at: rfc3339(now_ms), stations }
}
