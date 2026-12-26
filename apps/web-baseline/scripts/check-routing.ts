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
import { edgeCost, edgeLengthM, findRoute, indexGraph } from '../src/domain/routing.ts';
import { buildGuidance } from '../src/domain/guidance.ts';
import {
  attachCirculationScene,
  attachContextScene,
  deduplicateFloors,
  loadKnznav,
  mapPoiCategory,
  prepareSceneObject,
} from '../src/knznav/loader.ts';
import { graphV1Schema, manifestV1Schema } from '../src/knznav/schema.ts';
import { makeEnuProjector } from '../src/lib/geo.ts';
import { STR } from '../src/i18n/strings.ts';
import { useApp } from '../src/state/store.ts';
import type { Rect } from '../src/data/plan.ts';
import type { NavGraph, RouteProfile } from '../src/domain/types.ts';
import type { FloorNode } from '../src/scene/content.ts';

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
if (
  graphV1Schema.safeParse({
    schema_version: '1.0',
    nodes: [],
    edges: [{ id: 0, from: 0, to: 1, cost_m: -5, step_free: true, one_way: false }],
  }).success
) {
  fail('negative edge cost_m must fail');
}
if (graphV1Schema.safeParse({ nodes: [], edges: [] }).success) {
  fail('graph without schema_version must fail');
}
if (graphV1Schema.safeParse({ schema_version: '2.0', nodes: [], edges: [] }).success) {
  fail('graph with schema_version 2.0 must fail');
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

console.log('\n7. A* admissibility on low-cost edges');
{
  // Direct edge 0→2 has geometric length 100 m and cost 80.
  // Two-hop shortcut 0→1→2 detours laterally (dist 0→1 = 100 m, 1→2 = 100 m) with cost 20 + 20 = 40.
  // A hardcoded 0.6 heuristic at node 1 evaluates h(1) = 60, making f(1) = 20 + 60 = 80 (tie/suboptimal if 0→2 is 75);
  // with cost(0→2) = 55 and shortcut 0→1(cost 15) + 1→2(cost 15) = 30, H_SCALE=0.6 gives f(1) = 15 + 60 = 75 > 55 and picks the suboptimal direct edge!
  const lowCostGraph: NavGraph = {
    nodes: [
      { id: 0, x: 0, y: 0, z: 0, levelId: 'L1', kind: 'walk' },
      { id: 1, x: 50, y: 86.60254, z: 0, levelId: 'L1', kind: 'walk' },
      { id: 2, x: 100, y: 0, z: 0, levelId: 'L1', kind: 'walk' },
    ],
    edges: [
      { id: 0, from: 0, to: 2, costM: 55, stepFree: true, oneWay: false, fareGate: false, connector: null },
      { id: 1, from: 0, to: 1, costM: 15, stepFree: true, oneWay: false, fareGate: false, connector: 'moving_walkway' },
      { id: 2, from: 1, to: 2, costM: 15, stepFree: true, oneWay: false, fareGate: false, connector: 'moving_walkway' },
    ],
  };
  const { hScale } = indexGraph(lowCostGraph);
  if (hScale > 0.15 + 1e-6) fail(`expected graph-derived hScale <= 0.15, got ${hScale}`);
  const best = findRoute(lowCostGraph, 0, 2, { profile: 'fastest' });
  if (!best || Math.abs(best.costM - 30) > 1e-6) fail(`A* missed optimal low-cost path: got cost=${best?.costM}`);
  else console.log(`  ✓ hScale=${hScale.toFixed(3)} found optimal cost=${best.costM}`);
}

console.log('\n8. coordinate frame projection (station-local-tp vs ecef-enu)');
{
  const anchor = { lon: 141.25, lat: 34.25, elev_m: 12 };
  const tp = makeEnuProjector(anchor, 'station-local-tp');
  const ecef = makeEnuProjector(anchor, 'ecef-enu');
  // ~2 km north of anchor at the same elevation
  const dLat = (2000 / 111000);
  const [e1, n1, u1] = tp(anchor.lon, anchor.lat + dLat, anchor.elev_m);
  const [e2, n2, u2] = ecef(anchor.lon, anchor.lat + dLat, anchor.elev_m);
  if (Math.abs(u1) > 1e-9) fail(`station-local-tp up should be 0 at anchor elevation, got ${u1}`);
  if (Math.abs(e1 - e2) > 1e-6 || Math.abs(n1 - n2) > 1e-6) fail('east/north must match between station-local-tp and ecef-enu');
  if (!(u2 < -0.25 && u2 > -0.4)) fail(`ecef-enu up at ~2 km north should reflect Earth curvature (~-0.31 m), got ${u2}`);
  else console.log(`  ✓ station-local-tp up=${u1.toFixed(4)} m · ecef-enu up=${u2.toFixed(4)} m`);
}

console.log('\n9. map→map pin endpoints & swap');
{
  const s = useApp.getState();
  const nA = graph.nodes[0];
  const nB = graph.nodes[graph.nodes.length - 1];
  const pinA = { nodeId: nA.id, levelId: nA.levelId, x: nA.x, y: nA.y, z: nA.z };
  const pinB = { nodeId: nB.id, levelId: nB.levelId, x: nB.x, y: nB.y, z: nB.z };
  s.startMapPick('from');
  s.resolveMapPoint(pinA);
  s.startMapPick('to');
  s.resolveMapPoint(pinB);
  const afterPick = useApp.getState();
  if (afterPick.routeFrom !== 'map' || afterPick.routeTo !== 'map') fail('expected both endpoints to be map');
  if (afterPick.fromMapPin?.nodeId !== pinA.nodeId || afterPick.toMapPin?.nodeId !== pinB.nodeId) fail('picking destination overwrote origin map pin');
  const path = findRoute(graph, afterPick.fromMapPin!.nodeId, afterPick.toMapPin!.nodeId, { profile: 'fastest' });
  if (!path || !path.hops.length) fail('map→map endpoints should produce a non-empty route');
  afterPick.swapEndpoints();
  const afterSwap = useApp.getState();
  if (afterSwap.fromMapPin?.nodeId !== pinB.nodeId || afterSwap.toMapPin?.nodeId !== pinA.nodeId) fail('swapEndpoints failed to swap map pins');
  // Selecting the POI currently at the opposite end must carry the map pin across the swap.
  const somePoi = station.pois[0].id;
  afterSwap.setEndpoint('to', somePoi);
  afterSwap.setEndpoint('from', somePoi);
  const afterCross = useApp.getState();
  if (afterCross.routeFrom !== somePoi || afterCross.routeTo !== 'map' || afterCross.toMapPin?.nodeId !== pinB.nodeId || afterCross.fromMapPin !== null) {
    fail('setEndpoint cross-swap failed to move map pin to opposite end');
  } else {
    console.log('  ✓ map→map pins preserved, routed, and swapped cleanly');
  }
  afterCross.closeRoute();
}

console.log('\n10. detour English copy');
{
  const withVia = STR.detourVia.en.replace('{blocked}', 'EV-A').replace('{via}', 'EV-B');
  const withoutVia = STR.detourOther.en.replace('{blocked}', 'EV-A');
  if (withVia !== 'Elevator EV-A is out of service, so EV-B is used instead.') fail(`unexpected detourVia EN: ${withVia}`);
  if (withoutVia !== 'Elevator EV-A is out of service, so this route takes another way.') fail(`unexpected detourOther EN: ${withoutVia}`);
  else console.log(`  ✓ "${withVia}" / "${withoutVia}"`);
}

console.log('\n11. .knznav real-package loader helpers (dedup, context_glb, circulation, categories)');
{
  const beforeLoader = failures;

  // 11a. Multi-building shared floor GLB deduplication + levelAlias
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

  // 11b. context_glb attachment (ordinal + z fallback + untagged → root) preserving Z-up→Y-up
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
  trackB2.position.set(10, 20, -9.8);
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

  // 11c. circulation_glb: batched mesh + split per-connector mesh with kanizu ordinals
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

  // 11d. Expanded CATEGORY_MAP, restroom sub-category flags & icon_id fallback
  if (mapPoiCategory('coinlocker').category !== 'locker') fail('coinlocker must map to locker');
  if (mapPoiCategory('faregate').category !== 'gate') fail('faregate must map to gate');
  if (mapPoiCategory('ticketing').category !== 'info') fail('ticketing must map to info');
  if (mapPoiCategory('mv').category !== 'info') fail('mv must map to info');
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

  // 11e. prepareSceneObject() remaps aliased userData.level_id & userData.levelId on child nodes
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

  // 11f. End-to-end loadKnznav() with root-level graph.json & poi_index.json, ./-prefixed entries,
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

console.log(failures ? `\n${failures} failure(s)\n` : '\nAll checks passed.\n');
process.exit(failures ? 1 : 0);
