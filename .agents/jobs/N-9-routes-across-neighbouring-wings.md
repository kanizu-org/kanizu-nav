---
id: N-9
title: The route line stays visible across neighbouring wings
status: claimed
waits_on:
agent: Claude (2026-12-26T07:35Z)
---

# N-9: The route line stays visible across neighbouring wings

## Why

In a station made of several buildings, the same storey can lie a little higher in one wing than in the next. The map shows such floors together: `floors_are_siblings` in `crates/knz-scene/src/scene.rs` allows up to 1.5 m between them, or 3.5 m when they have the same ordinal. The route isn't drawn by the same rule. Checked at `cc34f6e` by reading the code.

- **Line and pins:** in 2D, `runs_where` and `visible_pins_dyn` in `crates/knz-scene/src/route.rs` keep only what lies at the active floor's own height. The other wing is on the map, but the route through it and the pin at its end are missing. The 3D view of a single floor compares heights in the same way.
- **Landmark labels:** `nearest_pois` in `crates/knz-ffi/src/map/nav.rs` asks for the floor at a height and gets only the first one. When two wings have a floor at exactly the same height, places in the second wing never get their label kept on the map near a turn.

## Do

1. In a commit of its own: give the ribbon the heights of all floors that are shown together with the active one, taken from the scene's own rule. Use them in 2D and in the 3D view of a single floor, for the line and for the pins. Each stretch stays at its own floor's height.
2. Check that the cached line is built again when the set of shown floors changes (`RibbonKey` in `scene.rs`).
3. In a commit of its own: let `nearest_pois` accept a label on any floor at that height, and still pick the nearest ones.

## Leave alone

- `floors_are_siblings` and its limits, and `floor_at`. Much else relies on them.
- `knz-render`, and the order in which floors are drawn. Neighbouring wings have a drawing fault there too, and that needs a picture-by-picture comparison on a graphics card. It isn't part of this job.
- The full 3D view, the cutaway plane, and the faint preview of the next floor near a lift or stair.

## Done when

- A scene test has wing A at 0 m and wing B at 0.8 m, in different buildings, and a route from A to B. In 2D, the line runs to its end and both pins show, whichever of the two floors is active. This fails on `main`.
- The same test with the wings at -0.8 m, and at 3 m with the same ordinal, passes too.
- A floor right above or below in the same building still shows only its own part of the route.
- When the floors shown change, the line changes with them.
- A test with two wings at the same height keeps the label of the nearest place in the second wing.
- For a station with one building, the line and pins come out exactly as before. All existing tests pass unchanged.

## Checks

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p knz-ffi --features render --all-targets -- -D warnings
cargo test -p knz-scene -p knz-render -p knz-ffi
cargo test -p knz-ffi --features render
crates/knz-ffi/wasm-size-gate.sh
```

Some renderer tests need a graphics adapter. If yours has none, name the tests that didn't run.

The web modules have little room left under the size limits. N-4 measured the WebGPU map at 647,271 of 650,000 bytes, and this job adds code to it. Put your numbers in the PR.

This job shares no source file with N-5 to N-8 or N-10, so they can all run at the same time.

## Ask Daniel first if

- A size limit would have to go up.
- An existing test would have to change.
- The fix seems to need a change in `knz-render`.
