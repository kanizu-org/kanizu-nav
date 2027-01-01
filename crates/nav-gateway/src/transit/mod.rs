//! Operator feeds and pure, per-railway compilation. Nothing here mutates the published snapshots.

pub mod compile;
pub mod odpt;
pub mod source;

pub use compile::{compile_live, compile_static, CompileError, CompiledLive, CompiledNetwork, NETWORK_TARGET_BYTES};
pub use odpt::OdptSource;
pub use source::{Dataset, FeedEntitlement, HostTier, LiveBundle, MockTransitSource, StaticBundle, TransitSource};
