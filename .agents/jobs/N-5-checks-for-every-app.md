---
id: N-5
title: The automatic checks test the ops console and all of the web app
status: claimed
waits_on:
agent: antigravity (2026-12-26T05:50Z)
---

# N-5: The automatic checks test the ops console and all of the web app

## Why

Some tests in this repository never run on a PR, so they can break without anyone seeing it. Checked at `cc34f6e` by reading the code.

- **Ops console:** `ci.yml` runs only `check:tokens`. It never runs `typecheck`, `build`, `test:helmert` or `test:logic`.
- **Web app:** `ci.yml` runs `test:routing` and the build, but not `npm test`, which holds about twenty test scripts. `test:rail` is in neither.
- **`scripts/checkout-release.test.sh`:** nothing runs it, though the workflows use the script that it tests.
- **`crates/knz-ffi/web/smoke.mjs`:** it reads the frame record as 72 bytes (lines 135, 341 and 364), while `knz-web.js` says `FRAME_BYTES = 96`. This browser test is run by hand, so nobody noticed.
- **Cargo:** `Cargo.toml` says `rust-version = "1.82"`, while the toolchain is pinned to 1.100.0. `Cargo.lock` holds serde 1.0.229, which has been withdrawn from crates.io.
- **READMEs:** `README.md` counts 6 crates and leaves out `knz-nav`, doesn't mention `apps/ios`, and says that `apps/web` draws with Three.js. The crate table in `crates/README.md` leaves out `knz-nav` too.

## Do

Make each step a commit of its own.

1. In `.github/workflows/ci.yml`, add a separate job for the ops console: `npm ci`, `check:tokens`, `typecheck`, `test:helmert`, `test:logic`, `build`. Give it its own npm cache path, and move the token check there from the `web` job. Copy the other jobs' checkout steps, read-only permissions and time limit.
2. In the `web` job, run `npm test` after the WASM build. Add `test:rail` to the `test` script in `apps/web/package.json`.
3. Run `scripts/checkout-release.test.sh` in one of the jobs.
4. In `smoke.mjs`, use `FRAME_BYTES` from `knz-web.js` instead of 72. In the code that runs inside the page, pass the number in.
5. Set `rust-version` to the pinned toolchain's version. Fix what Clippy then asks for only if it's a few lines outside the files that N-6, N-7 and N-9 change.
6. Find out why serde 1.0.229 was withdrawn, and say so in the PR. Then move `serde`, `serde_core` and `serde_derive` to a version that isn't withdrawn, with `cargo update -p`. Nothing else in `Cargo.lock` should move.
7. Correct the two READMEs. Read `apps/web/README.md` against the code too, because it still lists a Three.js folder.

If a test that never ran now fails, find out which side is wrong. Fix a test that is out of date. If the app is wrong, fix it here only if it's a few lines outside the files that N-10 changes. Otherwise leave that one test out of the workflow and name it in the PR.

## Leave alone

- The Android and iOS workflows, and anything about releases or signing.
- The size limits in the gates.
- `apps/web/src/state/cueDispatcher.ts` and `apps/web/scripts/check-cue-dispatcher.ts`. N-10 changes them.

## Done when

- The PR's own CI run shows the ops console job and the whole web test list, and both pass.
- A deliberate error in an ops console test turns that job red. Try it on your machine, not in the PR.
- `smoke.mjs` has no frame size written as a number.
- `Cargo.lock` holds no withdrawn serde.
- Both READMEs list the seven crates.

## Checks

```sh
(cd apps/ops-console && npm ci && npm run check:tokens && npm run typecheck && npm run test:helmert && npm run test:logic && npm run build)
(cd apps/web && npm ci && npm run build:wasm && npm test && npm run test:routing && npm run build)
scripts/checkout-release.test.sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
crates/knz-ffi/wasm-size-gate.sh
```

`crates/knz-ffi/browser-smoke.sh` needs Playwright and a graphics adapter. Run it if your machine has them, and otherwise say that you didn't.

This job shares no source file with N-6 to N-10, so they can all run at the same time.

## Ask Daniel first if

- A check needs a secret, a paid runner or more permissions.
- The serde update pulls in another package.
