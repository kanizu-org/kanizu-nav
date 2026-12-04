import type { CategoryId, LevelId, PoiId } from '../domain/types.ts';

/**
 * Declarative architectural description of the synthetic station.
 * The Three.js builder (scene/buildSynthetic.ts) turns this into sunlit massing;
 * a real `.knznav` package replaces it with the exported per-floor GLBs.
 */

export type Rect = [x0: number, y0: number, x1: number, y1: number];
export type ZoneKind = 'free' | 'paid' | 'express' | 'platform' | 'outdoor' | 'trackbed';
export type UnitTone = CategoryId | 'service';

export interface UnitPlan {
  unitId: string;
  poiId?: PoiId;
  rect: Rect;
  heightM: number;
  tone: UnitTone;
}

export interface GatePlan {
  /** Centre of the gate line. */
  x: number;
  y: number;
  /** Axis the row of cabinets runs along. */
  axis: 'x' | 'y';
  lengthM: number;
  icOnly: boolean;
}

export interface TrackPlan {
  y: number;
  x0: number;
  x1: number;
  color: string;
}

export interface FloorPlan {
  levelId: LevelId;
  /** Slab outline (counter-clockwise) and the openings cut through it. */
  outlines: [number, number][][];
  holes: Rect[];
  zones: { rect: Rect; zone: ZoneKind }[];
  walls: [number, number, number, number][];
  /** Low guard rails along open slab edges. */
  rails: [number, number, number, number][];
  /** Close the slab outline with full-height walls (underground levels). */
  perimeterWalls?: boolean;
  units: UnitPlan[];
  gates: GatePlan[];
  tracks: TrackPlan[];
  /** Tactile paving strip centre-lines. */
  tactile: [number, number, number, number][];
  /** Moving walkways: a belt between two points on this floor. */
  walkways?: { id: string; from: [number, number]; to: [number, number]; widthM: number }[];
  /** Platform-edge boarding marks (wheelchair door positions), painted on the slab. */
  boarding?: [number, number][];
  /** Slab thickness override; platforms read thicker. */
  slabM?: number;
}

export interface FlightPlan {
  from: [number, number, number];
  to: [number, number, number];
}

export interface RampConnectorPlan {
  id: string;
  kind: 'stairs' | 'escalator';
  levels: [LevelId, LevelId];
  widthM: number;
  flights: FlightPlan[];
  landings: { rect: Rect; z: number }[];
}

export interface ElevatorPlan {
  id: string;
  kind: 'elevator';
  levels: [LevelId, LevelId];
  /** Level ID of every landing the car stops at, matching `stopsZ` order. */
  stopLevelIds?: LevelId[];
  rect: Rect;
  z0: number;
  z1: number;
  /** Elevation of every landing the car stops at. */
  stopsZ: number[];
  door: 'n' | 's' | 'e' | 'w';
}

export type ConnectorPlan = RampConnectorPlan | ElevatorPlan;

export interface StationPlan {
  floors: FloorPlan[];
  connectors: ConnectorPlan[];
  /** Horizontal bounds of everything, for camera framing. */
  bounds: Rect;
}
