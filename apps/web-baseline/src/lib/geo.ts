/**
 * Zero-PROJ WGS84 → ECEF → local ENU, anchored at `manifest.anchor`.
 * Closed-form, as mandated by docs/backend-provider-contract.md §2.2 — never a
 * metres-per-degree tangent approximation.
 */
const A = 6378137.0;
const F = 1 / 298.257223563;
const E2 = F * (2 - F);

export interface Anchor {
  lon: number;
  lat: number;
  elev_m: number;
}

export function wgs84ToEcef(lonDeg: number, latDeg: number, h: number): [number, number, number] {
  const lam = (lonDeg * Math.PI) / 180;
  const phi = (latDeg * Math.PI) / 180;
  const sinPhi = Math.sin(phi);
  const cosPhi = Math.cos(phi);
  const n = A / Math.sqrt(1 - E2 * sinPhi * sinPhi);
  return [(n + h) * cosPhi * Math.cos(lam), (n + h) * cosPhi * Math.sin(lam), (n * (1 - E2) + h) * sinPhi];
}

export type EnuFrame = 'station-local-tp' | 'ecef-enu';

export function makeEnuProjector(anchor: Anchor, frame: EnuFrame = 'station-local-tp') {
  const lam0 = (anchor.lon * Math.PI) / 180;
  const phi0 = (anchor.lat * Math.PI) / 180;
  const sinLam0 = Math.sin(lam0);
  const cosLam0 = Math.cos(lam0);
  const sinPhi0 = Math.sin(phi0);
  const cosPhi0 = Math.cos(phi0);
  const [x0, y0, z0] = wgs84ToEcef(anchor.lon, anchor.lat, anchor.elev_m);
  /**
   * Returns [east_m, north_m, up_m].
   * - `'station-local-tp'`: `up` follows station datum (`zM - anchor.elev_m`).
   * - `'ecef-enu'`: pure ellipsoidal ECEF-to-ENU rotation on all three axes.
   */
  return (lon: number, lat: number, zM: number): [number, number, number] => {
    const [x, y, z] = wgs84ToEcef(lon, lat, zM);
    const dx = x - x0;
    const dy = y - y0;
    const dz = z - z0;
    const east = -sinLam0 * dx + cosLam0 * dy;
    const north = -sinPhi0 * cosLam0 * dx - sinPhi0 * sinLam0 * dy + cosPhi0 * dz;
    const up = frame === 'ecef-enu' ? cosPhi0 * cosLam0 * dx + cosPhi0 * sinLam0 * dy + sinPhi0 * dz : zM - anchor.elev_m;
    return [east, north, up];
  };
}
