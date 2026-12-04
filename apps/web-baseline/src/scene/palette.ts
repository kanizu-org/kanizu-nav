import type { UnitTone, ZoneKind } from '../data/plan.ts';

/**
 * Sunlit architectural-maquette colours for the station model.
 *
 * The architecture leads: warm-ivory walls, rose-beige platforms, yellow tactile
 * paving and charcoal track beds carry the picture. Tenant blocks sit back at half
 * the saturation of their category tint so they read as massing, not as a legend.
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
  shaftCap: 0x197982, // Brand teal: in service
  shaftCapBlocked: 0xc8321f, // Outage crimson
  gateBody: 0xdce1e5, // Gate cabinet (#DCE1E5)
  gateReader: 0x2e8fd6, // IC card reader (#2E8FD6)
  gateGreen: 0x1b9e4b, // Transit gate green accent (#1B9E4B)
  tactile: 0xf5c518, // Yellow tactile paving (#F5C518)
  ballast: 0x4f4e4b, // Charcoal track ballast
  sleeper: 0x8a847a, // Track sleeper
  steelRail: 0x2f3236, // Charcoal running rail
  unitEdge: 0x868b8f, // Crisp architectural hairline (#868B8F)
  selected: 0x197982, // Brand teal selection
  walkwayBelt: 0x3c4046, // Moving-walkway tread
  walkwaySide: 0xe6e8e6, // Moving-walkway balustrade
  boarding: 0x17803f, // Wheelchair boarding mark on the platform edge
} as const;

export const ZONE_COLOR: Record<ZoneKind, number> = {
  free: 0xeeeae0, // Free concourse (#EEEAE0)
  paid: 0xcfe2f2, // Paid concourse (#CFE2F2)
  express: 0xbfd8ee, // Express paid (#BFD8EE)
  platform: 0xf2dcd8, // Rose-beige platform (#F2DCD8)
  outdoor: 0xe8e5dd, // Circulation / station plaza (#E8E5DD)
  trackbed: 0x4f4e4b, // Charcoal track ballast
};

/** Category tints at half saturation (HSL), lightness unchanged. */
export const UNIT_COLOR: Record<UnitTone, number> = {
  food: 0xeaddd3,
  shop: 0xe9dde3,
  restroom: 0xd3dfe0,
  locker: 0xd1d7db,
  info: 0xd9e2db,
  elevator: 0xd3dfe0,
  gate: 0xdee1e3,
  platform: 0xf2dcd8,
  exit: 0xe5ddc1,
  service: 0xdedddb,
};

/**
 * The flat 2D drawing. These are the design system's map tokens, value for value
 * (styles/tokens.css → --map-*), so the plan and the chrome around it stay one picture.
 */
export const PLAN_BG = 0xfafaf8;

export const PLAN = {
  free: 0xffffff, // --map-free-area
  facilities: 0xddebec, // --map-facilities
  selected: 0xb7d6da, // turquoise 300: the facility under the selected pin
  border: 0x657678, // --map-border
  borderSoft: 0x939fa1, // --icon-map-border
  railway: 0x939fa1, // --map-railway
  trackbed: 0xf2f2f2, // --map-prohibited
  walkway: 0xe5e5e5, // --map-road
  escalator: 0xf2f2f2,
  gate: 0x657678,
} as const;

export const PLAN_ZONE: Record<ZoneKind, number> = {
  free: 0xffffff,
  paid: 0xf2f7fb, // --map-paid-area
  express: 0xe5eff7, // --map-paid-area-express
  platform: 0xf2f7fb,
  outdoor: 0xf2f2f2, // --map-prohibited: open plaza, outside the building line
  trackbed: 0xf2f2f2,
};
