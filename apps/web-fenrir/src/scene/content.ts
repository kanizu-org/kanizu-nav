import * as THREE from 'three';

/**
 * What the engine needs from a station's geometry, whoever produced it:
 * the procedural synthetic builder or the `.knznav` GLB loader.
 *
 * Scene axes: +X east, +Y up, −Z north (glTF convention for an ENU package).
 */
export interface FloorNode {
  levelId: string;
  zM: number;
  group: THREE.Group;
  /** true → modelled with y = 0 at the slab top; false → absolute elevations (GLB). */
  local: boolean;
  fadeMaterials: THREE.Material[];
  pickables: THREE.Object3D[];
  /** Sunlit massing (3D) and the flat drawing (2D). Absent on package floors, which show one model in both views. */
  mass?: THREE.Group;
  plan?: THREE.Group;
  /** What a tap can hit while the flat drawing is on show. */
  planPickables?: THREE.Object3D[];
  /** Whether the slab covers this ENU point — lets the engine tell what an upper floor hides. */
  covers?(x: number, y: number): boolean;
  /** ENU [x, y] edge point for floating 3D floor-slab pills. */
  labelAnchor: [number, number];
}

export interface ConnectorNode {
  id: string | null;
  kind: 'stairs' | 'escalator' | 'elevator' | 'other';
  group: THREE.Object3D;
  fadeMaterials: THREE.Material[];
  loLevelId: string | null;
  hiLevelId: string | null;
  /** Elevator status cap, recoloured during an outage. */
  statusMaterial?: THREE.MeshLambertMaterial;
}

export interface SceneContent {
  root: THREE.Group;
  /** Everything between floors; the engine scales it vertically when floors are exploded. */
  circulation: THREE.Group;
  floors: FloorNode[];
  connectors: ConnectorNode[];
  /** [minX, minNorth, maxX, maxNorth] */
  bounds: [number, number, number, number];
  setSelectedUnit(unitId: string | null): void;
  dispose(): void;
}

export function disposeObject(root: THREE.Object3D) {
  root.traverse((o) => {
    const mesh = o as THREE.Mesh;
    if (mesh.geometry) mesh.geometry.dispose();
    const mat = mesh.material as THREE.Material | THREE.Material[] | undefined;
    if (Array.isArray(mat)) mat.forEach((m) => m.dispose());
    else mat?.dispose();
  });
}
