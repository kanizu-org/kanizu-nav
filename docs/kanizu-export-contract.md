# Kanizu → `kanizu-nav` Export Contract

This document maps how [**`dmalmq/kanizu`**](https://github.com/dmalmq/kanizu) produces `.knznav` packages and enforces quality, attribution, and versioning guarantees.

## 1. Source Mapping Inside `dmalmq/kanizu`

| `.knznav` Component | Authoring Source in `dmalmq/kanizu` | Notes |
|---|---|---|
| `manifest.json` | `kanizu-core::session::Plan`, `kanizu-core::delivery::provenance` | Station ID, bilingual names, floor TP elevations (`Ordinal` → `z_m`), ENU anchor, SHA-256 per entry, source attributions (`出典`). |
| `imdf/*.geojson` | `kanizu-core::export::imdf` | Standard Apple IMDF 1.0 export in WGS84 (`EPSG:4326`), preserving exact IMDF UUIDs (`level_id`, `unit_id`, `opening_id`, `amenity_id`). |
| `imdf/map.pmtiles` *(optional)* | Future MVT baker over IMDF GeoJSON | Optional pre-baked vector tiles so MapLibre Native renders 2D instantly on older phones. |
| `3d/tileset.json` + `floors/*.glb` + `circulation.glb` | `kanizu-core::export::massing` → `kanizu-3d::massing` + `kanizu-3d::writer` | Per-floor quantized glTF 2.0 (`KHR_mesh_quantization`, strictly `TRIANGLES`), honoring `Plan::verticals` (`StairOverride` & branching `StairAssembly`), tracks (`tracks.rs`), tactile strips (`platform_edge.rs`), and all 6 3D QA rules. |
| `3d/context.glb` *(optional)* | `kanizu-core::background` + `kanizu-3d` | Lightweight surrounding PLATEAU/GSI buildings & water context around the station footprint. |
| `network/graph.json` | `kanizu-core::network` (`Network`, `Node`, `Edge`, `Connector`) | Exports WGS84 nodes + edges including `via` multi-flight stair-landing polylines, `cost_m`, `step_free`, `one_way`, `fare_gate` / paid-zone flags, and `stair_assembly_id`. |
| `network/poi_index.json` | `kanizu-core::network::snap_poi` + IMDF `amenity` / `Facility_Merge` | Pre-snapped POI coordinates, edge/node bindings, localized names (`ja`, `en`), category, and `icon_id`. |
| `assets/` | `kanizu-core::layer_file::facility_icons` | Embedded StaNavi facility pictograms packed into a single sprite atlas (or omitted when the app bundles the canonical icon set). |

## 2. Pre-Export Verification Checklist (Kanizu Delivery Gate)

Before `kanizu` emits a `.knznav` archive (via desktop **Export → 3D Navigation Package…** or `kanizu-cli export-nav`):

1. **Topology & Routing QA (`kanizu-core::network::topology` + `accept.rs`):**
   - Zero unresolved `FareLeak` or `ThroughWall` blockers on walkable edges;
   - Every `poi_index.json` entry resolves to a reachable graph node/edge;
   - Saved acceptance routes (`Platform → Exit`, both `Fastest` and `StepFree`) pass when configured.
2. **3D Massing Audit (`kanizu-3d::massing::audit`):**
   - Zero non-triangle primitives, zero undeclared glTF extensions (`KHR_materials_unlit` / `KHR_mesh_quantization` declared cleanly);
   - All 6 mandatory 3D aesthetic & structural checks pass (zero unsupported floating guards, zero glass elevator shafts, zero unresolved flipped stairs).
3. **Export Size & Triangle Budget Gate:**
   - Per-object triangle count `<= 5,000` (configurable), per-floor `.glb <= 5 MB`, total archive `<= 10 MB`, zero unexpected large raster textures;
   - Offenders reported with feature IDs & jump-to-map links before export completes.
4. **License & Attribution Hygiene:**
   - Default background/public context stays **100% ODbL-free** (GSI `基盤地図情報` / `optimal_bvmap-v1` + MLIT PLATEAU / N02; zero OSM data unless explicitly opted in).
   - Every data source credit (`出典`) is written into `manifest.json::credits` so native apps display required attributions cleanly.

## 3. Versioning & Compatibility Policy

- `manifest.json::schema_version` follows `"1.0"` semantic compatibility:
  - Additive optional fields stay in `1.x` (native readers ignore unknown keys).
  - Breaking layout/field changes bump major (`"2.0"`).
- Each `.knznav` carries `content_hash` (SHA-256 of canonical member hashes) so a backend CDN or app updater can check station freshness in one tiny index JSON (`catalog.json`) and download only stations that actually changed.
