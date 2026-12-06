//! Label stability under scripted camera motion, on the CPU.
//!
//! The synthetic four-storey station gets a dense concourse: 420 POIs of
//! mixed categories, half named in Japanese and half in English, packed onto
//! one storey. Four scripted trajectories replay 600 frames each at 60 Hz
//! (ten seconds) through the per-frame label pass, [`Scene::visible_labels`]:
//!
//! | Trajectory | Motion |
//! |---|---|
//! | pan | 2D plan, a 400 pt/s drag whose direction turns once every 2.5 s |
//! | pinch | 2D plan, zoom at 2×/s from the widest view to the closest and back, across every tier band |
//! | heading | 3D, a heading-follow turn at 90°/s about a fixed focus |
//! | tilt | 3D, tilt swept from near-vertical to grazing and back |
//!
//! Every frame must hold the invariants the label pass promises today:
//! claimed boxes never overlap, the pinned label is drawn whenever its anchor
//! is on show, the number of labels is bounded by what fits on the screen,
//! and every number is finite.
//!
//! Stability is measured, and printed with `--nocapture`: how often a label
//! changes state per ten seconds, and how many of those changes undo
//! themselves within 500 ms (A→B→A). Today a label is either drawn or not,
//! so a change is a pop in or out. The ceilings below hold the baseline
//! measured when this harness landed, with headroom; the zoom-banded label
//! engine (`PR-F17`) brings them down to at most one change per label per
//! ten seconds and no A→B→A within 500 ms.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use knz_core::search::category::PoiCategory;
use knz_scene::labels::{tier_of, LabelKind, LabelOptions, LabelScratch, LabelSource, VisibleLabel};
use knz_scene::math::vec3;
use knz_scene::testkit::{open_station, StationOptions};
use knz_scene::{Scene, SceneAssets, SceneOptions, ViewMode};

/// A portrait phone, in points (scale factor 1).
const W: u32 = 390;
const H: u32 = 844;
const DT: f32 = 1.0 / 60.0;
const FRAMES: usize = 600;
/// A→B→A within this many frames (500 ms at 60 Hz) is a bounce.
const BOUNCE_FRAMES: usize = 30;
/// The concourse storey of the synthetic station.
const CONCOURSE: usize = 1;
const POIS: usize = 420;
/// Above every floor tag (`1e6`): the pinned label claims its room first.
const PINNED_PRIORITY: f32 = 2.0e6;

/// Category mix of a busy concourse: a few landmarks, more facilities, mostly tenants.
const MIX: [PoiCategory; 20] = [
    PoiCategory::Exit,
    PoiCategory::Gate,
    PoiCategory::Information,
    PoiCategory::Restroom,
    PoiCategory::Ticketing,
    PoiCategory::Escalator,
    PoiCategory::Stairs,
    PoiCategory::Locker,
    PoiCategory::Atm,
    PoiCategory::Elevator,
    PoiCategory::Food,
    PoiCategory::Food,
    PoiCategory::Food,
    PoiCategory::Shop,
    PoiCategory::Shop,
    PoiCategory::Shop,
    PoiCategory::Shop,
    PoiCategory::Room,
    PoiCategory::Other,
    PoiCategory::WaitingRoom,
];

const JA: [&str; 8] = ["カフェ", "書店", "薬局", "パン屋", "コンビニ", "花屋", "眼鏡店", "雑貨"];
const EN: [&str; 8] = ["Cafe", "Books", "Pharmacy", "Bakery", "Mini Mart", "Florist", "Optician", "Goods"];

/// One synthetic POI: its label source, and the name a platform would draw.
struct Poi {
    source: LabelSource,
    name: String,
}

/// Deterministic xorshift, so every run replays the same floor.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// `POIS` labels over the concourse: two thirds in eight dense clusters (a
/// gallery of shops), the rest spread evenly. POI ids start well above the
/// package's own, which the scene does not need for the label pass.
fn dense_concourse(assets: &SceneAssets) -> Vec<Poi> {
    let floor = &assets.floors[CONCOURSE];
    let (b, y) = (floor.bounds, floor.y);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let clusters: Vec<(f32, f32)> =
        (0..8).map(|_| (b.min.x + (0.15 + 0.7 * rng.next()) * (b.max.x - b.min.x), b.min.z + (0.15 + 0.7 * rng.next()) * (b.max.z - b.min.z))).collect();
    (0..POIS)
        .map(|i| {
            let (x, z) = if i % 3 == 2 {
                (b.min.x + rng.next() * (b.max.x - b.min.x), b.min.z + rng.next() * (b.max.z - b.min.z))
            } else {
                let (cx, cz) = clusters[i % clusters.len()];
                let (r, a) = (9.0 * rng.next().sqrt(), TAU * rng.next());
                ((cx + r * a.cos()).clamp(b.min.x, b.max.x), (cz + r * a.sin()).clamp(b.min.z, b.max.z))
            };
            let category = MIX[i % MIX.len()];
            let name = if i % 2 == 0 { format!("{} {}", JA[i % JA.len()], i) } else { format!("{} {}", EN[i % EN.len()], i) };
            let source = LabelSource {
                kind: LabelKind::Poi(100_000 + i as u32),
                position: vec3(x, y, z),
                floor: CONCOURSE,
                tier: tier_of(category),
                priority: rng.next(),
            };
            Poi { source, name }
        })
        .collect()
}

/// The synthetic station with its POI labels replaced by the dense concourse,
/// floor tags kept. The first synthetic POI is pinned: a landmark at the
/// concourse's centre that claims its room before anything else.
fn dense_scene() -> (Scene, Vec<Poi>, usize) {
    let package = open_station(&StationOptions::v1_2());
    let mut assets = SceneAssets::from_package(&package, &SceneOptions::default()).expect("scene assets");
    let mut pois = dense_concourse(&assets);
    let b = assets.floors[CONCOURSE].bounds;
    pois[0].source.position = vec3((b.min.x + b.max.x) * 0.5, assets.floors[CONCOURSE].y, (b.min.z + b.max.z) * 0.5);
    pois[0].source.tier = 0;
    pois[0].source.priority = PINNED_PRIORITY;
    assets.labels.retain(|l| matches!(l.kind, LabelKind::Floor(_)));
    let first = assets.labels.len();
    assets.labels.extend(pois.iter().map(|p| p.source));
    let mut scene = Scene::new(Arc::new(assets), W, H);
    assert!(scene.set_active_floor(CONCOURSE));
    (scene, pois, first)
}

#[derive(Debug, Clone, Copy)]
enum Trajectory {
    Pan,
    Pinch,
    Heading,
    Tilt,
}

impl Trajectory {
    const ALL: [Self; 4] = [Self::Pan, Self::Pinch, Self::Heading, Self::Tilt];

    fn name(self) -> &'static str {
        match self {
            Self::Pan => "pan 400 pt/s (2D)",
            Self::Pinch => "pinch 2x/s across bands (2D)",
            Self::Heading => "heading-follow 90°/s (3D)",
            Self::Tilt => "tilt sweep (3D)",
        }
    }

    fn setup(self, scene: &mut Scene) {
        let mode = match self {
            Self::Pan | Self::Pinch => ViewMode::Plan2d,
            Self::Heading | Self::Tilt => ViewMode::Oblique3d,
        };
        scene.set_mode(mode);
        scene.frame_station();
        scene.settle();
        if matches!(self, Self::Pan | Self::Heading | Self::Tilt) {
            // A close view, every tier on show: the densest case.
            scene.camera_mut().zoom_by(0.35);
            scene.settle();
        }
    }

    fn step(self, scene: &mut Scene, frame: usize) {
        let t = frame as f32 * DT;
        let camera = scene.camera_mut();
        match self {
            Self::Pan => {
                let heading = TAU * t / 2.5;
                let step = 400.0 * DT;
                camera.pan_points(step * heading.cos(), step * heading.sin());
            }
            Self::Pinch => {
                // 2x per second, in for five seconds and out for five: the clamps at either end hold the span.
                let factor = if t < 5.0 { 2f32.powf(DT) } else { 0.5f32.powf(DT) };
                camera.gesture(W as f32 * 0.5, H as f32 * 0.5, 0.0, 0.0, factor, 0.0, 0.0);
            }
            Self::Heading => {
                let rig = camera.rig();
                camera.follow(Some(rig.x), Some(rig.n), Some(0.5 * PI * t));
            }
            Self::Tilt => {
                // One full sweep each way every five seconds.
                let rate = 1.4 / 2.5 * if (t % 5.0) < 2.5 { 1.0 } else { -1.0 };
                camera.gesture(W as f32 * 0.5, H as f32 * 0.5, 0.0, 0.0, 1.0, 0.0, rate * DT);
            }
        }
        scene.tick(DT);
    }
}

/// What one trajectory measured.
#[derive(Debug, Default)]
struct Stability {
    /// State changes per label over the ten seconds: max, and mean over labels ever drawn.
    max_flips: usize,
    mean_flips: f64,
    /// Changes that undo themselves within 500 ms, all labels together.
    bounces: usize,
    /// Labels with at least one bounce.
    bouncing_labels: usize,
    /// Labels drawn per frame.
    min_drawn: usize,
    max_drawn: usize,
    mean_drawn: f64,
    /// Frames in which the pinned label's anchor was on show.
    pinned_frames: usize,
    /// Metres per point, closest and widest, over the run.
    mpp: [f32; 2],
    /// The label that changed state most often.
    worst: String,
}

/// Boxes overlap when they share more than a rounding of area.
fn overlaps(a: &VisibleLabel, b: &VisibleLabel, [w, h]: [f32; 2]) -> bool {
    const TOUCH: f32 = 1e-2;
    (a.x - b.x).abs() < w - TOUCH && (a.y - b.y).abs() < h - TOUCH
}

fn replay(trajectory: Trajectory) -> Stability {
    let (mut scene, pois, first) = dense_scene();
    let options = LabelOptions { pinned: Some(pois[0].source.kind), ..LabelOptions::default() };
    let pinned = first as u32;
    trajectory.setup(&mut scene);
    let sources = scene.assets().labels.len();
    let (mut scratch, mut out) = (LabelScratch::default(), Vec::new());
    let [bw, bh] = options.box_pt;
    // Non-overlapping boxes centred on screen fit in the screen grown by half a box on every side.
    let capacity = ((W as f32 + bw) * (H as f32 + bh) / (bw * bh)).floor() as usize;
    let mut shown = vec![false; sources];
    let mut flips = vec![0usize; sources];
    let mut last_flip = vec![None::<usize>; sources];
    let mut ever = vec![false; sources];
    let mut stats = Stability { min_drawn: usize::MAX, mpp: [f32::INFINITY, 0.0], ..Stability::default() };
    let mut bounced = vec![false; sources];
    let mut drawn_total = 0usize;

    for frame in 0..FRAMES {
        trajectory.step(&mut scene, frame);
        let rig = scene.camera().rig();
        assert!(
            [rig.x, rig.n, rig.y_m, rig.span, rig.azimuth, rig.tilt, rig.lens].iter().all(|v| v.is_finite()),
            "{}: frame {frame}: the camera left finite space: {rig:?}",
            trajectory.name()
        );
        let mpp = scene.camera().snapshot(scene.explode()).metres_per_point();
        stats.mpp = [stats.mpp[0].min(mpp), stats.mpp[1].max(mpp)];
        scene.visible_labels(&options, &mut scratch, &mut out);

        // Invariants.
        assert!(out.len() <= capacity, "{}: frame {frame}: {} labels cannot fit without overlap", trajectory.name(), out.len());
        for (i, a) in out.iter().enumerate() {
            assert!(a.x.is_finite() && a.y.is_finite() && a.depth.is_finite(), "{}: frame {frame}: label {} is not finite: {a:?}", trajectory.name(), a.source);
            assert!((a.source as usize) < sources);
            for b in &out[i + 1..] {
                assert!(!overlaps(a, b, options.box_pt), "{}: frame {frame}: claimed boxes overlap: {a:?} and {b:?}", trajectory.name());
            }
        }
        let anchors = scene.labels(&options);
        let p = anchors[pinned as usize];
        let free = scene.camera().snapshot(scene.explode()).free_area();
        let on_show = !p.occluded
            && scene.is_floor_shown(CONCOURSE)
            && (0.0..=1.0).contains(&p.depth)
            && p.x >= free[0]
            && p.x <= free[2]
            && p.y >= free[1]
            && p.y <= free[3];
        if on_show {
            stats.pinned_frames += 1;
            assert!(
                out.iter().any(|l| l.source == pinned),
                "{}: frame {frame}: the pinned label is on show at ({:.1}, {:.1}) but not drawn",
                trajectory.name(),
                p.x,
                p.y
            );
        }

        // Stability.
        let mut now = vec![false; sources];
        out.iter().for_each(|l| now[l.source as usize] = true);
        for i in 0..sources {
            ever[i] |= now[i];
            if frame > 0 && now[i] != shown[i] {
                flips[i] += 1;
                if last_flip[i].is_some_and(|at| frame - at <= BOUNCE_FRAMES) {
                    stats.bounces += 1;
                    bounced[i] = true;
                }
                last_flip[i] = Some(frame);
            }
        }
        shown = now;
        stats.min_drawn = stats.min_drawn.min(out.len());
        stats.max_drawn = stats.max_drawn.max(out.len());
        drawn_total += out.len();
    }

    let drawn: Vec<usize> = (0..sources).filter(|&i| ever[i]).collect();
    stats.max_flips = flips.iter().copied().max().unwrap_or(0);
    stats.mean_flips = drawn.iter().map(|&i| flips[i]).sum::<usize>() as f64 / drawn.len().max(1) as f64;
    stats.bouncing_labels = bounced.iter().filter(|&&b| b).count();
    stats.mean_drawn = drawn_total as f64 / FRAMES as f64;
    let worst = (0..sources).max_by_key(|&i| flips[i]).unwrap_or(0);
    stats.worst = worst.checked_sub(first).map_or_else(|| format!("floor tag {worst}"), |p| pois[p].name.clone());
    stats
}

/// Regression ceilings: the baseline when this harness landed, with headroom.
/// `PR-F17` replaces them with 1 change per label per 10 s and 0 bounces.
struct Ceiling {
    max_flips: usize,
    bounces: usize,
}

fn ceiling(trajectory: Trajectory) -> Ceiling {
    match trajectory {
        // Measured: 32 and 354.
        Trajectory::Pan => Ceiling { max_flips: 48, bounces: 530 },
        // Measured: 16 and 357.
        Trajectory::Pinch => Ceiling { max_flips: 24, bounces: 540 },
        // Measured: 31 and 864.
        Trajectory::Heading => Ceiling { max_flips: 48, bounces: 1_300 },
        // Measured: 28 and 265.
        Trajectory::Tilt => Ceiling { max_flips: 42, bounces: 400 },
    }
}

#[test]
fn the_dense_concourse_is_mixed_and_dense() {
    let (scene, pois, first) = dense_scene();
    assert_eq!(scene.assets().labels.len() - first, POIS);
    const { assert!(POIS >= 400) };
    let ja = pois.iter().filter(|p| !p.name.is_ascii()).count();
    assert!(ja >= POIS / 3 && POIS - ja >= POIS / 3, "{ja} of {POIS} named in Japanese");
    for tier in 0..=2u8 {
        assert!(pois.iter().filter(|p| p.source.tier == tier).count() >= POIS / 10, "tier {tier} is represented");
    }
}

#[test]
fn labels_hold_their_invariants_and_report_stability_under_scripted_motion() {
    println!();
    println!("| trajectory (600 frames, 10 s) | m/pt min – max | labels drawn min / mean / max | pinned on show | max changes / label / 10 s | mean changes / label / 10 s | A→B→A < 500 ms | labels bouncing | most changes |");
    println!("|---|---|---|---|---|---|---|---|---|");
    let mut breaches = Vec::new();
    for trajectory in Trajectory::ALL {
        let s = replay(trajectory);
        println!(
            "| {} | {:.3} – {:.3} | {} / {:.1} / {} | {} frames | {} | {:.2} | {} | {} | {} |",
            trajectory.name(),
            s.mpp[0],
            s.mpp[1],
            s.min_drawn,
            s.mean_drawn,
            s.max_drawn,
            s.pinned_frames,
            s.max_flips,
            s.mean_flips,
            s.bounces,
            s.bouncing_labels,
            s.worst
        );
        assert!(s.max_drawn > 0, "{}: no label was ever drawn", trajectory.name());
        if let Trajectory::Pinch = trajectory {
            let bands = LabelOptions::default();
            assert!(s.mpp[0] <= bands.tier2_max_mpp && s.mpp[1] > bands.tier1_max_mpp, "the pinch crosses every tier band: {:?}", s.mpp);
        }
        assert!(s.pinned_frames > 0, "{}: the pinned label was never on show, so its invariant was not exercised", trajectory.name());
        let c = ceiling(trajectory);
        if s.max_flips > c.max_flips || s.bounces > c.bounces {
            breaches.push(format!(
                "{}: {} changes for one label (ceiling {}), {} bounces (ceiling {})",
                trajectory.name(),
                s.max_flips,
                c.max_flips,
                s.bounces,
                c.bounces
            ));
        }
    }
    assert!(breaches.is_empty(), "label stability regressed past its baseline: {breaches:#?}");
}
