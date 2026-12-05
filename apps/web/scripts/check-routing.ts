/**
 * Fixture + router sanity check. Run: `npm run test:routing`
 *
 *  1. every walk edge stays clear of tenant blocks, shafts, slab openings and walls
 *  2. every POI is reachable from the "you are here" node
 *  3. the safety contract: a step-free request never returns a path with stairs
 *     or escalators, and returns null when every elevator on the way is out.
 */
import * as THREE from 'three';
import { strToU8, zipSync } from 'fflate';
import { sakuramachiCentral } from '../src/data/sakuramachi.ts';
import {
  extractLockerPaymentMethods,
  hydrateStationLockers,
  lockerBankStatus,
  synthesizeLockerInfo,
} from '../src/data/lockerTelemetry.ts';
import {
  formatStoreTag,
  matchStoreProfile,
  resolveHeroImageUrl,
  SYNTHETIC_STORE_PROFILES,
  type StoreProfile,
} from '../src/data/storePages.ts';
import { edgeCost, edgeLengthM, findRoute, indexGraph } from '../src/domain/routing.ts';
import { buildGuidance, type GuidedRoute } from '../src/domain/guidance.ts';
import { searchPois } from '../src/domain/search.ts';
import {
  attachCirculationScene,
  attachContextScene,
  deduplicateFloors,
  loadKnznav,
  mapPoiCategory,
  pickDefaultHereNode,
  prepareSceneObject,
} from '../src/knznav/loader.ts';
import { graphV1Schema, manifestV1Schema } from '../src/knznav/schema.ts';
import type { FloorNode } from '../src/scene/content.ts';
import { makeEnuProjector } from '../src/lib/geo.ts';
import { compareCost, sortPois } from '../src/state/derived.ts';
import {
  cancelPendingOffRoute,
  DEMO_SPEED_MULTIPLIERS,
  demoWalkSpeedMps,
  findNextElevatorOutageStep,
  findOffRouteCandidate,
  headingToCameraAzimuth,
  levelAtProgress,
  navState,
  pointAt,
  remainingAtProgress,
  scheduleOffRoute,
  stepIndexAtProgress,
} from '../src/state/nav.ts';
import { beginPackageLoad, finishPackageLoad, isCurrentPackageLoad, useApp } from '../src/state/store.ts';
import type { Rect } from '../src/data/plan.ts';
import type { NavGraph, RouteProfile } from '../src/domain/types.ts';

const { station, plan } = sakuramachiCentral();
const { graph } = station;
const byId = new Map(graph.nodes.map((n) => [n.id, n]));
const floorName = (id: string) => station.floors.find((f) => f.levelId === id)!.shortName;
let failures = 0;
const fail = (msg: string) => {
  failures++;
  console.error(`  ✗ ${msg}`);
};

function segHitsRect(ax: number, ay: number, bx: number, by: number, r: Rect, shrink = 0.15): boolean {
  const [x0, y0, x1, y1] = [r[0] + shrink, r[1] + shrink, r[2] - shrink, r[3] - shrink];
  // Liang–Barsky
  let t0 = 0;
  let t1 = 1;
  const dx = bx - ax;
  const dy = by - ay;
  const clip = (p: number, q: number) => {
    if (p === 0) return q >= 0;
    const t = q / p;
    if (p < 0) {
      if (t > t1) return false;
      if (t > t0) t0 = t;
    } else {
      if (t < t0) return false;
      if (t < t1) t1 = t;
    }
    return true;
  };
  return clip(-dx, ax - x0) && clip(dx, x1 - ax) && clip(-dy, ay - y0) && clip(dy, y1 - ay) && t0 < t1;
}

function segHitsSeg(a: number[], b: number[], c: number[], d: number[]) {
  const o = (p: number[], q: number[], r: number[]) => Math.sign((q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]));
  return o(a, b, c) !== o(a, b, d) && o(c, d, a) !== o(c, d, b);
}

console.log(`\n${station.meta.name.en}: ${graph.nodes.length} nodes · ${graph.edges.length} edges · ${station.pois.length} POIs`);

console.log('\n1. walk edges vs. architecture');
for (const e of graph.edges) {
  if (e.connector) continue;
  const a = byId.get(e.from)!;
  const b = byId.get(e.to)!;
  const floor = plan.floors.find((f) => f.levelId === a.levelId)!;
  const label = `edge ${e.id} (${a.x},${a.y})→(${b.x},${b.y}) on ${floorName(a.levelId)}`;
  for (const u of floor.units) {
    // door stubs legitimately touch their own unit
    if (a.unitId === u.unitId || b.unitId === u.unitId) continue;
    if (segHitsRect(a.x, a.y, b.x, b.y, u.rect)) fail(`${label} crosses unit ${u.unitId.slice(0, 8)} ${JSON.stringify(u.rect)}`);
  }
  for (const h of floor.holes) if (segHitsRect(a.x, a.y, b.x, b.y, h)) fail(`${label} crosses slab opening ${JSON.stringify(h)}`);
  for (const c of plan.connectors) {
    if (c.kind === 'elevator') {
      if (a.z >= c.z0 && a.z <= c.z1 && segHitsRect(a.x, a.y, b.x, b.y, c.rect)) fail(`${label} crosses shaft ${c.id}`);
    } else {
      // the ground-floor footprint of a ramp blocks its lower level
      if (c.levels[0] !== a.levelId) continue;
      for (const f of c.flights) {
        const w = c.widthM / 2;
        const r: Rect = [Math.min(f.from[0], f.to[0]) - (f.from[0] === f.to[0] ? w : 0), Math.min(f.from[1], f.to[1]) - (f.from[1] === f.to[1] ? w : 0), Math.max(f.from[0], f.to[0]) + (f.from[0] === f.to[0] ? w : 0), Math.max(f.from[1], f.to[1]) + (f.from[1] === f.to[1] ? w : 0)];
        if (f.from[2] === a.z && segHitsRect(a.x, a.y, b.x, b.y, r)) fail(`${label} crosses ${c.id}`);
      }
    }
  }
  if (!e.fareGate) for (const w of floor.walls) if (segHitsSeg([a.x, a.y], [b.x, b.y], [w[0], w[1]], [w[2], w[3]])) fail(`${label} crosses wall ${JSON.stringify(w)}`);
}
if (!failures) console.log('  ✓ all clear');

console.log('\n2. reachability from "you are here"');
const before = failures;
for (const p of station.pois) {
  if (!findRoute(graph, station.hereNodeId, p.nodeId, { profile: 'fastest' })) fail(`unreachable: ${p.name.en}`);
}
if (failures === before) console.log(`  ✓ ${station.pois.length} POIs reachable`);

const poi = (needle: string) => station.pois.find((p) => p.name.en.includes(needle))!;
const here = { ja: '現在地', en: 'Current location' };

function show(to: string, profile: RouteProfile, blocked: string[] = []) {
  const dest = poi(to);
  const path = findRoute(graph, station.hereNodeId, dest.nodeId, { profile, blocked: new Set(blocked) });
  const tag = `${profile}${blocked.length ? ` [out: ${blocked.join(', ')}]` : ''}`;
  if (!path) {
    console.log(`  ${tag.padEnd(34)} → NO ROUTE`);
    return null;
  }
  const g = buildGuidance(station, path, dest.name, here);
  const via = g.summary.connectors.map((c) => c.connectorId ?? c.kind).join(' → ') || '—';
  console.log(`  ${tag.padEnd(34)} ${Math.round(path.lengthM)} m · ${Math.ceil(path.seconds / 60)} min · floors ${g.summary.levels.map(floorName).join('→')} · via ${via}${g.summary.outdoorM ? ` · outdoor ${Math.round(g.summary.outdoorM)} m` : ''}`);
  return g;
}

console.log('\n3. showcase routes');
for (const dest of ['Track 1', 'Track 11', 'Track 3', 'B1 North', 'Bus Terminal Information']) {
  console.log(` → ${poi(dest).name.en}`);
  show(dest, 'fastest');
  show(dest, 'stepfree');
  show(dest, 'indoor');
}

console.log('\n4. safety contract (Aoba Line Track 1, step-free)');
const normal = show('Track 1', 'stepfree');
const detour = show('Track 1', 'stepfree', ['EV-A']);
const none = show('Track 1', 'stepfree', ['EV-A', 'EV-B']);
if (!normal?.summary.connectors.some((c) => c.connectorId === 'EV-A')) fail('step-free should prefer EV-A');
if (!detour?.summary.connectors.some((c) => c.connectorId === 'EV-B')) fail('EV-A outage should detour via EV-B');
if (none) fail('both elevators out must yield NO ROUTE, never stairs');
for (const g of [normal, detour]) if (g && !g.summary.stepFree) fail('step-free path contains a non-step-free edge');
const annexFast = show('Bus Terminal Information', 'fastest');
const annexIndoor = show('Bus Terminal Information', 'indoor');
if (!annexFast?.summary.outdoorM) fail('fastest annex route should cross the plaza');
if (annexIndoor?.summary.outdoorM) fail('indoor-priority annex route should stay under cover');

// A moving walkway is a connector that stays on its floor: guidance must name it and must
// not report a floor change for it.
const walkway = graph.edges.find((e) => e.connector === 'moving_walkway');
if (!walkway) fail('fixture should include a moving walkway');
else {
  const path = findRoute(graph, walkway.from, walkway.to, { profile: 'stepfree' });
  const step = path && buildGuidance(station, path, here, here).steps.find((x) => x.kind === 'moving_walkway');
  if (!step) fail('moving walkway should appear as its own guidance step');
  else if (step.toLevelId) fail('moving walkway must not report a floor change');
  else console.log(`  moving walkway                     ${walkway.connectorId ?? ''} · ${floorName(step.levelId)} · "${step.title.en}" — ${step.detail?.en ?? ''}`);
}

console.log('\n4b. step-free width and connector-length contract');
{
  const beforeS3 = failures;
  const edge = (id: number, from: number, to: number, costM: number, extra: Partial<NavGraph['edges'][number]> = {}) => ({
    id,
    from,
    to,
    costM,
    stepFree: true,
    oneWay: false,
    fareGate: false,
    connector: null,
    ...extra,
  });

  // (b) A 0.7 m squeeze is shorter, but a wheelchair cannot pass it.
  const narrow: NavGraph = {
    nodes: [
      { id: 0, x: 0, y: 0, z: 0, levelId: '1F', kind: 'walk' },
      { id: 1, x: 10, y: 0, z: 0, levelId: '1F', kind: 'walk' },
      { id: 2, x: 5, y: 5, z: 0, levelId: '1F', kind: 'walk' },
    ],
    edges: [edge(0, 0, 1, 10, { widthM: 0.7 }), edge(1, 0, 2, 7.5, { widthM: 1.2 }), edge(2, 2, 1, 7.5)],
  };
  const fast = findRoute(narrow, 0, 1, { profile: 'fastest' });
  const wide = findRoute(narrow, 0, 1, { profile: 'stepfree' });
  if (fast?.hops.length !== 1) fail('fastest should take the 0.7 m passage');
  if (!wide || wide.hops.some((h) => h.edge.id === 0)) fail('step-free must avoid a passage narrower than 0.8 m');
  narrow.edges[0].widthM = 0.8;
  if (findRoute(narrow, 0, 1, { profile: 'stepfree' })?.hops.length !== 1) fail('a 0.8 m passage is wide enough for step-free');

  // (c) A stair flight with three canonical-order waypoints, walked downhill (to → from).
  const flight: NavGraph = {
    nodes: [
      { id: 10, x: 0, y: 0, z: 0, levelId: '1F', kind: 'landing' },
      { id: 11, x: 4, y: 0, z: 3, levelId: '2F', kind: 'landing' },
    ],
    edges: [edge(5, 10, 11, 7, { connector: 'stairs', stepFree: false, via: [[2, 0, 0], [2, 0, 3], [3, 0, 3]] })],
  };
  const [lower, upper] = flight.nodes;
  const exact = 2 + 3 + 1 + 1;
  const down = findRoute(flight, 11, 10, { profile: 'fastest' });
  if (!down || !down.hops[0].reversed) fail('expected one reversed stair hop');
  else {
    const hop = down.hops[0];
    const measured = edgeLengthM(hop.edge, hop.from, hop.to);
    if (Math.abs(measured - exact) > 1e-9) fail(`reversed via hop should measure ${exact} m, got ${measured}`);
    const guided = buildGuidance(station, down, here, here).steps.reduce((sum, st) => sum + st.distanceM, 0);
    if (Math.abs(guided - exact) > 1e-9) fail(`guidance should report ${exact} m down the flight, got ${guided}`);
  }
  if (Math.abs(edgeLengthM(flight.edges[0], lower, upper) - exact) > 1e-9) fail('forward via hop length changed');
  if (failures === beforeS3) console.log(`  ✓ step-free avoids < 0.8 m passages; a reversed via stair hop measures ${exact} m`);
}

console.log('\n5. turn-by-turn sample (fastest → Track 1)');
show('Track 1', 'fastest')?.steps.forEach((s, i) => {
  console.log(`  ${String(i).padStart(2)} ${s.kind.padEnd(9)} ${floorName(s.levelId).padEnd(4)} ${s.title.en}${s.icOnly ? ' [IC only]' : ''}${s.detail ? ` — ${s.detail.en}` : ''} (${Math.round(s.distanceM)} m)`);
});

console.log('\n6. .knznav zod schema validation (v1.0, v1.1 & v1.2)');
const baseManifest = {
  schema_version: '1.0',
  station_id: 'sakuramachi-central',
  name: { ja: '桜町中央', en: 'Sakuramachi Central' },
  generated_at: '2026-12-04T00:00:00Z',
  anchor: { lon: 141.25, lat: 34.25, elev_m: 12 },
  floors: [{ level_id: 'lvl-1f', ordinal: 0, short_name: '1F', z_m: 12, glb_path: 'floors/1F.glb' }],
  entries: { network_graph: 'network/graph.json', poi_index: 'network/poi_index.json' },
  credits: ['Synthetic fixture'],
};
if (!manifestV1Schema.safeParse(baseManifest).success) fail('v1.0 manifest should pass zod validation');
if (manifestV1Schema.safeParse({ ...baseManifest, schema_version: '1.1' }).success) fail('v1.1 manifest without content_hash must fail');
if (
  !manifestV1Schema.safeParse({
    ...baseManifest,
    schema_version: '1.1',
    content_hash: `sha256:${'a'.repeat(64)}`,
    frame: 'station-local-tp',
    vertical_datum: 'TP',
    floors: [{ ...baseManifest.floors[0], display_order: 10, external_codes: { op: ['01'] } }],
    portals: [{ id: 'p-1', level_id: 'lvl-1f', lon: 141.25, lat: 34.25, z_m: 12 }],
  }).success
) {
  fail('v1.1 manifest with additive fields should pass zod validation');
}
if (manifestV1Schema.safeParse({ ...baseManifest, anchor: { lon: 999, lat: 34.25, elev_m: 12 } }).success) fail('out-of-range anchor.lon must fail');
if (
  !graphV1Schema.safeParse({
    schema_version: '1.1',
    nodes: [{ id: 0, lon: 141.25, lat: 34.25, level_id: 'lvl-1f', z_m: 12, kind: 'walk' }],
    edges: [
      {
        id: 0,
        from: 0,
        to: 0,
        cost_m: 5,
        step_free: true,
        one_way: false,
        asset_id: 'EV-A',
        indoor: true,
        reversible: false,
        fare_zone_id: 'paid-main',
        width_m: 2.2,
        door_hint: { entry: 'front', exit: 'rear' },
      },
    ],
  }).success
) {
  fail('v1.1 graph with additive fields should pass zod validation');
}
if (manifestV1Schema.safeParse({ ...baseManifest, schema_version: undefined }).success) fail('manifest without schema_version must fail');
if (manifestV1Schema.safeParse({ ...baseManifest, schema_version: '2.0' }).success) fail('manifest with schema_version 2.0 must fail');
if (manifestV1Schema.safeParse({ ...baseManifest, schema_version: '1.01' }).success) fail('manifest with leading-zero minor version must fail');
if (graphV1Schema.safeParse({ nodes: [], edges: [] }).success) fail('graph without schema_version must fail');
if (graphV1Schema.safeParse({ schema_version: '2.0', nodes: [], edges: [] }).success) fail('graph with schema_version 2.0 must fail');
if (graphV1Schema.safeParse({ schema_version: '1.0', nodes: [], edges: [{ id: 0, from: 0, to: 1, cost_m: -5, step_free: true, one_way: false }] }).success) {
  fail('negative edge cost_m must fail');
}
const v12Manifest = {
  ...baseManifest,
  schema_version: '1.2',
  content_hash: `sha256:${'b'.repeat(64)}`,
  entries: {
    ...baseManifest.entries,
    circulation_spec: '3d/circulation.json',
    circulation_fallback_glb: '3d/circulation_fallback.glb',
    prop_instances: '3d/instances.json',
  },
  asset_catalog_version: 'synthetic-props-v1',
  mesh_encoding: { quantized: true, meshopt_compression: true, index_16bit_chunks: true, vertex_stride_bytes: 20 },
};
const v12 = manifestV1Schema.safeParse(v12Manifest);
if (!v12.success || v12.data.entries.circulation_spec !== '3d/circulation.json' || v12.data.mesh_encoding?.vertex_stride_bytes !== 20) {
  fail('v1.2 manifest with circulation_spec, prop_instances and mesh_encoding should pass and keep its fields');
}
if (manifestV1Schema.safeParse({ ...v12Manifest, asset_catalog_version: undefined }).success) fail('prop_instances without asset_catalog_version must fail');
if (manifestV1Schema.safeParse({ ...v12Manifest, asset_catalog_version: 'Props_V1' }).success) fail('malformed asset_catalog_version must fail');
if (manifestV1Schema.safeParse({ ...v12Manifest, mesh_encoding: { vertex_stride_bytes: 18 } }).success) fail('vertex_stride_bytes must be a multiple of 4');
if (!failures) console.log('  ✓ v1.0, v1.1 & v1.2 manifest/graph schemas validated');

console.log('\n7. graph-derived A* heuristic admissibility');
{
  const beforeAstar = failures;
  const emptyIdx = indexGraph({ nodes: [], edges: [] });
  if (emptyIdx.hScale !== 0) fail(`empty graph hScale should be 0, got ${emptyIdx.hScale}`);

  // A graph where an edge costs 0.1 * dist3D: a hard-coded 0.6 heuristic over-estimates
  // and picks the suboptimal direct edge (cost 50) instead of 0→2→1 (cost 25).
  const lowCostGraph: NavGraph = {
    nodes: [
      { id: 0, x: 0, y: 0, z: 0, levelId: '1F', kind: 'walk' },
      { id: 1, x: 100, y: 0, z: 0, levelId: '1F', kind: 'walk' },
      { id: 2, x: -50, y: 0, z: 0, levelId: '1F', kind: 'walk' },
    ],
    edges: [
      { id: 0, from: 0, to: 1, costM: 50, stepFree: true, oneWay: false, fareGate: false, connector: null },
      { id: 1, from: 0, to: 2, costM: 10, stepFree: true, oneWay: false, fareGate: false, connector: null },
      { id: 2, from: 2, to: 1, costM: 15, stepFree: true, oneWay: false, fareGate: false, connector: null },
    ],
  };
  const idx = indexGraph(lowCostGraph);
  if (Math.abs(idx.hScale - 0.1) > 1e-9) fail(`expected hScale 0.1, got ${idx.hScale}`);
  const opt = findRoute(lowCostGraph, 0, 1, { profile: 'fastest' });
  if (!opt || opt.costM !== 25 || opt.hops.length !== 2) {
    fail(`expected optimal path cost 25 in 2 hops, got ${opt ? `cost ${opt.costM} in ${opt.hops.length} hops` : 'null'}`);
  }
  if (failures === beforeAstar) console.log('  ✓ admissible hScale keeps A* optimal on low-cost graphs');
}

console.log('\n8. ENU frames (station-local-tp vs ecef-enu)');
{
  const beforeEnu = failures;
  const anchor = { lon: 141.25, lat: 34.25, elev_m: 12 };
  const tp = makeEnuProjector(anchor, 'station-local-tp');
  const ecef = makeEnuProjector(anchor, 'ecef-enu');

  const [e0, n0, u0Tp] = tp(anchor.lon, anchor.lat, 22);
  const [e1, n1, u0Ecef] = ecef(anchor.lon, anchor.lat, 22);
  if (Math.hypot(e0, n0) > 1e-6 || Math.abs(u0Tp - 10) > 1e-6) fail('station-local-tp at anchor height mismatch');
  if (Math.hypot(e1, n1) > 1e-6 || Math.abs(u0Ecef - 10) > 1e-6) fail('ecef-enu at anchor height mismatch');

  // ~9.2 km east at constant height: station-local-tp keeps up=0, ecef-enu reflects ellipsoid drop (~-6.6 m).
  const [eastTp, northTp, upTp] = tp(anchor.lon + 0.1, anchor.lat, anchor.elev_m);
  const [eastEcef, northEcef, upEcef] = ecef(anchor.lon + 0.1, anchor.lat, anchor.elev_m);
  const horizDistSq = eastEcef * eastEcef + northEcef * northEcef;
  const approxDrop = -horizDistSq / (2 * 6378137);
  if (Math.abs(upTp) > 1e-9) fail(`station-local-tp expected up=0, got ${upTp}`);
  if (Math.abs(eastTp - eastEcef) > 1e-6 || Math.abs(northTp - northEcef) > 1e-6) fail('east/north should match between frames');
  if (upEcef >= -1 || Math.abs(upEcef - approxDrop) > 0.25) fail(`ecef-enu expected up ≈ ${approxDrop.toFixed(2)} m, got ${upEcef.toFixed(2)} m`);
  if (failures === beforeEnu) console.log(`  ✓ station-local-tp (up=${upTp.toFixed(3)} m) vs ecef-enu (up=${upEcef.toFixed(2)} m at 9.2 km)`);
}

console.log('\n9. map-origin + map-dest, swap, rerouteAround & Infinity comparators');
{
  const beforeStore = failures;
  const nA = graph.nodes[0];
  const nB = graph.nodes[Math.min(5, graph.nodes.length - 1)];
  const pinA = { nodeId: nA.id, levelId: nA.levelId, x: nA.x, y: nA.y, z: nA.z };
  const pinB = { nodeId: nB.id, levelId: nB.levelId, x: nB.x, y: nB.y, z: nB.z };

  useApp.getState().resetDemo();
  useApp.getState().startMapPick('from');
  useApp.getState().resolveMapPoint(pinA);
  useApp.getState().startMapPick('to');
  useApp.getState().resolveMapPoint(pinB);

  let s = useApp.getState();
  if (s.routeFrom !== 'map' || s.routeTo !== 'map') fail('expected map→map endpoints');
  if (s.fromMapPin?.nodeId !== pinA.nodeId || s.toMapPin?.nodeId !== pinB.nodeId) fail('fromMapPin and toMapPin should remain independent');

  useApp.getState().swapEndpoints();
  s = useApp.getState();
  if (s.fromMapPin?.nodeId !== pinB.nodeId || s.toMapPin?.nodeId !== pinA.nodeId) fail('swapEndpoints should swap fromMapPin and toMapPin');

  // No-GPS rerouteAround while routeTo === 'map' must set fromMapPin without clobbering toMapPin and reset allowStairsPreview
  useApp.setState({ positionAvailable: false, allowStairsPreview: true });
  const nC = graph.nodes[Math.min(10, graph.nodes.length - 1)];
  useApp.getState().rerouteAround('EV-A', nC.id);
  s = useApp.getState();
  if (s.routeFrom !== 'map' || s.fromMapPin?.nodeId !== nC.id) fail('No-GPS rerouteAround should pin fromMapPin');
  if (s.toMapPin?.nodeId !== pinA.nodeId) fail('No-GPS rerouteAround must preserve toMapPin');
  if (s.allowStairsPreview) fail('rerouteAround must reset allowStairsPreview');

  useApp.setState({ allowStairsPreview: true });
  useApp.getState().toggleBlocked('EV-B');
  if (useApp.getState().allowStairsPreview) fail('toggleBlocked must reset allowStairsPreview');

  // selectPoi endpoint picking guard when from === to
  const firstPoi = station.pois[0];
  useApp.setState({ routeFrom: firstPoi.id, routeTo: null, pick: 'to', mode: 'search' });
  useApp.getState().selectPoi(firstPoi.id);
  s = useApp.getState();
  if (s.routeFrom === s.routeTo) fail('selectPoi endpoint picking must not leave from === to');

  // Infinity-safe cost comparators
  if (compareCost(Infinity, Infinity) !== 0 || compareCost(10, Infinity) >= 0 || compareCost(Infinity, 10) <= 0) {
    fail('compareCost must guard Infinity without NaN');
  }
  const sortedInf = sortPois(station.pois.slice(0, 5), 'near', () => Infinity, 'en');
  const searchedInf = searchPois(station.pois, 'Track', 'en', () => Infinity);
  if (sortedInf.length !== 5 || searchedInf.length === 0) fail('Infinity cost sorting/searching failed');

  useApp.getState().resetDemo();
  useApp.getState().goHome();
  if (failures === beforeStore) console.log('  ✓ map pins, swap, rerouteAround, safety resets, and Infinity comparators passed');
}

console.log('\n10. .knznav real-package loader helpers (dedup, context_glb, circulation, categories)');
{
  const beforeLoader = failures;

  // 10a. Multi-building shared floor GLB deduplication + levelAlias
  const dedup = deduplicateFloors(
    [
      { level_id: 'bldg-a-b2', ordinal: -2, short_name: 'B2F', z_m: -9, glb_path: '3d/floors/b2f.glb' },
      { level_id: 'bldg-b-b2', ordinal: -2, short_name: 'B2F', z_m: -9, glb_path: '3d/floors/b2f.glb' },
      { level_id: 'bldg-c-b2', ordinal: -2, short_name: 'B2F', z_m: -9, glb_path: '3d/floors/b2f.glb' },
      { level_id: 'bldg-a-b1', ordinal: -1, short_name: 'B1F', z_m: -4.5, glb_path: '3d/floors/b1f.glb' },
      { level_id: 'bldg-b-b1', ordinal: -1, short_name: 'B1F', z_m: -4.5, glb_path: '3d/floors/b1f.glb' },
      { level_id: 'bldg-a-1f', ordinal: 0, short_name: '1F', z_m: 0, glb_path: '3d/floors/1f.glb' },
    ],
    0,
  );
  if (dedup.floors.length !== 3 || dedup.entries.length !== 3) {
    fail(`expected 3 deduplicated floors, got ${dedup.floors.length}`);
  }
  const b2Canonical = dedup.levelAlias.get('bldg-a-b2');
  if (!b2Canonical || dedup.levelAlias.get('bldg-b-b2') !== b2Canonical || dedup.levelAlias.get('bldg-c-b2') !== b2Canonical) {
    fail('all shared B2F building level IDs must alias to one canonical levelId');
  }
  const b1Canonical = dedup.levelAlias.get('bldg-a-b1');
  if (!b1Canonical || dedup.levelAlias.get('bldg-b-b1') !== b1Canonical) {
    fail('all shared B1F building level IDs must alias to one canonical levelId');
  }

  // 10b. context_glb attachment (ordinal + z fallback + untagged → root) preserving Z-up→Y-up
  const zUpToYUp = new THREE.Matrix4().fromArray([1, 0, 0, 0, 0, 0, -1, 0, 0, 1, 0, 0, 0, 0, 0, 1]);
  const root = new THREE.Group();
  const makeFloorNode = (levelId: string, zM: number): FloorNode => {
    const group = new THREE.Group();
    root.add(group);
    return { levelId, zM, group, local: false, fadeMaterials: [], pickables: [], labelAnchor: [0, 0] };
  };
  const b2Node = makeFloorNode(b2Canonical!, -9);
  const b1Node = makeFloorNode(b1Canonical!, -4.5);
  const f1Node = makeFloorNode('bldg-a-1f', 0);

  const ctxScene = new THREE.Group();
  const ctxStation = new THREE.Group();
  ctxStation.applyMatrix4(zUpToYUp);
  ctxScene.add(ctxStation);

  const trackB2 = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshStandardMaterial());
  trackB2.position.set(10, 20, -9.8); // Z-up: x=10, y=20 (north), z=-9.8 (up) → Y-up: (10, -9.8, -20)
  trackB2.userData = { kanizu: { floor: -2, z: -9.8 } };
  ctxStation.add(trackB2);

  const trackB1ByZ = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshStandardMaterial());
  trackB1ByZ.position.set(5, -4, -5.2);
  trackB1ByZ.userData = { kanizu: { z: -5.2 } };
  ctxStation.add(trackB1ByZ);

  const untaggedCtx = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshStandardMaterial());
  untaggedCtx.position.set(0, 12, 3);
  ctxStation.add(untaggedCtx);

  const simplePrepare = (obj: THREE.Object3D) => {
    const materials: THREE.Material[] = [];
    const meshes: THREE.Mesh[] = [];
    obj.traverse((o) => {
      const m = o as THREE.Mesh;
      if (!m.isMesh) return;
      meshes.push(m);
      const mat = (m.material as THREE.Material).clone();
      m.material = mat;
      materials.push(mat);
    });
    return { materials, meshes };
  };

  const ctxRes = attachContextScene(
    ctxScene,
    root,
    [
      { node: b2Node, ordinal: -2, rawZM: -9 },
      { node: b1Node, ordinal: -1, rawZM: -4.5 },
      { node: f1Node, ordinal: 0, rawZM: 0 },
    ],
    simplePrepare,
  );
  if (ctxRes.attachedToFloor !== 2 || ctxRes.attachedToRoot !== 1) {
    fail(`expected 2 floor-attached + 1 root-attached context meshes, got ${JSON.stringify(ctxRes)}`);
  }
  if (trackB2.parent !== b2Node.group || b2Node.fadeMaterials.length !== 1) {
    fail('trackB2 must attach to B2F floor group and add its material to fadeMaterials');
  }
  if (trackB1ByZ.parent !== b1Node.group || b1Node.fadeMaterials.length !== 1) {
    fail('trackB1ByZ must match B1F by z and add its material to fadeMaterials');
  }
  if (untaggedCtx.parent !== root) {
    fail('untagged context mesh must attach to root');
  }
  root.updateMatrixWorld(true);
  const wPos = new THREE.Vector3().setFromMatrixPosition(trackB2.matrixWorld);
  if (Math.abs(wPos.x - 10) > 1e-4 || Math.abs(wPos.y - -9.8) > 1e-4 || Math.abs(wPos.z - -20) > 1e-4) {
    fail(`context track lost Z-up→Y-up transform: got (${wPos.x.toFixed(2)}, ${wPos.y.toFixed(2)}, ${wPos.z.toFixed(2)})`);
  }

  // 10c. circulation_glb: batched mesh + split per-connector mesh with kanizu ordinals
  const circCtx = {
    levelIds: new Set(dedup.floors.map((f) => f.levelId)),
    levelAlias: dedup.levelAlias,
    shortToId: new Map(dedup.floors.map((f) => [f.shortName, f.levelId])),
    ordinalToId: new Map(dedup.floors.map((f) => [f.ordinal, f.levelId])),
  };
  const circBatchedGroup = new THREE.Group();
  const batchedScene = new THREE.Group();
  const batchedStation = new THREE.Group();
  batchedStation.applyMatrix4(zUpToYUp);
  const batchedHolder = new THREE.Group();
  const batchedPrim = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshStandardMaterial());
  batchedPrim.position.set(2, 6, -4.5);
  const metaEmpty = new THREE.Object3D();
  metaEmpty.userData = { kanizu: { fromOrdinal: -2, toOrdinal: -1, kind: 'stairs' } };
  batchedHolder.add(batchedPrim, metaEmpty);
  batchedStation.add(batchedHolder);
  batchedScene.add(batchedStation);
  const batchedConns = attachCirculationScene(batchedScene, circBatchedGroup, circCtx, simplePrepare);
  if (batchedConns.length !== 1 || batchedConns[0].loLevelId !== null || batchedConns[0].hiLevelId !== null) {
    fail(`batched circulation should yield 1 connector with null levels, got ${batchedConns.length}`);
  }
  circBatchedGroup.updateMatrixWorld(true);
  const bPos = new THREE.Vector3().setFromMatrixPosition(batchedPrim.matrixWorld);
  if (Math.abs(bPos.x - 2) > 1e-4 || Math.abs(bPos.y - -4.5) > 1e-4 || Math.abs(bPos.z - -6) > 1e-4) {
    fail(`batched circulation lost Z-up→Y-up transform: got (${bPos.x.toFixed(2)}, ${bPos.y.toFixed(2)}, ${bPos.z.toFixed(2)})`);
  }

  const circSplitGroup = new THREE.Group();
  const splitScene = new THREE.Group();
  const splitStation = new THREE.Group();
  splitStation.applyMatrix4(zUpToYUp);
  const stairPart = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshStandardMaterial());
  stairPart.position.set(3, 8, -7);
  stairPart.userData = { kanizu: { fromOrdinal: -1, toOrdinal: -2, kind: 'stairs' } };
  const elevPart = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshStandardMaterial());
  elevPart.userData = { connector: 'elevator', floor_lo: 'bldg-b-b2', floor_hi: '1F', connector_id: 'EV-SYN-1' };
  splitStation.add(stairPart, elevPart);
  splitScene.add(splitStation);
  const splitConns = attachCirculationScene(splitScene, circSplitGroup, circCtx, simplePrepare);
  if (splitConns.length !== 2) fail(`expected 2 split connectors, got ${splitConns.length}`);
  const sConn = splitConns.find((c) => c.kind === 'stairs');
  const eConn = splitConns.find((c) => c.kind === 'elevator');
  if (sConn?.loLevelId !== b2Canonical || sConn?.hiLevelId !== b1Canonical) {
    fail(`kanizu ordinal connector should resolve lo=${b2Canonical}, hi=${b1Canonical}; got ${sConn?.loLevelId}/${sConn?.hiLevelId}`);
  }
  if (eConn?.loLevelId !== b2Canonical || eConn?.hiLevelId !== 'bldg-a-1f' || eConn?.id !== 'EV-SYN-1') {
    fail(`aliased floor_lo/short_name connector failed: got ${JSON.stringify({ id: eConn?.id, lo: eConn?.loLevelId, hi: eConn?.hiLevelId })}`);
  }
  circSplitGroup.updateMatrixWorld(true);
  const sPos = new THREE.Vector3().setFromMatrixPosition(stairPart.matrixWorld);
  if (Math.abs(sPos.x - 3) > 1e-4 || Math.abs(sPos.y - -7) > 1e-4 || Math.abs(sPos.z - -8) > 1e-4) {
    fail(`split circulation lost Z-up→Y-up transform: got (${sPos.x.toFixed(2)}, ${sPos.y.toFixed(2)}, ${sPos.z.toFixed(2)})`);
  }

  // 10d. Expanded CATEGORY_MAP, restroom sub-category flags & icon_id fallback
  if (mapPoiCategory('coinlocker').category !== 'locker') fail('coinlocker must map to locker');
  if (mapPoiCategory('faregate').category !== 'gate') fail('faregate must map to gate');
  if (mapPoiCategory('ticketing').category !== 'info') fail('ticketing must map to info');
  if (mapPoiCategory('atm').category !== 'info') fail('atm must map to info');
  if (mapPoiCategory('firstaid').category !== 'info') fail('firstaid must map to info');
  if (mapPoiCategory('bus').category !== 'platform') fail('bus must map to platform');
  if (mapPoiCategory('foodservice').category !== 'food') fail('foodservice must map to food');
  if (mapPoiCategory('room').category !== 'shop') fail('room must map to shop');
  if (mapPoiCategory('convenience').category !== 'shop') fail('convenience must map to shop');

  const wc = mapPoiCategory('restroom.wheelchair');
  if (wc.category !== 'restroom' || !wc.restroom?.accessible || !wc.accessibleHint) {
    fail('restroom.wheelchair must map to restroom with accessible flag');
  }
  const male = mapPoiCategory('restroom.male');
  if (male.category !== 'restroom' || !male.restroom?.men || male.restroom.women) {
    fail('restroom.male must set men=true, women=false');
  }
  const female = mapPoiCategory('restroom.female');
  if (female.category !== 'restroom' || !female.restroom?.women || female.restroom.men) {
    fail('restroom.female must set women=true, men=false');
  }
  const mothers = mapPoiCategory('mothersroom');
  if (mothers.category !== 'restroom' || !mothers.restroom?.diaper) {
    fail('mothersroom must map to restroom with diaper=true');
  }
  const iconFallback = mapPoiCategory('unspecified', 'coinlocker');
  if (iconFallback.category !== 'locker') fail('unspecified category must fall back to icon_id');
  const iconRestroom = mapPoiCategory('unspecified', 'restroom.wheelchair');
  if (iconRestroom.category !== 'restroom' || !iconRestroom.restroom?.accessible) {
    fail('unspecified category with restroom.wheelchair icon_id must populate restroom flags');
  }

  // 10e. prepareSceneObject() remaps aliased userData.level_id & userData.levelId on child nodes
  {
    const remap = (id: string) => dedup.levelAlias.get(id) ?? id;
    const floorRoot = new THREE.Group();
    floorRoot.userData.levelId = b2Canonical;
    const subGroup = new THREE.Group();
    subGroup.userData.level_id = 'bldg-b-b2';
    const childMesh = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshStandardMaterial());
    childMesh.userData = { level_id: 'bldg-b-b2', levelId: 'bldg-c-b2', unit_id: 'syn-unit-1' };
    subGroup.add(childMesh);
    floorRoot.add(subGroup);

    const unitMeshes = new Map<string, THREE.Mesh[]>();
    prepareSceneObject(floorRoot, unitMeshes, remap);
    if (subGroup.userData.level_id !== b2Canonical) {
      fail(`prepareSceneObject must remap group userData.level_id to ${b2Canonical}, got ${subGroup.userData.level_id}`);
    }
    if (childMesh.userData.level_id !== b2Canonical || childMesh.userData.levelId !== b2Canonical) {
      fail(
        `prepareSceneObject must remap mesh userData.level_id/levelId to ${b2Canonical}, got ${JSON.stringify(childMesh.userData)}`,
      );
    }
    if (unitMeshes.get('syn-unit-1')?.length !== 1) {
      fail('prepareSceneObject must index unit meshes');
    }
  }

  // 10f. End-to-end loadKnznav() with root-level graph.json & poi_index.json, ./-prefixed entries,
  //      skipped unreferenced files, and child GLB userData.level_id / levelId remapping
  {
    const makeMinimalGlb = (nodes: { name: string; mesh?: number; extras?: Record<string, unknown> }[]): Uint8Array => {
      const positions = new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]);
      const binRaw = new Uint8Array(positions.buffer);
      const binPad = (4 - (binRaw.byteLength % 4)) % 4;
      const binChunkLen = binRaw.byteLength + binPad;
      const gltfJson = JSON.stringify({
        asset: { version: '2.0' },
        scene: 0,
        scenes: [{ nodes: nodes.map((_, i) => i) }],
        nodes,
        meshes: [{ primitives: [{ attributes: { POSITION: 0 } }] }],
        buffers: [{ byteLength: binRaw.byteLength }],
        bufferViews: [{ buffer: 0, byteOffset: 0, byteLength: binRaw.byteLength, target: 34962 }],
        accessors: [{ bufferView: 0, componentType: 5126, count: 3, type: 'VEC3', min: [0, 0, 0], max: [1, 1, 0] }],
      });
      const jsonRaw = strToU8(gltfJson);
      const jsonPad = (4 - (jsonRaw.byteLength % 4)) % 4;
      const jsonChunkLen = jsonRaw.byteLength + jsonPad;
      const totalLen = 12 + 8 + jsonChunkLen + 8 + binChunkLen;
      const out = new Uint8Array(totalLen);
      const dv = new DataView(out.buffer);
      dv.setUint32(0, 0x46546c67, true); // 'glTF'
      dv.setUint32(4, 2, true);
      dv.setUint32(8, totalLen, true);
      dv.setUint32(12, jsonChunkLen, true);
      dv.setUint32(16, 0x4e4f534a, true); // 'JSON'
      out.set(jsonRaw, 20);
      for (let i = 0; i < jsonPad; i++) out[20 + jsonRaw.byteLength + i] = 0x20;
      const binOffset = 20 + jsonChunkLen;
      dv.setUint32(binOffset, binChunkLen, true);
      dv.setUint32(binOffset + 4, 0x004e4942, true); // 'BIN\0'
      out.set(binRaw, binOffset + 8);
      return out;
    };

    const floorGlb = makeMinimalGlb([
      { name: 'unit-snake', mesh: 0, extras: { level_id: 'bldg-b-b2', unit_id: 'u-snake' } },
      { name: 'unit-camel', mesh: 0, extras: { levelId: 'bldg-c-b2', unitId: 'u-camel' } },
    ]);
    const circGlb = makeMinimalGlb([
      {
        name: 'conn-short-alias',
        mesh: 0,
        extras: { connector: 'elevator', floor_lo: 'B2', floor_hi: 'MB2', connector_id: 'EV-ALIAS-SHORT' },
      },
      {
        name: 'conn-ord-alias',
        mesh: 0,
        extras: { kanizu: { fromOrdinal: -1, toOrdinal: -2, kind: 'stairs' } },
      },
    ]);
    const ctxGlb = makeMinimalGlb([
      { name: 'ctx-alias-ord', mesh: 0, extras: { kanizu: { floor: -1 } } },
    ]);
    const synManifest = {
      schema_version: '1.0',
      station_id: 'syn-root-paths',
      name: { ja: '合成駅', en: 'Synthetic Hub' },
      generated_at: '2026-12-04T00:00:00Z',
      anchor: { lon: 141.25, lat: 34.25, elev_m: 0 },
      floors: [
        { level_id: 'bldg-a-b2', ordinal: -2, short_name: 'B2F', z_m: -9, glb_path: 'floors/b2f.glb' },
        { level_id: 'bldg-b-b2', ordinal: -2, short_name: 'B2', z_m: -9, glb_path: './floors/b2f.glb' },
        { level_id: 'bldg-c-b2', ordinal: -1, short_name: 'MB2', z_m: -9, glb_path: 'floors/b2f.glb' },
      ],
      entries: {
        network_graph: 'graph.json',
        poi_index: './poi_index.json',
        circulation_glb: './circulation.glb',
        context_glb: './context.glb',
      },
      credits: ['Synthetic test'],
    };
    const synGraph = {
      schema_version: '1.0',
      nodes: [
        { id: 0, lon: 141.25, lat: 34.25, level_id: 'bldg-b-b2', z_m: -9, kind: 'entrance' },
        { id: 1, lon: 141.2501, lat: 34.25, level_id: 'bldg-c-b2', z_m: -9, kind: 'walk' },
      ],
      edges: [{ id: 0, from: 0, to: 1, cost_m: 10, step_free: true, one_way: false }],
    };
    const synPois = [
      {
        poi_id: 'poi-syn-1',
        name: { ja: 'コインロッカー', en: 'Coin Locker' },
        category: 'coinlocker',
        level_id: 'bldg-c-b2',
        nearest_node_id: 1,
      },
    ];
    const zipBytes = zipSync({
      './manifest.json': strToU8(JSON.stringify(synManifest)),
      './graph.json': strToU8(JSON.stringify(synGraph)),
      'poi_index.json': strToU8(JSON.stringify(synPois)),
      './floors/b2f.glb': [floorGlb, { level: 0 }],
      './circulation.glb': [circGlb, { level: 0 }],
      './context.glb': [ctxGlb, { level: 0 }],
      'imdf/unit.geojson': strToU8('not-needed-imdf-payload'),
      '3d/unreferenced.glb': strToU8('not-a-valid-glb-and-should-be-skipped'),
    });
    const zipBuf = zipBytes.buffer.slice(zipBytes.byteOffset, zipBytes.byteOffset + zipBytes.byteLength) as ArrayBuffer;
    const loaded = await loadKnznav(zipBuf);
    if (loaded.station.floors.length !== 1 || loaded.station.floors[0].levelId !== 'bldg-a-b2') {
      fail(`expected 1 canonical floor bldg-a-b2 from synthetic .knznav, got ${JSON.stringify(loaded.station.floors)}`);
    }
    if (loaded.station.graph.nodes.some((n) => n.levelId !== 'bldg-a-b2')) {
      fail('all graph nodes in synthetic .knznav must remap to canonical levelId');
    }
    if (loaded.station.pois.length !== 1 || loaded.station.pois[0].levelId !== 'bldg-a-b2') {
      fail(`expected 1 POI on canonical levelId bldg-a-b2, got ${JSON.stringify(loaded.station.pois)}`);
    }
    const shortAliasConn = loaded.content.connectors.find((c) => c.id === 'EV-ALIAS-SHORT');
    if (shortAliasConn?.loLevelId !== 'bldg-a-b2' || shortAliasConn?.hiLevelId !== 'bldg-a-b2') {
      fail(
        `connector referencing deduplicated short_name must resolve to bldg-a-b2, got ${JSON.stringify({ lo: shortAliasConn?.loLevelId, hi: shortAliasConn?.hiLevelId })}`,
      );
    }
    const ordAliasConn = loaded.content.connectors.find((c) => c.kind === 'stairs');
    if (ordAliasConn?.loLevelId !== 'bldg-a-b2' || ordAliasConn?.hiLevelId !== 'bldg-a-b2') {
      fail(
        `connector referencing deduplicated ordinal must resolve to bldg-a-b2, got ${JSON.stringify({ lo: ordAliasConn?.loLevelId, hi: ordAliasConn?.hiLevelId })}`,
      );
    }
    if (!loaded.content.floors[0].group.getObjectByName('ctx-alias-ord')) {
      fail('context mesh referencing deduplicated ordinal must attach to canonical floor group bldg-a-b2');
    }
    let foundSnake = false;
    let foundCamel = false;
    loaded.content.floors[0].group.traverse((o) => {
      if (o.name === 'unit-snake') {
        foundSnake = true;
        if (o.userData.level_id !== 'bldg-a-b2') {
          fail(`GLB child unit-snake userData.level_id must remap to bldg-a-b2, got ${o.userData.level_id}`);
        }
      }
      if (o.name === 'unit-camel') {
        foundCamel = true;
        if (o.userData.levelId !== 'bldg-a-b2') {
          fail(`GLB child unit-camel userData.levelId must remap to bldg-a-b2, got ${o.userData.levelId}`);
        }
      }
    });
    if (!foundSnake || !foundCamel) {
      fail(`expected both GLB child meshes (unit-snake, unit-camel) in loaded floor group`);
    }
    loaded.content.dispose();

    // v1.2: no pre-baked circulation_glb. Connectors come from the graph (and a stair the
    // export mislabels step-free never reaches a step-free route), or from the fallback GLB.
    const v12Graph = {
      schema_version: '1.2',
      nodes: [
        { id: 0, lon: 141.25, lat: 34.25, level_id: 'lvl-1f', z_m: 0, kind: 'entrance' },
        { id: 1, lon: 141.25, lat: 34.2501, level_id: 'lvl-2f', z_m: 5, kind: 'walk' },
        { id: 2, lon: 141.2502, lat: 34.25, level_id: 'lvl-1f', z_m: 0, kind: 'elevator' },
        { id: 3, lon: 141.2502, lat: 34.2501, level_id: 'lvl-2f', z_m: 5, kind: 'elevator' },
      ],
      edges: [
        { id: 0, from: 0, to: 1, cost_m: 12, step_free: true, one_way: false, connector: 'stairs', asset_id: 'ST-1', via: [[141.25, 34.25005, 2.5]] },
        { id: 1, from: 0, to: 2, cost_m: 18, step_free: true, one_way: false },
        { id: 2, from: 2, to: 3, cost_m: 30, step_free: true, one_way: false, connector: 'elevator', asset_id: 'EV-1' },
        { id: 3, from: 3, to: 1, cost_m: 18, step_free: true, one_way: false },
      ],
    };
    const v12Zip = (entries: Record<string, string>, extra: Record<string, Uint8Array | [Uint8Array, { level: 0 }]>) => {
      const manifest = {
        schema_version: '1.2',
        station_id: 'syn-v12',
        name: { ja: '合成駅', en: 'Synthetic Hub' },
        content_hash: `sha256:${'c'.repeat(64)}`,
        anchor: { lon: 141.25, lat: 34.25, elev_m: 0 },
        floors: [
          { level_id: 'lvl-1f', ordinal: 0, short_name: '1F', z_m: 0, glb_path: '3d/floors/1f.glb' },
          { level_id: 'lvl-2f', ordinal: 1, short_name: '2F', z_m: 5, glb_path: '3d/floors/2f.glb' },
        ],
        entries: { network_graph: 'network/graph.json', poi_index: 'network/poi_index.json', ...entries },
        asset_catalog_version: 'synthetic-props-v1',
        mesh_encoding: { quantized: true, vertex_stride_bytes: 20 },
      };
      const bytes = zipSync({
        'manifest.json': strToU8(JSON.stringify(manifest)),
        'network/graph.json': strToU8(JSON.stringify(v12Graph)),
        'network/poi_index.json': strToU8('[]'),
        '3d/floors/1f.glb': [floorGlb, { level: 0 }],
        '3d/floors/2f.glb': [floorGlb, { level: 0 }],
        '3d/circulation.json': strToU8('{"schema_version":"1.0","assemblies":[]}'),
        '3d/instances.json': strToU8('{"instances":[]}'),
        ...extra,
      });
      return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
    };
    const specOnly = await loadKnznav(v12Zip({ circulation_spec: '3d/circulation.json', prop_instances: '3d/instances.json' }, {}));
    const markers = specOnly.content.connectors;
    const ev = markers.find((c) => c.id === 'EV-1');
    const st = markers.find((c) => c.id === 'ST-1');
    if (markers.length !== 2 || ev?.kind !== 'elevator' || st?.kind !== 'stairs') {
      fail(`v1.2 bundle without circulation_glb must synthesize one marker per vertical connector, got ${JSON.stringify(markers.map((c) => [c.id, c.kind]))}`);
    }
    if (ev?.loLevelId !== 'lvl-1f' || ev?.hiLevelId !== 'lvl-2f' || st?.group.children.length !== 2) {
      fail('connector markers must span their levels and follow the edge via points');
    }
    if (specOnly.station.graph.edges.find((e) => e.connectorId === 'ST-1')?.stepFree !== false) fail('a stair labelled step_free must load as not step-free');
    const v12Fast = findRoute(specOnly.station.graph, 0, 1, { profile: 'fastest' });
    const v12StepFree = findRoute(specOnly.station.graph, 0, 1, { profile: 'stepfree' });
    if (!v12Fast?.hops.some((h) => h.edge.connectorId === 'ST-1')) fail('fastest should still climb the stairs');
    if (!v12StepFree || v12StepFree.hops.some((h) => h.edge.connector === 'stairs') || !v12StepFree.hops.some((h) => h.edge.connectorId === 'EV-1')) {
      fail('a mislabelled stair must never appear on a step-free route');
    }
    specOnly.content.dispose();

    const withFallback = await loadKnznav(
      v12Zip({ circulation_spec: '3d/circulation.json', circulation_fallback_glb: '3d/circulation_fallback.glb' }, { '3d/circulation_fallback.glb': [circGlb, { level: 0 }] }),
    );
    // The fallback mesh loads, and the graph connectors it does not bake keep their markers.
    const fromGlb = withFallback.content.connectors;
    const marker = (id: string) => fromGlb.find((c) => c.id === id && c.group.name === `connector:${id}`);
    if (!fromGlb.some((c) => c.id === 'EV-ALIAS-SHORT') || marker('EV-1')?.kind !== 'elevator' || marker('ST-1')?.kind !== 'stairs') {
      fail(`circulation_fallback_glb must load alongside markers for every connector it lacks, got ${JSON.stringify(fromGlb.map((c) => [c.id, c.kind]))}`);
    }
    withFallback.content.dispose();

    // One irregular stair baked in the fallback replaces only its own marker.
    const stairGlb = makeMinimalGlb([
      { name: 'irregular-stair', mesh: 0, extras: { connector: 'stairs', floor_lo: '1F', floor_hi: '2F', connector_id: 'ST-1' } },
    ]);
    const partial = await loadKnznav(
      v12Zip({ circulation_spec: '3d/circulation.json', circulation_fallback_glb: '3d/circulation_fallback.glb' }, { '3d/circulation_fallback.glb': [stairGlb, { level: 0 }] }),
    );
    const partialConnectors = partial.content.connectors;
    const stairs = partialConnectors.filter((c) => c.id === 'ST-1');
    const elevators = partialConnectors.filter((c) => c.id === 'EV-1');
    if (stairs.length !== 1 || stairs[0].group.name === 'connector:ST-1' || elevators.length !== 1 || elevators[0].group.name !== 'connector:EV-1') {
      fail(`a fallback stair must hide only its own marker, got ${JSON.stringify(partialConnectors.map((c) => [c.id, c.kind, c.group.name]))}`);
    }
    partial.content.dispose();

    // Step-free routing refuses stairs and escalators even on a graph whose edges claim otherwise.
    const claimsStepFree = { id: 9, from: 0, to: 1, costM: 10, stepFree: true, oneWay: false, fareGate: false } as const;
    for (const connector of ['stairs', 'escalator'] as const) {
      if (edgeCost({ ...claimsStepFree, connector }, { profile: 'stepfree' }) !== Infinity) fail(`edgeCost must refuse a "step-free" ${connector} under stepfree`);
    }
    if (edgeCost({ ...claimsStepFree, connector: 'elevator' }, { profile: 'stepfree' }) !== 10) fail('edgeCost must still admit a step-free elevator');
  }

  if (failures === beforeLoader) {
    console.log('  ✓ floor deduplication, context_glb, circulation (incl. v1.2 fallback & graph markers), categories, manifest-driven unzip, and child levelId remapping passed');
  }
}

console.log('\n11. Store Pages matching, safe hero_image URL resolution, and synthetic fixtures');
{
  const beforeStores = failures;

  // 11a. Every built-in synthetic StoreProfile resolves to a synthetic Sakuramachi POI by exact poi_id
  if (SYNTHETIC_STORE_PROFILES.length < 3) {
    fail(`expected at least 3 synthetic store profiles, got ${SYNTHETIC_STORE_PROFILES.length}`);
  }
  for (const sp of SYNTHETIC_STORE_PROFILES) {
    const targetPoi = station.pois.find((p) => p.id === sp.poi_id);
    if (!targetPoi) {
      fail(`synthetic store profile ${sp.display_name_en} (${sp.poi_id}) does not match any Sakuramachi POI`);
    } else if (matchStoreProfile(targetPoi, SYNTHETIC_STORE_PROFILES)?.poi_id !== sp.poi_id) {
      fail(`matchStoreProfile failed exact poi_id lookup for ${sp.display_name_en}`);
    }
  }
  if (useApp.getState().storeProfiles.length !== SYNTHETIC_STORE_PROFILES.length) {
    fail('Zustand store must pre-populate storeProfiles with synthetic profiles');
  }

  // 11b. Exact poi_id priority + NFKC-normalized case-insensitive name fallback + unmatched returns undefined
  const samplePoi = station.pois.find((p) => p.name.en === 'Todaisha Coffee')!;
  const unmatchedPoi = station.pois.find((p) => p.category === 'restroom')!;
  const customStores: StoreProfile[] = [
    {
      poi_id: 'other-id-1',
      match_names: ['  ＴＯＤＡＩＳＨＡ　ｃｏｆｆｅｅ  '],
      display_name_ja: '別名カフェ',
      display_name_en: 'Alias Cafe',
      category_badge: 'Cafe',
      description_ja: '説明',
      description_en: 'Desc',
    },
    {
      poi_id: samplePoi.id,
      display_name_ja: '厳密一致カフェ',
      display_name_en: 'Exact Match Cafe',
      category_badge: 'Cafe',
      description_ja: '説明',
      description_en: 'Desc',
    },
  ];
  const exactHit = matchStoreProfile(samplePoi, customStores);
  if (exactHit?.display_name_en !== 'Exact Match Cafe') {
    fail(`exact poi_id match must take precedence over name fallback; got ${exactHit?.display_name_en}`);
  }
  const fallbackHit = matchStoreProfile(samplePoi, [customStores[0]]);
  if (fallbackHit?.display_name_en !== 'Alias Cafe') {
    fail(`NFKC case-insensitive match_names fallback failed; got ${fallbackHit?.display_name_en}`);
  }
  const displayFallback = matchStoreProfile(
    { ...samplePoi, id: 'non-existent-id', name: { ja: '　珈琲　灯台舎 ', en: 'Unrelated Name' } },
    SYNTHETIC_STORE_PROFILES,
  );
  if (displayFallback?.display_name_ja !== '珈琲 灯台舎') {
    fail(`NFKC display_name_ja fallback failed; got ${displayFallback?.display_name_ja}`);
  }
  if (matchStoreProfile(unmatchedPoi, SYNTHETIC_STORE_PROFILES) !== undefined) {
    fail('unmatched restroom POI must return undefined from matchStoreProfile');
  }
  if (
    matchStoreProfile(
      { ...unmatchedPoi, id: '' },
      [
        {
          poi_id: '',
          display_name_ja: '空ID',
          display_name_en: 'Empty ID',
          category_badge: 'Shop',
          description_ja: '説明',
          description_en: 'Desc',
        },
      ],
    ) !== undefined
  ) {
    fail('empty poi_id must not falsely match empty poi.id');
  }

  // 11c. Safe hero_image URL resolution (relative, prefixed, data:image, https only, rejecting traversal & encoded bypasses)
  if (resolveHeroImageUrl('images/cafe.jpg') !== '/__demo-stores/images/cafe.jpg') {
    fail(`relative hero_image resolution failed: ${resolveHeroImageUrl('images/cafe.jpg')}`);
  }
  if (resolveHeroImageUrl('./images/sub/hero.webp') !== '/__demo-stores/images/sub/hero.webp') {
    fail(`dot-relative hero_image resolution failed: ${resolveHeroImageUrl('./images/sub/hero.webp')}`);
  }
  if (resolveHeroImageUrl('/__demo-stores/images/a.png') !== '/__demo-stores/images/a.png') {
    fail('already-prefixed /__demo-stores/ path should resolve cleanly');
  }
  if (!resolveHeroImageUrl('data:image/svg+xml;charset=utf-8,%3Csvg%3E%3C/svg%3E')?.startsWith('data:image/svg+xml')) {
    fail('data:image/svg+xml URI should be allowed');
  }
  if (resolveHeroImageUrl('https://example.com/hero.jpg') !== 'https://example.com/hero.jpg') {
    fail('https hero_image URL should be allowed');
  }
  for (const unsafe of [
    '../secret.json',
    'images/../../etc/passwd',
    '/__demo-stores/../secret.json',
    '%2e%2e/secret.json',
    '/__demo-stores/%2e%2e/secret.json',
    'http://127.0.0.1/x.jpg',
    'images/%2fetc/passwd',
    'images/%5csecret.jpg',
    'images/foo%00bar.jpg',
    'images/%zz.jpg',
    '/etc/passwd',
    'javascript:alert(1)',
    'data:text/html,<script>alert(1)</script>',
    'images\\foo.jpg',
    '   ',
  ]) {
    if (resolveHeroImageUrl(unsafe) !== undefined) {
      fail(`unsafe hero_image value "${unsafe}" must return undefined`);
    }
  }

  // setStoreProfiles must sanitize hero_image before storing
  useApp.getState().setStoreProfiles([
    {
      poi_id: 'san-test-1',
      display_name_ja: '検証店舗',
      display_name_en: 'Sanitize Test',
      category_badge: 'Shop',
      hero_image: '%2e%2e/secret.json',
      description_ja: '説明',
      description_en: 'Desc',
    },
  ]);
  if (useApp.getState().storeProfiles[0]?.hero_image !== undefined) {
    fail('setStoreProfiles must sanitize unsafe hero_image values to undefined');
  }
  useApp.getState().setStoreProfiles(SYNTHETIC_STORE_PROFILES);

  // 11d. Bilingual operator-neutral amenity tag formatting + passthrough
  if (formatStoreTag('Step-free', 'ja') !== '段差なし' || formatStoreTag('Tax-free', 'ja') !== '免税') {
    fail('known amenity tags must localize in Japanese');
  }
  if (
    formatStoreTag('Transit IC', 'ja') !== '交通系IC' ||
    formatStoreTag('交通系IC', 'en') !== 'Transit IC' ||
    formatStoreTag('Cashless', 'ja') !== 'キャッシュレス' ||
    formatStoreTag('Cash', 'ja') !== '現金' ||
    formatStoreTag('Custom Tag', 'ja') !== 'Custom Tag'
  ) {
    fail('operator-neutral payment tag localization or custom tag passthrough failed');
  }

  if (failures === beforeStores) {
    console.log('  ✓ StoreProfile matching, safe hero_image URL resolution, synthetic fixtures, and tag formatting passed');
  }
}

console.log('\n12. Coin Locker telemetry synthesis, hydration & monotonic package load guard');
{
  const beforeLockers = failures;

  // 12a. Deterministic S/M/L/XL synthesis
  const a1 = synthesizeLockerInfo('syn-locker-01');
  const a2 = synthesizeLockerInfo('syn-locker-01');
  if (JSON.stringify(a1) !== JSON.stringify(a2)) {
    fail('synthesizeLockerInfo must be deterministic for the same poiId');
  }
  const sizes = a1.rows.map((r) => r.size).join(',');
  if (sizes !== 'S,M,L,XL') {
    fail(`expected S,M,L,XL rows from synthesizeLockerInfo, got ${sizes}`);
  }
  const prices = a1.rows.map((r) => r.priceYen).join(',');
  if (prices !== '300,500,700,900') {
    fail(`expected yen rates 300,500,700,900, got ${prices}`);
  }
  for (const r of a1.rows) {
    if (r.free == null || r.free < 0 || r.free > r.total || !r.dimsCm) {
      fail(`invalid synthesized locker row: ${JSON.stringify(r)}`);
    }
  }
  const payMethods = extractLockerPaymentMethods(a1);
  if (!payMethods.includes('Transit IC')) {
    fail(`synthesized locker must include operator-neutral Transit IC payment method, got ${JSON.stringify(payMethods)}`);
  }
  const customPayLocker = {
    reservable: false,
    payment: { ja: 'QRコード決済', en: 'QR Code Pay' },
    rows: [{ size: 'S' as const, priceYen: 300, free: 2, total: 6, dimsCm: '35×35×57' }],
  };
  if (extractLockerPaymentMethods(customPayLocker, 'ja')[0] !== 'QRコード決済') {
    fail('extractLockerPaymentMethods fallback must respect ja locale');
  }
  if (extractLockerPaymentMethods(customPayLocker, 'en')[0] !== 'QR Code Pay') {
    fail('extractLockerPaymentMethods fallback must respect en locale');
  }

  // Bank status reflects full / few / available and active reservation
  if (
    lockerBankStatus({
      reservable: true,
      payment: { ja: '交通系IC', en: 'Transit IC' },
      rows: [{ size: 'S', priceYen: 300, free: 1, total: 10, dimsCm: '35×35×57' }],
    }) !== 'few'
  ) {
    fail('lockerBankStatus should report "few" when <=25% free');
  }
  if (
    lockerBankStatus(
      {
        reservable: true,
        payment: { ja: '交通系IC', en: 'Transit IC' },
        rows: [{ size: 'S', priceYen: 300, free: 1, total: 10, dimsCm: '35×35×57' }],
      },
      'S',
    ) !== 'full'
  ) {
    fail('lockerBankStatus must account for held reservation and report "full"');
  }

  // 12b. hydrateStationLockers leaves synthetic station untouched and hydrates .knznav lockers cleanly
  if (hydrateStationLockers(station) !== station) {
    fail('hydrateStationLockers must never mutate the synthetic station');
  }
  const knzStation = {
    ...station,
    meta: { ...station.meta, id: 'syn-knz-hub', source: 'knznav' as const },
    pois: [
      { ...station.pois[0], id: 'knz-locker-1', category: 'locker' as const, locker: undefined, counter: undefined },
      { ...station.pois[0], id: 'knz-locker-2', category: 'locker' as const, locker: undefined, counter: undefined },
      { ...station.pois[0], id: 'knz-shop-1', category: 'shop' as const, locker: undefined, counter: undefined },
    ],
  };
  const hydrated = hydrateStationLockers(knzStation);
  if (knzStation.pois[0].locker !== undefined) {
    fail('hydrateStationLockers must not mutate input station POIs in place');
  }
  if (hydrated.pois[0].locker?.rows.length !== 4 || hydrated.pois[1].locker?.rows.length !== 4) {
    fail('hydrateStationLockers must synthesize S/M/L/XL locker info for .knznav locker POIs');
  }
  if (hydrated.pois[2].locker !== undefined) {
    fail('hydrateStationLockers must not attach locker info to non-locker POIs');
  }
  const overrideInfo = {
    reservable: true,
    payment: { ja: '交通系IC・キャッシュレス', en: 'Transit IC · Cashless' },
    paymentMethods: ['Transit IC', 'Cashless'],
    rows: [{ size: 'XL' as const, priceYen: 900, free: 2, total: 4, dimsCm: '113×35×57' }],
  };
  const withOverride = hydrateStationLockers(hydrated, new Map([['knz-locker-1', overrideInfo]]));
  if (withOverride.pois[0].locker?.rows.length !== 1 || withOverride.pois[0].locker.rows[0].size !== 'XL') {
    fail('hydrateStationLockers must apply sidecar overrides when provided');
  }

  // 12c. Monotonic package load guard (superseding load & useSynthetic cancellation)
  const t1 = beginPackageLoad();
  if (!useApp.getState().loadingPackage || !isCurrentPackageLoad(t1.gen) || t1.signal.aborted) {
    fail('beginPackageLoad must immediately set loadingPackage=true with an active signal');
  }
  const t2 = beginPackageLoad();
  if (isCurrentPackageLoad(t1.gen) || !t1.signal.aborted) {
    fail('newer beginPackageLoad must abort and supersede prior in-flight load');
  }
  if (!isCurrentPackageLoad(t2.gen) || t2.signal.aborted) {
    fail('latest package load ticket must stay active');
  }
  finishPackageLoad(t1.gen);
  if (!useApp.getState().loadingPackage) {
    fail('stale finishPackageLoad must not clear loadingPackage while newer load is active');
  }
  useApp.getState().useSynthetic();
  if (isCurrentPackageLoad(t2.gen) || !t2.signal.aborted || useApp.getState().loadingPackage) {
    fail('useSynthetic must abort any in-flight package load and clear loadingPackage');
  }

  if (failures === beforeLockers) {
    console.log('  ✓ Coin Locker telemetry synthesis, sidecar hydration, and monotonic load guard passed');
  }
}

console.log('\n13. 3D route overview viewMode restore, DemoWalkSpeed, route scrubbing & pointAt heading interpolation');
{
  const beforeNav = failures;

  // 13a. preRouteViewMode save/restore and manual override handling
  const trackPoi = station.pois.find((p) => p.name.en.includes('Track 1'))!;
  useApp.getState().useSynthetic();
  useApp.getState().setViewMode('2d');
  if (useApp.getState().viewMode !== '2d') fail('expected initial 2d viewMode');

  useApp.getState().planRoute(trackPoi.id);
  let s = useApp.getState();
  if (s.mode !== 'route' || s.viewMode !== '3d' || s.preRouteViewMode !== '2d' || s.routeViewModeOverridden) {
    fail(`planRoute should auto-switch to 3d and save preRouteViewMode=2d, got ${JSON.stringify({ mode: s.mode, viewMode: s.viewMode, pre: s.preRouteViewMode, ovr: s.routeViewModeOverridden })}`);
  }
  useApp.getState().setProfile('stepfree');
  s = useApp.getState();
  if (s.viewMode !== '3d' || s.preRouteViewMode !== '2d') {
    fail('switching profile tabs must keep 3d overview and preserve preRouteViewMode');
  }
  useApp.getState().startNav();
  useApp.getState().endNav();
  s = useApp.getState();
  if (s.mode !== 'route' || s.viewMode !== '3d' || s.preRouteViewMode !== '2d') {
    fail('startNav -> endNav must return to 3d overview with preRouteViewMode intact');
  }
  useApp.getState().back();
  s = useApp.getState();
  if (s.viewMode !== '2d' || s.preRouteViewMode !== null) {
    fail(`back() from route preview should restore preRouteViewMode=2d, got ${s.viewMode} (pre=${s.preRouteViewMode})`);
  }

  // clearRoute() also restores preRouteViewMode cleanly
  useApp.getState().planRoute(trackPoi.id);
  if (useApp.getState().viewMode !== '3d') fail('planRoute should re-enter 3d overview');
  useApp.getState().clearRoute();
  s = useApp.getState();
  if (s.viewMode !== '2d' || s.preRouteViewMode !== null || s.routeTo !== null) {
    fail(`clearRoute() must restore preRouteViewMode=2d and clear routeTo`);
  }

  // Manual 2D/3D override during route preview is respected on exit
  useApp.getState().setViewMode('2d');
  useApp.getState().planRoute(trackPoi.id);
  useApp.getState().setViewMode('2d');
  useApp.getState().setViewMode('3d');
  if (!useApp.getState().routeViewModeOverridden) fail('manual setViewMode during route preview must set routeViewModeOverridden');
  useApp.getState().back();
  s = useApp.getState();
  if (s.viewMode !== '3d' || s.preRouteViewMode !== null || s.routeViewModeOverridden) {
    fail(`back() after manual 3D override must keep 3d, got ${s.viewMode}`);
  }

  // startMapPick from 2D must preserve preRouteViewMode='2d' upon resolveMapPoint,
  // and non-back exits (selectPoi, openCategory, openSearch(null)) must restore it and stop playback.
  useApp.getState().setViewMode('2d');
  useApp.getState().goHome();
  const nPickA = graph.nodes[0];
  useApp.getState().startMapPick('from');
  s = useApp.getState();
  if (s.preRouteViewMode !== null || s.viewMode !== '2d') {
    fail(`startMapPick must not clobber 2d before route resolves, got ${JSON.stringify({ viewMode: s.viewMode, pre: s.preRouteViewMode })}`);
  }
  useApp.getState().resolveMapPoint({ nodeId: nPickA.id, levelId: nPickA.levelId, x: nPickA.x, y: nPickA.y, z: nPickA.z });
  s = useApp.getState();
  if (s.viewMode !== '3d' || s.preRouteViewMode !== '2d' || s.routeViewModeOverridden) {
    fail(`resolveMapPoint after startMapPick should enter 3d saving preRouteViewMode=2d, got ${JSON.stringify({ viewMode: s.viewMode, pre: s.preRouteViewMode, ovr: s.routeViewModeOverridden })}`);
  }
  const otherPoi = station.pois.find((p) => p.id !== trackPoi.id)!;
  useApp.getState().selectPoi(otherPoi.id);
  s = useApp.getState();
  if (s.viewMode !== '2d' || s.preRouteViewMode !== null || s.playing) {
    fail(`selectPoi route exit must restore 2d and stop playing, got ${JSON.stringify({ viewMode: s.viewMode, pre: s.preRouteViewMode, playing: s.playing })}`);
  }

  // autoDemoWalk defaults to true on startNav; openCategory restores 2d and stops playing
  useApp.getState().planRoute(trackPoi.id);
  useApp.getState().startNav();
  if (!useApp.getState().playing) fail('startNav with autoDemoWalk=true must start playing automatically');
  useApp.getState().openCategory('restroom');
  s = useApp.getState();
  if (s.viewMode !== '2d' || s.preRouteViewMode !== null || s.playing) {
    fail(`openCategory route exit must restore 2d and stop playing, got ${JSON.stringify({ viewMode: s.viewMode, pre: s.preRouteViewMode, playing: s.playing })}`);
  }

  // openSearch('from') keeps preRouteViewMode; openSearch(null) exits and restores 2d
  useApp.getState().planRoute(trackPoi.id);
  useApp.getState().openSearch('from');
  if (useApp.getState().preRouteViewMode !== '2d') fail('openSearch(from) must preserve preRouteViewMode=2d');
  useApp.getState().openSearch(null);
  s = useApp.getState();
  if (s.viewMode !== '2d' || s.preRouteViewMode !== null || s.playing) {
    fail(`openSearch(null) route exit must restore 2d and stop playing, got ${JSON.stringify({ viewMode: s.viewMode, pre: s.preRouteViewMode, playing: s.playing })}`);
  }

  // autoDemoWalk=false keeps startNav paused; clearRoute / goHome / endNav reset hereNodeId
  useApp.getState().setAutoDemoWalk(false);
  useApp.getState().planRoute(trackPoi.id);
  useApp.getState().startNav();
  if (useApp.getState().playing) fail('startNav with autoDemoWalk=false must remain paused');
  const altNode = graph.nodes.find((n) => n.id !== station.hereNodeId && n.id !== trackPoi.nodeId)!;
  useApp.getState().rerouteFromNode(altNode.id);
  if (useApp.getState().hereNodeId !== altNode.id) fail('rerouteFromNode should update hereNodeId');
  useApp.getState().clearRoute();
  if (useApp.getState().hereNodeId !== station.hereNodeId) fail('clearRoute must reset hereNodeId to station.hereNodeId');
  useApp.getState().planRoute(trackPoi.id);
  useApp.getState().rerouteFromNode(altNode.id);
  useApp.getState().goHome();
  if (useApp.getState().hereNodeId !== station.hereNodeId) fail('goHome must reset hereNodeId to station.hereNodeId');
  useApp.getState().setAutoDemoWalk(true);
  useApp.getState().setViewMode('2d');
  useApp.getState().goHome();

  // 13b. DemoWalkSpeed multipliers and camera azimuth conversion
  if (DEMO_SPEED_MULTIPLIERS.join(',') !== '1,2,4') {
    fail(`expected DEMO_SPEED_MULTIPLIERS 1,2,4, got ${DEMO_SPEED_MULTIPLIERS.join(',')}`);
  }
  if (
    Math.abs(demoWalkSpeedMps(1) - 1.4) > 1e-9 ||
    Math.abs(demoWalkSpeedMps(2) - 2.8) > 1e-9 ||
    Math.abs(demoWalkSpeedMps(4) - 5.6) > 1e-9
  ) {
    fail(`DemoWalkSpeed m/s mismatch: 1x=${demoWalkSpeedMps(1)}, 2x=${demoWalkSpeedMps(2)}, 4x=${demoWalkSpeedMps(4)}`);
  }
  if (
    Math.abs(headingToCameraAzimuth(Math.PI / 2) - 0) > 1e-9 ||
    Math.abs(headingToCameraAzimuth(0) - -Math.PI / 2) > 1e-9 ||
    Math.abs(Math.abs(headingToCameraAzimuth(-Math.PI / 2)) - Math.PI) > 1e-9 ||
    Math.abs(headingToCameraAzimuth(Math.PI) - Math.PI / 2) > 1e-9
  ) {
    fail('headingToCameraAzimuth cardinal directions failed');
  }

  // 13c. Route progress scrubbing across a multi-floor journey
  const multiPath = findRoute(graph, station.hereNodeId, trackPoi.nodeId, { profile: 'fastest' })!;
  const multiRoute = buildGuidance(station, multiPath, trackPoi.name, here);
  const totalM = multiRoute.cumulative[multiRoute.cumulative.length - 1];
  const zOf = (id: string) => station.floors.find((f) => f.levelId === id)?.zM ?? 0;

  if (stepIndexAtProgress(multiRoute, 0) !== 1) fail('progress=0 must map to step 1');
  if (stepIndexAtProgress(multiRoute, totalM) !== multiRoute.steps.length - 1) {
    fail('progress=total must map to final arrive step');
  }
  const remStart = remainingAtProgress(multiRoute, 0);
  const remMid = remainingAtProgress(multiRoute, totalM * 0.5);
  const remEnd = remainingAtProgress(multiRoute, totalM);
  if (remStart.arrived || remMid.arrived || !remEnd.arrived) {
    fail('remainingAtProgress arrived flag mismatch');
  }
  if (!(remStart.remainingM > remMid.remainingM && remMid.remainingM > remEnd.remainingM && remEnd.remainingM === 0)) {
    fail('remainingAtProgress metres must decrease monotonically to 0');
  }
  if (!(remStart.remainingS > remMid.remainingS && remMid.remainingS > 0 && remEnd.remainingS === 0)) {
    fail('remainingAtProgress seconds must decrease monotonically to 0');
  }
  const connStep = multiRoute.steps.find((st) => st.toLevelId);
  if (!connStep) {
    fail('expected a floor-changing step on Track 1 route');
  } else {
    const connIdx = multiRoute.steps.indexOf(connStep);
    const connStartM = multiRoute.cumulative[connStep.ptRange[0]];
    const connEndM = multiRoute.cumulative[connStep.ptRange[1]];
    const connMidM = (connStartM + connEndM) / 2;
    if (stepIndexAtProgress(multiRoute, connMidM) !== connIdx) {
      fail(`scrubbing to midpoint of connector step should resolve step ${connIdx}, got ${stepIndexAtProgress(multiRoute, connMidM)}`);
    }
    const expectedHigher = zOf(connStep.toLevelId!) > zOf(connStep.levelId) ? connStep.toLevelId! : connStep.levelId;
    if (levelAtProgress(multiRoute, connMidM, '3d', zOf) !== expectedHigher) {
      fail(`3D levelAtProgress during connector should focus higher floor ${expectedHigher}`);
    }
    if (levelAtProgress(multiRoute, totalM, '2d', zOf) !== trackPoi.levelId) {
      fail(`2D levelAtProgress at destination should focus ${trackPoi.levelId}`);
    }
  }

  // 13c-bis. Multi-segment connector hops must never flip-flop floors in 2D or 3D levelAtProgress
  {
    let routesChecked = 0;
    let multiSegFloorHopsChecked = 0;
    const samplePois = station.pois.slice(0, 16);
    for (const fromPoi of samplePois) {
      for (const toPoi of samplePois) {
        if (fromPoi.levelId === toPoi.levelId) continue;
        for (const profile of ['fastest', 'stepfree'] as const) {
          const path = findRoute(graph, fromPoi.nodeId, toPoi.nodeId, { profile });
          if (!path || path.hops.length === 0) continue;
          const guided = buildGuidance(station, path, toPoi.name, fromPoi.name);
          routesChecked++;
          const { points, cumulative } = guided;
          // Group point indices by hop index to inspect every floor-changing hop span.
          for (let hIdx = 0; hIdx < path.hops.length; hIdx++) {
            const hop = path.hops[hIdx];
            if (hop.from.levelId === hop.to.levelId) continue;
            let firstPt = -1;
            let lastPt = -1;
            for (let k = 0; k < points.length; k++) {
              if (points[k].hop === hIdx) {
                if (firstPt === -1) firstPt = k;
                lastPt = k;
              }
            }
            if (firstPt === -1 || lastPt === -1) continue;
            const hopStartPt = firstPt > 0 ? firstPt - 1 : 0;
            const segCount = lastPt - hopStartPt;
            if (segCount > 1) multiSegFloorHopsChecked++;
            const startD = cumulative[hopStartPt];
            const endD = cumulative[lastPt];
            if (endD - startD <= 1e-6) continue;
            for (const vm of ['2d', '3d'] as const) {
              const seen = new Set<string>();
              let prevLvl: string | null = null;
              const samples = 24;
              for (let s = 1; s <= samples; s++) {
                const d = startD + ((endD - startD) * s) / samples;
                const lvl = levelAtProgress(guided, d, vm, zOf);
                if (prevLvl !== null && lvl !== prevLvl && seen.has(lvl)) {
                  fail(
                    `levelAtProgress(${vm}) flip-flopped back to ${lvl} inside hop ${hIdx} (${hop.from.levelId}→${hop.to.levelId}, ${segCount} segs) on ${fromPoi.name.en}→${toPoi.name.en} (${profile})`,
                  );
                  break;
                }
                seen.add(lvl);
                prevLvl = lvl;
              }
            }
          }
        }
      }
    }
    if (routesChecked < 50 || multiSegFloorHopsChecked === 0) {
      fail(
        `expected >=50 multi-floor routes with multi-segment connector hops, checked ${routesChecked} routes and ${multiSegFloorHopsChecked} multi-seg hops`,
      );
    }
  }

  // 13d. pointAt smooth corner heading interpolation + vertical connector fallback
  const dummyEdge = { id: 0, from: 0, to: 1, costM: 10, stepFree: true, oneWay: false, fareGate: false, connector: null } as const;
  const dummyNode = (id: number, x: number, y: number, z: number, levelId = '1F') => ({ id, x, y, z, levelId, kind: 'walk' as const });
  const lRoute: GuidedRoute = {
    path: {
      costM: 20,
      lengthM: 20,
      seconds: 15,
      hops: [
        { from: dummyNode(0, 0, 0, 0), to: dummyNode(1, 10, 0, 0), edge: dummyEdge, reversed: false },
        { from: dummyNode(1, 10, 0, 0), to: dummyNode(2, 10, 10, 0), edge: { ...dummyEdge, id: 1, from: 1, to: 2 }, reversed: false },
      ],
    },
    points: [
      { x: 0, y: 0, z: 0, hop: 0 },
      { x: 10, y: 0, z: 0, hop: 0 },
      { x: 10, y: 10, z: 0, hop: 1 },
    ],
    cumulative: [0, 10, 20],
    steps: [],
    summary: { levels: ['1F'], connectors: [], gates: 0, outdoorM: 0, stepFree: true },
  };
  const hMid1 = pointAt(lRoute, 5);
  const hPreCorner = pointAt(lRoute, 9.25);
  const hAtCorner = pointAt(lRoute, 10);
  const hPostCorner = pointAt(lRoute, 10.75);
  const hMid2 = pointAt(lRoute, 15);
  if (
    !hMid1.hasHeading ||
    Math.abs(hMid1.heading - 0) > 1e-6 ||
    Math.abs(hPreCorner.heading - Math.PI / 8) > 1e-6 ||
    Math.abs(hAtCorner.heading - Math.PI / 4) > 1e-6 ||
    Math.abs(hPostCorner.heading - (3 * Math.PI) / 8) > 1e-6 ||
    Math.abs(hMid2.heading - Math.PI / 2) > 1e-6
  ) {
    fail(
      `pointAt corner heading interpolation mismatch: mid1=${hMid1.heading}, pre=${hPreCorner.heading}, corner=${hAtCorner.heading}, post=${hPostCorner.heading}, mid2=${hMid2.heading}`,
    );
  }

  // Vertical elevator followed by horizontal walk: heading falls back cleanly instead of dropping out
  const vRoute: GuidedRoute = {
    ...lRoute,
    points: [
      { x: 0, y: 0, z: 0, hop: 0 },
      { x: 0, y: 0, z: 5, hop: 0 },
      { x: 10, y: 0, z: 5, hop: 1 },
    ],
    cumulative: [0, 5, 15],
  };
  const hElev = pointAt(vRoute, 2.5);
  if (!hElev.hasHeading || Math.abs(hElev.heading - 0) > 1e-6 || Math.abs(hElev.z - 2.5) > 1e-6) {
    fail(`pointAt on vertical segment should preserve fallback horizontal heading, got ${JSON.stringify(hElev)}`);
  }

  // 13e. Elevator-only outage selection & off-route candidate reachability
  const stepFreePath = findRoute(graph, station.hereNodeId, trackPoi.nodeId, { profile: 'stepfree' })!;
  const stepFreeRoute = buildGuidance(station, stepFreePath, trackPoi.name, here);
  const fastestOutage = findNextElevatorOutageStep(multiRoute, 1);
  if (fastestOutage && fastestOutage.kind !== 'elevator') {
    fail(`findNextElevatorOutageStep must never pick non-elevator connectors, got ${fastestOutage.kind}`);
  }
  if (multiRoute.steps.some((st) => st.kind === 'stairs' || st.kind === 'escalator') && !multiRoute.steps.some((st) => st.kind === 'elevator')) {
    if (fastestOutage !== null) fail('fastest stairs-only route must yield null from findNextElevatorOutageStep');
  }
  const sfOutage = findNextElevatorOutageStep(stepFreeRoute, 1);
  if (!sfOutage || sfOutage.kind !== 'elevator' || !sfOutage.connectorId) {
    fail(`step-free route to Track 1 must find an upcoming elevator outage step, got ${JSON.stringify(sfOutage)}`);
  } else {
    const sfIdx = stepFreeRoute.steps.indexOf(sfOutage);
    if (findNextElevatorOutageStep(stepFreeRoute, sfIdx + 1) !== null) {
      fail('after passing the only elevator step, findNextElevatorOutageStep must return null');
    }
  }

  const offCand = findOffRouteCandidate(station, multiRoute, 0, trackPoi.nodeId, 'fastest', []);
  if (!offCand) {
    fail('expected a valid off-route candidate at progress=0');
  } else {
    const startFloor = levelAtProgress(multiRoute, 0, '2d', zOf);
    if (offCand.levelId !== startFloor) {
      fail(`off-route candidate must be on actual progress floor ${startFloor}, got ${offCand.levelId}`);
    }
    if (offCand.id === trackPoi.nodeId) {
      fail('off-route candidate must never equal toNodeId');
    }
    const back = findRoute(graph, offCand.id, trackPoi.nodeId, { profile: 'fastest' });
    if (!back || back.hops.length === 0) {
      fail('off-route candidate must have a non-empty route back to destination');
    }
  }
  if (findOffRouteCandidate(station, multiRoute, totalM, trackPoi.nodeId, 'fastest', []) !== null) {
    fail('findOffRouteCandidate must return null once arrived');
  }
  // When both elevators are blocked under stepfree, no off-route node on start floor can reach Track 1
  if (findOffRouteCandidate(station, stepFreeRoute, 0, trackPoi.nodeId, 'stepfree', ['EV-A', 'EV-B']) !== null) {
    fail('findOffRouteCandidate must return null when no candidate has a valid route to destination');
  }

  // 13f. scheduleOffRoute preserves nudgeX/nudgeY until timer fires or cancelPendingOffRoute runs
  navState.nudgeX = 3.5;
  navState.nudgeY = -2.25;
  let firedOffRoute = false;
  scheduleOffRoute(10, () => {
    firedOffRoute = true;
  });
  if (navState.nudgeX !== 3.5 || navState.nudgeY !== -2.25) {
    fail(`scheduleOffRoute must retain nudgeX/nudgeY until timer fires, got (${navState.nudgeX}, ${navState.nudgeY})`);
  }
  await new Promise((r) => setTimeout(r, 30));
  if (!firedOffRoute || navState.nudgeX !== 0 || navState.nudgeY !== 0) {
    fail(`scheduleOffRoute callback must fire and clear nudge, got fired=${firedOffRoute} nudge=(${navState.nudgeX}, ${navState.nudgeY})`);
  }
  navState.nudgeX = 1.5;
  navState.nudgeY = 1.5;
  scheduleOffRoute(500, () => {});
  cancelPendingOffRoute();
  if (navState.nudgeX !== 0 || navState.nudgeY !== 0) {
    fail('cancelPendingOffRoute must clear nudgeX/nudgeY immediately');
  }

  // 13g. Preserve routeTo === 'here' on rerouteFromNode and rerouteAround, and restore pre-nav endpoints on endNav()
  {
    const priorHereId = station.hereNodeId;
    const originPoi = station.pois.find((p) => p.id !== trackPoi.id && p.nodeId !== priorHereId && p.nodeId !== trackPoi.nodeId)!;
    const altA = graph.nodes.find((n) => n.id !== priorHereId && n.id !== trackPoi.nodeId && n.id !== originPoi.nodeId)!;

    // Swapped 'here' destination + rerouteFromNode -> endNav()
    useApp.getState().resetDemo();
    useApp.getState().planRoute(trackPoi.id);
    useApp.getState().swapEndpoints();
    useApp.getState().startNav();
    if (useApp.getState().routeTo !== 'here') fail('swapEndpoints should produce routeTo === "here"');
    useApp.getState().rerouteFromNode(altA.id);
    let st = useApp.getState();
    if (st.routeFrom !== 'here' || st.hereNodeId !== altA.id) fail('rerouteFromNode should move origin to altA');
    if (st.routeTo !== 'map' || st.toMapPin?.nodeId !== priorHereId) {
      fail(`rerouteFromNode must snapshot prior here (${priorHereId}) into toMapPin, got routeTo=${st.routeTo} toMapPin=${st.toMapPin?.nodeId}`);
    }
    useApp.getState().endNav();
    st = useApp.getState();
    if (
      st.routeFrom !== trackPoi.id ||
      st.routeTo !== 'here' ||
      st.fromMapPin !== null ||
      st.toMapPin !== null ||
      st.hereNodeId !== priorHereId ||
      st.preNavEndpoints !== null
    ) {
      fail(
        `endNav after swapped rerouteFromNode must restore original endpoints, got ${JSON.stringify({ from: st.routeFrom, to: st.routeTo, here: st.hereNodeId, toPin: st.toMapPin?.nodeId, pre: st.preNavEndpoints })}`,
      );
    }
    const restoredSwapOff = findRoute(graph, trackPoi.nodeId, st.hereNodeId, { profile: st.profile, blocked: new Set(st.blocked) });
    if (!restoredSwapOff || restoredSwapOff.hops.length === 0) {
      fail('restored swapped route after rerouteFromNode + endNav must have hops > 0');
    }

    // Swapped 'here' destination + rerouteAround -> endNav()
    useApp.getState().resetDemo();
    useApp.getState().planRoute(trackPoi.id);
    useApp.getState().swapEndpoints();
    useApp.getState().startNav();
    useApp.getState().rerouteAround('EV-A', altA.id);
    st = useApp.getState();
    if (st.routeFrom !== 'here' || st.hereNodeId !== altA.id) fail('rerouteAround should move origin to altA');
    if (st.routeTo !== 'map' || st.toMapPin?.nodeId !== priorHereId) {
      fail(`rerouteAround must snapshot prior here (${priorHereId}) into toMapPin, got routeTo=${st.routeTo} toMapPin=${st.toMapPin?.nodeId}`);
    }
    useApp.getState().endNav();
    st = useApp.getState();
    if (
      st.routeFrom !== trackPoi.id ||
      st.routeTo !== 'here' ||
      st.fromMapPin !== null ||
      st.toMapPin !== null ||
      st.hereNodeId !== priorHereId ||
      st.preNavEndpoints !== null
    ) {
      fail(
        `endNav after swapped rerouteAround must restore original endpoints, got ${JSON.stringify({ from: st.routeFrom, to: st.routeTo, here: st.hereNodeId, toPin: st.toMapPin?.nodeId, pre: st.preNavEndpoints })}`,
      );
    }
    const restoredSwapOutage = findRoute(graph, trackPoi.nodeId, st.hereNodeId, { profile: st.profile, blocked: new Set(st.blocked) });
    if (!restoredSwapOutage || restoredSwapOutage.hops.length === 0) {
      fail('restored swapped route after rerouteAround + endNav must have hops > 0');
    }

    // POI-origin route + rerouteFromNode -> endNav()
    useApp.getState().resetDemo();
    useApp.getState().planRoute(trackPoi.id, originPoi.id);
    useApp.getState().startNav();
    useApp.getState().rerouteFromNode(altA.id);
    if (useApp.getState().routeFrom !== 'here') fail('rerouteFromNode on POI-origin route should temporarily switch routeFrom to here');
    useApp.getState().endNav();
    st = useApp.getState();
    if (st.routeFrom !== originPoi.id || st.routeTo !== trackPoi.id || st.hereNodeId !== priorHereId || st.preNavEndpoints !== null) {
      fail(
        `endNav after POI-origin rerouteFromNode must restore origin POI (${originPoi.id}), got ${JSON.stringify({ from: st.routeFrom, to: st.routeTo, here: st.hereNodeId })}`,
      );
    }
    const restoredPoiOff = findRoute(graph, originPoi.nodeId, trackPoi.nodeId, { profile: st.profile, blocked: new Set(st.blocked) });
    if (!restoredPoiOff || restoredPoiOff.hops.length === 0) {
      fail('restored POI-origin route after rerouteFromNode + endNav must have hops > 0');
    }

    // POI-origin route + rerouteAround -> endNav()
    useApp.getState().resetDemo();
    useApp.getState().planRoute(trackPoi.id, originPoi.id);
    useApp.getState().startNav();
    useApp.getState().rerouteAround('EV-A', altA.id);
    useApp.getState().endNav();
    st = useApp.getState();
    if (st.routeFrom !== originPoi.id || st.routeTo !== trackPoi.id || st.hereNodeId !== priorHereId || st.preNavEndpoints !== null) {
      fail(
        `endNav after POI-origin rerouteAround must restore origin POI (${originPoi.id}), got ${JSON.stringify({ from: st.routeFrom, to: st.routeTo, here: st.hereNodeId })}`,
      );
    }
    const restoredPoiOutage = findRoute(graph, originPoi.nodeId, trackPoi.nodeId, { profile: st.profile, blocked: new Set(st.blocked) });
    if (!restoredPoiOutage || restoredPoiOutage.hops.length === 0) {
      fail('restored POI-origin route after rerouteAround + endNav must have hops > 0');
    }

    useApp.getState().resetDemo();
    useApp.getState().goHome();
  }

  // 13h. pickDefaultHereNode skips outlier nodes[0] and platform nodes in favor of a central concourse/gate node
  {
    const concourseNodes = [
      { id: 100, x: 500, y: 500, z: 0, levelId: '1F', kind: 'walk' as const }, // distant outlier at index 0
      { id: 101, x: 2, y: 1, z: 0, levelId: '1F', kind: 'walk' as const }, // right next to central gate
      { id: 102, x: 18, y: 12, z: 0, levelId: '1F', kind: 'walk' as const },
    ];
    const mkPoi = (id: string, category: 'gate' | 'shop', x: number, y: number) => ({
      id,
      category,
      kind: { ja: category, en: category },
      name: { ja: id, en: id },
      levelId: '1F',
      x,
      y,
      z: 0,
      nodeId: 101,
      zone: 'unpaid' as const,
      priority: 3,
    });
    const pickedGate = pickDefaultHereNode(
      concourseNodes,
      [mkPoi('p-gate', 'gate', 1, 1), mkPoi('p-shop', 'shop', 20, 10)],
      '1F',
    );
    if (pickedGate?.id !== 101) {
      fail(`pickDefaultHereNode should pick central gate node 101 over outlier 100, got ${pickedGate?.id}`);
    }
    const pickedMedian = pickDefaultHereNode(
      concourseNodes,
      [mkPoi('p-s1', 'shop', 0, 0), mkPoi('p-s2', 'shop', 3, 2), mkPoi('p-s3', 'shop', 20, 12)],
      '1F',
    );
    if (pickedMedian?.id !== 101) {
      fail(`pickDefaultHereNode without gate/info should pick median concourse node 101, got ${pickedMedian?.id}`);
    }

    // Non-platform preference: a closer platform node is skipped whenever a non-platform node exists on the floor
    const withPlatformNodes = [
      { id: 200, x: 1, y: 1, z: 0, levelId: '1F', kind: 'platform' as const }, // sits directly on the gate/median point
      { id: 201, x: 4, y: 1, z: 0, levelId: '1F', kind: 'walk' as const }, // nearby concourse node
    ];
    const pickedGateNonPlat = pickDefaultHereNode(
      withPlatformNodes,
      [mkPoi('p-gate', 'gate', 1, 1), mkPoi('p-shop', 'shop', 10, 10)],
      '1F',
    );
    if (pickedGateNonPlat?.id !== 201) {
      fail(`pickDefaultHereNode near gate must prefer non-platform node 201 over platform node 200, got ${pickedGateNonPlat?.id}`);
    }
    const pickedMedNonPlat = pickDefaultHereNode(
      withPlatformNodes,
      [mkPoi('p-s1', 'shop', 1, 1)],
      '1F',
    );
    if (pickedMedNonPlat?.id !== 201) {
      fail(`pickDefaultHereNode median fallback must prefer non-platform node 201 over platform node 200, got ${pickedMedNonPlat?.id}`);
    }
    const onlyPlatform = [{ id: 202, x: 1, y: 1, z: 0, levelId: '1F', kind: 'platform' as const }];
    if (pickDefaultHereNode(onlyPlatform, [], '1F')?.id !== 202) {
      fail('pickDefaultHereNode must still fall back to platform node when no non-platform nodes exist');
    }
  }

  // 13i. teleportHere + resetHere (including POI/map origins, swapped dest, active nav reset & mapPick cleanup)
  {
    const destNode = graph.nodes.find((n) => n.id !== station.hereNodeId && n.id !== trackPoi.nodeId && n.levelId !== station.defaultLevelId) ?? graph.nodes[1];
    const originPoi = station.pois.find((p) => p.id !== trackPoi.id && p.nodeId !== destNode.id && p.nodeId !== trackPoi.nodeId)!;

    useApp.getState().resetDemo();
    useApp.getState().planRoute(trackPoi.id);
    useApp.getState().startNav();
    useApp.getState().startMapPick('teleport');
    if (useApp.getState().mapPick !== 'teleport' || useApp.getState().playing) {
      fail('startMapPick("teleport") must enter teleport map-pick mode and pause playback');
    }
    useApp.getState().resolveMapPoint({
      nodeId: destNode.id,
      levelId: destNode.levelId,
      x: destNode.x,
      y: destNode.y,
      z: destNode.z,
    });
    let st = useApp.getState();
    if (st.hereNodeId !== destNode.id || st.activeLevel !== destNode.levelId || st.mode !== 'route' || st.mapPick !== null) {
      fail(`teleportHere via mapPick failed: ${JSON.stringify({ here: st.hereNodeId, lvl: st.activeLevel, mode: st.mode, mapPick: st.mapPick })}`);
    }
    useApp.getState().goHome();
    if (useApp.getState().hereNodeId !== destNode.id) {
      fail('goHome after teleportHere must retain teleported starting point until resetHere');
    }
    useApp.getState().resetHere();
    st = useApp.getState();
    if (st.hereNodeId !== station.hereNodeId) {
      fail(`resetHere must restore station.hereNodeId (${station.hereNodeId}), got ${st.hereNodeId}`);
    }

    // teleportHere when routeFrom was a POI ID must switch routeFrom to 'here' and route from the teleported node
    useApp.getState().resetDemo();
    useApp.getState().planRoute(trackPoi.id, originPoi.id);
    useApp.getState().teleportHere(destNode.id);
    st = useApp.getState();
    if (st.routeFrom !== 'here' || st.fromMapPin !== null || st.hereNodeId !== destNode.id || st.baseHereNodeId !== destNode.id) {
      fail(
        `teleportHere from POI origin must switch routeFrom to "here" at destNode, got ${JSON.stringify({ from: st.routeFrom, fromPin: st.fromMapPin, here: st.hereNodeId })}`,
      );
    }
    const poiTeleportPath = findRoute(graph, st.hereNodeId, trackPoi.nodeId, { profile: st.profile });
    if (!poiTeleportPath || poiTeleportPath.hops.length === 0 || poiTeleportPath.hops[0].from.id !== destNode.id) {
      fail('route after teleportHere from POI origin must start at the teleported node');
    }

    // teleportHere when routeFrom was 'map' with gps=off must switch routeFrom to 'here', clear fromMapPin, and re-enable position
    useApp.getState().resetDemo();
    useApp.getState().setPositionAvailable(false);
    useApp.getState().planRoute(trackPoi.id);
    useApp.getState().startMapPick('from');
    const pinNode = graph.nodes.find((n) => n.id !== destNode.id && n.id !== trackPoi.nodeId)!;
    useApp.getState().resolveMapPoint({ nodeId: pinNode.id, levelId: pinNode.levelId, x: pinNode.x, y: pinNode.y, z: pinNode.z });
    if (useApp.getState().routeFrom !== 'map' || useApp.getState().fromMapPin?.nodeId !== pinNode.id) {
      fail('setup expected routeFrom="map" with fromMapPin before teleportHere');
    }
    useApp.getState().teleportHere(destNode.id);
    st = useApp.getState();
    if (st.routeFrom !== 'here' || st.fromMapPin !== null || !st.positionAvailable || st.hereNodeId !== destNode.id) {
      fail(
        `teleportHere from map origin (gps=off) must set routeFrom="here", clear fromMapPin, enable position, got ${JSON.stringify({ from: st.routeFrom, fromPin: st.fromMapPin, pos: st.positionAvailable, here: st.hereNodeId })}`,
      );
    }
    const mapTeleportPath = findRoute(graph, st.hereNodeId, trackPoi.nodeId, { profile: st.profile });
    if (!mapTeleportPath || mapTeleportPath.hops.length === 0 || mapTeleportPath.hops[0].from.id !== destNode.id) {
      fail('route after teleportHere from map origin must start at the teleported node');
    }

    // teleportHere when routeTo === 'here' (swapped) must preserve routeFrom rather than collapsing to here -> here
    useApp.getState().resetDemo();
    useApp.getState().planRoute(trackPoi.id);
    useApp.getState().swapEndpoints();
    useApp.getState().teleportHere(destNode.id);
    st = useApp.getState();
    if (st.routeFrom !== trackPoi.id || st.routeTo !== 'here' || st.hereNodeId !== destNode.id) {
      fail(`teleportHere with routeTo="here" must keep routeFrom=${trackPoi.id}, got from=${st.routeFrom} to=${st.routeTo}`);
    }

    // Stale mapPick must clear on startNav, endNav, usePackage, and useSynthetic
    useApp.getState().resetDemo();
    useApp.getState().planRoute(trackPoi.id);
    useApp.getState().startMapPick('teleport');
    useApp.getState().startNav();
    if (useApp.getState().mapPick !== null) fail('startNav must clear stale mapPick');

    useApp.getState().startMapPick('teleport');
    useApp.getState().endNav();
    if (useApp.getState().mapPick !== null) fail('endNav must clear stale mapPick');

    useApp.getState().startMapPick('teleport');
    const dummyContent = {
      root: new THREE.Group(),
      circulation: new THREE.Group(),
      floors: [],
      connectors: [],
      bounds: [-10, -10, 10, 10] as [number, number, number, number],
      setSelectedUnit: () => {},
      dispose: () => {},
    };
    useApp.getState().usePackage(station, dummyContent, 'dummy-slug');
    if (useApp.getState().mapPick !== null || useApp.getState().preNavEndpoints !== null) {
      fail('usePackage must clear stale mapPick and preNavEndpoints');
    }

    useApp.getState().startMapPick('teleport');
    useApp.getState().useSynthetic();
    if (useApp.getState().mapPick !== null || useApp.getState().preNavEndpoints !== null) {
      fail('useSynthetic must clear stale mapPick and preNavEndpoints');
    }

    useApp.getState().resetDemo();
    useApp.getState().goHome();
  }

  if (failures === beforeNav) {
    console.log('  ✓ preRouteViewMode restore, DemoWalkSpeed, route scrubbing, pointAt heading, elevator-only outage, off-route, concourse start-node, and teleport passed');
  }
}

console.log(failures ? `\n${failures} failure(s)\n` : '\nAll checks passed.\n');
process.exit(failures ? 1 : 0);
