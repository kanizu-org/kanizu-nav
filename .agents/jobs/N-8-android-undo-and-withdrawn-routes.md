---
id: N-8
title: On Android, Undo goes back to the same spot and withdrawn routes are noticed
status: claimed
waits_on:
agent: Claude (2026-12-26T07:35Z)
---

# N-8: On Android, Undo goes back to the same spot and withdrawn routes are noticed

## Why

Two faults in the Android app that its tests can't see. Checked at `cc34f6e` by reading the code. The paths below are under `apps/android/app/src/main/kotlin/dev/kanizu/nav/`.

- **Undo starts the demo walk again from the beginning.** After someone ends a demo walk and taps Undo, `undoEndNav` in `state/StationController.kt` restores the old trip with its old `routeRevision`. Planning the route again has moved the core's revision, so `syncRouteRevision` sees a difference, fetches the guidance and puts the walk at 0 m. The fake session in the tests sends no revision that moves, so the tests pass.
- **Errors from the core arrive wrapped.** `callBlocking` in `sensors/SessionDispatcher.kt` returns `executor.submit { … }.get()`, which wraps every error in an `ExecutionException`. In the real app, `catch (e: KnzException)` in `refreshRouteWarnings` and `scrub` therefore never matches, and the code for "this route is gone" doesn't run. The tests call the fake session directly, so they don't see it.

## Do

1. In a commit of its own: in `callBlocking`, throw the original error instead of the `ExecutionException` around it. Check the other callers of `KnzException` in the app for code that relied on the wrapping.
2. In a commit of its own: first let the fake session (`FakeSession` in the tests' `state/Fixtures.kt`) return a `route_revision` that moves when a route is planned or cleared, as the core's does. Read `crates/knz-ffi/src/api.rs` for when that is. Then write the Undo test and see it fail.
3. In `undoEndNav`, when the core's reply holds a revision and no guidance, take that revision over into the restored trip, so the walk stays where it was. When the reply does hold guidance, the route changed, and today's behaviour is right.

## Leave alone

- iOS. It has the same Undo fault, but it can't be built on Linux. Say in the PR that it's still open there.
- These files, which PR #136 (N-2) changes: `StationViewModel.kt`, `core/Models.kt`, `ui/StaNaviApp.kt` and everything in `map/`.
- Undo in live mode, which plans again from where the traveller is now.
- `callAsync`, which doesn't wrap errors.

## Done when

- A test ends a demo walk halfway, taps Undo, runs a few more steps of the walk, and finds it going on from the same spot. It fails on `main` once the fake session's revision moves.
- A test calls the session through a real `SessionDispatcher` and gets a `KnzException` with its code.
- The existing tests for a withdrawn route also run with the fake session inside a `SessionDispatcher`.
- An Undo after the route has changed still starts from the new route's guidance.
- All existing tests pass. If a test only passed because the fake's revision stood still, change it and say so in the PR.

## Checks

```sh
cd apps/android && ./gradlew compileDebugKotlin testDebugUnitTest -x knzNative
```

Nobody has tried this on a phone, so say that in the PR.

This job shares no source file with N-2, N-5 to N-7, N-9 or N-10, so they can all run at the same time.

## Ask Daniel first if

- The fix seems to need a change in the Rust core.
- You have to change one of the files that PR #136 changes.
