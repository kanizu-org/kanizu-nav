import type { Lang, Poi } from '../domain/types.ts';
import { pickL10n } from '../i18n/lang.ts';
import { REST_AZIMUTH_3D, type ViewMode } from '../wasm/types.ts';

/**
 * Three explicit positioning honesty states:
 * - `none`: no position fix (`?gps=off` or cleared); hide walking times, sort by name, ask for start.
 * - `ambiguous`: approximate / low-confidence / unconfirmed floor or fare-gate straddle (`zone_ambiguous`).
 * - `locked`: confident, floor-locked fix.
 */
export type PositionStatus = 'none' | 'ambiguous' | 'locked';

/** Minimum bearing offset from north-up (radians) before the compass reset button appears. */
export const COMPASS_THRESHOLD_RAD = 0.05;
/** Horizontal 1-sigma accuracy above which a position is marked approximate / ambiguous. */
export const APPROXIMATE_ACCURACY_M = 8.0;
/** Floor posterior confidence below which a position is marked ambiguous. */
export const LOW_FLOOR_CONFIDENCE = 0.65;

export interface PositionQualityInput {
  zoneAmbiguous?: boolean;
  accuracyM?: number;
  floorLocked?: boolean;
  floorConfidence?: number;
}

export function wrapBearingRad(angleRad: number): number {
  let a = angleRad;
  while (a > Math.PI) a -= 2 * Math.PI;
  while (a < -Math.PI) a += 2 * Math.PI;
  return a;
}

/** Derives the three-state honesty status from availability and the latest estimate quality. */
export function derivePositionStatus(
  positionAvailable: boolean,
  quality?: PositionQualityInput | null,
): PositionStatus {
  if (!positionAvailable) return 'none';
  if (!quality) return 'locked';
  if (quality.zoneAmbiguous) return 'ambiguous';
  if (quality.floorLocked === false) return 'ambiguous';
  if (typeof quality.accuracyM === 'number' && Number.isFinite(quality.accuracyM) && quality.accuracyM > APPROXIMATE_ACCURACY_M) {
    return 'ambiguous';
  }
  if (
    typeof quality.floorConfidence === 'number' &&
    Number.isFinite(quality.floorConfidence) &&
    quality.floorConfidence < LOW_FLOOR_CONFIDENCE
  ) {
    return 'ambiguous';
  }
  return 'locked';
}

/** Whether the map is rotated far enough from north-up (> 0.05 rad) to show the compass button. */
export function isCompassVisible(bearingRad: number, viewMode: ViewMode): boolean {
  if (!Number.isFinite(bearingRad)) return false;
  const rest = viewMode === '3d' ? REST_AZIMUTH_3D : 0;
  return Math.abs(wrapBearingRad(bearingRad - rest)) > COMPASS_THRESHOLD_RAD;
}

/** Walking times are never shown when there is no position fix. */
export function shouldShowWalkingTimes(status: PositionStatus): boolean {
  return status !== 'none';
}

/** Sorts a POI list by localized name when no position fix is available. */
export function sortPoisByName<T extends { name: Poi['name'] }>(items: readonly T[], lang: Lang): T[] {
  return [...items].sort((a, b) => pickL10n(a.name, lang).localeCompare(pickL10n(b.name, lang), lang));
}

/** True when a route preview must ask the user to pick an explicit start point. */
export function needsExplicitStart(
  routeFrom: string | null,
  status: PositionStatus,
  hasFromMapPin: boolean,
): boolean {
  if (!routeFrom) return true;
  if (routeFrom === 'here' && status === 'none') return true;
  if (routeFrom === 'map' && !hasFromMapPin) return true;
  return false;
}
