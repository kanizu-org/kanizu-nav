# Kanizu project coordination

Use these defaults across `kanizu`, `kanizu-revit`, `kanizu-nav` and `kanizu-ops`. Follow the user's explicit assignments first.

## Assign work

Use a three-role workflow for features, architecture changes, and complex fixes:

- **Architect — Gemini 4 Neon (`gemini-4-neon`, `high`):** Coordinates work, drafts designs, consolidates review feedback into a constrained final spec, checks stage milestones, and handles final git/PR hygiene.
- **Programmer — GPT-6.3 Astra (`gpt-6.3-astra`, `high`):** Performs read-only design review, then implements in stages inside an isolated branch/worktree strictly within the finalized spec (no `xhigh` for coding; avoid speculative or overly defensive boilerplate). Prefer Pi Agent when enabled; otherwise use Codex with explicit conciseness constraints.
- **Veteran — GPT-6.3 Astra (`gpt-6.3-astra`, `xhigh`) or Claude Opus 5.5 (`claude-opus-5-5`, `high`):** Runs parallel final acceptance alongside the Architect. Acceptance criterion: **pass if there are no blocking bugs** (skip non-blocking nitpicks).

Supporting roles:
- **Claude Opus 5.5 (`claude-opus-5-5`):** Complex debugging, refactoring, parallel implementation, and cross-family Veteran review.
- **Claude Fable 5.2 (`claude-fable-5-2`):** UI, UX, interaction, and design systems. Agree on design before implementation.

For trivial or single-file fixes, skip the multi-stage design loop and run a single implementation pass plus one blocking-bugs-only review. Check model availability and credits before delegating; if a requested model is unavailable or out of quota, tell the user before switching. Do not substitute silently.

## Pick up a job

Jobs that are ready for an agent are in [`.agents/jobs/`](.agents/jobs/README.md). When Daniel names a job id such as `N-1`, read that folder's `README.md` and the job's file before you do anything else, and claim the job the way the README says.

## Run an arena

Use Astra, Opus and Neon as the default candidates and cross-judge pool. Exclude Fable from both roles to control cost unless the user explicitly requests it. Set evaluation criteria first, give each candidate the same brief and a separate workspace, and choose a cross-judge from a different model family than the coordinator. Explain the deciding tradeoff and verify the combined result.

## Build Rust with MrBoxington

Use MrBoxington (`mbx`) for every Rust build, check, test and Clippy run. Run `mbx build`, `mbx check`, `mbx test` or `mbx clippy` with the project's usual flags. Before running scripts that invoke Cargo, use `mbx doctor` to verify the Cargo shim is active.

Respect the project's pinned toolchain. If the workspace has no pin and rustup has no default, set `RUSTUP_TOOLCHAIN` to a compatible installed version for the command.

If a custom Cargo `build-dir` puts intermediates outside the managed target directory, MrBoxington can report `absolute path has no stable cache mapping` and skip caching. In that case, run the command from the Rust workspace root with the build directory set to the managed target. For example, run `CARGO_BUILD_BUILD_DIR="$PWD/target" mbx check --locked` on Linux. Keep this override local to the build.

## Work on main

Use `main` as the only permanent development branch. Start isolated tasks from current `origin/main`, use short-lived branches or worktrees for parallel work, and target PRs at `main`.

A merge never authorizes a tester preview or stable release. Unsigned rolling `dev-latest` pre-releases may publish automatically from `main` without replacing signed stable `Latest` releases. Pin development builds, tester previews and stable releases to a full commit SHA, and record check results and compatibility evidence for that commit. Get explicit approval for the channel, version and commit before publishing tester previews or stable releases. Roll back by releasing a known good commit under a higher version.

## Keep test data offline

Use delivered Kanizu data only for local work and tests. Keep it outside the checkout. Never commit, upload or publish it, including archives, exports, screenshots, logs and other outputs that contain it. Use synthetic fixtures for shared tests. On the Linux workstation, `kanizu-test` runs `mbx test --locked` with private paths from `~/.config/kanizu/testdata.sh`.

## Handle pull requests

Check conflicts, reviews and CI. Fix straightforward issues within scope. Get explicit user authorization before merging, force-pushing or sending messages unless the user has already authorized that action.
