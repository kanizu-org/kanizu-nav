//! `transit-live.v1` (SPEC §4.3), matching live trains to the timetable
//! (§4.4) and how old live data may get before it stops counting (§6.3).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::doc::{invalid, nullable, parse, DocError, LiveSchema, Name};
use crate::ids::{RailDirection, RailwayId, TrainNumber, UnixMs};
use crate::network::{Network, Service};

/// Live data at most this old moves the train and may raise `observed_bound`.
pub const FRESH_MS: i64 = 60_000;
/// Older than this, live data no longer counts: the timetable takes over.
pub const AGING_MS: i64 = 150_000;
/// A sighting raises the catch bound only while at most this old (§6.1).
pub const BOUND_MAX_AGE_MS: i64 = 90_000;
/// A sighting stamped at most this far ahead of the clock is clock skew (§7.2). Further ahead, it does not count.
pub const FUTURE_SKEW_MS: i64 = 30_000;
/// A timetable service is a match candidate from this long before its first
/// departure until this long after its last arrival.
const MATCH_WINDOW_MS: i64 = 30 * 60_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveDoc {
    pub schema: LiveSchema,
    pub railway: RailwayId,
    /// Never goes backwards, also after a gateway restart.
    pub live_seq: u64,
    pub generated_at_unix_ms: UnixMs,
    pub upstream: UpstreamStatus,
    pub notices: Vec<Notice>,
    pub trains: Vec<LiveTrain>,
}

impl LiveDoc {
    pub fn parse(bytes: &[u8]) -> Result<Self, DocError> {
        let doc: Self = parse(bytes)?;
        doc.check()?;
        Ok(doc)
    }

    pub fn check(&self) -> Result<(), DocError> {
        for t in &self.trains {
            if t.to == Some(t.from) {
                return Err(invalid(format!("train {} runs from a station to itself", t.train_number)));
            }
            if t.valid_until_unix_ms < t.observed_at_unix_ms {
                return Err(invalid(format!("train {} expires before it was observed", t.train_number)));
            }
            if t.cars == Some(0) {
                return Err(invalid(format!("train {} has no cars", t.train_number)));
            }
        }
        Ok(())
    }

    /// Live data names no source, so only its ids tell that it is invented.
    pub fn is_synthetic(&self) -> bool {
        self.railway.is_synthetic() || self.trains.iter().any(|t| t.direction.is_synthetic())
    }

    /// The whole line is suspended or cancelled: nothing on it is offered (§11).
    pub fn suspended(&self) -> bool {
        self.notices.iter().any(|n| matches!(n.kind, NoticeKind::Suspended | NoticeKind::Cancelled) && n.train_number.is_none())
    }

    /// A notice ends this train's run.
    pub fn ends(&self, train_number: &TrainNumber) -> bool {
        self.notices.iter().any(|n| matches!(n.kind, NoticeKind::Suspended | NoticeKind::Cancelled) && n.train_number.as_ref() == Some(train_number))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpstreamStatus {
    Ok,
    /// For example the ODPT clock differs from the gateway's by more than 5 s.
    Degraded,
    /// Polls fail. Observations keep their old times.
    Down,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notice {
    pub kind: NoticeKind,
    /// The train the notice is about, or `null` for the whole line.
    #[serde(deserialize_with = "nullable")]
    pub train_number: Option<TrainNumber>,
    pub text: Name,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    Suspended,
    Cancelled,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveTrain {
    pub train_number: TrainNumber,
    pub direction: RailDirection,
    /// Station index in the railway's network document.
    pub from: u16,
    /// `null`: the source reports the train at or near `from` ("near", not "at").
    #[serde(deserialize_with = "nullable")]
    pub to: Option<u16>,
    /// `null` means unknown, not zero.
    #[serde(deserialize_with = "nullable")]
    pub delay_s: Option<i32>,
    #[serde(deserialize_with = "nullable")]
    pub cars: Option<u8>,
    pub observed_at_unix_ms: UnixMs,
    pub valid_until_unix_ms: UnixMs,
}

impl LiveTrain {
    /// `now − observed_at`. Negative for a sighting stamped in the future, whose real age is unknown.
    pub fn age_ms(&self, now: UnixMs) -> i64 {
        now.saturating_sub(self.observed_at_unix_ms)
    }

    /// Where the train is in terms of `service`'s stops. `None` when it is
    /// reported at a station the service does not stop at.
    pub fn locate(&self, service: &Service) -> Option<Sighting> {
        let from = service.stop_pos(self.from)?;
        let to = match self.to {
            Some(to) => Some(service.stop_pos(to)?),
            None => None,
        };
        Some(Sighting { from, to })
    }
}

/// A live position in stop positions of one service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sighting {
    pub from: usize,
    /// `None`: at or near `from`.
    pub to: Option<usize>,
}

impl Sighting {
    /// The stop the train reaches next, or is at: `to` between stations, else `from` (§6.1).
    pub fn next(self) -> usize {
        self.to.unwrap_or(self.from)
    }

    /// The train has left the stop at `pos`.
    pub fn has_left(self, pos: usize) -> bool {
        self.from > pos || (self.from == pos && self.to.is_some())
    }
}

/// How far live data can be trusted for one train (§6.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveStatus {
    /// Age ≤ 60 s and valid: position, delay and `observed_bound`.
    LiveMatched,
    /// 60 s < age ≤ 150 s and valid: position with its age, and delay. The train stops moving.
    /// Also a sighting stamped up to 30 s in the future: it cannot prove that it is fresh.
    LiveAging,
    /// Fresh, but no single timetable match: drawn, never offered.
    LiveUnscheduled,
    /// Older, stamped far in the future, or the upstream is down: timetable only, labelled "scheduled".
    TimetableFallback,
    /// No network document for the date: platform guidance only.
    Unavailable,
}

impl LiveStatus {
    /// Status of one live train at `now`. `matched` is true when it matches exactly one service.
    pub fn of(train: &LiveTrain, upstream: UpstreamStatus, matched: bool, now: UnixMs) -> Self {
        let age = train.age_ms(now);
        if upstream == UpstreamStatus::Down || !(-FUTURE_SKEW_MS..=AGING_MS).contains(&age) || now > train.valid_until_unix_ms {
            Self::TimetableFallback
        } else if !matched {
            Self::LiveUnscheduled
        } else if (0..=FRESH_MS).contains(&age) {
            Self::LiveMatched
        } else {
            Self::LiveAging
        }
    }

    /// Position and delay may be shown and used for estimates.
    pub fn is_live(self) -> bool {
        matches!(self, Self::LiveMatched | Self::LiveAging)
    }
}

/// One service of one network document.
#[derive(Debug, Clone, Copy)]
pub struct ServiceRef<'n> {
    pub network: &'n Network,
    pub service: &'n Service,
}

/// The timetable services a live train may be.
#[derive(Debug, Clone, Copy)]
pub enum TrainMatch<'n> {
    None,
    One(ServiceRef<'n>),
    /// Two or more candidates: treated as no match.
    Ambiguous,
}

/// Matches by railway, train number and direction within the active service
/// dates. The number is compared as an opaque label, never parsed.
pub fn match_train<'n>(networks: &'n [Arc<Network>], railway: &RailwayId, train: &LiveTrain, now: UnixMs) -> TrainMatch<'n> {
    let mut candidates = networks.iter().filter(|n| n.railway() == railway && n.is_current(now)).flat_map(|network| {
        network
            .services()
            .iter()
            .filter(move |s| s.train_number == train.train_number && s.direction == train.direction && running_near(network, s, now))
            .map(move |service| ServiceRef { network, service })
    });
    match (candidates.next(), candidates.next()) {
        (None, _) => TrainMatch::None,
        (Some(one), None) => TrainMatch::One(one),
        (Some(_), Some(_)) => TrainMatch::Ambiguous,
    }
}

fn running_near(network: &Network, service: &Service, now: UnixMs) -> bool {
    let first = service.stops.first().and_then(|s| s.departure_s.or(s.arrival_s));
    let last = service.stops.last().and_then(|s| s.arrival_s.or(s.departure_s));
    match (first, last) {
        (Some(first), Some(last)) => (network.unix_ms(first) - MATCH_WINDOW_MS..=network.unix_ms(last) + MATCH_WINDOW_MS).contains(&now),
        _ => false,
    }
}
