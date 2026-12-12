#!/usr/bin/env bash
# Run immediately after actions/checkout of the workflow dispatch commit with full history.
set -euo pipefail
if [[ "$GITHUB_REF" != refs/heads/main || ! "$SOURCE_COMMIT" =~ ^[0-9a-f]{40}$ ]] ||
   ! git rev-list --first-parent HEAD | grep -Fx "$SOURCE_COMMIT" >/dev/null; then
  echo 'Pinned builds require a full commit SHA on the first-parent history of main.' >&2
  exit 1
fi
git checkout --quiet --detach "$SOURCE_COMMIT"
test "$(git rev-parse HEAD)" = "$SOURCE_COMMIT"
echo "Building $SOURCE_COMMIT"
if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
  echo "Source commit: $SOURCE_COMMIT" >> "$GITHUB_STEP_SUMMARY"
fi
