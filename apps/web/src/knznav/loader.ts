/**
 * Drop-in `.knznav` reader — the TypeScript stand-in for `KnzNavOfflineProvider`.
 *
 * Opens the ZIP in memory (nothing is uploaded anywhere), validates `manifest.json`
 * and `network_graph` against the v1.0 / v1.1 Zod schemas, converts the WGS84 graph +
 * POI index into the package's local ENU frame, and hands each per-floor GLB to Three.js.
 */
import * as THREE from 'three';
import { unzip, strFromU8, type AsyncUnzipOptions, type Unzipped } from 'fflate';
import { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js';
import { MeshoptDecoder } from 'three/examples/jsm/libs/meshopt_decoder.module.js';
import { makeEnuProjector } from '../lib/geo.ts';
import type { CategoryId, ConnectorKind, Floor, L10n, NavEdge, NavNode, NodeKind, Poi, RestroomAmenities, Station } from '../domain/types.ts';
import { disposeObject, type ConnectorNode, type FloorNode, type SceneContent } from '../scene/content.ts';
import { SCENE } from '../scene/palette.ts';
import { formatValidationError, graphV1Schema, manifestV1Schema, type ManifestV1 } from './schema.ts';

export interface LoadedPackage {
  station: Station;
  content: SceneContent;
  warnings: string[];
}

type Json = Record<string, unknown>;

const CATEGORY_MAP: Record<string, CategoryId> = {
  // Restrooms & family rooms
  restroom: 'restroom',
  'restroom.male': 'restroom',
  'restroom.female': 'restroom',
  'restroom.wheelchair': 'restroom',
  'restroom.unisex': 'restroom',
  mothersroom: 'restroom',
  toilet: 'restroom',
  wc: 'restroom',
  // Lockers
  coinlocker: 'locker',
  coin_locker: 'locker',
  locker: 'locker',
  // Ticketing, info & services
  ticketing: 'info',
  ticket: 'info',
  information: 'info',
  info: 'info',
  atm: 'info',
  firstaid: 'info',
  aed: 'info',
  // Fare gates
  faregate: 'gate',
  ticket_gate: 'gate',
  gate: 'gate',
  // Elevators
  elevator: 'elevator',
  mv: 'elevator',
  // Platforms & transit stops
  bus: 'platform',
  platform: 'platform',
  home: 'platform',
  // Food & beverage
  food: 'food',
  restaurant: 'food',
  cafe: 'food',
  foodservice: 'food',
  rest: 'food',
  // Shops & retail rooms
  shop: 'shop',
  store: 'shop',
  retail: 'shop',
  shopping: 'shop',
  convenience: 'shop',
  room: 'shop',
  // Exits & entrances
  exit: 'exit',
  entrance: 'exit',
};

export interface MappedPoiCategory {
  category: CategoryId;
  rawCat: string;
  restroom?: RestroomAmenities;
  accessibleHint?: boolean;
}

export function mapPoiCategory(rawCategory: unknown, rawIconId?: unknown): MappedPoiCategory {
  const catStr = str(rawCategory)?.toLowerCase();
  const iconStr = str(rawIconId)?.toLowerCase();
  const effective = !catStr || catStr === 'unspecified' ? (iconStr ?? catStr ?? 'info') : catStr;
  const category: CategoryId =
    CATEGORY_MAP[effective] ??
    (effective.startsWith('restroom.')
      ? 'restroom'
      : iconStr
        ? (CATEGORY_MAP[iconStr] ?? (iconStr.startsWith('restroom.') ? 'restroom' : undefined))
        : undefined) ??
    'info';

  let restroom: RestroomAmenities | undefined;
  let accessibleHint: boolean | undefined;
  if (category === 'restroom') {
    const tag = effective.startsWith('restroom.') || effective === 'mothersroom' ? effective : (iconStr ?? effective);
    const isMale = tag === 'restroom.male' || tag.includes('.male.');
    const isFemale = tag === 'restroom.female' || tag.includes('.female.');
    const isUnisex = tag === 'restroom.unisex' || tag.includes('.unisex.');
    const isWheelchair = tag === 'restroom.wheelchair' || tag.endsWith('.wheelchair');
    const isMothers = tag === 'mothersroom';
    if (isMale || isFemale || isUnisex || isWheelchair || isMothers) {
      restroom = {
        men: isMale || isUnisex,
        women: isFemale || isUnisex,
        accessible: isWheelchair,
        diaper: isMothers,
        ostomate: false,
      };
      if (isWheelchair) accessibleHint = true;
    }
  }

  return { category, rawCat: effective, restroom, accessibleHint };
}

export interface CanonicalFloorEntry {
  floor: Floor;
  glbPath: string;
  rawZM: number;
  rawLevelIds: string[];
}

/**
 * Deduplicate multi-building `manifest.floors[]` entries that share the exact same
 * `glb_path` and elevation (`z_m`) into one canonical `Floor` + `levelAlias` map.
 */
export function deduplicateFloors(
  manifestFloors: ManifestV1['floors'],
  anchorElevM: number,
): { floors: Floor[]; entries: CanonicalFloorEntry[]; levelAlias: Map<string, string> } {
  const sorted = [...manifestFloors].sort(
    (a, b) => a.z_m - b.z_m || (a.display_order ?? a.ordinal) - (b.display_order ?? b.ordinal),
  );
  const byKey = new Map<string, CanonicalFloorEntry>();
  const entries: CanonicalFloorEntry[] = [];
  const levelAlias = new Map<string, string>();

  for (const f of sorted) {
    const glbPath = normZipPath(f.glb_path);
    const key = `${glbPath}\0${Math.round(f.z_m * 1000)}`;
    const existing = byKey.get(key);
    if (existing) {
      levelAlias.set(f.level_id, existing.floor.levelId);
      existing.rawLevelIds.push(f.level_id);
      continue;
    }
    const floor: Floor = {
      levelId: f.level_id,
      ordinal: f.ordinal,
      shortName: f.short_name,
      name: l10n(f.name, f.short_name),
      zM: f.z_m - anchorElevM,
    };
    const entry: CanonicalFloorEntry = {
      floor,
      glbPath,
      rawZM: f.z_m,
      rawLevelIds: [f.level_id],
    };
    byKey.set(key, entry);
    entries.push(entry);
    levelAlias.set(f.level_id, floor.levelId);
  }

  return {
    floors: entries.map((e) => e.floor),
    entries,
    levelAlias,
  };
}

function collectContextItems(node: THREE.Object3D, out: THREE.Object3D[]) {
  const kz = node.userData?.kanizu as Json | undefined;
  if (kz && (num(kz.floor) != null || num(kz.z) != null)) {
    out.push(node);
    return;
  }
  if ((node as THREE.Mesh).isMesh || (node as THREE.Line).isLine || (node as THREE.Points).isPoints) {
    out.push(node);
    return;
  }
  for (const child of node.children) collectContextItems(child, out);
}

export function attachContextScene(
  ctxScene: THREE.Object3D,
  root: THREE.Group,
  floorTargets: { node: FloorNode; ordinal: number; rawZM: number }[],
  prepare: (obj: THREE.Object3D) => { materials: THREE.Material[]; meshes: THREE.Mesh[] },
): { attachedToFloor: number; attachedToRoot: number } {
  const byOrdinal = new Map<number, FloorNode>();
  for (const t of floorTargets) {
    if (!byOrdinal.has(t.ordinal)) byOrdinal.set(t.ordinal, t.node);
  }

  ctxScene.updateMatrixWorld(true);
  root.updateMatrixWorld(true);

  const items: THREE.Object3D[] = [];
  collectContextItems(ctxScene, items);

  let attachedToFloor = 0;
  let attachedToRoot = 0;

  for (const item of items) {
    const kz = item.userData?.kanizu as Json | undefined;
    let targetFloor: FloorNode | undefined;
    const ord = num(kz?.floor);
    if (ord != null) {
      targetFloor = byOrdinal.get(ord);
    }
    if (!targetFloor) {
      const zVal = num(kz?.z);
      if (zVal != null) {
        let bestDist = 3.5;
        for (const t of floorTargets) {
          const d = Math.abs(t.rawZM - zVal);
          if (d < bestDist) {
            bestDist = d;
            targetFloor = t.node;
          }
        }
      }
    }

    const { materials } = prepare(item);
    if (targetFloor) {
      // `attach` preserves the root Z-up→Y-up matrix cleanly while parenting to the floor slab.
      targetFloor.group.updateMatrixWorld(true);
      targetFloor.group.attach(item);
      targetFloor.fadeMaterials.push(...materials);
      attachedToFloor++;
    } else {
      root.attach(item);
      attachedToRoot++;
    }
  }

  return { attachedToFloor, attachedToRoot };
}

function hasRenderable(obj: THREE.Object3D): boolean {
  let found = false;
  obj.traverse((o) => {
    if ((o as THREE.Mesh).isMesh || (o as THREE.Line).isLine) found = true;
  });
  return found;
}

function hasConnectorMeta(obj: THREE.Object3D): boolean {
  const ud = obj.userData ?? {};
  if (
    ud.floor_lo != null ||
    ud.floor_hi != null ||
    ud.connector != null ||
    ud.connector_id != null ||
    ud.asset_id != null ||
    ud.stair_assembly_id != null
  ) {
    return true;
  }
  const kz = ud.kanizu as Json | undefined;
  return !!(kz && (kz.fromOrdinal != null || kz.toOrdinal != null || kz.kind != null));
}

const MARKER_COLOR = { stairs: SCENE.stairSide, escalator: SCENE.escalatorTread, elevator: SCENE.shaftDoor } as const;
const MARKER_RADIUS_M = 0.35;

/**
 * A slim beam along each vertical connector's graph edges, one connector per
 * `connectorId` (or per edge when it has none). v1.2 packages describe circulation
 * parametrically (`circulation_spec`) and may ship no pre-baked circulation mesh;
 * the markers keep connectors visible, fadeable and blockable until the browser
 * builds that geometry itself. Connectors in `skipIds` already have a mesh.
 */
export function synthesizeConnectorMarkers(
  nodes: NavNode[],
  edges: NavEdge[],
  circulation: THREE.Group,
  skipIds: ReadonlySet<string> = new Set(),
): ConnectorNode[] {
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const runs = new Map<string, { kind: keyof typeof MARKER_COLOR; id: string | null; paths: [number, number, number][][]; levels: NavNode[] }>();
  for (const e of edges) {
    if (e.connector !== 'stairs' && e.connector !== 'escalator' && e.connector !== 'elevator') continue;
    if (e.connectorId && skipIds.has(e.connectorId)) continue;
    const a = byId.get(e.from);
    const b = byId.get(e.to);
    if (!a || !b || a.levelId === b.levelId) continue;
    const key = e.connectorId ?? `edge:${e.id}`;
    const run = runs.get(key) ?? { kind: e.connector, id: e.connectorId ?? null, paths: [], levels: [] };
    run.paths.push([[a.x, a.y, a.z], ...(e.via ?? []), [b.x, b.y, b.z]]);
    run.levels.push(a, b);
    runs.set(key, run);
  }
  // GPU resources are created only once a segment needs them: nothing is left
  // allocated (and never disposed) for a run without one.
  let unit: THREE.CylinderGeometry | undefined;
  const up = new THREE.Vector3(0, 1, 0);
  const connectors: ConnectorNode[] = [];
  for (const [key, run] of runs) {
    const segments: [THREE.Vector3, THREE.Vector3][] = [];
    for (const path of run.paths) {
      for (let i = 1; i < path.length; i++) {
        // ENU (east, north, up) → scene (+X east, +Y up, −Z north).
        const p0 = new THREE.Vector3(path[i - 1][0], path[i - 1][2], -path[i - 1][1]);
        const p1 = new THREE.Vector3(path[i][0], path[i][2], -path[i][1]);
        if (p0.distanceTo(p1) >= 1e-3) segments.push([p0, p1]);
      }
    }
    if (!segments.length) continue;
    unit ??= new THREE.CylinderGeometry(MARKER_RADIUS_M, MARKER_RADIUS_M, 1, 6);
    const material = new THREE.MeshLambertMaterial({ color: MARKER_COLOR[run.kind] });
    const group = new THREE.Group();
    group.name = `connector:${key}`;
    for (const [p0, p1] of segments) {
      const dir = p1.clone().sub(p0);
      const len = dir.length();
      const mesh = new THREE.Mesh(unit, material);
      mesh.position.copy(p0).add(p1).multiplyScalar(0.5);
      mesh.quaternion.setFromUnitVectors(up, dir.divideScalar(len));
      mesh.scale.set(1, len, 1);
      group.add(mesh);
    }
    circulation.add(group);
    const byZ = [...run.levels].sort((m, n) => m.z - n.z);
    connectors.push({
      id: run.id,
      kind: run.kind,
      group,
      fadeMaterials: [material],
      loLevelId: byZ[0].levelId,
      hiLevelId: byZ[byZ.length - 1].levelId,
    });
  }
  return connectors;
}

export function attachCirculationScene(
  circScene: THREE.Object3D,
  circulation: THREE.Group,
  ctx: {
    levelIds: Set<string>;
    levelAlias: Map<string, string>;
    shortToId: Map<string, string>;
    ordinalToId: Map<number, string>;
  },
  prepare: (obj: THREE.Object3D) => { materials: THREE.Material[]; meshes: THREE.Mesh[] },
): ConnectorNode[] {
  if (!hasRenderable(circScene)) return [];

  const resolveLevel = (v: unknown): string | null => {
    if (typeof v === 'number' && Number.isFinite(v)) return ctx.ordinalToId.get(v) ?? null;
    if (typeof v !== 'string' || !v) return null;
    const aliased = ctx.levelAlias.get(v);
    if (aliased) return aliased;
    if (ctx.levelIds.has(v)) return v;
    return ctx.shortToId.get(v) ?? null;
  };

  circScene.updateMatrixWorld(true);
  circulation.updateMatrixWorld(true);

  // Unwrap pure single-child wrappers (e.g. glTF Scene → root 'station' Z-up→Y-up node).
  let container: THREE.Object3D = circScene;
  while (
    !(container as THREE.Mesh).isMesh &&
    !(container as THREE.Line).isLine &&
    !hasConnectorMeta(container) &&
    container.children.length === 1 &&
    !(container.children[0] as THREE.Mesh).isMesh &&
    !(container.children[0] as THREE.Line).isLine &&
    !hasConnectorMeta(container.children[0])
  ) {
    container = container.children[0];
  }

  const splitTagged = container.children.filter((c) => hasRenderable(c) && hasConnectorMeta(c));
  const connectors: ConnectorNode[] = [];

  if (splitTagged.length > 0) {
    const parts = container.children.filter((c) => hasRenderable(c));
    for (const part of parts) {
      // `attach` preserves any ancestor Z-up→Y-up matrix on each extracted connector part.
      circulation.attach(part);
      const { materials } = prepare(part);
      const ud = part.userData ?? {};
      const kz = ud.kanizu as Json | undefined;
      const rawKind = str(ud.connector) ?? str(ud.kind) ?? str(kz?.kind);
      const rawPart = str(ud.connector_part);
      const connPart = rawPart === 'stop' || rawPart === 'shaft' ? rawPart : undefined;
      let capGroup: THREE.Object3D | undefined;
      let statusMaterial: THREE.MeshLambertMaterial | THREE.MeshStandardMaterial | undefined;
      part.traverse((o) => {
        if (o.userData.elevatorCap) capGroup = o;
        const mesh = o as THREE.Mesh;
        if (mesh.isMesh && o.userData.elevatorStatusCap && !Array.isArray(mesh.material)) {
          const mat = mesh.material;
          if (mat instanceof THREE.MeshLambertMaterial || mat instanceof THREE.MeshStandardMaterial) statusMaterial = mat;
        }
      });
      let loLevelId = resolveLevel(ud.floor_lo);
      let hiLevelId = resolveLevel(ud.floor_hi);
      if (loLevelId == null && hiLevelId == null && kz) {
        const fromOrd = num(kz.fromOrdinal);
        const toOrd = num(kz.toOrdinal);
        if (fromOrd != null && toOrd != null) {
          loLevelId = resolveLevel(Math.min(fromOrd, toOrd));
          hiLevelId = resolveLevel(Math.max(fromOrd, toOrd));
        } else {
          loLevelId = resolveLevel(fromOrd);
          hiLevelId = resolveLevel(toOrd);
        }
      }
      connectors.push({
        id:
          str(ud.connector_id) ??
          str(ud.asset_id) ??
          str(ud.stair_assembly_id) ??
          str(kz?.connector_id) ??
          str(kz?.id) ??
          null,
        kind: rawKind === 'stairs' || rawKind === 'escalator' || rawKind === 'elevator' ? rawKind : 'other',
        part: connPart,
        group: part,
        fadeMaterials: materials,
        loLevelId,
        hiLevelId,
        capGroup,
        statusMaterial,
      });
    }
  } else {
    // Batched circulation mesh (e.g. Kanizu single `circulation` mesh with empty metadata children):
    // keep the root scene intact so its Z-up→Y-up matrix is preserved cleanly.
    const { materials } = prepare(circScene);
    circulation.add(circScene);
    connectors.push({
      id: null,
      kind: 'other',
      group: circScene,
      fadeMaterials: materials,
      loLevelId: null,
      hiLevelId: null,
    });
  }

  return connectors;
}

export function normZipPath(p: string): string {
  return p.replace(/^(?:\.\/)+/, '');
}

function getEntry(files: Unzipped, path: string): Uint8Array | undefined {
  return files[normZipPath(path)];
}

function unzipAsync(data: Uint8Array, opts: AsyncUnzipOptions): Promise<Unzipped> {
  return new Promise((resolve, reject) =>
    unzip(data, opts, (err, files) => {
      if (err) {
        reject(new Error(`Archive is not a valid ZIP/.knznav (${err.message})`));
        return;
      }
      const normalized: Unzipped = {};
      for (const [key, value] of Object.entries(files)) {
        normalized[normZipPath(key)] = value;
      }
      resolve(normalized);
    }),
  );
}

function readJson(files: Unzipped, path: string): unknown {
  const entry = getEntry(files, path);
  if (!entry) throw new Error(`Missing required entry: ${path}`);
  try {
    return JSON.parse(strFromU8(entry));
  } catch {
    throw new Error(`Malformed JSON in ${path}`);
  }
}

export function prepareSceneObject(
  scene: THREE.Object3D,
  unitMeshes?: Map<string, THREE.Mesh[]>,
  remapLevel?: (id: string) => string,
): { materials: THREE.Material[]; meshes: THREE.Mesh[] } {
  const cloned = new Map<THREE.Material, THREE.Material>();
  const meshes: THREE.Mesh[] = [];
  // Per-floor material instances so each floor can ghost independently.
  const swap = (m: THREE.Material) => {
    let c = cloned.get(m);
    if (!c) {
      c = m.clone();
      c.userData.baseOpacity = m.opacity;
      cloned.set(m, c);
    }
    return c;
  };
  scene.traverse((o) => {
    if (remapLevel && o.userData) {
      if (typeof o.userData.level_id === 'string') o.userData.level_id = remapLevel(o.userData.level_id);
      if (typeof o.userData.levelId === 'string') o.userData.levelId = remapLevel(o.userData.levelId);
    }
    const line = o as THREE.Line;
    if (line.isLine) {
      // Edge lines fade with their floor but are never tap targets or shadow casters.
      line.material = Array.isArray(line.material) ? line.material.map(swap) : swap(line.material);
      line.userData.noShadow = true;
      return;
    }
    const mesh = o as THREE.Mesh;
    if (!mesh.isMesh) return;
    meshes.push(mesh);
    mesh.castShadow = true;
    mesh.receiveShadow = true;
    mesh.material = Array.isArray(mesh.material) ? mesh.material.map(swap) : swap(mesh.material);
    if (unitMeshes) {
      let p: THREE.Object3D | null = mesh;
      while (p) {
        const unit = (p.userData.unit_id ?? p.userData.unitId) as string | undefined;
        if (unit) {
          const list = unitMeshes.get(unit) ?? [];
          list.push(mesh);
          unitMeshes.set(unit, list);
          break;
        }
        p = p.parent;
      }
    }
  });
  return { materials: [...cloned.values()], meshes };
}

const str = (v: unknown): string | undefined => (typeof v === 'string' && v ? v : undefined);
const num = (v: unknown): number | undefined => (typeof v === 'number' && Number.isFinite(v) ? v : undefined);

function l10n(v: unknown, fallback: string): L10n {
  if (typeof v === 'string') return v ? { ja: v, en: v } : { ja: fallback, en: fallback };
  const o = (v ?? {}) as Json;
  const ja = str(o.ja) ?? str(o.en) ?? fallback;
  return { ja, en: str(o.en) ?? ja };
}

function median(values: number[]): number {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = sorted.length >> 1;
  return sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) * 0.5;
}

function nearestNodeTo(nodes: readonly NavNode[], x: number, y: number): NavNode | undefined {
  let best: NavNode | undefined;
  let bestD = Infinity;
  for (const n of nodes) {
    const d = Math.hypot(n.x - x, n.y - y);
    if (d < bestD) {
      bestD = d;
      best = n;
    }
  }
  return best;
}

/**
 * Pick a clean default starting node inside the central concourse on `groundLevelId`.
 * Prefers an `entrance` node; otherwise picks a non-`platform` ground-floor node nearest a central
 * `gate` or `info` POI, falling back to the median `(x, y)` of POIs (or nodes) on that floor
 * so distant outlier nodes at `nodes[0]` or train platform nodes are never chosen when concourse nodes exist.
 */
export function pickDefaultHereNode(
  nodes: readonly NavNode[],
  pois: readonly Poi[],
  groundLevelId: string,
): NavNode | undefined {
  const groundNodes = nodes.filter((n) => n.levelId === groundLevelId);
  if (groundNodes.length === 0) return nodes.find((n) => n.kind !== 'platform') ?? nodes[0];

  const entrance = groundNodes.find((n) => n.kind === 'entrance');
  if (entrance) return entrance;

  const nonPlatform = groundNodes.filter((n) => n.kind !== 'platform');
  const candidates = nonPlatform.length > 0 ? nonPlatform : groundNodes;

  const groundPois = pois.filter((p) => p.levelId === groundLevelId);
  if (groundPois.length > 0) {
    const medX = median(groundPois.map((p) => p.x));
    const medY = median(groundPois.map((p) => p.y));
    const gatePois = groundPois.filter((p) => p.category === 'gate');
    const infoPois = groundPois.filter((p) => p.category === 'info');
    const anchors = gatePois.length > 0 ? gatePois : infoPois;
    if (anchors.length > 0) {
      let bestAnchor = anchors[0];
      let bestAnchorD = Infinity;
      for (const a of anchors) {
        const d = Math.hypot(a.x - medX, a.y - medY);
        if (d < bestAnchorD) {
          bestAnchorD = d;
          bestAnchor = a;
        }
      }
      return nearestNodeTo(candidates, bestAnchor.x, bestAnchor.y);
    }
    return nearestNodeTo(candidates, medX, medY);
  }

  return nearestNodeTo(candidates, median(candidates.map((n) => n.x)), median(candidates.map((n) => n.y)));
}

export async function loadKnznav(file: File | ArrayBuffer): Promise<LoadedPackage> {
  const buffer = file instanceof ArrayBuffer ? file : await file.arrayBuffer();
  if (buffer.byteLength < 22) throw new Error('File is empty or truncated');
  const bytes = new Uint8Array(buffer);
  const warnings: string[] = [];

  /* ── Step 1: extract & validate manifest.json only (v1.0 & v1.1 Zod validation) ── */
  const manifestFiles = await unzipAsync(bytes, {
    filter: (f) => normZipPath(f.name) === 'manifest.json',
  });
  const rawManifest = readJson(manifestFiles, 'manifest.json');
  const parsedManifest = manifestV1Schema.safeParse(rawManifest);
  if (!parsedManifest.success) {
    throw new Error(formatValidationError('manifest.json', parsedManifest.error));
  }
  const manifest = parsedManifest.data;
  const toEnu = makeEnuProjector(manifest.anchor, manifest.frame);

  // Deduplicate multi-building levels sharing the exact same GLB + elevation.
  const { floors, entries: canonicalFloors, levelAlias } = deduplicateFloors(manifest.floors, manifest.anchor.elev_m);
  const remapLevel = (id: string) => levelAlias.get(id) ?? id;
  const levelIds = new Set(floors.map((f) => f.levelId));

  /* ── Step 2: extract only manifest-referenced entries (skip unused imdf/* and unreferenced GLBs) ── */
  const neededPaths = new Set<string>([
    normZipPath(manifest.entries.network_graph),
    normZipPath(manifest.entries.poi_index),
  ]);
  // v1.2 bundles may carry only a small fallback mesh for irregular circulation polygons.
  const circulationGlb = manifest.entries.circulation_glb ?? manifest.entries.circulation_fallback_glb;
  if (circulationGlb) neededPaths.add(normZipPath(circulationGlb));
  if (manifest.entries.context_glb) neededPaths.add(normZipPath(manifest.entries.context_glb));
  for (const entry of canonicalFloors) neededPaths.add(normZipPath(entry.glbPath));

  const files = await unzipAsync(bytes, {
    filter: (f) => neededPaths.has(normZipPath(f.name)),
  });

  /* ── walking graph (v1.0 & v1.1 Zod validation) ── */
  const rawGraph = readJson(files, manifest.entries.network_graph);
  const parsedGraph = graphV1Schema.safeParse(rawGraph);
  if (!parsedGraph.success) {
    throw new Error(formatValidationError(manifest.entries.network_graph, parsedGraph.error));
  }
  const graph = parsedGraph.data;

  const nodes: NavNode[] = graph.nodes.map((n) => {
    const [x, y, z] = toEnu(n.lon, n.lat, n.z_m);
    return {
      id: n.id,
      x,
      y,
      z,
      levelId: remapLevel(n.level_id),
      kind: (n.kind as NodeKind | undefined) ?? 'walk',
      unitId: n.unit_id,
    };
  });
  const edges: NavEdge[] = graph.edges.map((e) => ({
    id: e.id,
    from: e.from,
    to: e.to,
    costM: e.cost_m,
    // A stair or escalator is never step-free, whatever the export says.
    stepFree: e.step_free && e.connector !== 'stairs' && e.connector !== 'escalator',
    widthM: e.width_m,
    oneWay: e.one_way,
    fareGate: e.fare_gate === true,
    paidZone: typeof e.paid_zone === 'boolean' ? e.paid_zone : e.fare_zone_id ? true : undefined,
    connector: (e.connector as ConnectorKind | null | undefined) ?? null,
    via: e.via ? e.via.map(([lon, lat, z]) => toEnu(lon, lat, z)) : undefined,
    // v1.1 & additive presentation fields
    outdoor: e.outdoor === true || e.indoor === false || undefined,
    connectorId: e.connector_id ?? e.asset_id ?? e.stair_assembly_id,
    name: e.name ? l10n(e.name, '') : undefined,
    icOnly: e.ic_only === true || undefined,
  }));
  if (nodes.some((n) => !levelIds.has(n.levelId))) warnings.push('Some graph nodes reference a level missing from manifest.floors');

  /* ── POI index ── */
  const rawPois = readJson(files, manifest.entries.poi_index);
  const poiList: Json[] = Array.isArray(rawPois) ? (rawPois as Json[]) : (((rawPois as Json)?.pois ?? (rawPois as Json)?.items ?? []) as Json[]);
  const nodeById = new Map(nodes.map((n) => [n.id, n]));
  const floorOrder = new Map(floors.map((f, idx) => [f.levelId, idx]));
  const sortLevelIds = (ids: Iterable<string>) =>
    [...new Set(ids)].sort((a, b) => (floorOrder.get(a) ?? Number.MAX_SAFE_INTEGER) - (floorOrder.get(b) ?? Number.MAX_SAFE_INTEGER));

  const elevatorEdgesByNode = new Map<number, NavEdge[]>();
  const levelsByConnectorId = new Map<string, Set<string>>();
  for (const e of edges) {
    if (e.connector !== 'elevator') continue;
    for (const end of [e.from, e.to]) {
      const list = elevatorEdgesByNode.get(end) ?? [];
      list.push(e);
      elevatorEdgesByNode.set(end, list);
    }
    if (e.connectorId) {
      let lvls = levelsByConnectorId.get(e.connectorId);
      if (!lvls) {
        lvls = new Set<string>();
        levelsByConnectorId.set(e.connectorId, lvls);
      }
      const fromLvl = nodeById.get(e.from)?.levelId;
      const toLvl = nodeById.get(e.to)?.levelId;
      if (fromLvl) lvls.add(fromLvl);
      if (toLvl) lvls.add(toLvl);
    }
  }

  const floorZById = new Map(floors.map((f) => [f.levelId, f.zM]));
  const pois: Poi[] = [];
  for (const p of poiList) {
    if (!p || typeof p !== 'object') continue;
    const id = str(p.poi_id) ?? str(p.amenity_id) ?? str(p.id);
    const nodeId = num(p.nearest_node_id) ?? num(p.node_id);
    if (!id || nodeId == null || !nodeById.has(nodeId)) {
      warnings.push(`POI skipped (no id or unreachable node): ${JSON.stringify(p.name ?? id)}`);
      continue;
    }
    const node = nodeById.get(nodeId)!;
    const lon = num(p.lon);
    const lat = num(p.lat);
    const [x, y, z] = lon != null && lat != null ? toEnu(lon, lat, num(p.z_m) ?? manifest.anchor.elev_m + node.z) : [node.x, node.y, node.z];
    const mapped = mapPoiCategory(p.category, p.icon_id);
    const { category } = mapped;
    const rawLevelId = str(p.level_id);
    const levelId = rawLevelId ? remapLevel(rawLevelId) : node.levelId;
    const incidentElev = category === 'elevator' ? elevatorEdgesByNode.get(nodeId) : undefined;
    const connectorId = str(p.connector_id) ?? str(p.asset_id) ?? str(p.connectorId) ?? incidentElev?.find((e) => e.connectorId)?.connectorId;
    const rawServes = Array.isArray(p.serves)
      ? sortLevelIds(p.serves.filter((v): v is string => typeof v === 'string' && v.length > 0).map(remapLevel))
      : undefined;
    const derivedServes =
      connectorId && levelsByConnectorId.has(connectorId)
        ? sortLevelIds(levelsByConnectorId.get(connectorId)!)
        : incidentElev?.length
          ? sortLevelIds(incidentElev.flatMap((e) => [nodeById.get(e.from)?.levelId, nodeById.get(e.to)?.levelId].filter((v): v is string => !!v)))
          : undefined;
    const serves = rawServes?.length ? rawServes : derivedServes?.length ? derivedServes : undefined;
    const explicitRestroom =
      p.restroom && typeof p.restroom === 'object'
        ? {
            men: (p.restroom as Json).men === true,
            women: (p.restroom as Json).women === true,
            accessible: (p.restroom as Json).accessible === true,
            diaper: (p.restroom as Json).diaper === true,
            ostomate: (p.restroom as Json).ostomate === true,
          }
        : undefined;
    const restroom = explicitRestroom ?? mapped.restroom;
    const accessible = typeof p.accessible === 'boolean' ? p.accessible : category === 'elevator' || mapped.accessibleHint ? true : undefined;
    pois.push({
      id,
      category,
      kind: l10n(p.kind ?? p.category_name, mapped.rawCat),
      name: l10n(p.name, id.slice(0, 8)),
      levelId,
      x,
      y,
      z: floorZById.get(levelId) ?? z,
      nodeId,
      unitId: str(p.unit_id),
      zone: p.paid_zone === true ? 'paid' : 'unpaid',
      restroom,
      connectorId,
      serves,
      accessible,
      outsideStation: category === 'exit' || undefined,
      priority: num(p.priority) ?? 3,
    });
  }

  /* ── 3D: one GLB per canonical floor + context (tracks) + circulation ── */
  const gltf = new GLTFLoader();
  gltf.setMeshoptDecoder(MeshoptDecoder);
  const parse = async (path: string) => {
    const entry = getEntry(files, path);
    if (!entry) return null;
    // GLB entries are STOREd, so this slice is a straight byte-range copy.
    const ab = entry.buffer.slice(entry.byteOffset, entry.byteOffset + entry.byteLength) as ArrayBuffer;
    return (await gltf.parseAsync(ab, '')).scene;
  };

  const root = new THREE.Group();
  const circulation = new THREE.Group();
  root.add(circulation);
  const unitMeshes = new Map<string, THREE.Mesh[]>();

  const prepare = (scene: THREE.Object3D) => prepareSceneObject(scene, unitMeshes, remapLevel);

  const floorNodes: FloorNode[] = [];
  const floorTargets: { node: FloorNode; ordinal: number; rawZM: number }[] = [];
  for (const entry of canonicalFloors) {
    const scene = await parse(entry.glbPath);
    if (!scene) {
      warnings.push(`Floor mesh missing: ${entry.glbPath}`);
      continue;
    }
    scene.userData.levelId = entry.floor.levelId;
    const { materials, meshes } = prepare(scene);
    const fBox = new THREE.Box3().setFromObject(scene);
    const labelAnchor: [number, number] = Number.isFinite(fBox.min.x)
      ? [fBox.min.x - 2.5, -(fBox.min.z + fBox.max.z) * 0.5]
      : [0, 0];
    root.add(scene);
    const floorNode: FloorNode = {
      levelId: entry.floor.levelId,
      zM: entry.floor.zM,
      group: scene as THREE.Group,
      local: false,
      fadeMaterials: materials,
      pickables: meshes,
      labelAnchor,
    };
    floorNodes.push(floorNode);
    floorTargets.push({ node: floorNode, ordinal: entry.floor.ordinal, rawZM: entry.rawZM });
  }

  if (manifest.entries.context_glb) {
    const ctxScene = await parse(manifest.entries.context_glb);
    if (ctxScene) {
      const seenTargetOrdinals = new Set(floorTargets.map((t) => t.ordinal));
      const floorNodeById = new Map(floorNodes.map((n) => [n.levelId, n]));
      for (const mf of manifest.floors) {
        if (seenTargetOrdinals.has(mf.ordinal)) continue;
        const node = floorNodeById.get(remapLevel(mf.level_id));
        if (node) {
          floorTargets.push({ node, ordinal: mf.ordinal, rawZM: mf.z_m });
          seenTargetOrdinals.add(mf.ordinal);
        }
      }
      attachContextScene(ctxScene, root, floorTargets, prepare);
    }
  }

  const connectors: ConnectorNode[] = [];
  if (circulationGlb) {
    const scene = await parse(circulationGlb);
    if (scene) {
      const shortToId = new Map<string, string>();
      const ordinalToId = new Map<number, string>();
      for (const f of floors) {
        if (!shortToId.has(f.shortName)) shortToId.set(f.shortName, f.levelId);
        if (!ordinalToId.has(f.ordinal)) ordinalToId.set(f.ordinal, f.levelId);
      }
      for (const mf of manifest.floors) {
        const canonicalId = remapLevel(mf.level_id);
        if (!shortToId.has(mf.short_name)) shortToId.set(mf.short_name, canonicalId);
        if (!ordinalToId.has(mf.ordinal)) ordinalToId.set(mf.ordinal, canonicalId);
      }
      connectors.push(
        ...attachCirculationScene(scene, circulation, { levelIds, levelAlias, shortToId, ordinalToId }, prepare),
      );
    }
  }
  if (!manifest.entries.circulation_glb) {
    // A v1.2 fallback mesh bakes only the circulation the parametric spec cannot
    // describe (an irregular stair, say): every other connector still needs a marker.
    const baked = new Set(connectors.flatMap((c) => (c.id ? [c.id] : [])));
    connectors.push(...synthesizeConnectorMarkers(nodes, edges, circulation, baked));
  }
  if (!floorNodes.length) {
    disposeObject(root);
    throw new Error('Package contains no floor meshes');
  }

  // Loop-based bounds calculation so mega-hubs with 50k+ nodes never overflow the call stack.
  const box = new THREE.Box3().setFromObject(root);
  let minX = Number.isFinite(box.min.x) ? box.min.x : Infinity;
  let minY = Number.isFinite(box.max.z) ? -box.max.z : Infinity;
  let maxX = Number.isFinite(box.max.x) ? box.max.x : -Infinity;
  let maxY = Number.isFinite(box.min.z) ? -box.min.z : -Infinity;
  for (let i = 0; i < nodes.length; i++) {
    const n = nodes[i];
    if (n.x < minX) minX = n.x;
    if (n.x > maxX) maxX = n.x;
    if (n.y < minY) minY = n.y;
    if (n.y > maxY) maxY = n.y;
  }
  const bounds: [number, number, number, number] =
    Number.isFinite(minX) && Number.isFinite(minY) && Number.isFinite(maxX) && Number.isFinite(maxY)
      ? [minX, minY, maxX, maxY]
      : [-50, -50, 50, 50];

  const ground = floors.reduce((best, f) => (Math.abs(f.ordinal) < Math.abs(best.ordinal) ? f : best), floors[0]);
  const here = pickDefaultHereNode(nodes, pois, ground.levelId);

  const selected: { mesh: THREE.Mesh; color: THREE.Color }[] = [];
  const content: SceneContent = {
    root,
    circulation,
    floors: floorNodes,
    connectors,
    bounds,
    setSelectedUnit(unitId) {
      for (const s of selected) ((s.mesh.material as THREE.MeshStandardMaterial).color as THREE.Color | undefined)?.copy(s.color);
      selected.length = 0;
      if (!unitId) return;
      for (const mesh of unitMeshes.get(unitId) ?? []) {
        const mat = mesh.material as THREE.MeshStandardMaterial;
        if (!mat.color) continue;
        // Unit meshes share a floor material; give the selection its own instance once.
        if (!mesh.userData.ownMaterial) {
          mesh.material = mat.clone();
          mesh.userData.ownMaterial = true;
        }
        const own = mesh.material as THREE.MeshStandardMaterial;
        selected.push({ mesh, color: own.color.clone() });
        own.color.setHex(0x0f6d72);
      }
    },
    dispose() {
      disposeObject(root);
    },
  };

  const station: Station = {
    meta: {
      id: manifest.station_id,
      name: l10n(manifest.name, manifest.station_id),
      source: 'knznav',
      credits: manifest.credits ?? [],
      generatedAt: manifest.generated_at,
      sizeBytes: buffer.byteLength,
    },
    floors,
    graph: { nodes, edges },
    pois,
    lines: [],
    hereNodeId: here?.id ?? 0,
    defaultLevelId: ground.levelId,
  };
  return { station, content, warnings };
}
