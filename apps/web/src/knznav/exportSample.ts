import * as THREE from 'three';
import { strToU8, zipSync, type Zippable } from 'fflate';
import { GLTFExporter } from 'three/examples/jsm/exporters/GLTFExporter.js';
import type { StationPlan } from '../data/plan.ts';
import type { Station } from '../domain/types.ts';
import { buildSyntheticScene } from '../scene/buildSynthetic.ts';

/**
 * Writes the synthetic station out as a real `.knznav` package (manifest v1, WGS84 graph,
 * POI index, one GLB per floor + circulation.glb). It exists so the drop-in loader can be
 * exercised end to end without any real station data: export, then drop the file back in.
 *
 * The anchor is a made-up point in open sea — the fixture has no real-world location.
 */
const ANCHOR = { lon: 141.25, lat: 34.25, elev_m: 12 };

// Inverse of the loader's ENU projection, to first order. Over a ~150 m station the
// tangent-plane error is far below a millimetre, and this path only ever writes fixtures.
function enuToWgs84(x: number, y: number): [number, number] {
  const a = 6378137.0;
  const f = 1 / 298.257223563;
  const e2 = f * (2 - f);
  const phi = (ANCHOR.lat * Math.PI) / 180;
  const s = Math.sin(phi);
  const n = a / Math.sqrt(1 - e2 * s * s);
  const m = (a * (1 - e2)) / Math.pow(1 - e2 * s * s, 1.5);
  return [ANCHOR.lon + ((x / ((n + ANCHOR.elev_m) * Math.cos(phi))) * 180) / Math.PI, ANCHOR.lat + ((y / (m + ANCHOR.elev_m)) * 180) / Math.PI];
}

const CATEGORY_OUT = { restroom: 'toilet', locker: 'coin_locker', elevator: 'elevator', gate: 'ticket_gate', food: 'food', shop: 'shop', platform: 'platform', exit: 'exit', info: 'info' } as const;

async function toGlb(object: THREE.Object3D, onlyVisible = true): Promise<Uint8Array> {
  const scene = new THREE.Scene();
  scene.add(object);
  const out = await new GLTFExporter().parseAsync(scene, { binary: true, onlyVisible });
  return new Uint8Array(out as ArrayBuffer);
}

export async function exportSyntheticPackage(station: Station, plan: StationPlan): Promise<Uint8Array> {
  const content = buildSyntheticScene(station, plan);
  const files: Zippable = {};
  try {
    const manifest = {
      schema_version: '1.0',
      station_id: station.meta.id,
      name: station.meta.name,
      generated_at: new Date().toISOString(),
      anchor: ANCHOR,
      floors: station.floors.map((f) => ({
        level_id: f.levelId,
        ordinal: f.ordinal,
        short_name: f.shortName,
        name: f.name,
        z_m: ANCHOR.elev_m + f.zM,
        glb_path: `floors/${f.shortName}.glb`,
      })),
      entries: { network_graph: 'network/graph.json', poi_index: 'network/poi_index.json', circulation_glb: 'circulation.glb' },
      credits: station.meta.credits,
    };
    files['manifest.json'] = strToU8(JSON.stringify(manifest, null, 2));

    const graph = {
      schema_version: '1.0',
      nodes: station.graph.nodes.map((n) => {
        const [lon, lat] = enuToWgs84(n.x, n.y);
        return { id: n.id, lon, lat, z_m: ANCHOR.elev_m + n.z, level_id: n.levelId, kind: n.kind, unit_id: n.unitId };
      }),
      edges: station.graph.edges.map((e) => ({
        id: e.id,
        from: e.from,
        to: e.to,
        cost_m: e.costM,
        step_free: e.stepFree,
        one_way: e.oneWay,
        fare_gate: e.fareGate,
        paid_zone: e.paidZone,
        connector: e.connector,
        via: e.via?.map(([x, y, z]) => [...enuToWgs84(x, y), ANCHOR.elev_m + z]),
        indoor: e.outdoor ? false : true,
        outdoor: e.outdoor,
        asset_id: e.connectorId,
        connector_id: e.connectorId,
        name: e.name,
        ic_only: e.icOnly,
      })),
    };
    files['network/graph.json'] = strToU8(JSON.stringify(graph));

    const pois = station.pois.map((p) => {
      const [lon, lat] = enuToWgs84(p.x, p.y);
      return {
        poi_id: p.id,
        name: p.name,
        category: CATEGORY_OUT[p.category],
        kind: p.kind,
        level_id: p.levelId,
        lon,
        lat,
        z_m: ANCHOR.elev_m + p.z,
        nearest_node_id: p.nodeId,
        unit_id: p.unitId,
        paid_zone: p.zone === 'paid',
        connector_id: p.connectorId,
        serves: p.serves,
        accessible: p.accessible,
        priority: p.priority,
      };
    });
    files['network/poi_index.json'] = strToU8(JSON.stringify({ pois }));

    // Meshes are already compact binary: STORE them so readers can range-read without inflating.
    for (const floor of content.floors) {
      const short = station.floors.find((f) => f.levelId === floor.levelId)?.shortName ?? floor.levelId;
      floor.group.position.y = floor.zM; // packages carry absolute elevations
      files[`floors/${short}.glb`] = [await toGlb(floor.group), { level: 0 }];
    }
    for (const c of content.connectors) {
      c.group.userData = {
        connector_id: c.id,
        connector: c.kind,
        ...(c.part ? { connector_part: c.part } : {}),
        floor_lo: c.loLevelId,
        floor_hi: c.hiLevelId,
      };
    }
    files['circulation.glb'] = [await toGlb(content.circulation, false), { level: 0 }];
    return zipSync(files, { level: 6 });
  } finally {
    content.dispose();
  }
}

export async function downloadSyntheticPackage(station: Station, plan: StationPlan) {
  const bytes = await exportSyntheticPackage(station, plan);
  const url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: 'application/zip' }));
  const a = document.createElement('a');
  a.href = url;
  a.download = `${station.meta.id}.knznav`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 2000);
}
