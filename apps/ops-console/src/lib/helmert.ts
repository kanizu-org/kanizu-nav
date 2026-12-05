/**
 * 2D Helmert alignment — a TypeScript mirror of `nav-gateway`'s solver, used
 * by the seeded preview so the inspector stays interactive with no gateway.
 * Against a live gateway the server's own solve is shown instead.
 *
 * Same pipeline, same closed forms: EPSG:3857 → WGS84 → ECEF → local ENU
 * about the package anchor, then a least-squares similarity transform.
 * `scripts/check-helmert.ts` holds the two implementations to each other.
 *
 * Dependency-free on purpose: Node runs this file directly in that check.
 */

import type { AlignmentReport, ControlPoint, HelmertParams, PointReport } from './types.ts';

const A = 6_378_137.0;
const E2 = 0.006_694_379_990_141_316;
const RAD = Math.PI / 180;

export const RMS_GATE_M = 1.0;
export const MIN_CONTROL_POINTS = 3;

export function epsg3857ToWgs84(x: number, y: number): [number, number] {
  return [x / A / RAD, (2 * Math.atan(Math.exp(y / A)) - Math.PI / 2) / RAD];
}

function wgs84ToEcef(lon: number, lat: number, h: number): [number, number, number] {
  const [sinLam, cosLam] = [Math.sin(lon * RAD), Math.cos(lon * RAD)];
  const [sinPhi, cosPhi] = [Math.sin(lat * RAD), Math.cos(lat * RAD)];
  const n = A / Math.sqrt(1 - E2 * sinPhi * sinPhi);
  return [(n + h) * cosPhi * cosLam, (n + h) * cosPhi * sinLam, (n * (1 - E2) + h) * sinPhi];
}

/** `(east, north)` metres about `anchor = [lon, lat, elev_m]`, at the anchor's elevation. */
export function enuFrame(anchor: readonly [number, number, number]) {
  const [lon0, lat0, h0] = anchor;
  const origin = wgs84ToEcef(lon0, lat0, h0);
  const [sinLam, cosLam] = [Math.sin(lon0 * RAD), Math.cos(lon0 * RAD)];
  const [sinPhi, cosPhi] = [Math.sin(lat0 * RAD), Math.cos(lat0 * RAD)];
  const toEnu = (lon: number, lat: number): [number, number] => {
    const [x, y, z] = wgs84ToEcef(lon, lat, h0);
    const [dx, dy, dz] = [x - origin[0], y - origin[1], z - origin[2]];
    return [-sinLam * dx + cosLam * dy, -sinPhi * cosLam * dx - sinPhi * sinLam * dy + cosPhi * dz];
  };
  return { toEnu, mercatorToEnu: (x: number, y: number) => toEnu(...epsg3857ToWgs84(x, y)) };
}

export function apply(params: HelmertParams, [x, y]: readonly [number, number]): [number, number] {
  const [sin, cos] = [Math.sin(params.rotation_rad), Math.cos(params.rotation_rad)];
  return [params.tx_m + params.scale * (cos * x - sin * y), params.ty_m + params.scale * (sin * x + cos * y)];
}

export class HelmertError extends Error {}

/** Solves `points` in the frame of a package anchored at `anchor`. Throws {@link HelmertError} when no solve exists. */
export function evaluate(anchor: readonly [number, number, number], points: readonly ControlPoint[]): AlignmentReport {
  const frame = enuFrame(anchor);
  const placed = points.map((point) => ({
    point,
    source: frame.mercatorToEnu(point.source_x, point.source_y),
    target: frame.toEnu(point.target_lon, point.target_lat),
  }));
  const used = placed.filter(({ point }) => point.enabled);
  if (used.length < MIN_CONTROL_POINTS) {
    throw new HelmertError(`${used.length} control point(s) enabled; at least ${MIN_CONTROL_POINTS} are needed`);
  }

  const n = used.length;
  const mean = (pick: (p: (typeof used)[number]) => number) => used.reduce((sum, p) => sum + pick(p), 0) / n;
  const [sx, sy] = [mean((p) => p.source[0]), mean((p) => p.source[1])];
  const [tx, ty] = [mean((p) => p.target[0]), mean((p) => p.target[1])];
  let [dot, cross, spread] = [0, 0, 0];
  for (const p of used) {
    const [x, y] = [p.source[0] - sx, p.source[1] - sy];
    const [u, v] = [p.target[0] - tx, p.target[1] - ty];
    dot += x * u + y * v;
    cross += x * v - y * u;
    spread += x * x + y * y;
  }
  if (spread < 1e-4) throw new HelmertError('the control points all sit at one place');
  const [a, b] = [dot / spread, cross / spread];
  const scale = Math.hypot(a, b);
  if (scale < 1e-9) throw new HelmertError('the control points do not determine a transform');
  const params: HelmertParams = { tx_m: tx - (a * sx - b * sy), ty_m: ty - (b * sx + a * sy), scale, rotation_rad: Math.atan2(b, a) };

  const reports: PointReport[] = placed.map(({ point, source, target }) => {
    const aligned = apply(params, source);
    const [east, north] = [aligned[0] - target[0], aligned[1] - target[1]];
    return {
      id: point.id,
      label: point.label,
      enabled: point.enabled,
      source_enu: source,
      target_enu: target,
      aligned_enu: aligned,
      residual: { east_m: east, north_m: north, norm_m: Math.hypot(east, north) },
    };
  });
  const enabled = reports.filter((r) => r.enabled);
  const rms = Math.sqrt(enabled.reduce((sum, r) => sum + r.residual.norm_m ** 2, 0) / n);
  const maxResidual = enabled.reduce((max, r) => Math.max(max, r.residual.norm_m), 0);
  const warnings: string[] = [];
  if (n === MIN_CONTROL_POINTS) warnings.push('Solved from the minimum of three points: one bad point can hide in the fit. Add more.');
  if (Math.abs(scale - 1) > 0.02) warnings.push(`Scale ${scale.toFixed(4)} is more than 2 % from 1: check the control points' units and CRS.`);
  if (Math.abs(params.rotation_rad) > 10 * RAD)
    warnings.push(`Rotation of ${(params.rotation_rad / RAD).toFixed(1)}° is unusually large for a georeferenced feed.`);
  return {
    params,
    rotation_deg: params.rotation_rad / RAD,
    rms_m: rms,
    max_residual_m: maxResidual,
    gate_m: RMS_GATE_M,
    // Strictly under the gate, as on the gateway: exactly 1.0 m fails.
    passes_gate: Number.isFinite(rms) && rms < RMS_GATE_M,
    used_points: n,
    points: reports,
    warnings,
  };
}
