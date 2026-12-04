import type { GuidedRoute } from '../domain/guidance.ts';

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
};

/** Position `metres` along the route polyline. */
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
  const flat = Math.hypot(b.x - a.x, b.y - a.y);
  if (flat > 0.3) {
    out.heading = Math.atan2(b.y - a.y, b.x - a.x);
    out.hasHeading = true;
  }
  return out;
}

/** Demo walking speed: brisk enough to watch a whole journey in a few seconds. */
export const DEMO_SPEED_MPS = 9;
