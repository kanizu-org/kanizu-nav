import type { UnitTone, ZoneKind } from '../data/plan.ts';

/**
 * Calibrated Kanizu `Palette::StaNavi` daylight architectural maquette colours
 * (matching `kanizu-3d/src/massing/palette.rs`).
 */
export const PAPER = 0xf4f4f0; // Alabaster studio backdrop (#F4F4F0)

export const SCENE = {
  slabSide: 0xdfdeda, // Restricted / slab body (#DFDEDA)
  platformSide: 0xb8bcbf, // Platform fascia (#B8BCBF)
  coping: 0xe4e4e0, // Platform coping (#E4E4E0)
  wall: 0xfbf7ef, // Warm ivory wall (#FBF7EF)
  wallCap: 0xece8df, // Wall top cap (#ECE8DF)
  wallLine: 0x868b8f, // Architectural hairline (#868B8F)
  rail: 0xc6ced4, // Guard rail
  stair: 0xf2f0ea, // Stair tread (#F2F0EA)
  stairSide: 0xdcd8d0, // Stair stringer (#DCD8D0)
  escalatorTread: 0x5c646e, // Escalator step (#5C646E)
  escalatorSide: 0xeaecea, // Escalator skirt (#EAECEA)
  handrail: 0x2c3135, // Escalator handrail (#2C3135)
  shaft: 0xf7f7f4, // Solid matte-white elevator (#F7F7F4)
  shaftDoor: 0xc6ced4, // Elevator door (#C6CED4)
  shaftReveal: 0x6a727a, // Elevator door reveal (#6A727A)
  shaftCapBase: 0xe6e8ea, // Elevator roof cap (#E6E8EA)
  shaftCap: 0x0f6d72, // Sta.Navi deep transit teal operational beacon
  shaftCapBlocked: 0xc8321f, // Outage crimson
  gateBody: 0xdce1e5, // Gate cabinet (#DCE1E5)
  gateReader: 0x2e8fd6, // IC card reader (#2E8FD6)
  gateGreen: 0x1b9e4b, // Transit gate green accent (#1B9E4B)
  tactile: 0xf5c518, // Yellow tactile paving (#F5C518)
  ballast: 0x5e5d5a, // Track ballast (#5E5D5A)
  sleeper: 0x8c867c, // Track sleeper (#8C867C)
  steelRail: 0xd8dfe6, // Bright steel rail (#D8DFE6)
  unitEdge: 0x868b8f, // Crisp architectural hairline (#868B8F)
  selected: 0x0f6d72, // Sta.Navi deep transit teal highlight
  outline: 0x868b8f, // Ghosted floor hairline (#868B8F)
} as const;

export const ZONE_COLOR: Record<ZoneKind, number> = {
  free: 0xeeeae0, // Free concourse (#EEEAE0)
  paid: 0xcfe2f2, // Paid concourse (#CFE2F2)
  express: 0xbfd8ee, // Express paid (#BFD8EE)
  platform: 0xf2dcd8, // Rose-beige platform (#F2DCD8)
  outdoor: 0xe8e5dd, // Circulation / station plaza (#E8E5DD)
  trackbed: 0x5e5d5a, // Track ballast (#5E5D5A)
};

export const UNIT_COLOR: Record<UnitTone, number> = {
  food: 0xf5dcc8,
  shop: 0xf0d6e2,
  restroom: 0xcde5e6, // Palette::StaNavi Facilities (#CDE5E6)
  locker: 0xccd7e0, // Palette::StaNavi locker body (#CCD7E0)
  info: 0xd4e6d8,
  elevator: 0xcde5e6,
  gate: 0xdce1e5,
  platform: 0xf2dcd8,
  exit: 0xf6e6b0,
  service: 0xdfdeda, // Palette::StaNavi Restricted (#DFDEDA)
};
