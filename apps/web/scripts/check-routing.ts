/**
 * Fixture + router sanity check. Run: `npm run test:routing`
 *
 *  1. every walk edge stays clear of tenant blocks, shafts, slab openings and walls
 *  2. every POI is reachable from the "you are here" node
 *  3. the safety contract: a step-free request never returns a path with stairs
 *     or escalators, and returns null when every elevator on the way is out.
 */
import { sakuramachiCentral } from '../src/data/sakuramachi.ts';
import { findRoute } from '../src/domain/routing.ts';
import { buildGuidance } from '../src/domain/guidance.ts';
import { graphV1Schema, manifestV1Schema } from '../src/knznav/schema.ts';
import type { Rect } from '../src/data/plan.ts';
import type { RouteProfile } from '../src/domain/types.ts';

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

console.log('\n5. turn-by-turn sample (fastest → Track 1)');
show('Track 1', 'fastest')?.steps.forEach((s, i) => {
  console.log(`  ${String(i).padStart(2)} ${s.kind.padEnd(9)} ${floorName(s.levelId).padEnd(4)} ${s.title.en}${s.icOnly ? ' [IC only]' : ''}${s.detail ? ` — ${s.detail.en}` : ''} (${Math.round(s.distanceM)} m)`);
});

console.log('\n6. .knznav zod schema validation (v1.0 & v1.1)');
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
if (graphV1Schema.safeParse({ nodes: [], edges: [{ id: 0, from: 0, to: 1, cost_m: -5, step_free: true, one_way: false }] }).success) {
  fail('negative edge cost_m must fail');
}
if (!failures) console.log('  ✓ v1.0 & v1.1 manifest/graph schemas validated');

console.log(failures ? `\n${failures} failure(s)\n` : '\nAll checks passed.\n');
process.exit(failures ? 1 : 0);
