---
id: N-7
title: A paused or finished trip doesn't report a lost signal
status: claimed
waits_on:
agent: Claude (2026-12-26T07:35Z)
---

# N-7: A paused or finished trip doesn't report a lost signal

## Why

Two faults in `crates/knz-nav/src/trip.rs`. Checked at `cc34f6e` by reading the code.

- **Pausing looks like losing the signal.** `Trip::tick` ages the position in live mode, and after 20 seconds without one it switches to step by step and says so. It does this while the trip is paused or has arrived too, when no new position is expected. `Resume` moves the trip's start time, but not the time of the last position, so a trip that was paused for a while can lose its signal on the first tick after it goes on. The web app's demo walk runs in live mode and ticks while it's paused, so people can see this today.
- **The floor strip can put a connector on the wrong floor.** `build_strip` pairs the route's lifts and stairs with the strip's floors by their position in the two lists. It also looks only at the start of each stretch. A route that ends where a lift or stair lets out leaves out the destination floor, and a connector between two levels of the same floor shifts every connector after it.

## Do

1. In a commit of its own: in `Trip::tick`, don't age the confidence or switch to step by step while the phase is paused or arrived.
2. In the same commit: after `Resume`, count silence from the moment of resuming. Do the same where a trip goes on by itself after a pause, if that path needs it. A trip that had no position yet when it was paused must not count the pause either.
3. In a commit of its own: in `build_strip`, include the last point's floor, and put each connector on the floor that it leaves, found by its floors and not by its place in the list. If a route visits a floor twice, each visit keeps its own connector.

## Leave alone

- The 20 seconds, the other limits in the config and the text of the cues.
- A trip that is blocked. It has rules of its own, and existing tests hold them.
- Demo mode's own clock, which already allows for a pause.
- The apps. Android and iOS don't tick in live mode yet. That comes later and needs this job first.
- The strip's JSON fields. The apps already draw a very short stretch at a minimum width.

## Done when

- A live trip that gets a position, is paused, and is ticked for 60 seconds stays in live mode, with no cue and no prompt to fix the position. This fails on `main`.
- After `Resume`, it takes a full 20 seconds of silence before the trip switches, and then it says so once.
- The same holds for a trip that has arrived and is ticked for 60 seconds.
- A live trip that isn't paused still switches after 20 seconds. The existing test for this passes unchanged.
- Strip tests cover a route that ends where a lift lets out, a connector between two levels of one floor followed by a lift, and a route that comes back to its first floor. The shares still add up to 1.
- All existing tests pass unchanged.

## Checks

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p knz-nav -p knz-ffi
crates/knz-ffi/wasm-size-gate.sh
(cd apps/web && npm ci && npm run build:wasm && npm test && npm run test:routing)
```

Also start the web app, pause the demo walk for 30 seconds and look at the banner. Say in the PR what you saw.

The web modules have little room left under the size limits. N-4 measured the WebGPU map at 647,271 of 650,000 bytes. Put your numbers in the PR.

This job shares no source file with N-5, N-6 or N-8 to N-10, so they can all run at the same time.

## Ask Daniel first if

- An existing test would have to change.
- A size limit would have to go up.
