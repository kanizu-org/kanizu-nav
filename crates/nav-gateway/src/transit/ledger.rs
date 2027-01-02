//! What must outlive a railway's published files: who may write them, the
//! last live stamp, and what each station position means.
//!
//! Live trains name stations by position, and a client reads them with
//! whichever timetable it holds until that one expires. So a feed's station
//! list only grows at the end. Both the repository and the snapshot store keep
//! a copy, because either may be the only one that survives a restart.

use knz_transit::ids::{RailwayId, StationRef};
use knz_transit::network::NetworkStation;
use knz_transit::UnixMs;
use serde::{Deserialize, Serialize};

use super::source::{FeedEntitlement, HostTier};
use crate::model::LiveStamp;
use crate::sha256_hex;

/// Whose data a file holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailFeed {
    pub operator: String,
    pub tier: HostTier,
    pub attribution_id: String,
}

impl From<&FeedEntitlement> for RailFeed {
    fn from(entitlement: &FeedEntitlement) -> Self {
        Self { operator: entitlement.operator.clone(), tier: entitlement.tier, attribution_id: entitlement.attribution_id.clone() }
    }
}

/// The feed that may write rail files. The epoch rises with every change, so a
/// gateway still running with an earlier feed can tell that it lost them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailOwner {
    pub epoch: u64,
    /// `None` while the feed is switched off.
    pub feed: Option<RailFeed>,
}

impl RailOwner {
    /// `feed` starts to publish where `seen` was on record. Gateways with the
    /// same feed share an epoch.
    pub fn next(feed: Option<&RailFeed>, seen: [Option<&Self>; 2]) -> Self {
        let epoch = seen.into_iter().flatten().map(|owner| owner.epoch).max();
        let mut last = seen.into_iter().flatten().filter(|owner| Some(owner.epoch) == epoch);
        let joins = epoch.is_some() && last.all(|owner| owner.feed.as_ref() == feed);
        Self { epoch: epoch.unwrap_or(0) + u64::from(!joins), feed: feed.cloned() }
    }
}

/// The station list of another feed, which clients may hold until `until_ms`.
/// Only digests of the ids, as its data may no longer be used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EarlierList {
    digests: Vec<String>,
    until_ms: UnixMs,
}

fn digest(station: &StationRef) -> String {
    sha256_hex(station.as_str().as_bytes())
}

/// One railway's station list, as its feed has published it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailLedger {
    pub feed: RailFeed,
    pub epoch: u64,
    /// Every station this feed ever listed, in the order of the first time. The
    /// list of any of its timetables is the start of this one.
    pub stations: Vec<NetworkStation>,
    /// When the last timetable with this list expires.
    pub valid_until_ms: UnixMs,
    pub earlier: Vec<EarlierList>,
}

impl RailLedger {
    /// The later of two copies. Within an epoch the longer list holds the other.
    pub fn latest(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        a.into_iter().chain(b).max_by_key(|ledger| (ledger.epoch, ledger.stations.len()))
    }

    /// Puts the stations `feed` lists now in the order published before. A new
    /// one goes to the end. One that is gone keeps its place if it came from
    /// the same feed; another feed's data is not carried over.
    pub fn arrange(&self, feed: &RailFeed, fresh: &mut Vec<NetworkStation>) {
        let mut added = std::mem::take(fresh);
        for station in &self.stations {
            match added.iter().position(|new| new.id == station.id) {
                Some(i) => fresh.push(added.remove(i)),
                None if &self.feed == feed => fresh.push(station.clone()),
                None => {}
            }
        }
        fresh.append(&mut added);
    }

    /// The ledger for `stations`, which [`arrange`](Self::arrange) has put in order.
    pub fn next(last: Option<Self>, feed: &RailFeed, epoch: u64, stations: &[NetworkStation], valid_until_ms: UnixMs, now: UnixMs) -> Self {
        let mut next = Self { feed: feed.clone(), epoch, stations: stations.to_vec(), valid_until_ms, earlier: Vec::new() };
        if let Some(last) = last {
            next.earlier = last.earlier;
            if &last.feed == feed {
                next.valid_until_ms = valid_until_ms.max(last.valid_until_ms);
            } else {
                next.earlier.push(EarlierList { digests: last.stations.iter().map(|s| digest(&s.id)).collect(), until_ms: last.valid_until_ms });
            }
            next.earlier.retain(|list| list.until_ms > now);
        }
        next
    }

    /// Whether a client with another feed's timetable would take `position`
    /// for a different station. One whose list is shorter finds none there.
    pub fn is_misread(&self, position: u16, now: UnixMs) -> bool {
        let position = usize::from(position);
        let meant = self.stations.get(position).map(|s| digest(&s.id));
        self.earlier.iter().filter(|list| list.until_ms > now).any(|list| list.digests.get(position).is_some_and(|old| Some(old) != meant.as_ref()))
    }

    /// Whether `stations` is the start of this list.
    pub fn starts_with(&self, stations: &[NetworkStation]) -> bool {
        stations.len() <= self.stations.len() && stations.iter().zip(&self.stations).all(|(a, b)| a.id == b.id)
    }
}

/// The snapshot store's copy, one file per railway.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailRecord {
    pub railway: RailwayId,
    /// Of the last live document, whichever feed it came from.
    pub stamp: Option<LiveStamp>,
    pub ledger: Option<RailLedger>,
}

#[cfg(test)]
mod tests {
    use knz_transit::doc::Name;

    use super::*;

    fn feed(operator: &str) -> RailFeed {
        RailFeed { operator: operator.into(), tier: HostTier::Public, attribution_id: "paper".into() }
    }

    fn stations(names: &str) -> Vec<NetworkStation> {
        let station = |name: char| NetworkStation {
            id: StationRef::new(format!("odpt.Station:Toei.Paper.{name}")).unwrap(),
            name: Name { ja: name.to_string(), en: None },
            lon_e7: 0,
            lat_e7: 0,
        };
        names.chars().map(station).collect()
    }

    #[test]
    fn an_epoch_ends_when_the_feed_changes() {
        let (ours, other) = (feed("a"), feed("b"));
        let owner = |epoch, feed: &RailFeed| RailOwner { epoch, feed: Some(feed.clone()) };
        let off = RailOwner { epoch: 4, feed: None };
        let next = |a: Option<&RailOwner>, b: Option<&RailOwner>| RailOwner::next(Some(&ours), [a, b]).epoch;
        assert_eq!(next(None, None), 1);
        assert_eq!(next(Some(&owner(3, &ours)), None), 3, "another gateway with the same feed");
        assert_eq!(next(Some(&owner(3, &ours)), Some(&owner(2, &other))), 3, "one place was behind");
        assert_eq!(next(Some(&owner(3, &ours)), Some(&owner(4, &other))), 5);
        assert_eq!(next(Some(&owner(3, &ours)), Some(&owner(3, &other))), 4, "the two places disagree");
        assert_eq!(next(Some(&off), Some(&owner(1, &ours))), 5);
    }

    #[test]
    fn a_feed_keeps_its_positions_and_drops_another_feeds_data() {
        let (ours, other) = (feed("a"), feed("b"));
        let arranged = |last: &RailLedger, feed: &RailFeed, names: &str| {
            let mut fresh = stations(names);
            last.arrange(feed, &mut fresh);
            fresh
        };
        let first = RailLedger::next(None, &ours, 1, &stations("ABR"), 100, 0);
        assert_eq!(arranged(&first, &ours, "NAB"), stations("ABRN"));
        assert!(first.starts_with(&stations("AB")) && !first.starts_with(&stations("BA")));

        let list = arranged(&first, &other, "NMBA");
        assert_eq!(list, stations("ABNM"));
        let second = RailLedger::next(Some(first), &other, 2, &list, 200, 50);
        let misread = |now| (0..5).map(|position| second.is_misread(position, now)).collect::<Vec<_>>();
        assert_eq!(misread(99), [false, false, true, false, false], "R was third; nobody knew a fourth");
        assert_eq!(misread(100), [false; 5], "the last of the old timetables has expired");
        assert!(!serde_json::to_string(&second).unwrap().contains("Paper.R"));
        assert!(RailLedger::next(Some(second), &other, 2, &list, 300, 100).earlier.is_empty());
    }
}
