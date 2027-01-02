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
    /// For a railway whose files say nothing about the feed they came from.
    pub fn of_unknown_feed() -> Self {
        let feed = RailFeed { operator: String::new(), tier: HostTier::Public, attribution_id: String::new() };
        Self { feed, epoch: 0, stations: Vec::new(), valid_until_ms: 0, earlier: Vec::new() }
    }

    /// The later of two copies, with what only the other one remembers.
    pub fn latest(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        let (Some(a), Some(b)) = (&a, &b) else { return a.or(b) };
        let rank = |ledger: &Self| (ledger.epoch, ledger.stations.len());
        let (mut latest, other) = if rank(a) > rank(b) { (a.clone(), b) } else { (b.clone(), a) };
        latest.absorb_all(other);
        Some(latest)
    }

    fn digests(&self) -> Vec<String> {
        self.stations.iter().map(|station| digest(&station.id)).collect()
    }

    /// Remembers that clients may hold a timetable with the stations `digests`
    /// until `until_ms`. One that agrees with this list needs no entry.
    pub fn absorb(&mut self, digests: Vec<String>, until_ms: UnixMs) {
        if self.digests().starts_with(&digests) {
            self.valid_until_ms = self.valid_until_ms.max(until_ms);
        } else if let Some(list) = self.earlier.iter_mut().find(|list| list.digests == digests) {
            list.until_ms = list.until_ms.max(until_ms);
        } else {
            self.earlier.push(EarlierList { digests, until_ms });
        }
    }

    fn absorb_all(&mut self, other: &Self) {
        for list in &other.earlier {
            self.absorb(list.digests.clone(), list.until_ms);
        }
        self.absorb(other.digests(), other.valid_until_ms);
    }

    /// Puts the stations `feed` lists now in the order published before. A new
    /// one goes to the end. One that is gone keeps its place if it came from
    /// the same feed; another feed's data is not carried over.
    pub fn arrange(&self, feed: &RailFeed, fresh: &mut Vec<NetworkStation>) {
        let mut added = std::mem::take(fresh);
        let mut order = self.digests();
        if order.is_empty() {
            // All that is known is what clients hold.
            order = self.earlier.iter().map(|list| &list.digests).max_by_key(|digests| digests.len()).cloned().unwrap_or_default();
        }
        for (i, known) in order.iter().enumerate() {
            match added.iter().position(|new| &digest(&new.id) == known) {
                Some(i) => fresh.push(added.remove(i)),
                None if &self.feed == feed => fresh.extend(self.stations.get(i).cloned()),
                None => {}
            }
        }
        fresh.append(&mut added);
    }

    /// The ledger for `stations`, which [`arrange`](Self::arrange) has put in order.
    pub fn next(last: Option<Self>, feed: &RailFeed, epoch: u64, stations: &[NetworkStation], valid_until_ms: UnixMs, now: UnixMs) -> Self {
        let mut next = Self { feed: feed.clone(), epoch, stations: stations.to_vec(), valid_until_ms, earlier: Vec::new() };
        if let Some(last) = last {
            next.absorb_all(&last);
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
    /// Sightings in a live document up to this `live_seq` are not to be used
    /// again: the feed was switched off or changed hands since. The document
    /// itself can still be there, if it was not possible to remove it.
    #[serde(default)]
    pub cleared_seq: u64,
    pub ledger: Option<RailLedger>,
}

impl RailRecord {
    pub fn new(railway: RailwayId) -> Self {
        Self { railway, stamp: None, cleared_seq: 0, ledger: None }
    }

    /// Whether `ledger` continues in the same hands.
    pub fn is_held_by(&self, feed: &RailFeed, epoch: u64) -> bool {
        self.ledger.as_ref().is_some_and(|held| held.epoch == epoch && &held.feed == feed)
    }

    /// Whether the document `published` has sightings that `feed` may go on showing.
    pub fn keeps(&self, published: LiveStamp, feed: &RailFeed, epoch: u64) -> bool {
        self.is_held_by(feed, epoch) && published.seq > self.cleared_seq
    }

    /// Passes the railway on to the owner of `ledger`. `published` is the
    /// document that is there now.
    pub fn hand_to(&mut self, ledger: RailLedger, published: Option<LiveStamp>) {
        if !self.is_held_by(&ledger.feed, ledger.epoch) {
            self.clear(published);
        }
        self.ledger = Some(ledger);
    }

    /// Nothing seen so far is to be used again.
    pub fn clear(&mut self, published: Option<LiveStamp>) {
        self.stamp = LiveStamp::latest(self.stamp, published);
        self.cleared_seq = self.stamp.map_or(0, |stamp| stamp.seq);
    }
}

/// What a network document says about positions: its railway, station digests
/// and expiry. It may be in its signed envelope or not.
pub fn positions_in(bytes: &[u8]) -> Option<(RailwayId, Vec<String>, UnixMs)> {
    #[derive(Deserialize)]
    struct Head {
        railway: RailwayId,
        valid_until_unix_ms: UnixMs,
        stations: Vec<Listed>,
    }
    #[derive(Deserialize)]
    struct Listed {
        id: StationRef,
    }
    let mut document: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if let Some(signed) = document.get_mut("transit") {
        document = signed.take();
    }
    let head: Head = serde_json::from_value(document).ok()?;
    Some((head.railway, head.stations.iter().map(|station| digest(&station.id)).collect(), head.valid_until_unix_ms))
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

    #[test]
    fn what_either_copy_remembers_counts() {
        let digests = |names| RailLedger::next(None, &feed("x"), 1, &stations(names), 0, 0).digests();
        let mut lost = RailLedger::of_unknown_feed();
        for (names, until) in [("AB", 100), ("AB", 90), ("ABC", 80)] {
            lost.absorb(digests(names), until);
        }
        assert_eq!(lost.earlier.len(), 2);
        let mut fresh = stations("NBA");
        lost.arrange(&feed("a"), &mut fresh);
        assert_eq!(fresh, stations("ABN"));

        let ours = RailLedger::next(None, &feed("a"), 3, &fresh, 200, 0);
        for (a, b) in [(&ours, &lost), (&lost, &ours)] {
            let merged = RailLedger::latest(Some(a.clone()), Some(b.clone())).unwrap();
            assert_eq!((merged.epoch, merged.stations.len(), merged.earlier.len()), (3, 3, 1), "AB agrees with ABN, ABC does not");
            assert!(merged.is_misread(2, 79) && !merged.is_misread(2, 80) && !merged.is_misread(1, 79));
        }
    }
}
