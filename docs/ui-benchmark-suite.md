# Sta.Navi UI Benchmark & Stress Suite

This document defines twelve UI scenarios, `BM-01` to `BM-12`, and one JSON scorecard format. Every Sta.Navi shell runs the same scenarios and writes the same scorecard, so results from different shells can be compared directly:

| Shell | Runner | Frame source |
| --- | --- | --- |
| Web: `apps/web`, `apps/web-baseline`, branch `backup/web-pre-apple-design` | [`apps/web/scripts/bench-ui.mjs`](../apps/web/scripts/bench-ui.mjs) (Playwright + Chromium) | `requestAnimationFrame` deltas |
| Native iOS (`SwiftUI`) | In-app runner (Block 6) | `CADisplayLink` |
| Native Android (`Jetpack Compose`) | In-app runner (Block 6) | `FrameMetrics` / `JankStats` |
| Expo (`React Native`) | In-app runner (Block 6) | Native frame source of the host platform |
| NitroUI | In-app runner (Block 6) | Native frame source of the host platform |

All scenarios use the synthetic fixture station that ships with each shell. A default run needs no external data. `BM-11` can also use local `.knznav` bundles, but this is optional: with no bundles, it falls back to synthetic reloads and package swaps.

## 1. Measurement rules

These rules apply to every scenario on every shell.

### 1.1 Window

A scenario's measurement window opens when the shell is interactive and closes when the scenario ends. "Interactive" means the map surface has drawn at least one frame and the search field is visible. `BM-01` is the exception: its window opens at navigation start (process launch on native), because its subject is the cold start itself.

If a scenario reloads the app (`BM-08`, `BM-11`), the runner saves the measurements up to the reload, opens a new window when the app is interactive again, and merges the two.

### 1.2 Metrics

| Field | Definition |
| --- | --- |
| `frame_p50_ms`, `frame_p95_ms`, `frame_p99_ms` | Nearest-rank percentiles of every frame-to-frame interval in the window. The web runner keeps a `requestAnimationFrame` loop running for the whole window, so idle frames count as well as busy ones. |
| `hitch_ms_per_s` | Hitch time divided by window length in seconds. Each frame longer than **20 ms** adds `interval − 16.67 ms` (one 60 Hz frame) to the hitch time. This is the 60 Hz form of the hitch-time ratio. On 120 Hz displays, keep the 20 ms threshold and the 16.67 ms budget so results stay comparable. |
| `action_p50_ms`, `action_p95_ms` | Input-to-next-paint latency for discrete inputs: tap or click, key press, text input that has no key press (IME commit), and drag release (pointer up more than 8 px from pointer down). The clock starts at the event timestamp and stops at the first task after the next frame. This is the same quantity that INP measures, but with no 16 ms reporting floor. |
| `long_tasks` | Main-thread tasks of 50 ms or more (`PerformanceObserver` type `longtask`; native: main-thread stalls of 50 ms or more). |
| `peak_heap_mb` | Largest JS heap (web: `performance.memory.usedJSHeapSize` sampled every frame, with `--enable-precise-memory-info`) or resident app memory (native) seen in the window. `null` when the platform does not expose it. |
| `console_errors` | Error-level console messages plus uncaught exceptions (web: `console` type `error` and `pageerror`; native: error-level log lines from the app's own subsystems plus crashes). |
| `duration_ms` | Wall time of the scenario. `BM-01` instead reports time from navigation start to the first painted frame of the interactive 3D map. |

### 1.3 Status

Each scenario runs a list of sub-checks. Every sub-check ends as `pass`, `fail` or `skipped`. A sub-check is `skipped`, with a reason, when the target does not have the feature it tests. For example, a shell with no Store Pages skips the Store Page sub-check of `BM-06`; it does not fail the run.

| Scenario status | Rule |
| --- | --- |
| `fail` | Any sub-check failed, the scenario crashed, or `console_errors > 0`. |
| `pass` | No failures and at least one sub-check passed. |
| `skipped` | Every sub-check was skipped. |

Each sub-check writes one line to `notes`: `PASS|FAIL|SKIP <label> — <detail>`.

Budgets such as the `BM-01` 800 ms target are written to `notes`. They do not change the status unless you pass `--strict-budgets` (web) or the equivalent runner flag (native).

### 1.4 Viewports and environment

| Name | Size | Scale | Input |
| --- | --- | --- | --- |
| `mobile` | 390 × 844 | 2× | touch |
| `desktop` | 1440 × 900 | 1× | mouse |
| `BM-12` landscape | 667 × 375 | 2× | touch |

By default, the web runner renders WebGL with SwiftShader in headless Chromium, so results are the same on any CI host. The frame times this produces are CPU-bound, so treat them as relative numbers, not as device numbers. Use `--gpu` to render on the host GPU. Always compare scorecards that were made with the same `device` string.

## 2. Scenarios

Each scenario starts from a fresh app state (web: a new browser context with empty storage and an empty HTTP cache), in the starting language (`en` by default).

### BM-01 — Cold start → interactive 3D map

**Target:** under 800 ms from navigation start to the first painted frame of the 3D map.

1. Open the app with an empty cache.
2. Wait until the app is interactive (§1.1). Record `interactive_2d_ms`.
3. Switch to 3D. Record `interactive_3d_ms` at the next painted frame.
4. Leave the 3D map idle for 1.5 s.

| Sub-check | Passes when |
| --- | --- |
| Interactive 2D map | The map and the search field appear. |
| Switch to 3D and paint | The 3D toggle is selected and a frame is painted. |

`notes` also records first contentful paint and DOMContentLoaded.

### BM-02 — Floor rail rapid scrubbing (×20 bursts)

1. Tap every floor on the floor rail, top to bottom, then bottom to top, as fast as input allows. One sweep is one burst.
2. Run 10 bursts in 2D, then switch to 3D and run 10 more.

| Sub-check | Passes when |
| --- | --- |
| 20 scrub bursts | After the last tap, the last floor tapped is the active floor (`aria-pressed` / selected state). |

### BM-03 — Live bilingual search typing & query thrash

1. Focus the search field.
2. Type each query one character at a time, 40 ms apart, then delete it with Backspace: `といれ`, `トイレ`, `locker`, `かいさつ`, `toilet`.
3. Type `zzqxj`.
4. Type `loc`, switch language (`JA ↔ EN`) without leaving the field, type `ker`, then switch back.
5. Six bursts with no delay: type, delete two characters, retype, clear. Alternate kana and Latin bursts.

| Sub-check | Passes when |
| --- | --- |
| Results for each query | The result list has at least one row. |
| Empty state | `zzqxj` shows the "nothing found" state. |
| Mid-query `JA ↔ EN` | The query text is unchanged by the switch and `locker` still finds results. Skipped if the language control cannot be reached while searching. |
| Query thrash | No errors and the field ends empty. |

### BM-04 — Route search & profile toggling

1. Open the first platform and plan a route to it from the current location.
2. Toggle the profile 15 times: `Step-free → Indoor → Fastest`, repeated.
3. Swap the endpoints 6 times. After each swap, change the profile.

| Sub-check | Passes when |
| --- | --- |
| Plan a route | The route planner opens with a profile selector. |
| 15 profile toggles | Each tapped profile becomes the selected one. |
| Endpoint swap ×6 | Every swap changes the shown endpoints: the folded summary line on phone, the from/to rows on desktop. The endpoint text is compared, never reported. |
| 0 stair leaks under Step-free | No step in any Step-free route uses stairs or an escalator. `notes` also records how many such steps the Fastest route had, which shows that the check can detect them. |

### BM-05 — Active turn-by-turn nav + Demo Walk + live elevator outage

1. Plan a Step-free route to the first platform and start guidance.
2. On the first elevator step, press "Elevator blocked? Reroute".
3. Let Demo Walk run for 3 s. On current builds this is the auto-walk that starts with guidance; the Demo controls drawer stays shut. Builds from before auto-walk show a Demo walk button, which the harness presses. Pause if a Pause control is shown. Tap the first step to rewind.
4. Keep rerouting around each elevator on the route until none is left.

| Sub-check | Passes when |
| --- | --- |
| Start Step-free guidance | The guidance sheet opens and shows route progress (or, on builds from before auto-walk, a Demo walk or Pause button). |
| Live elevator reroute | A reroute notice appears, or the planner shows the no-route card. The notice text is not reported. |
| Demo Walk | The traveller advances, on every playback path: route progress grows by at least 0.25 m over 3 s, read from the guidance progress bar (the scrubber only when no bar is shown, so one source is used before and after), or, when only the "i/n" step counter is shown, the step advances within 15 s. Skipped when guidance has already arrived and no Demo walk button is shown. |
| NoRouteCard, never stairs | The no-step-free-route card appears, offering staff assistance, and no stairs route is shown. |

### BM-06 — Rapid Store Page switching (×10 hops)

1. Open the cafes and food category (shops if it is missing).
2. Make 10 hops. Each hop opens one place, scrolls its sheet down 4 times and up 4 times, then goes back. Every third hop taps a visible map pin instead of a list row.

| Sub-check | Passes when |
| --- | --- |
| 10 hops | Every hop opens a detail sheet. |
| Store Pages present | At least one hop opened a Store Page. Skipped when the target has no Store Pages. |

### BM-07 — Coin Locker availability & reservation + 1-tap Step-free route

1. Open the coin lockers category. Turn the "has space" filter on, then off.
2. Open up to four banks until one has a reservable size with free space. Reserve it, then cancel.
3. From the locker detail, tap the 1-tap Step-free route button.

| Sub-check | Passes when |
| --- | --- |
| Locker list + filter | The list renders. `notes` records the count with and without the filter. |
| Reserve then cancel | Exactly one size shows as held, then none. Skipped when no bank is reservable. |
| 1-tap Step-free route | The planner opens with Step-free selected and no stairs steps. |

### BM-08 — My Spots save / rename / filter / remove + Undo / reload

1. Save two restrooms from their detail sheets.
2. Open My Spots and rename the first spot to `BM-08 spot`.
3. Turn the "this floor" filter on, then off.
4. Reload the app and open My Spots again.
5. Remove the first spot, then tap Undo in the toast.

| Sub-check | Passes when |
| --- | --- |
| Save two places | Save changes to Saved both times. |
| Inline rename | The row shows the new label. |
| Filter chip | Turning the filter off shows both spots again. |
| Persists across reload | Both spots and the new label are still there after reload. |
| Remove + Undo | The row disappears, then comes back. |

### BM-09 — Rapid menu / drawer / sheet thrash (×20 ops)

Run 20 operations, cycling through these five in order:

1. Open the menu, then close it.
2. Switch language (`JA ↔ EN`).
3. Switch icon and font preset (`Evolved ↔ Reference`) from the menu.
4. Switch the map view (`2D ↔ 3D`).
5. Flick the bottom sheet up. While its spring is still moving (60 ms later), catch the sheet and drag it down. On desktop, collapse and expand the sidebar instead.

| Sub-check | Passes when |
| --- | --- |
| 20 ops | Each operation takes effect (document language, style preset, view toggle) and the sheet ends on a valid detent. Operations that the target does not have are reported as separate `SKIP` lines. |

### BM-10 — Simultaneous 3D map pan/orbit + bottom sheet drag

1. Switch to 3D.
2. Use two touch points in the same input frames: one pans the map, the other drags the sheet handle up. Then release the sheet and keep panning with the remaining touch point.
3. Start orbiting the map (Shift + drag, about one move per frame), start a sheet spring with the handle's arrow key while the drag continues, keep dragging past the end of the spring, then zoom with the wheel.

| Sub-check | Passes when |
| --- | --- |
| Pan + sheet drag | While both fingers are down, the map follows the panning finger (map markers shift right by at least half the finger's 144 px), and the sheet's detent changes. Skipped on layouts with no bottom sheet. |
| Orbit during spring | The map rotates while the sheet springs. Sampled every frame from pointerdown to pointerup, starting north-up with the bearing settled, with the drag beginning on the canvas. Counting only the frames from the first to the last sheet-transform change, the bearing turns on at least 2 of them, at no less than 0.7 times its turn rate after the spring, and the compass shows afterwards. Each retry (at most 3) starts north-up again. Desktop has no sheet: the bearing turns on at least 2 frames with the sidebar collapsed. |

### BM-11 — Multi-station package switching & mid-flight cancellation

**With local bundles** (`--bundles-dir <dir>`, files named `<slug>.knznav`): the runner serves the files to the app's own demo-package endpoint through request interception. Nothing is copied into the repository or the build.

1. Run three rounds. In each round, open the menu and tap a package other than the loaded one. Wait until it loads.
2. Tap another package and hold its download in flight. While it is held, load a different bundle through the menu's file input. The package buttons are disabled during a load, so they cannot supersede a load themselves; the file input can.
3. Go back to the synthetic station.
4. Cold-load the first bundle through the `?bundle=<slug>` deep link.

**Without local bundles** (synthetic fallback):

1. Reload 5 times. Record each reload-to-interactive time.
2. Three times, start a navigation and replace it with another before the first one commits.
3. Export the synthetic fixture as `.knznav`, load the file twice in a row (the second load supersedes the first), then go back to the synthetic station.

| Sub-check | Passes when |
| --- | --- |
| Package switching | Each round fetches and loads its package, and the app becomes interactive. Needs two or more bundles. |
| Supersession | While the first package is held, every package button is disabled. The file load wins, the held request is aborted, its body never reaches the app, and only one "loaded" confirmation appears. |
| Deep link / reloads | Every load reaches interactive. |
| Exported-fixture swap | The package loads and the app returns to the synthetic station. Skipped when the target has no exporter. |

### BM-12 — Edge ergonomics & accessibility

1. Open the app at 667 × 375 (landscape phone). Expand the sheet and scroll it.
2. Turn on `prefers-reduced-motion: reduce`. Toggle the map view and open the menu.
3. Turn on `prefers-reduced-transparency: reduce`.
4. Raise the default font size from 16 px to 24 px (150 % text).

| Sub-check | Passes when |
| --- | --- |
| Landscape | No horizontal page scroll, and the search field stays visible. |
| Reduced motion | The media query matches and the UI keeps working. |
| Reduced transparency | Every material surface drops its backdrop blur. Skipped when the browser does not support the media feature. |
| Text scaling | No horizontal overflow and the Menu control is still visible. `notes` says whether the root font size followed the setting. |

## 3. Unified JSON scorecard (`v1`)

Every runner writes exactly this shape. Add fields only in a new minor version (`1.1`, …). A comparison tool must ignore fields it does not know.

```jsonc
{
  "schema_version": "1.0",
  "target": "apps/web",                  // shell under test: apps/web | apps/web-baseline | backup/web-pre-apple-design | ios-swiftui | android-compose | expo | nitroui
  "device": "Linux x64 · <cpu> ×24 · Chromium 149.0 · SwiftShader · headless",
  "viewport": { "name": "mobile", "width": 390, "height": 844, "dpr": 2 },
  "git_sha": "a96d7a7f2175",             // null when unknown
  "timestamp_iso": "2026-12-05T08:05:07.308Z",
  "summary": {
    "passed": 12,
    "failed": 0,
    "skipped": 0,
    "total_console_errors": 0,
    "overall_frame_p50_ms": 33.3,        // percentiles over every frame of every scenario
    "overall_frame_p95_ms": 250.1,
    "overall_hitch_ms_per_s": 610.2      // total hitch time / total window time
  },
  "scenarios": [
    {
      "id": "BM-01",
      "name": "Cold start → interactive 3D map",
      "status": "pass",                  // "pass" | "fail" | "skipped"
      "duration_ms": 558,
      "action_p50_ms": 44.1,             // null when the scenario had no discrete input
      "action_p95_ms": 44.1,
      "frame_p50_ms": 16.7,
      "frame_p95_ms": 266.7,
      "frame_p99_ms": 283.4,
      "hitch_ms_per_s": 701.7,
      "long_tasks": 2,
      "peak_heap_mb": 14.3,              // null when not exposed
      "console_errors": 0,
      "notes": [
        "PASS interactive 2D map (canvas + search) — 399 ms",
        "PASS switch to 3D and paint — 558 ms",
        "fcp_ms=348 dcl_ms=72 interactive_2d_ms=399 interactive_3d_ms=558",
        "budget 800 ms: met (558 ms)"
      ]
    }
  ]
}
```

| Field | Type | Notes |
| --- | --- | --- |
| `schema_version` | string | `"1.0"`. Readers accept any `1.x`. |
| `target` | string | Shell label (see above). |
| `device` | string | Free text: OS, CPU or SoC, browser or OS version, renderer. |
| `viewport` | object | `name`, `width`, `height` (CSS px or points), `dpr` (device pixel ratio or screen scale). |
| `git_sha` | string \| null | Commit of the shell under test. |
| `timestamp_iso` | string | ISO 8601, UTC. |
| `summary` | object | Counts and pooled frame statistics. |
| `scenarios[]` | array | One entry per scenario that ran, in ID order. |
| `scenarios[].notes` | string[] | One line per sub-check, then free-form measurements. |

Numbers are milliseconds or MiB, rounded to 0.1, except frame percentiles, which are rounded to 0.01.

## 4. Running the web suite

Playwright is not an app dependency. Install it next to the app without changing `package.json`, or point the harness at an existing install:

```bash
cd apps/web
npm install
npm i --no-save playwright && npx playwright install chromium
# or: PLAYWRIGHT_MODULE=/path/to/dir-with-node_modules/playwright
```

Run all 12 scenarios. The harness builds `dist/` if it is missing, starts `vite preview` on a free port, runs the scenarios, and stops the server:

```bash
npm run bench:ui -- --out /tmp/bench-main.json
```

Other runs:

```bash
# Against a server that is already running
node scripts/bench-ui.mjs --url http://127.0.0.1:5173 --viewport desktop --scenarios BM-01,BM-04

# The design-faithful baseline app
node scripts/bench-ui.mjs --target apps/web-baseline --out /tmp/bench-baseline.json

# A branch: check it out into a worktree, then point --target-dir at its app
git worktree add /tmp/wpad backup/web-pre-apple-design && (cd /tmp/wpad/apps/web && npm install)
node scripts/bench-ui.mjs --target backup/web-pre-apple-design --target-dir /tmp/wpad/apps/web --out /tmp/bench-wpad.json

# BM-11 with local bundles (the directory stays outside the repository)
node scripts/bench-ui.mjs --scenarios BM-11 --bundles-dir ~/knznav-bundles
```

| Flag | Default | Effect |
| --- | --- | --- |
| `--url <base>` | none | Test a server that is already running. |
| `--start` | on when `--url` is absent | Start and stop a server. |
| `--server preview\|dev` | `preview` | Server type for `--start`. |
| `--build` | off | Rebuild `dist/` before `--start`. |
| `--target <label>` | `apps/web` | Scorecard label. With `--start`, also the app directory. |
| `--target-dir <dir>` | from `--target` | App directory when it differs from the label. |
| `--viewport mobile\|desktop` | `mobile` | See §1.4. |
| `--scenarios <ids>` | all | Comma-separated IDs. |
| `--lang en\|ja` | `en` | Starting language. |
| `--bundle <slug>` | `synthetic` | Starting package. `synthetic` means the built-in fixture with no deep link. Any other slug opens `?bundle=<slug>`, and each scenario starts only after that package's "loaded" confirmation (a load failure fails the scenario). |
| `--bundles-dir <dir>` | none | Local bundles for `BM-11`. |
| `--out <file>`, `--md <file>` | none | Write the JSON scorecard or the Markdown summary. |
| `--gpu` | off | Use the host GPU instead of SwiftShader. |
| `--headed` | off | Show the browser window. |
| `--strict-budgets` | off | Fail `BM-01` when it misses 800 ms. |
| `--timeout <ms>` | `8000` | Per-action timeout. |

The harness prints a Markdown summary to stdout and progress to stderr. It exits with `1` if any scenario failed.

### 4.1 Comparing two scorecards

```bash
node apps/web/scripts/bench-ui.mjs --compare /tmp/bench-baseline.json /tmp/bench-main.json [--md delta.md]
```

The output is a Markdown table with one row per scenario plus a total row. Each cell reads `A → B (Δ%)`. A change of at least 10 % and at least 0.5 in absolute terms is marked 🔺 (regression) or 🟢 (improvement). Lower is better in every column. If the two scorecards have different `device` strings or viewports, the output starts with a warning.

```text
| ID | Status A → B | Frame p50 ms | Frame p95 ms | Hitch ms/s | Action p50 ms | Action p95 ms | Errors |
| BM-04 | PASS | 50 → 33.3 (-33.4%) 🟢 | 316.7 → 250 (-21.1%) 🟢 | 825.3 → 790.1 (-4.3%) | ... |
```

You can compare any two shells, for example a web scorecard with an iOS one, as long as you read the `device` line first.

## 5. Mapping the suite onto Block 6 native shells

Block 6 compares three shells (Native SwiftUI + Compose, Expo, NitroUI) on the same Rust core and renderer. Each shell embeds a debug-only **in-app runner** that runs `BM-01` to `BM-12` and writes the v1 scorecard to the app's documents directory, ready to pull with `xcrun devicectl` or `adb pull`.

### 5.1 Instrumentation

| Web harness | iOS (`SwiftUI`) | Android (`Jetpack Compose`) |
| --- | --- | --- |
| `requestAnimationFrame` delta ring buffer | `CADisplayLink` on the main run loop. Record `targetTimestamp − previous targetTimestamp`, and use `timestamp` to detect late frames. Pin `preferredFrameRateRange` to 60 Hz for comparable numbers. | `Window.OnFrameMetricsAvailableListener` (`FrameMetrics.TOTAL_DURATION`), or `JankStats` on top of it. On Compose, register on the activity window. |
| `hitch_ms_per_s` | Same formula. Cross-check against `XCTOSSignpostMetric.scrollingAndDecelerationMetric` hitch ratio in UI tests. | Same formula from `TOTAL_DURATION`. Cross-check against Macrobenchmark `FrameTimingMetric`. |
| Input to next paint | `UIEvent.timestamp` to the next `CADisplayLink` callback, then to the first main-queue task after it. | `MotionEvent.eventTime` to the `FrameMetrics` frame that contains it (`INTENDED_VSYNC_TIMESTAMP + TOTAL_DURATION`). |
| `longtask` observer | Main run-loop observer: stalls of 50 ms or more between `kCFRunLoopAfterWaiting` and `kCFRunLoopBeforeWaiting`. | `Looper.setMessageLogging` or `StrictMode`: main-thread messages of 50 ms or more. |
| `performance.memory` | `task_vm_info.phys_footprint` | `Debug.getPss()` or `ActivityManager.getProcessMemoryInfo` |
| `console` / `pageerror` | `OSLogStore` entries of level `.error` or `.fault` from the app's subsystems, plus crashes. | `Log.e` from the app's tags, plus uncaught exceptions. |
| Playwright actions | `XCUIApplication` gestures driven by the in-app runner, or XCUITest. | `UiAutomator` / Compose test APIs driven by the in-app runner, or Macrobenchmark. |

**Expo** and **NitroUI** use the native frame source of the host platform. Do not use a JS-thread `requestAnimationFrame`, because it misses frames that the UI thread drops. If the shell also has a JS thread, report JS-thread stalls of 50 ms or more as `long_tasks`.

### 5.2 Scenario mapping

| ID | Native trigger |
| --- | --- |
| `BM-01` | Cold launch (process killed, caches dropped). Measure from process start to the first `CADisplayLink` / `FrameMetrics` frame after the 3D map draws. |
| `BM-02` | Accessibility actions on each floor-rail element, sent back to back. |
| `BM-03` | `typeText` with a Japanese input method (commit each kana), Backspace key events, and a language switch while the field keeps focus. |
| `BM-04`–`BM-05` | The same taps. The Demo Walk, reroute and no-route checks read the accessibility tree. |
| `BM-06`–`BM-08` | The same taps. Map pins are tapped through their accessibility elements. App storage is cleared before `BM-08`, and the app is relaunched for the persistence step. |
| `BM-09` | Sheet flick and catch with `XCUICoordinate.press(forDuration:thenDragTo:withVelocity:)` / `UiAutomator.swipe`, followed by a press while the spring is still moving. |
| `BM-10` | Two-finger gesture with one finger on the map and one on the sheet handle (`XCUIElement` multi-touch / `UiAutomator` `MotionEvent` with two pointers). |
| `BM-11` | Bundles copied into the app container (debug builds only), then switched through the package picker. The synthetic fallback relaunches the app. |
| `BM-12` | Landscape rotation; Reduce Motion, Reduce Transparency and Dynamic Type `accessibilityExtraLarge` (iOS); remove animations and font scale 1.5 (Android). |

## 6. Clean-room rules

- The suite uses only the synthetic fixture and generic queries (`といれ`, `locker`, `かいさつ`, …). Tracked files contain no real station, operator, store or agency names, and no private paths.
- Local bundles are read from a directory passed on the command line and served to the page in memory. They are never copied into the repository, `dist/` or a scorecard. Only their slugs and sizes appear in requests. The harness replaces every slug with an anonymous label (`pkg-1`, `pkg-2`, …, and `start-pkg` for `--bundle`) in every check detail, note, failure message and console error before it reaches the scorecard, the Markdown summary or the log, and it never copies toast or station-name text.
- Scorecards contain only metrics and sub-check labels. Store them outside the repository (for example in `/tmp` or as CI artifacts).
