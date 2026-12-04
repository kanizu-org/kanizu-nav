# Kanizu → `kanizu-nav` Export Contract

This document maps how [**`dmalmq/kanizu`**](https://github.com/dmalmq/kanizu) produces `.knznav` packages and enforces quality, attribution, and versioning guarantees.

## 1. Source Mapping Inside `dmalmq/kanizu`

| `.knznav` Component | Authoring Source in `dmalmq/kanizu` | Notes |
|---|---|---|
| `manifest.json` | `kanizu-core::session::Plan`, `kanizu-core::delivery::provenance` | Station ID, bilingual names, floor TP elevations (`Ordinal` → `z_m`, optional `display_order` & `external_codes`), ENU anchor, `frame` / `vertical_datum`, optional `portals`, `content_hash` (required in `1.1+`), SHA-256 per entry, source attributions (`出典`). |
| `imdf/*.geojson` | `kanizu-core::export::imdf` | Standard Apple IMDF 1.0 export in WGS84 (`EPSG:4326`), preserving exact IMDF UUIDs (`level_id`, `unit_id`, `opening_id`, `amenity_id`). |
| `imdf/map.pmtiles` *(optional)* | Future MVT baker over IMDF GeoJSON | Optional pre-baked vector tiles so MapLibre Native renders 2D instantly on older phones. |
| `3d/tileset.json` + `floors/*.glb` + `circulation.glb` | `kanizu-core::export::massing` → `kanizu-3d::massing` + `kanizu-3d::writer` | Per-floor quantized glTF 2.0 (`KHR_mesh_quantization`, strictly `TRIANGLES`), honoring `Plan::verticals` (`StairOverride` & branching `StairAssembly`), tracks (`tracks.rs`), tactile strips (`platform_edge.rs`), and all 6 3D QA rules. |
| `3d/context.glb` *(optional)* | `kanizu-core::background` + `kanizu-3d` | Lightweight surrounding PLATEAU/GSI buildings & water context around the station footprint. |
| `network/graph.json` | `kanizu-core::network` (`Network`, `Node`, `Edge`, `Connector`) | Exports WGS84 nodes + edges including `via` multi-flight stair-landing polylines, `cost_m`, `step_free`, `one_way`, `fare_gate` / `paid_zone`, `stair_assembly_id`, and `v1.1` additive attributes (`asset_id`, `key`, `reversible`, `fare_zone_id`, `indoor`, `width_m`, `door_hint`). |
| `network/poi_index.json` | `kanizu-core::network::snap_poi` + IMDF `amenity` / `Facility_Merge` | Pre-snapped POI coordinates, edge/node bindings, localized names (`ja`, `en`), category, and `icon_id`. |
| `assets/` | `kanizu-core::layer_file::facility_icons` | Embedded StaNavi facility pictograms packed into a single sprite atlas (or omitted when the app bundles the canonical icon set). |

## 2. Pre-Export Verification Checklist (Kanizu Delivery Gate)

Before `kanizu` emits a `.knznav` archive (via desktop **Export → 3D Navigation Package…** or `kanizu-cli export-nav`):

1. **Topology & Routing QA (`kanizu-core::network::topology` + `accept.rs`):**
   - Zero unresolved `FareLeak` or `ThroughWall` blockers on walkable edges;
   - Every `poi_index.json` entry resolves to a reachable graph node/edge;
   - Saved acceptance routes (`Platform → Exit`, both `Fastest` and `StepFree`) pass when configured.
2. **3D Massing Audit (`kanizu-3d::massing::audit`):**
   - Zero non-triangle primitives, zero undeclared glTF extensions (`KHR_materials_unlit`, `KHR_mesh_quantization`, and—when instanced props are enabled—`EXT_mesh_gpu_instancing` declared cleanly per glTF extension rules);
   - Optional instanced prop meshes are validated by `kanizu-3d::massing::audit` against the same zero-texture, pure-`TRIANGLES`, and triangle-budget rules (`150–400` triangles per shared prop mesh);
   - All 6 mandatory 3D aesthetic & structural checks pass (zero unsupported floating guards, zero glass elevator shafts, zero unresolved flipped stairs).
3. **Export Size & Triangle Budget Gate:**
   - Per-object triangle count `<= 5,000` (configurable), per-floor `.glb <= 5 MB`, total archive `<= 10 MB`, zero unexpected large raster textures;
   - Offenders reported with feature IDs & jump-to-map links before export completes.
4. **Package Layout & `v1.1` Integrity Check:**
   - Every `STORE` entry (including `.glb`, `.pmtiles`, `.png`, and any other uncompressed ZIP member) must start on a **64-byte file offset boundary** (`payload_offset % 64 == 0`) via ZIP local-header extra-field padding (recommended in `1.0`, **required in `1.1+`**) for zero-copy `mmap` reads on mobile.
   - `manifest.json::content_hash` is populated (required in `1.1+`), and `frame` / `vertical_datum` match the exported 3D geometry convention (`"station-local-tp"` + `"TP"` by default).
   - Walking-graph connectors (elevators, escalators, stairs, fare gates) emit stable `asset_id` (and deterministic `key`), plus `fare_zone_id` and `indoor` attributes when authored in the station plan.
   - Output `manifest.json` and `network/graph.json` validate cleanly against [schemas/manifest.v1.schema.json](../schemas/manifest.v1.schema.json) and [schemas/graph.v1.schema.json](../schemas/graph.v1.schema.json).
5. **License & Attribution Hygiene:**
   - Default background/public context stays **100% ODbL-free** (GSI `基盤地図情報` / `optimal_bvmap-v1` + MLIT PLATEAU / N02; zero OSM data unless explicitly opted in).
   - Every data source credit (`出典`) is written into `manifest.json::credits` so native apps display required attributions cleanly.

## 3. Versioning & Compatibility Policy

- `manifest.json::schema_version` and `network/graph.json::schema_version` follow `1.x` semantic compatibility (`^1\.(0|[1-9][0-9]*)$`):
  - All existing `schema_version: "1.0"` packages remain 100% valid against `manifest.v1.schema.json` and `graph.v1.schema.json`.
  - Additive optional fields stay in `1.x` (native readers ignore unknown keys).
  - **`v1.1` additions (backward-compatible):**
    - `manifest.json`: requires `content_hash` (enforced via JSON Schema `if`/`then` for `schema_version` `1.1+`); adds optional `frame`, `vertical_datum`, `portals[]`, and per-floor `display_order` & `external_codes`.
    - `network/graph.json`: adds optional per-edge `asset_id`, `key`, `reversible`, `fare_zone_id`, `indoor`, `width_m`, and `door_hint`.
    - ZIP archive: requires **64-byte alignment** (`payload_offset % 64 == 0`) on **every `STORE` entry** so quantized `int16` glTF accessors and other uncompressed buffers can be read zero-copy from `mmap` pages.
  - Breaking layout/field changes bump major (`"2.0"`).
- Each `.knznav` carries `content_hash` (SHA-256 of canonical member hashes; optional in `1.0`, required in `1.1+`) so a backend CDN or app updater can check station freshness in one tiny index JSON (`catalog.json`) and download only stations that actually changed.
