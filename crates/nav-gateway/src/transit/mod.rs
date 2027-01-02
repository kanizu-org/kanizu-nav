//! Operator feeds, their pure per-railway compilation, and the [`runner`] that publishes the result.
//! Apart from them, the check of an uploaded platform [`calibration`].

pub mod calibration;
pub mod compile;
pub mod ledger;
pub mod odpt;
pub mod runner;
pub mod source;

pub use compile::{compile_live, compile_static, CompileError, CompiledLive, CompiledNetwork, NETWORK_TARGET_BYTES};
pub use odpt::OdptSource;
pub use runner::{withdraw_rail_feed, TransitError, TransitRunner};
pub use source::{Dataset, FeedEntitlement, HostTier, LiveBundle, MockTransitSource, StaticBundle, TransitSource};
