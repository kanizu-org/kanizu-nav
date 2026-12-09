//! Kanizu background maps: the 3D streetscape (`3d/context_ground.glb`) and
//! the 2D background plan (`context/plan.geojson`), against the synthetic
//! station's clean-room fixtures.

use std::sync::Arc;

use knz_core::testkit::Fixture;
use knz_core::LoadedPackage;
use knz_scene::math::{Aabb, Frustum};
use knz_scene::plan::{build_storey_plan, ink_table, FloorPlan, Ink, OutdoorSurfaceKind, CONTEXT_RECEDED_CLARITY, NO_UNIT};
use knz_scene::scene::{GROUND_RECEDE_DARK, GROUND_RECEDE_LIGHT};
use knz_scene::testkit::{nodes, plan_route, synthetic_station, StationOptions, GROUND_TILES};
use knz_scene::{CutawayMode, FrameSnapshot, PlanPalette, Scene, SceneAssets, SceneOptions, Theme, ViewMode};

const B1: usize = 0;
const F1: usize = 1;
const F2: usize = 2;

fn with_ground() -> StationOptions {
    StationOptions { ground: true, ..StationOptions::v1_2() }
}

fn open(fixture: Fixture) -> Arc<LoadedPackage> {
    Arc::new(LoadedPackage::from_vec(fixture.build(), &knz_core::OpenOptions::default()).expect("station opens"))
}

fn station(options: &StationOptions) -> Arc<LoadedPackage> {
    open(synthetic_station(options))
}

fn assets(pkg: &LoadedPackage) -> Arc<SceneAssets> {
    Arc::new(SceneAssets::from_package(pkg, &SceneOptions::default()).expect("scene assets"))
}

/// The shell (with any background underlay) as Stage 0 builds it with 1F active.
fn shell(pkg: &LoadedPackage) -> FloorPlan {
    let floors = SceneAssets::from_package(pkg, &SceneOptions { plans: false, ..SceneOptions::default() }).expect("assets").floors;
    build_storey_plan(pkg, &floors[F1], true).expect("plan").1.expect("shell")
}

fn ink_of(plan: &FloorPlan, vertex: u32) -> Ink {
    Ink::ALL[usize::from(plan.vertices[vertex as usize].ink)]
}

/// Plan area of the underlay triangles painted with `ink`, square metres.
fn area(plan: &FloorPlan, ink: Ink) -> f32 {
    plan.indices[..plan.underlay_indices as usize]
        .chunks_exact(3)
        .filter(|t| ink_of(plan, t[0]) == ink)
        .map(|t| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| plan.vertices[i as usize].position);
            ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0
        })
        .sum()
}

fn scene(assets: &Arc<SceneAssets>, mode: ViewMode, floor: usize, cutaway: CutawayMode) -> Scene {
    let mut scene = Scene::new(assets.clone(), 1280, 800);
    scene.set_cutaway_mode(cutaway);
    scene.set_mode(mode);
    scene.set_active_floor(floor);
    scene.frame_station();
    scene.settle();
    scene
}

fn ground_items(assets: &SceneAssets, frame: &FrameSnapshot) -> Vec<knz_scene::DrawItem> {
    frame.opaque.iter().chain(&frame.ghost).chain(&frame.glass).filter(|d| assets.ground_meshes.contains(&d.mesh)).copied().collect()
}

// ── 2D: `context/plan.geojson` ────────────────────────────────────────────

#[test]
fn every_surface_kind_is_painted_under_the_shell_and_nothing_else_is() {
    let pkg = station(&with_ground());
    let shell = shell(&pkg);
    assert!(shell.has_underlay());
    let under = shell.underlay_indices as usize;
    let underlay_inks: std::collections::BTreeSet<usize> = shell.indices[..under].iter().map(|&i| ink_of(&shell, i) as usize).collect();
    let expected: std::collections::BTreeSet<usize> = OutdoorSurfaceKind::ALL.iter().map(|k| k.fill() as usize).collect();
    assert_eq!(underlay_inks, expected, "one fill per surface kind, the `kind` alias included");
    // The shell's own fills follow, untouched by the background.
    assert!(shell.indices[under..].iter().all(|&i| !ink_of(&shell, i).is_context()));
    assert!(shell.vertices.iter().filter(|v| Ink::ALL[usize::from(v.ink)].is_context()).all(|v| v.unit == NO_UNIT), "the background is never pickable");
    // Hairlines edge only decks, hatches and neighbouring buildings, and lead the segments.
    let lines = &shell.segments[..shell.underlay_segments as usize];
    let line_inks: std::collections::BTreeSet<u16> = lines.iter().map(|s| s.ink).collect();
    assert_eq!(line_inks, [Ink::ContextDeckLine, Ink::ContextHatchLine, Ink::ContextBuildingLine].map(|i| i as u16).into_iter().collect());
    assert!(shell.segments[shell.underlay_segments as usize..].iter().all(|s| !Ink::ALL[usize::from(s.ink)].is_context()));
    assert!(shell.detail_segment_start >= shell.underlay_segments);
}

#[test]
fn surfaces_paint_by_rank_with_decks_over_the_street() {
    let shell = shell(&station(&with_ground()));
    let rank = |ink: Ink| OutdoorSurfaceKind::ALL.iter().find(|k| k.fill() == ink).map(|k| k.rank()).expect("a surface ink");
    let order: Vec<(bool, usize)> = shell.indices[..shell.underlay_indices as usize]
        .chunks_exact(3)
        .map(|t| {
            let ink = ink_of(&shell, t[0]);
            (ink == Ink::ContextPedestrianDeck, rank(ink))
        })
        .collect();
    assert!(order.windows(2).all(|w| w[0] <= w[1]), "street level by rank, then the deck one storey up");
    assert_eq!(order.last().map(|o| o.0), Some(true));
}

#[test]
fn holes_stay_open_and_multipolygons_fill_every_part() {
    let shell = shell(&station(&with_ground()));
    // The plaza: 26 m by 88 m with an 8 m by 10 m hole.
    let plaza = area(&shell, Ink::ContextPlaza);
    assert!((plaza - (26.0 * 88.0 - 80.0)).abs() < 25.0, "plaza {plaza}");
    // The green: 70 m square and 40 m by 50 m.
    let green = area(&shell, Ink::ContextGreen);
    assert!((green - (4900.0 + 2000.0)).abs() < 70.0, "green {green}");
}

#[test]
fn the_background_never_widens_the_station_footprint() {
    let plain = shell(&station(&StationOptions::v1_2()));
    let grounded = shell(&station(&with_ground()));
    assert!(!plain.has_underlay());
    assert_eq!(grounded.bounds, plain.bounds);
    assert_eq!(grounded.slab_hull, plain.slab_hull);
    assert_eq!(grounded.slab_mask(), plain.slab_mask());
    assert_eq!(grounded.units, plain.units);
    // Stage 0 seeds framing from the shell: the same station bounds either way.
    let stage0 = |pkg: &LoadedPackage| SceneAssets::stage0_from_package(pkg, None, &SceneOptions::default()).expect("stage 0").0.bounds;
    assert_eq!(stage0(&station(&with_ground())), stage0(&station(&StationOptions::v1_2())));
}

#[test]
fn the_plan_is_found_at_its_conventional_path_when_entries_omit_it() {
    let mut fixture = synthetic_station(&with_ground());
    fixture.manifest["entries"].as_object_mut().expect("entries").remove("context_plan_geojson");
    let pkg = open(fixture);
    assert_eq!(pkg.context_plan_path(), Some("context/plan.geojson"));
    assert_eq!(shell(&pkg).underlay_indices, shell(&station(&with_ground())).underlay_indices);
}

#[test]
fn a_missing_or_unreadable_plan_costs_the_background_only() {
    // Named but not packed.
    let mut fixture = synthetic_station(&with_ground());
    fixture.manifest["entries"]["context_plan_geojson"] = "context/elsewhere.geojson".into();
    let pkg = open(fixture);
    assert_eq!(pkg.context_plan_path(), None);
    let plain = shell(&station(&StationOptions::v1_2()));
    assert_eq!(shell(&pkg).geometry_hash(), plain.geometry_hash());
    // Packed but malformed.
    let mut fixture = synthetic_station(&with_ground());
    fixture.texts.iter_mut().find(|(n, _)| n == "context/plan.geojson").expect("packed").1 = br#"{"type":"FeatureCollection","features":[{"#.to_vec();
    assert_eq!(shell(&open(fixture)).geometry_hash(), plain.geometry_hash());
}

#[test]
fn the_background_recedes_off_street_level_and_keeps_full_clarity_on_it() {
    let assets = assets(&station(&with_ground()));
    for theme in [Theme::STA_NAVI, Theme::STA_NAVI_DARK] {
        let mut scene = scene(&assets, ViewMode::Plan2d, F1, CutawayMode::SingleFloor);
        scene.set_theme(theme);
        let street = scene.snapshot().plan.expect("plan");
        assert!(street.draw_shell);
        assert_eq!(street.context_clarity, 1.0);
        assert_eq!(street.inks, ink_table(&theme.plan));
        for floor in [B1, F2] {
            scene.set_active_floor(floor);
            scene.settle();
            let off = scene.snapshot().plan.expect("plan");
            assert_eq!(off.context_clarity, CONTEXT_RECEDED_CLARITY);
            for ink in Ink::ALL {
                let (full, receded) = (street.inks[ink as usize], off.inks[ink as usize]);
                if ink.is_context() {
                    for c in 0..3 {
                        let want = theme.backdrop[c] + (full[c] - theme.backdrop[c]) * CONTEXT_RECEDED_CLARITY;
                        assert!((receded[c] - want).abs() < 1e-6, "{ink:?} blends towards the backdrop");
                    }
                } else {
                    assert_eq!(receded, full, "{ink:?} is an indoor ink");
                }
            }
        }
    }
    assert_ne!(PlanPalette::LIGHT.context, PlanPalette::DARK.context);
}

#[test]
fn the_dark_background_uses_the_shared_kanizu_tokens() {
    let dark = ink_table(&PlanPalette::DARK);
    let srgb = |rgb: u32| knz_scene::palette::Srgb(rgb).linear();
    for (ink, rgb) in [
        (Ink::ContextOpenParcel, 0x1e2430),
        (Ink::ContextCarriageway, 0x222936),
        (Ink::ContextIntersection, 0x1d232f),
        (Ink::ContextSharedRoad, 0x27303f),
        (Ink::ContextIsland, 0x2c3647),
        (Ink::ContextSidewalk, 0x313c4f),
        (Ink::ContextPlaza, 0x364257),
        (Ink::ContextPedestrianDeck, 0x3a475e),
        (Ink::ContextDeckLine, 0x5a6b88),
        (Ink::ContextCrosswalk, 0x62708a),
        (Ink::ContextGreen, 0x1b4a45),
        (Ink::ContextWater, 0x163352),
        (Ink::ContextSubwayHatch, 0x264552),
        (Ink::ContextRailCorridor, 0x29303e),
        (Ink::ContextHatchLine, 0x4fb3bd),
        (Ink::ContextNeighborBuilding, 0x2d384c),
        (Ink::ContextBuildingLine, 0x4e5e7a),
    ] {
        assert_eq!(dark[ink as usize][..3], srgb(rgb), "{ink:?}");
    }
}

// ── 3D: `3d/context_ground.glb` ───────────────────────────────────────────

#[test]
fn ground_chunks_load_apart_from_every_storey() {
    let pkg = station(&with_ground());
    let grounded = assets(&pkg);
    let plain = assets(&station(&StationOptions::v1_2()));
    assert!(grounded.ground_meshes.len() >= GROUND_TILES.len());
    assert!(plain.ground_meshes.is_empty());
    for floor in &grounded.floors {
        assert!(!floor.meshes.clone().any(|m| grounded.ground_meshes.contains(&m)));
        assert!(!floor.context.iter().any(|m| grounded.ground_meshes.contains(m)));
    }
    assert!(!grounded.context_meshes.clone().any(|m| grounded.ground_meshes.contains(&m)));
    // `slab_mask_excluded`: storeys' slabs, slab bounds and hulls are the plain station's.
    assert_eq!(grounded.bounds, plain.bounds, "framing fits the station, not the streets");
    for (g, p) in grounded.floors.iter().zip(&plain.floors) {
        assert_eq!((g.slab_bounds, g.bounds, g.slab_hull), (p.slab_bounds, p.bounds, p.slab_hull), "{}", g.short_name);
        assert_eq!(g.slab, p.slab, "{}", g.short_name);
    }
    let mut ground = Aabb::EMPTY;
    grounded.ground_meshes.clone().for_each(|m| ground.union(&grounded.meshes[m as usize].bounds));
    assert!(ground.max.x - ground.min.x > 390.0 && ground.min.x < grounded.bounds.min.x - 100.0);
    assert_eq!(pkg.manifest().context_ground.as_ref().map(|g| g.chunks.len()), Some(GROUND_TILES.len()));
}

#[test]
fn staged_loading_places_the_ground_without_moving_the_bounds() {
    let staged = |options: &StationOptions| {
        let pkg = station(options);
        let (mut staged, _, _) = SceneAssets::stage0_from_package(&pkg, None, &SceneOptions::default()).expect("stage 0");
        let floors = staged.floors.clone();
        let decoded = SceneAssets::decode_context_3d(&pkg, &floors, &staged.palette).expect("decode").expect("context");
        let (ground, chunks) = (decoded.ground.len(), decoded.chunk_slices().iter().map(|s| s.len()).sum::<usize>());
        let range = staged.apply_context_3d(decoded);
        assert_eq!(range.len(), chunks);
        assert_eq!(staged.ground_meshes.len(), ground);
        assert_eq!(staged.ground_meshes.end, range.end);
        staged
    };
    let (grounded, plain) = (staged(&with_ground()), staged(&StationOptions::v1_2()));
    assert!(grounded.ground_meshes.len() >= GROUND_TILES.len() && plain.ground_meshes.is_empty());
    assert_eq!(grounded.bounds, plain.bounds);
    assert_eq!(grounded.context_meshes, plain.context_meshes);
    // Without either context file, nothing is decoded.
    let bare = station(&StationOptions { context: false, ..StationOptions::v1_2() });
    let floors = SceneAssets::stage0_from_package(&bare, None, &SceneOptions::default()).expect("stage 0").0.floors;
    assert!(SceneAssets::decode_context_3d(&bare, &floors, &Default::default()).expect("decode").is_none());
    // The streetscape alone still loads.
    let ground_only = station(&StationOptions { context: false, ..with_ground() });
    let floors = SceneAssets::stage0_from_package(&ground_only, None, &SceneOptions::default()).expect("stage 0").0.floors;
    let decoded = SceneAssets::decode_context_3d(&ground_only, &floors, &Default::default()).expect("decode").expect("ground");
    assert!(decoded.parts.is_empty() && decoded.ground.len() >= GROUND_TILES.len());
}

#[test]
fn the_ground_is_culled_chunk_by_chunk() {
    let assets = assets(&station(&with_ground()));
    let mut scene = scene(&assets, ViewMode::Oblique3d, F1, CutawayMode::SingleFloor);
    let mut culled_any = false;
    for _ in 0..4 {
        let frame = scene.snapshot();
        let frustum = Frustum::from_view_proj(&frame.camera.view_proj);
        let drawn: Vec<u32> = ground_items(&assets, &frame).iter().map(|d| d.mesh).collect();
        for mesh in assets.ground_meshes.clone() {
            let visible = frustum.intersects(&assets.meshes[mesh as usize].bounds);
            assert_eq!(drawn.contains(&mesh), visible, "chunk {mesh}");
            culled_any |= !visible;
        }
        // Zoom into the south-east corner of the view.
        scene.gesture(1200.0, 760.0, 0.0, 0.0, 2.5, 0.0, 0.0);
        scene.settle();
    }
    assert!(culled_any, "zoomed in, some chunk falls outside the view");
}

#[test]
fn the_ground_draws_muted_at_street_level_as_receded_context() {
    let assets = assets(&station(&with_ground()));
    for (theme, recede) in [(Theme::STA_NAVI, GROUND_RECEDE_LIGHT), (Theme::STA_NAVI_DARK, GROUND_RECEDE_DARK)] {
        let mut scene = scene(&assets, ViewMode::Oblique3d, F1, CutawayMode::SingleFloor);
        scene.set_theme(theme);
        let frame = scene.snapshot();
        let items = ground_items(&assets, &frame);
        assert!(!items.is_empty());
        for item in &items {
            assert!(item.rail && item.opacity == 1.0 && item.highlight_feature == knz_scene::scene::NO_HIGHLIGHT);
            assert_eq!(item.recede, recede);
            assert_eq!(item.slab_y, knz_scene::scene::NO_SLAB);
        }
        assert!(frame.opaque.iter().any(|d| assets.ground_meshes.contains(&d.mesh)), "opaque, never a ghost layer");
        // The PiP cutaway never carries it.
        assert!(!frame.pip.opaque.iter().chain(&frame.pip.opaque_cutback).chain(&frame.pip.glass).any(|d| assets.ground_meshes.contains(&d.mesh)));
    }
}

#[test]
fn the_ground_follows_the_street_level_storey_when_exploded() {
    // A datum 3 m under the street, so exploding moves street level.
    let mut fixture = synthetic_station(&with_ground());
    fixture.manifest["anchor"]["elev_m"] = (-3.0).into();
    let assets = assets(&open(fixture));
    let mut scene = scene(&assets, ViewMode::Oblique3d, F2, CutawayMode::Stack);
    scene.set_explode(2.0);
    scene.settle();
    let frame = scene.snapshot();
    let offset = frame.floors[F1].y_offset;
    assert!(offset.abs() > 0.5, "exploded, street level moves: {offset}");
    let items = ground_items(&assets, &frame);
    assert!(!items.is_empty());
    for item in items {
        let lift = item.model.0[13] - assets.meshes[item.mesh as usize].model.0[13];
        assert!((lift - offset).abs() < 1e-3, "anchored to the street storey's slab: {lift} vs {offset}");
        assert!(item.recede >= frame.floors[F1].recede.max(GROUND_RECEDE_LIGHT) - 1e-6);
    }
}

#[test]
fn a_basement_on_its_own_is_never_covered_by_the_street() {
    let assets = assets(&station(&with_ground()));
    let drawn = |floor, cutaway| !ground_items(&assets, &scene(&assets, ViewMode::Oblique3d, floor, cutaway).snapshot()).is_empty();
    assert!(!drawn(B1, CutawayMode::SingleFloor), "B1F alone");
    assert!(!drawn(B1, CutawayMode::Stack), "B1F with the storeys above cut away");
    assert!(drawn(F1, CutawayMode::SingleFloor));
    assert!(drawn(F2, CutawayMode::SingleFloor));
    assert!(drawn(F1, CutawayMode::Stack));

    // A basement-only station: every storey below ground, so no street to draw.
    let mut sunk = SceneAssets::from_package(&station(&with_ground()), &SceneOptions::default()).expect("scene assets");
    let deepest = sunk.floors.iter().map(|f| f.ordinal).max().expect("floors") + 1;
    sunk.floors.iter_mut().for_each(|f| f.ordinal -= deepest);
    let sunk = Arc::new(sunk);
    assert!(sunk.street_floor().is_none() && !sunk.ground_meshes.is_empty());
    for floor in 0..sunk.floors.len() {
        for cutaway in [CutawayMode::SingleFloor, CutawayMode::Stack] {
            assert!(ground_items(&sunk, &scene(&sunk, ViewMode::Oblique3d, floor, cutaway).snapshot()).is_empty(), "storey {floor} {cutaway:?}");
        }
    }
}

#[test]
fn a_basement_route_to_the_street_never_buries_the_basement() {
    // B1F -> 1F exit to the street: RouteStack shows 1F above the active B1F,
    // and StackGhost keeps the storeys above as a translucent layer. In both
    // the streetscape stays away while B1F is active.
    let pkg = station(&with_ground());
    let assets = assets(&pkg);
    let route = plan_route(&pkg, nodes::PLATFORM_B1, nodes::ENTRANCE);
    for cutaway in [CutawayMode::RouteStack, CutawayMode::StackGhost, CutawayMode::Stack, CutawayMode::SingleFloor] {
        let mut scene = scene(&assets, ViewMode::Oblique3d, B1, cutaway);
        scene.set_route(Some(route.clone()));
        scene.settle();
        if cutaway == CutawayMode::RouteStack {
            assert!(scene.is_floor_shown(F1), "the route's 1F is on show");
        }
        assert!(ground_items(&assets, &scene.snapshot()).is_empty(), "{cutaway:?} with B1F active");
        // Up at the street the same route draws the streetscape again.
        scene.set_active_floor(F1);
        scene.settle();
        assert!(!ground_items(&assets, &scene.snapshot()).is_empty(), "{cutaway:?} with 1F active");
    }
}

#[test]
fn the_streetscape_fades_in_with_the_tilt_out_of_plan_view() {
    let assets = assets(&station(&with_ground()));
    let mut scene = scene(&assets, ViewMode::Plan2d, F1, CutawayMode::SingleFloor);
    scene.set_mode(ViewMode::Oblique3d);
    let mut seen_ghosted = false;
    for _ in 0..240 {
        scene.tick(1.0 / 60.0);
        let frame = scene.snapshot();
        let ground: Vec<_> = frame.ghost.iter().chain(&frame.opaque).filter(|d| assets.ground_meshes.contains(&d.mesh)).collect();
        if ground.is_empty() {
            continue;
        }
        // Mid-tilt it rides with the ghosted floors, never ahead of them as an opaque slab.
        if frame.ghost.iter().any(|d| assets.ground_meshes.contains(&d.mesh)) {
            seen_ghosted = true;
            assert!(ground.iter().all(|d| d.opacity < 1.0));
            assert!(frame.opaque.iter().all(|d| !assets.ground_meshes.contains(&d.mesh)));
        }
    }
    assert!(seen_ghosted, "the streetscape faded in rather than popping in");
    let settled = scene.snapshot();
    assert!(settled.opaque.iter().any(|d| assets.ground_meshes.contains(&d.mesh)), "opaque once the tilt settles");
}

#[test]
fn plan_view_draws_the_background_plan_not_the_streetscape() {
    let assets = assets(&station(&with_ground()));
    let frame = scene(&assets, ViewMode::Plan2d, F1, CutawayMode::SingleFloor).snapshot();
    assert!(ground_items(&assets, &frame).is_empty());
    assert!(frame.plan.as_ref().is_some_and(|p| p.draw_shell));
    assert!(assets.plans.shell.has_underlay());
}

#[test]
fn picking_never_lands_on_the_ground() {
    let grounded = assets(&station(&with_ground()));
    let plain = assets(&station(&StationOptions::v1_2()));
    for mode in [ViewMode::Oblique3d, ViewMode::Plan2d] {
        let (a, b) = (scene(&grounded, mode, F1, CutawayMode::SingleFloor), scene(&plain, mode, F1, CutawayMode::SingleFloor));
        for y in (0..800).step_by(40) {
            for x in (0..1280).step_by(40) {
                let (x, y) = (x as f32, y as f32);
                assert_eq!(a.pick(x, y), b.pick(x, y), "{mode:?} at ({x}, {y})");
            }
        }
    }
}

#[test]
fn a_package_without_background_maps_draws_as_before() {
    let assets = assets(&station(&StationOptions::v1_2()));
    assert!(assets.ground_meshes.is_empty() && assets.building_meshes.is_empty() && !assets.plans.shell.has_underlay());
    for mode in [ViewMode::Oblique3d, ViewMode::Plan2d] {
        let frame = scene(&assets, mode, F1, CutawayMode::SingleFloor).snapshot();
        assert!(ground_items(&assets, &frame).is_empty());
        assert!(frame.buildings.is_empty());
        assert_eq!(frame.haze_outer_half, [0.0, 0.0]);
        if let Some(plan) = frame.plan {
            assert_eq!(plan.inks, ink_table(&PlanPalette::LIGHT));
        }
    }
}

// ── Rising LOD1 neighbor buildings + radial distance haze (PR-BG1b) ───────

fn strip_building_heights(fixture: &mut Fixture) {
    let (_, bytes) = fixture.texts.iter_mut().find(|(n, _)| n == "context/plan.geojson").expect("context plan");
    let mut doc: serde_json::Value = serde_json::from_slice(bytes).expect("json");
    for feat in doc["features"].as_array_mut().expect("features") {
        if let Some(props) = feat["properties"].as_object_mut() {
            props.remove("height_m");
            props.remove("base_z_m");
        }
    }
    *bytes = serde_json::to_vec(&doc).expect("re-encode");
}

#[test]
fn rising_buildings_extrude_apart_from_slab_bounds_pick_and_pip() {
    let pkg = station(&with_ground());
    let grounded = assets(&pkg);
    let plain = assets(&station(&StationOptions::v1_2()));
    assert!(!grounded.building_meshes.is_empty(), "synthetic context plan carries LOD1 heights");
    assert!(plain.building_meshes.is_empty());
    for floor in &grounded.floors {
        assert!(!floor.meshes.clone().any(|m| grounded.building_meshes.contains(&m)));
        assert!(!floor.context.iter().any(|m| grounded.building_meshes.contains(m)));
    }
    assert!(!grounded.context_meshes.clone().any(|m| grounded.building_meshes.contains(&m)));
    assert!(!grounded.ground_meshes.clone().any(|m| grounded.building_meshes.contains(&m)));
    assert_eq!(grounded.bounds, plain.bounds, "buildings never widen station framing bounds");
    for (g, p) in grounded.floors.iter().zip(&plain.floors) {
        assert_eq!((g.slab_bounds, g.bounds, g.slab_hull), (p.slab_bounds, p.bounds, p.slab_hull));
        assert_eq!(g.slab, p.slab);
    }

    // Active PiP cutaway must never include surrounding buildings.
    let route = plan_route(&pkg, nodes::PLATFORM_B1, nodes::ENTRANCE);
    let mut s = scene(&grounded, ViewMode::Oblique3d, F1, CutawayMode::SingleFloor);
    s.set_route(Some(route));
    s.set_pip_config(knz_scene::PipConfig { enabled: true, rect_pt: [16.0, 16.0, 260.0, 200.0], corner_radius_pt: 12.0, ..knz_scene::PipConfig::default() });
    s.settle();
    let frame = s.snapshot();
    assert!(!frame.buildings.is_empty());
    assert!(!frame.pip.opaque.iter().chain(&frame.pip.opaque_cutback).chain(&frame.pip.glass).any(|d| grounded.building_meshes.contains(&d.mesh)));
}

#[test]
fn older_bundle_without_building_heights_stays_2d_only_without_errors() {
    let mut fixture = synthetic_station(&with_ground());
    strip_building_heights(&mut fixture);
    let pkg = open(fixture);
    let loaded = assets(&pkg);
    assert!(loaded.building_meshes.is_empty(), "missing height_m gracefully skips 3D extrusion");
    assert!(loaded.plans.shell.has_underlay(), "2D footprints remain intact");
    assert!(loaded.warnings.is_empty(), "warnings: {:?}", loaded.warnings);
    let frame = scene(&loaded, ViewMode::Oblique3d, F1, CutawayMode::SingleFloor).snapshot();
    assert!(frame.buildings.is_empty());
}

#[test]
fn building_rise_follows_tilt_and_snaps_under_reduced_motion() {
    let assets = assets(&station(&with_ground()));
    let mut s = scene(&assets, ViewMode::Plan2d, F1, CutawayMode::SingleFloor);
    let flat = s.snapshot();
    assert_eq!(flat.building_rise, 0.0);
    assert!(flat.buildings.is_empty());

    s.set_mode(ViewMode::Oblique3d);
    let mut saw_mid_rise = false;
    let mut prev_rise = 0.0f32;
    for _ in 0..240 {
        s.tick(1.0 / 60.0);
        let f = s.snapshot();
        assert!(f.building_rise >= prev_rise - 1e-5, "monotonic rise: {} < {}", f.building_rise, prev_rise);
        if f.building_rise > 0.05 && f.building_rise < 0.95 {
            saw_mid_rise = true;
            assert!(!f.buildings.is_empty(), "mid-tilt must draw rising buildings");
            assert!(f.buildings.iter().all(|d| d.opacity > 0.0 && d.opacity <= 1.0));
        }
        prev_rise = f.building_rise;
    }
    assert!(saw_mid_rise, "buildings rose smoothly through mid-tilt");
    let settled = s.snapshot();
    assert_eq!(settled.building_rise, 1.0);
    assert!(!settled.buildings.is_empty());

    // Reduced motion snaps directly between 0.0 and 1.0 with no intermediate motion.
    let mut reduced = scene(&assets, ViewMode::Plan2d, F1, CutawayMode::SingleFloor);
    reduced.set_reduced_motion(true);
    assert_eq!(reduced.snapshot().building_rise, 0.0);
    assert!(reduced.snapshot().buildings.is_empty());
    reduced.set_mode(ViewMode::Oblique3d);
    assert!(!reduced.tick(1.0 / 60.0), "reduced_motion settles in one step with no intermediate animation");
    let snapped = reduced.snapshot();
    assert_eq!(snapped.building_rise, 1.0);
    assert!(!snapped.buildings.is_empty());
}

#[test]
fn rising_buildings_respect_basement_exclusion_and_explode_offset() {
    let pkg = station(&with_ground());
    let loaded = assets(&pkg);
    let route = plan_route(&pkg, nodes::PLATFORM_B1, nodes::ENTRANCE);
    for cutaway in [CutawayMode::SingleFloor, CutawayMode::Stack, CutawayMode::StackGhost, CutawayMode::RouteStack] {
        let mut s = scene(&loaded, ViewMode::Oblique3d, B1, cutaway);
        s.set_route(Some(route.clone()));
        s.settle();
        let frame = s.snapshot();
        assert!(frame.buildings.is_empty(), "{cutaway:?} on B1F must hide buildings");
        assert_eq!(frame.haze_outer_half, [0.0, 0.0], "{cutaway:?} on B1F must disable outdoor haze");
    }

    // Basement-only station: street_floor() is None -> buildings never draw.
    let mut sunk = SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets");
    let shift = sunk.floors.iter().map(|f| f.ordinal).max().unwrap() + 1;
    sunk.floors.iter_mut().for_each(|f| f.ordinal -= shift);
    let sunk = Arc::new(sunk);
    assert!(sunk.street_floor().is_none() && !sunk.building_meshes.is_empty());
    for floor in 0..sunk.floors.len() {
        let frame = scene(&sunk, ViewMode::Oblique3d, floor, CutawayMode::SingleFloor).snapshot();
        assert!(frame.buildings.is_empty());
    }

    // Explode offset matches the street storey's y_offset.
    let mut fixture = synthetic_station(&with_ground());
    fixture.manifest["anchor"]["elev_m"] = (-3.0).into();
    let shifted = assets(&open(fixture));
    let mut s = scene(&shifted, ViewMode::Oblique3d, F2, CutawayMode::Stack);
    s.set_explode(2.0);
    s.settle();
    let frame = s.snapshot();
    let offset = frame.floors[F1].y_offset;
    assert!(offset.abs() > 0.5);
    assert!(!frame.buildings.is_empty());
    for item in &frame.buildings {
        let lift = item.model.0[13] - shifted.meshes[item.mesh as usize].model.0[13];
        assert!((lift - offset).abs() < 1e-3, "building lift {lift} vs street offset {offset}");
    }
}

#[test]
fn rising_buildings_cull_chunk_by_chunk_and_populate_radial_haze_extents() {
    let assets = assets(&station(&with_ground()));
    assert!(assets.building_meshes.len() >= 2, "buildings span multiple spatial chunks");
    let mut s = scene(&assets, ViewMode::Oblique3d, F1, CutawayMode::SingleFloor);
    let initial = s.snapshot();
    // Radial haze covers the indoor slab inside the outdoor ground extent.
    assert!(initial.haze_outer_half[0] > initial.haze_box[2] + 50.0);
    assert!(initial.haze_outer_half[1] > initial.haze_box[3] + 50.0);

    let mut culled_any = false;
    for _ in 0..4 {
        let frame = s.snapshot();
        let frustum = Frustum::from_view_proj(&frame.camera.view_proj);
        let drawn: Vec<u32> = frame.buildings.iter().map(|d| d.mesh).collect();
        for mesh in assets.building_meshes.clone() {
            let visible = frustum.intersects(&assets.meshes[mesh as usize].bounds);
            assert_eq!(drawn.contains(&mesh), visible, "building chunk {mesh}");
            culled_any |= !visible;
        }
        s.gesture(1200.0, 760.0, 0.0, 0.0, 2.5, 0.0, 0.0);
        s.settle();
    }
    assert!(culled_any, "zoomed in, some building chunks fall outside the frustum");
}

#[test]
fn staged_loading_and_streamed_decode_geometry_include_rising_buildings() {
    let pkg = station(&with_ground());
    let (mut staged, _, _) = SceneAssets::stage0_from_package(&pkg, None, &SceneOptions::default()).expect("stage 0");
    assert!(staged.meshes.is_empty() && staged.building_meshes.is_empty());
    let floors = staged.floors.clone();
    let decoded = SceneAssets::decode_context_3d(&pkg, &floors, &staged.palette).expect("decode").expect("context");
    assert!(!decoded.buildings.is_empty());
    let expected_bldg = decoded.buildings.len();
    let range = staged.apply_context_3d(decoded);
    assert_eq!(staged.building_meshes.len(), expected_bldg);
    assert!(staged.building_meshes.start >= range.start && staged.building_meshes.end <= range.end);

    // `keep_geometry: false` + `decode_geometry` roundtrips building chunks byte-for-byte.
    let full = SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("full");
    let lean = SceneAssets::from_package(&pkg, &SceneOptions { keep_geometry: false, ..SceneOptions::default() }).expect("lean");
    assert_eq!(lean.building_meshes, full.building_meshes);
    let mut refilled = 0usize;
    lean.decode_geometry(&pkg, true, |first, chunks| {
        if first == lean.building_meshes.start {
            assert_eq!(chunks.len(), lean.building_meshes.len());
            for (k, chunk) in chunks.iter().enumerate() {
                let orig = &full.meshes[first as usize + k];
                assert_eq!(chunk.vertices, orig.vertices);
                assert_eq!(chunk.indices, orig.indices);
                refilled += 1;
            }
        }
        std::ops::ControlFlow::Continue(())
    })
    .expect("decode_geometry");
    assert_eq!(refilled, full.building_meshes.len());
}

// ── Arena 29: host_building Slot B gating, explode sync & sightline protectors ──

fn append_context_feature(fixture: &mut Fixture, feature: serde_json::Value) {
    let (_, bytes) = fixture.texts.iter_mut().find(|(n, _)| n == "context/plan.geojson").expect("context plan");
    let mut doc: serde_json::Value = serde_json::from_slice(bytes).expect("json");
    doc["features"].as_array_mut().expect("features").push(feature);
    *bytes = serde_json::to_vec(&doc).expect("re-encode");
}

fn geo_rect_polygon(e0: f64, n0: f64, e1: f64, n1: f64) -> serde_json::Value {
    let geo = knz_core::testkit::Geo::default();
    let pt = |e: f64, n: f64| {
        let (lon, lat) = geo.lon_lat(e, n);
        serde_json::json!([lon, lat])
    };
    serde_json::json!({
        "type": "Polygon",
        "coordinates": [[pt(e0, n0), pt(e1, n0), pt(e1, n1), pt(e0, n1), pt(e0, n0)]]
    })
}

#[test]
fn host_building_is_excluded_from_2d_plan_and_gated_by_mode_span_ordinal_and_explode() {
    let base_pkg = station(&with_ground());
    let base_shell = shell(&base_pkg);
    let base_assets = assets(&base_pkg);

    let mut fixture = synthetic_station(&with_ground());
    append_context_feature(
        &mut fixture,
        serde_json::json!({
            "type": "Feature",
            "properties": {
                "surface_kind": "host_building",
                "base_z_m": 16.0,
                "height_m": 120.0,
                "host_floor_max_ordinal": 2
            },
            "geometry": geo_rect_polygon(-20.0, -15.0, 20.0, 15.0)
        }),
    );
    let host_pkg = open(fixture);
    let host_shell = shell(&host_pkg);
    let host_assets = assets(&host_pkg);

    // 1. 2D plan ignores `host_building` completely (zero 2D clutter).
    assert_eq!(host_shell.underlay_indices, base_shell.underlay_indices);
    assert_eq!(host_shell.underlay_segments, base_shell.underlay_segments);
    assert_eq!(host_shell.vertices.len(), base_shell.vertices.len());

    // 2. Host crown extrudes into `host_building_meshes` without widening station bounds.
    assert_eq!(host_assets.host_building_meshes.len(), 1);
    assert_eq!(host_assets.host_building_meta.len(), 1);
    assert_eq!(host_assets.host_building_meta[0].host_floor_max_ordinal, Some(2));
    assert!((host_assets.host_building_meta[0].cut_base_z_m - 16.0).abs() < 1e-3);
    assert_eq!(host_assets.bounds, base_assets.bounds, "host crowns never widen station bounds");

    // 3. Strictly hidden in Pure 2D, SingleFloor, RouteStack, Active Nav Follow, and Basement.
    assert!(scene(&host_assets, ViewMode::Plan2d, F2, CutawayMode::StackGhost).snapshot().host_buildings.is_empty());
    assert!(scene(&host_assets, ViewMode::Oblique3d, F2, CutawayMode::SingleFloor).snapshot().host_buildings.is_empty());
    assert!(scene(&host_assets, ViewMode::Oblique3d, B1, CutawayMode::StackGhost).snapshot().host_buildings.is_empty());

    let route = plan_route(&host_pkg, nodes::PLATFORM_B1, nodes::ENTRANCE);
    let mut rs = scene(&host_assets, ViewMode::Oblique3d, F2, CutawayMode::RouteStack);
    rs.set_route(Some(route.clone()));
    rs.settle();
    assert!(rs.snapshot().host_buildings.is_empty(), "RouteStack must hide host crowns");

    let mut nav = scene(&host_assets, ViewMode::Oblique3d, F2, CutawayMode::StackGhost);
    nav.set_route(Some(route));
    nav.set_trip_active(true);
    nav.settle();
    let nav_frame = nav.snapshot();
    assert!(nav_frame.host_buildings.is_empty(), "Active Nav Follow must hide host crowns");
    assert_eq!(nav_frame.bldg_protect_params[3], 22.0, "Active Nav activates 22 m corridor protector");

    // 4. Visible in StackGhost with vertical explode sync `cut_base_z_m * (explode - 1.0)`.
    let mut ghost_s = scene(&host_assets, ViewMode::Oblique3d, F1, CutawayMode::StackGhost);
    ghost_s.set_explode(1.5);
    ghost_s.settle();
    let gf = ghost_s.snapshot();
    assert_eq!(gf.host_buildings.len(), 1, "StackGhost displays host crown");
    let crown_item = gf.host_buildings[0];
    assert!((crown_item.recede - 1.0).abs() < 1e-5, "host crown carries recede == 1.0");
    assert!((crown_item.slab_y - 1.0).abs() < 1e-5, "settled 3D host_crown_rise == 1.0");
    let expected_lift = 16.0 * (gf.explode - 1.0);
    let actual_lift = crown_item.model.0[13] - host_assets.meshes[crown_item.mesh as usize].model.0[13];
    assert!((actual_lift - expected_lift).abs() < 1e-2, "explode sync mismatch: actual={actual_lift}, expected={expected_lift}");

    // 5. Stack mode: hidden on lower ordinal (1F < max_ordinal 2) and close-up (`span <= 90 m`),
    //    visible on wide overview (`span > 90 m`) at top ordinal (F2 == 2).
    let mut stack_lo = scene(&host_assets, ViewMode::Oblique3d, F1, CutawayMode::Stack);
    stack_lo.settle();
    assert!(stack_lo.snapshot().host_buildings.is_empty(), "lower-floor Stack must hide host crown");

    // Note: F2 in synthetic_station has ordinal 1 or 2; check actual ordinal of highest floor.
    let top_floor = host_assets.floors.len() - 1;
    let top_ord = host_assets.floors[top_floor].ordinal;
    if top_ord >= 2 {
        let mut stack_top = scene(&host_assets, ViewMode::Oblique3d, top_floor, CutawayMode::Stack);
        // Zoom out wide (`span > 165 m`).
        stack_top.gesture(640.0, 400.0, 0.0, 0.0, 0.4, 0.0, 0.0);
        stack_top.settle();
        let wide_f = stack_top.snapshot();
        assert!(wide_f.camera.rig.span > 165.0, "wide span={}", wide_f.camera.rig.span);
        assert_eq!(wide_f.host_buildings.len(), 1, "wide top-floor Stack shows host crown");
        // Zoom in close (`span < 85 m`).
        for _ in 0..4 {
            stack_top.gesture(640.0, 400.0, 0.0, 0.0, 2.0, 0.0, 0.0);
            stack_top.settle();
        }
        let close_f = stack_top.snapshot();
        assert!(close_f.camera.rig.span < 85.0, "close span={}", close_f.camera.rig.span);
        assert!(close_f.host_buildings.is_empty(), "close-up Stack (span <= 90 m) hides host crown");
    }

    // 6. Staged loading & `decode_geometry` round-trip both neighbor & host building chunks.
    let (mut staged, _, _) = SceneAssets::stage0_from_package(&host_pkg, None, &SceneOptions::default()).expect("stage 0");
    let floors = staged.floors.clone();
    let decoded = SceneAssets::decode_context_3d(&host_pkg, &floors, &staged.palette).expect("decode").expect("context");
    assert_eq!(decoded.host_buildings.len(), 1);
    let _ = staged.apply_context_3d(decoded);
    assert_eq!(staged.host_building_meshes.len(), 1);

    let lean = SceneAssets::from_package(&host_pkg, &SceneOptions { keep_geometry: false, ..SceneOptions::default() }).expect("lean");
    assert_eq!(lean.host_building_meshes, host_assets.host_building_meshes);
    let mut got_total = 0usize;
    lean.decode_geometry(&host_pkg, true, |first, chunks| {
        if first == lean.building_meshes.start {
            got_total = chunks.len();
        }
        std::ops::ControlFlow::Continue(())
    })
    .expect("decode_geometry");
    assert_eq!(got_total, host_assets.building_meshes.len() + host_assets.host_building_meshes.len());
}

#[test]
fn deep_basement_floors_never_drag_bldg_protect_target_or_box_underground() {
    let pkg = station(&with_ground());
    let baseline = assets(&pkg);
    let mut deep = SceneAssets::from_package(&pkg, &SceneOptions::default()).expect("assets");
    let street_idx = deep.street_floor().expect("street floor");
    let street_y = deep.floors[street_idx].y;
    // Push B1F deep underground (y = -20 m) and widen its tunnel footprint to 700 m × 700 m.
    deep.floors[B1].y = -20.0;
    deep.floors[B1].slab_bounds = Aabb { min: knz_scene::math::vec3(-350.0, -20.0, -350.0), max: knz_scene::math::vec3(350.0, -16.0, 350.0) };
    let deep = Arc::new(deep);

    for cutaway in [CutawayMode::Stack, CutawayMode::StackGhost] {
        let mut s_base = scene(&baseline, ViewMode::Oblique3d, F1, cutaway);
        let mut s_deep = scene(&deep, ViewMode::Oblique3d, F1, cutaway);
        // Zoom out wide (`span > 200 m`) so `bldg_protect_box` uses the full `shown_box` without local clamping.
        s_base.camera_mut().fly_to(None, None, None, Some(220.0), None, None);
        s_deep.camera_mut().fly_to(None, None, None, Some(220.0), None, None);
        s_base.settle();
        s_deep.settle();

        let fb = s_base.snapshot();
        let fd = s_deep.snapshot();
        assert_ne!(fd.floors[B1].state, knz_scene::scene::FloorState::Hidden, "{cutaway:?}: deep basement is visible alongside 1F");
        assert!(fd.floors[B1].opacity > 0.0, "{cutaway:?}: deep basement has non-zero opacity");
        // `y_target` must stay anchored to street level (`street_y - 0.5`), never pulled to -20.5 m.
        assert!(
            fd.bldg_protect_params[0] >= street_y - 1.5,
            "{cutaway:?}: deep basement dragged y_target underground: got {}, street_y={street_y}",
            fd.bldg_protect_params[0]
        );
        assert!(
            (fd.bldg_protect_params[0] - (street_y - 0.5)).abs() < 1e-4,
            "{cutaway:?}: expected y_target = street_y - 0.5 ({}), got {}",
            street_y - 0.5,
            fd.bldg_protect_params[0]
        );
        // Deep basement's 700 m tunnel footprint must NOT bloat the above-ground protect box.
        assert_eq!(fd.bldg_protect_box, fb.bldg_protect_box, "{cutaway:?}: deep basement bloated bldg_protect_box");
        assert!(fd.bldg_protect_box[2] < 200.0 && fd.bldg_protect_box[3] < 200.0);
    }
}

// ── Outdoor streetscape props (`context/props.json`, PR-BG2) ──────────────

#[test]
fn outdoor_props_load_with_fallback_and_respect_visibility_fade_and_bounds() {
    let pkg = station(&with_ground());
    let loaded = assets(&pkg);
    let plain = assets(&station(&StationOptions::v1_2()));
    assert!(loaded.outdoor_prop_catalog.is_some());
    assert!(loaded.outdoor_props.instance_count() >= 10);
    assert!(plain.outdoor_prop_catalog.is_none() && plain.outdoor_props.is_empty());
    assert_eq!(loaded.bounds, plain.bounds, "outdoor props must never widen station bounds");

    // Fallback when `entries.context_props` is omitted from manifest.
    let mut fallback_fixture = synthetic_station(&with_ground());
    fallback_fixture.manifest["entries"].as_object_mut().expect("entries").remove("context_props");
    let fallback_pkg = open(fallback_fixture);
    assert_eq!(fallback_pkg.context_props_path(), Some("context/props.json"));
    let fallback_assets = assets(&fallback_pkg);
    assert_eq!(fallback_assets.outdoor_props.instance_count(), loaded.outdoor_props.instance_count());

    // Older bundle without `context/props.json` loads cleanly with zero warnings and zero outdoor props.
    let mut no_props_fixture = synthetic_station(&with_ground());
    no_props_fixture.manifest["entries"].as_object_mut().expect("entries").remove("context_props");
    no_props_fixture.texts.retain(|(name, _)| name != "context/props.json");
    let no_props_pkg = open(no_props_fixture);
    assert_eq!(no_props_pkg.context_props_path(), None);
    let no_props_assets = assets(&no_props_pkg);
    assert!(no_props_assets.outdoor_props.is_empty() && no_props_assets.outdoor_prop_catalog.is_none());
    assert!(no_props_assets.warnings.is_empty());

    // 3D at street / above-ground draws outdoor props; 2D plan & underground hide them.
    let f_3d = scene(&loaded, ViewMode::Oblique3d, F1, CutawayMode::SingleFloor).snapshot();
    assert!(!f_3d.outdoor_props.is_empty());
    assert!(f_3d.outdoor_props.iter().all(|d| d.opacity == 1.0));
    let f_2d = scene(&loaded, ViewMode::Plan2d, F1, CutawayMode::SingleFloor).snapshot();
    assert!(f_2d.outdoor_props.is_empty(), "pure 2D plan must hide outdoor props");
    for cutaway in [CutawayMode::SingleFloor, CutawayMode::Stack, CutawayMode::StackGhost, CutawayMode::RouteStack] {
        let f_b1 = scene(&loaded, ViewMode::Oblique3d, B1, cutaway).snapshot();
        assert!(f_b1.outdoor_props.is_empty(), "{cutaway:?} on B1F must hide outdoor props");
    }

    // Smooth opacity fade during 2D -> 3D tilt transition.
    let mut tilt = scene(&loaded, ViewMode::Plan2d, F1, CutawayMode::SingleFloor);
    tilt.set_mode(ViewMode::Oblique3d);
    let mut saw_mid_fade = false;
    for _ in 0..240 {
        tilt.tick(1.0 / 60.0);
        let f = tilt.snapshot();
        if f.outdoor_props.iter().any(|d| d.opacity > 0.05 && d.opacity < 0.95) {
            saw_mid_fade = true;
            break;
        }
    }
    assert!(saw_mid_fade, "outdoor props must fade smoothly during 2D -> 3D tilt");

    // Stage 2 decode works both with indoor+outdoor props and outdoor-only props.
    let (mut staged, _, _) = SceneAssets::stage0_from_package(&pkg, None, &SceneOptions::default()).expect("stage 0");
    let floors = staged.floors.clone();
    let decoded = SceneAssets::decode_props_3d(&pkg, &floors, &staged.palette).expect("decode").expect("props");
    assert!(decoded.catalog.is_some() && decoded.outdoor_catalog.is_some());
    staged.apply_props_3d(decoded);
    assert_eq!(staged.outdoor_props.instance_count(), loaded.outdoor_props.instance_count());

    let outdoor_only_pkg = station(&StationOptions { v1_2: false, ground: true, ..StationOptions::v1_2() });
    let (mut staged_o, _, _) = SceneAssets::stage0_from_package(&outdoor_only_pkg, None, &SceneOptions::default()).expect("stage 0");
    let floors_o = staged_o.floors.clone();
    let decoded_o = SceneAssets::decode_props_3d(&outdoor_only_pkg, &floors_o, &staged_o.palette).expect("decode").expect("outdoor-only props");
    assert!(decoded_o.catalog.is_none() && decoded_o.outdoor_catalog.is_some());
    staged_o.apply_props_3d(decoded_o);
    assert_eq!(staged_o.outdoor_props.instance_count(), loaded.outdoor_props.instance_count());
}
