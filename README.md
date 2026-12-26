# kanizu-nav

Native 2D/3D indoor station navigation architecture, Rust workspace, web prototypes, and package contract for stations authored and exported by [**`dmalmq/kanizu`**](https://github.com/dmalmq/kanizu). The user-facing native iOS/Android application is **`Sta.Navi` (ステナビ)**, while this repository remains `kanizu-nav` and the package format remains `.knznav`.

## Internal builds

Target PRs at `main`. Linux CI runs automatically on pull requests and pushes to `main`. A push
never publishes a store release. Run the Android APK or iOS workflow (or CI on demand) manually
on `main` with `source_commit` set to the full SHA of a tested main commit. Each job verifies
that commit and records it in its summary. Leave the input blank for an ordinary run on the
selected branch. Android and iOS previews are internal artifacts. Store distribution requires a
separate signing and release process.

## Overview

`kanizu` handles station authoring, GIS/CAD/Illustrator/Revit conversion, 3D architectural massing, multi-flight stair modeling, and indoor walking-network synthesis. `kanizu-nav` implements the **downstream consumer side**:

1. **The `.knznav` Package Specification** ([docs/knznav-package-spec.md](docs/knznav-package-spec.md)) — a single self-contained, versioned ZIP archive combining standard 2D **IMDF**, lightweight **3D Tiles 1.1** (per-floor quantized `.glb`), a routing-ready **indoor walking graph** + pre-snapped **POI index**, and **icon sprites**, keeping even a mega-hub station around **`~1.8–3.8 MB`** with zero PROJ dependency on mobile.
2. **The Kanizu Export Contract** ([docs/kanizu-export-contract.md](docs/kanizu-export-contract.md)) — exact mapping from `dmalmq/kanizu` crates (`kanizu-core`, `kanizu-3d`, `kanizu-netgen`) into `.knznav`, including the **Export Size & Triangle Budget Gate** that prevents high-poly raw Revit meshes from bloating mobile packages.
3. **Architecture Decision Records & Delivery Roadmap** ([docs/architecture-decisions.md](docs/architecture-decisions.md)) — locked Sta.Navi ADRs covering thin native/web UI over shared Rust core (`< 6 MB` FFI), platform-owned I/O & CJK text shaping, unified `wgpu` 2D/3D renderer (`knz-scene` split + Week-4 kill gate), CDN-first strangler gateway, safety-first barrier-free routing & tiered positioning, and the 6-block phased delivery plan. *(Supersedes the earlier overview in [docs/native-app-architecture.md](docs/native-app-architecture.md).)*
4. **Dual-Source Backend & Provider Contract** ([docs/backend-provider-contract.md](docs/backend-provider-contract.md)) — unified `NavigationDataProvider` adapter boundary supporting offline `.knznav` packages (`KnzNavOfflineProvider`), the swappable online `v0200` station-guide API (`StationGuideApiProvider`), Hybrid Mode, and future `vNext` backends without changing UI or 3D rendering code.
5. **JSON Schemas** ([schemas/](schemas/)) — all 4 versioned v1 schemas shared between the Kanizu exporter and downstream loaders:
   - [`manifest.v1.schema.json`](schemas/manifest.v1.schema.json)
   - [`graph.v1.schema.json`](schemas/graph.v1.schema.json)
   - [`circulation-spec.v1.schema.json`](schemas/circulation-spec.v1.schema.json)
   - [`instances.v1.schema.json`](schemas/instances.v1.schema.json)
6. **Rust Workspace** ([crates/README.md](crates/README.md)) — 7 workspace crates separating the client crates from the server gateway:
   - `knz-core` — `.knznav` reader, CSR graph + overlay mask + A* router, bilingual POI search, guidance, and route tracking
   - `knz-nav` — active navigation state machine: turn-by-turn progress, banners and cues, rerouting and arrival, on top of `knz-core`
   - `knz-scene` — pure-Rust GPU-agnostic scene graph, meshopt/GLB decoder, parametric circulation & prop instances, camera, CPU BVH picking, and label occlusion
   - `knz-render` — unified `wgpu` 2D/3D maquette renderer (Metal / Vulkan / GLES3 / WebGL2 downlevel)
   - `knz-position` — tiered indoor positioning engine (Tier 0 manual/QR anchors, Tier 1 train-piston-hardened barometer + topology-locked HMM, Tier 2 radio fusion)
   - `knz-ffi` — single combined client FFI library (C ABI, UniFFI, wasm-bindgen)
   - `nav-gateway` ([crates/nav-gateway/README.md](crates/nav-gateway/README.md)) — `axum` strangler gateway, 2D Helmert alignment + floor/`rflag`-locked snap fallback, signed CDN artifact publisher, and hash-chained audit log
7. **Web Applications (`apps/`)** — 3 TypeScript web applications:
   - [`apps/web`](apps/web/README.md) — evolved mobile-first bilingual `Sta.Navi` (ステナビ) prototype (`React` + `@base-ui/react` over the shared Rust core and renderer, `knz-ffi` compiled to WebAssembly: `.knznav` packages, live step-free outage rerouting, and Store Pages)
   - [`apps/web-baseline`](apps/web-baseline/README.md) — design-faithful baseline interactive prototype (`React` + Three.js 2D/3D maquette and `.knznav` loader)
   - [`apps/ops-console`](apps/ops-console/README.md) — Next.js Ops Console for `nav-gateway` rollouts, Helmert alignment review, emergency facility overrides, and audit log inspection
8. **Android shell (`apps/android`)** — [Block 6 gate B6.0](apps/android/README.md): Kotlin + Jetpack Compose over `knz-ffi` (C ABI, feature `render`) through a thin JNI shim; the Native/Android leg of the Block 6 shell comparison.
9. **iOS shell (`apps/ios`)** — [Block 6 gate B6.1](apps/ios/README.md): SwiftUI over the same `knz-ffi` C ABI (feature `render`); the Native/iOS leg of the comparison.

## Design Principles

- **Open standards inside:** Every payload inside `.knznav` is an open format (IMDF GeoJSON, glTF 2.0 / 3D Tiles 1.1, JSON/PMTiles, PNG/SVG) — zero proprietary runtime lock-in.
- **One UUID across 2D, 3D, and Routing:** Tapping a room in 3D, tapping a polygon in 2D, or searching a facility resolves to the exact same IMDF `unit_id` / `amenity_id` and `level_id`.
- **Fastest & Step-Free routing first:** Every edge encodes `step_free`, `fare_gate`, `one_way`, `connector`, and `via` multi-flight stair-landing polylines so step-free (`段差なし`) routing is a first-class native filter.
- **Offline-first & instant load:** Binary `.glb` / `.pmtiles` entries are stored uncompressed (`STORE`) inside the ZIP for direct `mmap` on iOS/Android and HTTP Range requests on web, with SHA-256 checksums for reliable caching and delta updates.

## Local Test Data & Privacy

Local `.knznav` bundles exported from `kanizu` for development and testing belong in `local-data/`, which is gitignored along with all `*.knznav` files.
Never commit real client or station names, proprietary CAD/BIM/station assets, staging or private API URLs, or credentials to this repository.
All synthetic test stations and sample `.knznav` fixtures are generated directly in code (e.g., `knz-core`'s `testkit` / `knz_fixture` in Rust which `apps/web` opens too, and the `Sakuramachi Central` fixture in `apps/web-baseline`).
