---
id: N-2
title: Show building logos on Android and iOS
status: claimed
waits_on:
agent: antigravity (2026-12-26T04:01Z)
---

# N-2: Show building logos on Android and iOS

## Why

A `.knznav` package can carry a logo for a building near the station. The web app draws it to the left of the building's name. Android and iOS draw only the name. Checked at `dbf53d1`: neither app calls `map.label_logo`, and their `LabelInfo` models don't read the catalog's `logo` field.

## What exists

- **Core:** `map.labels_catalog` gives each building label an optional `logo` path. `map.label_logo` takes `{label_id}` and returns `{logo: null | {path, mime, base64}}`, already checked against the package checksum. `crates/knz-ffi/include/knz_ffi.h` documents both.
- **Web, the reference:** `apps/web/src/components/map/buildingLabels.ts`. The logo is 16 pt, with a 4 pt gap before the name, scaled to fit without distortion.
- **Android:** `LabelInfo` in `core/Models.kt`, and `rasterizeLabelBitmap` in `map/MapOverlay.kt`.
- **iOS:** `LabelInfo` in `Core/Models.swift`, and the label drawing in `Map/MapOverlay.swift`.

## Do

1. Read `logo` in both `LabelInfo` models.
2. Fetch and decode a label's logo once per package, away from the drawing path. Drop it when the package changes.
3. Draw it left of the name with the web's sizes. The label stays centred on its point, logo included.
4. If the logo arrives after the name was cached as a bitmap, redraw that label.
5. If a logo is missing, broken or can't be decoded, show the name alone, as today.

A logo can be PNG or SVG. Do PNG in this job. Neither platform's standard image decoder reads SVG, so SVG logos fall back to the name alone.

## Leave alone

- The Rust core and the C header. They already offer what this needs.
- Label placement and decluttering, which Rust decides.
- The web app.

## Done when

- A building label with a PNG logo shows logo and name on both platforms, and one without looks as it does now.
- Unit tests on both platforms cover reading `logo`, the sprite size with and without it, and the fallback.
- Test logos are drawn for the test. No real company's logo is committed.

## Checks

```sh
cd apps/android && ./gradlew compileDebugKotlin testDebugUnitTest -x knzNative
```

This needs Java 21 and the Android SDK. iOS can't be built on Linux: say in the PR that Daniel, or an agent he allows, needs to start the `iOS` workflow on the branch, and that the iOS part is unbuilt until then.

## Ask Daniel first if

- You want SVG logos too, since that takes a new library or a renderer in the Rust core, which has a size limit.
