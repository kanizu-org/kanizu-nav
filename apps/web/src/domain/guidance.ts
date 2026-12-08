import type { ConnectorKind, L10n, LevelId } from './types.ts';

/**
 * Turn-by-turn guidance view types produced from the Rust core (`KnzSession` `route.plan`).
 */

export type StepKind =
  | 'start'
  | 'walk'
  | 'gate'
  | 'stairs'
  | 'escalator'
  | 'elevator'
  | 'ramp'
  | 'moving_walkway'
  | 'arrive';

export type Turn = 'straight' | 'left' | 'right' | 'back';

export interface RoutePoint {
  x: number;
  y: number;
  z: number;
  levelId: LevelId;
  hop: number;
}

export interface RouteMetrics {
  /** Time-weighted equivalent walking metres (duration_s * WALK_SPEED_MPS) for ETA formatting. */
  costM: number;
  /** Physical walked metres along the route. */
  lengthM: number;
  /** Rust time-model travel duration in seconds. */
  seconds: number;
  /** Edge ids traversed by the route (used to check whether two profiles chose the exact same path). */
  edgeIds: number[];
}

export interface RouteStep {
  kind: StepKind;
  levelId: LevelId;
  /** Set only when the step changes floor. A connector that stays on its floor leaves it unset. */
  toLevelId?: LevelId;
  title: L10n;
  detail?: L10n;
  distanceM: number;
  /** Distance walked from the origin once this step is complete. */
  cumulativeM: number;
  seconds: number;
  /** Inclusive polyline vertex range this step covers. */
  ptRange: [number, number];
  /** Graph node the traveller stands on when this step begins — the reroute origin. */
  fromNodeId: number;
  connectorId?: string;
  icOnly?: boolean;
  direction?: 'up' | 'down';
  uturn?: boolean;
  gateDirection?: 'enter' | 'exit' | 'transfer';
  turn?: Turn;
  outdoor?: boolean;
  /** POI id of the ILNM landmark anchored to this step, if any. */
  landmarkPoiId?: string;
}

export interface RouteSummary {
  levels: LevelId[];
  connectors: { kind: ConnectorKind; connectorId?: string; from: LevelId; to: LevelId }[];
  gates: number;
  outdoorM: number;
  stepFree: boolean;
}

export interface GuidedRoute {
  path: RouteMetrics;
  points: RoutePoint[];
  steps: RouteStep[];
  summary: RouteSummary;
  /** Cumulative 3D length at each polyline vertex. */
  cumulative: number[];
}
