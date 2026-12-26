---
id: N-6
title: Ticket offices aren't shown as lifts, and a route to where you stand arrives
status: claimed
waits_on:
agent: Claude (2026-12-26T07:35Z)
---

# N-6: Ticket offices aren't shown as lifts, and a route to where you stand arrives

## Why

Two small faults in `knz-core`. Checked at `cc34f6e` by reading the code.

- **`mv` is a ticket office, but search calls it a lift.** `classify` in `crates/knz-core/src/search/category.rs` (line 60) puts `mv` with elevators, while `stanavi_icon_of_raw` in the same file (line 565) gives it the ticket icon. `package/poi.rs` (line 299) then marks it as accessible, because lifts are. Someone who looks for a lift can be led to a ticket window. `apps/web-baseline/src/knznav/loader.ts` (line 54) has the same mapping. Routing uses the walking graph, so routes aren't affected.
- **A route whose start is its end never arrives.** Its guidance has one point. `RouteTracker::update` in `crates/knz-core/src/guidance/tracker.rs` (line 198) then finds no segment and gives an endless distance, so the state becomes "drifting" and then "off route" while the traveller stands at the destination.

## Do

1. In a commit of its own: put `mv` with the ticketing categories in `classify`. In web-baseline's `loader.ts`, map it to `info`, where `ticketing` is.
2. In a commit of its own: for a route with one point, let the tracker measure the distance to that point. On the same floor and within the tolerance, the result is on route and arrived, with 0 m left. On another floor it's a wrong floor, as for longer routes. Further away than the tolerance, it drifts and then goes off route, as today.

## Leave alone

- `mv` in `crates/nav-gateway`. There it's the old service's own code and means lifts and escalators.
- `trip.rs`. N-7 changes it. The trip already treats a route with no edges as being at the destination.
- What the tracker does for routes with two or more points.

## Done when

- A place with the category `mv` is a ticketing place, isn't marked accessible unless its data says so, and keeps the ticket icon. `MV` in capitals gives the same.
- It's among the staffed desks (`staff_desks`) that a blocked step-free trip can suggest, as other ticket offices are.
- `check-routing.ts` in web-baseline tests that `mv` maps to `info`.
- Tracker tests cover a one-point route with a fix at the point, one 50 m away, one on another floor and one with a poor accuracy. The first fails on `main`.
- All existing tests pass unchanged.

## Checks

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p knz-core -p knz-nav -p knz-ffi
crates/knz-ffi/wasm-size-gate.sh
(cd apps/web-baseline && npm ci && npm run typecheck && npm run test:routing)
```

The web modules have little room left under the size limits. N-4 measured the WebGPU map at 647,271 of 650,000 bytes. Put your numbers in the PR.

This job shares no source file with N-5 or N-7 to N-10, so they can all run at the same time.

## Ask Daniel first if

- An existing test would have to change.
- A size limit would have to go up.
