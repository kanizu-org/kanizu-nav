import { arc, bar, disc, discCut, poly, polyCut, rect, rectCut } from './geometry.ts';

/**
 * Sta.Navi transit pictograms — an original set drawn for this app in the manner of
 * public-information symbols: solid figures, one ink, no outlines.
 *
 * Grid rules, checked against every glyph below:
 *   · 24 × 24 units, artwork inside a 2-unit safe margin (x, y ∈ 2 … 22)
 *   · one `currentColor` fill, no strokes
 *   · no bar, gap or counter narrower than 1.75 units, so a glyph holds at 14 px
 */

/** Seated figure with a wheel; `s` scales the layout while limbs keep a legible weight. */
function wheelchairUser(ox: number, oy: number, s: number) {
  const t = Math.max(1.8, 2.3 * s);
  const X = (x: number) => ox + x * s;
  const Y = (y: number) => oy + y * s;
  return [
    disc(X(9.3), Y(4.5), Math.max(1.9, 2.3 * s)),
    rect(X(9.2) - t / 2, Y(7.6), t, 6.8 * s), // back
    rect(X(9.2) - t / 2, Y(13.75) - t / 2, 7.4 * s, t), // seat
    bar(X(14.3), Y(13.6), X(17.6), Y(19.6), t), // shin
    rect(X(17), Y(19.65) - t * 0.45, 4.6 * s, t * 0.9, 0.4), // foot
    arc(X(9.8), Y(15.9), 6.1 * s, 6.1 * s - t * 0.87, 50, 245), // wheel
  ].join('');
}

const HEAD = disc(12, 4.5, 2.3);

/** The moving stairway and its rider, shared by both directions. */
const ESCALATOR = [
  poly([2, 18.2], [6.6, 18.2], [14.8, 7.6], [22, 7.6], [22, 10.4], [16.2, 10.4], [8, 21], [2, 21]),
  disc(9.4, 4.6, 2.1),
  poly([7.8, 8.5], [11, 8.5], [11, 12.7], [7.8, 16.8]),
].join('');

const GLYPHS = {
  /* ── restrooms ── */
  // The pair, for "restrooms" as a category; the single figures below label what one block offers.
  toilet: [
    disc(5.5, 4.4, 2.1),
    rect(2, 8.2, 7, 7.6, 1.4),
    rect(2, 14.4, 2.6, 7.6, 0.8),
    rect(6.4, 14.4, 2.6, 7.6, 0.8),
    disc(17.5, 4.4, 2.1),
    poly([15.6, 8.2], [19.4, 8.2], [22, 17], [13, 17]),
    rect(14.6, 16.6, 2, 5.4, 0.8),
    rect(18.4, 16.6, 2, 5.4, 0.8),
  ],
  'toilet-men': [HEAD, rect(7.3, 8.6, 9.4, 7.4, 1.7), rect(8.1, 14.5, 2.9, 7.5, 0.9), rect(13, 14.5, 2.9, 7.5, 0.9)],
  'toilet-women': [HEAD, poly([9.6, 8.6], [14.4, 8.6], [17.9, 17.2], [6.1, 17.2]), rect(9, 16.8, 2.1, 5.2, 0.8), rect(12.9, 16.8, 2.1, 5.2, 0.8)],
  'toilet-accessible': [wheelchairUser(0, 0, 1)],
  'toilet-diaper': [
    disc(12, 5.4, 3),
    rect(4.6, 10.2, 14.8, 2.3, 1.15),
    rect(8.6, 10.2, 6.8, 5.4, 1.2),
    poly([7.2, 14.4], [16.8, 14.4], [16.8, 16.8], [13.4, 21.6], [10.6, 21.6], [7.2, 16.8]),
  ],
  'toilet-ostomate': [
    HEAD,
    rect(6.6, 8.6, 10.8, 13.4, 2.4),
    polyCut(
      [11.05, 12],
      [12.95, 12],
      [12.95, 14.25],
      [15.2, 14.25],
      [15.2, 16.15],
      [12.95, 16.15],
      [12.95, 18.4],
      [11.05, 18.4],
      [11.05, 16.15],
      [8.8, 16.15],
      [8.8, 14.25],
      [11.05, 14.25],
    ),
  ],

  /* ── lockers ── */
  locker: [
    rect(3.5, 2.5, 7.6, 8.6, 1.3),
    rect(12.9, 2.5, 7.6, 8.6, 1.3),
    rect(3.5, 12.9, 7.6, 8.6, 1.3),
    rect(12.9, 12.9, 7.6, 8.6, 1.3),
    discCut(8.2, 6.8, 1),
    discCut(17.6, 6.8, 1),
    discCut(8.2, 17.2, 1),
    discCut(17.6, 17.2, 1),
  ],
  'luggage-counter': [
    rect(8.8, 2.4, 6.4, 6.7, 1.8),
    rectCut(10.7, 4.3, 2.6, 4.6, 0.6),
    rect(5.2, 7.2, 13.6, 10, 1.8),
    rectCut(8.6, 9.1, 1.9, 6.2, 0.9),
    rectCut(13.5, 9.1, 1.9, 6.2, 0.9),
    rect(2, 19.1, 20, 2.6, 0.6),
  ],

  /* ── connectors ── */
  elevator: [
    rect(3.5, 2.5, 17, 19, 2.6),
    rectCut(5.4, 4.4, 13.2, 15.2, 1),
    poly([12, 6.3], [15.8, 10.9], [8.2, 10.9]),
    poly([8.2, 13.1], [15.8, 13.1], [12, 17.7]),
  ],
  'escalator-up': [ESCALATOR, poly([18, 13], [21.8, 17], [14.2, 17]), rect(17, 16.6, 2, 4.9)],
  'escalator-down': [ESCALATOR, rect(17, 13, 2, 4.8), poly([14.2, 17.4], [21.8, 17.4], [18, 21.5])],
  stairs: [poly([2, 21], [2, 17], [7, 17], [7, 13], [12, 13], [12, 9], [17, 9], [17, 5], [22, 5], [22, 21])],
  ramp: [poly([2, 21], [22, 11.5], [22, 21]), bar(4.6, 14.2, 13.8, 9.8, 2), poly([14.69, 12.71], [12.11, 7.29], [17.56, 8.03])],
  'moving-walk': [
    rect(2, 17.4, 20, 3.6, 1.8),
    disc(8.4, 5, 2.1),
    rect(6.8, 8.9, 3.2, 6.7, 1.2),
    rect(12.4, 10.9, 5.2, 2),
    poly([17.2, 8.2], [21.8, 11.9], [17.2, 15.6]),
  ],

  /* ── gates & exits ── */
  gate: [
    rect(3, 5, 4.4, 16.5, 1.5),
    rect(16.6, 5, 4.4, 16.5, 1.5),
    poly([7.3, 9.6], [10.9, 11], [10.9, 13.2], [7.3, 14.6]),
    poly([16.7, 9.6], [13.1, 11], [13.1, 13.2], [16.7, 14.6]),
  ],
  'gate-ic': [
    rect(9.5, 2.4, 12.5, 5.9, 1.3),
    rectCut(11.4, 4.4, 4.2, 1.9, 0.4),
    rect(3, 10.2, 4.4, 11.3, 1.5),
    rect(16.6, 10.2, 4.4, 11.3, 1.5),
    poly([7.3, 13.4], [10.9, 14.6], [10.9, 16.6], [7.3, 17.8]),
    poly([16.7, 13.4], [13.1, 14.6], [13.1, 16.6], [16.7, 17.8]),
  ],
  exit: [
    poly([3, 2.5], [13.5, 2.5], [13.5, 4.6], [5.1, 4.6], [5.1, 19.4], [13.5, 19.4], [13.5, 21.5], [3, 21.5]),
    rect(8.6, 11, 8.6, 2),
    poly([16.8, 7.4], [22, 12], [16.8, 16.6]),
  ],

  /* ── platforms ── */
  platform: [
    rect(4.5, 2.5, 15, 14, 3.2),
    rectCut(6.9, 5, 10.2, 4.8, 1),
    discCut(8.4, 13, 1),
    discCut(15.6, 13, 1),
    poly([7, 18.4], [9.2, 18.4], [7.4, 21.5], [5, 21.5]),
    poly([14.8, 18.4], [17, 18.4], [19, 21.5], [16.6, 21.5]),
  ],
  'wheelchair-door': [wheelchairUser(-0.74, 5.72, 0.74), rect(8.4, 3.3, 5.6, 1.9), poly([13.6, 2], [17.6, 4.25], [13.6, 6.5]), rect(19.8, 2, 2.2, 20)],

  /* ── facilities ── */
  info: [disc(12, 4.6, 2.4), rect(8.4, 9, 5.8, 2.2), rect(10, 9, 4.2, 10.6), rect(7.6, 19.3, 8.8, 2.5)],
  tickets: [
    rect(2.2, 6.2, 19.6, 11.6, 1.6),
    rectCut(7.4, 8.1, 1.8, 2.9),
    rectCut(7.4, 13, 1.8, 2.9),
    rectCut(11.6, 9, 7.4, 1.9),
    rectCut(11.6, 13.1, 4.8, 1.9),
  ],
  food: [
    rect(3.6, 2.4, 1.9, 6.6, 0.9),
    rect(8.3, 2.4, 1.9, 6.6, 0.9),
    rect(3.6, 7.4, 6.6, 3.2, 1.6),
    rect(5.85, 9, 2.1, 12.6, 1.05),
    poly([14.4, 2.4], [16.4, 2.4], [19.8, 6.2], [19.8, 13.2], [14.4, 13.2]),
    rect(14.4, 12.2, 2.3, 9.4, 1.1),
  ],
  shop: [rect(8, 2.4, 8, 9.6, 4), rectCut(9.9, 4.3, 4.2, 7.7, 2.1), rect(4.2, 8.4, 15.6, 13.2, 2)],
} satisfies Record<string, string[]>;

export type PictoName = keyof typeof GLYPHS;

/** Path data per glyph (one `d`, non-zero fill). */
export const PICTO = Object.fromEntries(Object.entries(GLYPHS).map(([name, parts]) => [name, parts.join('')])) as Record<PictoName, string>;

export const PICTO_NAMES = Object.keys(GLYPHS) as PictoName[];

/**
 * Way-finding arrows for turn-by-turn steps, drawn to the same grid rules. They are
 * direction marks rather than facility pictograms, so they live beside the set.
 */
const WAY = {
  straight: [rect(10.6, 9.6, 2.8, 11.9), poly([12, 2.5], [18.4, 10.4], [5.6, 10.4])],
  left: [rect(13.6, 7.4, 2.8, 14.1), rect(8.6, 7.4, 7.8, 2.8), poly([2.5, 8.8], [9.4, 3.2], [9.4, 14.4])],
  right: [rect(7.6, 7.4, 2.8, 14.1), rect(7.6, 7.4, 7.8, 2.8), poly([21.5, 8.8], [14.6, 3.2], [14.6, 14.4])],
  back: [arc(12, 9.6, 6.4, 3.6, 180, 360), rect(15.6, 9.6, 2.8, 11.9), rect(5.6, 9.6, 2.8, 5.2), poly([2.4, 14.4], [11.6, 14.4], [7, 21.5])],
  origin: [disc(12, 12, 8.6), discCut(12, 12, 6.3), disc(12, 12, 3.4)],
  arrive: [disc(12, 9.4, 6.9), poly([6.2, 12.9], [17.8, 12.9], [12, 22]), discCut(12, 9.4, 2.6)],
} satisfies Record<string, string[]>;

export type WayName = keyof typeof WAY;

export const WAY_MARK = Object.fromEntries(Object.entries(WAY).map(([name, parts]) => [name, parts.join('')])) as Record<WayName, string>;
