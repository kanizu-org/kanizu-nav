# Sta.Navi Architecture Decision Records (ADRs)

This document locks the core architectural decisions for **Sta.Navi (ステナビ)** (`kanizu-nav`), covering the client SDK layering, Rust/platform ownership boundary, 2D/3D rendering engine and kill gate, CDN-first strangler backend, safety-first barrier-free routing & indoor positioning, and the 6-block phased delivery roadmap.

> **Related specifications:**
> - [`.knznav` Package Specification](knznav-package-spec.md)
> - [Kanizu → `kanizu-nav` Export Contract](kanizu-export-contract.md)
> - [Dual-Source Backend & Provider Contract](backend-provider-contract.md)
> - [Native App Architecture (Historical Overview)](native-app-architecture.md) *(superseded by this document)*

---

## Summary Table

| ID | Decision | Status | Primary Gate / Invariant |
|---|---|---|---|
| **ADR-01** | Thin Native UI (`SwiftUI` + `Jetpack Compose`) + `React/TS` Web (`@base-ui/react` + CSS Tokens) over Shared Rust Core | **Accepted** | Linked `knz-ffi` library: core `<= 2.0 MB`, core + renderer `< 6.0 MB` (`< 15 MB` iOS App Clip ready) |
| **ADR-02** | Platform Owns I/O & CJK Text Shaping; Rust Owns Compute | **Accepted** | Sync `< 5 ms` FFI (no `tokio` on mobile); `Arc`-pinned immutable `<sha256>.knznav` |
| **ADR-03** | Unified Rust `wgpu` 2D/3D Indoor Renderer (`knz-scene` Split + Week-4 Kill Gate) | **Accepted** | `>= 50 fps p50`, `<= 25 ms p95`, `< 800 ms` cold open on mid-range Android; Plan B = Metal + Filament |
| **ADR-04** | CDN-Served Static Snapshots & `v0200 → vNext` Strangler Gateway | **Accepted** | `< 1 m` RMS Helmert CI gate; zero per-user location upload; survives upstream API downtime |
| **ADR-05** | Safety-First Barrier-Free Routing & Tiered Positioning | **Accepted** | Never silently route wheelchair users onto stairs (`StepFreeBlockedByOutage`); `> 10 min` stale badge |
| **ADR-06** | 6-Block Phased Delivery & Arena Plan | **Accepted** | Incremental delivery across Blocks 1–6 with hard validation gates between blocks |

---

## ADR-01 — Thin Native UI (`SwiftUI` + `Jetpack Compose`) + `React/TS` Web (`@base-ui/react` + CSS Tokens) over Shared Rust Core

### Context
Sta.Navi must ship as both a polished standalone commuter app and an embeddable navigation SDK for third-party host apps (including transit apps and iOS App Clips), while also providing a fast web/mobile-PWA surface for design iteration and browser users. Re-implementing routing, spatial indexing, coordinate math, and package parsing separately in Swift, Kotlin, and TypeScript creates behavioral drift and double maintenance. Conversely, forcing a heavy cross-platform UI framework undermines native accessibility (VoiceOver, TalkBack, Dynamic Type), App Clip size limits, and host-app integration.

### Decision
- **UI Shells stay thin and idiomatic per platform:**
  - **iOS:** `SwiftUI` (native sheets, haptics, Dynamic Type, VoiceOver).
  - **Android:** `Jetpack Compose` (Material 3 sheets, TalkBack, predictive back).
  - **Web / UI Workbench (`apps/web`):** `React` + `TypeScript` using `@base-ui/react` accessible primitives styled via shared semantic CSS design tokens (surface, ink, accent, accessibility status, elevation).
- **Layered Embeddable SDK Packaging:**
  1. `KanizuNavCore` — `.knznav` package reader, local A* router, bilingual POI search, guidance generator, and positioning state machine (headless; zero UI dependencies).
  2. `KanizuNavMap` — 2D/3D interactive station map view, floor cutaway/explosion controls, route ribbon, and unit/POI picking.
  3. `KanizuNavUI` *(optional)* — turnkey search bar, floor pill switcher, route bottom sheet, step-free toggle, and turn-by-turn cards that host apps can adopt or replace with their own UI.
- **Single Combined Native Binary (`knz-ffi`):**
  - Export all Rust subsystems through one combined `knz-ffi` static library (`XCFramework` on iOS, single JNI `.so` per ABI on Android, `wasm-bindgen` module on Web) to avoid duplicate Rust standard-library / allocator overhead across crates.
  - **Hard binary size gate, two linked budgets per architecture** (amended before Block 6; see below):
    - **core** (`KanizuNavCore`: packages, routing, search, guidance, positioning) **`<= 2.0 MB`**, with or without the UniFFI scaffolding;
    - **core + renderer** (`KanizuNavCore` + `KanizuNavMap`, `knz-ffi` feature `render`) **`< 6.0 MB`**, with or without the UniFFI scaffolding.
  - Both keep the total embeddable footprint comfortably **`< 15 MB` iOS App Clip ready**; that gate is unchanged.

#### Amendment — what the size gate measures (pre-Block 6)
The gate was first written against the stripped static library (`libknz_ffi.a < 6 MB`). That number stopped meaning anything once the renderer joined the library: a static archive holds every object file of every dependency before the linker has discarded what nothing calls, so `wgpu` alone puts tens of megabytes into the archive that never reach an app. The gate now measures what a client ships — the **linked, stripped shared library** (`libknz_ffi.so`; the linked image is likewise what an iOS binary grows by) — and splits the one budget in two, so that the renderer's allowance cannot hide growth in a core that route-only hosts link without it:

| Build (`crates/knz-ffi/size-gate.sh`) | Budget, linked and stripped |
|---|---|
| core (`c-abi`) | `<= 2.0 MB` |
| core + `uniffi` | `<= 2.0 MB` |
| core + `render` | `< 6.0 MB` |
| core + `render` + `uniffi` | `< 6.0 MB` |

The script prints the stripped static-archive size beside each result for information only. The renderer is an opt-in Cargo feature of the same `knz-ffi` crate, not a second library: one binary, one copy of the Rust runtime and of `knz-core`, as decided above.

#### Amendment — the web map as one module per backend (Block 6, Q2)
The browser map first shipped as one `wasm-bindgen` module with both of wgpu's browser backends, WebGPU and WebGL2, chosen at run time, under one budget (`<= 1.0 MB` brotli). Every browser then downloaded both backends and used one. The map now ships as **two modules**, `web-gpu` and `web-gl` builds of the same `knz-ffi` crate. The page probes `navigator.gpu.requestAdapter()` and fetches only the module it will draw with. When a WebGPU attach fails at run time, the page frees what it made on the WebGPU module, fetches the WebGL2 module and opens the package again there (`crates/knz-ffi/web/knz-web.js`). The core-only module (`wasm`: packages, routing, search, positioning, no map) is unchanged. Each module keeps its own copy of the Rust runtime and of `knz-core`, but a page loads one map module, or two only after a failed WebGPU attach.

| Module (`crates/knz-ffi/wasm-size-gate.sh`) | Features | Budget, `.wasm` after `wasm-opt`, brotli quality 11 |
|---|---|---|
| core | `wasm` | `<= 400 000` bytes |
| WebGPU map | `web-gpu` | `<= 650 000` bytes |
| WebGL2 map | `web-gl` | `<= 1 100 000` bytes |

The WebGL2 module is the larger one: it carries wgpu-core, naga's shader translation and the GLES backend, where the WebGPU module hands that work to the browser. Each limit can be overridden for one run (`KNZ_WASM_CORE_LIMIT_BYTES`, `KNZ_WASM_WEBGPU_LIMIT_BYTES`, `KNZ_WASM_WEBGL2_LIMIT_BYTES`).

#### Amendment — trains in the same library, under their own budgets (Stage 0)
Trains (`knz-ffi` feature `transit`) are an opt-in feature of the same crate: one native library and one web module with them in it, not a second module beside the first. A build without the feature keeps every budget above, unchanged. A build with it has its own:

| Build with `transit` | Budget |
|---|---|
| native core, with or without `uniffi` | `<= 2 550 000` bytes |
| native core + `render`, with or without `uniffi` | `< 6 550 000` bytes |
| web core (`wasm`) | `<= 520 000` bytes, brotli |
| web map, WebGPU (`web-gpu`) | `<= 770 000` bytes, brotli |
| web map, WebGL2 (`web-gl`) | `<= 1 220 000` bytes, brotli |

`size-gate.sh transit` and `wasm-size-gate.sh transit` check them.

### Consequences
- Host apps can adopt only `KanizuNavCore` or `KanizuNavCore` + `KanizuNavMap` without pulling in opinionated UI components.
- All routing rules, barrier-free invariants, and coordinate transforms execute identically across iOS, Android, and Web.
- Binary size budgets are enforced continuously in CI on release builds (`lto = true`, `codegen-units = 1`, `opt-level = "z"` where appropriate: `wgpu` and `naga`, which are large and off the per-frame path).

---

## ADR-02 — Platform Owns I/O & CJK Text Shaping; Rust Owns Compute

### Context
Embedding an async runtime (`tokio`), TLS stack, HTTP client, and HarfBuzz/FreeType font stack inside a mobile Rust library bloats binary size, duplicates OS certificate stores and proxy settings, breaks platform power management, and degrades CJK typography and Dynamic Type scaling. Meanwhile, memory-mapped `.knznav` files on iOS can trigger background `SIGBUS` crashes if file protection revokes access while the device locks or if files are overwritten in place during an active trip.

### Decision
- **Sync, Pure-Compute Rust FFI (`< 5 ms` call budget):**
  - **No `tokio` runtime on mobile.** Rust exposes fast synchronous compute APIs (routing, POI prefix/fuzzy search, map matching, scene state calculation, picking) completing within `< 5 ms` on target mobile CPUs; any slower work (initial package index load) runs on a caller-owned platform background queue.
- **Platform Owns All Network & Disk I/O:**
  - **iOS:** `URLSession` (honors system proxy, ATS, background downloads, and low-data mode).
  - **Android:** `OkHttp` (honors system trust store, connection pooling, and metered-network controls).
  - **Web:** `fetch` + Cache API / IndexedDB.
- **Platform Owns CJK Text Shaping & Accessibility Typography:**
  - **iOS:** `CoreText` / `SwiftUI` (exact Japanese/English line-breaking, ruby/vertical metrics, Dynamic Type scaling).
  - **Android:** `StaticLayout` / Compose text layout.
  - **Web:** Browser `Canvas` / DOM text layout.
  - Rust returns structured label anchors, priority tiers, and localized strings; the platform rasterizes glyphs into a dynamic label atlas or renders native overlay labels.
- **Crash-Safe Immutable Package Storage & Active-Trip Pinning:**
  - Downloaded packages are written atomically to immutable content-addressed filenames: `<sha256>.knznav` (verified against `manifest.content_hash`). Never mutate or truncate an open `.knznav` file in place.
  - **iOS File Protection:** Store `.knznav` archives with `NSFileProtectionCompleteUntilFirstUserAuthentication` so backgrounded `mmap` pages remain readable after screen lock, preventing background `SIGBUS` crashes.
  - **Active-Trip `Arc` Pinning & Generation/Revision Fencing:** While a navigation session is active, the open package `mmap` handle is pinned via `Arc` in Rust. Package updates load into a new generation and swap atomically at session boundaries; every async/callback state emission carries a monotonic `(package_generation, overlay_revision)` fence so stale callbacks or out-of-order overlay refreshes are silently dropped.

### Consequences
- Dramatically smaller mobile binaries and zero TLS/cert maintenance burden.
- Crisp Japanese/English typography respecting OS font scaling and accessibility settings.
- Safe zero-copy `mmap` reads (paired with `v1.1` 64-byte `STORE` alignment) with zero `SIGBUS` or mid-trip corruption hazards.

---

## ADR-03 — Unified Rust `wgpu` 2D/3D Indoor Renderer (`knz-scene` Split + Week-4 Kill Gate)

### Context
Maintaining two completely separate 3D rendering stacks (Metal/SceneKit on iOS and Filament/Vulkan on Android) plus a third WebGL/Three.js stack risks visual divergence across platforms for sunlit architectural shading, floor cutaways, upper-slab ghosting, and multi-floor route ribbons. However, cross-platform GPU abstraction carries real risk on mid-range Android drivers (Vulkan driver bugs, cold pipeline compile times).

### Decision
- **Strict `knz-scene` / `knz-render` Split:**
  - `knz-scene` (pure Rust, GPU-agnostic) owns camera state, floor visibility & explosion offsets, slab opacity transitions, route ribbon geometry generation, unit highlight state, and a **CPU BVH spatial index for `< 1 ms` tap/pick queries** (avoiding GPU readback stalls).
  - `knz-render` implements the unified Rust `wgpu` 2D/3D renderer consuming `knz-scene` frame snapshots across Metal (iOS), Vulkan (Android 12+), **`GLES3` fallback (Android pre-12 / blocklisted Vulkan drivers)**, and WebGPU/WebGL2 (Web).
- **Sunlit Architectural Maquette Aesthetic (`Palette::StaNavi`):**
  - Calibrated daylight vertex-colored massing (paper-matte surfaces, soft contact AO, crisp wall top-cap hairlines, zero bitmap textures on station architecture).
  - **Depth-prepass single-layer ghosting:** Upper floors above the active floor render via a depth prepass followed by single-layer translucent shading so overlapping interior walls do not produce muddy double-blended artifacts.
  - **2-pass mezzanine x-ray route ribbon:** Route ribbons render in two passes (occluded subtle x-ray pass behind slabs + full-contrast visible pass) so commuters always see where a multi-floor path dives beneath a mezzanine or rises through a stairwell.
- **`.knznav` v1.2 Three-Layer Geometry & Asset Pipeline (Layers C → B → A):**
  - **Layer C (Priority 1 — 6×–8× MB reduction):** `knz-render` decodes `EXT_meshopt_compression` over 20-byte 4-byte-aligned interleaved quantized vertex streams (`POS i16×3+pad2` @ 0 / `Sint16x4` or `Snorm16x4`, `NORM i8×3+pad1` @ 8 / `Snorm8x4`, `COL u8×4` @ 12 / `Unorm8x4`, `FID u16+pad2` @ 16 / `Uint16x2` or `Uint32`; glTF 2.0 §3.6.2.4 & `wgpu` compliant with near-zero pad overhead post-meshopt) and `<= 65,535`-vertex `IDX16` primitive chunks directly from 64-byte-aligned `STORE` `mmap` pages (metadata declared in `manifest.mesh_encoding`).
  - **Layer B (Priority 2 — 100×–200× circulation cut + native 3D floor cutaways):** `knz-scene` synthesizes stair flights, escalators, solid matte-white elevator shafts, and ramps directly from `DEFLATE`-compressed `3d/circulation_spec.json` (`~100–250 KB` vs `~30 MiB` baked GLB) plus optional tiny `3d/circulation_fallback.glb` for irregular polygons, automatically generating **per-floor cutaway segments** during level switches and floor explosion (while retaining legacy `3d/circulation.glb` support for `v1.0`/`v1.1` packages).
  - **Layer A (Priority 3 — 1-draw-call GPU instancing & shared Blender prop pack):** Sequenced after Block 3's core massing spike (shipping alongside the Blender-crafted prop pack in **ADR-06**), `knz-render` renders repeating fixed-size station props from `3d/instances.json` (`gltf_y_up_m`) against the app-bundled **`stanavi-props-v1`** catalog (15 clean-room `catalog_id`s, `~150–400` triangles each, zero textures, `Palette::StaNavi` vertex colors, keyed by `manifest.asset_catalog_version`), keeping hundreds of placements to a single instanced draw call per `catalog_id`.
- **Hard Week-4 Kill Gate & Pre-Wired Plan B:**
  - At the end of Block 3 (Week-4 Renderer Spike), benchmark on representative **mid-range Android hardware** against three mandatory criteria:
    1. **`>= 50 fps p50`** during continuous 3D orbit/tilt + floor explosion with active route ribbon.
    2. **`<= 25 ms p95`** frame time (no shader/driver hitching).
    3. **`< 800 ms` cold open** from app launch to first interactive 3D frame.
  - **Plan B (Pre-Wired Escape Hatch):** If `wgpu` misses the kill gate on mid-range Android, pivot cleanly to **native Metal (iOS) + Filament (Android)** consuming the **exact same `knz-scene` scene graph, camera, CPU BVH picking index, and route mesh output** — zero rewrite of routing, UI, or scene logic.

### Consequences
- Single source of truth for station visual aesthetics and camera/floor behavior if `wgpu` passes the Week-4 gate.
- Clean, bounded risk: the `knz-scene` boundary guarantees that executing Plan B discards only the thin GPU backend, never the scene engine or UX logic.

---

## ADR-04 — CDN-Served Static Snapshots & `v0200 → vNext` Strangler Gateway

### Context
The legacy `v0200` station-guide API uses form-encoded POST requests, `EPSG:3857` string coordinates, station-defined `floor` codes alongside fare-zone `rflag` flags (paid/unpaid/operator zones), and a caller `apiUserId` credential that must never be shipped in production public mobile binaries. Furthermore, direct mobile-to-upstream fan-out creates fragile runtime coupling during station rush-hour traffic spikes or upstream maintenance windows, and server-side routing exposes user indoor coordinates over the network.

### Decision
- **Strangler Gateway Stack (`nav-gateway`):**
  - Modular **Rust (`axum`) `nav-gateway`** service backed by a pluggable `Repository` trait (shipping embedded **SQLite** and **in-memory** repositories alongside column-parity **PostgreSQL** SQL migrations in `crates/nav-gateway/migrations/` for alignment parameters, station metadata, emergency overrides, and hash-chained publish audit logs) and **zero-egress Object Storage + CDN**, accompanied by a **Next.js Ops Console** (`apps/ops-console`) for previewing alignments, managing station rollouts, and publishing emergency facility overrides.
- **Server-Side Credential Vaulting, Feature-Flagged Direct Adapter & Coordinate Normalization:**
  - **Production public apps always go through `nav-gateway`:** `apiUserId` and upstream `v0200` endpoints are vaulted strictly server-side inside `nav-gateway`, so public mobile/web app builds never talk directly to `v0200` and never embed upstream credentials.
  - **Shared Rust `v0200` adapter (`docs/backend-provider-contract.md`):** The shared Rust `StationGuideApiProvider` (`v0200`) adapter described in [backend-provider-contract.md](backend-provider-contract.md)—which also backs `nav-gateway`'s upstream ingestion—remains available to clients **only behind an explicit feature flag** for **local dev/QA** or **operator-authorized private intranet deployments** (with runtime-injected config, never enabled in public app builds).
  - During ingestion, `nav-gateway` aligns upstream `v0200` facility/store coordinates into canonical `.knznav` WGS84/ENU space using a **per-station 2D Helmert transform verified by a `< 1 m` RMS CI gate**, with a **floor- and `rflag`-locked spatial snap fallback** (matching to the nearest canonical IMDF unit or walking-graph node on the same `floor` and fare zone `rflag`—where floor comes from `floor` and `rflag` is the fare-zone flag) for legacy entries with low coordinate precision.
- **CDN-Published Immutable Artifacts:**
  - `nav-gateway` publishes four clean static/semi-static artifacts directly to Object Storage/CDN:
    1. **Immutable `<sha256>.knznav`** station packages (64-byte `STORE` aligned, long-lived `Cache-Control: immutable`).
    2. **Signed `catalog.json`** (station list, package URLs, `content_hash`, versions, bounds, cryptographic signature).
    3. **`directory.json`** (normalized bilingual stores, facilities, opening hours, categories — decoupled from `v0200` wire formats).
    4. **`overlay.json`** (short-TTL live elevator/escalator outages keyed by stable `edges[].asset_id`, fare-gate status, train operation banners, and explicit `valid_until` timestamps).
- **Resilience & Privacy by Design:**
  - Because clients consume CDN snapshots and compute routes locally in `knz-core`, **Sta.Navi survives upstream API downtime** gracefully and performs **zero per-user location uploads** during search or routing.
  - Replacing `v0200` with a future `vNext` upstream requires changing only the ingestion adapter inside `nav-gateway`; mobile clients and CDN contracts remain untouched.

### Consequences
- Horizontally scales to commuter rush-hour bursts at near-zero compute cost via CDN edge caching.
- Eliminates credential leakage in production public client builds and removes upstream latency from interactive routing.
- Keeps user indoor location strictly on-device.

---

## ADR-05 — Safety-First Barrier-Free Routing & Tiered Positioning

### Context
For wheelchair users, strollers, and travelers with heavy luggage, an inaccurate barrier-free route (e.g., routing to an out-of-service elevator or silently inserting a flight of stairs) is a high-severity safety and trust failure. Similarly, indoor positioning in railway stations faces severe challenges: no GPS underground, rapid pressure spikes caused by trains entering tunnels (the "train piston effect"), and uneven hardware availability across stations.

### Decision
- **Local A* Authority & Honest Route Labeling:**
  - On stations covered by a `.knznav` package, `knz-core`'s local A* engine is the routing authority (deterministic, offline-capable, `< 5 ms`, respecting `step_free`, `fare_zone_id`, `indoor`, `width_m`, `reversible`, and live `asset_id` outage masks—backed by the `v1.1+` exporter requirement that **100% of vertical connector & fare-gate edges** emit a deterministic `asset_id` shared with `3d/circulation_spec.json` and `3d/instances.json`).
  - Route presets use honest, unambiguous labels: **`Shortest`** (distance-minimal) vs **`Fastest`** (time-weighted including vertical connector delays and transfer penalties) — never claiming "Fastest" when optimizing pure geometric distance.
- **Safety-First Barrier-Free Invariants:**
  - **Outage Freshness Warnings (`valid_until`):** Every `overlay.json` carries a `valid_until` timestamp. If live outage data is older than **`10 minutes`** (or offline), the UI displays an explicit **stale-status warning badge** on barrier-free routes so users know elevator status is unverified.
  - **Zero Silent Stair Fallback:** When `StepFree` mode is active and all step-free paths are blocked by active elevator outages, the router **never silently falls back to stairs**. Instead, it returns a structured **`StepFreeBlockedByOutage`** result identifying the blocking `asset_id`(s) and surfaces a clear **station staff-assistance flow** (nearest staffed ticket office / intercom guidance + explicit opt-in comparison if the user chooses to inspect non-step-free alternatives).
  - **1-Tap Offline "Elevator Blocked? Reroute":** Even with zero cellular connectivity underground, any commuter can tap **"Elevator Blocked? Reroute"** on an active step to locally mask that `asset_id` in session memory and immediately recompute a step-free detour (or trigger `StepFreeBlockedByOutage` if no detour exists).
- **Tiered Indoor Positioning Rollout (`knz-position`):**
  - **Tier 0 (Zero-Infra Launch):** Manual origin selection, platform/gate quick-pick, QR/NFC sign anchor scan, and step-by-step progress scrubbing — works on 100% of stations on Day 1 with zero hardware deployment.
  - **Tier 1 (Smartphone Sensors + Station Topology):** Barometer floor-change detection hardened by a **6-second rolling median filter** (rejecting transient train-piston air-pressure waves in underground platforms) fused with pedestrian dead reckoning (PDR) inside a **topology-locked Hidden Markov Model (HMM)** constrained to the `.knznav` walking graph.
  - **Tier 2 (Radio / Venue Infrastructure):** Pluggable fusion providers for **BLE beacons, Wi-Fi RTT (802.11mc/az), and Apple Indoor Positioning** feeding the same `(lon, lat, level_id, heading_deg, accuracy_m)` observation interface into `knz-position`.

### Consequences
- Barrier-free routing earns high commuter trust through explicit staleness transparency, local detour recovery, and strict refusal to silently route wheelchairs onto stairs.
- Positioning delivers value immediately at launch (Tier 0) and upgrades seamlessly per station as barometer/HMM (Tier 1) and radio infrastructure (Tier 2) become available.

---

## ADR-06 — 6-Block Phased Delivery & Arena Plan

### Context
Delivering a full offline/online 3D station navigation platform involves independent risk areas (mobile UX ergonomics, Rust core correctness, cross-platform GPU performance on Android, legacy API alignment, sensor fusion, and native SDK packaging). Sequencing work into bounded blocks with concrete exit criteria—and using competitive multi-model arena builds where design/ergonomics matter most—prevents late integration surprises.

### Decision
Execute delivery across **6 sequential-with-overlap blocks**, locking contracts before downstream implementation:

| Block | Scope | Primary Deliverables | Exit / Validation Gate |
|---|---|---|---|
| **Block 1 — UI Workbench** | Mobile-first `React/TS` + `@base-ui/react` + CSS token prototype | Interactive search, POI chips, floor pill switcher, route bottom sheet, `Shortest`/`Fastest`/`StepFree` controls, bilingual `ja`/`en` flows, design-token parity | Multi-variant UI Arena evaluation against real `.knznav` synthetic/local fixtures; token spec frozen |
| **Block 2 — `knz-core`** | Shared Rust package loader, graph router, POI search, FFI | Zero-copy 64-byte aligned `mmap` reader, `v1.0`/`v1.1`/`v1.2` manifest, graph, `circulation_spec.json`, and `instances.json` parsers, local A* (`StepFreeBlockedByOutage`, deterministic `asset_id` masking, `fare_zone_id`, `indoor`), UniFFI + WASM bindings | Schema conformance tests across all 4 `v1` schemas, golden route & barrier-free safety test suite, `< 5 ms` FFI latency, `< 6 MB` staticlib budget check |
| **Block 3 — `wgpu` Renderer Spike** | `knz-scene` + `knz-render` 2D/3D maquette renderer | `Palette::StaNavi` shading, Layer C (`EXT_meshopt_compression` + 20-byte 4-byte-aligned stride + `IDX16` chunks), Layer B (`knz-scene` parametric `circulation_spec.json` synthesis + native per-floor cutaway segments), depth-prepass single-layer ghosting, 2-pass mezzanine x-ray route ribbon, CPU BVH `< 1 ms` picking, Android `GLES3` fallback | **Week-4 Kill Gate** on mid-range Android (`>= 50 fps p50`, `<= 25 ms p95`, `< 800 ms` cold open); Go on `wgpu` or execute Plan B (Metal + Filament on `knz-scene`) |
| **Block 4 — `nav-gateway`** | Rust `axum` strangler gateway + CDN pipeline + Ops Console | Server-side `apiUserId` vaulting, SQLite/in-memory `Repository` + PostgreSQL SQL migrations, per-station 2D Helmert alignment + floor- and `rflag`-locked snap fallback, signed `catalog.json`, `directory.json`, `overlay.json` (`valid_until`), Next.js Ops Console | `< 1 m` RMS Helmert CI gate, offline failover test under simulated upstream outage, zero secrets in public client bundles |
| **Block 5 — `knz-position`** | Tiered indoor positioning engine | Tier 0 manual/QR anchors, Tier 1 6-second train-piston barometer median filter + topology-locked HMM, Tier 2 BLE / Wi-Fi RTT / Apple Indoor provider trait | Recorded station walk & train-arrival pressure-spike replay benchmarks; zero false floor jumps under piston spikes |
| **Block 6 — Native iOS/Android SDK + Accessibility Shell** | Production `SwiftUI` + `Jetpack Compose` layered SDKs | `KanizuNavCore`, `KanizuNavMap`, optional `KanizuNavUI`, `NSFileProtectionCompleteUntilFirstUserAuthentication`, `Arc` trip pinning, VoiceOver/TalkBack, Dynamic Type, App Clip build | `< 15 MB` iOS App Clip verification, background lock/resume `SIGBUS` stress test, full VoiceOver/TalkBack barrier-free walkthrough |

> [!NOTE]
> **Block 6 — locked 3-way UI shell comparison.** Block 6 compares three UI shells before the production shell is chosen. All three sit on the same shared Rust core (`knz-core` through `knz-ffi`) and the same renderer (`knz-scene` + `knz-render`); only the shell differs:
> 1. **Native** — `SwiftUI` + `Jetpack Compose` (the ADR-01 baseline).
> 2. **Expo** — `React Native` + the Expo Modules API.
> 3. **NitroUI** — [`nitro-ui.com`](https://nitro-ui.com).

### Consequences
- High-risk unknowns (UI ergonomics in Block 1, Android GPU performance in Block 3, legacy coordinate alignment in Block 4) are retired early with objective, measurable gates.
- Backward-compatible schema family `v1.0`–`v1.2` (`manifest.v1.schema.json`, `graph.v1.schema.json`, `circulation-spec.v1.schema.json`, `instances.v1.schema.json`) provides the stable contract bridging `dmalmq/kanizu` authoring with all 6 downstream blocks, targeting **`~1.5–2.2 MiB`** (Small Hub), **`~2.5–3.8 MiB`** (Medium Hub), and **`~11–15 MiB`** (Mega-Hub) bundles in `v1.2`.

### Future Asset Pipeline
- **Blender-Crafted Low-Poly Instanced glTF Asset Pack (`stanavi-props-v1`, Layer A):** Post-Block 3 roadmap track to sculpt the locked 15 clean-room repeating station props (`ticket_gate_cabinet`, `ticket_gate_flapper_pair`, `ticket_machine`, `fare_adjuster`, `coin_locker_bay_s`, `coin_locker_bay_m`, `coin_locker_bay_l`, `coin_locker_kiosk`, `psd_module_5m`, `column_round`, `column_square`, `bench`, `signboard_hanging`, `train_car_commuter`, `train_car_express`) cleanly to the **`~150–400` triangle** / **`+3–10 KB` per shared mesh** budget using calibrated `Palette::StaNavi` vertex colors (zero bitmap textures, pure `TRIANGLES`), bundled in the app and driven by `3d/instances.json` (`gltf_y_up_m`) for 1-draw-call GPU instancing while variable station architecture remains 100% procedural in `kanizu-3d` and `knz-scene`.
- **Blender MCP Authoring & Stakeholder Visuals Workflow:** Use a future **Blender MCP** workflow to author, budget-validate, and export the `stanavi-props-v1` asset pack as well as render Cycles/Eevee stakeholder visuals from the same canonical station scenes.
