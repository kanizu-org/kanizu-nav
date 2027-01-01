//! Which services are offered (SPEC §6.4).

use std::sync::Arc;

use knz_core::{Fence, Profile};
use serde::Serialize;

use crate::calibration::ValidFace;
use crate::car::{choose_car, CarAdvice, CarChoice, CarQuery, CarSide, CostError, FacilityCar, NoCarReason, SideCosts};
use crate::catch::{catch, observed_bound, scheduled_departure_ms, walk_hi_ms, Catch, CatchInput, EngineClock};
use crate::doc::Name;
use crate::ids::{RailDirection, RailwayId, ServiceKey, StationRef, UnixMs};
use crate::live::{match_train, LiveDoc, LiveStatus, LiveTrain, TrainMatch};
use crate::network::{Network, Service};

/// At most this many catchable services are listed.
pub const MAX_OFFERS: usize = 3;
/// Time to leave the train at B, added before the walk to the goal.
pub const ALIGHTING_MS: i64 = 15_000;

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
    /// Walk to (A) or from (B) the platform when there is no car to price, for example without calibration.
    pub platform_walk_ms: Option<i64>,
}

impl StationSide<'_> {
    fn car_side(&self) -> CarSide<'_> {
        CarSide { face: self.face, costs: self.costs, fence: self.fence, outage: self.outage }
    }

    fn platform_walk(&self) -> Option<i64> {
        self.costs.and_then(SideCosts::min_ms).or(self.platform_walk_ms)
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
    /// During the walk: `hud.remaining_s` in place of the planned walk to the door.
    pub remaining_walk_a_ms: Option<i64>,
    pub facility: &'a [FacilityCar],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferStatus {
    Ok,
    /// No network document for the date: platform guidance only.
    Unavailable,
    /// A notice suspends the line: nothing is offered.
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
    /// `estimated_arrival_B + 15 s + walk_B`.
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
    let current: Vec<&Network> = q.networks.iter().map(Arc::as_ref).filter(|n| n.railway() == q.railway && n.is_current(now)).collect();
    if current.is_empty() {
        out.status = OfferStatus::Unavailable;
        return Ok(out);
    }
    if q.live.is_some_and(LiveDoc::suspended) {
        out.status = OfferStatus::Suspended;
        return Ok(out);
    }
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

enum Candidate {
    Offer(Box<Offer>),
    Blocked(NoCarReason),
    Skip,
}

/// The one live train that matches exactly this service, if any.
fn live_train<'l>(q: &OfferQuery<'_>, live: &'l LiveDoc, service: &Service) -> Option<&'l LiveTrain> {
    let mut matching = live
        .trains
        .iter()
        .filter(|t| t.train_number == service.train_number && t.direction == service.direction)
        .filter(|t| matches!(match_train(q.networks, &live.railway, t, q.clock.now), TrainMatch::One(found) if std::ptr::eq(found.service, service)));
    let train = matching.next()?;
    matching.next().is_none().then_some(train)
}

fn offer(q: &OfferQuery<'_>, network: &Network, service: &Service) -> Result<Candidate, CostError> {
    let now = q.clock.now;
    let positions = (|| {
        let a = service.stop_pos(network.station_index(q.a.station)?)?;
        let b = service.stop_pos(network.station_index(q.b.station)?)?;
        let departure_s = service.stops[a].departure_s?;
        let arrival_b_s = service.stops[b].arrival_s.or(service.stops[b].departure_s)?;
        (a < b).then_some((a, b, departure_s, arrival_b_s))
    })();
    // An express that passes B has no stop there, and is never offered.
    let Some((a_pos, b_pos, departure_s, arrival_b_s)) = positions else { return Ok(Candidate::Skip) };
    let key = network.key(service);
    if &service.direction != q.direction || q.locked_out.contains(&key) || q.live.is_some_and(|l| l.ends(&service.train_number)) {
        return Ok(Candidate::Skip);
    }

    let train = q.live.and_then(|live| Some((live.upstream, live_train(q, live, service)?)));
    let status = train.map_or(LiveStatus::TimetableFallback, |(upstream, t)| LiveStatus::of(t, upstream, true, now));
    let mut bound = None;
    let mut delay_s = None;
    if let (true, Some((_, t))) = (status.is_live(), train) {
        if let Some(sighting) = t.locate(service) {
            if sighting.has_left(a_pos) {
                return Ok(Candidate::Skip);
            }
            bound = observed_bound(service, a_pos, t, sighting, now);
        }
        delay_s = t.delay_s;
    }
    // The delay is applied once, here, and only to estimates: never to the cutoff.
    let delay_ms = i64::from(delay_s.unwrap_or(0)) * 1000;
    let scheduled = scheduled_departure_ms(network, departure_s);
    let catch_with = |walk_ms: i64| {
        catch(&CatchInput {
            now,
            profile: q.profile,
            walk_a_hi_ms: walk_hi_ms(q.profile, q.remaining_walk_a_ms.unwrap_or(walk_ms)),
            assistance_lead_ms: q.assistance_lead_ms,
            clock_uncertainty_ms: q.clock.uncertainty_ms,
            scheduled_departure_ms: scheduled,
            observed_bound: bound,
            closed: false,
        })
    };

    let known_cars = train.and_then(|(_, t)| t.cars).or(service.cars);
    let car = choose_car(
        &CarQuery {
            profile: q.profile,
            a: q.a.car_side(),
            b: q.b.car_side(),
            reversals: service.reversals_between(a_pos, b_pos),
            known_cars,
            facility: q.facility,
            refused: &[],
        },
        |walk_a_ms| catch_with(walk_a_ms).catchable,
    )?;
    let (walk_a, walk_b, force_tight) = match (&car.advice, car.advice.guidance_pick()) {
        (_, Some(pick)) => (Some(pick.walk_a_ms), Some(pick.walk_b_ms), false),
        (CarAdvice::None(reason @ (NoCarReason::NoStepFreeEntry | NoCarReason::NoStepFreeExit)), _) => return Ok(Candidate::Blocked(*reason)),
        (CarAdvice::None(reason), _) => (q.a.platform_walk(), q.b.platform_walk(), *reason == NoCarReason::NoCatchableCar),
        _ => (None, None, false),
    };
    let Some(walk_a) = walk_a else { return Ok(Candidate::Skip) };
    let mut caught = catch_with(walk_a);
    caught.catchable &= !force_tight;
    let estimated_arrival_b = network.unix_ms(arrival_b_s) + delay_ms;
    Ok(Candidate::Offer(Box::new(Offer {
        key,
        train_type: service.train_type.clone(),
        destination: service.destination.clone(),
        live: status,
        delay_s,
        scheduled_departure_a: scheduled,
        estimated_departure_a: network.unix_ms(departure_s) + delay_ms,
        estimated_arrival_b,
        finish: estimated_arrival_b + ALIGHTING_MS + walk_b.unwrap_or(0),
        catch: caught,
        car,
    })))
}
