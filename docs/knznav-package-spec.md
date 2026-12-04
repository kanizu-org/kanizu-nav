# `.knznav` 3D Navigation Package Specification (v1 Draft)

A `.knznav` file is a **standard ZIP archive** bundling a single station's 2D map, lightweight 3D station geometry, routing-ready indoor walking network, pre-snapped POIs, and icon assets for offline-first native apps (iOS, Android, Desktop, Web).

## 1. Archive Layout & Compression Rules

To support zero-copy `mmap` on mobile and HTTP `Range` streaming on web:
- **JSON / GeoJSON / SVG entries:** `DEFLATE` compressed.
- **Binary entries (`.glb`, `.pmtiles`, `.png`):** **`STORE` (uncompressed)** so native loaders can read byte ranges directly without extracting the archive to disk.
- **64-byte alignment for `STORE` entries:** Every `STORE` entry's payload **must start on a 64-byte file offset boundary** (`payload_offset % 64 == 0`), achieved by padding the ZIP local file header's `extra` field (the same technique used by Android `zipalign`, extended to 64-byte cache-line alignment). This is **recommended in `schema_version: "1.0"` and required in `"1.1+"`** so quantized `int16` glTF 2.0 accessors and binary buffers can be read zero-copy directly from `mmap` pages without alignment faults or intermediate copies on ARM64 / x86_64.

```text
<station_slug>.knznav
├── manifest.json                 # Package metadata, anchor, floor table, checksums, credits
├── imdf/                         # Standard Apple IMDF GeoJSON (WGS84, EPSG:4326)
│   ├── manifest.json
│   ├── venue.geojson
│   ├── building.geojson
│   ├── level.geojson
│   ├── unit.geojson
│   ├── opening.geojson
│   ├── fixture.geojson
│   ├── amenity.geojson
│   ├── detail.geojson
│   └── map.pmtiles               # Optional pre-baked MVT for instant 60 fps 2D rendering
├── 3d/                           # 3D Tiles 1.1 referencing glTF 2.0 .glb directly (no legacy .b3dm)
│   ├── tileset.json              # Root tileset with ECEF transform + per-floor bounding boxes
│   ├── floors/
│   │   ├── B1F.glb               # Quantized per-floor GLB (KHR_mesh_quantization + optional meshopt)
│   │   ├── 1F.glb
│   │   └── 2F.glb
│   ├── circulation.glb           # Stairs, escalators, elevators (tagged with floor_lo / floor_hi)
│   └── context.glb               # Optional tracks, tactile strips, surrounding background massing
├── network/                      # Routing-ready graph & search index
│   ├── graph.json                # Nodes + edges with cost, step_free, fare_gate, via polylines
│   └── poi_index.json            # Pre-snapped searchable POIs bound to graph edges/nodes
└── assets/                       # Optional station icon atlas (omitted if shipped in app binary)
    ├── icons.json
    └── sprite.png
```

## 2. Coordinate Reference System (Zero PROJ on Mobile)

Native mobile apps should not need PROJ or JGD2011 zone tables at runtime:

- **2D IMDF (`imdf/*.geojson`) & Network (`network/graph.json`, `poi_index.json`):** Stored in **WGS84 (`EPSG:4326`)** `(lon, lat)` plus elevation `z_m` (metres above Tokyo Peil / local datum, declared in `manifest.vertical_datum`, e.g. `"TP"`) — matching GPS, BLE, Wi-Fi RTT, and VPS indoor positioning natively.
- **3D Meshes (`3d/**/*.glb`):** Stored in a **single local ENU (East-North-Up) metric frame** anchored at `manifest.anchor = { lon, lat, elev_m }`, with `tileset.json` carrying the exact ECEF 4×4 transform for globe viewers.
- **Vertical Frame Convention (`manifest.frame`):**
  - `"station-local-tp"` *(default for station packages)*: horizontal `(east_m, north_m)` use the closed-form **WGS84 → ECEF → local ENU** transform anchored at `manifest.anchor`, while vertical `up_m = z_m - anchor.elev_m` keeps floor slabs flat against the station's vertical datum (`manifest.vertical_datum`, e.g. Tokyo Peil `"TP"`).
  - `"ecef-enu"`: all three axes `(east_m, north_m, up_m)` use the pure ellipsoidal **WGS84 → ECEF → local ENU** transform matching `tileset.json`'s rigid ECEF 4×4 transform. Note that pure ellipsoidal ENU exhibits a **`~0.3 m` Earth-curvature drop at `2 km`** from `manifest.anchor` relative to `z_m - anchor.elev_m`; declaring `manifest.frame` explicitly prevents silent vertical drift between 3D floor meshes, route ribbons, and globe viewers.
- **Frame-Specific Conversion Pipeline:** Converting between a user's `(lon, lat, z_m)` and the 3D scene's `(east_m, north_m, up_m)` depends on `manifest.frame` (zero PROJ required; see [backend-provider-contract.md](backend-provider-contract.md)):
  - For **`"station-local-tp"`** *(default)*: compute horizontal `(east_m, north_m)` via the closed-form **WGS84 → ECEF → ENU** transform anchored at `manifest.anchor` (sub-millimetre horizontal precision matching `tileset.json`), and compute vertical **`up_m = z_m - anchor.elev_m`**.
  - For **`"ecef-enu"`**: compute all three axes **`(east_m, north_m, up_m)`** via the ellipsoidal **WGS84 → ECEF → ENU** transform anchored at `manifest.anchor`.

## 3. Shared Identity Across 2D, 3D, and Routing

Every feature carries the **same stable IMDF UUID**:
- `level_id` links `imdf/level.geojson`, `manifest.floors[].level_id`, `3d/floors/<short>.glb`, and `network/graph.json` nodes. For complex multi-operator hubs with mezzanines and split basements (e.g. `M2F` vs `2F`, or differing operator floor labels), `manifest.floors[]` optionally carries `display_order` (explicit vertical sort tie-breaker when floors share an `ordinal`, while sorting primarily by `z_m`) and `external_codes` (operator-specific display/wire floor codes mapped to the canonical level).
- `unit_id` links `imdf/unit.geojson`, glTF feature IDs (`EXT_mesh_features` / per-unit node metadata in `.glb`), and `network/graph.json` edge/node `unit_id`.
- `edges[].asset_id` (and deterministic `edges[].key` hash) binds walking-graph connectors (elevators, escalators, stairs, fare gates) to a **stable IMDF unit/opening UUID that survives package re-exports**, allowing live outage overlays (`overlay.json`) to mask broken elevators or closed gates deterministically without fragile numeric `edge.id` coupling.
- `poi_id` / `amenity_id` links `imdf/amenity.geojson` and `network/poi_index.json` (which stores the pre-snapped `(edge_id, offset_t, nearest_node_id)`).
- `manifest.portals[]` optionally declares boundary portals (`id`, `level_id`, `lon`, `lat`, `z_m`, `target_station_id?`, `name?`) to stitch adjacent station packages across shared concourses or underground passages.

Result: tapping a unit in 3D, tapping a polygon in 2D, or picking a search result resolves to the exact same record with zero spatial lookup at tap time.

## 4. 3D Aesthetics & Lightweight Mesh Rules

Architectural station meshes (`3d/floors/*.glb`, `3d/circulation.glb`, `3d/context.glb`) are strictly generated by Kanizu's architectural massing pipeline (never raw un-simplified BIM meshes). Optional pre-vetted low-poly repeating props (emitted as `3d/props.glb` or shared instanced nodes validated by `kanizu-3d::massing::audit`) may be authored externally (e.g., Blender) under the strict `150–400` triangle, zero-texture, vertex-colored `TRIANGLES` budget below:
- **Pure `TRIANGLES` primitives** (no `LINES` primitives; wall top-cap hairlines emitted as thin unlit triangle strips).
- **Zero bitmap textures** (calibrated daylight vertex colors across matte paper, metal, opaque floor contact-AO, edge, and guarded glass buckets).
- **Mandatory 3D quality invariants:** zero fabricated furniture, solid matte-white elevator enclosures (no glass), zero rail/wall collisions, consistent co-bank stair slopes + persisted user `StairAssembly` / `StairOverride` fixes, slab-supported guard railings only, and symmetrical bidirectional ticket gates.
- **Per-floor split (`floors/*.glb` + `circulation.glb`):** Enables instant floor toggling, soloing, exploded-floor vertical spacing (`1.0×–2.5×`), and upper-slab ghosting without rebuilding meshes.
- **Compression & glTF extensions:** `KHR_mesh_quantization` required; `EXT_meshopt_compression` recommended. When `EXT_mesh_gpu_instancing` is present, it **MUST** be declared in `extensionsUsed` and (following Khronos's specification recommendation) included in `extensionsRequired`.

### Optional Low-Poly Instanced Prop Asset Pack (`EXT_mesh_gpu_instancing`)

For identical repeating fixed-size station props, `.knznav` supports an optional low-poly shared-mesh glTF asset pack rendered via **`EXT_mesh_gpu_instancing`** (or shared glTF mesh references):
- **Covered repeating props:** Ticket gate cabinet, ticket vending machine, modular coin-locker bay, platform bench, hanging signboard, and stylized train car.
- **Strict mobile budget:** **`~150–400` triangles** and **`+3–10 KB` per shared mesh**, built to the same visual rules (calibrated vertex colors matching `Palette::StaNavi`, zero bitmap textures, pure `TRIANGLES`). Instancing across placements keeps hundreds of gates or coin-locker bays to a single instanced GPU draw call and negligible package overhead.
- **Procedural architectural boundary:** All variable / parametric station geometry (walls, floor slabs, platforms, stairs, escalators, elevator shafts, and notched alcoves) remains **100% procedural from `kanizu-3d`**.
- **Optional bundling:** Canonical prop meshes can either be embedded once in `.knznav` (emitted as `3d/props.glb` or shared instanced nodes using `EXT_mesh_gpu_instancing`, validated by `kanizu-3d::massing::audit`) or shipped in the `Sta.Navi` app binary (analogous to canonical facility icons).

## 5. Size Targets & Export Budget Gate

### Typical Package Size Targets

| Station Scale | 3D Tiles 1.1 (`.glb`) | 2D IMDF (deflated) | Network + POIs | Total `.knznav` |
|---|---:|---:|---:|---:|
| Local / Commuter | `80 – 200 KB` | `40 – 120 KB` | `20 – 60 KB` | **`~200 – 450 KB`** |
| Major Interchange | `350 – 700 KB` | `150 – 350 KB` | `60 – 150 KB` | **`~0.7 – 1.3 MB`** |
| Mega-Hub | `1.0 – 2.2 MB` | `0.5 – 1.2 MB` | `150 – 350 KB` | **`~1.8 – 3.8 MB`** |

### Mandatory Export Size & Triangle Budget Gate (Enforced in `kanizu`)

A single un-simplified Revit family (curved truss, MEP unit, dense railing) can silently add 500k triangles and blow up a 2 MB package to 30+ MB. Every `.knznav` export runs a pre-flight budget check:

1. **Massing-only default:** Navigation packages build `3d/` strictly from Kanizu's clean massing pipeline; raw high-poly Revit meshes are excluded unless explicitly opted in.
2. **Per-object triangle cap (default warning/blocker: `5,000` triangles):** Flags any single unit, fixture, or imported family exceeding the cap.
3. **Per-floor `.glb` cap (default: `5 MB`) & total package cap (default: `10 MB`):** Flags oversized floor tiles before export completes.
4. **Texture guard:** Flags any embedded raster texture (navigation massing is vertex-colored; optional texture cap if ever enabled).
5. **Actionable diagnostics:** Lists top offending objects sorted by triangle count / KB with `(feature_id, floor, triangles, bytes)` and 1-click **Jump to feature**, **Replace with simplified massing**, or **Exclude from package**, plus a clean `3D / IMDF / Network / Assets / Total` size breakdown.
