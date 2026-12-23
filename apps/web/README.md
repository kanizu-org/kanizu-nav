# Sta.Navi (ステナビ) — web prototype

A mobile-first, bilingual station navigation prototype: one continuous 2D↔3D
sunlit maquette model of a station, a real multi-floor router with a visible
safety contract for step-free travel, and two layouts over the same views — a
thumb-zone search bar inside a three-detent bottom sheet on a phone, and a
flush, collapsible sidebar from 768 px up.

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
`?gps=off` starts without a position fix.

## What to try

1. **Search in the thumb zone & drag the sheet.** On a phone the top of the
   viewport stays open for the map with only corner chrome (station + live EV
   status on the left; `EN`/`日本語` + Menu on the right). Tap the search bar at
   the top of the bottom sheet to expand to `full` with instant focus, recent
   searches, and live bilingual results. Widen the window past 768 px: the same
   views move into a full-height sidebar, and the floor rail, `2D/3D`, floor
   spread and locate controls gather in one cluster at the bottom right. The
   tab on the sidebar's edge collapses it and the camera re-centres the station.
2. **Tap `3D`.** The same camera tilts and widens its lens (a dolly-zoom) onto
   a sun-lit maquette: warm-ivory walls, rose-beige platforms, yellow tactile
   strips and charcoal track beds. Tap the spread control next to `3D` and drag
   from 1.0× to 2.2×. At 1.0× the floors above the focused one are not drawn;
   spread apart, every floor is solid and labelled.
3. **Search `といれ`, `locker`, `かいさつ`.** Kana, kanji, width and case are
   folded, in either interface language.
4. **Route to a platform**, then switch between `最速 / 段差なし /
   屋内経路優先`. Route to `バスターミナル 案内所` to see indoor priority choose
   the underground passage over the plaza.
5. **Break an elevator.** In guidance, press `エレベーターが使えない？ 迂回する`
   on the elevator step, or open Menu → Ops demo and take `EV-A` out of
   service. The step-free route detours through `EV-B`. Take `EV-B` out too:
   the planner shows **No step-free route** with staff assistance. It never
   falls back to stairs on its own; a stairs route appears only if the
   traveller asks for it, and it is drawn in amber with a warning.
6. **Turn positioning off.** Menu → Ops demo → `現在地の測位`, or `?gps=off`.
   Walking minutes disappear everywhere, lists sort by name, and the route
   planner asks for an origin: `現在地 / マップ上で指定 / マイスポット`.
7. **Open a restroom, a coin locker and the cloakroom.** Restrooms show five
   amenities (men, women, barrier-free, nappy changing, ostomate), absent ones
   dimmed; lockers show vacancy per size as `○ △ ×` or `不明`; crowding is one
   of three worded states.
8. **Load a package.** Menu → `Load a .knznav package`, or drop the file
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
    engine.ts        One camera for 2D and 3D, gestures, floor visibility, explode, picking
    buildSynthetic.ts  Plan → matte, vertex-coloured massing
    palette.ts       The maquette's colours and sun
    routeRibbon.ts   Route tube with flowing chevrons, white casing and an x-ray pass
  knznav/      `.knznav` reader (fflate + GLTFLoader) and the fixture exporter
  state/       zustand store, derived routes and costs, per-frame guidance state
  icons/
    picto/       The app's own pictogram set (24 × 24 grid, one fill, no strokes)
    index.tsx    Which pictogram a place or a route step gets, and how it is boxed
  components/
    ui/          Primitives: Button, IconButton, Chip, Pill, Segmented, Switch, Slider, Drawer, BottomSheet
    map/         Canvas host, DOM markers and their declutter, floor rail, map controls
    chrome/      Phone top bar, route endpoints, maneuver banner, ops panel, menu, drop overlay
    layout/      The desktop sidebar
    sheets/      Home, Search, Category, Detail, Route, Guidance — shared by sheet and sidebar
  styles/
    tokens.css   Design tokens as CSS custom properties
    app.css      Component styles, all in terms of tokens
    fonts.ts     Self-hosted faces (M PLUS 2, Barlow; Noto Sans JP, Roboto), loaded as their own stylesheet
```

### Pictograms and colour

Facilities, route steps and map markers draw from `src/icons/picto`, a set made
for this app in the manner of public-information symbols. Lucide is used only
for interface chrome (close, search, chevrons, share, swap, menu).

Colour carries meaning and nothing else: yellow with ink marks an exit, green
marks barrier-free facilities and connectors, a line colour sits behind a
track number, and everything else is ink. A filled tile is a connector that
changes floor; an outlined tile stays on the same floor.

### Map markers

`components/map/MarkersLayer.tsx` lays out every label in one pass per frame.
Chrome that floats over the map (`data-sn-obstacle`) claims its rectangle
first, then the destination pin, the position dot, route floor-change
callouts and floor labels. Places follow in priority order and degrade from
pictogram with name, to pictogram, to a dot. Names are capped at twelve
full-width characters.

### Design tokens

`src/styles/tokens.css` is the single table of colour, type, spacing, radius,
elevation and motion values. Components never hard-code one. The names map
directly to the native shells: `--sn-color-*` to a SwiftUI colour asset or a
Compose `ColorScheme`, `--sn-text-*` to text styles, `--sn-spring-*` to
`Animation.spring(response:dampingFraction:)` or a Compose `spring()` spec.

Three rules keep the surface quiet:

- **One material.** Everything that floats over the map carries `.sn-material`:
  a translucent fill, one blur, a hairline, a specular top edge and a
  two-layer shadow. Controls inside a sheet or the sidebar are flat fills.
- **Fills, not outlines.** Secondary buttons, chips, the search field and
  segmented tracks use `--sn-color-fill`. Brand teal is spent only on things
  you can press; status ("open", "vacant") uses the semantic colours.
- **Type per script.** Proportional kana (`palt`) is applied to headings and
  buttons only, and negative tracking only under `:lang(en)`. The Evolved
  preset uses the system stack on Apple devices; the Reference preset always
  uses its own faces.

`apps/ops-console/src/styles/tokens.css` is a byte-for-byte copy of this file;
copy it across after any edit (`npm run check:tokens` there enforces it).

When you review a screen, follow the shared Kanizu design guide. The `--sn-*`
tokens (`--sn-font-sans`, `--sn-font-sign`, fills, and `.sn-material`), the
sunlit-paper rules above, and the routing and accessibility contracts below win
where a cross-repo or desktop-specific rule disagrees.

- [Kanizu design system guide (`docs/STYLE.md`)](https://github.com/kanizu-org/kanizu/blob/main/docs/STYLE.md)
  is the canonical guide for copy, minimal chrome, layout, waiting states, safe
  URL state (`?lang`, `?poi`, `?gps=off` without private paths or unsaved data),
  and design review across desktop, web, and native views. Work from its
  **UI design and review checklist** section under **Pre-release verification
  checklist** alongside the Sta.Navi checks in this file.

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

- Touch targets are at least 44 px (smaller glyphs extend their hit box with
  `::before`); inputs are 16 px so iOS does not zoom.
- `manifest.webmanifest` and `apple-touch-icon.png` make Add to Home Screen
  open the app standalone with its own icon.
- Layout uses `100dvh` and `env(safe-area-inset-*)`.
- Hover styles are gated behind `(hover: hover) and (pointer: fine)`.
- `prefers-reduced-motion` keeps fades and colour changes, removes slides,
  snaps the camera, and freezes the route chevrons.
- `prefers-contrast` and `prefers-reduced-transparency` swap the floating
  material for solid surfaces.
- Status is never colour alone: crowding, vacancy and outages carry text or a
  shape (`○ △ ×`).

## Known limits

- The prototype is light-only.
- "You are here" is simulated; there is no positioning. `Demo walk` moves the
  dot along the route, and the Ops demo switch only hides the simulated fix.
- Locker reservation, staff call and crowding are demo state, not services.
