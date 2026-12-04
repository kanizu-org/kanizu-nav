# Sta.Navi (ステナビ) — web prototype

A mobile-first, bilingual station navigation prototype: one continuous 2D↔3D
Kanizu `Palette::StaNavi` daylight maquette model of a station, a thumb-zone
bottom search bar inside a physics-based three-detent bottom sheet, and a real
multi-floor router with a visible safety contract for step-free travel.

Everything on screen is **synthetic**. The fixture station, `桜町中央 /
Sakuramachi Central`, its lines, platforms, tenants and locker counts are
invented for this prototype. No real station, operator, tenant or URL appears
in the code, and nothing from `local-data/` is copied into the repository.

## Run it

```bash
cd apps/web
npm install
npm run dev          # http://localhost:5183 — also served on your LAN for phones
```

| Command | What it does |
| --- | --- |
| `npm run dev` | Vite dev server with HMR |
| `npm run build` | `tsc --noEmit`, then a production build into `dist/` |
| `npm run typecheck` | `tsc --noEmit` only |
| `npm run test:routing` | Checks the fixture graph and the routing safety contract (Node ≥ 22.6) |
| `npm run preview` | Serves the production build |

`?lang=en` or `?lang=ja` forces the language. `?poi=<uuid>` opens a place.

## What to try

1. **Search in the thumb zone & drag the sheet.** The top of the viewport stays
   open for the sunlit map with only minimal corner chrome (station + live EV
   status popover on top-left; `EN`/`日本語` + Menu on top-right). Tap the search
   bar at the top of the bottom sheet to smoothly expand to `full` with instant
   focus, recent searches, and live bilingual results.
2. **Tap `3D`.** The same camera tilts and widens its lens (a dolly-zoom) with
   calibrated Kanizu `Palette::StaNavi` maquette colours and floating 3D
   floor-slab pills when exploded (`> 1.15×`). Drag the floor-spread slider from
   1.0× to 2.2×; floors above the focused one turn into ghosts.
3. **Search `といれ`, `locker`, `かいさつ`.** Kana, kanji, width and case are
   folded, in either interface language.
4. **Route to a platform**, then switch between `最速 / バリアフリー /
   屋内経路優先`. Route to `バスターミナル 案内所` to see indoor priority choose
   the underground passage over the plaza.
5. **Break an elevator.** In guidance, press `エレベーターが使えない？ 迂回する`
   on the elevator step, or open Menu → Ops demo and take `EV-A` out of
   service. The step-free route detours through `EV-B`. Take `EV-B` out too:
   the planner shows **No step-free route** with staff assistance. It never
   falls back to stairs on its own; a stairs route appears only if the
   traveller asks for it, and it is drawn in amber with a warning.
6. **Load a package.** Menu → `Load a .knznav package`, or drop the file
   anywhere. To try it without real data, use `Export this fixture as
   .knznav` and drop the exported file back in.

## Architecture

```
src/
  domain/      Pure TypeScript, no DOM. The contract the native core will mirror.
    types.ts       Station, NavGraph, Poi — one UUID per place across 2D, 3D, search, routing
    routing.ts     Profile-aware A* (profiles are edge filters and weights, never a new graph)
    guidance.ts    RoutePath → bilingual RouteStep[] with floor changes, gates, turns
    search.ts      Kana/width/case-folding bilingual search
  data/        The synthetic station: a declarative plan plus the walking graph built on it
  scene/       Three.js
    engine.ts        One camera for 2D and 3D, gestures, floor ghosting, explode, picking
    buildSynthetic.ts  Plan → matte, vertex-coloured massing
    routeRibbon.ts   Route tube with flowing chevrons, white casing and an x-ray pass
  knznav/      `.knznav` reader (fflate + GLTFLoader) and the fixture exporter
  state/       zustand store, derived routes and costs, per-frame guidance state
  components/
    ui/          Primitives: Button, IconButton, Chip, Pill, Segmented, Switch, Slider, Drawer, BottomSheet
    map/         Canvas host, DOM markers, floor rail, floating controls
    chrome/      Search bar / route card / maneuver banner, category chips, menu, drop overlay
    sheets/      Home, Search, Category, Detail, Route, Guidance
  styles/
    tokens.css   Design tokens as CSS custom properties
    app.css      Mobile baseline and component styles, all in terms of tokens
```

### Design tokens

`src/styles/tokens.css` is the single table of colour, type, spacing, radius,
elevation and motion values. Components never hard-code one. The names map
directly to the native shells: `--sn-color-*` to a SwiftUI colour asset or a
Compose `ColorScheme`, `--sn-text-*` to text styles, `--sn-spring-*` to
`Animation.spring(response:dampingFraction:)` or a Compose `spring()` spec.

### Primitives

Accessible behaviour comes from Base UI (`Switch`, `Slider`, `ToggleGroup`,
`Drawer`); the look and motion are ours. The persistent map sheet is
hand-built in `components/ui/BottomSheet.tsx`, because a non-modal sheet needs
a velocity-seeded spring, values linked to its position, and a scroll
hand-off, which a dismiss-oriented drawer does not provide.

### Routing contract

- A profile that cannot be satisfied returns `null`. `stepfree` excludes every
  edge that is not step-free and never degrades to stairs.
- An outage is a set of blocked `connectorId`s. It applies to every profile.
- Travel time comes from the unweighted cost: a profile penalty changes which
  way to go, not how long that way takes.

`npm run test:routing` verifies that every POI is reachable, that no walk
edge crosses a wall, shaft or opening, and that the `EV-A → EV-B → no route`
sequence behaves as described.

### `.knznav` packages

`knznav/loader.ts` validates `manifest.json` and `network_graph` at runtime with
`zod` (`knznav/schema.ts`, supporting both `v1.0` and additive `v1.1` fields
from `schemas/`), converts the WGS84 graph to the local ENU frame in closed
form, and loads one GLB per floor plus `circulation.glb`. Malformed archives
surface clear field-level error messages. The reader and its glTF dependencies
are a separate chunk, fetched only when a package is opened. Files are read in
the tab and never uploaded.

A package carries less than the fixture: `poi_index.json` has no opening
hours, crowding or locker vacancy, so those rows are absent for loaded
stations. Tapping the model selects a unit by `unit_id` when the GLB carries
it, and otherwise the nearest POI on the tapped floor.

## Accessibility and device notes

- Touch targets are at least 44 px; inputs are 16 px so iOS does not zoom.
- Layout uses `100dvh` and `env(safe-area-inset-*)`.
- Hover styles are gated behind `(hover: hover) and (pointer: fine)`.
- `prefers-reduced-motion` keeps fades and colour changes, removes slides,
  snaps the camera, and freezes the route chevrons.
- `prefers-contrast` and `prefers-reduced-transparency` swap the floating
  material for solid surfaces.
- Status is never colour alone: crowding, vacancy and outages carry text.

## Known limits

- The prototype is light-only.
- "You are here" is simulated; there is no positioning. `Demo walk` moves the
  dot along the route.
- Locker reservation, staff call and crowding are demo state, not services.
