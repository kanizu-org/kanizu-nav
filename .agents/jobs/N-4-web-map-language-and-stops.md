---
id: N-4
title: The web map follows the language and says when it has stopped
status: claimed
waits_on:
agent: antigravity (2026-12-26T03:31Z)
---

# N-4: The web map follows the language and says when it has stopped

## Why

Four faults in the web prototype, checked at `dbf53d1` by reading the code.

1. **Place names keep the old language.** After a switch between English, Traditional Chinese, Simplified Chinese and Korean, place names on the map stay as they were. `MarkersLayer.tsx` clears its label cache by `locale`, which is `en` for all four, and a place label's cache key has no language in it. Building names are right.
2. **A 3D floor that can't be decoded or uploaded stops the map in silence.** `step_load` in `crates/knz-ffi/src/map.rs` stores the reason as `build_error`. The C interface reports it as `map_build_failed`, but nothing on the web side reads it.
3. **A lost GPU can leave the map empty in silence.** `recover()` in `apps/web/src/wasm/runtime.ts` removes the canvas, tries once and, if that fails, only writes to the console.
4. **Playback controls stay on.** Once switched on in the developer panel, they show in builds without developer tools too.

## Do

1. Use the language instead of `locale` everywhere the label cache's context is set or compared in `MarkersLayer.tsx`: `invalidateIfNeeded`, both `matchesContext` calls, and the effects that redraw on a change. Change them together, or a label that is still being drawn in the old language gets into the cache.
2. Expose the stored build error to the web once, for example as `takeBuildError()` in `crates/knz-ffi/src/wasm/map.rs`. Have `runtime.ts` read it after `stepLoad`, stop loading, and show a message with a button that reloads the page. Don't throw from `stepLoad`: `runtime.ts` doesn't catch it, and the map would never draw again.
3. The developer page `crates/knz-ffi/web/harness.js` loops forever on the same error. Make it stop and show the error.
4. When GPU recovery fails, wait about a second and try once more. If that fails too, show the same kind of message with the reload button. A tab that is hidden meanwhile must still recover when it is shown again.
5. In `NavSheet.tsx`, show the playback controls only when `DEV_TOOLS` is on as well. Do it where the setting is read, because `check-ux1.ts` tests the setting itself without developer tools.

New texts go into `i18n/strings.json` in all five languages, with `"targets": ["web"]` and the translations nobody has reviewed listed under `_unreviewed`. Then run `node scripts/gen-strings.mjs`. Reuse `loadFailed` where it fits.

## Leave alone

- **The demo walk that starts by itself.** This prototype has no positioning, so without it Start would stay at 0 m, and a test expects it.
- Building labels and their logos.
- Falling back to WebGL2 after a lost GPU. Each backend is a WASM module of its own, so that means opening the package again, and it is a job for later.
- The Android and iOS apps.

## Done when

- A test switches the language from English to Korean while a label is still being drawn, and no English label is left in the cache or on the map. `check-label-cache.ts` is the place for the cache part.
- Tests drive the real `KnzWebRuntime` with a fake map, not a copy of its logic. They cover a `stepLoad` that reports a build error, a recovery that fails once and then works, and one that fails twice. Each ends with the message that belongs to it, or none, and with no endless loop. Add them to the `test` script in `apps/web/package.json`.
- The Rust test that the build error is handed out once (`a_mesh_build_that_fails_is_reported_once_and_drops_the_renderer`) still passes.
- Playback controls don't show without `DEV_TOOLS`, whatever is stored in the browser.

## Checks

```sh
cargo fmt --check
cargo clippy -p knz-ffi --target wasm32-unknown-unknown --no-default-features --features web-gpu -- -D warnings
cargo clippy -p knz-ffi --target wasm32-unknown-unknown --no-default-features --features web-gl -- -D warnings
cargo test -p knz-ffi
crates/knz-ffi/wasm-size-gate.sh
cd apps/web && npm ci && npm run build:wasm && npm run test && npm run test:routing && npm run build
```

`npm run test` isn't part of the automatic checks, so put its result in the PR. A real GPU loss can only be tried in a browser. Say whether you tried one.

This job shares no source file with N-2 or N-3, so all three can run at the same time.

## Ask Daniel first if

- The WASM size gate fails. Its limits are his to change.
- An existing test would have to change.
