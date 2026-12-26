---
id: N-3
title: Lift, escalator and stair guidance uses one height scale
status: claimed
waits_on:
agent: antigravity (2026-12-26T03:02Z)
---

# N-3: Lift, escalator and stair guidance uses one height scale

## Why

A package holds two kinds of height. `Level.z_m` is the height above the datum, as the exporter wrote it. Everything in the package frame, such as graph nodes, the position estimate and the barometer altitude, has `manifest.anchor.elev_m` taken off. Two crates compare the two kinds directly. Checked at `dbf53d1` by reading the code.

- **`crates/knz-nav/src/trip.rs`:** `step_transition`, `detect_wrong_stop` and `compute_ride_fraction` compare level heights with `baro_altitude_m` and `vertical_z_m`.
- **`crates/knz-position/src/engine.rs`:** the same mix decides whether the barometer agrees with a new floor, among other things.

Where the anchor height is more than about 0.8 m from zero, the app can say that someone is riding while they still wait at the lift, or never notice the ride going up. Where the anchor height is close to one storey, it can say "stay on" at the right floor. This needs live sensors, which are off by default. The fixtures in `knz-core`'s `testkit.rs`, which both crates' tests use, have an anchor height of 0, so no test there sees it.

## Do

1. In `knz-core`, add one helper that gives a level's height in the package frame, which is `Level.z_m` minus `manifest.anchor.elev_m`. Say in the comment on `Level.z_m` which of the two it holds.
2. In `trip.rs`, use the helper wherever a level height meets the barometer altitude or `vertical_z_m`. Both ends of a comparison have to be in the package frame.
3. In `engine.rs`, check every use of `z_m` of a level or floor group. At `dbf53d1` they are at lines 1260, 1263, 1881, 1976, 2017, 2142 and 2304. Differences between two level heights, such as in `topology.rs`, are right as they are.
4. In a commit of its own: in `Topology::build` (`crates/knz-position/src/topology.rs`), give an escalator the walking length `run.max(dz * STAIR_RUN_PER_RISE)`, as stairs have and as `expand` in `hmm.rs` already uses. Today one step can move part of the position guesses to the other floor when the escalator is drawn shorter than a step. Lifts keep their length. The comment at the top of `hmm.rs` that says steps never enter an escalator is out of date, so correct it.
5. In a commit of its own: after `scan_anchor_with_level` applies the direction that a sign faces, `estimate()` must return that direction too. Today only the returned copy has it until the next sensor reading. Updating `self.last` is the smallest change.

## Leave alone

- The value of `Level.z_m`, the manifest and the JSON that `knz-ffi` returns. The renderer, the apps and the exporter rely on the height above the datum.
- `Trip::tick` and the phone apps. Other work changes them.
- `ANCHOR` in `testkit.rs`. Give new tests their own anchor height, so that existing tests keep theirs.

## Done when

- New tests run with anchor heights of 35, 4 and -10 m and cover a lift ride down, a lift ride up, and a lift from 1F to 3F that doesn't say "stay on" at 3F. They fail on `main` for at least one anchor height each.
- An engine test with an anchor height that isn't 0 shows that a floor change isn't accepted more than half a storey away from the new floor.
- For an escalator drawn 0.3 m long, one step past its foot puts no position guess upstairs. Without a barometer, walking up it still ends in a floor suggestion.
- After a scan with a facing direction, `estimate()` gives that direction.
- All existing tests pass unchanged.

## Checks

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p knz-core -p knz-nav -p knz-position -p knz-ffi
crates/knz-ffi/wasm-size-gate.sh
```

Put the test counts in the PR. Nobody has tried this with a phone in a building, so say that too.

This job shares no source file with N-2 or N-4, so all three can run at the same time.

## Ask Daniel first if

- An existing test would have to change.
- The fix seems to need a change to the package format or to what `knz-ffi` returns.
