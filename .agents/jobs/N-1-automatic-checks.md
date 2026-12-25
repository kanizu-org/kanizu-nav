---
id: N-1
title: Run the Linux checks on every PR again
status: claimed
waits_on:
agent: antigravity (2026-12-25T12:17Z)
---

# N-1: Run the Linux checks on every PR again

This job lands first and alone, because it reformats files across the Rust crates.

## Why

`.github/workflows/ci.yml` starts only by hand, so nothing checks a PR. Checked at `37dceb0`: `cargo fmt --all -- --check` fails on 21 files, so the workflow would stop at its `Format check` step today. The later steps have not been run on this commit, so more may fail.

The file says the triggers were removed to save Actions minutes. The repository is public now, and [GitHub doesn't charge public repositories for standard runners](https://docs.github.com/en/billing/concepts/product-billing/github-actions).

## Do

1. Run `cargo fmt --all` and commit the result alone, with no other edits in that commit.
2. Pin the Rust version in a `rust-toolchain.toml` with `rustfmt` and `clippy`, so a new Rust release can't turn the checks red by itself. The `kanizu` repository does the same. Make every workflow that installs `stable` use the pin, including the extra targets it adds (such as `wasm32-unknown-unknown`).
3. Add `pull_request` and `push` to `main` as triggers of `ci.yml`. Keep `workflow_dispatch` and its `source_commit` input working.
4. For PRs, cancel an older run when a new commit arrives. The `concurrency` block now has `cancel-in-progress: false`.
5. Update the comment at the top of `ci.yml`, and the "Internal builds" section of `README.md`.
6. Fix what the checks then find, if the fix is small and clear. Report the rest in the PR.

## Leave alone

- `ios.yml` and `android-apk.yml` stay manual.
- `dev-release.yml` publishes from `main`. Change nothing there but the toolchain line.
- Don't skip, disable or loosen a test, a lint or a size gate to get a green run.
- Repository settings, such as required checks, are Daniel's.

## Done when

- Opening a PR starts all three `ci.yml` jobs: Rust, Android, and Web & Ops Console.
- They pass on this job's own PR, or the PR lists what still fails and why.

## Checks

The commands are the steps of `ci.yml`. Start with these:

```sh
cargo fmt --all -- --check
scripts/theme-parity.sh --strict-map-route
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Ask Daniel first if

- A size gate fails, because raising a limit is a product decision.
- A failing check needs a change in how the app behaves.
