# kanizu-nav

Native 2D/3D indoor station navigation app plans, prototypes, and package contract for stations authored and exported by [**`dmalmq/kanizu`**](https://github.com/dmalmq/kanizu). The user-facing native iOS/Android application is **`Sta.Navi` (ステナビ)**, while this repository remains `kanizu-nav` and the package format remains `.knznav`.

## Overview

`kanizu` handles station authoring, GIS/CAD/Illustrator/Revit conversion, 3D architectural massing, multi-flight stair modeling, and indoor walking-network synthesis. `kanizu-nav` defines the **downstream consumer side**:

1. **The `.knznav` Package Specification** ([docs/knznav-package-spec.md](docs/knznav-package-spec.md)) — a single self-contained, versioned ZIP archive combining standard 2D **IMDF**, lightweight **3D Tiles 1.1** (per-floor quantized `.glb`), a routing-ready **indoor walking graph** + pre-snapped **POI index**, and **icon sprites**, keeping even a mega-hub station around **`~1.8–3.8 MB`** with zero PROJ dependency on mobile.
2. **The Kanizu Export Contract** ([docs/kanizu-export-contract.md](docs/kanizu-export-contract.md)) — exact mapping from `dmalmq/kanizu` crates (`kanizu-core`, `kanizu-3d`, `kanizu-netgen`) into `.knznav`, including the **Export Size & Triangle Budget Gate** that prevents high-poly raw Revit meshes from bloating mobile packages.
3. **Native App Architecture & Prototype Roadmap** ([docs/native-app-architecture.md](docs/native-app-architecture.md)) — shared Rust routing/package core (UniFFI + WASM), iOS/Android/Web-PWA 2D↔3D rendering strategy, indoor positioning alignment, and our weekend interactive UI prototype plan.
4. **JSON Schemas** ([schemas/](schemas/)) — `manifest.v1.schema.json` and `graph.v1.schema.json` shared between the Kanizu exporter and native app loaders.
5. **Dual-Source Backend & Provider Contract** ([docs/backend-provider-contract.md](docs/backend-provider-contract.md)) — unified `NavigationDataProvider` adapter boundary supporting offline `.knznav` packages (`KnzNavOfflineProvider`), the swappable online `v0200` station-guide API (`StationGuideApiProvider`), Hybrid Mode, and future `vNext` backends without changing UI or 3D rendering code.
6. **Architecture Decision Records & Delivery Roadmap** ([docs/architecture-decisions.md](docs/architecture-decisions.md)) — locked Sta.Navi ADRs covering thin native/web UI over shared Rust core (`< 6 MB` FFI), platform-owned I/O & CJK text shaping, unified `wgpu` 2D/3D renderer (`knz-scene` split + Week-4 kill gate), CDN-first strangler gateway, safety-first barrier-free routing & tiered positioning, and the 6-block phased delivery plan.
7. **Interactive Web Prototype** ([apps/web/README.md](apps/web/README.md)) — mobile-first bilingual `Sta.Navi` (ステナビ) prototype with thumb-zone bottom search bar, Kanizu `Palette::StaNavi` daylight 2D/3D maquette, `.knznav` v1.0/v1.1 drop-in loader with Zod validation, and live step-free outage rerouting.

## Design Principles

- **Open standards inside:** Every payload inside `.knznav` is an open format (IMDF GeoJSON, glTF 2.0 / 3D Tiles 1.1, JSON/PMTiles, PNG/SVG) — zero proprietary runtime lock-in.
- **One UUID across 2D, 3D, and Routing:** Tapping a room in 3D, tapping a polygon in 2D, or searching a facility resolves to the exact same IMDF `unit_id` / `amenity_id` and `level_id`.
- **Fastest & Step-Free routing first:** Every edge encodes `step_free`, `fare_gate`, `one_way`, `connector`, and `via` multi-flight stair-landing polylines so barrier-free (`バリアフリー`) routing is a first-class native filter.
- **Offline-first & instant load:** Binary `.glb` / `.pmtiles` entries are stored uncompressed (`STORE`) inside the ZIP for direct `mmap` on iOS/Android and HTTP Range requests on web, with SHA-256 checksums for reliable caching and delta updates.

## Local Test Data & Privacy

Local `.knznav` bundles exported from `kanizu` for development and testing belong in `local-data/`, which is gitignored along with all `*.knznav` files outside `fixtures/synthetic/`.
Never commit real client or station names, proprietary CAD/BIM/station assets, staging or private API URLs, or credentials to this repository.
Only synthetic, anonymized fixtures belong under version control (`fixtures/synthetic/`).
