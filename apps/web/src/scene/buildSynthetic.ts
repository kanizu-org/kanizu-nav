import * as THREE from 'three';
import { mergeGeometries } from 'three/examples/jsm/utils/BufferGeometryUtils.js';
import type { ConnectorPlan, ElevatorPlan, FloorPlan, Rect, StationPlan } from '../data/plan.ts';
import type { LevelId, Station } from '../domain/types.ts';
import { disposeObject, type ConnectorNode, type FloorNode, type SceneContent } from './content.ts';
import { SCENE, UNIT_COLOR, ZONE_COLOR } from './palette.ts';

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

function buildFloor(plan: FloorPlan, zM: number): FloorNode & { unitMeshes: Map<string, THREE.Mesh> } {
  const group = new THREE.Group();
  group.name = `floor:${plan.levelId}`;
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

  return { levelId: plan.levelId, zM, group, local: true, fadeMaterials, pickables, unitMeshes, labelAnchor, covers };
}

function addElevatorDoor(bucket: Bucket, rect: Rect, door: ElevatorPlan['door'], z: number) {
  const [x0, y0, x1, y1] = rect;
  const w = 0.65;
  const cx = (x0 + x1) / 2;
  const cy = (y0 + y1) / 2;
  if (door === 's') {
    bucket.box(cx - w - 0.08, y0 - 0.04, z + 0.02, cx + w + 0.08, y0, z + 2.22, SCENE.shaftReveal);
    bucket.box(cx - w, y0 - 0.07, z + 0.04, cx + w, y0 - 0.02, z + 2.15, SCENE.shaftDoor);
  } else if (door === 'n') {
    bucket.box(cx - w - 0.08, y1, z + 0.02, cx + w + 0.08, y1 + 0.04, z + 2.22, SCENE.shaftReveal);
    bucket.box(cx - w, y1 + 0.02, z + 0.04, cx + w, y1 + 0.07, z + 2.15, SCENE.shaftDoor);
  } else if (door === 'e') {
    bucket.box(x1, cy - w - 0.08, z + 0.02, x1 + 0.04, cy + w + 0.08, z + 2.22, SCENE.shaftReveal);
    bucket.box(x1 + 0.02, cy - w, z + 0.04, x1 + 0.07, cy + w, z + 2.15, SCENE.shaftDoor);
  } else {
    bucket.box(x0 - 0.04, cy - w - 0.08, z + 0.02, x0, cy + w + 0.08, z + 2.22, SCENE.shaftReveal);
    bucket.box(x0 - 0.07, cy - w, z + 0.04, x0 - 0.02, cy + w, z + 2.15, SCENE.shaftDoor);
  }
}

/**
 * Split every elevator into per-stop base/door modules (lo = hi = stop_k) and adjacent-stop
 * shaft segments (lo = stop_k, hi = stop_{k+1}) so 3D floor cutaways slice multi-stop shafts
 * cleanly at intermediate floors while keeping each stop's door and highest-visible status cap.
 */
function buildElevator(c: ElevatorPlan, station: Station): ConnectorNode[] {
  const [x0, y0, x1, y1] = c.rect;
  const resolveLevelId = (z: number, idx: number, total: number): LevelId => {
    if (c.stopLevelIds?.[idx]) return c.stopLevelIds[idx];
    const match = station.floors.find((f) => Math.abs(f.zM - z) < 0.05);
    if (match) return match.levelId;
    return idx === 0 ? c.levels[0] : idx === total - 1 ? c.levels[1] : c.levels[0];
  };
  const rawStops = c.stopsZ.length
    ? c.stopsZ.map((z, idx) => ({ z, levelId: resolveLevelId(z, idx, c.stopsZ.length) }))
    : [
        { z: c.z0, levelId: c.levels[0] },
        { z: c.z1, levelId: c.levels[1] },
      ];
  const stops = rawStops.sort((a, b) => a.z - b.z);
  const nodes: ConnectorNode[] = [];

  for (let i = 0; i < stops.length; i++) {
    const stop = stops[i];
    const next = stops[i + 1];
    const zBot = i === 0 ? stop.z - 0.3 : stop.z;
    const stopTop = next ? Math.min(stop.z + 2.9, next.z) : stop.z + 2.9;

    // 1. Per-stop cab/door enclosure (lo = hi = stop.levelId)
    const group = new THREE.Group();
    group.name = `connector:${c.id}:stop:${i}`;
    const bucket = new Bucket();
    bucket.box(x0, y0, zBot, x1, y1, stopTop, SCENE.shaft);
    addElevatorDoor(bucket, c.rect, c.door, stop.z);
    const mat = lambert();
    const mesh = new THREE.Mesh(bucket.build(), mat);
    mesh.castShadow = true;
    mesh.receiveShadow = true;
    group.add(mesh);

    // Top rim + teal/blocked-red status cap; engine toggles visibility to the highest visible stop.
    const capGroup = new THREE.Group();
    capGroup.name = `cap:${c.id}:${i}`;
    capGroup.userData.elevatorCap = true;
    const baseGeo = new THREE.BoxGeometry(x1 - x0 + 0.12, 0.16, y1 - y0 + 0.12);
    baseGeo.translate((x0 + x1) / 2, stopTop + 0.08, -(y0 + y1) / 2);
    const baseMat = new THREE.MeshLambertMaterial({ color: SCENE.shaftCapBase });
    const baseMesh = new THREE.Mesh(baseGeo, baseMat);
    baseMesh.castShadow = true;
    baseMesh.receiveShadow = true;
    capGroup.add(baseMesh);

    const capGeo = new THREE.BoxGeometry(x1 - x0 + 0.14, 0.2, y1 - y0 + 0.14);
    capGeo.translate((x0 + x1) / 2, stopTop + 0.26, -(y0 + y1) / 2);
    const capMat = new THREE.MeshLambertMaterial({ color: SCENE.shaftCap });
    const capMesh = new THREE.Mesh(capGeo, capMat);
    capMesh.castShadow = true;
    capMesh.userData.elevatorStatusCap = true;
    capGroup.add(capMesh);

    capGroup.visible = i === stops.length - 1;
    group.add(capGroup);

    nodes.push({
      id: c.id,
      kind: 'elevator',
      part: 'stop',
      group,
      fadeMaterials: [mat, baseMat, capMat],
      loLevelId: stop.levelId,
      hiLevelId: stop.levelId,
      capGroup,
      statusMaterial: capMat,
    });

    // 2. Adjacent-stop shaft segment bridging stop_i -> stop_{i+1}
    if (next && next.z - stopTop > 1e-4) {
      const segGroup = new THREE.Group();
      segGroup.name = `connector:${c.id}:shaft:${i}-${i + 1}`;
      const segBucket = new Bucket();
      segBucket.box(x0, y0, stopTop, x1, y1, next.z, SCENE.shaft);
      const segMat = lambert();
      const segMesh = new THREE.Mesh(segBucket.build(), segMat);
      segMesh.castShadow = true;
      segMesh.receiveShadow = true;
      segGroup.add(segMesh);
      nodes.push({
        id: c.id,
        kind: 'elevator',
        part: 'shaft',
        group: segGroup,
        fadeMaterials: [segMat],
        loLevelId: stop.levelId,
        hiLevelId: next.levelId,
      });
    }
  }

  return nodes;
}

function buildConnector(c: ConnectorPlan, station: Station): ConnectorNode[] {
  if (c.kind === 'elevator') return buildElevator(c, station);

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

  const mesh = new THREE.Mesh(bucket.build(), mat);
  mesh.castShadow = true;
  mesh.receiveShadow = true;
  group.add(mesh);
  return [node];
}

export function buildSyntheticScene(station: Station, plan: StationPlan): SceneContent {
  const root = new THREE.Group();
  root.name = 'station';
  const circulation = new THREE.Group();
  circulation.name = 'circulation';
  root.add(circulation);

  const unitMeshes = new Map<string, THREE.Mesh>();
  const floors: FloorNode[] = plan.floors.map((fp) => {
    const zM = station.floors.find((f) => f.levelId === fp.levelId)!.zM;
    const built = buildFloor(fp, zM);
    built.unitMeshes.forEach((m, id) => unitMeshes.set(id, m));
    root.add(built.group);
    return built;
  });

  const connectors = plan.connectors.flatMap((c) => {
    const nodes = buildConnector(c, station);
    nodes.forEach((node) => circulation.add(node.group));
    return nodes;
  });

  let selected: THREE.Mesh | null = null;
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
    },
    dispose() {
      disposeObject(root);
    },
  };
}
