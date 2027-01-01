//! `knz-core` — the shared pure-compute core of Sta.Navi.
//!
//! Everything here is synchronous and does no I/O beyond mapping a package
//! file: no async runtime, no network stack, no font or text shaping
//! (ADR-01, ADR-02). The platform owns downloads, the clock and typography;
//! this crate owns package parsing, routing, search and guidance, and
//! behaves identically on iOS, Android and the web.
//!
//! | Module | Role |
//! |---|---|
//! | [`package`] | Zero-copy `.knznav` v1.0 / v1.1 / v1.2 reader, integrity checks, level aliasing |
//! | [`routing`] | CSR graph, live overlay mask, multi-profile A*, node snapping |
//! | [`search`] | Bilingual JP/EN POI search and category normalisation |
//! | [`guidance`] | Maneuver compression, bilingual instructions, off-route tracking |
//! | [`content`] | Sideloaded rich place content (`stores.json` + hero images), joined by `poi_id` |
//! | [`session`] | `Arc`-pinned sessions, `(generation, revision)` fencing, hot-swap |
//!
//! ```no_run
//! use std::sync::Arc;
//! use knz_core::package::{LoadedPackage, OpenOptions};
//! use knz_core::routing::{Profile, RouteOutcome, RouteRequest};
//! use knz_core::session::NavSession;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let pkg = Arc::new(LoadedPackage::open_mmap("station.knznav", &OpenOptions::default())?);
//! let mut session = NavSession::new(pkg.clone());
//! let graph = pkg.graph();
//! let (from, to) = (graph.node_index(12).unwrap(), graph.node_index(480).unwrap());
//! let now_unix_ms = 0; // supplied by the platform
//! match session.route(&RouteRequest::new(from, to, Profile::StepFree), now_unix_ms)? {
//!     RouteOutcome::Route(route) => println!("{:.0} m, stale: {}", route.distance_m, route.stale_overlay_warning),
//!     RouteOutcome::StepFreeBlockedByOutage(blocked) => println!("ask staff; blocked by {:?}", blocked.blocking_asset_ids),
//!     RouteOutcome::NoRoute(none) => println!("no route: {:?}", none.reason),
//! }
//! # Ok(()) }
//! ```

#![deny(unsafe_code)]

pub mod content;
mod crc32;
pub mod error;
pub mod geo;
pub mod guidance;
pub mod nav;
pub mod package;
pub mod routing;
pub mod search;
pub mod session;
pub mod sort;
pub mod time;
pub mod world;

#[cfg(feature = "testkit")]
pub mod testkit;

pub use error::PackageError;
pub use package::{LoadedPackage, OpenOptions, Verify};
pub use routing::{Fence, Profile, RouteOutcome, RouteRequest};
pub use session::NavSession;
