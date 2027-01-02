//! A review is for one dataset on one host, never for an operator in general.
use std::collections::BTreeMap;

use async_trait::async_trait;
use knz_transit::ids::{RailwayId, ServiceDate};
use knz_transit::live::{Notice, UpstreamStatus};
use knz_transit::network::{NetworkStation, Source};
use serde::{Deserialize, Serialize};

use super::odpt::{Timetable, Train};
use crate::upstream::UpstreamError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostTier {
    Public,
    Registered,
    Challenge,
}

impl From<HostTier> for knz_transit::network::HostTier {
    fn from(tier: HostTier) -> Self {
        match tier {
            HostTier::Public => Self::Public,
            HostTier::Registered => Self::Registered,
            HostTier::Challenge => Self::Challenge,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dataset {
    Railway,
    Station,
    TrainTimetable,
    Gtfs,
    Train,
    TrainInformation,
}

impl Dataset {
    pub const ALL: [Self; 6] = [Self::Railway, Self::Station, Self::TrainTimetable, Self::Gtfs, Self::Train, Self::TrainInformation];
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedEntitlement {
    pub id: String,
    pub tier: HostTier,
    pub operator: String,
    pub dataset: Dataset,
    pub licence: String,
    pub attribution_id: String,
    pub may_redistribute_normalized: bool,
    pub checked_on: String,
}

impl FeedEntitlement {
    pub(crate) fn reviewed(&self) -> bool {
        self.may_redistribute_normalized
            && [&self.id, &self.licence, &self.attribution_id].iter().all(|s| !s.trim().is_empty())
            && self.operator.strip_prefix("odpt.Operator:").is_some_and(|name| !name.is_empty())
            && ServiceDate::try_from(self.checked_on.clone()).is_ok()
    }
}

/// Only an admitted source builds bundles. No key or request URL crosses this boundary.
#[derive(Clone)]
pub struct StaticBundle {
    pub(super) source: Source,
    pub(super) stations: BTreeMap<RailwayId, Vec<NetworkStation>>,
    pub(super) trips: Vec<Timetable>,
    pub(super) calendar: String,
    pub(super) dates: String,
    pub(super) calendar_ids: BTreeMap<String, String>,
    pub(super) rollover_s: u32,
}

#[derive(Clone)]
pub struct LiveBundle {
    pub(super) tier: HostTier,
    pub(super) attribution_id: String,
    pub(super) upstream: UpstreamStatus,
    pub(super) trains: Vec<Train>,
    pub(super) notices: Vec<(Option<RailwayId>, Notice)>,
}

#[async_trait]
pub trait TransitSource: Send + Sync {
    async fn fetch_static(&self) -> Result<StaticBundle, UpstreamError>;
    async fn fetch_live(&self) -> Result<LiveBundle, UpstreamError>;
}

/// Replay the same decoded fixtures without a clock or HTTP server.
pub struct MockTransitSource {
    pub static_bundle: StaticBundle,
    pub live_bundle: LiveBundle,
}

#[async_trait]
impl TransitSource for MockTransitSource {
    async fn fetch_static(&self) -> Result<StaticBundle, UpstreamError> {
        Ok(self.static_bundle.clone())
    }
    async fn fetch_live(&self) -> Result<LiveBundle, UpstreamError> {
        Ok(self.live_bundle.clone())
    }
}
