//! `nav-gateway` — the Sta.Navi strangler gateway (ADR-04).
//!
//! Clients never talk to the legacy `v0200` station-guide API. This service
//! ingests it server-side, aligns its coordinates into the canonical
//! `.knznav` frame, and publishes static artifacts a CDN can serve through
//! any upstream outage:
//!
//! | Artifact | Cache | Built by |
//! |---|---|---|
//! | `packages/<sha256>.knznav` | immutable | [`gateway::Gateway::ingest_package`] |
//! | `catalog.json` (Ed25519-signed) | short TTL | [`artifacts::catalog`] + [`signing`] |
//! | `world/index.json` (Ed25519-signed) | short TTL | [`artifacts::world_index`] + [`signing`] |
//! | `stations/<id>/directory.json` | short TTL | [`artifacts::directory`] |
//! | `stations/<id>/overlay.json` | very short TTL | [`artifacts::overlay`] |
//! | `transit/index.json`, `transit/network/<railway>/<date>.json` (Ed25519-signed) | short TTL | [`transit::runner`] + [`signing`] |
//! | `transit/live/<railway>.json` | very short TTL | [`transit::runner`] |
//! | `transit/calibration/<package sha256>.json` (Ed25519-signed) | short TTL | [`transit::calibration`] + [`signing`] |
//!
//! | Module | Role |
//! |---|---|
//! | [`upstream`] | Swappable [`upstream::UpstreamProvider`]; `v0200` wire format stays inside [`upstream::v0200`] |
//! | [`geo`], [`helmert`], [`alignment`] | Zero-PROJ `EPSG:3857 → WGS84 → ECEF → ENU`, least-squares 2D Helmert, the `< 1 m` RMS gate |
//! | [`snap`] | Floor- and fare-zone-locked snap for low-precision legacy records |
//! | [`store`] | [`store::SnapshotStore`]: where published artifacts live, and their cache policy |
//! | [`repo`] | [`repo::Repository`]: stations, alignments, overrides, hash-chained audit log |
//! | [`gateway`] | The publish pipeline and last-known-good failover |
//! | [`transit`] | The rail feed: source, entitlements, compilation, and its own two timers |
//! | [`http`] | Public read-only CDN routes and the bearer-protected admin API |
//! | [`logging`] | The process log, with the HTTP client's connection logging capped |
//!
//! The dependency points one way: this crate uses `knz-core` to validate
//! packages and to prove its `overlay.json` parses; `knz-core` knows nothing
//! about it and stays free of async and network code (ADR-01, ADR-02).

pub mod alignment;
pub mod artifacts;
pub mod clock;
pub mod config;
#[cfg(feature = "demo")]
pub mod demo;
pub mod gateway;
pub mod geo;
pub mod helmert;
pub mod http;
pub mod logging;
pub mod model;
pub mod package;
pub mod repo;
pub mod signing;
pub mod snap;
pub mod store;
pub mod transit;
pub mod upstream;

/// Lowercase hex of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit(u32::from(byte >> 4), 16).expect("nibble"));
        out.push(char::from_digit(u32::from(byte & 0xf), 16).expect("nibble"));
    }
    out
}

/// Decodes lowercase or uppercase hex. `None` on odd length or a non-hex digit.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    text.as_bytes().chunks(2).map(|pair| Some((char::from(pair[0]).to_digit(16)? << 4 | char::from(pair[1]).to_digit(16)?) as u8)).collect()
}

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(bytes))
}
