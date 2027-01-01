//! Trains behind the JSON bridge (feature `transit`): one object that holds
//! the transit documents, the train list, the picture of the trains and one
//! journey. It is the Rust side of `KnzTransit` (SPEC §8.2).
//!
//! It owns no [`Session`](crate::api::Session) and never calls one. The host
//! runs each command a journey returns on the session, map or screen it
//! names, and hands the reply back. So two sessions are never borrowed at
//! once, and a cost table carries the fence it was priced under.
//!
//! No clock and no I/O: every call that depends on time takes it from the host.
//!
//! Synthetic data is refused unless the session was made with `new_demo`,
//! which exists only in builds with the feature `demo-transit`. Without it
//! the demo's trains are not even linked.

#![forbid(unsafe_code)]

use std::sync::{Arc, Weak};

use knz_core::routing::overlay::STALE_AFTER_MS;
use knz_core::routing::{CostTable, RouteSummary, WalkCost};
use knz_core::{Fence, LoadedPackage, Profile};
use knz_transit::calibration::{validate, Calibration, CalibrationDoc, CalibrationError, OpenPackage, ValidFace};
use knz_transit::car::{ActiveWalk, CostError, Side, SideCosts};
use knz_transit::catch::ClockSample;
use knz_transit::ids::{FormationId, PackageSha256, RailDirection, RailwayId, StationRef};
use knz_transit::journey::{Boarded, Command, Event, Journey, JourneyPlan, JourneySnapshot, Phase, Place, ReplyError, StationData, Whereabouts};
use knz_transit::offers::{offers, OfferQuery, PlatformWalk, StationSide};
use knz_transit::provider::LivePush;
#[cfg(any(test, feature = "demo-transit"))]
use knz_transit::provider::{demo, ScriptedProvider};
use knz_transit::{DataMode, DocError, EngineClock, LiveDoc, Network, PushedProvider, ServiceKey, TransitDataProvider};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{parse, to_value, ApiError, Package};

mod frame;

/// Times are accepted from 1970 to the end of the year 9999, so that no sum of them overflows.
const MAX_UNIX_MS: i64 = 253_402_300_799_999;
/// Walks, leads and clock uncertainties are accepted up to a day.
const MAX_SPAN_MS: i64 = 86_400_000;
/// JavaScript counts exactly up to here.
const MAX_COUNT: u64 = 1 << 53;

impl From<DocError> for ApiError {
    fn from(error: DocError) -> Self {
        let code = match error {
            DocError::Shape(_) => "transit_malformed",
            DocError::Invalid(_) => "transit_invalid",
            DocError::SyntheticRefused => "synthetic_refused",
        };
        Self::new(code, error.to_string())
    }
}

impl From<CostError> for ApiError {
    fn from(error: CostError) -> Self {
        match error {
            CostError::StaleFence { .. } => Self::new("stale_fence", "the costs were priced before the station's package or lifts changed"),
            CostError::MissingRow { node_id } => Self::new("missing_cost_row", format!("the costs have no row for access node {node_id}")),
        }
    }
}

fn invalid(why: impl Into<String>) -> ApiError {
    ApiError::new("invalid_request", why)
}

fn no_journey() -> ApiError {
    ApiError::new("no_journey", "start or restore a journey first")
}

fn need<T>(value: Option<T>, name: &str) -> Result<T, ApiError> {
    value.ok_or_else(|| invalid(format!("missing field `{name}`")))
}

fn span(ms: i64, name: &str) -> Result<i64, ApiError> {
    if (0..=MAX_SPAN_MS).contains(&ms) {
        Ok(ms)
    } else {
        Err(invalid(format!("`{name}` must be from 0 to {MAX_SPAN_MS} ms")))
    }
}

/// Refuses times that a sum could overflow with.
fn check_times(times: impl IntoIterator<Item = Option<i64>>) -> Result<(), ApiError> {
    match times.into_iter().flatten().find(|ms| !(0..=MAX_UNIX_MS).contains(ms)) {
        Some(ms) => Err(invalid(format!("{ms} is not a time from 1970 to 9999"))),
        None => Ok(()),
    }
}

fn walk_ms(duration_s: f64) -> Option<i64> {
    let ms = duration_s * 1000.0;
    (0.0..=MAX_SPAN_MS as f64).contains(&ms).then(|| ms.round() as i64)
}

/// The fields of every timed call. A method takes the ones it knows, and
/// [`Args::done`] refuses what is left: one strict reader serves all of them.
macro_rules! args {
    ($($name:ident: $ty:ty,)*) => {
        #[derive(Default, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct Args {
            $($name: Option<$ty>,)*
        }

        impl Args {
            fn done(&self) -> Result<(), ApiError> {
                let left = [$((stringify!($name), self.$name.is_some()),)*];
                match left.iter().find(|(_, given)| *given) {
                    Some((name, _)) => Err(invalid(format!("unknown field `{name}` for this call"))),
                    None => Ok(()),
                }
            }
        }
    };
}

args! {
    now_unix_ms: i64,
    clock_offset_ms: i64,
    clock_uncertainty_ms: i64,
    clock_sampled_at_unix_ms: i64,
    demo: bool,
    // transit.frame
    station_id: String,
    reduced_motion: bool,
    // transit.offers
    profile: Profile,
    assistance_lead_ms: i64,
    railway: RailwayId,
    direction: RailDirection,
    locked_out: Vec<ServiceKey>,
    refused: Vec<CarIn>,
    active_walk: WalkIn,
    // transit.offers, journey.start, journey.restore
    a: StationIn,
    b: StationIn,
    plan: JourneyPlan,
    from: Place,
    snapshot: JourneySnapshot,
    // journey.event
    kind: String,
    side: SideIn,
    fence: Fence,
    lift_out: bool,
    generated_at_unix_ms: i64,
    valid_until_unix_ms: i64,
    service: ServiceKey,
    car: BoardedIn,
    station: StationRef,
    place: Place,
    // journey.reply
    id: u64,
    revision: u64,
    reply: Value,
    error: ErrorIn,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SideIn {
    A,
    B,
}

impl From<SideIn> for Side {
    fn from(side: SideIn) -> Self {
        match side {
            SideIn::A => Self::A,
            SideIn::B => Self::B,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum BoardedIn {
    AsAdvised,
    Number(u8),
    Unknown,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ErrorIn {
    code: String,
    message: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CarIn {
    formation_id: FormationId,
    k: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WalkIn {
    wait_node: u32,
    wait_offset_mm: i32,
    remaining_ms: i64,
}

/// One end of the trip, as the host opened it.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct StationIn {
    /// The package's `station_id`, which names its calibration.
    station_id: Option<String>,
    no_indoor_map: bool,
    // journey.start, journey.restore
    platform_node_id: Option<u32>,
    // transit.offers
    station: Option<StationRef>,
    costs: Option<CostsIn>,
    // both
    fence: Option<Fence>,
    lift_out: bool,
    generated_at_unix_ms: Option<i64>,
    valid_until_unix_ms: Option<i64>,
}

impl StationIn {
    /// As `OverlayStatus`: outage data counts only while it is provably fresh.
    fn lifts_confirmed(&self, now: i64) -> Result<bool, ApiError> {
        check_times([self.generated_at_unix_ms, self.valid_until_unix_ms])?;
        let dated = self.generated_at_unix_ms.zip(self.valid_until_unix_ms);
        let fresh = dated.is_some_and(|(generated, until)| now <= until && now - generated <= STALE_AFTER_MS);
        Ok(self.no_indoor_map || (fresh && self.costs.as_ref().is_none_or(|costs| !costs.stale_overlay)))
    }

    /// What the station's session says of its overlay, when the host already knows.
    fn overlay(&self, side: Side) -> Result<Option<Event>, ApiError> {
        let (generated_at_unix_ms, valid_until_unix_ms) = (self.generated_at_unix_ms, self.valid_until_unix_ms);
        check_times([generated_at_unix_ms, valid_until_unix_ms])?;
        match self.fence {
            Some(fence) => Ok(Some(Event::Overlay { side, fence, lift_out: self.lift_out, generated_at_unix_ms, valid_until_unix_ms })),
            None if self.lift_out || generated_at_unix_ms.is_some() || valid_until_unix_ms.is_some() => Err(invalid("an overlay needs its `fence`")),
            None => Ok(None),
        }
    }
}

/// A `route.costs` reply, verbatim.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CostsIn {
    fence: Fence,
    stale_overlay: bool,
    rows: Vec<RowIn>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RowIn {
    node_id: u32,
    /// `null` means no route. Left out is an error, not "no route".
    #[serde(deserialize_with = "Option::deserialize")]
    cost: Option<CostIn>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct CostIn {
    duration_s: f64,
    distance_m: f64,
}

impl Args {
    /// The corrected time (SPEC §6.2). Without an uncertainty there is no
    /// sample of the gateway's clock, and one older than an hour no longer counts.
    fn clock(&mut self) -> Result<EngineClock, ApiError> {
        let device_now = need(self.now_unix_ms.take(), "now_unix_ms")?;
        let (offset_ms, sampled_at) = (self.clock_offset_ms.take().unwrap_or(0), self.clock_sampled_at_unix_ms.take());
        let sample = match self.clock_uncertainty_ms.take() {
            Some(ms) => {
                Some(ClockSample { offset_ms, uncertainty_ms: span(ms, "clock_uncertainty_ms")?, sampled_at_device_ms: sampled_at.unwrap_or(device_now) })
            }
            None => None,
        };
        check_times([Some(device_now), sampled_at, Some(device_now.saturating_add(offset_ms))])?;
        let mut clock = EngineClock::correct(device_now, sample);
        clock.now = device_now + offset_ms;
        Ok(clock)
    }

    fn event(&mut self) -> Result<Option<Event>, ApiError> {
        let kind = need(self.kind.take(), "kind")?;
        let mut side = || need(self.side.take(), "side").map(Side::from);
        Ok(Some(match kind.as_str() {
            "tick" => Event::Tick,
            "overlay" => {
                let (generated, until) = (self.generated_at_unix_ms.take(), self.valid_until_unix_ms.take());
                check_times([generated, until])?;
                Event::Overlay {
                    side: side()?,
                    fence: need(self.fence.take(), "fence")?,
                    lift_out: need(self.lift_out.take(), "lift_out")?,
                    generated_at_unix_ms: generated,
                    valid_until_unix_ms: until,
                }
            }
            "walk" => {
                let event = Event::walk(side()?, &need(self.reply.take(), "reply")?);
                if let Some(Event::Walk { remaining_ms, .. }) = event {
                    span(remaining_ms.max(0), "remaining_s")?;
                }
                return Ok(event);
            }
            "choose" => Event::Choose(need(self.service.take(), "service")?),
            "im_on" => Event::ImOn(match need(self.car.take(), "car")? {
                BoardedIn::AsAdvised => Boarded::AsAdvised,
                BoardedIn::Number(n) => Boarded::Number(n),
                BoardedIn::Unknown => Boarded::Unknown,
            }),
            "not_on_after_all" => Event::NotOnAfterAll,
            "missed_it" => Event::MissedIt,
            "wrong_train" => Event::WrongTrain { station: self.station.take() },
            "got_off_early" => Event::GotOffEarly { station: self.station.take() },
            "im_off" => Event::ImOff,
            "still_on_train" => Event::StillOnTrain,
            "located" => Event::Located(Whereabouts::At { side: side()?, place: need(self.place.take(), "place")? }),
            "located_on_train" => Event::Located(Whereabouts::OnTrain),
            other => return Err(invalid(format!("unknown event {other:?}"))),
        }))
    }
}

enum Provider {
    Pushed(PushedProvider),
    #[cfg(any(test, feature = "demo-transit"))]
    Scripted(ScriptedProvider),
}

impl Provider {
    fn pushed(&mut self) -> Result<&mut PushedProvider, ApiError> {
        match self {
            Self::Pushed(provider) => Ok(provider),
            #[cfg(any(test, feature = "demo-transit"))]
            Self::Scripted(_) => Err(ApiError::new("demo_running", "the demo brings its own trains")),
        }
    }

    fn live(&self, railway: &RailwayId) -> Option<Arc<LiveDoc>> {
        match self {
            Self::Pushed(provider) => provider.live(railway),
            #[cfg(any(test, feature = "demo-transit"))]
            Self::Scripted(provider) => provider.live(railway),
        }
    }

    /// Moves the demo's trains to `now`. They are reported anew only at each
    /// poll, so a live document is replaced only when it changed.
    fn advance(&mut self, now: i64) {
        match self {
            Self::Pushed(provider) => provider.advance(now),
            #[cfg(any(test, feature = "demo-transit"))]
            Self::Scripted(provider) => {
                let polled = now.div_euclid(demo::POLL_MS) * demo::POLL_MS;
                let held = RailwayId::new(demo::RAILWAY).ok().and_then(|railway| provider.live(&railway));
                if held.is_none_or(|live| live.generated_at_unix_ms != polled) {
                    provider.advance(now);
                }
            }
        }
    }
}

/// A package the host has open. Held weakly: this object keeps no station in memory.
struct Opened {
    station_id: String,
    sha256: PackageSha256,
    package: Weak<LoadedPackage>,
}

/// The car to tint at each station of the journey, from the front.
struct Marks {
    service: ServiceKey,
    a: (StationRef, Option<(FormationId, u8)>),
    b: (StationRef, Option<(FormationId, u8)>),
}

impl Marks {
    fn of(journey: &Journey, clock: EngineClock) -> Option<Self> {
        let service = journey.phase().service()?.clone();
        let (at_a, at_b) = match journey.phase() {
            Phase::Riding { .. } | Phase::ConfirmAlighting { .. } => {
                let car = journey.snapshot(clock).car;
                (car.as_ref().map(|c| (c.formation_id.clone(), c.k)), car.map(|c| (c.formation_id, c.k_b)))
            }
            _ => (journey.advice().and_then(|advice| advice.guidance_pick()).map(|p| (p.formation_id.clone(), p.k)), None),
        };
        Some(Self { service, a: (journey.plan().a.clone(), at_a), b: (journey.plan().b.clone(), at_b) })
    }

    fn car_at(&self, station: &StationRef) -> Option<&(FormationId, u8)> {
        [&self.a, &self.b].into_iter().find(|(at, _)| at == station)?.1.as_ref()
    }
}

struct Active {
    journey: Journey,
    /// The exports its faces and node ids come from, by `station_id`.
    packages: Vec<(String, PackageSha256)>,
    /// Added to the journey's own command ids, so that a late reply to the
    /// journey before it matches nothing.
    id_base: u64,
    /// The documents the journey was last given.
    fed: Option<(u64, Option<Arc<LiveDoc>>)>,
    clock: EngineClock,
    marks: Option<Marks>,
}

/// Both stations of a journey as the host gave them.
struct Stations {
    a: StationData,
    b: StationData,
    overlays: Vec<Event>,
    /// See [`Active::packages`].
    packages: Vec<(String, PackageSha256)>,
}

/// The transit documents, and at most one journey. See [`TransitSession::call`].
pub struct TransitSession {
    mode: DataMode,
    provider: Provider,
    networks: Vec<Arc<Network>>,
    /// Counts the changes of `networks`.
    networks_epoch: u64,
    opened: Vec<Opened>,
    calibrations: Vec<Calibration>,
    active: Option<Active>,
    last_command_id: u64,
    frames: frame::Frames,
}

impl Default for TransitSession {
    fn default() -> Self {
        Self::new()
    }
}

impl TransitSession {
    /// Takes the documents the host fetched, and refuses synthetic ones.
    pub fn new() -> Self {
        Self::with_mode(DataMode::Production)
    }

    /// Also takes synthetic documents, and plays the demo after `transit.load {"demo": true}`.
    #[cfg(any(test, feature = "demo-transit"))]
    pub fn new_demo() -> Self {
        Self::with_mode(DataMode::Demo)
    }

    fn with_mode(mode: DataMode) -> Self {
        Self {
            mode,
            provider: Provider::Pushed(PushedProvider::new(mode)),
            networks: Vec::new(),
            networks_epoch: 0,
            opened: Vec::new(),
            calibrations: Vec::new(),
            active: None,
            last_command_id: 0,
            frames: frame::Frames::default(),
        }
    }

    /// Names a package the host has open, so that its calibration can be
    /// checked against it. `sha256` is what the signed catalog says of the
    /// archive. It is compared with the hash of the bytes `package` holds, so
    /// this reads the whole archive, unless the same package is open already.
    /// The package is not kept in memory for this.
    ///
    /// `package_hash_mismatch` when they differ. `package_in_use` when it
    /// would replace another export that a journey under way has faces and
    /// nodes of: let the journey end or start another, or take its snapshot to
    /// a new `TransitSession`. Nothing changes after an error.
    pub fn open_package(&mut self, package: &Package, sha256: &str) -> Result<(), ApiError> {
        let sha256 = PackageSha256::try_from(sha256.to_owned()).map_err(|e| ApiError::new("invalid_argument", e.to_string()))?;
        let core = package.core();
        let known = self.opened.iter().find(|o| std::ptr::eq(o.package.as_ptr(), Arc::as_ptr(core))).map(|o| o.sha256.as_str() == sha256.as_str());
        let matches = match known {
            Some(matches) => matches,
            None => core.archive_sha256().map_err(|e| ApiError::new("package_unreadable", e.to_string()))? == sha256.as_str(),
        };
        if !matches {
            return Err(ApiError::new("package_hash_mismatch", "the package does not have this SHA-256"));
        }
        let station_id = core.manifest().station_id.clone();
        let in_use = |a: &Active| !a.journey.phase().ended() && a.packages.iter().any(|(id, held)| *id == station_id && *held != sha256);
        if self.active.as_ref().is_some_and(in_use) {
            return Err(ApiError::new("package_in_use", format!("the journey under way uses another export of {station_id:?}")));
        }
        self.calibrations.retain(|c| c.station_id != station_id || c.package_sha256 == sha256);
        self.opened.retain(|o| o.station_id != station_id);
        self.opened.push(Opened { station_id, sha256, package: Arc::downgrade(core) });
        Ok(())
    }

    /// Dispatches one call. `payload` is the method's JSON request.
    ///
    /// | Method | Payload | Result |
    /// |---|---|---|
    /// | `transit.load` | a `transit-calibration.v1` document, verbatim | `{station_id, calibration_seq, faces, rejected: [{face_id, fault}]}`; its package must be open ([`open_package`](Self::open_package)) |
    /// | `transit.load` | a `transit-network.v1` document, verbatim | `{railway, service_date}` |
    /// | `transit.load` | `{demo: true}` | `{network, clock_start_unix_ms}`; `synthetic_refused` unless made for the demo |
    /// | `transit.push_live` | a `transit-live.v1` document, verbatim | `{accepted, live_seq}`; not accepted when it is older than the one held, which stays |
    /// | `transit.offers` | `{profile, railway, direction, a: end, b: end, assistance_lead_ms?, active_walk?, locked_out?, refused?, time}` | `{status, offers, too_tight, step_free_blocked, check_station_clock, lift_status_confirmed}` |
    /// | `transit.frame` | `{station_id?, reduced_motion?, time}` | `{revision, world: {animating, trains}, station: {animating, cars} \| null}` |
    /// | `journey.start` | `{plan, from, a: station, b: station, time}` | commands |
    /// | `journey.event` | `{kind, …, time}` | commands |
    /// | `journey.reply` | `{id, revision, reply? \| error?: {code, message}, time?}` | commands |
    /// | `journey.state` | `{time?}` | `{phase, revision, prompt, advice, offers, unconfirmed_lifts, snapshot}`, or `null` without a journey |
    /// | `journey.restore` | `{snapshot, a: station, b: station, time}` | commands |
    ///
    /// * **time** is the fields `now_unix_ms`, `clock_offset_ms?`,
    ///   `clock_uncertainty_ms?` and `clock_sampled_at_unix_ms?`. Without an
    ///   uncertainty the clock counts as not sampled. Where time is optional,
    ///   the journey's last one is used.
    /// * **commands** is an array of `{id, revision, target, method, payload}`,
    ///   to run in order. Each reply goes back through `journey.reply`,
    ///   verbatim: a session's JSON, or for `mount` the token the map returned.
    ///   A reply without what its command must return counts as an `error`.
    ///   Only the other map commands and the host's may answer anything.
    /// * **station** is `{station_id?, platform_node_id?, no_indoor_map?}`, and
    ///   the fields of its `overlay` event when the host has them already.
    ///   Without them the traveller first hears that the lifts are not confirmed.
    /// * **end** is `{station, station_id?, costs?, fence?, lift_out?,
    ///   generated_at_unix_ms?, valid_until_unix_ms?, no_indoor_map?}`: `costs`
    ///   is a `route.costs` reply, verbatim, and `fence` the session's present
    ///   one. The two times are those of its `overlay.status`. Costs outlive
    ///   them, so without them `lift_status_confirmed` is false for a profile
    ///   that needs lifts. For Assisted, price with `step_free`: a session's own
    ///   `assisted` may take stairs.
    /// * **Events**: `tick`, `overlay {side, fence, lift_out,
    ///   generated_at_unix_ms, valid_until_unix_ms}`, `walk {side, reply}` with
    ///   a `position.*` or `nav.*` reply verbatim, `choose {service}`, `im_on
    ///   {car: "as_advised" | {"number": n} | "unknown"}`, `not_on_after_all`,
    ///   `missed_it`, `wrong_train {station?}`, `got_off_early {station?}`,
    ///   `im_off`, `still_on_train`, `located {side, place}`, `located_on_train`.
    ///
    /// The journey hears of new networks and live data by itself, with the
    /// next event or reply. See `transit/frame.rs` for the frame.
    pub fn call(&mut self, method: &str, payload: &[u8]) -> Result<String, ApiError> {
        match method {
            "transit.load" => return self.load(payload),
            "transit.push_live" => return self.push_live(payload),
            _ => {}
        }
        if !matches!(method, "transit.offers" | "transit.frame" | "journey.start" | "journey.event" | "journey.reply" | "journey.state" | "journey.restore") {
            return Err(ApiError::new("unknown_method", format!("unknown method {method:?}")));
        }
        let mut args = match payload.trim_ascii() {
            b"" if method == "journey.state" => Args::default(),
            // A derived reader would also take the fields as an array.
            [b'[', ..] => return Err(invalid("the payload must be an object")),
            payload => parse(payload)?,
        };
        match method {
            "transit.offers" => self.offers(args),
            "transit.frame" => {
                let (clock, station_id, reduced_motion) = (args.clock()?, args.station_id.take(), args.reduced_motion.take().unwrap_or(false));
                args.done()?;
                self.provider.advance(clock.now);
                let scene = frame::Scene {
                    networks: &self.networks,
                    epoch: self.networks_epoch,
                    provider: &self.provider,
                    station: station_id.and_then(|id| self.calibrations.iter().find(|c| c.station_id == id)),
                    marks: self.active.as_ref().and_then(|active| active.marks.as_ref()),
                };
                self.frames.draw(&scene, clock.now, reduced_motion)
            }
            "journey.start" => {
                let (clock, plan, from) = (args.clock()?, need(args.plan.take(), "plan")?, need(args.from.take(), "from")?);
                let given = self.stations(&mut args, &plan)?;
                args.done()?;
                self.begin(Journey::new(plan, from, given.a, given.b), given.overlays, given.packages, clock)
            }
            "journey.restore" => {
                let (clock, saved) = (args.clock()?, need(args.snapshot.take(), "snapshot")?);
                if saved.revision >= MAX_COUNT {
                    return Err(invalid("`revision` is out of range"));
                }
                let given = self.stations(&mut args, &saved.plan)?;
                args.done()?;
                let journey = Journey::restore(saved, given.a, given.b, clock)
                    .map_err(|_| ApiError::new("journey_expired", "the journey was saved more than 3 hours ago"))?;
                self.begin(journey, given.overlays, given.packages, clock)
            }
            "journey.event" => {
                let (clock, event) = (args.clock()?, args.event()?);
                args.done()?;
                self.drive(event, clock)
            }
            "journey.reply" => {
                let clock = self.journey_clock(&mut args)?;
                let (id, revision) = (need(args.id.take(), "id")?, need(args.revision.take(), "revision")?);
                let reply = match (args.reply.take(), args.error.take()) {
                    (Some(_), Some(_)) => return Err(invalid("give `reply` or `error`, not both")),
                    (_, Some(error)) => Err(ReplyError { code: error.code, message: error.message }),
                    // The journey checks it against the command it answers.
                    (reply, None) => Ok(reply.unwrap_or(Value::Null)),
                };
                args.done()?;
                let base = self.active()?.id_base;
                // A reply to an earlier journey answers nothing any more.
                self.drive(id.checked_sub(base).map(|id| Event::Reply { id, revision, reply }), clock)
            }
            _ => {
                if self.active.is_none() {
                    return Ok("null".into());
                }
                let clock = self.journey_clock(&mut args)?;
                args.done()?;
                self.state(clock)
            }
        }
    }

    // ---- documents ----

    fn load(&mut self, payload: &[u8]) -> Result<String, ApiError> {
        #[derive(Deserialize)]
        struct Head {
            schema: Option<String>,
            demo: Option<Value>,
            service_day_start_unix_ms: Option<i64>,
            valid_until_unix_ms: Option<i64>,
        }
        let head: Head = serde_json::from_slice(payload).map_err(|e| DocError::Shape(e.to_string()))?;
        let out = match head.schema.as_deref() {
            Some("transit-calibration.v1") => self.load_calibration(CalibrationDoc::parse(payload)?)?,
            Some("transit-network.v1") => {
                check_times([head.service_day_start_unix_ms, head.valid_until_unix_ms])?;
                let network = self.provider.pushed()?.push_network(payload)?;
                let doc = network.doc();
                let out = json!({ "railway": doc.railway, "service_date": doc.service_date });
                self.keep_network(network);
                out
            }
            None if head.demo.is_some() => {
                let mut args: Args = parse(payload)?;
                let wanted = args.demo.take();
                args.done()?;
                if wanted != Some(true) {
                    return Err(invalid("`demo` must be true"));
                }
                self.load_demo()?
            }
            _ => return Err(DocError::Shape("`schema` must be transit-calibration.v1 or transit-network.v1".into()).into()),
        };
        Ok(out.to_string())
    }

    fn load_calibration(&mut self, doc: CalibrationDoc) -> Result<Value, ApiError> {
        let opened = self.opened.iter().find(|o| o.station_id == doc.station_id).and_then(|o| Some((o.package.upgrade()?, &o.sha256)));
        let (package, sha256) = opened.ok_or_else(|| ApiError::new("package_not_open", format!("open the package of {:?} first", doc.station_id)))?;
        let calibration = validate(doc, OpenPackage { package: &package, sha256: sha256.as_str() }, self.mode).map_err(|error| match error {
            CalibrationError::WrongPackage => ApiError::new("calibration_wrong_package", "the calibration was made for another export of this station"),
            CalibrationError::WrongStation => ApiError::new("calibration_wrong_station", "the calibration was made for another station"),
        })?;
        let out = json!({
            "station_id": calibration.station_id,
            "calibration_seq": calibration.calibration_seq,
            "faces": calibration.faces.iter().map(|f| json!(f.face().face_id)).collect::<Value>(),
            // `fault` is for logs.
            "rejected": calibration.rejected.iter().map(|r| json!({ "face_id": r.face_id, "fault": format!("{:?}", r.fault) })).collect::<Value>(),
        });
        self.calibrations.retain(|c| c.station_id != calibration.station_id);
        self.calibrations.push(calibration);
        Ok(out)
    }

    fn keep_network(&mut self, network: Arc<Network>) {
        let same = |n: &Arc<Network>| n.railway() == network.railway() && n.service_date() == network.service_date();
        match self.networks.iter().position(same) {
            Some(at) => self.networks[at] = network,
            None => self.networks.push(network),
        }
        self.networks_epoch += 1;
    }

    #[cfg(not(any(test, feature = "demo-transit")))]
    fn load_demo(&mut self) -> Result<Value, ApiError> {
        Err(DocError::SyntheticRefused.into())
    }

    #[cfg(any(test, feature = "demo-transit"))]
    fn load_demo(&mut self) -> Result<Value, ApiError> {
        if self.mode != DataMode::Demo {
            return Err(DocError::SyntheticRefused.into());
        }
        let (doc, provider) = (knz_transit::provider::demo_network_doc(), ScriptedProvider::new());
        self.networks.clear();
        self.networks.extend(provider.network(&doc.railway, doc.service_date));
        self.networks_epoch += 1;
        self.provider = Provider::Scripted(provider);
        Ok(json!({ "network": doc, "clock_start_unix_ms": demo::CLOCK_START_UNIX_MS }))
    }

    fn push_live(&mut self, payload: &[u8]) -> Result<String, ApiError> {
        let doc = LiveDoc::parse(payload)?;
        check_times(doc.trains.iter().flat_map(|t| [Some(t.observed_at_unix_ms), Some(t.valid_until_unix_ms)]).chain([Some(doc.generated_at_unix_ms)]))?;
        let provider = self.provider.pushed()?;
        let accepted = provider.push_live(payload)? == LivePush::Accepted;
        let live_seq = provider.live(&doc.railway).map(|held| held.live_seq);
        Ok(json!({ "accepted": accepted, "live_seq": live_seq }).to_string())
    }

    // ---- the train list ----

    fn face(&self, station_id: Option<&str>, railway: &RailwayId, station: &StationRef, direction: &RailDirection) -> Option<&ValidFace> {
        self.calibrations.iter().find(|c| Some(c.station_id.as_str()) == station_id)?.face_for(railway, station, direction)
    }

    fn offers(&mut self, mut args: Args) -> Result<String, ApiError> {
        let clock = args.clock()?;
        let (railway, direction) = (need(args.railway.take(), "railway")?, need(args.direction.take(), "direction")?);
        let profile = need(args.profile.take(), "profile")?;
        let assistance_lead_ms = span(args.assistance_lead_ms.take().unwrap_or(0), "assistance_lead_ms")?;
        let (a, b) = (need(args.a.take(), "a")?, need(args.b.take(), "b")?);
        let locked_out = args.locked_out.take().unwrap_or_default();
        let refused: Vec<_> = args.refused.take().unwrap_or_default().into_iter().map(|car| (car.formation_id, car.k)).collect();
        let active_walk = match args.active_walk.take() {
            Some(w) => {
                Some(ActiveWalk { wait_node: w.wait_node, wait_offset_mm: w.wait_offset_mm, remaining_ms: span(w.remaining_ms, "active_walk.remaining_ms")? })
            }
            None => None,
        };
        args.done()?;
        self.provider.advance(clock.now);
        let lifts_confirmed = a.lifts_confirmed(clock.now)? & b.lifts_confirmed(clock.now)?;
        let (a, b) = (self.end(a, "a", &railway, &direction)?, self.end(b, "b", &railway, &direction)?);
        let live = self.provider.live(&railway);
        let found = offers(&OfferQuery {
            clock,
            profile,
            assistance_lead_ms,
            railway: &railway,
            direction: &direction,
            a: a.side(),
            b: b.side(),
            networks: &self.networks,
            live: live.as_deref(),
            locked_out: &locked_out,
            active_walk,
            facility: &[],
            refused: &refused,
        })?;
        let mut out = to_value(&found);
        out["lift_status_confirmed"] = json!(lifts_confirmed || !matches!(profile, Profile::StepFree | Profile::Assisted));
        Ok(out.to_string())
    }

    fn end(&self, end: StationIn, name: &str, railway: &RailwayId, direction: &RailDirection) -> Result<End<'_>, ApiError> {
        if end.platform_node_id.is_some() || (end.no_indoor_map && (name == "a" || end.costs.is_some())) {
            return Err(invalid(format!("`{name}`: `platform_node_id` belongs to a journey, and `no_indoor_map` to `b` without costs")));
        }
        let station = need(end.station, "station")?;
        let face = self.face(end.station_id.as_deref(), railway, &station, direction);
        let Some(table) = end.costs else {
            let platform_walk = if end.no_indoor_map { PlatformWalk::NoIndoorMap } else { PlatformWalk::NotPriced };
            let fence = end.fence.unwrap_or(Fence { package_generation: 0, overlay_revision: 0 });
            return Ok(End { station, face, costs: None, fence, lift_out: end.lift_out, platform_walk });
        };
        let fence = need(end.fence, "fence")?;
        if table.fence != fence {
            return Err(CostError::StaleFence { table: table.fence, current: fence }.into());
        }
        let mut shortest = None;
        for cost in table.rows.iter().filter_map(|row| row.cost) {
            let ms = walk_ms(cost.duration_s).ok_or_else(|| invalid("a cost is out of range"))?;
            shortest = Some(shortest.map_or(ms, |least: i64| least.min(ms)));
        }
        let costs = match face.filter(|f| !f.access_nodes().is_empty()) {
            Some(face) => {
                let row = |(&node, access): (&u32, &knz_transit::calibration::AccessPoint)| {
                    let found = table.rows.iter().find(|row| row.node_id == access.node_id)?;
                    Some(WalkCost { node, cost: found.cost.map(|c| RouteSummary { distance_m: c.distance_m, duration_s: c.duration_s }) })
                };
                let rows = face.access_nodes().iter().zip(&face.face().access).filter_map(row).collect();
                Some(SideCosts::new(face, &CostTable { fence, rows, stale_overlay: table.stale_overlay }, fence)?)
            }
            None => None,
        };
        let platform_walk = shortest.map_or(PlatformWalk::NoRoute, PlatformWalk::Ms);
        Ok(End { station, face, costs, fence, lift_out: end.lift_out, platform_walk })
    }

    // ---- the journey ----

    fn stations(&self, args: &mut Args, plan: &JourneyPlan) -> Result<Stations, ApiError> {
        span(plan.assistance_lead_ms, "assistance_lead_ms")?;
        let (mut overlays, mut packages) = (Vec::new(), Vec::new());
        let mut data = |given: Option<StationIn>, side: Side, name: &str, station: &StationRef| {
            let given = need(given, name)?;
            if given.station.is_some() || given.costs.is_some() || (given.no_indoor_map && side == Side::A) {
                return Err(invalid(format!("`{name}`: `station` and `costs` belong to `transit.offers`, and `no_indoor_map` to `b`")));
            }
            overlays.extend(given.overlay(side)?);
            let opened = self.opened.iter().find(|o| Some(&o.station_id) == given.station_id.as_ref());
            packages.extend(opened.map(|o| (o.station_id.clone(), o.sha256.clone())));
            let face = self.face(given.station_id.as_deref(), &plan.railway, station, &plan.direction).cloned();
            Ok(StationData { face, platform: given.platform_node_id, no_indoor_map: given.no_indoor_map })
        };
        let (a, b) = (data(args.a.take(), Side::A, "a", &plan.a)?, data(args.b.take(), Side::B, "b", &plan.b)?);
        Ok(Stations { a, b, overlays, packages })
    }

    fn active(&self) -> Result<&Active, ApiError> {
        self.active.as_ref().ok_or_else(no_journey)
    }

    /// The time given, or the journey's last one.
    fn journey_clock(&self, args: &mut Args) -> Result<EngineClock, ApiError> {
        let last = self.active()?.clock;
        let given =
            args.now_unix_ms.is_some() || args.clock_offset_ms.is_some() || args.clock_uncertainty_ms.is_some() || args.clock_sampled_at_unix_ms.is_some();
        if given {
            args.clock()
        } else {
            Ok(last)
        }
    }

    /// The journey hears of the lifts first, so that its first train list is made with them.
    fn begin(&mut self, mut journey: Journey, overlays: Vec<Event>, packages: Vec<(String, PackageSha256)>, clock: EngineClock) -> Result<String, ApiError> {
        let first = overlays.into_iter().flat_map(|event| journey.on(event, clock)).collect();
        self.active = Some(Active { journey, packages, id_base: self.last_command_id, fed: None, clock, marks: None });
        self.advance(first, Some(Event::Tick), clock)
    }

    fn drive(&mut self, event: Option<Event>, clock: EngineClock) -> Result<String, ApiError> {
        self.advance(Vec::new(), event, clock)
    }

    /// Gives the journey what the provider holds, if that changed, and then the event.
    fn advance(&mut self, mut commands: Vec<Command>, event: Option<Event>, clock: EngineClock) -> Result<String, ApiError> {
        self.provider.advance(clock.now);
        let Some(active) = &mut self.active else { return Err(no_journey()) };
        let railway = &active.journey.plan().railway;
        let live = self.provider.live(railway);
        let known = match &active.fed {
            Some((epoch, fed)) => *epoch == self.networks_epoch && fed.as_ref().map(Arc::as_ptr) == live.as_ref().map(Arc::as_ptr),
            // Nothing to tell yet. An empty train list would read "no later train".
            None => live.is_none() && self.networks.iter().all(|n| n.railway() != railway),
        };
        if !known {
            let networks = self.networks.iter().filter(|n| n.railway() == railway).cloned().collect();
            active.fed = Some((self.networks_epoch, live.clone()));
            commands.extend(active.journey.on(Event::Transit { networks, live }, clock));
        }
        if let Some(event) = event {
            commands.extend(active.journey.on(event, clock));
        }
        for command in &mut commands {
            command.id += active.id_base;
            self.last_command_id = self.last_command_id.max(command.id);
        }
        active.clock = clock;
        active.marks = Marks::of(&active.journey, clock);
        Ok(to_value(&commands).to_string())
    }

    fn state(&self, clock: EngineClock) -> Result<String, ApiError> {
        let journey = &self.active()?.journey;
        Ok(json!({
            "phase": journey.phase(),
            "revision": journey.revision(),
            "prompt": journey.open_prompt(),
            "advice": journey.advice(),
            "offers": journey.offers(clock),
            "unconfirmed_lifts": journey.unconfirmed_lifts(clock.now),
            "snapshot": journey.snapshot(clock),
        })
        .to_string())
    }
}

/// One end of a `transit.offers` call, checked.
struct End<'a> {
    station: StationRef,
    face: Option<&'a ValidFace>,
    costs: Option<SideCosts>,
    fence: Fence,
    lift_out: bool,
    platform_walk: PlatformWalk,
}

impl End<'_> {
    fn side(&self) -> StationSide<'_> {
        StationSide {
            station: &self.station,
            face: self.face,
            costs: self.costs.as_ref(),
            fence: self.fence,
            outage: self.lift_out,
            platform_walk: self.platform_walk,
        }
    }
}

#[cfg(test)]
mod tests;
