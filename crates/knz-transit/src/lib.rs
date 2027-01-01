//! `knz-transit` — trains for Sta.Navi: which train, which car, and where it is.
//!
//! Pure compute. It reads no clock, does no I/O and keeps no threads:
//! every function takes the corrected time as an argument, and hosts fetch
//! the documents this crate validates. Walking guidance stays with
//! `knz-core`'s `NavSession`; this crate joins the plain cost tables that
//! each station's session prices (SPEC §3).
//!
//! | Module | Role |
//! |---|---|
//! | [`calibration`] | `transit-calibration.v1`: faces, formations, access points, load-time checks (§4.1) |
//! | [`network`] | `transit-network.v1`: one railway's timetable for one service date (§4.2) |
//! | [`live`] | `transit-live.v1`, timetable matching and data age (§4.3, §4.4, §6.3) |
//! | [`car`] | Car choice from calibration and two cost tables (§5) |
//! | [`catch`] | Catch math and clock correction (§6.1, §6.2) |
//! | [`offers`] | Which services are offered, in which order (§6.4) |
//! | [`provider`] | Pushed and scripted (demo) data providers (§4.5, §12) |
//! | [`journey`] | Phases of one journey, and the commands hosts run for it (§8) |
//! | [`motion`] | On-screen train motion and car placement (§9.6) |
//!
//! Invariants kept here: no evidence gives no car advice, never a default
//! car (1); a delay never makes a train easier to catch (3); every document
//! holds integers only (11).

#![forbid(unsafe_code)]

pub mod calibration;
pub mod car;
pub mod catch;
pub mod doc;
mod geom;
pub mod ids;
pub mod journey;
pub mod live;
pub mod motion;
pub mod network;
pub mod offers;
pub mod provider;

pub use calibration::{Calibration, CalibrationDoc, OpenPackage, ValidFace};
pub use car::{CarAdvice, CarLabel, CarPick, PickReason, SideCosts, Tier};
pub use catch::{Catch, EngineClock};
pub use doc::{DataMode, DocError};
pub use ids::{ServiceKey, UnixMs};
pub use journey::{Command, Event, Journey, JourneyPlan, JourneySnapshot, Phase};
pub use live::{LiveDoc, LiveStatus};
pub use network::Network;
pub use offers::{offers, OfferQuery, Offers};
pub use provider::{PushedProvider, ScriptedProvider, TransitDataProvider};
