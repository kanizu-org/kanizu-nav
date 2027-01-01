//! Which services are offered (SPEC §6.4).

use std::sync::Arc;

use knz_core::{Fence, Profile};
use serde::Serialize;

use crate::calibration::ValidFace;
use crate::car::{choose_car, step_free, ActiveWalk, CarAdvice, CarChoice, CarQuery, CarSide, CostError, FacilityCar, NoCarReason, SideCosts};
use crate::catch::{catch, observed_bound, scheduled_departure_ms, walk_hi_ms, Catch, CatchInput, EngineClock};
use crate::doc::Name;
use crate::ids::{FormationId, RailDirection, RailwayId, ServiceKey, StationRef, TrainNumber, UnixMs};
use crate::live::{match_train, LiveDoc, LiveStatus, LiveTrain, Sighting, TrainMatch};
use crate::network::{active_day, Network, Service};

/// At most this many catchable services are listed.
pub const MAX_OFFERS: usize = 3;
/// Time to leave the train at B, added before the walk to the goal.
pub const ALIGHTING_MS: i64 = 15_000;

/// The walk between the platform and the traveller's start or goal, for a
/// station whose access points are not priced, for example without calibration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformWalk {
    Ms(i64),
    /// The package is open and the session finds no route under this profile.
    NoRoute,
    /// The package is open and the walk is not priced yet.
    NotPriced,
    /// The station has no indoor package at all: the ride is still offered, without a walk at B (§8.3).
    NoIndoorMap,
}

/// One end of the journey.
#[derive(Debug, Clone, Copy)]
pub struct StationSide<'a> {
    /// The ODPT station in the network document.
    pub station: &'a StationRef,
    /// The face for the chosen direction, if the calibration names exactly one.
    pub face: Option<&'a ValidFace>,
    pub costs: Option<&'a SideCosts>,
    pub fence: Fence,
    pub outage: bool,
    /// Walk to (A) or from (B) the platform, from where the traveller is now. Used only while `costs` is `None`.
    pub platform_walk: PlatformWalk,
}

impl StationSide<'_> {
    fn car_side(&self) -> CarSide<'_> {
        CarSide { face: self.face, costs: self.costs, fence: self.fence, outage: self.outage }
    }

    fn platform_walk(&self) -> PlatformWalk {
        self.costs.map_or(self.platform_walk, |costs| costs.min_ms().map_or(PlatformWalk::NoRoute, PlatformWalk::Ms))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OfferQuery<'a> {
    pub clock: EngineClock,
    pub profile: Profile,
    pub assistance_lead_ms: i64,
    pub railway: &'a RailwayId,
    pub direction: &'a RailDirection,
    pub a: StationSide<'a>,
    pub b: StationSide<'a>,
    /// Network documents of the active service dates for `railway`.
    pub networks: &'a [Arc<Network>],
    pub live: Option<&'a LiveDoc>,
    /// Services the traveller said they missed on this journey.
    pub locked_out: &'a [ServiceKey],
    /// During the walk: `hud.remaining_s` in place of the planned walk, for the door it leads to and no other.
    pub active_walk: Option<ActiveWalk>,
    pub facility: &'a [FacilityCar],
    /// `(formation, k)` a full route refused at A or B (§5.4).
    pub refused: &'a [(FormationId, u8)],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferStatus {
    Ok,
    /// No network document for the date: platform guidance only.
    Unavailable,
    /// A notice suspends or cancels the whole line: nothing is offered.
    Suspended,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Offer {
    pub key: ServiceKey,
    pub train_type: Name,
    pub destination: Name,
    pub live: LiveStatus,
    /// Shown as schedule + delay. `None`: unknown, or no live data.
    pub delay_s: Option<i32>,
    pub scheduled_departure_a: UnixMs,
    pub estimated_departure_a: UnixMs,
    pub estimated_arrival_b: UnixMs,
    /// `estimated_arrival_B + 15 s + walk_B`. Without an indoor map of B it leaves out the walk.
    pub finish: UnixMs,
    pub catch: Catch,
    pub car: CarChoice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Offers {
    pub status: OfferStatus,
    /// Catchable services, earliest finish first.
    pub offers: Vec<Offer>,
    /// Services that have not left but cannot be caught, earliest departure first ("too tight").
    pub too_tight: Vec<Offer>,
    /// Services left out because the step-free route is cut at A or B.
    pub step_free_blocked: Option<NoCarReason>,
    pub check_station_clock: bool,
}

/// Lists up to three catchable services that stop at A and then B in the
/// chosen direction and are not ended by a notice.
pub fn offers(q: &OfferQuery<'_>) -> Result<Offers, CostError> {
    let now = q.clock.now;
    let mut out = Offers {
        status: OfferStatus::Ok,
        offers: Vec::new(),
        too_tight: Vec::new(),
        step_free_blocked: None,
        check_station_clock: q.clock.check_station_clock,
    };
    let current = match running(q) {
        Ok(current) => current,
        Err(status) => {
            out.status = status;
            return Ok(out);
        }
    };
    for network in current {
        for service in network.services() {
            match offer(q, network, service)? {
                Candidate::Offer(offer) if offer.catch.catchable => out.offers.push(*offer),
                Candidate::Offer(offer) if offer.estimated_departure_a >= now => out.too_tight.push(*offer),
                Candidate::Blocked(reason) => out.step_free_blocked = Some(reason),
                Candidate::Offer(_) | Candidate::Skip => {}
            }
        }
    }
    out.offers.sort_by(|x, y| (x.finish, x.estimated_departure_a, &x.key).cmp(&(y.finish, y.estimated_departure_a, &y.key)));
    out.offers.truncate(MAX_OFFERS);
    out.too_tight.sort_by(|x, y| (x.estimated_departure_a, &x.key).cmp(&(y.estimated_departure_a, &y.key)));
    out.too_tight.truncate(MAX_OFFERS);
    if !out.offers.is_empty() {
        out.step_free_blocked = None;
    }
    Ok(out)
}

/// The networks that offer anything now, or why none does.
fn running<'n>(q: &OfferQuery<'n>) -> Result<Vec<&'n Network>, OfferStatus> {
    let current = active_day(q.networks, q.railway, q.clock.now);
    if current.is_empty() {
        return Err(OfferStatus::Unavailable);
    }
    if q.live.is_some_and(LiveDoc::suspended) {
        return Err(OfferStatus::Suspended);
    }
    Ok(current)
}

/// A notice suspends the line or ends this train: it is neither offered nor boarded.
pub(crate) fn ended(live: Option<&LiveDoc>, train_number: &TrainNumber) -> bool {
    live.is_some_and(|l| l.suspended() || l.ends(train_number))
}

/// The one service `key` names, under the same rules as the list of [`offers`].
pub(crate) fn offer_for(q: &OfferQuery<'_>, key: &ServiceKey) -> Result<Candidate, CostError> {
    let current = running(q).unwrap_or_default();
    let found = current.into_iter().find_map(|n| Some((n, n.services().iter().find(|s| &s.direction == q.direction && &n.key(s) == key)?)));
    found.map_or(Ok(Candidate::Skip), |(network, service)| offer(q, network, service))
}

pub(crate) enum Candidate {
    /// Catchable or not: see `catch`.
    Offer(Box<Offer>),
    Blocked(NoCarReason),
    /// It does not run from A to B, has left A, was ended, or has no walk.
    Skip,
}

/// The one live train that matches exactly this service, if any.
fn live_train<'l>(networks: &[Arc<Network>], live: &'l LiveDoc, service: &Service, now: UnixMs) -> Option<&'l LiveTrain> {
    let mut matching = live
        .trains
        .iter()
        .filter(|t| t.train_number == service.train_number && t.direction == service.direction)
        .filter(|t| matches!(match_train(networks, &live.railway, t, now), TrainMatch::One(found) if std::ptr::eq(found.service, service)));
    let train = matching.next()?;
    matching.next().is_none().then_some(train)
}

/// One service's run from A to B, as the timetable and the live data that still counts describe it.
pub(crate) struct Run<'d> {
    network: &'d Network,
    pub service: &'d Service,
    pub a_pos: usize,
    pub b_pos: usize,
    departure_a_s: i32,
    arrival_b_s: i32,
    status: LiveStatus,
    /// `None` once the sighting is too old to count.
    train: Option<&'d LiveTrain>,
}

impl<'d> Run<'d> {
    /// `None` when the service does not stop at `a` and then at `b`: an express that passes B has no stop there.
    pub fn new(
        networks: &[Arc<Network>],
        live: Option<&'d LiveDoc>,
        network: &'d Network,
        service: &'d Service,
        [a, b]: [&StationRef; 2],
        now: UnixMs,
    ) -> Option<Self> {
        let a_pos = service.stop_pos(network.station_index(a)?)?;
        let b_pos = service.stop_pos(network.station_index(b)?)?;
        let departure_a_s = service.stops[a_pos].departure_s?;
        let arrival_b_s = service.stops[b_pos].arrival_s.or(service.stops[b_pos].departure_s)?;
        if a_pos >= b_pos {
            return None;
        }
        let seen = live.and_then(|live| Some((live.upstream, live_train(networks, live, service, now)?)));
        let status = seen.map_or(LiveStatus::TimetableFallback, |(upstream, t)| LiveStatus::of(t, upstream, true, now));
        let train = seen.map(|(_, t)| t).filter(|_| status.is_live());
        Some(Self { network, service, a_pos, b_pos, departure_a_s, arrival_b_s, status, train })
    }

    pub fn sighting(&self) -> Option<Sighting> {
        self.train?.locate(self.service)
    }

    /// Train length, when a source states it. An expired sighting says nothing about it either.
    pub fn cars(&self) -> Option<u8> {
        self.train.and_then(|t| t.cars).or(self.service.cars)
    }

    /// Schedule + delay. The delay is applied once, here, and only to estimates: never to the cutoff.
    fn estimate(&self, seconds: i32) -> UnixMs {
        self.network.unix_ms(seconds) + i64::from(self.train.and_then(|t| t.delay_s).unwrap_or(0)) * 1000
    }

    /// When the train reaches A, or leaves it if the timetable has no arrival there.
    pub fn estimated_arrival_a(&self) -> UnixMs {
        self.estimate(self.service.stops[self.a_pos].arrival_s.unwrap_or(self.departure_a_s))
    }

    pub fn estimated_arrival_b(&self) -> UnixMs {
        self.estimate(self.arrival_b_s)
    }
}

fn offer(q: &OfferQuery<'_>, network: &Network, service: &Service) -> Result<Candidate, CostError> {
    let now = q.clock.now;
    let Some(run) = Run::new(q.networks, q.live, network, service, [q.a.station, q.b.station], now) else { return Ok(Candidate::Skip) };
    let key = network.key(service);
    if &service.direction != q.direction || q.locked_out.contains(&key) || ended(q.live, &service.train_number) {
        return Ok(Candidate::Skip);
    }

    let mut bound = None;
    if let (Some(train), Some(sighting)) = (run.train, run.sighting()) {
        if sighting.has_left(run.a_pos) {
            return Ok(Candidate::Skip);
        }
        bound = observed_bound(service, run.a_pos, train, sighting, now);
    }
    let scheduled = scheduled_departure_ms(network, run.departure_a_s);
    let catch_with = |walk_ms: i64| {
        catch(&CatchInput {
            now,
            profile: q.profile,
            walk_a_hi_ms: walk_hi_ms(q.profile, walk_ms),
            assistance_lead_ms: q.assistance_lead_ms,
            clock_uncertainty_ms: q.clock.uncertainty_ms,
            scheduled_departure_ms: scheduled,
            observed_bound: bound,
            closed: false,
        })
    };

    let car = choose_car(
        &CarQuery {
            profile: q.profile,
            a: q.a.car_side(),
            b: q.b.car_side(),
            active_walk: q.active_walk,
            reversals: service.reversals_between(run.a_pos, run.b_pos),
            known_cars: run.cars(),
            facility: q.facility,
            refused: q.refused,
        },
        |walk_a_ms| catch_with(walk_a_ms).catchable,
    )?;
    match car.advice {
        CarAdvice::None(reason @ (NoCarReason::NoStepFreeEntry | NoCarReason::NoStepFreeExit)) => return Ok(Candidate::Blocked(reason)),
        // Each platform can be reached, but not for one and the same car: two separate walks make no trip (§5.3).
        CarAdvice::None(NoCarReason::NoCoveredCar) => return Ok(Candidate::Skip),
        _ => {}
    }
    let (walk_a, walk_b) = match car.advice.guidance_pick() {
        Some(pick) => (pick.walk_a_ms, pick.walk_b_ms),
        None => {
            let no_route = |reason| if step_free(q.profile) { Candidate::Blocked(reason) } else { Candidate::Skip };
            let walk_b = match q.b.platform_walk() {
                PlatformWalk::Ms(ms) => ms,
                PlatformWalk::NoIndoorMap => 0,
                PlatformWalk::NoRoute => return Ok(no_route(NoCarReason::NoStepFreeExit)),
                PlatformWalk::NotPriced => return Ok(Candidate::Skip),
            };
            let walk_a = match q.a.platform_walk() {
                PlatformWalk::Ms(ms) => ms,
                PlatformWalk::NoRoute => return Ok(no_route(NoCarReason::NoStepFreeEntry)),
                PlatformWalk::NotPriced | PlatformWalk::NoIndoorMap => return Ok(Candidate::Skip),
            };
            (walk_a, walk_b)
        }
    };
    let mut caught = catch_with(walk_a);
    caught.catchable &= car.advice != CarAdvice::None(NoCarReason::NoCatchableCar);
    let estimated_arrival_b = run.estimated_arrival_b();
    Ok(Candidate::Offer(Box::new(Offer {
        key,
        train_type: service.train_type.clone(),
        destination: service.destination.clone(),
        live: run.status,
        delay_s: run.train.and_then(|t| t.delay_s),
        scheduled_departure_a: scheduled,
        estimated_departure_a: run.estimate(run.departure_a_s),
        estimated_arrival_b,
        finish: estimated_arrival_b + ALIGHTING_MS + walk_b,
        catch: caught,
        car,
    })))
}
