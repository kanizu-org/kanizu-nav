# Kanizu project coordination

Use these defaults across `kanizu`, `kanizu-revit`, `kanizu-nav` and `kanizu-ops`. Follow the user's explicit assignments first.

## Assign work

- **GPT-6.3 Astra** (`gpt-6.3-astra`) coordinates work, plans changes, owns architecture, and independently reviews and audits the results. Check shared data contracts and verify the combined changes across affected repositories.
- **Claude Opus 5.5** (`claude-opus-5-5`) and **Gemini 4 Neon** (`gemini-4-neon`) share implementation. Use Opus for complex debugging, refactoring and PR follow-up. Use Neon for parallel implementation, testing and optimization. Give each task one owner and balance assignments against available quota.
- **Claude Fable 5.2** (`claude-fable-5-2`) handles UI, UX, interaction and design systems. For work that needs design, agree on the design before implementation.

Check model availability before delegating. If a requested model is unavailable or out of quota, tell the user before switching. Do not substitute silently.

## Run an arena

Use Astra, Opus and Neon as the default candidates and cross-judge pool. Exclude Fable from both roles to control cost unless the user explicitly requests it. Set evaluation criteria first, give each candidate the same brief and a separate workspace, and choose a cross-judge from a different model family than the coordinator. Explain the deciding tradeoff and verify the combined result.

## Build Rust with MrBoxington

Use MrBoxington (`mbx`) for all Rust builds, checks, tests and Clippy runs. Run `mbx build`, `mbx check`, `mbx test` or `mbx clippy` with the project's usual flags. For scripts that invoke Cargo, use `mbx doctor` to verify the Cargo shim is active first. Respect the project's pinned toolchain. If the workspace has no pin and rustup has no default, use `mbx +<installed-toolchain> <command>`.

## Handle pull requests

Check conflicts, reviews and CI. Fix straightforward issues within scope. Get explicit user authorization before merging, force-pushing or sending messages unless the user has already authorized that action.
