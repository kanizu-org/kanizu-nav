import * as THREE from 'three';
import { mergeGeometries } from 'three/examples/jsm/utils/BufferGeometryUtils.js';
import type { ConnectorPlan, FloorPlan, Rect, StationPlan } from '../data/plan.ts';
import type { Station } from '../domain/types.ts';
import { disposeObject, type ConnectorNode, type FloorNode, type SceneContent } from './content.ts';
import { PLAN, PLAN_ZONE, SCENE, UNIT_COLOR, ZONE_COLOR } from './palette.ts';

/**
 * Extrudes the declarative plan into clean architectural massing:
 * matte slabs, plan-legible wall caps, stepped stairs, solid white lift shafts.
 * Everything static on a floor is merged into one vertex-coloured mesh.
 */

const tmpColor = new THREE.Color();

class Bucket {
  private parts: THREE.BufferGeometry[] = [];

  add(geo: THREE.BufferGeometry, color: number) {
    const g = geo.index ? geo.toNonIndexed() : geo;
    if (g !== geo) geo.dispose();
    g.deleteAttribute('uv');
    tmpColor.setHex(color);
    const n = g.getAttribute('position').count;
    const colors = new Float32Array(n * 3);
    for (let i = 0; i < n; i++) {
      colors[i * 3] = tmpColor.r;
      colors[i * 3 + 1] = tmpColor.g;
      colors[i * 3 + 2] = tmpColor.b;
    }
    g.setAttribute('color', new THREE.BufferAttribute(colors, 3));
    this.parts.push(g);
  }

  /** Axis-aligned box given east / north / up ranges. */
  box(x0: number, n0: number, u0: number, x1: number, n1: number, u1: number, color: number) {
    const g = new THREE.BoxGeometry(Math.abs(x1 - x0), Math.abs(u1 - u0), Math.abs(n1 - n0));
    g.translate((x0 + x1) / 2, (u0 + u1) / 2, -(n0 + n1) / 2);
    this.add(g, color);
  }

  /**
   * A box stretched between two ENU points; `width` is horizontal across the run,
   * `side` shifts it sideways and `lift` raises it along its own up axis.
   */
  beam(a: [number, number, number], b: [number, number, number], width: number, height: number, color: number, side = 0, lift = 0) {
    const p0 = new THREE.Vector3(a[0], a[2], -a[1]);
    const p1 = new THREE.Vector3(b[0], b[2], -b[1]);
    const x = p1.clone().sub(p0);
    const len = x.length();
    if (len < 1e-4) return;
    x.normalize();
    const z = new THREE.Vector3().crossVectors(x, new THREE.Vector3(0, 1, 0));
    if (z.lengthSq() < 1e-6) z.set(0, 0, 1);
    z.normalize();
    const y = new THREE.Vector3().crossVectors(z, x).normalize();
    const g = new THREE.BoxGeometry(len, height, width);
    const m = new THREE.Matrix4().makeBasis(x, y, z);
    const mid = p0.add(p1).multiplyScalar(0.5).addScaledVector(z, side).addScaledVector(y, lift);
    m.setPosition(mid);
    g.applyMatrix4(m);
    this.add(g, color);
  }

  get empty() {
    return this.parts.length === 0;
  }

  build(): THREE.BufferGeometry {
    const merged = mergeGeometries(this.parts, false)!;
    this.parts.forEach((p) => p.dispose());
    this.parts = [];
    return merged;
  }
}

function rectShape([x0, y0, x1, y1]: Rect) {
  const s = new THREE.Shape();
  s.moveTo(x0, y0);
  s.lineTo(x1, y0);
  s.lineTo(x1, y1);
  s.lineTo(x0, y1);
  s.closePath();
  return s;
}

function rectPath([x0, y0, x1, y1]: Rect) {
  const p = new THREE.Path();
  p.moveTo(x0, y0);
  p.lineTo(x0, y1);
  p.lineTo(x1, y1);
  p.lineTo(x1, y0);
  p.closePath();
  return p;
}

function pointInPolygon(x: number, y: number, poly: [number, number][]) {
  let inside = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const [xi, yi] = poly[i];
    const [xj, yj] = poly[j];
    if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}

const inRect = (h: Rect, r: Rect) => h[0] >= r[0] && h[1] >= r[1] && h[2] <= r[2] && h[3] <= r[3];

function lambert(opts: THREE.MeshLambertMaterialParameters = {}) {
  return new THREE.MeshLambertMaterial({ vertexColors: true, ...opts });
}

interface BuiltFloor extends FloorNode {
  unitMeshes: Map<string, THREE.Mesh>;
  planUnitMeshes: Map<string, THREE.Mesh>;
}

function buildFloor(plan: FloorPlan, zM: number, connectors: ConnectorPlan[], withPlan: boolean): BuiltFloor {
  const root = new THREE.Group();
  root.name = `floor:${plan.levelId}`;
  // The sunlit massing the 3D view shows; the flat drawing for 2D is a sibling group.
  const group = new THREE.Group();
  group.name = 'mass';
  root.add(group);
  const bucket = new Bucket();
  const slabM = plan.slabM ?? 0.45;

  // ── slab bodies ──
  const isPlatformSlab = plan.zones.some((z) => z.zone === 'platform');
  let minX = Infinity;
  let minY = Infinity;
  let maxY = -Infinity;
  for (const outline of plan.outlines) {
    const shape = new THREE.Shape();
    outline.forEach(([x, y], i) => {
      if (x < minX) minX = x;
      if (y < minY) minY = y;
      if (y > maxY) maxY = y;
      return i === 0 ? shape.moveTo(x, y) : shape.lineTo(x, y);
    });
    shape.closePath();
    for (const h of plan.holes) {
      if (pointInPolygon((h[0] + h[2]) / 2, (h[1] + h[3]) / 2, outline)) shape.holes.push(rectPath(h));
    }
    const g = new THREE.ExtrudeGeometry(shape, { depth: slabM, bevelEnabled: false });
    g.rotateX(-Math.PI / 2);
    g.translate(0, -slabM, 0);
    bucket.add(g, isPlatformSlab ? SCENE.platformSide : SCENE.slabSide);
  }
  const labelAnchor: [number, number] = [Number.isFinite(minX) ? minX - 4 : -60, Number.isFinite(minY) ? minY + 4 : -24];

  // ── fare-zone tints, painted a hair above the slab ──
  for (const { rect, zone } of plan.zones) {
    const shape = rectShape(rect);
    for (const h of plan.holes) if (inRect(h, rect)) shape.holes.push(rectPath(h));
    const g = new THREE.ShapeGeometry(shape);
    g.rotateX(-Math.PI / 2);
    g.translate(0, 0.02, 0);
    bucket.add(g, ZONE_COLOR[zone]);
  }

  // ── tracks: charcoal ballast bed, sleepers, dark running rails, and a pale platform coping ──
  for (const t of plan.tracks) {
    const top = -1.08;
    bucket.box(t.x0, t.y - 2.0, top - 0.36, t.x1, t.y + 2.0, top, SCENE.ballast);
    for (let x = t.x0 + 0.8; x < t.x1; x += 1.45) bucket.box(x - 0.13, t.y - 1.22, top, x + 0.13, t.y + 1.22, top + 0.08, SCENE.sleeper);
    for (const dy of [-0.7, 0.7]) bucket.box(t.x0, t.y + dy - 0.075, top + 0.08, t.x1, t.y + dy + 0.075, top + 0.25, SCENE.steelRail);
    for (const outline of plan.outlines) {
      const ys = outline.map((p) => p[1]);
      const xs = outline.map((p) => p[0]);
      const minY2 = Math.min(...ys);
      const maxY2 = Math.max(...ys);
      const x0 = Math.min(...xs);
      const x1 = Math.max(...xs);
      if (t.y > maxY2 && t.y - maxY2 < 4) {
        bucket.box(x0, maxY2 - 0.56, 0.02, x1, maxY2, 0.06, SCENE.coping);
        bucket.box(x0, maxY2 - 0.16, 0.06, x1, maxY2, 0.085, new THREE.Color(t.color).getHex());
      }
      if (t.y < minY2 && minY2 - t.y < 4) {
        bucket.box(x0, minY2, 0.02, x1, minY2 + 0.56, 0.06, SCENE.coping);
        bucket.box(x0, minY2, 0.06, x1, minY2 + 0.16, 0.085, new THREE.Color(t.color).getHex());
      }
    }
  }

  // ── tactile paving ──
  for (const [x0, y0, x1, y1] of plan.tactile) {
    const w = 0.22;
    bucket.box(Math.min(x0, x1) - w, Math.min(y0, y1) - w, 0.02, Math.max(x0, x1) + w, Math.max(y0, y1) + w, 0.055, SCENE.tactile);
  }

  // ── wheelchair boarding marks, painted between the tactile strip and the platform edge ──
  for (const [x, y] of plan.boarding ?? []) bucket.box(x - 0.8, y - 0.2, 0.02, x + 0.8, y + 0.2, 0.06, SCENE.boarding);

  // ── moving walkways: a dark belt between two low balustrades ──
  for (const w of plan.walkways ?? []) {
    const a: [number, number, number] = [w.from[0], w.from[1], 0.07];
    const b: [number, number, number] = [w.to[0], w.to[1], 0.07];
    bucket.beam(a, b, w.widthM, 0.1, SCENE.walkwayBelt);
    for (const side of [-1, 1]) {
      bucket.beam(a, b, 0.12, 0.9, SCENE.walkwaySide, (side * (w.widthM + 0.12)) / 2, 0.4);
      bucket.beam(a, b, 0.16, 0.1, SCENE.handrail, (side * (w.widthM + 0.12)) / 2, 0.9);
    }
  }

  // ── walls with warm-ivory body (#FBF7EF), top cap (#ECE8DF), and hairline (#868B8F) ──
  const wallLines: number[] = [];
  const wall = (x0: number, y0: number, x1: number, y1: number, h: number, t: number, body: number, cap: number) => {
    const a: [number, number, number] = [x0, y0, h / 2];
    const b: [number, number, number] = [x1, y1, h / 2];
    bucket.beam(a, b, t, h, body);
    bucket.beam([x0, y0, h + 0.03], [x1, y1, h + 0.03], t + 0.02, 0.06, cap);
    // crisp top hairline, as on an architectural maquette
    wallLines.push(x0, h + 0.065, -y0, x1, h + 0.065, -y1);
  };
  for (const [x0, y0, x1, y1] of plan.walls) wall(x0, y0, x1, y1, 2.7, 0.34, SCENE.wall, SCENE.wallCap);
  if (plan.perimeterWalls) {
    for (const outline of plan.outlines) {
      outline.forEach(([x0, y0], i) => {
        const [x1, y1] = outline[(i + 1) % outline.length];
        wall(x0, y0, x1, y1, 2.7, 0.34, SCENE.wall, SCENE.wallCap);
      });
    }
  }
  for (const [x0, y0, x1, y1] of plan.rails) wall(x0, y0, x1, y1, 1.05, 0.1, SCENE.rail, SCENE.wallCap);

  // ── ticket gates: cabinet (#DCE1E5) + IC reader (#2E8FD6) + transit green accent (#1B9E4B) ──
  for (const g of plan.gates) {
    const n = Math.max(2, Math.floor(g.lengthM / 1.15) + 1);
    for (let i = 0; i < n; i++) {
      const o = -g.lengthM / 2 + 0.4 + (i * (g.lengthM - 0.8)) / (n - 1);
      const accent = g.icOnly ? SCENE.gateReader : SCENE.gateGreen;
      if (g.axis === 'x') {
        bucket.box(g.x + o - 0.16, g.y - 0.9, 0.02, g.x + o + 0.16, g.y + 0.9, 0.96, SCENE.gateBody);
        bucket.box(g.x + o - 0.17, g.y - 0.92, 0.96, g.x + o + 0.17, g.y + 0.92, 1.04, accent);
        bucket.box(g.x + o - 0.14, g.y + 0.35, 1.04, g.x + o + 0.14, g.y + 0.78, 1.08, SCENE.gateReader);
        bucket.box(g.x + o - 0.14, g.y - 0.78, 1.04, g.x + o + 0.14, g.y - 0.35, 1.08, SCENE.gateReader);
      } else {
        bucket.box(g.x - 0.9, g.y + o - 0.16, 0.02, g.x + 0.9, g.y + o + 0.16, 0.96, SCENE.gateBody);
        bucket.box(g.x - 0.92, g.y + o - 0.17, 0.96, g.x + 0.92, g.y + o + 0.17, 1.04, accent);
        bucket.box(g.x + 0.35, g.y + o - 0.14, 1.04, g.x + 0.78, g.y + o + 0.14, 1.08, SCENE.gateReader);
        bucket.box(g.x - 0.78, g.y + o - 0.14, 1.04, g.x - 0.35, g.y + o + 0.14, 1.08, SCENE.gateReader);
      }
    }
  }

  const fadeMaterials: THREE.Material[] = [];
  const staticMat = lambert();
  fadeMaterials.push(staticMat);
  const staticMesh = new THREE.Mesh(bucket.build(), staticMat);
  staticMesh.castShadow = true;
  staticMesh.receiveShadow = true;
  group.add(staticMesh);

  if (wallLines.length) {
    const wlGeo = new THREE.BufferGeometry();
    wlGeo.setAttribute('position', new THREE.Float32BufferAttribute(wallLines, 3));
    const wlMat = new THREE.LineBasicMaterial({ color: SCENE.wallLine, transparent: true, opacity: 0.48 });
    wlMat.userData.baseOpacity = 0.48;
    const wl = new THREE.LineSegments(wlGeo, wlMat);
    wl.userData.noShadow = true;
    group.add(wl);
    fadeMaterials.push(wlMat);
  }

  // ── tenant blocks: one mesh each so a tap resolves straight to its UUID ──
  const pickables: THREE.Object3D[] = [];
  const unitMeshes = new Map<string, THREE.Mesh>();
  const edgeParts: THREE.BufferGeometry[] = [];
  for (const u of plan.units) {
    const inset = 0.14;
    const [x0, y0, x1, y1] = [u.rect[0] + inset, u.rect[1] + inset, u.rect[2] - inset, u.rect[3] - inset];
    const g = new THREE.BoxGeometry(x1 - x0, u.heightM, y1 - y0);
    g.translate((x0 + x1) / 2, u.heightM / 2 + 0.02, -(y0 + y1) / 2);
    const mat = new THREE.MeshLambertMaterial({ color: UNIT_COLOR[u.tone] });
    const mesh = new THREE.Mesh(g, mat);
    mesh.castShadow = true;
    mesh.receiveShadow = true;
    mesh.userData = { unitId: u.unitId, poiId: u.poiId, baseColor: UNIT_COLOR[u.tone] };
    group.add(mesh);
    fadeMaterials.push(mat);
    pickables.push(mesh);
    unitMeshes.set(u.unitId, mesh);
    edgeParts.push(new THREE.EdgesGeometry(g));
  }
  if (edgeParts.length) {
    const edgeMat = new THREE.LineBasicMaterial({ color: SCENE.unitEdge, transparent: true, opacity: 0.46 });
    edgeMat.userData.baseOpacity = 0.46;
    const edges = new THREE.LineSegments(mergeGeometries(edgeParts, false)!, edgeMat);
    edges.userData.noShadow = true;
    edgeParts.forEach((e) => e.dispose());
    group.add(edges);
    fadeMaterials.push(edgeMat);
  }

  // The slab itself is pickable too, so a tap on bare floor still resolves a level.
  staticMesh.userData = { levelId: plan.levelId, floor: true };
  pickables.push(staticMesh);

  // What this level hides from above: its slab, less the openings, plus the ballast beds beside it.
  const covers = (x: number, y: number) =>
    (plan.outlines.some((o) => pointInPolygon(x, y, o)) && !plan.holes.some((h) => x > h[0] && x < h[2] && y > h[1] && y < h[3])) ||
    plan.tracks.some((t) => x > t.x0 && x < t.x1 && Math.abs(y - t.y) < 2);

  const flat = withPlan ? buildPlan(plan, zM, connectors) : null;
  if (flat) {
    root.add(flat.group);
    fadeMaterials.push(...flat.materials);
  }

  return {
    levelId: plan.levelId,
    zM,
    group: root,
    mass: group,
    plan: flat?.group,
    planPickables: flat?.pickables,
    local: true,
    fadeMaterials,
    pickables,
    unitMeshes,
    planUnitMeshes: flat?.unitMeshes ?? new Map(),
    labelAnchor,
    covers,
  };
}

/**
 * The same floor as a flat drawing, in the map style of the design system: white free
 * concourse, pale-blue paid area, turquoise-grey facilities, thin grey-teal outlines.
 * It is unlit, so every fill lands on screen at exactly its token value.
 */
function buildPlan(plan: FloorPlan, zM: number, connectors: ConnectorPlan[]) {
  const group = new THREE.Group();
  group.name = 'plan';
  group.visible = false;
  const bucket = new Bucket();
  const hair: number[] = [];

  const fill = (shape: THREE.Shape, y: number, color: number) => {
    const g = new THREE.ShapeGeometry(shape);
    g.rotateX(-Math.PI / 2);
    g.translate(0, y, 0);
    bucket.add(g, color);
  };
  /** A drawn line: a thin quad for weight when zoomed in, plus a hairline that never vanishes when zoomed out. */
  const stroke = (x0: number, y0: number, x1: number, y1: number, w: number, color: number, y = 0.1, hairline = true) => {
    const len = Math.hypot(x1 - x0, y1 - y0);
    if (len < 1e-4) return;
    const ex = ((x1 - x0) / len) * (w / 2);
    const ey = ((y1 - y0) / len) * (w / 2);
    bucket.beam([x0 - ex, y0 - ey, y], [x1 + ex, y1 + ey, y], w, 0.004, color);
    if (hairline) hair.push(x0, y + 0.01, -y0, x1, y + 0.01, -y1);
  };
  const box = (r: Rect, w: number, color: number, y = 0.1, hairline = true) => {
    stroke(r[0], r[1], r[2], r[1], w, color, y, hairline);
    stroke(r[2], r[1], r[2], r[3], w, color, y, hairline);
    stroke(r[2], r[3], r[0], r[3], w, color, y, hairline);
    stroke(r[0], r[3], r[0], r[1], w, color, y, hairline);
  };

  // ── track beds beside the slab: a quiet band carrying two rails ──
  for (const t of plan.tracks) {
    fill(rectShape([t.x0, t.y - 2, t.x1, t.y + 2]), 0, PLAN.trackbed);
    for (const dy of [-0.72, 0.72]) stroke(t.x0, t.y + dy, t.x1, t.y + dy, 0.2, PLAN.railway, 0.02, false);
    for (let x = t.x0 + 1; x < t.x1; x += 2.4) stroke(x, t.y - 1.15, x, t.y + 1.15, 0.16, PLAN.railway, 0.02, false);
  }

  // ── slab: free concourse white, then the fare zones ──
  for (const outline of plan.outlines) {
    const shape = new THREE.Shape();
    outline.forEach(([x, y], i) => (i === 0 ? shape.moveTo(x, y) : shape.lineTo(x, y)));
    shape.closePath();
    for (const h of plan.holes) {
      if (pointInPolygon((h[0] + h[2]) / 2, (h[1] + h[3]) / 2, outline)) shape.holes.push(rectPath(h));
    }
    fill(shape, 0.02, PLAN.free);
    outline.forEach(([x0, y0], i) => {
      const [x1, y1] = outline[(i + 1) % outline.length];
      stroke(x0, y0, x1, y1, 0.24, PLAN.border);
    });
  }
  for (const { rect, zone } of plan.zones) {
    if (zone === 'free') continue;
    const shape = rectShape(rect);
    for (const h of plan.holes) if (inRect(h, rect)) shape.holes.push(rectPath(h));
    fill(shape, 0.04, PLAN_ZONE[zone]);
  }
  for (const h of plan.holes) box(h, 0.14, PLAN.borderSoft, 0.1);

  // ── platform edges carry their line colour ──
  for (const t of plan.tracks) {
    const lineColor = new THREE.Color(t.color).getHex();
    for (const outline of plan.outlines) {
      const ys = outline.map((p) => p[1]);
      const xs = outline.map((p) => p[0]);
      const lo = Math.min(...ys);
      const hi = Math.max(...ys);
      const x0 = Math.max(Math.min(...xs), t.x0);
      const x1 = Math.min(Math.max(...xs), t.x1);
      if (t.y > hi && t.y - hi < 4) stroke(x0, hi - 0.3, x1, hi - 0.3, 0.6, lineColor, 0.12, false);
      if (t.y < lo && lo - t.y < 4) stroke(x0, lo + 0.3, x1, lo + 0.3, 0.6, lineColor, 0.12, false);
    }
  }

  // ── moving walkways ──
  for (const w of plan.walkways ?? []) {
    bucket.beam([w.from[0], w.from[1], 0.06], [w.to[0], w.to[1], 0.06], w.widthM, 0.004, PLAN.walkway);
    const len = Math.hypot(w.to[0] - w.from[0], w.to[1] - w.from[1]);
    const nx = (-(w.to[1] - w.from[1]) / len) * (w.widthM / 2);
    const ny = ((w.to[0] - w.from[0]) / len) * (w.widthM / 2);
    for (const s of [-1, 1]) stroke(w.from[0] + nx * s, w.from[1] + ny * s, w.to[0] + nx * s, w.to[1] + ny * s, 0.12, PLAN.borderSoft);
  }

  // ── stairs, escalators and lifts that touch this floor, drawn as their footprints ──
  for (const c of connectors) {
    if (c.kind === 'elevator') {
      if (!c.stopsZ.some((z) => Math.abs(z - zM) < 0.6)) continue;
      fill(rectShape(c.rect), 0.07, PLAN.free);
      box(c.rect, 0.16, PLAN.border);
      continue;
    }
    if (!c.levels.includes(plan.levelId)) continue;
    for (const l of c.landings) {
      fill(rectShape(l.rect), 0.06, PLAN.free);
      box(l.rect, 0.12, PLAN.borderSoft);
    }
    for (const f of c.flights) {
      const dx = f.to[0] - f.from[0];
      const dy = f.to[1] - f.from[1];
      const len = Math.hypot(dx, dy);
      if (len < 0.2) continue;
      const ux = dx / len;
      const uy = dy / len;
      const nx = -uy * (c.widthM / 2);
      const ny = ux * (c.widthM / 2);
      bucket.beam([f.from[0], f.from[1], 0.07], [f.to[0], f.to[1], 0.07], c.widthM, 0.004, c.kind === 'stairs' ? PLAN.free : PLAN.escalator);
      const pitch = c.kind === 'stairs' ? 0.62 : 0.4;
      for (let d = pitch; d < len - 0.1; d += pitch) {
        const px = f.from[0] + ux * d;
        const py = f.from[1] + uy * d;
        stroke(px - nx, py - ny, px + nx, py + ny, 0.07, PLAN.borderSoft, 0.09, false);
      }
      for (const s of [-1, 1]) stroke(f.from[0] + nx * s, f.from[1] + ny * s, f.to[0] + nx * s, f.to[1] + ny * s, 0.14, PLAN.border);
      stroke(f.from[0] - nx, f.from[1] - ny, f.from[0] + nx, f.from[1] + ny, 0.14, PLAN.border);
      stroke(f.to[0] - nx, f.to[1] - ny, f.to[0] + nx, f.to[1] + ny, 0.14, PLAN.border);
    }
  }

  // ── walls, rails and gate cabinets ──
  for (const [x0, y0, x1, y1] of plan.walls) stroke(x0, y0, x1, y1, 0.22, PLAN.border);
  for (const [x0, y0, x1, y1] of plan.rails) stroke(x0, y0, x1, y1, 0.1, PLAN.borderSoft, 0.1, false);
  for (const g of plan.gates) {
    const n = Math.max(2, Math.floor(g.lengthM / 1.15) + 1);
    for (let i = 0; i < n; i++) {
      const o = -g.lengthM / 2 + 0.4 + (i * (g.lengthM - 0.8)) / (n - 1);
      if (g.axis === 'x') stroke(g.x + o, g.y - 0.8, g.x + o, g.y + 0.8, 0.34, PLAN.gate, 0.1, false);
      else stroke(g.x - 0.8, g.y + o, g.x + 0.8, g.y + o, 0.34, PLAN.gate, 0.1, false);
    }
  }

  // ── facilities: one mesh each, so a tap resolves to its id and a selection can tint it ──
  const pickables: THREE.Object3D[] = [];
  const unitMeshes = new Map<string, THREE.Mesh>();
  const materials: THREE.Material[] = [];
  for (const u of plan.units) {
    const g = new THREE.ShapeGeometry(rectShape(u.rect));
    g.rotateX(-Math.PI / 2);
    g.translate(0, 0.08, 0);
    const mat = new THREE.MeshBasicMaterial({ color: PLAN.facilities });
    const mesh = new THREE.Mesh(g, mat);
    mesh.userData = { unitId: u.unitId, poiId: u.poiId, baseColor: PLAN.facilities };
    group.add(mesh);
    materials.push(mat);
    pickables.push(mesh);
    unitMeshes.set(u.unitId, mesh);
    box(u.rect, 0.16, PLAN.border, 0.11);
  }

  const baseMat = new THREE.MeshBasicMaterial({ vertexColors: true });
  const base = new THREE.Mesh(bucket.build(), baseMat);
  base.userData = { levelId: plan.levelId, floor: true };
  group.add(base);
  materials.push(baseMat);
  pickables.push(base);

  if (hair.length) {
    const geo = new THREE.BufferGeometry();
    geo.setAttribute('position', new THREE.Float32BufferAttribute(hair, 3));
    const mat = new THREE.LineBasicMaterial({ color: PLAN.border, transparent: true, opacity: 0.55 });
    mat.userData.baseOpacity = 0.55;
    group.add(new THREE.LineSegments(geo, mat));
    materials.push(mat);
  }
  return { group, materials, pickables, unitMeshes };
}

function buildConnector(c: ConnectorPlan): ConnectorNode {
  const group = new THREE.Group();
  group.name = `connector:${c.id}`;
  const bucket = new Bucket();
  const mat = lambert();
  const node: ConnectorNode = {
    id: c.id,
    kind: c.kind,
    group,
    fadeMaterials: [mat],
    loLevelId: c.levels[0],
    hiLevelId: c.levels[1],
  };

  if (c.kind === 'elevator') {
    const [x0, y0, x1, y1] = c.rect;
    const top = c.z1 + 2.9;
    // Solid matte-white enclosure (#F7F7F4) with reveal (#6A727A) & door (#C6CED4).
    bucket.box(x0, y0, c.z0 - 0.3, x1, y1, top, SCENE.shaft);
    bucket.box(x0 - 0.06, y0 - 0.06, top, x1 + 0.06, y1 + 0.06, top + 0.16, SCENE.shaftCapBase);
    for (const z of c.stopsZ) {
      const w = 0.65;
      const cx = (x0 + x1) / 2;
      const cy = (y0 + y1) / 2;
      if (c.door === 's') {
        bucket.box(cx - w - 0.08, y0 - 0.04, z + 0.02, cx + w + 0.08, y0, z + 2.22, SCENE.shaftReveal);
        bucket.box(cx - w, y0 - 0.07, z + 0.04, cx + w, y0 - 0.02, z + 2.15, SCENE.shaftDoor);
      } else if (c.door === 'n') {
        bucket.box(cx - w - 0.08, y1, z + 0.02, cx + w + 0.08, y1 + 0.04, z + 2.22, SCENE.shaftReveal);
        bucket.box(cx - w, y1 + 0.02, z + 0.04, cx + w, y1 + 0.07, z + 2.15, SCENE.shaftDoor);
      } else if (c.door === 'e') {
        bucket.box(x1, cy - w - 0.08, z + 0.02, x1 + 0.04, cy + w + 0.08, z + 2.22, SCENE.shaftReveal);
        bucket.box(x1 + 0.02, cy - w, z + 0.04, x1 + 0.07, cy + w, z + 2.15, SCENE.shaftDoor);
      } else {
        bucket.box(x0 - 0.04, cy - w - 0.08, z + 0.02, x0, cy + w + 0.08, z + 2.22, SCENE.shaftReveal);
        bucket.box(x0 - 0.07, cy - w, z + 0.04, x0 - 0.02, cy + w, z + 2.15, SCENE.shaftDoor);
      }
    }
    const capGeo = new THREE.BoxGeometry(x1 - x0 + 0.14, 0.2, y1 - y0 + 0.14);
    capGeo.translate((x0 + x1) / 2, top + 0.26, -(y0 + y1) / 2);
    const capMat = new THREE.MeshLambertMaterial({ color: SCENE.shaftCap });
    const cap = new THREE.Mesh(capGeo, capMat);
    cap.castShadow = true;
    group.add(cap);
    node.fadeMaterials.push(capMat);
    node.statusMaterial = capMat;
  } else {
    for (const f of c.flights) {
      const rise = f.to[2] - f.from[2];
      if (c.kind === 'stairs') {
        const steps = Math.max(4, Math.round(Math.abs(rise) / 0.36));
        for (let i = 0; i < steps; i++) {
          const t0 = i / steps;
          const t1 = (i + 1) / steps;
          const top = f.from[2] + rise * t1;
          const a: [number, number, number] = [f.from[0] + (f.to[0] - f.from[0]) * t0, f.from[1] + (f.to[1] - f.from[1]) * t0, top - 0.2];
          const b: [number, number, number] = [f.from[0] + (f.to[0] - f.from[0]) * t1, f.from[1] + (f.to[1] - f.from[1]) * t1, top - 0.2];
          bucket.beam(a, b, c.widthM, 0.4, SCENE.stair);
        }
        for (const side of [-1, 1]) bucket.beam(f.from, f.to, 0.1, 1.0, SCENE.stairSide, (side * c.widthM) / 2, 0.55);
      } else {
        // escalator: #5C646E steps, #EAECEA body, #2C3135 dark handrail
        bucket.beam(f.from, f.to, c.widthM - 0.28, 0.5, SCENE.escalatorTread, 0, -0.2);
        for (const side of [-1, 1]) {
          bucket.beam(f.from, f.to, 0.12, 0.92, SCENE.escalatorSide, (side * (c.widthM - 0.16)) / 2, 0.36);
          bucket.beam(f.from, f.to, 0.14, 0.12, SCENE.handrail, (side * (c.widthM - 0.16)) / 2, 0.88);
        }
      }
    }
    for (const l of c.landings) bucket.box(l.rect[0], l.rect[1], l.z - 0.3, l.rect[2], l.rect[3], l.z, SCENE.stair);
  }

  const mesh = new THREE.Mesh(bucket.build(), mat);
  mesh.castShadow = true;
  mesh.receiveShadow = true;
  group.add(mesh);
  return node;
}

export function buildSyntheticScene(station: Station, plan: StationPlan, opts: { planLayer?: boolean } = {}): SceneContent {
  const withPlan = opts.planLayer ?? true;
  const root = new THREE.Group();
  root.name = 'station';
  const circulation = new THREE.Group();
  circulation.name = 'circulation';
  root.add(circulation);

  const unitMeshes = new Map<string, THREE.Mesh>();
  const planUnitMeshes = new Map<string, THREE.Mesh>();
  const floors: FloorNode[] = plan.floors.map((fp) => {
    const zM = station.floors.find((f) => f.levelId === fp.levelId)!.zM;
    const built = buildFloor(fp, zM, plan.connectors, withPlan);
    built.unitMeshes.forEach((m, id) => unitMeshes.set(id, m));
    built.planUnitMeshes.forEach((m, id) => planUnitMeshes.set(id, m));
    root.add(built.group);
    return built;
  });

  const connectors = plan.connectors.map((c) => {
    const node = buildConnector(c);
    circulation.add(node.group);
    return node;
  });

  let selected: THREE.Mesh | null = null;
  let selectedPlan: THREE.Mesh | null = null;
  return {
    root,
    circulation,
    floors,
    connectors,
    bounds: plan.bounds,
    setSelectedUnit(unitId) {
      if (selected) (selected.material as THREE.MeshLambertMaterial).color.setHex(selected.userData.baseColor);
      selected = unitId ? (unitMeshes.get(unitId) ?? null) : null;
      if (selected) (selected.material as THREE.MeshLambertMaterial).color.setHex(SCENE.selected);
      if (selectedPlan) (selectedPlan.material as THREE.MeshBasicMaterial).color.setHex(selectedPlan.userData.baseColor);
      selectedPlan = unitId ? (planUnitMeshes.get(unitId) ?? null) : null;
      if (selectedPlan) (selectedPlan.material as THREE.MeshBasicMaterial).color.setHex(PLAN.selected);
    },
    dispose() {
      disposeObject(root);
    },
  };
}
