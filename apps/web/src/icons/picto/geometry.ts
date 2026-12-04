/**
 * Path builders for the pictogram set.
 *
 * Every glyph is one `<path>` of closed, filled shapes on a 24-unit grid — no strokes.
 * The path uses the non-zero fill rule: solids are wound clockwise and cut-outs
 * counter-clockwise, so overlapping solids merge and a cut-out only ever removes
 * ink from the solid it sits in. A cut-out must lie inside a solid.
 */

const n = (v: number) => String(Math.round(v * 100) / 100);

type Pt = readonly [number, number];

function area(pts: readonly Pt[]) {
  let a = 0;
  for (let i = 0; i < pts.length; i++) {
    const [x0, y0] = pts[i];
    const [x1, y1] = pts[(i + 1) % pts.length];
    a += x0 * y1 - x1 * y0;
  }
  return a; // > 0 is clockwise on screen (y grows downward)
}

function polygon(pts: readonly Pt[], clockwise: boolean) {
  const ordered = area(pts) > 0 === clockwise ? pts : [...pts].reverse();
  return `M${ordered.map(([x, y]) => `${n(x)} ${n(y)}`).join('L')}Z`;
}

/** Solid polygon (any winding in, clockwise out). */
export const poly = (...pts: Pt[]) => polygon(pts, true);
/** Polygonal cut-out. */
export const polyCut = (...pts: Pt[]) => polygon(pts, false);

function roundRect(x: number, y: number, w: number, h: number, r: number, clockwise: boolean) {
  const rad = Math.min(r, w / 2, h / 2);
  if (rad <= 0) {
    return polygon(
      [
        [x, y],
        [x + w, y],
        [x + w, y + h],
        [x, y + h],
      ],
      clockwise,
    );
  }
  const a = `A${n(rad)} ${n(rad)} 0 0 ${clockwise ? 1 : 0}`;
  return clockwise
    ? `M${n(x + rad)} ${n(y)}H${n(x + w - rad)}${a} ${n(x + w)} ${n(y + rad)}V${n(y + h - rad)}${a} ${n(x + w - rad)} ${n(y + h)}H${n(x + rad)}${a} ${n(x)} ${n(y + h - rad)}V${n(y + rad)}${a} ${n(x + rad)} ${n(y)}Z`
    : `M${n(x + rad)} ${n(y)}${a} ${n(x)} ${n(y + rad)}V${n(y + h - rad)}${a} ${n(x + rad)} ${n(y + h)}H${n(x + w - rad)}${a} ${n(x + w)} ${n(y + h - rad)}V${n(y + rad)}${a} ${n(x + w - rad)} ${n(y)}Z`;
}

/** Solid rectangle, optionally rounded. */
export const rect = (x: number, y: number, w: number, h: number, r = 0) => roundRect(x, y, w, h, r, true);
/** Rectangular cut-out. */
export const rectCut = (x: number, y: number, w: number, h: number, r = 0) => roundRect(x, y, w, h, r, false);

function circle(cx: number, cy: number, r: number, clockwise: boolean) {
  const sweep = clockwise ? 1 : 0;
  return `M${n(cx - r)} ${n(cy)}A${n(r)} ${n(r)} 0 1 ${sweep} ${n(cx + r)} ${n(cy)}A${n(r)} ${n(r)} 0 1 ${sweep} ${n(cx - r)} ${n(cy)}Z`;
}

/** Solid disc. */
export const disc = (cx: number, cy: number, r: number) => circle(cx, cy, r, true);
/** Circular cut-out. */
export const discCut = (cx: number, cy: number, r: number) => circle(cx, cy, r, false);

/**
 * Solid arc band between two radii. Angles are degrees, clockwise on screen from
 * the +x axis (0° = east, 90° = south); the band runs clockwise from `from` to `to`.
 */
export function arc(cx: number, cy: number, outer: number, inner: number, from: number, to: number) {
  const at = (r: number, deg: number): Pt => {
    const t = (deg * Math.PI) / 180;
    return [cx + r * Math.cos(t), cy + r * Math.sin(t)];
  };
  const large = to - from > 180 ? 1 : 0;
  const [ox0, oy0] = at(outer, from);
  const [ox1, oy1] = at(outer, to);
  const [ix1, iy1] = at(inner, to);
  const [ix0, iy0] = at(inner, from);
  return `M${n(ox0)} ${n(oy0)}A${n(outer)} ${n(outer)} 0 ${large} 1 ${n(ox1)} ${n(oy1)}L${n(ix1)} ${n(iy1)}A${n(inner)} ${n(inner)} 0 ${large} 0 ${n(ix0)} ${n(iy0)}Z`;
}

/** A bar of constant `width` from one point to another (square ends), for limbs and shafts. */
export function bar(x0: number, y0: number, x1: number, y1: number, width: number) {
  const len = Math.hypot(x1 - x0, y1 - y0) || 1;
  const px = (-(y1 - y0) / len) * (width / 2);
  const py = ((x1 - x0) / len) * (width / 2);
  return poly([x0 + px, y0 + py], [x1 + px, y1 + py], [x1 - px, y1 - py], [x0 - px, y0 - py]);
}
