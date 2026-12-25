# Jobs for coding agents

Each file in this folder is one job for one agent. Daniel starts an agent on a job by its id and merges the result. The job files on `main` are the list. To see it:

```sh
grep -H -E '^(title|status|waits_on):' .agents/jobs/N-*.md
```

This repository is public. Job files, commits and PRs hold only what its code and issues already show.

## Status

| `status` | Meaning |
|---|---|
| `open` | Ready to start, unless its branch exists (see below). |
| `waiting` | Not yet. `waits_on` says for what. |
| `claimed` | Set on the job's branch by the agent doing it. |
| `done` | Set in the job's own PR, so `main` says done once Daniel merges. |

## Do a job

1. **Read** the job file on the latest `origin/main`. Start only if it says `open`.
2. **Check that it is free.** Any output means another agent has it, so stop and tell Daniel:

   ```sh
   git ls-remote --heads origin agent/N-1
   ```

3. **Claim it before you work.** In the job file, set `status: claimed` and `agent:` to your tool and the UTC time. Commit only that, and push without force:

   ```sh
   git fetch origin main
   git switch -c agent/N-1 origin/main
   # edit .agents/jobs/N-1-*.md, then:
   git commit -am "N-1: claim"
   git push origin HEAD:refs/heads/agent/N-1
   ```

   If GitHub rejects the push because the branch exists, another agent claimed the job first. Stop and tell Daniel.
4. **Work on that branch only**, inside the job's scope. Don't edit files that are held (below).
5. **Run the job's checks.** If you can't run one, name it and say why.
6. **Finish.** Set `status: done`, push, and open one PR against `main` titled `N-1: <title>`. Say what changed, which checks you ran with their results, and what you couldn't check.
7. **Stop there.** Another agent reviews the PR, and Daniel merges it. Push review fixes to the same branch.

The branch is the claim because a status changed on an unmerged branch doesn't show on `main`, while a branch name shows to everyone at once. To free an abandoned job, Daniel deletes its branch.

If you can't push or open a PR, commit on your local `agent/N-1` branch and tell Daniel. The job isn't claimed until the branch is on GitHub. Don't use a fork or another branch name.

## Rules for these jobs

[`AGENTS.md`](../../AGENTS.md) applies, with two differences:

- **One agent, one job.** Skip the three-role workflow and the arena. The PR review takes their place.
- **No `mbx` in a cloud workspace?** Run the same command with `cargo` and say so in the PR.

A job never covers merging, force-pushing, releasing, changing repository settings or adding a dependency that the job doesn't name.

This repository has no cloud setup file yet, so install what a job's checks need in your own workspace. The iOS app builds only on macOS, through the manual `iOS` workflow.

## Held by other work

Don't edit these files until the work is merged. Look at the [open PRs](https://github.com/kanizu-org/kanizu-nav/pulls) too, because this list can lag.

Nothing is held today.

## Add a job

Copy [`TEMPLATE.md`](TEMPLATE.md) to `N-<next number>-<short-name>.md`. Check every claim against the current code first, because issues and plans go out of date.
