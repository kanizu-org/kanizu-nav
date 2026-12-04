/**
 * Drop-in `.knznav` reader — the TypeScript stand-in for `KnzNavOfflineProvider`.
 *
 * Opens the ZIP in memory (nothing is uploaded anywhere), validates `manifest.json`
 * and `network_graph` against the v1.0 / v1.1 Zod schemas, converts the WGS84 graph +
 * POI index into the package's local ENU frame, and hands each per-floor GLB to Three.js.
 */
import * as THREE from 'three';
import { unzip, strFromU8, type Unzipped } from 'fflate';
import { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js';
import { MeshoptDecoder } from 'three/examples/jsm/libs/meshopt_decoder.module.js';
import { makeEnuProjector } from '../lib/geo.ts';
import type { CategoryId, ConnectorKind, Floor, L10n, NavEdge, NavNode, NodeKind, Poi, Station } from '../domain/types.ts';
import { disposeObject, type ConnectorNode, type FloorNode, type SceneContent } from '../scene/content.ts';
import { formatValidationError, graphV1Schema, manifestV1Schema } from './schema.ts';

export interface LoadedPackage {
  station: Station;
  content: SceneContent;
  warnings: string[];
}

type Json = Record<string, unknown>;

const CATEGORY_MAP: Record<string, CategoryId> = {
  toilet: 'restroom', restroom: 'restroom', wc: 'restroom',
  locker: 'locker', coin_locker: 'locker',
  elevator: 'elevator', mv: 'elevator',
  gate: 'gate', ticket_gate: 'gate', faregate: 'gate',
  food: 'food', restaurant: 'food', cafe: 'food', rest: 'food',
  shop: 'shop', store: 'shop', retail: 'shop',
  home: 'platform', platform: 'platform',
  exit: 'exit', entrance: 'exit',
  info: 'info', information: 'info', ticket: 'info',
};

function unzipAsync(data: Uint8Array): Promise<Unzipped> {
  return new Promise((resolve, reject) =>
    unzip(data, (err, files) => (err ? reject(new Error(`Archive is not a valid ZIP/.knznav (${err.message})`)) : resolve(files))),
  );
}

function readJson(files: Unzipped, path: string): unknown {
  const entry = files[path];
  if (!entry) throw new Error(`Missing required entry: ${path}`);
  try {
    return JSON.parse(strFromU8(entry));
  } catch {
    throw new Error(`Malformed JSON in ${path}`);
  }
}

const str = (v: unknown): string | undefined => (typeof v === 'string' && v ? v : undefined);
const num = (v: unknown): number | undefined => (typeof v === 'number' && Number.isFinite(v) ? v : undefined);

function l10n(v: unknown, fallback: string): L10n {
  if (typeof v === 'string') return { ja: v, en: v };
  const o = (v ?? {}) as Json;
  const ja = str(o.ja) ?? str(o.en) ?? fallback;
  return { ja, en: str(o.en) ?? ja };
}

export async function loadKnznav(file: File | ArrayBuffer): Promise<LoadedPackage> {
  const buffer = file instanceof ArrayBuffer ? file : await file.arrayBuffer();
  if (buffer.byteLength < 22) throw new Error('File is empty or truncated');
  const files = await unzipAsync(new Uint8Array(buffer));
  const warnings: string[] = [];

  /* ── manifest (v1.0 & v1.1 Zod validation) ── */
  const rawManifest = readJson(files, 'manifest.json');
  const parsedManifest = manifestV1Schema.safeParse(rawManifest);
  if (!parsedManifest.success) {
    throw new Error(formatValidationError('manifest.json', parsedManifest.error));
  }
  const manifest = parsedManifest.data;
  const toEnu = makeEnuProjector(manifest.anchor, manifest.frame);

  // Sort primarily by z_m, using display_order (v1.1) and ordinal as tie-breakers.
  const floors: Floor[] = [...manifest.floors]
    .sort((a, b) => a.z_m - b.z_m || (a.display_order ?? a.ordinal) - (b.display_order ?? b.ordinal))
    .map((f) => ({
      levelId: f.level_id,
      ordinal: f.ordinal,
      shortName: f.short_name,
      name: l10n(f.name, f.short_name),
      zM: f.z_m - manifest.anchor.elev_m,
    }));
  const levelIds = new Set(floors.map((f) => f.levelId));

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
      levelId: n.level_id,
      kind: (n.kind as NodeKind | undefined) ?? 'walk',
      unitId: n.unit_id,
    };
  });
  const edges: NavEdge[] = graph.edges.map((e) => ({
    id: e.id,
    from: e.from,
    to: e.to,
    costM: e.cost_m,
    stepFree: e.step_free,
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
    const rawCat = (str(p.category) ?? 'info').toLowerCase();
    const category = CATEGORY_MAP[rawCat] ?? 'info';
    const levelId = str(p.level_id) ?? node.levelId;
    const incidentElev = category === 'elevator' ? elevatorEdgesByNode.get(nodeId) : undefined;
    const connectorId = str(p.connector_id) ?? str(p.asset_id) ?? str(p.connectorId) ?? incidentElev?.find((e) => e.connectorId)?.connectorId;
    const rawServes = Array.isArray(p.serves) ? p.serves.filter((v): v is string => typeof v === 'string' && v.length > 0) : undefined;
    const derivedServes =
      connectorId && levelsByConnectorId.has(connectorId)
        ? sortLevelIds(levelsByConnectorId.get(connectorId)!)
        : incidentElev?.length
          ? sortLevelIds(incidentElev.flatMap((e) => [nodeById.get(e.from)?.levelId, nodeById.get(e.to)?.levelId].filter((v): v is string => !!v)))
          : undefined;
    const serves = rawServes?.length ? rawServes : derivedServes?.length ? derivedServes : undefined;
    const accessible = typeof p.accessible === 'boolean' ? p.accessible : category === 'elevator' ? true : undefined;
    pois.push({
      id,
      category,
      kind: l10n(p.kind ?? p.category_name, rawCat),
      name: l10n(p.name, id.slice(0, 8)),
      levelId,
      x,
      y,
      z: floors.find((f) => f.levelId === levelId)?.zM ?? z,
      nodeId,
      unitId: str(p.unit_id),
      zone: p.paid_zone === true ? 'paid' : 'unpaid',
      connectorId,
      serves,
      accessible,
      outsideStation: category === 'exit' || undefined,
      priority: num(p.priority) ?? 3,
    });
  }

  /* ── 3D: one GLB per floor + circulation ── */
  const gltf = new GLTFLoader();
  gltf.setMeshoptDecoder(MeshoptDecoder);
  const parse = async (path: string) => {
    const entry = files[path];
    if (!entry) return null;
    // GLB entries are STOREd, so this slice is a straight byte-range copy.
    const ab = entry.buffer.slice(entry.byteOffset, entry.byteOffset + entry.byteLength) as ArrayBuffer;
    return (await gltf.parseAsync(ab, '')).scene;
  };

  const root = new THREE.Group();
  const circulation = new THREE.Group();
  root.add(circulation);
  const unitMeshes = new Map<string, THREE.Mesh[]>();

  const prepare = (scene: THREE.Object3D): { materials: THREE.Material[]; meshes: THREE.Mesh[] } => {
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
    });
    return { materials: [...cloned.values()], meshes };
  };

  const floorNodes: FloorNode[] = [];
  for (const f of manifest.floors) {
    const scene = await parse(f.glb_path);
    if (!scene) {
      warnings.push(`Floor mesh missing: ${f.glb_path}`);
      continue;
    }
    scene.userData.levelId = f.level_id;
    const { materials, meshes } = prepare(scene);
    const fBox = new THREE.Box3().setFromObject(scene);
    const labelAnchor: [number, number] = [fBox.min.x - 2.5, -(fBox.min.z + fBox.max.z) * 0.5];
    root.add(scene);
    floorNodes.push({
      levelId: f.level_id,
      zM: f.z_m - manifest.anchor.elev_m,
      group: scene as THREE.Group,
      local: false,
      fadeMaterials: materials,
      pickables: meshes,
      labelAnchor,
    });
  }

  const connectors: ConnectorNode[] = [];
  if (manifest.entries.circulation_glb) {
    const scene = await parse(manifest.entries.circulation_glb);
    if (scene) {
      const shortToId = new Map(manifest.floors.map((f) => [f.short_name, f.level_id]));
      const resolve = (v: unknown) => (typeof v === 'string' ? (levelIds.has(v) ? v : (shortToId.get(v) ?? null)) : null);
      // Each top-level node is one stair / escalator / lift, tagged floor_lo / floor_hi.
      const parts = scene.children.length ? [...scene.children] : [scene];
      for (const part of parts) {
        const { materials } = prepare(part);
        circulation.add(part);
        const kind = str(part.userData.connector) ?? str(part.userData.kind);
        const rawPart = str(part.userData.connector_part);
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
        connectors.push({
          id: str(part.userData.connector_id) ?? str(part.userData.asset_id) ?? str(part.userData.stair_assembly_id) ?? null,
          kind: kind === 'stairs' || kind === 'escalator' || kind === 'elevator' ? kind : 'other',
          part: connPart,
          group: part,
          fadeMaterials: materials,
          loLevelId: resolve(part.userData.floor_lo),
          hiLevelId: resolve(part.userData.floor_hi),
          capGroup,
          statusMaterial,
        });
      }
    }
  }
  if (!floorNodes.length) throw new Error('Package contains no floor meshes');

  const xs = nodes.map((n) => n.x);
  const ys = nodes.map((n) => n.y);
  const box = new THREE.Box3().setFromObject(root);
  const bounds: [number, number, number, number] = nodes.length
    ? [Math.min(...xs, box.min.x), Math.min(...ys, -box.max.z), Math.max(...xs, box.max.x), Math.max(...ys, -box.min.z)]
    : [box.min.x, -box.max.z, box.max.x, -box.min.z];

  const ground = floors.reduce((best, f) => (Math.abs(f.ordinal) < Math.abs(best.ordinal) ? f : best), floors[0]);
  const here =
    nodes.find((n) => n.levelId === ground.levelId && n.kind === 'entrance') ??
    nodes.find((n) => n.levelId === ground.levelId) ??
    nodes[0];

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
