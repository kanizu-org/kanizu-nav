# Dual-Source `NavigationDataProvider` & `v0200` Backend Contract

This document defines the unified **`NavigationDataProvider`** adapter boundary for `kanizu-nav` clients (iOS, Android, and Web/PWA) and specifies the swappable **`StationGuideApiProvider` (`v0200`)** online backend contract alongside offline **`.knznav`** packages.

## 1. Dual-Source `NavigationDataProvider` Architecture

To keep UI components and 2D/3D map renderers completely independent of where station data originates, all clients read facilities, stores, search results, markers, labels, routes, and live operational status exclusively through a single domain interface: **`NavigationDataProvider`**.

```text
┌──────────────────────────────────────────────────────────────────────┐
│              Native UI Shell (iOS / Android / Web PWA)               │
│     Search, Detail Sheets, Floor Picker, 2D Map, 3D Cutaway Scene    │
└──────────────────────────────────┬───────────────────────────────────┘
                                   │ Canonical domain models
                                   ▼
┌──────────────────────────────────────────────────────────────────────┐
│                   NavigationDataProvider (Boundary)                  │
└───┬──────────────────────────────┼───────────────────────────────┬───┘
    │                              │                               │
    ▼                              ▼                               ▼
┌──────────────────────┐ ┌─────────────────────────┐ ┌─────────────────────────┐
│ KnzNavOfflineProvider│ │ StationGuideApiProvider │ │  Future VNextApiProvider│
│                      │ │        (v0200)          │ │         (vNext)         │
│ • .knznav ZIP archive│ │ • 9 JSON POST endpoints │ │ • Drop-in replacement   │
│ • 3D Tiles 1.1 (.glb)│ │ • 2D XYZ raster tiles   │ │   behind same domain    │
│ • IMDF GeoJSON / MVT │ │ • Live stores & status, │ │   interface (zero UI /  │
│ • Local A* routing   │ │   live availability,    │ │   3D renderer changes)  │
│ • Pre-snapped POIs   │ │   2D & 3D server routes │ │                         │
└──────────┬───────────┘ └────────────┬────────────┘ └─────────────────────────┘
           │                          │
           └────────────┬─────────────┘
                        ▼
           ┌──────────────────────────┐
           │ HybridNavigationProvider │
           │  3D scene + offline core │
           │  + live API enrichment   │
           └──────────────────────────┘
```

### Operating Modes

1. **`KnzNavOfflineProvider` (Standalone Offline):**
   - Backed entirely by a local `.knznav` package ([knznav-package-spec.md](knznav-package-spec.md)) via `knz-core` / `knz-ffi`.
   - Supplies lightweight 3D Tiles 1.1 / quantized `.glb` floor & circulation meshes, 2D IMDF GeoJSON / PMTiles, embedded walking graph, sub-millisecond local A* routing (**Fastest** & **Step-Free**), and bilingual pre-snapped POI search with zero network requirement.
2. **`StationGuideApiProvider` (Swappable Online `v0200` REST Adapter):**
   - Implements the `v0200` station-guide HTTP API: stores, facilities, unified keyword search, rich facility/store details with opening hours, live occupancy/availability links, train operation info, map markers/labels, 2D XYZ raster tiles, and server-computed `Route/getRoute` (2D) & `Route/getRoute3d` (3D).
   - Translates all `v0200`-specific transport conventions (form encoding, `EPSG:3857` string coordinates, `rflag` codes, `time_week1..3` schedules) into canonical `kanizu-nav` domain types.
3. **Hybrid Mode (`HybridNavigationProvider` — Recommended Production Mode):**
   - `.knznav` supplies the lightweight 3D station geometry (**the online `v0200` API has no 3D geometry endpoint**) and guarantees instant startup + offline resilience.
   - `StationGuideApiProvider` enriches the experience with live store catalogs, opening hours, live occupancy/availability links, real-time train operation status, and optional server-computed 3D routes (`Route/getRoute3d`).
   - If the network is unavailable or a request times out, Hybrid Mode falls back transparently to `KnzNavOfflineProvider` for POI search, details, and local A* routing while degrading live-only overlays (train status, live availability) gracefully.

### Adapter Swap Design (`vNext` Readiness)

A future station-guide backend (`vNext` for redesigned UI/UX) plugs into the exact same `NavigationDataProvider` boundary with **no changes to UI screens, floor controls, or 2D/3D renderers**:

```ts
export interface NavigationDataProvider {
  readonly capabilities: {
    has3dScene: boolean;
    has2dRasterTiles: boolean;
    hasLiveOperationInfo: boolean;
    hasLiveOccupancy: boolean;
    supportsServer3dRouting: boolean;
  };

  getScene3dSource(): Promise<KnzNavSceneSource | null>;
  get2dRasterTileTemplate?(floorCode: string): string | null;

  getMarkers(language: Language): Promise<MapMarker[]>;
  getLabels(language: Language): Promise<MapLabel[]>;

  listStores(query: StoreQuery): Promise<StoreSummary[]>;
  listFacilities(query: FacilityQuery): Promise<FacilitySummary[]>;
  search(query: UnifiedSearchQuery): Promise<SearchResult[]>;
  getDetail(req: DetailRequest): Promise<EntityDetail | null>;

  computeRoute(req: RouteRequest): Promise<NavigationRoute>; // 2D + 3D waypoints in canonical CRS
  getOperationInfo(language: Language): Promise<OperationStatus[]>;
}
```

Adapters are selected via dependency injection at app bootstrap (`offline` | `online-v0200` | `hybrid` | `online-vNext`). All `v0200`-specific field names, enum codes, and coordinate projections remain strictly encapsulated inside `StationGuideApiProvider`.

### Runtime Configuration & Secrets Hygiene

All endpoint URLs and API credentials **must** be injected at runtime via environment variables or platform app configuration (e.g., iOS `xcconfig` / MDM config, Android `BuildConfig` / remote config, Web runtime env). They must **never** be hardcoded in source files, committed to Git, or embedded inside `.knznav` packages.

| Config Key | Required | Example Placeholder | Description |
|---|---|---|---|
| `baseUrl` | Yes (online/hybrid) | `https://api.example.invalid/station-guide/` | Base URL prefix for `v0200` JSON POST endpoints. |
| `apiUserId` | Yes (online/hybrid) | `<RUNTIME_API_USER_ID>` | Runtime caller identifier sent in the common `id` POST parameter. |
| `tileBaseUrl` | Optional | `https://tiles.example.invalid/station-guide/` | Base URL for 2D raster tiles (defaults to `baseUrl` if co-hosted). |
| `apiVersion` | Optional | `"00001"` | Protocol version sent in `api_version` (defaults to `"00001"`, the `v0200` wire value). |
| `language` | Optional | `"ja"` \| `"en"` | Default UI/API response language. |

---

## 2. Coordinate System, Floor & Identity Alignment

### 2.1 Spatial Coordinates & Vertical Datum

- **2D API payloads (`MarkerPoint/*`, `FacilityList/*`, `Route/getRoute`):** Use **Web Mercator (`EPSG:3857`)** `[x, y]` in meters. Note that several endpoints serialize coordinate components as strings (e.g. `["15500000.00", "4250000.00"]`); adapters must coerce both numbers and numeric strings. Outside-station records with `is_map_link = "t"` additionally provide WGS84 `longitude` and `latitude`.
- **3D Routing (`Route/getRoute3d`):** Returns `[x, y, z]` vertices where `x, y` are **`EPSG:3857`** and `z` is elevation in meters above **Tokyo Peil (`T.P.`)** (e.g. `6.45`). Because `.knznav`'s 3D Tiles 1.1 / `.glb` assets and `manifest.json` (`anchor.elev_m`, `floors[].z_m`) also use **Tokyo Peil (`T.P.`)**, vertical heights align directly with zero datum shift.

### 2.2 Zero-PROJ Conversion Pipeline (`EPSG:3857` ↔ `WGS84` ↔ `ECEF` ↔ Local ENU)

Consistent with `.knznav`'s zero-PROJ design ([knznav-package-spec.md](knznav-package-spec.md#2-coordinate-reference-system-zero-proj-on-mobile)), converting between `v0200` coordinates and `.knznav`'s local 3D ENU frame uses the exact closed-form **WGS84 → ECEF → local ENU** transformation — no PROJ library or JGD2011 grid files are needed on mobile or web:

> [!IMPORTANT]
> Do **not** substitute a naive fixed metres-per-degree linear tangent approximation (`Δlon * mPerDegLon`, `Δlat * mPerDegLat`) for 3D mesh or route alignment: a linear tangent approximation drifts by **~0.2–0.3 m at ~2 km** from `manifest.anchor`. Always use the exact closed-form WGS84 → ECEF → local ENU equations below so horizontal coordinates match `3d/tileset.json` to sub-millimetre precision.

1. **`EPSG:3857 (x, y)` → `WGS84 (lon, lat)`** (exact spherical Mercator inverse, `a = 6378137.0` m):
   ```ts
   const A = 6378137.0;                // WGS84 semi-major axis (m)
   const E2 = 0.006694379990141316;    // WGS84 first eccentricity squared (e² = 2f - f²)
   const B = A * Math.sqrt(1 - E2);    // WGS84 semi-minor axis (m)
   const EP2 = E2 / (1 - E2);          // WGS84 second eccentricity squared (e'²)
   const DEG_TO_RAD = Math.PI / 180;
   const RAD_TO_DEG = 180 / Math.PI;

   function epsg3857ToWgs84(x: number, y: number): { lon: number; lat: number } {
     const lon = (x / A) * RAD_TO_DEG;
     const lat = (2 * Math.atan(Math.exp(y / A)) - Math.PI / 2) * RAD_TO_DEG;
     return { lon, lat };
   }
   ```
2. **`WGS84 (lon, lat, z_tp)` → `ECEF (X, Y, Z)` → Local 3D ENU `(east_m, north_m, up_m)`** via `manifest.anchor = { lon: lon0, lat: lat0, elev_m: z0 }`:
   ```ts
   function wgs84ToEcef(lonDeg: number, latDeg: number, h: number): [number, number, number] {
     const lam = lonDeg * DEG_TO_RAD;
     const phi = latDeg * DEG_TO_RAD;
     const sinPhi = Math.sin(phi);
     const cosPhi = Math.cos(phi);
     const sinLam = Math.sin(lam);
     const cosLam = Math.cos(lam);
     const N = A / Math.sqrt(1 - E2 * sinPhi * sinPhi); // Normal radius of curvature N(φ)
     return [
       (N + h) * cosPhi * cosLam,
       (N + h) * cosPhi * sinLam,
       (N * (1 - E2) + h) * sinPhi,
     ];
   }

   function wgs84ToLocalEnu(
     lonDeg: number,
     latDeg: number,
     zTp: number,
     anchor: { lon: number; lat: number; elev_m: number },
   ): { east_m: number; north_m: number; up_m: number; up_ecef_m: number } {
     const [X, Y, Z] = wgs84ToEcef(lonDeg, latDeg, zTp);
     const [X0, Y0, Z0] = wgs84ToEcef(anchor.lon, anchor.lat, anchor.elev_m);
     const dX = X - X0;
     const dY = Y - Y0;
     const dZ = Z - Z0;

     const lam0 = anchor.lon * DEG_TO_RAD;
     const phi0 = anchor.lat * DEG_TO_RAD;
     const sinPhi0 = Math.sin(phi0);
     const cosPhi0 = Math.cos(phi0);
     const sinLam0 = Math.sin(lam0);
     const cosLam0 = Math.cos(lam0);

     const east_m    = -sinLam0 * dX + cosLam0 * dY;
     const north_m   = -sinPhi0 * cosLam0 * dX - sinPhi0 * sinLam0 * dY + cosPhi0 * dZ;
     const up_ecef_m =  cosPhi0 * cosLam0 * dX + cosPhi0 * sinLam0 * dY + sinPhi0 * dZ;

     // Station vertical alignment: T.P. elevation maps directly to local up,
     // matching Kanizu's 3D Tiles 1.1 / GLB exporter without Earth-curvature floor sag.
     const up_m = zTp - anchor.elev_m;
     return { east_m, north_m, up_m, up_ecef_m };
   }
   ```
   - **Station vertical alignment (`up_m`):** `z` (`T.P.` elevation in meters) maps directly to local up (`up_m = z - anchor.elev_m`) so floor slabs and `Route/getRoute3d` polylines align identically with Kanizu's 3D Tiles 1.1 / `.glb` exporter (for 2D-only endpoints without `z`, pass `zTp = anchor.elev_m` for horizontal projection and use the mapped floor's `manifest.floors[].z_m` for vertical placement).
3. **Inverse (3D ENU tap → `ECEF` → `WGS84` → `v0200` `EPSG:3857` request):**
   ```ts
   function localEnuToEpsg3857(
     east_m: number,
     north_m: number,
     up_m: number,
     anchor: { lon: number; lat: number; elev_m: number },
   ): { x: number; y: number; lon: number; lat: number } {
     const [X0, Y0, Z0] = wgs84ToEcef(anchor.lon, anchor.lat, anchor.elev_m);
     const lam0 = anchor.lon * DEG_TO_RAD;
     const phi0 = anchor.lat * DEG_TO_RAD;
     const sinPhi0 = Math.sin(phi0);
     const cosPhi0 = Math.cos(phi0);
     const sinLam0 = Math.sin(lam0);
     const cosLam0 = Math.cos(lam0);

     // Rotate local ENU delta back to ECEF (transpose of ENU rotation matrix)
     const dX = -sinLam0 * east_m - sinPhi0 * cosLam0 * north_m + cosPhi0 * cosLam0 * up_m;
     const dY =  cosLam0 * east_m - sinPhi0 * sinLam0 * north_m + cosPhi0 * sinLam0 * up_m;
     const dZ =                     cosPhi0 * north_m            + sinPhi0 * up_m;

     const X = X0 + dX;
     const Y = Y0 + dY;
     const Z = Z0 + dZ;

     // Closed-form Bowring ECEF -> WGS84 geodetic latitude/longitude
     const p = Math.hypot(X, Y);
     const theta = Math.atan2(Z * A, p * B);
     const sinTheta = Math.sin(theta);
     const cosTheta = Math.cos(theta);
     const phi = Math.atan2(Z + EP2 * B * sinTheta ** 3, p - E2 * A * cosTheta ** 3);
     const lam = Math.atan2(Y, X);

     const lon = lam * RAD_TO_DEG;
     const lat = phi * RAD_TO_DEG;
     const x = A * lam;
     const y = A * Math.log(Math.tan(Math.PI / 4 + phi / 2));
     return { x, y, lon, lat };
   }
   ```

### 2.3 Floor Code Mapping

`v0200` identifies floors with station-defined string codes such as `B1`, `F1`, `M2`, `F2`, `F3`, and line-specific basement codes (e.g. `B2_LINE_A`, `B4_LINE_B`), whereas `.knznav` uses `manifest.floors[].short_name` and immutable IMDF UUID `manifest.floors[].level_id`.

Adapters maintain a bidirectional, station-scoped **Floor Map** (supplied in station runtime config):

| `v0200` Floor Code (Example) | `manifest.floors[].short_name` | `manifest.floors[].level_id` | Ordinal |
|---|---|---|---|
| `F3` | `3F` | `<uuid-level-3f>` | `2` |
| `F2` | `2F` | `<uuid-level-2f>` | `1` |
| `M2` | `M2F` | `<uuid-level-m2f>` | `1` *(mezzanine)* |
| `F1` | `1F` | `<uuid-level-1f>` | `0` |
| `B1` | `B1F` | `<uuid-level-b1f>` | `-1` |
| `B2_LINE_A` | `B2F` | `<uuid-level-b2f>` | `-2` |

Any unmapped `v0200` floor code falls back to normalized string matching (e.g. `F1` ↔ `1F`, `B1` ↔ `B1F`) and is logged as a telemetry warning rather than crashing rendering.

### 2.4 Entity Identity Bridging (`symbol_id` ↔ IMDF UUIDs)

- **Crosswalk Resolution:** When operating in Hybrid Mode, the adapter resolves `v0200` `symbol_id` ↔ IMDF `unit_id` / `amenity_id` / `poi_id` using an optional station crosswalk table (`symbol_id → { unit_id?, amenity_id?, poi_id? }`).
- **Coordinate Fallback:** If an online store or facility has no crosswalk entry (e.g., a newly opened tenant not yet exported in `.knznav`), the adapter projects its `point` (`EPSG:3857` → `WGS84`) and `floor` onto the matching IMDF level to highlight the nearest unit/anchor and snap into the 3D scene.
- **Arbitrary Map Taps (`"map_click"`):** When the user taps an arbitrary walkable point on the 2D map or 3D floor slab (not tied to a known `symbol_id`), the adapter sets `symbol_id: "map_click"` together with the converted `[x, y]` coordinate and mapped `floor` code in `Route/getRoute` and `Route/getRoute3d` requests.

---

## 3. `v0200` Station-Guide API Reference

The `v0200` contract consists of **9 JSON `POST` endpoints** and **1 2D raster tile `GET` endpoint**.

### 3.1 Transport & Common Request Parameters

- **JSON Endpoints:** `POST {baseUrl}/{Controller}/{Action}`
- **Request Content-Type:** `application/x-www-form-urlencoded; charset=UTF-8`
- **Response Content-Type:** `application/json`
- **Common POST Parameters** (included on every `POST` call):

| Parameter | Type | Required | Values / Notes |
|---|---|---|---|
| `api_version` | `string` | Yes | `"00001"` — the `v0200` wire protocol version value. |
| `language` | `string` | Yes | `"ja"` \| `"en"`. |
| `id` | `string` | Yes | Runtime API user ID (`apiUserId`), injected via config. |

> [!NOTE]
> - **Nested object serialization (`start` / `goal`):** Nested object serialization inside `application/x-www-form-urlencoded` bodies must match the target server's expectation and be verified via integration tests against the runtime endpoint. The example below shows JSON-encoded `start`/`goal` values; this serialization convention is confirmed per deployment adapter.
> - **Boolean / flag wire conventions (`isBarrierfreeRoute`):** `FacilityList/getStoreList` accepts `0`/`1` (or boolean string `"true"`/`"false"`), whereas `Route/getRoute` and `Route/getRoute3d` accept boolean `true`/`false`.

#### Sanitized `application/x-www-form-urlencoded` Request Example (`Route/getRoute3d`)

Logical key/value pairs (JSON-encoded `start` and `goal`; serialization convention confirmed per deployment adapter):

```text
api_version=00001
&language=ja
&id=<RUNTIME_API_USER_ID>
&start={"floor":"F1","coordinate":[15500000.0,4250000.0],"symbol_id":"map_click"}
&goal={"floor":"B1","coordinate":[15500050.0,4250021.25],"symbol_id":"SYM_0001"}
&isBarrierfreeRoute=true
```

URL-encoded wire body:

```text
api_version=00001&language=ja&id=%3CRUNTIME_API_USER_ID%3E&start=%7B%22floor%22%3A%22F1%22%2C%22coordinate%22%3A%5B15500000.0%2C4250000.0%5D%2C%22symbol_id%22%3A%22map_click%22%7D&goal=%7B%22floor%22%3A%22B1%22%2C%22coordinate%22%3A%5B15500050.0%2C4250021.25%5D%2C%22symbol_id%22%3A%22SYM_0001%22%7D&isBarrierfreeRoute=true
```

### 3.2 Endpoint Summary

| # | Method | Path | Purpose |
|---:|---|---|---|
| 1 | `POST` | `MarkerPoint/getMarkerList` | Map pictogram markers per floor and zoom range |
| 2 | `POST` | `MarkerPoint/getLabelList` | Styled map text labels per floor and zoom range |
| 3 | `POST` | `FacilityList/getStoreList` | Store directory by genre or keyword (incl. live availability links) |
| 4 | `POST` | `FacilityList/getFacilityList` | Station facilities by category or keyword (incl. `rflag` fare zones) |
| 5 | `POST` | `FacilityList/getDetail` | Full facility/store details, description, and opening hours |
| 6 | `POST` | `FacilityList/getSearchList` | Unified normalized keyword search across stores and facilities |
| 7 | `POST` | `Route/getRoute` | 2D shortest / barrier-free indoor route (`EPSG:3857`) |
| 8 | `POST` | `Route/getRoute3d` | 3D shortest / barrier-free indoor route (`EPSG:3857` + `T.P.` `z`) |
| 9 | `POST` | `OperationInfo/getOperationInfoList` | Live train line operation status and disruption details |
| 10 | `GET` | `/{floor}/{z}/{y}/{x}.png` | 2D floor raster tiles (`z = 16..23`, XYZ coordinates) |

---

### 3.3 `POST MarkerPoint/getMarkerList`

Returns map icon markers displayed on 2D floor plans (and optionally projected onto 3D anchor sprites).

- **Request parameters:** Common POST parameters only.
- **Response:** `{ "markerPoint": MarkerPointItem[] }`

| Field | Type | Description |
|---|---|---|
| `floor` | `string` | Station floor code (e.g. `F1`, `B1`). |
| `category` | `string` | Marker category code. |
| `image` | `string` | Icon asset filename or identifier. |
| `min_zoom_level` | `number \| string` | Minimum map zoom level at which the marker is visible. |
| `max_zoom_level` | `number \| string` | Maximum map zoom level at which the marker is visible. |
| `pict_scale` | `number \| string` | Display scale multiplier for the pictogram. |
| `point` | `[string, string]` | `EPSG:3857` `[x, y]` string array. |
| `is_anchor_left` | `boolean \| string` | Whether the icon anchor aligns to the left edge. |
| `kai_tak_id` | `string` | Ticket-gate / landmark cross-reference identifier. |

---

### 3.4 `POST MarkerPoint/getLabelList`

Returns styled text labels rendered on the map.

- **Request parameters:** Common POST parameters only.
- **Response:** `{ "labels": LabelItem[] }`

| Field | Type | Description |
|---|---|---|
| `floor` | `string` | Station floor code. |
| `label` | `string` | Display text; **may contain `<br>` line breaks** (adapters must convert `<br>` to `\n` and never inject raw HTML). |
| `min_zoom_level` | `number \| string` | Minimum zoom level for visibility. |
| `max_zoom_level` | `number \| string` | Maximum zoom level for visibility. |
| `font_scale` | `number \| string` | Font size scale multiplier. |
| `font_hex_color` | `string` | Label text fill hex color (e.g. `"#222222"`). |
| `stroke_hex_color` | `string` | Label halo/outline hex color (e.g. `"#FFFFFF"`). |
| `point` | `[string \| number, string \| number]` | `EPSG:3857` `[x, y]` anchor coordinate. |
| `symbol_id` | `string` | Associated entity `symbol_id` (empty if decorative label). |
| `category` | `string` | Label category code. |

---

### 3.5 `POST FacilityList/getStoreList`

Returns station shops, restaurants, and services filtered by genre or keyword.

- **Request parameters** (plus common POST parameters):

| Parameter | Type | Required | Description |
|---|---|---|---|
| `listType` | `"genre"` \| `"keyword"` | Yes | Query mode. |
| `category` | `string` | Conditional | Top-level store category filter. |
| `genre` | `string` | Conditional | Sub-genre filter when `listType = "genre"`. |
| `keyword` | `string` | Conditional | Search keyword when `listType = "keyword"`. |
| `start` | `{ floor: string, coordinate: [number, number] }` | No | Origin in `EPSG:3857` for walking-distance calculation/sorting. |
| `isBarrierfreeRoute` | `"0"` \| `"1"` \| `"true"` \| `"false"` | No | Compute distance using barrier-free routing when `start` is supplied. Accepts `0`/`1` (or boolean string `"true"`/`"false"`), unlike `Route/getRoute` / `Route/getRoute3d` which accept boolean `true`/`false`. |

- **Response:** `{ "list": StoreItem[] }`

| Field | Type | Description |
|---|---|---|
| `symbol_id` | `string` | Unique store identifier. |
| `name` | `string` | Localized store name. |
| `category_restaurant` | `string \| boolean \| number` | Restaurant category flag/value. |
| `category_bento` | `string \| boolean \| number` | Bento / takeaway category flag/value. |
| `category_souvenir` | `string \| boolean \| number` | Souvenir category flag/value. |
| `category_shopping` | `string \| boolean \| number` | Retail / shopping category flag/value. |
| `category_service` | `string \| boolean \| number` | Service category flag/value. |
| `photo_pict` | `string` | Store photo/thumbnail asset reference. |
| `marker` | `string` | Map marker icon identifier. |
| `area_name` | `string` | Concourse / shopping zone label. |
| `area_image` | `string` | Zone badge/thumbnail asset reference. |
| `floor_detail` | `string` | Human-readable floor description. |
| `floor` | `string` | Station floor code. |
| `is_map_link` | `"t"` \| `"f"` | `"t"` indicates an outside-station record linking to an external map via WGS84 `longitude`/`latitude`. |
| `longitude` | `number \| string` | WGS84 longitude (populated when `is_map_link = "t"`). |
| `latitude` | `number \| string` | WGS84 latitude (populated when `is_map_link = "t"`). |
| `distance` | `number \| string` | Walking distance from `start` (when `start` is provided). |
| `is_show_detail` | `boolean \| string` | Whether a detail view (`FacilityList/getDetail`) is available. |
| `<availability_url_field>` | `string` | Live occupancy / availability URL (empty if unavailable). The vendor-specific wire field name is mapped in private runtime adapter configuration and is never committed in public docs. |
| `store_hp_for_list` | `string` | External store homepage URL shown in list view. |
| `point` | `[string \| number, string \| number]` | `EPSG:3857` `[x, y]` coordinate. |
| `nodeid1` | `string \| number` | Primary snapped walking-graph node ID. |
| `nodeid2` | `string \| number` | Secondary snapped walking-graph node ID (if dual-access). |

---

### 3.6 `POST FacilityList/getFacilityList`

Returns station facilities (ticket gates, platforms, lockers, restrooms, transit connections, etc.) filtered by category or keyword.

- **Request parameters** (plus common POST parameters):

| Parameter | Type | Required | Description |
|---|---|---|---|
| `listType` | `"category"` \| `"keyword"` | Yes | Query mode. |
| `category` | `string` | Conditional | Facility category enum: `mv` \| `gate` \| `home` \| `locker` \| `toilet` \| `rest` \| `bus` \| `highlight` \| `info` \| `atm` \| `hospital` \| `police`. |
| `keyword` | `string` | Conditional | Search keyword when `listType = "keyword"`. |
| `start` | `{ floor: string, coordinate: [number, number] }` | No | Origin in `EPSG:3857` for distance calculation/sorting. |
| `isBarrierfreeRoute` | `boolean` | No | Use barrier-free routing when computing distances from `start`. |

- **Response:** `{ "list": FacilityItem[] }`

| Field | Type | Description |
|---|---|---|
| `symbol_id` | `string` | Unique facility identifier. |
| `name` | `string` | Localized facility name. |
| `pict` | `string` | Facility pictogram identifier. |
| `marker` | `string` | Map marker icon identifier. |
| `floor_detail` | `string` | Human-readable floor description. |
| `kind` | `string` | Facility sub-kind / classification code. |
| `floor` | `string` | Station floor code. |
| `point` | `[string \| number, string \| number]` | `EPSG:3857` `[x, y]` coordinate. |
| `nodeid1` | `string \| number` | Primary snapped graph node ID. |
| `nodeid2` | `string \| number` | Secondary snapped graph node ID. |
| `node1_len` | `number \| string` | Offset distance to `nodeid1`. |
| `node2_len` | `number \| string` | Offset distance to `nodeid2`. |
| `rflag` | `number \| string` | Paid-zone / fare-area flag (see table below). |
| `manage_group_id` | `string` | Managing facility group identifier. |

#### `rflag` Fare-Zone Values

| `rflag` | Meaning |
|---:|---|
| `0` | Unpaid area (outside ticket gates) |
| `1` | Paid area |
| `2` | Operator A paid area |
| `3` | Operator B paid area |
| `9` | Ticket gate / boundary (accessible from either side) |
| `-1` | Unknown / unspecified |

---

### 3.7 `POST FacilityList/getDetail`

Returns full detail metadata and up to three opening-hour windows for a single facility or store.

- **Request parameters** (plus common POST parameters):

| Parameter | Type | Required | Description |
|---|---|---|---|
| `detailType` | `"facility"` \| `"store"` | Yes | Entity type being queried. |
| `param` | `string` | Yes | Target entity `symbol_id`. |
| `searchCategory` | `string` | Required if `detailType = "facility"` | Facility category enum value matching the requested entity. |

- **Response:** `{ "detailData": DetailItem[] }`

| Field | Type | Description |
|---|---|---|
| `symbol_id` | `string` | Entity identifier. |
| `name` | `string` | Localized display name. |
| `description` | `string` | Extended facility/store description. |
| `image` | `string` | Hero image reference. |
| `keyword` | `string` | Associated search keywords. |
| `pict` | `string` | Facility pictogram identifier. |
| `marker` | `string` | Map marker icon identifier. |
| `floor_detail` | `string` | Human-readable floor description. |
| `delete_flg` | `string \| number \| boolean` | Soft-deletion flag (adapters should suppress deleted records). |
| `link_hp` | `string` | External detail/homepage URL. |
| `is_map_link` | `"t"` \| `"f"` | External-map flag for outside-station locations. |
| `longitude` | `number \| string` | WGS84 longitude (when `is_map_link = "t"`). |
| `latitude` | `number \| string` | WGS84 latitude (when `is_map_link = "t"`). |
| `distance` | `number \| string` | Distance from origin (if applicable). |
| `floor` | `string` | Station floor code. |
| `point` | `[string \| number, string \| number]` | `EPSG:3857` `[x, y]` coordinate. |
| `time_week1`, `time_week2`, `time_week3` | `string` | Day-of-week schedule labels for windows 1–3 (e.g. weekdays / Sat / Sun & holidays). |
| `time_open1`, `time_open2`, `time_open3` | `string` | Opening times for windows 1–3. |
| `time_close1`, `time_close2`, `time_close3` | `string` | Closing times for windows 1–3. |

---

### 3.8 `POST FacilityList/getSearchList`

Performs a unified keyword search across both stores and station facilities.

- **Request parameters** (plus common POST parameters):

| Parameter | Type | Required | Description |
|---|---|---|---|
| `listType` | `"keyword"` | Yes | Fixed to `"keyword"`. |
| `keyword` | `string` | Yes | Query string; server performs normalization across letter case, half-width/full-width characters, and hiragana/katakana. |
| `start` | `{ coordinate: [number, number], floor: string }` | No | Origin in `EPSG:3857`. When provided, results are sorted by walking distance; otherwise sorted by name. |
| `isBarrierfreeRoute` | `boolean` | No | Use barrier-free routing when calculating distance from `start`. |

- **Response:** `{ "list": SearchListItem[] }`

  Exact raw wire fields returned per item in `list[]`:

| Field | Type | Description |
|---|---|---|
| `symbol_id` | `string` | Unique store or facility identifier. |
| `name` | `string` | Localized display name. |
| `pict` | `string` | Pictogram identifier. |
| `marker` | `string` | Map marker icon identifier. |
| `kind` | `string` | Sub-kind / classification code. |
| `floor` | `string` | Station floor code. |
| `point` | `[string \| number, string \| number]` | `EPSG:3857` `[x, y]` coordinate. |
| `is_map_link` | `"t"` \| `"f"` | `"t"` indicates an outside-station record linking to an external map via WGS84 `longitude`/`latitude`. |
| `longitude` | `number \| string` | WGS84 longitude (populated when `is_map_link = "t"`). |
| `latitude` | `number \| string` | WGS84 latitude (populated when `is_map_link = "t"`). |
| `distance` | `number \| string` | Walking distance from `start` (when `start` is provided). |
| `nodeid1` | `string \| number` | Primary snapped walking-graph node ID. |
| `nodeid2` | `string \| number` | Secondary snapped walking-graph node ID. |
| `node1_len` | `number \| string` | Offset distance to `nodeid1`. |
| `node2_len` | `number \| string` | Offset distance to `nodeid2`. |
| `rflag` | `number \| string` | Paid-zone / fare-area flag (see Section 3.6 `rflag` table). |
| `manage_group_id` | `string` | Managing facility group identifier. |

  > [!NOTE]
  > **Raw wire fields vs. adapter-normalized domain fields:** `FacilityList/getSearchList` returns only the common wire fields listed above and does **not** return store-only list fields (such as `photo_pict`, `category_restaurant`, `area_name`, or `<availability_url_field>`). Domain fields such as `entityType: "store" | "facility"` are **adapter-normalized** by `StationGuideApiProvider` (not raw wire fields), derived from classification metadata / catalog crosswalks when constructing canonical `SearchResult` objects.

---

### 3.9 `POST Route/getRoute` (2D) & `POST Route/getRoute3d` (3D)

Computes an indoor multi-floor walking route between `start` and `goal`, split into ordered per-floor segments with vertical transition connectors.

- **Request parameters** (plus common POST parameters):

| Parameter | Type | Required | Description |
|---|---|---|---|
| `start` | `{ floor: string, coordinate: [number, number], symbol_id?: string }` | Yes | Origin floor code and `EPSG:3857` `[x, y]`. Pass `symbol_id: "map_click"` for an arbitrary tapped map point. |
| `goal` | `{ floor: string, coordinate: [number, number], symbol_id?: string }` | Yes | Destination floor code and `EPSG:3857` `[x, y]`. Pass `symbol_id: "map_click"` for an arbitrary tapped map point. |
| `isBarrierfreeRoute` | `boolean` (`true` \| `false`) | Yes | Boolean `true` = accessible / step-free route; `false` = shortest route (unlike `FacilityList/getStoreList`, which also accepts `0`/`1`). |

- **Response:** `{ "route": RouteFloorSegment[] }`

| Field | Type | Description |
|---|---|---|
| `floor` | `string` | Floor code for this segment. |
| `start` | `RouteTransition` | Transition object `{ type, point, floor, transportation }` at the start of the segment; `type` is `null` at the overall trip start. |
| `end` | `RouteTransition` | Transition object `{ type, point, floor, transportation }` at the end of the segment; `type` is `null` at the overall trip end. |
| `route` | `[number, number][]` (`getRoute`) or `[number, number, number][]` (`getRoute3d`) | Ordered polyline vertices: `[x, y]` in `Route/getRoute` (`EPSG:3857`), or `[x, y, z]` in `Route/getRoute3d` (`EPSG:3857` + `T.P.` elevation in meters, e.g. `6.45`). |

#### `RouteTransition` (`start` / `end`) Fields

| Field | Type | Description |
|---|---|---|
| `type` | `"up"` \| `"down"` \| `null` | Direction of vertical travel, or `null` at overall trip start/end. |
| `point` | `[number, number, number]` (`getRoute3d`) / `[number, number]` (`getRoute`) | Connector coordinate in the same CRS as `route`. |
| `floor` | `string` | Adjacent `next_floor` code connected by this transition (or the current segment's floor at overall trip start/end). |
| `transportation` | `"1"` \| `"2"` \| `"3"` \| `null` | Vertical connector type: `"1"` = stairs, `"2"` = escalator, `"3"` = elevator (`null` at overall trip start/end). |

> [!NOTE]
> `route[].start` and `route[].end` are transition objects whose `type` is `null` at the overall trip start and end (matching the example below). Adapters should still defensively tolerate `null` or empty transition fields on trip endpoints.

#### Example `Route/getRoute3d` Response Payload (Illustrative)

```json
{
  "route": [
    {
      "floor": "F1",
      "start": {
        "type": null,
        "point": [15500000.00, 4250000.00, 6.45],
        "floor": "F1",
        "transportation": null
      },
      "end": {
        "type": "down",
        "point": [15500022.40, 4250006.10, 6.45],
        "floor": "B1",
        "transportation": "3"
      },
      "route": [
        [15500000.00, 4250000.00, 6.45],
        [15500014.80, 4250002.75, 6.45],
        [15500022.40, 4250006.10, 6.45]
      ]
    },
    {
      "floor": "B1",
      "start": {
        "type": "down",
        "point": [15500022.40, 4250006.10, 0.85],
        "floor": "F1",
        "transportation": "3"
      },
      "end": {
        "type": null,
        "point": [15500050.00, 4250021.25, 0.85],
        "floor": "B1",
        "transportation": null
      },
      "route": [
        [15500022.40, 4250006.10, 0.85],
        [15500036.15, 4250014.40, 0.85],
        [15500050.00, 4250021.25, 0.85]
      ]
    }
  ]
}
```

> [!TIP]
> When rendering a `Route/getRoute3d` polyline inside a `.knznav` 3D cutaway scene, each `[x, y, z]` vertex converts directly via the zero-PROJ `EPSG:3857 → WGS84 → ECEF → ENU` pipeline in Section 2.2, and `transportation` (`"1"`, `"2"`, `"3"`) maps directly to `knz-core`'s turn-by-turn vertical icons (`stairs`, `escalator`, `elevator`).

---

### 3.10 `POST OperationInfo/getOperationInfoList`

Returns live train operation status and disruption notices for lines serving the station.

- **Request parameters:** Common POST parameters only.
- **Response:** `{ "operationInfo": OperationInfoItem[] }`

| Field | Type | Description |
|---|---|---|
| `lin_cd` | `string` | Railway line code. |
| `lin_nm` | `string` | Localized railway line name. |
| `ope_icn` | `string` | Operation status icon identifier. |
| `ope_num` | `string \| number` | Operation status severity/state code. |
| `ope_nm` | `string` | Short operation status label (e.g. normal / delayed / suspended). |
| `ope_frm` | `string` | Affected section start station. |
| `ope_to` | `string` | Affected section end station. |
| `ope_dir` | `string` | Affected travel direction. |
| `ope_tim` | `string` | Operation status / occurrence timestamp. |
| `txt` | `string` | Detailed rider-facing disruption message. |
| `cse_tim` | `string` | Cause timestamp. |
| `cse_nm` | `string` | Cause category / name. |
| `dt` | `string` | Last-updated record timestamp. |

---

### 3.11 `GET /{floor}/{z}/{y}/{x}.png` (2D Floor Raster Tiles)

Serves pre-rendered 2D floor plan PNG tiles for standard slippy-map viewports.

- **URL Pattern:** `GET {tileBaseUrl}/{floor}/{z}/{y}/{x}.png`
- **Zoom Range:** `z = 16..23`
- **Coordinate Scheme:** Standard XYZ tile indices (`EPSG:3857`).
- **Path Ordering Note:** Notice the path order is **`/{z}/{y}/{x}.png`** (`y` before `x`, not `{z}/{x}/{y}`). MapLibre / Leaflet / custom tile loaders must configure the tile template accordingly.
- **Hybrid Usage:** Optional in Hybrid Mode when `.knznav` IMDF / `map.pmtiles` provides crisp vector 2D rendering, or used directly when operating online-only against `StationGuideApiProvider`.

---

## 4. Hybrid Fallback & Error Handling Rules

| Capability | Online (`StationGuideApiProvider` reachable) | Offline / Timeout Fallback (`KnzNavOfflineProvider`) |
|---|---|---|
| **3D Station Geometry** | Loaded locally from `.knznav` (`3d/floors/*.glb`, `circulation.glb`) | Loaded locally from `.knznav` |
| **2D Floor Plan** | `.knznav` IMDF/PMTiles or `v0200` `/{floor}/{z}/{y}/{x}.png` | `.knznav` IMDF/PMTiles |
| **POI & Store Search** | `FacilityList/getSearchList` / `getStoreList` (incl. live occupancy/availability links) / `getFacilityList` | `knz-core` / `knz-ffi` bilingual `poi_index.json` search |
| **Entity Details** | `FacilityList/getDetail` (+ opening hours) | `.knznav` IMDF + `poi_index.json` metadata |
| **Live Availability Links** | `FacilityList/getStoreList` (`<availability_url_field>`) | Gracefully omitted when offline |
| **Multi-Floor Routing** | Configurable: `Route/getRoute3d` (server) or `knz-core` A* (local) | Automatic failover to `knz-core` / `knz-ffi` local A* |
| **Train Operation Info** | `OperationInfo/getOperationInfoList` (polled / pull-to-refresh) | Last cached snapshot with stale timestamp badge |
