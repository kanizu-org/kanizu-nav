import type { GuidedRoute, RouteStep } from '../domain/guidance.ts';
import { findRoute } from '../domain/routing.ts';
import type { NavNode, RouteProfile, Station } from '../domain/types.ts';
import type { ViewMode } from '../scene/engine.ts';

export type DemoWalkSpeed = 1 | 2 | 4;

/** Realistic indoor walking speed (1× = 1.4 m/s). */
export const WALK_BASE_MPS = 1.4;
export const DEMO_SPEED_MULTIPLIERS: readonly DemoWalkSpeed[] = [1, 2, 4];

/** Convert a Demo Walk speed multiplier (`1×`, `2×`, `4×`) into metres per second. */
export function demoWalkSpeedMps(speed: DemoWalkSpeed): number {
  return WALK_BASE_MPS * speed;
}

/** Legacy alias for 1× demo walking speed. */
export const DEMO_SPEED_MPS = WALK_BASE_MPS;

const progressListeners = new Set<() => void>();

/**
 * Presentation state of live guidance: where the dot is along the route *right now*.
 * It changes every frame, so it lives outside React — the map, the ribbon and the
 * progress bar read it directly from the render loop.
 */
export const navState = {
  active: false,
  /** Metres walked along the active route. */
  progress: 0,
  total: 0,
  x: 0,
  y: 0,
  z: 0,
  /** Direction of travel on the ground plane (radians, ENU: 0 = east, CCW). */
  heading: 0,
  hasHeading: false,
  /** False until the first frame has positioned the dot. */
  placed: false,
  /**
   * When non-null while paused, the render loop eases `progress` toward this distance
   * (set on Next/Prev/step-list jumps). Null when paused mid-step or scrubbed so the dot stays put.
   */
  easeTarget: null as number | null,
  /** Temporary visual offset applied when simulating an off-route nudge before rerouting. */
  nudgeX: 0,
  nudgeY: 0,
};

/** Subscribe to live guidance progress updates (~4 Hz during walking, immediate on scrub/jump). */
export function subscribeNavProgress(fn: () => void): () => void {
  progressListeners.add(fn);
  return () => {
    progressListeners.delete(fn);
  };
}

/** Notify UI subscribers that `navState.progress` changed. */
export function emitNavProgress(): void {
  progressListeners.forEach((fn) => fn());
}

let offRouteTimer: ReturnType<typeof setTimeout> | null = null;

/** Cancel any pending off-route simulation timer and clear any visual nudge immediately. */
export function cancelPendingOffRoute(): void {
  if (offRouteTimer != null) {
    clearTimeout(offRouteTimer);
    offRouteTimer = null;
  }
  navState.nudgeX = 0;
  navState.nudgeY = 0;
}

/** Schedule an off-route reroute callback, superseding any prior pending timer without clearing visual nudge. */
export function scheduleOffRoute(delayMs: number, fn: () => void): void {
  if (offRouteTimer != null) {
    clearTimeout(offRouteTimer);
    offRouteTimer = null;
  }
  offRouteTimer = setTimeout(() => {
    offRouteTimer = null;
    navState.nudgeX = 0;
    navState.nudgeY = 0;
    fn();
  }, delayMs);
}

/** Shortest signed angle difference wrapped into (-π, π]. */
export function wrapAngleRad(a: number): number {
  while (a > Math.PI) a -= Math.PI * 2;
  while (a < -Math.PI) a += Math.PI * 2;
  return a;
}

/** Smoothly interpolate two angles along the shortest arc. */
export function lerpAngleRad(a: number, b: number, t: number): number {
  return wrapAngleRad(a + wrapAngleRad(b - a) * t);
}

/**
 * Convert an ENU walking heading (0 = east, +π/2 = north) into the camera azimuth
 * that places the camera behind the traveller looking forward along their heading.
 */
export function headingToCameraAzimuth(headingRad: number): number {
  return wrapAngleRad(headingRad - Math.PI / 2);
}

function segmentHeading(points: GuidedRoute['points'], idx: number): number | null {
  if (idx < 1 || idx >= points.length) return null;
  const a = points[idx - 1];
  const b = points[idx];
  if (Math.hypot(b.x - a.x, b.y - a.y) <= 0.3) return null;
  return Math.atan2(b.y - a.y, b.x - a.x);
}

/** Position `metres` along the route polyline, with smooth corner heading interpolation. */
export function pointAt(route: GuidedRoute, metres: number, out = { x: 0, y: 0, z: 0, heading: 0, hasHeading: false }) {
  const { points, cumulative } = route;
  const last = points.length - 1;
  if (last < 1) {
    const p = points[0];
    if (p) Object.assign(out, { x: p.x, y: p.y, z: p.z, hasHeading: false });
    return out;
  }
  const d = Math.min(Math.max(metres, 0), cumulative[last]);
  // The polyline is short (tens of vertices); a linear scan is cheaper than bookkeeping.
  let i = 1;
  while (i < last && cumulative[i] < d) i++;
  const a = points[i - 1];
  const b = points[i];
  const seg = cumulative[i] - cumulative[i - 1];
  const t = seg > 1e-6 ? (d - cumulative[i - 1]) / seg : 0;
  out.x = a.x + (b.x - a.x) * t;
  out.y = a.y + (b.y - a.y) * t;
  out.z = a.z + (b.z - a.z) * t;

  const hCur = segmentHeading(points, i);
  if (hCur != null) {
    const halfBlend = Math.min(1.5, seg * 0.45);
    const distFromStart = d - cumulative[i - 1];
    const distToEnd = cumulative[i] - d;
    let heading = hCur;
    if (halfBlend > 1e-3 && distToEnd < halfBlend) {
      const hNext = segmentHeading(points, i + 1);
      if (hNext != null) {
        const alpha = 0.5 * (1 - distToEnd / halfBlend);
        heading = lerpAngleRad(hCur, hNext, alpha);
      }
    } else if (halfBlend > 1e-3 && distFromStart < halfBlend) {
      const hPrev = segmentHeading(points, i - 1);
      if (hPrev != null) {
        const alpha = 0.5 * (1 - distFromStart / halfBlend);
        heading = lerpAngleRad(hCur, hPrev, alpha);
      }
    }
    out.heading = heading;
    out.hasHeading = true;
  } else {
    // Vertical connector segment (e.g. elevator): preserve nearest horizontal heading so the cone/camera stay steady.
    let fallback: number | null = null;
    for (let j = i + 1; j <= last && fallback == null; j++) fallback = segmentHeading(points, j);
    for (let j = i - 1; j >= 1 && fallback == null; j--) fallback = segmentHeading(points, j);
    if (fallback != null) {
      out.heading = fallback;
      out.hasHeading = true;
    }
  }
  return out;
}

/** Map a walked distance `metres` along a route to its corresponding guidance step index. */
export function stepIndexAtProgress(route: GuidedRoute, metres: number): number {
  const { steps, cumulative } = route;
  const last = steps.length - 1;
  if (last <= 0) return 0;
  const total = cumulative[cumulative.length - 1] ?? 0;
  const d = Math.min(Math.max(metres, 0), total);
  if (total > 0 && d >= total - 0.05) return last;
  for (let i = 1; i < last; i++) {
    const end = cumulative[steps[i].ptRange[1]] ?? total;
    if (d < end - 1e-4) return i;
  }
  return Math.max(1, last - 1);
}

/**
 * Determine which floor should be focused when the dot is at `metres` along `route`.
 * In 3D on a vertical hop, keeps the higher floor active so both endpoints and the connector stay visible.
 */
export function levelAtProgress(
  route: GuidedRoute,
  metres: number,
  viewMode: ViewMode,
  zOf: (levelId: string) => number,
): string {
  const { points, cumulative, path, steps } = route;
  const last = points.length - 1;
  if (last < 1) return steps[0]?.levelId ?? '';
  const d = Math.min(Math.max(metres, 0), cumulative[last]);
  let i = 1;
  while (i < last && cumulative[i] < d) i++;
  const hopIdx = points[i].hop;
  const hop = path.hops[hopIdx];
  if (!hop) return steps[0]?.levelId ?? '';
  if (hop.from.levelId === hop.to.levelId) return hop.from.levelId;
  if (viewMode === '3d') {
    return zOf(hop.to.levelId) > zOf(hop.from.levelId) ? hop.to.levelId : hop.from.levelId;
  }
  let firstIdx = i;
  while (firstIdx > 0 && points[firstIdx - 1].hop === hopIdx) firstIdx--;
  const hopStartIdx = firstIdx > 0 ? firstIdx - 1 : 0;
  let hopEndIdx = i;
  while (hopEndIdx < last && points[hopEndIdx + 1].hop === hopIdx) hopEndIdx++;
  const hopStartDist = cumulative[hopStartIdx];
  const hopEndDist = cumulative[hopEndIdx];
  const t = (d - hopStartDist) / Math.max(hopEndDist - hopStartDist, 1e-6);
  return t >= 0.5 ? hop.to.levelId : hop.from.levelId;
}

/** Compute remaining walking seconds and metres from an arbitrary progress distance. */
export function remainingAtProgress(route: GuidedRoute, metres: number): { remainingM: number; remainingS: number; arrived: boolean } {
  const { steps, cumulative } = route;
  const total = cumulative[cumulative.length - 1] ?? 0;
  const d = Math.min(Math.max(metres, 0), total);
  const remainingM = Math.max(0, total - d);
  const arrived = total > 0 ? remainingM <= 0.05 : true;
  if (arrived) return { remainingM: 0, remainingS: 0, arrived: true };
  let remainingS = 0;
  for (let i = 1; i < steps.length; i++) {
    const s = steps[i];
    const a = cumulative[s.ptRange[0]] ?? 0;
    const b = cumulative[s.ptRange[1]] ?? a;
    if (b <= d) continue;
    if (a >= d) {
      remainingS += s.seconds;
    } else {
      const span = b - a;
      const frac = span > 1e-6 ? (b - d) / span : 0;
      remainingS += s.seconds * frac;
    }
  }
  return { remainingM, remainingS, arrived: false };
}

/** Next upcoming elevator step with a connectorId that can be simulated as out of service (never stairs). */
export function findNextElevatorOutageStep(route: GuidedRoute, stepIndex: number): RouteStep | null {
  const upcoming = route.steps.slice(Math.max(1, stepIndex));
  return upcoming.find((st) => st.kind === 'elevator' && Boolean(st.connectorId)) ?? null;
}

/**
 * Find the nearest graph node to the traveller's live route position at `progress`.
 * Uses `levelAtProgress` rather than `activeLevel` so inspecting another floor never corrupts origin lookup.
 */
export function nearestNodeAtProgress(station: Station, route: GuidedRoute, progress: number): number {
  const zOf = (id: string) => station.floors.find((f) => f.levelId === id)?.zM ?? 0;
  const level = levelAtProgress(route, progress, '2d', zOf);
  const pos = pointAt(route, progress);
  let bestId = route.path.hops[0]?.from.id ?? station.hereNodeId;
  let bestD = Infinity;
  for (const n of station.graph.nodes) {
    if (level && n.levelId !== level) continue;
    const d = Math.hypot(n.x - pos.x, n.y - pos.y);
    if (d < bestD) {
      bestD = d;
      bestId = n.id;
    }
  }
  return bestId;
}

/**
 * Pick a valid nearby off-route node on the traveller's actual floor (`levelAtProgress`),
 * excluding `toNodeId`, and verified to have a non-empty route back to `toNodeId` under `profile`/`blocked`.
 * Returns null if already arrived or no reachable off-route node exists.
 */
export function findOffRouteCandidate(
  station: Station,
  route: GuidedRoute,
  progress: number,
  toNodeId: number,
  profile: RouteProfile,
  blocked: readonly string[],
): NavNode | null {
  if (remainingAtProgress(route, progress).arrived) return null;
  const zOf = (id: string) => station.floors.find((f) => f.levelId === id)?.zM ?? 0;
  const level = levelAtProgress(route, progress, '2d', zOf);
  if (!level) return null;
  const pos = pointAt(route, progress);
  const curNodeId = nearestNodeAtProgress(station, route, progress);
  const onPathNodeIds = new Set(route.path.hops.flatMap((h) => [h.from.id, h.to.id]));
  const blockedSet = new Set(blocked);

  const sameFloor = station.graph.nodes
    .filter((n) => n.levelId === level && n.id !== curNodeId && n.id !== toNodeId)
    .map((n) => ({ n, d: Math.hypot(n.x - pos.x, n.y - pos.y), offPath: !onPathNodeIds.has(n.id) }));

  const preferred = sameFloor
    .filter((x) => x.offPath && x.d >= 4 && x.d <= 32)
    .sort((a, b) => Math.abs(a.d - 10) - Math.abs(b.d - 10));
  const fallback = sameFloor
    .filter((x) => !(x.offPath && x.d >= 4 && x.d <= 32))
    .sort((a, b) => Number(b.offPath) - Number(a.offPath) || Math.abs(a.d - 10) - Math.abs(b.d - 10));

  for (const cand of [...preferred, ...fallback]) {
    const res = findRoute(station.graph, cand.n.id, toNodeId, { profile, blocked: blockedSet });
    if (res && res.hops.length > 0) return cand.n;
  }
  return null;
}
