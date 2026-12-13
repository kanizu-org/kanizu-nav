# `.knznav` 3D Navigation Package Specification (v1.0 – v1.2)

A `.knznav` file is a **standard ZIP archive** bundling a single station's 2D map, lightweight 3D station geometry, routing-ready indoor walking network, pre-snapped POIs, and icon assets for offline-first native apps (iOS, Android, Desktop, Web).

## 1. Archive Layout & Compression Rules

To support zero-copy `mmap` on mobile and HTTP `Range` streaming on web:
- **JSON / GeoJSON / SVG entries:** `DEFLATE` compressed.
- **Binary entries (`.glb`, `.pmtiles`, `.png`):** **`STORE` (uncompressed)** so native loaders can read byte ranges directly without extracting the archive to disk.
- **64-byte alignment for `STORE` entries:** Every `STORE` entry's payload **must start on a 64-byte file offset boundary** (`payload_offset % 64 == 0`), achieved by padding the ZIP local file header's `extra` field (the same technique used by Android `zipalign`, extended to 64-byte cache-line alignment). This is **recommended in `schema_version: "1.0"` and required in `"1.1+"`** so quantized `int16` glTF 2.0 accessors and binary buffers can be read zero-copy directly from `mmap` pages without alignment faults or intermediate copies on ARM64 / x86_64.

```text
<station_slug>.knznav
├── manifest.json                 # Package metadata, anchor, floor table, mesh_encoding, asset_catalog_version, checksums, credits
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
│   └── map.pmtiles               # Optional pre-baked MVT for instant 60 fps 2D rendering (STORE, 64B aligned)
├── 3d/                           # 3D Tiles 1.1 referencing glTF 2.0 .glb directly (no legacy .b3dm)
│   ├── tileset.json              # Root tileset with ECEF transform + per-floor bounding boxes (DEFLATE)
│   ├── floors/
│   │   ├── B1F.glb               # Quantized + meshopt per-floor GLB (<= 65,535-vtx IDX16 chunks, STORE, 64B aligned)
│   │   ├── 1F.glb
│   │   └── 2F.glb
│   ├── circulation_spec.json     # v1.2+: Parametric stairs, escalators, elevators, ramps (DEFLATE, ~100-250 KB)
│   ├── circulation_fallback.glb  # v1.2+ optional: Tiny GLB only for irregular non-parametric circulation (STORE, 64B aligned)
│   ├── circulation.glb           # Legacy v1.0/v1.1: Pre-baked circulation GLB (STORE, 64B aligned; superseded in v1.2)
│   ├── instances.json            # v1.2+ optional: Instanced prop transforms in gltf_y_up_m (DEFLATE; requires asset_catalog_version)
│   └── context.glb               # Optional tracks, tactile strips, surrounding background massing (entries.context_glb, STORE, 64B aligned)
├── network/                      # Routing-ready graph & search index
│   ├── graph.json                # Nodes + edges with cost, step_free, fare_gate, deterministic asset_id, via polylines
│   └── poi_index.json            # Pre-snapped searchable POIs bound to graph edges/nodes
└── assets/                       # Optional station icon atlas (omitted if shipped in app binary)
    ├── icons.json
    └── sprite.png                # STORE, 64B aligned
```

All `v1.2` manifest and archive additions are strictly additive and backward-compatible under [manifest.v1.schema.json](../schemas/manifest.v1.schema.json): existing `v1.0` and `v1.1` packages remain 100% valid, and `v1.2` readers fall back gracefully to `entries.circulation_glb` when `entries.circulation_spec` is absent.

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
  - **Schema 1.4 floor metadata:** `building_id` names the `manifest.buildings[]` entry a level belongs to. Several levels may share one `glb_path`: that mesh is one storey, and it belongs to every building its levels name. Readers compare the complete building sets, not the first level's: storeys that share a building are stacked, however close their `z_m`, and storeys of disjoint buildings within 1.5 m align as sibling wings. `elevation_source` records how `z_m` was found: `surveyed` (also read from `measured` and `blueprint`), `source_network` (from the altitudes of the source network's links), or `estimated`. An absent or unrecognised value reads as unknown. Only `estimated` widens positioning height gates. The provenance never moves geometry.
- `unit_id` links `imdf/unit.geojson`, glTF feature IDs (`EXT_mesh_features` / per-unit node metadata in `.glb`), and `network/graph.json` edge/node `unit_id`.
- `edges[].asset_id` (and deterministic `edges[].key` hash) binds walking-graph connectors (elevators, escalators, stairs, ramps, moving walkways, and fare gates) to a **stable deterministic identifier that survives package re-exports**. **Mandatory in `v1.1+`:** **100% of vertical connector edges** (`connector != null`) **and fare-gate edges** (`fare_gate == true`) must emit a deterministic `asset_id`. In `v1.2`, this same `asset_id` unifies routing outage masking (`overlay.json`), parametric circulation assets (`3d/circulation_spec.json`), and interactive instanced props (`3d/instances.json`, e.g. ticket gate cabinets/flappers) without fragile numeric `edge.id` coupling.
- `poi_id` / `amenity_id` links `imdf/amenity.geojson` and `network/poi_index.json` (which stores the pre-snapped `(edge_id, offset_t, nearest_node_id)`).
- `manifest.portals[]` optionally declares boundary portals (`id`, `level_id`, `lon`, `lat`, `z_m`, `target_station_id?`, `name?`) to stitch adjacent station packages across shared concourses or underground passages.

Result: tapping a unit in 3D, tapping a polygon in 2D, or picking a search result resolves to the exact same record with zero spatial lookup at tap time.

## 4. 3D Aesthetics, Lightweight Mesh Rules & `.knznav` v1.2 Three-Layer Optimization

Architectural station meshes (`3d/floors/*.glb`, `3d/context.glb`, optional `3d/circulation_fallback.glb`, and legacy `3d/circulation.glb`) are strictly generated by Kanizu's architectural massing pipeline (never raw un-simplified BIM meshes). Repeating fixed-size station props are placed via `3d/instances.json` against the app-bundled `stanavi-props-v1` catalog (or optional embedded `EXT_mesh_gpu_instancing` nodes), authored externally (e.g., Blender) under the strict `150–400` triangle, zero-texture, vertex-colored `TRIANGLES` budget below:
- **Pure `TRIANGLES` primitives** (no `LINES` primitives; wall top-cap hairlines emitted as thin unlit triangle strips).
- **Zero bitmap textures** (calibrated daylight vertex colors across matte paper, metal, opaque floor contact-AO, edge, and guarded glass buckets).
- **Mandatory 3D quality invariants:** zero fabricated furniture, solid matte-white elevator enclosures (no glass), zero rail/wall collisions, consistent co-bank stair slopes + persisted user `StairAssembly` / `StairOverride` fixes, slab-supported guard railings only, and symmetrical bidirectional ticket gates.
- **Per-floor split (`floors/*.glb` + `circulation_spec.json` / legacy `circulation.glb`):** Enables instant floor toggling, soloing, exploded-floor vertical spacing (`1.0×–2.5×`), and upper-slab ghosting without rebuilding floor meshes.
- **Compression & glTF extensions:** `KHR_mesh_quantization` required; `EXT_meshopt_compression` recommended (standard in `v1.2`). When `EXT_mesh_gpu_instancing` is present inside a GLB, it **MUST** be declared in `extensionsUsed` and (following Khronos's specification recommendation) included in `extensionsRequired`.

### `.knznav` v1.2 Three-Layer Optimization Architecture

To keep even complex multi-level mega-hubs compact for instant mobile downloads and zero-copy `mmap` loading, `v1.2` introduces three additive, independently adoptable optimization layers (prioritized C → B → A):

#### Layer C (Priority 1 — 6×–8× MB Reduction): Meshopt Compression & 16-Bit Primitive Chunking
- **`EXT_meshopt_compression` over 20-byte 4-byte-aligned interleaved quantized streams:** Floor and context GLBs pack every vertex into a **20-byte 4-byte-aligned interleaved stride** (`bufferView.byteStride = 20`):
  - Offset `0`: `POSITION` — `VEC3 SHORT` (`i16 × 3` + 2-byte zero pad = **8 bytes**, glTF `byteOffset: 0`, `wgpu::VertexFormat::Sint16x4` / `Snorm16x4`, quantized via `KHR_mesh_quantization`)
  - Offset `8`: `NORMAL` — `VEC3 BYTE` (`i8 × 3` + 1-byte zero pad = **4 bytes**, glTF `byteOffset: 8`, `wgpu::VertexFormat::Snorm8x4`)
  - Offset `12`: `COLOR_0` — `VEC4 UNSIGNED_BYTE` (`u8 × 4` = **4 bytes**, glTF `byteOffset: 12`, `wgpu::VertexFormat::Unorm8x4`)
  - Offset `16`: `_FEATURE_ID_0` — `SCALAR UNSIGNED_SHORT` (`u16` + 2-byte zero pad = **4 bytes**, glTF `byteOffset: 16`, `wgpu::VertexFormat::Uint16x2` / `Uint32`)
  - Every accessor satisfies glTF 2.0 §3.6.2.4 (`accessor.byteOffset % 4 == 0` and `bufferView.byteStride % 4 == 0`), passing Khronos `glTF-Validator` and direct `wgpu` vertex buffer binding, while `EXT_meshopt_compression` compresses the constant zero-pad lanes to near-zero overhead on disk.
- **`<= 65,535`-vertex primitive chunking (`IDX16`):** Large floor meshes are partitioned into primitives of at most `65,535` vertices so index buffers stay 16-bit (`UNSIGNED_SHORT`), eliminating the ~20% `IDX32` (`UNSIGNED_INT`) overhead.
- **64-byte `STORE` alignment:** Preserves zero-copy `mmap` buffer reads on ARM64 / x86_64.
- **Manifest metadata (`manifest.mesh_encoding`):** Declares encoding flags for client pre-flight and telemetry:
  ```json
  "mesh_encoding": {
    "quantized": true,
    "meshopt_compression": true,
    "index_16bit_chunks": true,
    "vertex_stride_bytes": 20
  }
  ```

#### Layer B (Priority 2 — 100×–200× Circulation Cut + Native 3D Floor Cutaways): Parametric Circulation (`3d/circulation_spec.json`)
- **Parametric replacement for baked `circulation.glb`:** Replaces heavy pre-baked circulation geometry (`~30 MiB` on mega-hubs) with compact `DEFLATE`-compressed `3d/circulation_spec.json` (`~100–250 KB`, declared via `entries.circulation_spec` and validated against [circulation-spec.v1.schema.json](../schemas/circulation-spec.v1.schema.json)).
- **Schema coverage (`schema_version: 1`, locked `coordinate_frame: "local_z_up_m"`):** All `vec2` coordinates are `[x, y] = [+East, +North]` in metres relative to the tile origin (`manifest.anchor`) and all vertical scalars (`z0`/`z1`/`z_m`/`z_min`/`z_max`) are `+Up` in metres, matching `kanizu-3d`'s 2.5D footprints/OBBs with zero North/South sign-flip ambiguity; clients transform to glTF 2.0 right-handed Y-up via `(x, z, -y)`:
  - `stairs[]`: `{ asset_id, unit_id?, kind: "straight"|"l"|"u"|"t"|"assembly"|"irregular", from_floor, to_floor, runs: [{ obb: { center, u, v, hu, hv }, z0, z1, steps, suppress_pos_v?, suppress_neg_v?, has_center_rail? }], landings: [{ ring, z_m, branch_floor? }], outline_ring? }`
  - `escalators[]`: `{ asset_id, unit_id?, from_floor, to_floor, obb, z0, z1, direction: "up"|"down"|"reversible", suppress_pos_v?, suppress_neg_v? }`
  - `elevators[]`: `{ asset_id, unit_id?, footprint_ring, z_min, z_max, stops: [{ floor_ordinal, level_id?, z_m, door_sides }] }` (where `door_sides` are outward horizontal unit vectors `[dx, dy]` in `local_z_up_m`)
  - `ramps[]`: `{ asset_id, unit_id?, from_floor, to_floor, obb, z0, z1, suppress_pos_v?, suppress_neg_v? }`
- **Automatic per-floor cutaway segment generation in `knz-scene`:** Because `knz-scene` synthesizes stair flights, escalators, solid matte-white elevator shafts, and ramps directly from parametric spans (`from_floor`/`to_floor`, `z0`/`z1`, `stops[]`), it slices circulation geometry cleanly per active floor band and exploded-floor offset at runtime.
- **Minimal irregular fallback (`entries.circulation_fallback_glb`):** Emitted (`STORE`, 64-byte aligned) **only** when a station contains irregular non-parametric circulation polygons (`kind: "irregular"`) that cannot be reconstructed cleanly from OBB runs.

#### Layer A (Priority 3 — 1-Draw-Call GPU Instancing & Shared Blender Prop Pack): `3d/instances.json` + `stanavi-props-v1`
- **App-bundled shared prop catalog (`manifest.asset_catalog_version`):** Fixed-size repeating station props are authored once (e.g. Blender) to the strict **`~150–400` triangles** and **`+3–10 KB` per shared mesh** budget (calibrated `Palette::StaNavi` vertex colors, zero bitmap textures, pure `TRIANGLES`) and bundled inside the `Sta.Navi` app binary (analogous to canonical facility icons).
- **Per-station placement manifest (`entries.prop_instances` → `3d/instances.json`, `DEFLATE`):** Validated against [instances.v1.schema.json](../schemas/instances.v1.schema.json). Whenever `entries.prop_instances` is present, top-level `manifest.asset_catalog_version` **is required** and must match `instances.json::asset_catalog_version`.
- **Direct glTF alignment (`coordinate_frame: "gltf_y_up_m"` recommended):** Stores `{ catalog_id, floor_ordinal, level_id, position: [x, y, z], yaw_rad, scale?, unit_id?, asset_id?, variant? }` directly in `3d/floors/*.glb`'s metric Y-up frame (`+X` East, `+Y` Up, `-Z` North; `yaw_rad` is CCW around `+Y` up with `0` facing `+X` East) to avoid a second frame conversion at load time. Hundreds of identical placements collapse to a single GPU instanced draw call per `catalog_id`.
- **Locked `stanavi-props-v1` clean-room `catalog_id` set (15 IDs):**
  - Fare & Ticketing: `ticket_gate_cabinet`, `ticket_gate_flapper_pair`, `ticket_machine`, `fare_adjuster`
  - Lockers: `coin_locker_bay_s`, `coin_locker_bay_m`, `coin_locker_bay_l`, `coin_locker_kiosk`
  - Platforms & Structure: `psd_module_5m`, `column_round`, `column_square`, `bench`, `signboard_hanging`
  - Rolling Stock: `train_car_commuter`, `train_car_express`
- **Procedural architectural boundary:** All variable / parametric station geometry (walls, floor slabs, platforms, stairs, escalators, elevator shafts, ramps, and notched alcoves) remains **100% procedural** (`kanizu-3d` massing + `knz-scene` Layer B synthesis). Optional embedded `EXT_mesh_gpu_instancing` GLB nodes remain supported for standalone viewers that do not bundle `stanavi-props-v1`.

## 5. Size Targets & Export Budget Gate

### Projected `.knznav` v1.2 Bundle Size Targets

With **Layer C** (`EXT_meshopt_compression` + 20-byte 4-byte-aligned stride + `IDX16` chunks), **Layer B** (`circulation_spec.json` replacing ~30 MiB baked circulation GLB), and **Layer A** (app-bundled `stanavi-props-v1` + `instances.json`), projected total `.knznav` bundle sizes across station complexity tiers are:

| Station Scale | 3D Floors + Context (Layer C) | Circulation Spec + Instances (Layers B & A) | 2D IMDF + Network + POIs (deflated) | Projected v1.2 `.knznav` Total |
|---|---:|---:|---:|---:|
| **Small Hub** | `~1.0 – 1.5 MiB` | `~60 – 140 KB` | `~0.4 – 0.6 MiB` | **`~1.5 – 2.2 MiB`** |
| **Medium Hub** | `~1.7 – 2.6 MiB` | `~120 – 220 KB` | `~0.7 – 1.0 MiB` | **`~2.5 – 3.8 MiB`** |
| **Mega-Hub** | `~8.0 – 11.5 MiB` | `~200 – 450 KB` | `~2.5 – 3.2 MiB` | **`~11 – 15 MiB`** |

> **Note:** Compact single-line local/commuter stops with minimal floor area remain even smaller (`< 1 MiB`), while multi-level mega-hubs drop from ~50–100+ MiB un-optimized exports down to the **`~11–15 MiB`** target range once Layers C, B, and A are enabled.

### Mandatory Export Size & Triangle Budget Gate (Enforced in `kanizu`)

A single un-simplified Revit family (curved truss, MEP unit, dense railing) can silently add 500k triangles and blow up a package to 50+ MiB. Every `.knznav` export runs a pre-flight budget check:

1. **Massing-only default:** Navigation packages build `3d/` strictly from Kanizu's clean massing pipeline + parametric `circulation_spec.json` + instanced `instances.json`; raw high-poly Revit meshes are excluded unless explicitly opted in.
2. **Per-object triangle cap (default warning/blocker: `5,000` triangles):** Flags any single unit, fixture, or imported family exceeding the cap.
3. **Scale-aware `.glb` & total package caps:** Flags oversized per-floor `.glb` tiles (default warning: `5 MiB` pre-meshopt / `2 MiB` post-meshopt), oversized `circulation_fallback.glb` (warns if irregular fallbacks exceed `512 KB`), and total package caps (`4 MiB` Small/Medium Hub default, `16 MiB` Mega-Hub ceiling).
4. **Texture guard:** Flags any embedded raster texture (navigation massing is vertex-colored; optional texture cap if ever enabled).
5. **Actionable diagnostics:** Lists top offending objects sorted by triangle count / KB with `(feature_id, floor, triangles, bytes)` and 1-click **Jump to feature**, **Replace with simplified massing**, or **Exclude from package**, plus a clean `3D Floors / Circulation / Instances / Context / IMDF / Network / Assets / Total` size breakdown.
