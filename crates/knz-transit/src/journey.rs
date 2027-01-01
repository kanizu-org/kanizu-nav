//! One journey: walk to a train at A, ride, walk to the goal at B (SPEC §8).
//!
//! [`Journey::on`] is a pure function of state, event and time. It reads no
//! clock, does no I/O and owns no `Trip`: each station's session keeps its
//! own walking guidance, and the journey sends it commands. A host runs the
//! commands in order and hands every reply back as [`Event::Reply`].
//!
//! Only the traveller moves themselves on or off a train. Time, live data and
//! outages change prompts, plans and the map, never that.

use std::sync::Arc;

use knz_core::routing::overlay::STALE_AFTER_MS;
use knz_core::routing::{CostTable, RouteSummary, WalkCost, DEFAULT_ASSISTED_WIDTH_M};
use knz_core::{Fence, Profile};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::calibration::{Strength, ValidFace};
use crate::car::{k_at_b, same_formation, step_free, strip_ms, ActiveWalk, CarAdvice, CarLabel, CarPick, NoCarReason, Side, SideCosts};
use crate::catch::EngineClock;
use crate::doc::Name;
use crate::ids::{FormationId, RailDirection, RailwayId, ServiceKey, StationRef, UnixMs};
use crate::live::{LiveDoc, Sighting};
use crate::network::Network;
use crate::offers::{ended, offer_for, offers, Candidate, Offer, OfferQuery, OfferStatus, Offers, PlatformWalk, Run, StationSide};

mod text;
use text::Seen;

/// The boarding prompt opens this long before the train is expected at A.
pub const BOARDING_PROMPT_MS: i64 = 30_000;
/// The alert, and the map of B, come this long before the train is expected at B.
pub const ALERT_MS: i64 = 90_000;
/// An unanswered prompt repeats once after this long.
pub const PROMPT_REPEAT_MS: i64 = 60_000;
/// A's walks are priced again at most this often while the traveller moves.
pub const COSTS_REFRESH_MS: i64 = 5_000;
/// A saved journey can be restored for 3 hours.
pub const RESTORE_MAX_MS: i64 = 10_800_000;
/// Height of the visible ground while following a train.
const RIDE_SPAN_M: u32 = 1_200;
/// No stride is a thousandth or ten times of what was assumed.
const STRIDE_MILLI: std::ops::RangeInclusive<i64> = 1..=10_000;
/// A snapshot may be stamped this far ahead: the clock was corrected since.
const SNAPSHOT_SKEW_MS: i64 = crate::catch::UNSAMPLED_UNCERTAINTY_MS;

/// The corrected clock of one call (§6.2).
pub type Time = EngineClock;
/// An offer is the service it is for.
pub type OfferId = ServiceKey;

/// A place the traveller or the plan names, in one station's package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    NodeId(u32),
    PoiId(String),
}

impl Place {
    /// The `location` object session methods take.
    fn location(&self) -> Value {
        match self {
            Self::NodeId(id) => json!({ "node_id": id }),
            Self::PoiId(id) => json!({ "poi_id": id }),
        }
    }
}

/// What the traveller asked for. Saved with the journey.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JourneyPlan {
    pub profile: Profile,
    /// Set by the traveller, 0 by default (§6.1).
    pub assistance_lead_ms: i64,
    pub railway: RailwayId,
    pub direction: RailDirection,
    /// Boarding and alighting stations in the network document.
    pub a: StationRef,
    pub b: StationRef,
    /// The destination, in B's package.
    pub goal: Place,
}

/// What the host opened for one station.
#[derive(Debug, Clone, Default)]
pub struct StationData {
    /// The face for the plan's direction (`Calibration::face_for`), if there is exactly one.
    pub face: Option<ValidFace>,
    /// Package node of the platform, used when no face names access points.
    pub platform: Option<u32>,
    /// B's package could not be loaded: the ride is still offered (§8.3).
    pub no_indoor_map: bool,
}

/// The car the traveller is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardedCar {
    pub formation_id: FormationId,
    /// Position from the front at A, and at B, where the train may run the other way round.
    pub k: u8,
    pub k_b: u8,
    pub label: CarLabel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelpReason {
    NoStepFreeEntry,
    NoStepFreeExit,
    /// The station has no route at all between the platform and the traveller's place.
    NoRoute,
    WrongTrain,
    GotOffEarly,
    StillOnTrain,
    /// A session refused the same work twice.
    Fault,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Phase {
    Planning,
    WalkToTrain {
        offer: OfferId,
    },
    /// At the waiting point.
    OnPlatform {
        offer: OfferId,
    },
    ConfirmBoarding {
        offer: OfferId,
    },
    /// Entered only by [`Event::ImOn`].
    Riding {
        service: ServiceKey,
        car: Option<BoardedCar>,
    },
    ConfirmAlighting {
        service: ServiceKey,
    },
    WalkToGoal,
    Done,
    NeedsHelp {
        reason: HelpReason,
    },
}

impl Phase {
    fn before_riding(&self) -> bool {
        matches!(self, Self::Planning | Self::WalkToTrain { .. } | Self::OnPlatform { .. } | Self::ConfirmBoarding { .. })
    }

    pub fn ended(&self) -> bool {
        matches!(self, Self::Done | Self::NeedsHelp { .. })
    }

    /// The service followed or ridden.
    pub fn service(&self) -> Option<&ServiceKey> {
        match self {
            Self::WalkToTrain { offer } | Self::OnPlatform { offer } | Self::ConfirmBoarding { offer } => Some(offer),
            Self::Riding { service, .. } | Self::ConfirmAlighting { service } => Some(service),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    SessionA,
    SessionB,
    /// `mount`, `unmount`, `fly_to`, `follow_train`.
    Map,
    /// `notify`, `prompt`.
    Host,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Command {
    pub id: u64,
    pub revision: u64,
    pub target: Target,
    pub method: String,
    pub payload: Value,
}

/// The error object a session call returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkState {
    Walking,
    Arrived,
    /// The session withdrew its route: nothing it may follow is left.
    Blocked,
}

/// The car the traveller says they boarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boarded {
    /// The one guidance led to.
    AsAdvised,
    /// Another one, by its printed number.
    Number(u8),
    Unknown,
}

/// The traveller's own word for where they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Whereabouts {
    At { side: Side, place: Place },
    OnTrain,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Time passed.
    Tick,
    /// The provider's networks of the active service dates, and its live data.
    Transit {
        networks: Vec<Arc<Network>>,
        live: Option<Arc<LiveDoc>>,
    },
    /// A session's fence and the two times of its `overlay.status`, after
    /// every poll of the overlay, also one that changed nothing. Once it is
    /// too old, nothing says any more that a lift works.
    Overlay {
        side: Side,
        fence: Fence,
        lift_out: bool,
        generated_at_unix_ms: Option<UnixMs>,
        valid_until_unix_ms: Option<UnixMs>,
    },
    /// Progress of a session's trip: see [`Event::walk`].
    Walk {
        side: Side,
        node_id: Option<u32>,
        remaining_ms: i64,
        state: WalkState,
    },
    Reply {
        id: u64,
        revision: u64,
        reply: Result<Value, ReplyError>,
    },
    /// The traveller tapped a service.
    Choose(OfferId),
    /// "I'm on".
    ImOn(Boarded),
    /// "Not on after all".
    NotOnAfterAll,
    /// "I missed it".
    MissedIt,
    /// "Wrong train", with the station to plan from, if the traveller says it.
    WrongTrain {
        station: Option<StationRef>,
    },
    /// "Got off early".
    GotOffEarly {
        station: Option<StationRef>,
    },
    /// "I'm off".
    ImOff,
    /// "Still on the train".
    StillOnTrain,
    /// The answer to a `confirm_location` prompt.
    Located(Whereabouts),
}

impl Event {
    /// Reads a session reply that carries `nav`: a `nav.*` or `position.*`
    /// reply while a trip is active. `None` for any other reply.
    pub fn walk(side: Side, reply: &Value) -> Option<Self> {
        let nav = reply.get("nav")?;
        let state = match nav["phase"]["kind"].as_str()? {
            "arrived" => WalkState::Arrived,
            "blocked" => WalkState::Blocked,
            "ended" => return None,
            _ => WalkState::Walking,
        };
        let node_id = reply["estimate"]["node_id"].as_u64().and_then(|n| u32::try_from(n).ok());
        Some(Self::Walk { side, node_id, remaining_ms: (nav["hud"]["remaining_s"].as_f64()? * 1000.0).round() as i64, state })
    }
}

/// A journey as saved on the device. It holds no position of the traveller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JourneySnapshot {
    pub saved_at_unix_ms: UnixMs,
    pub revision: u64,
    pub plan: JourneyPlan,
    /// Names the service followed or ridden.
    pub phase: Phase,
    pub car: Option<BoardedCar>,
    pub stride_milli: Option<i64>,
    pub locked_out: Vec<ServiceKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreError {
    /// Saved more than 3 hours ago, or in the future.
    Expired,
}

/// Walks one `route.costs` reply priced.
#[derive(Debug, Clone)]
struct Priced {
    fence: Fence,
    /// Milliseconds per node asked for.
    rows: Vec<(u32, Option<i64>)>,
    doors: Option<SideCosts>,
    /// Where the traveller was when A was priced.
    from: Option<Place>,
}

impl Priced {
    fn shortest(&self) -> Option<(u32, i64)> {
        self.rows.iter().filter_map(|&(node, ms)| Some((node, ms?))).min_by_key(|&(_, ms)| ms)
    }
}

#[derive(Debug, Clone, Default)]
struct Station {
    data: StationData,
    fence: Option<Fence>,
    lift_out: bool,
    /// The session or the host has said something about the lifts.
    lifts_heard: bool,
    /// The lift data counts until here. `None`: it does not count.
    lifts_until: Option<UnixMs>,
    priced: Option<Priced>,
    /// The request on its way: where from, and when.
    asked: Option<Option<Place>>,
    asked_at: Option<UnixMs>,
}

impl Station {
    fn new(data: StationData) -> Self {
        Self { data, ..Self::default() }
    }

    /// The nodes its walks are priced to or from.
    fn nodes(&self) -> Vec<u32> {
        match &self.data.face {
            Some(face) if !face.face().access.is_empty() => face.face().access.iter().map(|a| a.node_id).collect(),
            _ => self.data.platform.into_iter().collect(),
        }
    }

    fn lifts_confirmed(&self, now: UnixMs) -> bool {
        self.lifts_until.is_some_and(|until| now <= until)
    }

    /// A session reply that says whether the overlay behind it was stale.
    /// Before the first [`Event::Overlay`] says how old it is, fresh data
    /// counts for the longest it can.
    fn hear_lifts(&mut self, stale: bool, now: UnixMs) {
        if stale {
            self.lifts_until = None;
        } else if !self.lifts_heard {
            self.lifts_until = Some(now + STALE_AFTER_MS);
        }
        self.lifts_heard = true;
    }

    /// False once `node` is priced and has no way.
    fn open(&self, node: u32) -> bool {
        self.priced.as_ref().is_none_or(|p| p.rows.iter().any(|&(n, ms)| n == node && ms.is_some()))
    }

    /// At B: the access node for the door of `car`, and the walk from there.
    /// The cheapest that covers the door, or the nearest while nothing is priced.
    fn door(&self, car: &BoardedCar) -> Option<(u32, Option<i64>)> {
        let face = self.data.face.as_ref()?;
        let s = face.formation(&car.formation_id)?.car_s_mm(car.k_b)?;
        let costs = self.priced.as_ref().and_then(|p| p.doors.as_ref());
        let access = face.face().access.iter().enumerate().filter(|(_, a)| a.covers(s));
        let walks = access.map(|(i, a)| {
            let strip = strip_ms(s - i64::from(a.s_mm));
            (costs.and_then(|c| c.access_ms()[i]).map(|ms| ms + strip), strip, a.node_id)
        });
        walks.min_by_key(|&(ms, strip, _)| (ms.unwrap_or(i64::MAX), strip)).map(|(ms, _, node)| (node, ms))
    }
}

/// What the guidance at A leads to.
#[derive(Debug, Clone)]
struct Lead {
    offer: OfferId,
    node: u32,
    /// `None` without car advice: platform guidance only.
    pick: Option<CarPick>,
    advice: CarAdvice,
}

impl Lead {
    fn label(&self) -> Option<CarLabel> {
        self.pick.as_ref().map(|p| p.label)
    }

    fn same_door(&self, other: &Self) -> bool {
        let door = |l: &Self| (l.node, l.label(), l.pick.as_ref().map(|p| p.wait_offset_mm));
        door(self) == door(other)
    }
}

/// A plan whose routes are being confirmed without guidance (§5.4, §8.2).
/// The guided plan repeats its request, wherever the traveller is by then.
#[derive(Debug, Clone)]
struct Confirming {
    from: Place,
    /// The door at A, or `None` for the walk to the goal at B.
    lead: Option<Lead>,
    replies_due: u8,
}

/// The station the map should show.
#[derive(Debug, Clone, Copy)]
struct Shown {
    side: Side,
    node: Option<u32>,
    mounted: bool,
    /// One failed mount was tried again. The next one goes on without the map.
    failed: bool,
}

#[derive(Debug, Clone)]
struct Prompt {
    payload: Value,
    asked_at: UnixMs,
    repeated: bool,
}

/// What a reply answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Costs(Side),
    /// `route.plan` without guidance.
    Confirm(Side),
    /// `route.plan` with guidance, then `nav.start`.
    Guide,
    Start,
    Pin,
    Stride,
    Mount,
    /// The rest of the map, a prompt or a clean-up call: its failure does not stop the journey.
    Aside,
}

impl Pending {
    /// Whether `reply` is an answer to the command at all. Nothing is taken
    /// for granted: a field that is missing counts against the reply.
    fn is_answered_by(self, reply: &Value) -> bool {
        match self {
            Self::Confirm(_) => is_route_reply(reply),
            Self::Guide => is_route_reply(reply) && (reply["outcome"] != "route" || reply["guidance"].is_object()),
            // It names an outcome only when it had to plan again, and has no trip when that failed.
            Self::Start => match reply.get("outcome") {
                None => reply["nav"].is_object(),
                Some(outcome) => outcome == "route" && reply["nav"].is_object() || is_refusal(outcome),
            },
            Self::Pin => reply["estimate"].is_object(),
            Self::Stride => reply["stride_milli"].as_i64().is_some_and(|s| STRIDE_MILLI.contains(&s)) && reply["samples"].is_u64(),
            // The token of the mount: the browser's map returns the number alone.
            Self::Mount => reply.is_u64() || reply["generation"].is_u64(),
            // `take_costs` checks the table as it reads it.
            Self::Costs(_) | Self::Aside => true,
        }
    }
}

fn is_refusal(outcome: &Value) -> bool {
    outcome == "step_free_blocked_by_outage" || outcome == "no_route"
}

fn is_route_reply(reply: &Value) -> bool {
    let fenced = Fence::deserialize(&reply["fence"]).is_ok() && reply["stale_overlay_warning"].is_boolean();
    fenced && (is_refusal(&reply["outcome"]) || (reply["outcome"] == "route" && walked(reply).is_some()))
}

/// The length of a walk in a session's reply. None takes longer than a day.
fn walked(reply: &Value) -> Option<RouteSummary> {
    let (duration_s, distance_m) = (reply["duration_s"].as_f64()?, reply["distance_m"].as_f64()?);
    ((0.0..=86_400.0).contains(&duration_s) && distance_m >= 0.0).then_some(RouteSummary { distance_m, duration_s })
}

#[derive(Debug, Clone)]
pub struct Journey {
    plan: JourneyPlan,
    phase: Phase,
    /// Moves on with every new plan, and with every phase but the arrival at B.
    /// Replies to older commands are dropped.
    revision: u64,
    next_id: u64,
    pending: Vec<(u64, Pending)>,
    out: Vec<Command>,

    networks: Option<Vec<Arc<Network>>>,
    live: Option<Arc<LiveDoc>>,
    a: Station,
    b: Station,

    /// Where the traveller is: at A before the ride, at B after it. `None` until they say so.
    place: Option<Place>,
    /// Restored, or off the train at an unknown door: nothing goes on until [`Event::Located`].
    lost: bool,
    locked_out: Vec<ServiceKey>,
    /// Cars a full route refused under the present fences.
    refused: Vec<(FormationId, u8)>,
    chosen: Option<OfferId>,
    confirming: Option<Confirming>,
    lead: Option<Lead>,
    /// A session at A has a trip to end.
    trip_at_a: bool,
    /// What remains of the walk to the lead's node, once the session says.
    remaining_ms: Option<i64>,
    at_door: bool,
    /// The guidance under way is no longer good, also when the plan stays the same.
    replan: bool,
    /// One error was answered with a new plan. The next one needs help.
    faulted: bool,

    car: Option<BoardedCar>,
    stride_milli: Option<i64>,
    stride_seeded: bool,
    alerted: bool,
    /// `None` on the way, and after the map of a station failed.
    shown: Option<Shown>,
    /// The stations last reported as having unconfirmed lifts.
    unconfirmed: Vec<Side>,
    prompt: Option<Prompt>,
}

impl Journey {
    /// A new journey from `from`, a place in A's package. A is open and mounted in the map.
    pub fn new(plan: JourneyPlan, from: Place, a: StationData, b: StationData) -> Self {
        Self {
            plan,
            phase: Phase::Planning,
            revision: 1,
            next_id: 1,
            pending: Vec::new(),
            out: Vec::new(),
            networks: None,
            live: None,
            a: Station::new(a),
            b: Station::new(b),
            place: Some(from),
            lost: false,
            locked_out: Vec::new(),
            refused: Vec::new(),
            chosen: None,
            confirming: None,
            lead: None,
            trip_at_a: false,
            remaining_ms: None,
            at_door: false,
            replan: false,
            faulted: false,
            car: None,
            stride_milli: None,
            stride_seeded: false,
            alerted: false,
            shown: Some(Shown { side: Side::A, node: None, mounted: true, failed: false }),
            unconfirmed: Vec::new(),
            prompt: None,
        }
    }

    pub fn snapshot(&self, now: Time) -> JourneySnapshot {
        JourneySnapshot {
            saved_at_unix_ms: now.now,
            revision: self.revision,
            plan: self.plan.clone(),
            phase: self.phase.clone(),
            car: self.car.clone(),
            stride_milli: self.stride_milli,
            locked_out: self.locked_out.clone(),
        }
    }

    /// Goes on with a saved journey, in two sessions opened again. Nothing is
    /// skipped: a walk to the train goes back to planning, a ride to the ride
    /// itself, and both wait until the traveller confirms where they are.
    pub fn restore(saved: JourneySnapshot, a: StationData, b: StationData, now: Time) -> Result<Self, RestoreError> {
        if !(-SNAPSHOT_SKEW_MS..=RESTORE_MAX_MS).contains(&now.now.saturating_sub(saved.saved_at_unix_ms)) {
            return Err(RestoreError::Expired);
        }
        let phase = match saved.phase {
            phase if phase.before_riding() => Phase::Planning,
            Phase::ConfirmAlighting { service } => Phase::Riding { service, car: saved.car.clone() },
            phase => phase,
        };
        Ok(Self {
            lost: !phase.ended(),
            phase,
            // Replies to the commands of the earlier life are dropped.
            revision: saved.revision + 1,
            place: None,
            locked_out: saved.locked_out,
            car: saved.car,
            stride_milli: saved.stride_milli,
            shown: None,
            ..Self::new(saved.plan, Place::NodeId(0), a, b)
        })
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn plan(&self) -> &JourneyPlan {
        &self.plan
    }

    /// Services the traveller missed: out for the rest of this journey.
    pub fn locked_out(&self) -> &[ServiceKey] {
        &self.locked_out
    }

    /// The car the guidance at A leads to.
    pub fn advice(&self) -> Option<&CarAdvice> {
        self.lead.as_ref().map(|l| &l.advice)
    }

    /// The prompt that waits for an answer, as last sent to the host.
    pub fn open_prompt(&self) -> Option<&Value> {
        self.prompt.as_ref().map(|p| &p.payload)
    }

    /// The train list as of `now`. `None` until both stations are priced and a network was given.
    pub fn offers(&self, now: Time) -> Option<Offers> {
        // A table is dropped together with its fence, so none is ever stale here.
        self.query(now, |q| offers(q).ok())?
    }

    /// Stations on the rest of the way whose lift data is too old to trust
    /// (§5.6). Empty for a profile that does not depend on lifts.
    pub fn unconfirmed_lifts(&self, now: UnixMs) -> Vec<Side> {
        if !step_free(self.plan.profile) || self.phase.ended() {
            return Vec::new();
        }
        let ahead = [(Side::A, &self.a, self.phase.before_riding()), (Side::B, &self.b, !self.b.data.no_indoor_map)];
        ahead.into_iter().filter(|(_, station, ahead)| *ahead && station.lifts_heard && !station.lifts_confirmed(now)).map(|(side, ..)| side).collect()
    }

    /// Takes one event and returns the commands it causes, to run in order.
    pub fn on(&mut self, event: Event, now: Time) -> Vec<Command> {
        if !self.phase.ended() {
            self.apply(event, now);
            // One event can carry the journey through several phases, each at most once.
            loop {
                let phase = self.phase.clone();
                self.step(now);
                if self.phase == phase || self.phase.ended() {
                    break;
                }
            }
            self.report_lifts(now.now);
            self.mount_shown();
            self.ask_for_costs(now.now);
        }
        self.repeat_prompt(now.now);
        std::mem::take(&mut self.out)
    }

    // ---- events ----

    fn apply(&mut self, event: Event, clock: Time) {
        let now = clock.now;
        match event {
            Event::Tick => {}
            Event::Transit { networks, live } => (self.networks, self.live) = (Some(networks), live),
            Event::Overlay { side, fence, lift_out, generated_at_unix_ms, valid_until_unix_ms } => {
                let station = self.station_mut(side);
                if station.fence.is_some_and(|known| fence < known) {
                    return;
                }
                (station.lift_out, station.lifts_heard) = (lift_out, true);
                // As `OverlayStatus`: both times are needed.
                station.lifts_until = generated_at_unix_ms.zip(valid_until_unix_ms).map(|(generated, until)| until.min(generated + STALE_AFTER_MS));
                if station.fence.replace(fence) != Some(fence) {
                    self.refused.clear();
                    if self.confirming.is_some() {
                        // Its routes were found before this change.
                        self.supersede();
                        self.replan |= matches!(self.phase, Phase::WalkToGoal);
                    }
                    self.unprice(side);
                }
            }
            Event::Walk { side, node_id, remaining_ms, state } => self.walked(side, node_id, remaining_ms, state, now),
            Event::Reply { id, revision, reply } => self.replied(id, revision, reply, clock),
            Event::Choose(offer) => {
                if self.phase.before_riding() && !self.locked_out.contains(&offer) {
                    self.confirming = None;
                    self.chosen = Some(offer);
                }
            }
            Event::ImOn(boarded) => {
                if let Phase::ConfirmBoarding { offer } = self.phase.clone() {
                    self.board(offer, boarded, now);
                }
            }
            Event::NotOnAfterAll => self.not_on_after_all(now),
            Event::MissedIt => {
                let missed = self.phase.service().or(self.chosen.as_ref()).cloned();
                if let (true, Some(missed)) = (self.phase.before_riding(), missed) {
                    self.locked_out.push(missed);
                    (self.chosen, self.lead) = (None, None);
                    // The next train is judged from where the traveller is now.
                    if self.a.priced.as_ref().is_some_and(|p| p.from != self.place) {
                        self.unprice(Side::A);
                    }
                    self.enter(Phase::Planning);
                }
            }
            Event::WrongTrain { station } => {
                if self.on_train() {
                    self.new_plan(HelpReason::WrongTrain, station, now);
                }
            }
            Event::GotOffEarly { station } => {
                if self.on_train() {
                    self.new_plan(HelpReason::GotOffEarly, station, now);
                }
            }
            Event::ImOff => {
                if matches!(self.phase, Phase::ConfirmAlighting { .. }) {
                    self.alight(now);
                }
            }
            Event::StillOnTrain => {
                if matches!(self.phase, Phase::ConfirmAlighting { .. }) {
                    self.new_plan(HelpReason::StillOnTrain, None, now);
                }
            }
            Event::Located(whereabouts) => self.located(whereabouts, now),
        }
    }

    fn walked(&mut self, side: Side, node_id: Option<u32>, remaining_ms: i64, state: WalkState, now: UnixMs) {
        // Until new guidance has started, a fix still belongs to the old trip.
        if self.lost || self.pending.iter().any(|(_, p)| matches!(p, Pending::Guide | Pending::Start)) {
            return;
        }
        match (side, &self.phase) {
            (Side::A, Phase::WalkToTrain { .. } | Phase::OnPlatform { .. } | Phase::ConfirmBoarding { .. }) => {
                let Some(lead) = &self.lead else { return };
                let node = if state == WalkState::Arrived { Some(lead.node) } else { node_id };
                self.place = node.map(Place::NodeId).or(self.place.take());
                self.at_door |= state == WalkState::Arrived;
                self.remaining_ms = Some(if self.at_door { 0 } else { remaining_ms.max(0) });
                if state == WalkState::Blocked && !self.replan {
                    // Another door may still be open: price again from here.
                    self.unprice(Side::A);
                    self.replan = true;
                }
            }
            (Side::B, Phase::WalkToGoal) => {
                self.place = node_id.map(Place::NodeId).or(self.place.take());
                match state {
                    WalkState::Walking => {}
                    WalkState::Arrived => self.enter(Phase::Done),
                    WalkState::Blocked => self.help(self.no_exit(), Side::B, now),
                }
            }
            _ => {}
        }
    }

    fn replied(&mut self, id: u64, revision: u64, reply: Result<Value, ReplyError>, clock: Time) {
        let now = clock.now;
        if revision != self.revision {
            return;
        }
        let Some(at) = self.pending.iter().position(|&(pending, _)| pending == id) else { return };
        let (_, pending) = self.pending.swap_remove(at);
        // A reply that is not an answer to the command is as good as an error.
        let reply = match reply.ok().filter(|reply| pending.is_answered_by(reply)) {
            Some(reply) => reply,
            None if matches!(pending, Pending::Aside | Pending::Stride) => return,
            None if pending == Pending::Mount => return self.mount_failed(),
            None => {
                self.fault(now);
                if let (Pending::Pin, false, Some(place)) = (pending, self.phase.ended(), self.place.clone()) {
                    self.pin(if self.phase.before_riding() { Side::A } else { Side::B }, &place, now);
                }
                return;
            }
        };
        if let Pending::Confirm(side) = pending {
            self.station_mut(side).hear_lifts(reply["stale_overlay_warning"] != false, now);
        }
        // `nav.start` names an outcome only when it had to plan again.
        let refused = reply["outcome"].as_str().is_some_and(|outcome| outcome != "route");
        match pending {
            Pending::Costs(side) => {
                if !self.take_costs(side, &reply, now) {
                    self.fault(now);
                }
            }
            Pending::Confirm(_) | Pending::Guide | Pending::Start if refused => self.route_refused(pending, now),
            Pending::Confirm(_) => {
                let Some(confirming) = &mut self.confirming else { return };
                confirming.replies_due -= 1;
                if let Some(Confirming { from, lead, .. }) = self.confirming.take_if(|c| c.replies_due == 0) {
                    match lead {
                        Some(lead) => self.follow_new_lead(&from, lead, clock),
                        None => self.guide(Side::B, &from, &self.plan.goal.clone(), now),
                    }
                }
            }
            Pending::Mount => {
                if let Some(shown) = &mut self.shown {
                    shown.mounted = true;
                }
            }
            Pending::Start => self.faulted = false,
            Pending::Stride => self.stride_milli = reply["stride_milli"].as_i64(),
            Pending::Guide | Pending::Pin | Pending::Aside => {}
        }
    }

    /// False when the reply is not the table that was asked for.
    fn take_costs(&mut self, side: Side, reply: &Value, now: UnixMs) -> bool {
        let station = self.station_mut(side);
        let Some(from) = station.asked.take() else { return false };
        let Some(stale) = reply["stale_overlay"].as_bool() else { return false };
        let Ok(fence) = Fence::deserialize(&reply["fence"]) else { return false };
        if station.fence.is_some_and(|known| fence < known) {
            return false;
        }
        let Some(replied) = reply["rows"].as_array() else { return false };
        let cost = |node: u32| {
            // `null` means no route. Left out it is no answer.
            let cost = replied.iter().find(|r| r["node_id"] == node)?.get("cost")?;
            if cost.is_null() {
                return Some(None);
            }
            walked(cost).map(Some)
        };
        let nodes = station.nodes();
        let Some(costs) = nodes.iter().map(|&node| cost(node)).collect::<Option<Vec<_>>>() else { return false };
        let doors = station.data.face.as_ref().filter(|face| face.access_nodes().len() == nodes.len()).and_then(|face| {
            let rows = face.access_nodes().iter().zip(&costs).map(|(&node, &cost)| WalkCost { node, cost }).collect();
            SideCosts::new(face, &CostTable { fence, rows, stale_overlay: false }, fence).ok()
        });
        let rows = nodes.into_iter().zip(costs).map(|(node, cost)| (node, cost.map(|c| (c.duration_s * 1000.0).round() as i64))).collect();
        let moved = station.fence.replace(fence).is_some_and(|known| known != fence);
        station.hear_lifts(stale, now);
        station.priced = Some(Priced { fence, rows, doors, from });
        if moved {
            self.refused.clear();
        }
        true
    }

    /// A plan was refused although its walk was priced.
    fn route_refused(&mut self, pending: Pending, now: UnixMs) {
        if matches!(self.phase, Phase::WalkToGoal) {
            return self.help(self.no_exit(), Side::B, now);
        }
        match self.confirming.take().and_then(|c| c.lead?.pick) {
            Some(pick) if matches!(pending, Pending::Confirm(_)) => {
                // Drop that car and choose again (§5.4).
                self.refused.push((pick.formation_id, pick.k));
                self.supersede();
            }
            _ => self.fault(now),
        }
    }

    /// Plans once more from fresh costs, then gives up.
    fn fault(&mut self, now: UnixMs) {
        if self.faulted {
            let side = if self.phase.before_riding() { Side::A } else { Side::B };
            return self.help(HelpReason::Fault, side, now);
        }
        self.faulted = true;
        if !self.on_train() {
            // On the train only costs are replaced, and the stride read at A is still wanted.
            self.supersede();
        }
        self.unprice(Side::A);
        self.unprice(Side::B);
        self.replan = true;
    }

    fn located(&mut self, whereabouts: Whereabouts, now: UnixMs) {
        let riding = matches!(self.phase, Phase::Riding { .. });
        match whereabouts {
            Whereabouts::At { side: Side::A, place } if matches!(self.phase, Phase::Planning) || (self.lost && riding) => {
                self.lost = false;
                self.car = None;
                self.place = Some(place);
                self.unprice(Side::A);
                self.enter(Phase::Planning);
                self.show(Side::A, None);
            }
            Whereabouts::At { side: Side::B, place } if self.lost && (riding || matches!(self.phase, Phase::WalkToGoal)) => {
                self.lost = false;
                if riding {
                    self.enter(Phase::WalkToGoal);
                }
                self.prompt = None;
                if self.b.data.no_indoor_map {
                    return self.end_without_map();
                }
                self.show(Side::B, None);
                self.start_at_b(place, now);
            }
            Whereabouts::OnTrain if self.lost && riding => {
                self.lost = false;
                self.prompt = None;
                self.follow_train();
            }
            _ => {}
        }
    }

    // ---- the traveller's steps ----

    fn board(&mut self, service: ServiceKey, boarded: Boarded, now: UnixMs) {
        let car = self.boarded_car(&service, boarded, now);
        self.car.clone_from(&car);
        self.alerted = false;
        self.enter(Phase::Riding { service, car });
        // The stride is read first: the reset clears it (§8.4).
        self.send(Target::SessionA, "position.calibration", json!({}), Pending::Stride);
        if std::mem::take(&mut self.trip_at_a) {
            self.send(Target::SessionA, "nav.end", json!({ "now_ms": now }), Pending::Aside);
        }
        self.send(Target::SessionA, "position.reset", json!({}), Pending::Aside);
        self.shown = None;
        self.send(Target::Map, "unmount", json!({ "station": Side::A }), Pending::Aside);
        self.follow_train();
    }

    /// Possible until B is mounted, while A's session still exists.
    fn not_on_after_all(&mut self, now: UnixMs) {
        let Phase::Riding { service, .. } = self.phase.clone() else { return };
        // Once B's mount is on its way, A's session may be gone.
        if self.shown.is_some() || self.lost {
            return;
        }
        self.car = None;
        let Some(lead) = &self.lead else {
            // Restored during the ride: the door at A is not known any more.
            self.place = None;
            self.lost = true;
            return self.enter(Phase::Planning);
        };
        let node = lead.node;
        self.enter(Phase::OnPlatform { offer: service });
        self.place = Some(Place::NodeId(node));
        (self.at_door, self.remaining_ms) = (true, Some(0));
        self.seed_stride(Target::SessionA);
        self.pin(Side::A, &Place::NodeId(node), now);
        self.show(Side::A, None);
    }

    fn alight(&mut self, now: UnixMs) {
        self.enter(Phase::WalkToGoal);
        self.place = None;
        if self.b.data.no_indoor_map {
            return self.end_without_map();
        }
        match self.car.as_ref().and_then(|car| self.b.door(car)) {
            Some((node, _)) => self.start_at_b(Place::NodeId(node), now),
            None => {
                self.seed_b();
                self.lost = true;
            }
        }
    }

    fn end_without_map(&mut self) {
        let b = self.name(Side::B);
        self.notify(json!({ "kind": "no_indoor_map", "station": b, "text": text::no_indoor_map(&b) }));
        self.enter(Phase::Done);
    }

    fn start_at_b(&mut self, place: Place, now: UnixMs) {
        self.seed_b();
        self.pin(Side::B, &place, now);
        self.place = Some(place);
        self.replan = true;
    }

    fn seed_b(&mut self) {
        if !std::mem::replace(&mut self.stride_seeded, true) {
            self.seed_stride(Target::SessionB);
        }
    }

    fn seed_stride(&mut self, session: Target) {
        if let Some(stride) = self.stride_milli {
            self.send(session, "position.calibration", json!({ "stride_milli": stride }), Pending::Aside);
        }
    }

    /// The physical car at both ends, when every train it may be gives the same door at B.
    fn boarded_car(&self, service: &ServiceKey, boarded: Boarded, now: UnixMs) -> Option<BoardedCar> {
        let run = self.run(service, now)?;
        let (face_a, face_b) = (self.a.data.face.as_ref()?, self.b.data.face.as_ref()?);
        let label = match boarded {
            Boarded::AsAdvised => self.lead.as_ref()?.label()?,
            Boarded::Number(n) => CarLabel::Number(n),
            Boarded::Unknown => return None,
        };
        let reversals = run.service.reversals_between(run.a_pos, run.b_pos);
        let mut found: Option<BoardedCar> = None;
        for f in face_a.face().formations.iter().filter(|f| run.cars().is_none_or(|n| n == f.cars)) {
            let k = match label {
                CarLabel::Number(n) => {
                    let numbers = f.numbers_front_to_back.as_ref().filter(|_| f.numbering_evidence.strength() == Strength::Strong)?;
                    // A train without that car is not the one they are on.
                    let Some(k) = numbers.iter().position(|&printed| printed == n) else { continue };
                    k as u8
                }
                CarLabel::FromFront { nth, of } if of == f.cars => nth - 1,
                CarLabel::FromFront { .. } => return None,
            };
            same_formation(face_b, f)?;
            let car = BoardedCar { formation_id: f.formation_id.clone(), k, k_b: k_at_b(k, f.cars, reversals), label };
            let node = |car: &BoardedCar| self.b.door(car).map(|(node, _)| node);
            match &found {
                None => found = Some(car),
                Some(other) if node(other) == node(&car) => {}
                Some(_) => return None,
            }
        }
        found
    }

    // ---- what follows from state and time ----

    fn step(&mut self, now: Time) {
        if self.lost {
            return self.ask_where(now.now);
        }
        if let Some((reason, side)) = self.cut_off() {
            return self.help(reason, side, now.now);
        }
        match self.phase.clone() {
            Phase::Planning => self.choose_service(now),
            Phase::WalkToTrain { offer } if self.at_door => self.enter(Phase::OnPlatform { offer }),
            Phase::WalkToTrain { offer } => self.keep_to(&offer, now),
            Phase::OnPlatform { offer } => match self.run(&offer, now.now).map(|run| run.estimated_arrival_a()) {
                Some(arrival) if now.now >= arrival - BOARDING_PROMPT_MS && !self.ended(&offer) => self.enter(Phase::ConfirmBoarding { offer }),
                _ => self.keep_to(&offer, now),
            },
            Phase::ConfirmBoarding { offer } => {
                if self.ended(&offer) && self.prompt.as_ref().is_some_and(|p| p.payload["kind"] == "boarding") {
                    self.prompt = None;
                }
                if self.chosen.is_some() || self.replan || !self.lead_open() || self.ended(&offer) {
                    self.keep_to(&offer, now);
                    if self.replan || !self.lead_open() || self.ended(&offer) || self.phase.ended() {
                        return;
                    }
                }
                if self.confirming.is_some() {
                    return;
                }
                let seen = self.seen(&offer, Side::A, now.now);
                let car = self.lead.as_ref().and_then(Lead::label);
                self.ask(json!({ "kind": "boarding", "service": offer, "car": car, "state": seen.code(), "text": text::boarding(car, seen) }), now.now);
            }
            Phase::Riding { service, .. } => self.ride(service, now.now),
            Phase::ConfirmAlighting { service } => {
                let (seen, b) = (self.seen(&service, Side::B, now.now), self.name(Side::B));
                self.ask(json!({ "kind": "alighting", "service": service, "station": b, "state": seen.code(), "text": text::alighting(&b, seen) }), now.now);
            }
            Phase::WalkToGoal => {
                if let (true, Some(from)) = (std::mem::take(&mut self.replan), self.place.clone()) {
                    self.plan_route(Side::B, &from, &self.plan.goal.clone(), false, now.now);
                    self.confirming = Some(Confirming { from, lead: None, replies_due: 1 });
                }
            }
            Phase::Done | Phase::NeedsHelp { .. } => {}
        }
    }

    /// No way through a station, whatever the train.
    fn cut_off(&self) -> Option<(HelpReason, Side)> {
        let step_free = step_free(self.plan.profile);
        let before = self.phase.before_riding();
        if !before && !(step_free && self.on_train()) {
            return None;
        }
        if let Some(priced) = &self.b.priced {
            // After boarding the car is fixed: only its own door counts (§5.6).
            // A door no access point covers has no known way out, and another door's does not stand in for it.
            let out = match &self.car {
                Some(car) => self.b.door(car).and_then(|(_, walk)| walk),
                None => priced.shortest().map(|(_, ms)| ms),
            };
            if out.is_none() {
                return Some((self.no_exit(), Side::B));
            }
        }
        if before && self.a.nodes().is_empty() {
            return Some((HelpReason::NoRoute, Side::A));
        }
        let no_entry = before && self.a.priced.as_ref().is_some_and(|p| p.shortest().is_none());
        no_entry.then_some((if step_free { HelpReason::NoStepFreeEntry } else { HelpReason::NoRoute }, Side::A))
    }

    /// False once the door guidance leads to, or its way out at B, is cut off.
    fn lead_open(&self) -> bool {
        let Some(lead) = &self.lead else { return true };
        (self.at_door || self.a.open(lead.node)) && lead.pick.as_ref().is_none_or(|pick| self.b.open(pick.alight_node))
    }

    fn no_exit(&self) -> HelpReason {
        if step_free(self.plan.profile) {
            HelpReason::NoStepFreeExit
        } else {
            HelpReason::NoRoute
        }
    }

    fn choose_service(&mut self, now: Time) {
        if self.confirming.is_some() {
            return;
        }
        let Some(list) = self.offers(now) else { return };
        if let Some(chosen) = self.chosen.clone() {
            if let Some(Candidate::Offer(offer)) = self.candidate(&chosen, now) {
                if offer.catch.catchable {
                    return self.confirm(&offer, now.now);
                }
            }
            self.chosen = None;
        }
        if let (Some(reason), true) = (list.step_free_blocked, list.too_tight.is_empty()) {
            return self.blocked(reason, now.now);
        }
        let entry = |o: &Offer| json!({ "service": o.key, "car": o.car.advice.guidance_pick().map(|p| p.label), "departs_unix_ms": o.estimated_departure_a });
        self.ask(
            json!({
                "kind": "choose_service",
                "status": list.status,
                "services": list.offers.iter().map(entry).collect::<Vec<_>>(),
                "too_tight": list.too_tight.iter().map(entry).collect::<Vec<_>>(),
                "lift_status_confirmed": self.unconfirmed_lifts(now.now).is_empty(),
                "check_station_clock": list.check_station_clock,
                "text": text::choose(!list.offers.is_empty(), list.status),
            }),
            now.now,
        );
    }

    /// Keeps the service while it can be caught (§6.4), and its car up to date.
    fn keep_to(&mut self, followed: &OfferId, now: Time) {
        if self.chosen.as_ref().is_some_and(|chosen| self.ended(chosen)) {
            self.chosen = None;
        }
        if self.chosen.is_none() && self.ended(followed) {
            // At once, whatever is being priced or confirmed for it.
            if self.confirming.is_some() {
                self.supersede();
            }
            return self.suggest_next(followed, now);
        }
        if self.confirming.is_some() {
            return;
        }
        if let Some(chosen) = self.chosen.clone() {
            match self.candidate(&chosen, now) {
                None => return,
                Some(Candidate::Offer(offer)) if offer.catch.catchable => return self.confirm(&offer, now.now),
                Some(_) => self.chosen = None,
            }
        }
        match self.candidate(followed, now) {
            None => {}
            Some(Candidate::Blocked(reason)) => self.blocked(reason, now.now),
            Some(Candidate::Offer(offer)) if offer.catch.catchable => {
                let stays = self.lead.as_ref().zip(self.lead_to(&offer)).is_some_and(|(lead, new)| lead.same_door(&new));
                if stays && !self.replan {
                    self.prompt = None;
                } else {
                    self.confirm(&offer, now.now);
                }
            }
            // Ready at the door. The margin was for getting here, and the train has not left.
            Some(Candidate::Offer(_)) if self.at_door && !self.replan && self.lead_open() => self.prompt = None,
            Some(_) => self.suggest_next(followed, now),
        }
    }

    /// Suggests the next service and waits for a tap.
    fn suggest_next(&mut self, followed: &OfferId, now: Time) {
        // Judge the next train from here, not from where the walk began.
        let list = if self.a.priced.as_ref().is_some_and(|p| p.from != self.place) { None } else { self.offers(now) };
        let ended = self.ended(followed);
        if list.is_none() && !ended {
            return;
        }
        let next = list.iter().flat_map(|l| &l.offers).find(|o| &o.key != followed);
        let car = next.and_then(|o| o.car.advice.guidance_pick()).map(|p| p.label);
        let closed = self.lead.as_ref().and_then(|l| l.pick.as_ref()).is_some_and(|pick| !self.b.open(pick.alight_node));
        let closed_at = closed.then(|| self.name(Side::B));
        let text = match next {
            Some(_) if ended => text::next_after_ended(car),
            Some(_) => text::next_service(car, closed_at.as_ref()),
            None if self.live.as_ref().is_some_and(|l| l.suspended()) => text::nothing_to_offer(OfferStatus::Suspended),
            None if ended => text::train_ended(),
            None => text::nothing_to_offer(OfferStatus::Ok),
        };
        self.ask(json!({ "kind": "next_service", "service": next.map(|o| &o.key), "car": car, "instead_of": followed, "text": text }), now.now);
    }

    /// Confirms full routes at both stations before anything is shown or any
    /// trip is touched: a refused guided plan would end the one under way.
    fn confirm(&mut self, offer: &Offer, now: UnixMs) {
        let (Some(lead), Some(from)) = (self.lead_to(offer), self.place.clone()) else { return };
        self.supersede();
        self.plan_route(Side::A, &from, &Place::NodeId(lead.node), false, now);
        let mut replies_due = 1;
        if let Some(pick) = lead.pick.as_ref().filter(|_| !self.b.data.no_indoor_map) {
            self.plan_route(Side::B, &Place::NodeId(pick.alight_node), &self.plan.goal.clone(), false, now);
            replies_due += 1;
        }
        self.confirming = Some(Confirming { from, lead: Some(lead), replies_due });
    }

    /// Both routes exist: guide to the new door, from where they were confirmed.
    fn follow_new_lead(&mut self, from: &Place, lead: Lead, clock: Time) {
        let now = clock.now;
        // The train may have been ended, or got out of reach, since it was asked for.
        if !matches!(self.candidate(&lead.offer, clock), Some(Candidate::Offer(offer)) if offer.catch.catchable) {
            return;
        }
        let followed = self.phase.service().cloned();
        let old = self.lead.replace(lead.clone());
        if let Some(old) = old.as_ref().filter(|old| old.label() != lead.label()) {
            let outage_at = self.name(if self.b.lift_out { Side::B } else { Side::A });
            let (b, reason) = (self.name(Side::B), lead.pick.as_ref().map(|p| p.reason));
            self.notify(json!({
                "kind": "car_changed", "service": lead.offer, "from": old.label(), "car": lead.label(), "reason": reason,
                "text": text::car_change_reason(reason, &outage_at, &b),
            }));
        }
        let under_way = old.is_some_and(|old| old.node == lead.node) && !self.replan;
        (self.chosen, self.replan, self.prompt) = (None, false, None);
        if followed.as_ref() != Some(&lead.offer) {
            self.enter(Phase::WalkToTrain { offer: lead.offer });
        }
        let to = Place::NodeId(lead.node);
        self.at_door = from == &to || self.place.as_ref() == Some(&to);
        if self.at_door {
            self.remaining_ms = Some(0);
        } else if !under_way {
            self.remaining_ms = None;
            self.trip_at_a = true;
            self.guide(Side::A, from, &to, now);
        }
    }

    fn ride(&mut self, service: ServiceKey, now: UnixMs) {
        let Some(arrival) = self.run(&service, now).map(|run| run.estimated_arrival_b()) else { return };
        if now >= arrival - ALERT_MS && !self.alerted {
            self.alerted = true;
            let b = self.name(Side::B);
            self.notify(json!({ "kind": "approaching", "service": service, "station": b, "arrives_unix_ms": arrival, "text": text::approaching(&b) }));
            let door = self.car.as_ref().and_then(|car| self.b.door(car)).map(|(node, _)| node);
            self.show(Side::B, door);
        }
        if now >= arrival {
            // Not a new revision: what was sent for the ride, such as reading the stride at A, still counts.
            self.phase = Phase::ConfirmAlighting { service };
            self.prompt = None;
        }
    }

    /// Where live data puts the train, against the prompt that is open. It changes words only.
    fn seen(&self, service: &ServiceKey, side: Side, now: UnixMs) -> Seen {
        let Some((sighting, at)) = self.run(service, now).and_then(|run| Some((run.sighting()?, if side == Side::A { run.a_pos } else { run.b_pos }))) else {
            return Seen::AsExpected;
        };
        match sighting {
            s if s.has_left(at) => Seen::Left,
            s if Sighting::next(s) < at => Seen::NotYetHere,
            _ => Seen::AsExpected,
        }
    }

    fn ask_where(&mut self, now: UnixMs) {
        let payload = match &self.phase {
            // Off the train at a door nobody named, or restored on the way to the goal.
            Phase::WalkToGoal => {
                let b = self.name(Side::B);
                json!({ "kind": "confirm_location", "at": "b", "station": b, "text": text::nearest_sign(&b) })
            }
            Phase::Riding { service, .. } => json!({ "kind": "confirm_location", "at": "train", "service": service, "text": text::confirm_location() }),
            _ => json!({ "kind": "confirm_location", "at": "a", "station": self.name(Side::A), "text": text::confirm_location() }),
        };
        self.ask(payload, now);
    }

    fn ask_for_costs(&mut self, now: UnixMs) {
        if self.lost || self.phase.ended() {
            return;
        }
        let call = |ends: (&str, Value)| self.as_planned(json!({ ends.0: ends.1, "now_unix_ms": now }));
        let nodes = |station: &Station| station.nodes().into_iter().map(|n| json!({ "node_id": n })).collect::<Value>();
        let due = |asked_at: Option<UnixMs>| asked_at.is_none_or(|at| now - at >= COSTS_REFRESH_MS);
        let mut asks = Vec::new();
        if let (true, None, Some(from)) = (self.phase.before_riding(), &self.a.asked, &self.place) {
            let moved = self.a.priced.as_ref().map(|p| p.from.as_ref() != Some(from));
            if !self.a.nodes().is_empty() && moved.is_none_or(|moved| moved && due(self.a.asked_at)) {
                asks.push((Side::A, Target::SessionA, call(("to_each", json!({ "from": from.location(), "targets": nodes(&self.a) }))), self.place.clone()));
            }
        }
        if (self.phase.before_riding() || self.on_train()) && self.b.priced.is_none() && self.b.asked.is_none() && self.b_is_priced_by_session() {
            asks.push((Side::B, Target::SessionB, call(("from_each", json!({ "origins": nodes(&self.b), "to": self.plan.goal.location() }))), None));
        }
        for (side, session, payload, from) in asks {
            self.send(session, "route.costs", payload, Pending::Costs(side));
            let station = self.station_mut(side);
            (station.asked, station.asked_at) = (Some(from), Some(now));
        }
    }

    // ---- shared pieces ----

    fn station_mut(&mut self, side: Side) -> &mut Station {
        match side {
            Side::A => &mut self.a,
            Side::B => &mut self.b,
        }
    }

    fn on_train(&self) -> bool {
        matches!(self.phase, Phase::Riding { .. } | Phase::ConfirmAlighting { .. })
    }

    fn b_is_priced_by_session(&self) -> bool {
        !self.b.data.no_indoor_map && !self.b.nodes().is_empty()
    }

    /// The station's name in the network document, or its identifier.
    fn name(&self, side: Side) -> Name {
        let id = if side == Side::A { &self.plan.a } else { &self.plan.b };
        self.station_name(id)
    }

    fn station_name(&self, id: &StationRef) -> Name {
        let stations = self.networks.iter().flatten().filter(|n| n.railway() == &self.plan.railway).flat_map(|n| &n.doc().stations);
        stations.into_iter().find(|s| &s.id == id).map_or_else(|| Name { ja: id.to_string(), en: None }, |s| s.name.clone())
    }

    /// The service `key` names, in the document of its own service date.
    fn find(&self, key: &ServiceKey) -> Option<(&Network, &crate::network::Service)> {
        let network = self.networks.as_ref()?.iter().find(|n| n.railway() == &key.railway && n.service_date() == key.service_date)?;
        let service = network.services().iter().find(|s| s.train_number == key.train_number && s.direction == self.plan.direction)?;
        Some((network, service))
    }

    /// A notice suspended the line or ended this train.
    fn ended(&self, key: &ServiceKey) -> bool {
        ended(self.live.as_deref(), &key.train_number)
    }

    fn run(&self, key: &ServiceKey, now: UnixMs) -> Option<Run<'_>> {
        let (network, service) = self.find(key)?;
        Run::new(self.networks.as_ref()?, self.live.as_deref(), network, service, [&self.plan.a, &self.plan.b], now)
    }

    /// Runs `f` on the present query, once both stations are priced.
    fn query<R>(&self, now: Time, f: impl FnOnce(&OfferQuery<'_>) -> R) -> Option<R> {
        let networks = self.networks.as_ref()?;
        let side = |station: &'_ Station| {
            let priced = station.priced.as_ref();
            let walk = priced.map(|p| p.shortest().map_or(PlatformWalk::NoRoute, |(_, ms)| PlatformWalk::Ms(ms)));
            (priced.map_or(Fence { package_generation: 0, overlay_revision: 0 }, |p| p.fence), walk)
        };
        let ((fence_a, walk_a), (fence_b, walk_b)) = (side(&self.a), side(&self.b));
        let walk_b = if self.b_is_priced_by_session() { walk_b? } else { PlatformWalk::NoIndoorMap };
        let pick = self.lead.as_ref().and_then(|l| l.pick.as_ref());
        let active_walk = pick.zip(self.remaining_ms).map(|(pick, ms)| ActiveWalk {
            wait_node: pick.wait_node,
            wait_offset_mm: pick.wait_offset_mm,
            remaining_ms: ms + strip_ms(i64::from(pick.wait_offset_mm)),
        });
        Some(f(&OfferQuery {
            clock: now,
            profile: self.plan.profile,
            assistance_lead_ms: self.plan.assistance_lead_ms,
            railway: &self.plan.railway,
            direction: &self.plan.direction,
            a: StationSide {
                station: &self.plan.a,
                face: self.a.data.face.as_ref(),
                costs: self.a.priced.as_ref().and_then(|p| p.doors.as_ref()),
                fence: fence_a,
                outage: self.a.lift_out,
                platform_walk: walk_a?,
            },
            b: StationSide {
                station: &self.plan.b,
                face: self.b.data.face.as_ref(),
                costs: self.b.priced.as_ref().and_then(|p| p.doors.as_ref()),
                fence: fence_b,
                outage: self.b.lift_out,
                platform_walk: walk_b,
            },
            networks,
            live: self.live.as_deref(),
            locked_out: &self.locked_out,
            active_walk,
            facility: &[],
            refused: &self.refused,
        }))
    }

    /// One service, judged now. `None` while something is not priced.
    fn candidate(&self, key: &ServiceKey, now: Time) -> Option<Candidate> {
        self.query(now, |q| offer_for(q, key).ok())?
    }

    fn lead_to(&self, offer: &Offer) -> Option<Lead> {
        let pick = offer.car.advice.guidance_pick().cloned();
        let node = match &pick {
            Some(pick) => pick.wait_node,
            None => self.a.priced.as_ref()?.shortest()?.0,
        };
        Some(Lead { offer: offer.key.clone(), node, pick, advice: offer.car.advice.clone() })
    }

    fn blocked(&mut self, reason: NoCarReason, now: UnixMs) {
        match reason {
            NoCarReason::NoStepFreeEntry => self.help(HelpReason::NoStepFreeEntry, Side::A, now),
            _ => self.help(self.no_exit(), Side::B, now),
        }
    }

    /// Ends the journey with the words to take to staff.
    fn help(&mut self, reason: HelpReason, side: Side, now: UnixMs) {
        let (station, riding) = (self.name(side), self.on_train());
        self.stop(reason, now);
        self.notify(json!({ "kind": "help", "reason": reason, "station": station, "text": text::help(reason, &station, riding) }));
    }

    /// Ends the journey, and offers a new plan from the station the traveller is at.
    fn new_plan(&mut self, reason: HelpReason, from: Option<StationRef>, now: UnixMs) {
        let (b, from_name) = (self.name(Side::B), from.as_ref().map(|id| self.station_name(id)));
        self.stop(reason, now);
        let text = text::help(reason, &b, true);
        self.ask(
            json!({ "kind": "new_plan", "reason": reason, "from": from, "from_name": from_name, "to": self.plan.b, "goal": self.plan.goal.location(), "text": text }),
            now,
        );
    }

    fn stop(&mut self, reason: HelpReason, now: UnixMs) {
        let guiding = self.phase.before_riding() && std::mem::take(&mut self.trip_at_a);
        self.enter(Phase::NeedsHelp { reason });
        if guiding {
            self.send(Target::SessionA, "nav.end", json!({ "now_ms": now }), Pending::Aside);
        }
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.prompt = None;
        self.supersede();
    }

    /// Drops a station's walks, and the answer to a request still under way.
    fn unprice(&mut self, side: Side) {
        self.pending.retain(|&(_, pending)| pending != Pending::Costs(side));
        let station = self.station_mut(side);
        (station.priced, station.asked) = (None, None);
    }

    /// Replies to everything sent so far no longer count.
    fn supersede(&mut self) {
        self.revision += 1;
        self.pending.clear();
        self.confirming = None;
        (self.a.asked, self.b.asked) = (None, None);
    }

    fn send(&mut self, target: Target, method: &str, payload: Value, pending: Pending) {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.push((id, pending));
        self.out.push(Command { id, revision: self.revision, target, method: method.to_owned(), payload });
    }

    fn pin(&mut self, side: Side, at: &Place, now: UnixMs) {
        let session = if side == Side::A { Target::SessionA } else { Target::SessionB };
        self.send(session, "position.pin", json!({ "at": at.location(), "timestamp_ms": now }), Pending::Pin);
    }

    /// Adds the profile sessions price and guide with. Their own `assisted`
    /// takes escalators, and stairs as a last resort. A journey never does, so
    /// it asks for step-free ways with the width `assisted` needs. Margins and
    /// walking times stay those of the plan's profile.
    fn as_planned(&self, mut payload: Value) -> Value {
        let assisted = self.plan.profile == Profile::Assisted;
        payload["profile"] = json!(if assisted { Profile::StepFree } else { self.plan.profile });
        if assisted {
            payload["min_width_m"] = json!(DEFAULT_ASSISTED_WIDTH_M);
        }
        payload
    }

    fn plan_route(&mut self, side: Side, from: &Place, to: &Place, guidance: bool, now: UnixMs) {
        let payload = self.as_planned(json!({ "from": from.location(), "to": to.location(), "now_unix_ms": now, "guidance": guidance }));
        let session = if side == Side::A { Target::SessionA } else { Target::SessionB };
        self.send(session, "route.plan", payload, if guidance { Pending::Guide } else { Pending::Confirm(side) });
    }

    /// Only after the same route was confirmed without guidance.
    fn guide(&mut self, side: Side, from: &Place, to: &Place, now: UnixMs) {
        let session = if side == Side::A { Target::SessionA } else { Target::SessionB };
        self.plan_route(side, from, to, true, now);
        self.send(session, "nav.start", json!({ "mode": "live", "now_ms": now }), Pending::Start);
    }

    fn follow_train(&mut self) {
        if let Phase::Riding { service, car } = self.phase.clone() {
            self.send(Target::Map, "follow_train", json!({ "service": service, "k": car.map(|c| c.k), "span_m": RIDE_SPAN_M }), Pending::Aside);
        }
    }

    /// Moves the camera to a station, and mounts it unless it is mounted or has no map.
    fn show(&mut self, side: Side, node: Option<u32>) {
        if side == Side::B && self.b.data.no_indoor_map {
            self.fly_to(side, node);
        } else if self.shown.is_none_or(|shown| shown.side != side) {
            self.shown = Some(Shown { side, node, mounted: false, failed: false });
        }
    }

    /// Mounts the station to show until a mount succeeds. One whose reply was
    /// lost to a newer revision is sent again: mounting twice does nothing.
    /// Mounting B ends A's session.
    fn mount_shown(&mut self) {
        let Some(Shown { side, node, mounted: false, .. }) = self.shown else { return };
        if self.phase.ended() || self.pending.iter().any(|&(_, pending)| pending == Pending::Mount) {
            return;
        }
        let drop_session = (side == Side::B).then_some(Side::A);
        self.send(Target::Map, "mount", json!({ "station": side, "drop_session": drop_session }), Pending::Mount);
        self.fly_to(side, node);
    }

    /// Tries once more, then says so and goes on: sessions guide without a map.
    fn mount_failed(&mut self) {
        let Some(shown) = &mut self.shown else { return };
        if !std::mem::replace(&mut shown.failed, true) {
            return;
        }
        let side = shown.side;
        self.shown = None;
        let station = self.name(side);
        self.notify(json!({ "kind": "map_failed", "station": station, "text": text::map_failed(&station) }));
    }

    fn fly_to(&mut self, side: Side, node: Option<u32>) {
        self.send(Target::Map, "fly_to", json!({ "station": side, "node_id": node }), Pending::Aside);
    }

    /// Says when the lift data of a station ahead gets too old, and when it is good again.
    fn report_lifts(&mut self, now: UnixMs) {
        let unconfirmed = self.unconfirmed_lifts(now);
        if self.phase.ended() || unconfirmed == self.unconfirmed {
            return;
        }
        let names: Vec<_> = unconfirmed.iter().map(|&side| self.name(side)).collect();
        self.notify(json!({ "kind": "lift_status", "confirmed": names.is_empty(), "unconfirmed": unconfirmed, "text": text::lift_status(&names) }));
        self.unconfirmed = unconfirmed;
    }

    fn notify(&mut self, payload: Value) {
        self.send(Target::Host, "notify", payload, Pending::Aside);
    }

    /// Opens a prompt, or changes the words of the one that is open. The time to its repeat runs on.
    fn ask(&mut self, payload: Value, now: UnixMs) {
        match &mut self.prompt {
            Some(open) if open.payload == payload => return,
            Some(open) if open.payload["kind"] == payload["kind"] && open.payload["service"] == payload["service"] => open.payload.clone_from(&payload),
            _ => self.prompt = Some(Prompt { payload: payload.clone(), asked_at: now, repeated: false }),
        }
        self.send(Target::Host, "prompt", payload, Pending::Aside);
    }

    fn repeat_prompt(&mut self, now: UnixMs) {
        if let Some(open) = self.prompt.as_mut().filter(|p| !p.repeated && now - p.asked_at >= PROMPT_REPEAT_MS) {
            open.repeated = true;
            let mut payload = open.payload.clone();
            payload["repeat"] = json!(true);
            self.send(Target::Host, "prompt", payload, Pending::Aside);
        }
    }
}
