import type { NavEdge, NavGraph, NavNode, RouteProfile } from './types.ts';
import { WALK_SPEED_MPS } from './types.ts';

/**
 * Profile-aware A* over the indoor walking graph.
 *
 * This is the TypeScript stand-in for `kanizu-nav-core`'s router and follows the
 * same contract: profiles are *filters and weights on edges*, never a different
 * graph, and a profile that cannot be satisfied returns `null` — it never
 * silently degrades to a less safe path.
 */

export interface RouteOptions {
  profile: RouteProfile;
  /** `connectorId`s that are out of service right now (e.g. an elevator outage). */
  blocked?: ReadonlySet<string>;
  /** Weight outdoor edges on top of whatever `profile` filters (combines with step-free). */
  indoor?: boolean;
}

export interface RouteHop {
  edge: NavEdge;
  /** True when the edge is walked to→from. */
  reversed: boolean;
  from: NavNode;
  to: NavNode;
}

export interface RoutePath {
  hops: RouteHop[];
  costM: number;
  lengthM: number;
  seconds: number;
}

/** Outdoor edges cost this much more under "indoor priority". */
const OUTDOOR_PENALTY = 5;

interface Adj {
  edge: NavEdge;
  to: number;
  reversed: boolean;
}

const adjacencyCache = new WeakMap<NavGraph, { adj: Adj[][]; byId: Map<number, NavNode>; hScale: number }>();

export function indexGraph(graph: NavGraph) {
  let hit = adjacencyCache.get(graph);
  if (hit) return hit;
  const byId = new Map<number, NavNode>();
  let maxId = 0;
  for (const n of graph.nodes) {
    byId.set(n.id, n);
    if (n.id > maxId) maxId = n.id;
  }
  const adj: Adj[][] = Array.from({ length: maxId + 1 }, () => []);
  let minRatio = Infinity;
  for (const e of graph.edges) {
    const a = byId.get(e.from);
    const b = byId.get(e.to);
    if (!a || !b) continue;
    adj[e.from].push({ edge: e, to: e.to, reversed: false });
    if (!e.oneWay) adj[e.to].push({ edge: e, to: e.from, reversed: true });
    const dist3D = Math.hypot(b.x - a.x, b.y - a.y, b.z - a.z);
    if (dist3D > 1e-6) {
      const ratio = e.costM / dist3D;
      if (ratio < minRatio) minRatio = ratio;
    }
  }
  // Admissible lower bound derived from the graph's cheapest cost-per-metre edge.
  const hScale = Number.isFinite(minRatio) ? Math.max(0, Math.min(1, minRatio)) : 0;
  hit = { adj, byId, hScale };
  adjacencyCache.set(graph, hit);
  return hit;
}

/** Cost of an edge under a profile, or `Infinity` when the profile forbids it. */
/** Narrowest passage a wheelchair or pushchair can use (ISO 21542 clear width). */
export const STEP_FREE_MIN_WIDTH_M = 0.8;

export function edgeCost(edge: NavEdge, opts: RouteOptions): number {
  if (edge.connectorId && opts.blocked?.has(edge.connectorId)) return Infinity;
  if (opts.profile === 'stepfree') {
    // Stairs and escalators are never step-free, whatever their `stepFree` flag says:
    // the loader already forces it false, and this holds for graphs built any other way.
    if (!edge.stepFree || edge.connector === 'stairs' || edge.connector === 'escalator') return Infinity;
    if (edge.widthM != null && edge.widthM < STEP_FREE_MIN_WIDTH_M) return Infinity;
  }
  if ((opts.profile === 'indoor' || opts.indoor) && edge.outdoor) return edge.costM * OUTDOOR_PENALTY;
  return edge.costM;
}

/**
 * Length of `edge` including its `via` waypoints. `via` runs from `edge.from` to
 * `edge.to`, so a hop that traverses the edge backwards is measured in canonical order.
 */
export function edgeLengthM(edge: NavEdge, hopFrom: NavNode, hopTo: NavNode): number {
  const reversed = hopFrom.id === edge.to && hopFrom.id !== edge.from;
  const from = reversed ? hopTo : hopFrom;
  const to = reversed ? hopFrom : hopTo;
  let len = 0;
  let px = from.x;
  let py = from.y;
  let pz = from.z;
  const pts = edge.via ?? [];
  for (const [x, y, z] of pts) {
    len += Math.hypot(x - px, y - py, z - pz);
    px = x;
    py = y;
    pz = z;
  }
  return len + Math.hypot(to.x - px, to.y - py, to.z - pz);
}

class MinHeap {
  private ids: number[] = [];
  private keys: number[] = [];
  get size() {
    return this.ids.length;
  }
  push(id: number, key: number) {
    const { ids, keys } = this;
    let i = ids.length;
    ids.push(id);
    keys.push(key);
    while (i > 0) {
      const p = (i - 1) >> 1;
      if (keys[p] <= key) break;
      ids[i] = ids[p];
      keys[i] = keys[p];
      i = p;
    }
    ids[i] = id;
    keys[i] = key;
  }
  pop(): number {
    const { ids, keys } = this;
    const top = ids[0];
    const lastId = ids.pop()!;
    const lastKey = keys.pop()!;
    const n = ids.length;
    if (n > 0) {
      let i = 0;
      for (;;) {
        let c = 2 * i + 1;
        if (c >= n) break;
        if (c + 1 < n && keys[c + 1] < keys[c]) c++;
        if (keys[c] >= lastKey) break;
        ids[i] = ids[c];
        keys[i] = keys[c];
        i = c;
      }
      ids[i] = lastId;
      keys[i] = lastKey;
    }
    return top;
  }
}

export function findRoute(graph: NavGraph, fromId: number, toId: number, opts: RouteOptions): RoutePath | null {
  const { adj, byId, hScale } = indexGraph(graph);
  const goal = byId.get(toId);
  const start = byId.get(fromId);
  if (!goal || !start) return null;

  const g = new Float64Array(adj.length).fill(Infinity);
  const prev = new Int32Array(adj.length).fill(-1);
  const prevAdj: (Adj | undefined)[] = new Array(adj.length);
  const closed = new Uint8Array(adj.length);
  const h = (n: NavNode) => Math.hypot(n.x - goal.x, n.y - goal.y, n.z - goal.z) * hScale;

  const open = new MinHeap();
  g[fromId] = 0;
  open.push(fromId, h(start));

  while (open.size) {
    const cur = open.pop();
    if (closed[cur]) continue;
    if (cur === toId) break;
    closed[cur] = 1;
    for (const a of adj[cur]) {
      if (closed[a.to]) continue;
      const c = edgeCost(a.edge, opts);
      if (c === Infinity) continue;
      const ng = g[cur] + c;
      if (ng < g[a.to]) {
        g[a.to] = ng;
        prev[a.to] = cur;
        prevAdj[a.to] = a;
        open.push(a.to, ng + h(byId.get(a.to)!));
      }
    }
  }

  if (g[toId] === Infinity) return null;

  const hops: RouteHop[] = [];
  let lengthM = 0;
  let trueCost = 0;
  for (let at = toId; at !== fromId; at = prev[at]) {
    const a = prevAdj[at]!;
    const from = byId.get(prev[at])!;
    const to = byId.get(at)!;
    hops.push({ edge: a.edge, reversed: a.reversed, from, to });
    lengthM += edgeLengthM(a.edge, byId.get(a.edge.from)!, byId.get(a.edge.to)!);
    trueCost += a.edge.costM;
  }
  hops.reverse();
  // Time is always derived from the unweighted cost: a profile penalty changes
  // which way we go, not how long the chosen way takes.
  return { hops, costM: trueCost, lengthM, seconds: trueCost / WALK_SPEED_MPS };
}

/** Single-source shortest costs (fastest profile) — powers "walk time" in lists. */
export function costsFrom(graph: NavGraph, fromId: number, blocked?: ReadonlySet<string>): Float64Array {
  const { adj } = indexGraph(graph);
  const dist = new Float64Array(adj.length).fill(Infinity);
  if (fromId >= adj.length) return dist;
  const done = new Uint8Array(adj.length);
  const open = new MinHeap();
  dist[fromId] = 0;
  open.push(fromId, 0);
  const opts: RouteOptions = { profile: 'fastest', blocked };
  while (open.size) {
    const cur = open.pop();
    if (done[cur]) continue;
    done[cur] = 1;
    for (const a of adj[cur]) {
      const c = edgeCost(a.edge, opts);
      if (c === Infinity) continue;
      const nd = dist[cur] + c;
      if (nd < dist[a.to]) {
        dist[a.to] = nd;
        open.push(a.to, nd);
      }
    }
  }
  return dist;
}

/** The ordered ENU polyline of a path, with the level each vertex belongs to. */
export interface RoutePoint {
  x: number;
  y: number;
  z: number;
  /** Index of the hop this vertex starts. */
  hop: number;
}

export function pathPolyline(path: RoutePath): RoutePoint[] {
  const pts: RoutePoint[] = [];
  path.hops.forEach((hop, i) => {
    if (i === 0) pts.push({ x: hop.from.x, y: hop.from.y, z: hop.from.z, hop: 0 });
    const via = hop.edge.via ?? [];
    const ordered = hop.reversed ? [...via].reverse() : via;
    for (const [x, y, z] of ordered) pts.push({ x, y, z, hop: i });
    pts.push({ x: hop.to.x, y: hop.to.y, z: hop.to.z, hop: i });
  });
  return pts;
}
