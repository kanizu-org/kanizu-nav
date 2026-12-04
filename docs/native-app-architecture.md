# Native 3D Navigation App Architecture & Prototype Plan

## 1. Shared Rust Core + Native UI Shell

To avoid duplicating routing, spatial indexing, and `.knznav` parsing across iOS, Android, and Web, share one small, zero-GDAL, zero-PROJ Rust library (`kanizu-nav-core`):

- **Responsibilities of `kanizu-nav-core`:**
  - Open `.knznav` directly from disk (`mmap` / ZIP central directory) without extracting files;
  - Verify `manifest.json` version & optional SHA-256 integrity;
  - Parse `network/graph.json` and `network/poi_index.json` into compact in-memory adjacency lists + bilingual (`ja`/`en`) prefix/fuzzy POI search;
  - Run sub-millisecond A* routing with profile filters: **Fastest**, **Step-Free / Wheelchair** (`step_free == true`, avoiding stairs/escalators), **Avoid Escalators**, and **Avoid Fare Gates** (staying paid or unpaid);
  - Generate structured bilingual turn-by-turn guidance (`"Take the U-turn stairs up to 2F via the mid-landing"`, `"Pass through South Ticket Gate"`, `"Elevator to B1F"`);
  - Convert live user `(lon, lat, floor_id)` to local 3D ENU `(x, y, z)` and snap to nearest walkable edge/node.
- **Bindings:**
  - **iOS (Swift / SwiftUI):** `UniFFI` static XCFramework.
  - **Android (Kotlin / Jetpack Compose):** `UniFFI` JNI `.so` libraries.
  - **Web / PWA Prototype:** `wasm-bindgen` (or direct TypeScript loader against the exact same `.knznav` ZIP during rapid prototyping).

## 2. 2D + 3D Map Rendering Strategy

| Layer | iOS / Android Native | Web / Mobile PWA Prototype |
|---|---|---|
| **2D Basemap & IMDF** | MapLibre Native (`imdf/*.geojson` or `map.pmtiles`) | MapLibre GL JS / Canvas 2D |
| **3D Station & Cutaway** | Metal / SceneKit / RealityKit (iOS), Filament / Vulkan (Android), or unified `wgpu` renderer loading `3d/floors/*.glb` + `circulation.glb` directly | Three.js / WebGL loading `3d/floors/*.glb` + `circulation.glb` directly |
| **Route Ribbon** | 3D extruded/glowing tube following `edge.via` polylines across floors + animated chevrons | Three.js `TubeGeometry` with animated dash/arrow shader |
| **Floor Controls** | Smooth floor switcher, **2D ↔ 3D tilt**, **Exploded floor cutaway** (`1.0×–2.2×`) for multi-level route overview, auto-fade slabs above the active floor | Identical controls driven by the same floor table in `manifest.json` |

## 3. Weekend Interactive Prototype Plan (Fenrir Figma UI + Real Kanizu Station)

Before writing native Swift/Kotlin shells, validate the end-to-end UX with a **mobile-first interactive prototype** implementing the Fenrir Figma design over one real Kanizu-exported station package:

1. **Milestone P0 — Package Loader:** Export one real major station from `kanizu` into the `.knznav` layout (`manifest.json`, `imdf/`, quantized `3d/floors/*.glb` + `circulation.glb`, `network/graph.json`, `poi_index.json`).
2. **Milestone P1 — Fenrir UI Shell:** Implement the Fenrir Figma visual language (search bar, POI category chips, floor pill switcher, route bottom sheet, step-free toggle, Japanese + English) in a mobile-viewport PWA so it can be tested directly on an iPhone/Android phone.
3. **Milestone P2 — Live 2D ↔ 3D Navigation:** Orbit/tilt between 2D plan and sunlit Arena 15 3D station cutaway, tap any unit/POI (shared UUID), compute live **Fastest** vs **Step-Free** routes across floors, animate the 3D route through ticket gates, elevators, and multi-flight stair landings, and step through turn-by-turn cards with automatic floor switching & upper-slab fade.

## 4. Open Decisions Before Native SDK v1

1. **Multi-station packaging:** One `.knznav` per station + tiny `catalog.json` index (recommended for on-demand downloads) vs a regional SQLite pack for 100+ offline stations.
2. **Indoor positioning inputs:** CoreLocation / iBeacon / Wi-Fi RTT / VPS provider interface feeding `(lon, lat, floor_id, heading_deg, accuracy_m)` into `kanizu-nav-core`'s map-matcher.
3. **Live transit & barrier-free status hooks:** Optional real-time overlay for elevator out-of-service alerts (dynamically marking an elevator edge disabled in `kanizu-nav-core` and immediately re-routing!).
