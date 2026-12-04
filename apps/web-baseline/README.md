# Sta.Navi interactive prototype

A design-faithful, interactive prototype of the Sta.Navi station guide: one map that is a 2D plan
and a 3D cutaway of the same station, with search, spot details, My Spots and multi-floor routing.
It runs at phone size (390 × 844) and desktop size (1280 × 800).

Everything on screen is fictional. The station (桜町中央駅 / Sakuramachi Central), its lines, shops
and notices are synthetic data written for this prototype, and every icon and illustration is
original inline SVG or CSS. No real station data, logos or images are in this directory.

## Run it

```sh
npm install
npm run dev        # http://localhost:5184
```

| Command | What it does |
| --- | --- |
| `npm run dev` | Development server |
| `npm run build` | Type-check, then build to `dist/` |
| `npm run preview` | Serve the built `dist/` |
| `npm run typecheck` | `tsc --noEmit` |
| `npm run test:routing` | Routing checks on the synthetic station (outages, step-free, gates) |

Two URL parameters set the starting state:

- `?gps=off` starts without a position fix.
- `?lang=en` starts in English.

## What you can try

- **Map.** Pinch, drag and rotate. The floor pill switches between `2F`, `M2F`, `1F`, `B1F` and
  `B2F`. The `3D` button tilts the same camera into a cutaway; the floor-spacing slider spreads the
  floors from 1.0× to 2.2×.
- **Search.** Type in Japanese (kana or kanji) or English. The category list groups food, shops and
  station facilities. Results can be filtered by inside or outside the gates and by early opening.
- **Spot details.** Coin lockers show price and free count per size. Restrooms show their
  facilities. The star saves a place to My Spots, where it can be renamed.
- **Routes.** Pick a destination and press 経路. The step list is divided by floor, and the map
  shows the same steps with 進む and 戻る bubbles at each change of level. The two options are
  step-free routing and preferring indoor paths.
- **Demo controls** (Settings, bottom of the page):
  - Take elevator EV-A out of service: a step-free route detours through EV-B and says why.
  - Take both out: the planner says no step-free route exists and asks the traveller to speak to
    station staff. It never swaps in stairs on its own.
  - Turn the position fix off: the origin has to be entered or picked on the map, and walking
    times are hidden.

## Loading a `.knznav` package

Drop a `.knznav` file on the window, or choose one in Settings. The package is unzipped and
validated in the browser against the v1.0 and v1.1 schemas (`src/knznav/schema.ts`). Nothing is
uploaded. Settings can also export the synthetic station as a sample package, and return to it.

Real station packages stay out of the repository: `*.knznav` and `local-data/` are git-ignored.

## Layout

| Path | Contents |
| --- | --- |
| `src/data/` | The synthetic station: floors, units, connectors, POIs and the walking graph |
| `src/domain/` | Routing (A* across floors), guidance steps, search, taxonomy |
| `src/scene/` | Three.js engine, the 2D plan layer, 3D massing and the route ribbon |
| `src/knznav/` | Package schema, loader and sample export |
| `src/state/` | The zustand store and derived selectors |
| `src/components/` | Header, sheets, map controls, markers, settings |
| `src/styles/tokens.css` | Design tokens: colour, type, radius, elevation |
| `src/styles/app.css` | Component styles built on those tokens |
