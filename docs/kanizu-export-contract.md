# Kanizu → `kanizu-nav` Export Contract

This document maps how [**`dmalmq/kanizu`**](https://github.com/dmalmq/kanizu) produces `.knznav` packages and enforces quality, attribution, and versioning guarantees.

## 1. Source Mapping Inside `dmalmq/kanizu`

| `.knznav` Component | Authoring Source in `dmalmq/kanizu` | Notes |
|---|---|---|
| `manifest.json` | `kanizu-core::session::Plan`, `kanizu-core::delivery::provenance` | Station ID, bilingual names, floor TP elevations (`Ordinal` → `z_m`, optional `display_order` & `external_codes`), ENU anchor, `frame` / `vertical_datum`, optional `portals`, `content_hash` (required in `1.1+`), `v1.2` `mesh_encoding`, `asset_catalog_version` (required when `entries.prop_instances` is set), explicit `entries` (`circulation_spec`, `circulation_fallback_glb`, `prop_instances`, `context_glb`), SHA-256 per entry, source attributions (`出典`). |
| `imdf/*.geojson` | `kanizu-core::export::imdf` | Standard Apple IMDF 1.0 export in WGS84 (`EPSG:4326`), preserving exact IMDF UUIDs (`level_id`, `unit_id`, `opening_id`, `amenity_id`). |
| `imdf/map.pmtiles` *(optional)* | Future MVT baker over IMDF GeoJSON | Optional pre-baked vector tiles (`STORE`, 64-byte aligned) so MapLibre Native renders 2D instantly on older phones. |
| `3d/tileset.json` + `floors/*.glb` | `kanizu-core::export::massing` → `kanizu-3d::massing` + `kanizu-3d::writer` | **Layer C (`v1.2`):** Per-floor glTF 2.0 (`KHR_mesh_quantization` + `EXT_meshopt_compression`, 20-byte 4-byte-aligned interleaved vertex stride `POS i16×3+pad2` / `NORM i8×3+pad1` / `COL u8×4` / `FID u16+pad2` per glTF 2.0 §3.6.2.4 & `wgpu`, `<= 65,535`-vertex `IDX16` primitive chunks, strictly `TRIANGLES`, `STORE` 64-byte aligned), honoring tracks (`tracks.rs`), tactile strips (`platform_edge.rs`), and all 6 3D QA rules. |
| `3d/circulation_spec.json` *(v1.2+)* + `3d/circulation_fallback.glb` *(optional)* | `kanizu-core::export::massing` → `Plan::verticals` (`StairOverride` & `StairAssembly`) | **Layer B (`v1.2`):** Parametric `DEFLATE`-compressed spec (`~100–250 KB` vs `~30 MiB` baked GLB) for stairs, escalators, elevators, and ramps locked to `coordinate_frame: "local_z_up_m"` (`vec2` = `[+East, +North]` m, `z*` = `+Up` m, `door_sides` = outward horizontal `[dx, dy]` unit vectors; clients map to glTF Y-up via `(x, z, -y)`), enabling automatic per-floor cutaway segment synthesis in `knz-scene`. Optional tiny `circulation_fallback.glb` (`STORE`, 64-byte aligned) is emitted only for irregular non-parametric circulation polygons. Legacy `3d/circulation.glb` remains supported for `v1.0`/`v1.1` compatibility. |
| `3d/instances.json` *(v1.2+ optional)* | `kanizu-core::export::massing` → fixture/prop classifier | **Layer A (`v1.2`):** `DEFLATE`-compressed per-instance transforms (`gltf_y_up_m` recommended; `yaw_rad` CCW around `+Y` with `0` facing `+X` East) referencing the locked 15-ID app-bundled `stanavi-props-v1` catalog for 1-draw-call GPU instancing. |
| `3d/context.glb` *(optional)* | `kanizu-core::background` + `kanizu-3d` | Lightweight surrounding PLATEAU/GSI buildings, tracks, and water context around the station footprint (declared in `entries.context_glb`, `STORE`, 64-byte aligned, Layer C encoded in `v1.2`). |
| `network/graph.json` | `kanizu-core::network` (`Network`, `Node`, `Edge`, `Connector`) | Exports WGS84 nodes + edges including `via` multi-flight stair-landing polylines, `cost_m`, `step_free`, `one_way`, `fare_gate` / `paid_zone`, `stair_assembly_id`, and `v1.1+` attributes (`asset_id` required on **100% of vertical connector & fare-gate edges**, `key`, `reversible`, `fare_zone_id`, `indoor`, `width_m`, `door_hint`). |
| `network/poi_index.json` | `kanizu-core::network::snap_poi` + IMDF `amenity` / `Facility_Merge` | Pre-snapped POI coordinates, edge/node bindings, localized names (`ja`, `en`), category, and `icon_id`. |
| `assets/` | `kanizu-core::layer_file::facility_icons` | Embedded StaNavi facility pictograms packed into a single sprite atlas (or omitted when the app bundles the canonical icon set). |

## 2. Pre-Export Verification Checklist (Kanizu Delivery Gate)

Before `kanizu` emits a `.knznav` archive (via desktop **Export → 3D Navigation Package…** or `kanizu-cli export-nav`):

1. **Topology & Routing QA (`kanizu-core::network::topology` + `accept.rs`):**
   - Zero unresolved `FareLeak` or `ThroughWall` blockers on walkable edges;
   - Every `poi_index.json` entry resolves to a reachable graph node/edge;
   - Saved acceptance routes (`Platform → Exit`, both `Fastest` and `StepFree`) pass when configured.
2. **3D Massing Audit (`kanizu-3d::massing::audit`):**
   - Zero non-triangle primitives, zero undeclared glTF extensions (`KHR_materials_unlit`, `KHR_mesh_quantization`, `EXT_meshopt_compression` for Layer C, and—when embedded instanced props are used—`EXT_mesh_gpu_instancing` declared cleanly per glTF extension rules);
   - Layer C verification (`v1.2`): 20-byte 4-byte-aligned interleaved vertex stride (`POS i16×3+pad2` @ 0, `NORM i8×3+pad1` @ 8, `COL u8×4` @ 12, `FID u16+pad2` @ 16; glTF 2.0 §3.6.2.4 / `glTF-Validator` compliant), `<= 65,535`-vertex `IDX16` primitive chunks, and accurate `manifest.mesh_encoding` metadata (`vertex_stride_bytes: 20`);
   - Layer B & A verification (`v1.2`): every parametric circulation element validates against `circulation-spec.v1.schema.json` (with `circulation_fallback.glb` emitted only for irregular polygons), and every prop placement in `instances.json` uses a valid locked `stanavi-props-v1` `catalog_id` (while optional embedded prop meshes remain validated against the `150–400` triangle, zero-texture, pure-`TRIANGLES` budget);
   - All 6 mandatory 3D aesthetic & structural checks pass (zero unsupported floating guards, zero glass elevator shafts, zero unresolved flipped stairs).
3. **Export Size & Triangle Budget Gate:**
   - Per-object triangle count `<= 5,000` (configurable), zero unexpected large raster textures, and scale-aware `v1.2` bundle targets (**`~1.5–2.2 MiB`** Small Hub, **`~2.5–3.8 MiB`** Medium Hub, **`~11–15 MiB`** Mega-Hub);
   - Offenders reported with feature IDs & jump-to-map links before export completes.
4. **Package Layout & `v1.1+` / `v1.2` Integrity Check:**
   - Every `STORE` entry (including `floors/*.glb`, `circulation_fallback.glb`, `circulation.glb`, `context.glb`, `.pmtiles`, `.png`, and any other uncompressed ZIP member) must start on a **64-byte file offset boundary** (`payload_offset % 64 == 0`) via ZIP local-header extra-field padding (recommended in `1.0`, **required in `1.1+`**) for zero-copy `mmap` reads on mobile.
   - `manifest.json::content_hash` is populated (required in `1.1+`, including `1.2`), and `frame` / `vertical_datum` match the exported 3D geometry convention (`"station-local-tp"` + `"TP"` by default).
   - **Deterministic `asset_id` coverage (`100%` required in `v1.1+`):** Every vertical connector edge (`stairs`, `escalator`, `elevator`, `ramp`, `moving_walkway`) and every fare-gate edge (`fare_gate: true`) in `network/graph.json` must emit a deterministic `asset_id` (plus deterministic `key`, and `fare_zone_id` / `indoor` when authored) that matches corresponding entries in `3d/circulation_spec.json` and `3d/instances.json`.
   - When `entries.prop_instances` is present, top-level `manifest.json::asset_catalog_version` must be set and match `instances.json::asset_catalog_version`.
   - Emitted JSON artifacts validate cleanly against all 4 schemas: [schemas/manifest.v1.schema.json](../schemas/manifest.v1.schema.json), [schemas/graph.v1.schema.json](../schemas/graph.v1.schema.json), [schemas/circulation-spec.v1.schema.json](../schemas/circulation-spec.v1.schema.json), and [schemas/instances.v1.schema.json](../schemas/instances.v1.schema.json).
5. **License & Attribution Hygiene:**
   - Default background/public context stays **100% ODbL-free** (GSI `基盤地図情報` / `optimal_bvmap-v1` + MLIT PLATEAU / N02; zero OSM data unless explicitly opted in).
   - Every data source credit (`出典`) is written into `manifest.json::credits` so native apps display required attributions cleanly.

## 3. Versioning & Compatibility Policy

- `manifest.json::schema_version` and `network/graph.json::schema_version` follow `1.x` semantic compatibility (`^1\.(0|[1-9][0-9]*)$`):
  - All existing `schema_version: "1.0"` packages remain 100% valid against `manifest.v1.schema.json` and `graph.v1.schema.json`.
  - Additive optional fields stay in `1.x` (native readers ignore unknown keys).
  - **`v1.1` additions (backward-compatible):**
    - `manifest.json`: requires `content_hash` (enforced via JSON Schema `if`/`then` for `schema_version` `1.1+`); adds optional `frame`, `vertical_datum`, `portals[]`, and per-floor `display_order` & `external_codes`.
    - `network/graph.json`: adds optional per-edge `asset_id` (required by the delivery gate on **100% of vertical connector & fare-gate edges** for `v1.1+`), `key`, `reversible`, `fare_zone_id`, `indoor`, `width_m`, and `door_hint`.
    - ZIP archive: requires **64-byte alignment** (`payload_offset % 64 == 0`) on **every `STORE` entry** so quantized `int16` glTF accessors and other uncompressed buffers can be read zero-copy from `mmap` pages.
  - **`v1.2` additions (backward-compatible):**
    - `manifest.json`: retains the `1.1+` `content_hash` requirement; adds optional `entries.circulation_spec`, `entries.circulation_fallback_glb`, `entries.prop_instances` (requiring top-level `asset_catalog_version`), explicitly documents `entries.context_glb`, and adds optional `mesh_encoding` metadata (`quantized`, `meshopt_compression`, `index_16bit_chunks`, `vertex_stride_bytes`).
    - **Layer C (Priority 1):** `EXT_meshopt_compression` over 20-byte 4-byte-aligned interleaved quantized vertex streams (`glTF 2.0 §3.6.2.4` / `wgpu` aligned, near-zero pad overhead post-meshopt) + `<= 65,535`-vertex `IDX16` primitive chunking (6×–8× MB reduction) with 64-byte `STORE` alignment.
    - **Layer B (Priority 2):** `3d/circulation_spec.json` (`DEFLATE`, validated by [circulation-spec.v1.schema.json](../schemas/circulation-spec.v1.schema.json)) + optional tiny `3d/circulation_fallback.glb` (`STORE`, 64-byte aligned), delivering a 100×–200× circulation payload cut and native per-floor cutaway segment synthesis in `knz-scene` while preserving reader compatibility with legacy `3d/circulation.glb`.
    - **Layer A (Priority 3):** `3d/instances.json` (`DEFLATE`, validated by [instances.v1.schema.json](../schemas/instances.v1.schema.json)) in `gltf_y_up_m` referencing the app-bundled `stanavi-props-v1` 15-ID catalog for 1-draw-call GPU instancing.
  - Breaking layout/field changes bump major (`"2.0"`).
- Each `.knznav` carries `content_hash` (SHA-256 of canonical member hashes; optional in `1.0`, required in `1.1+`) so a backend CDN or app updater can check station freshness in one tiny index JSON (`catalog.json`) and download only stations that actually changed.
