#!/usr/bin/env bash
set -euo pipefail
check="$(cd "$(dirname "$0")" && pwd)/checkout-release.sh"
repo=$(mktemp -d)
trap 'rm -rf "$repo"' EXIT
git init -q -b main "$repo"
cd "$repo"
git config user.name Test
git config user.email test@example.invalid
git config commit.gpgsign false
git commit -qm initial --allow-empty
first=$(git rev-parse HEAD)
git checkout -qb topic
git commit -qm topic --allow-empty
side=$(git rev-parse HEAD)
git checkout -q main
git merge -q --no-ff -m merge topic
main=$(git rev-parse HEAD)
reject() {
  if GITHUB_REF="$1" SOURCE_COMMIT="$2" bash "$check" 2>/dev/null; then exit 1; fi
  test "$(git rev-parse HEAD)" = "$main"
}
reject refs/heads/topic "$first"
reject refs/heads/main "$side"
reject refs/heads/main main
reject refs/heads/main 'bad; echo bad'
GITHUB_REF=refs/heads/main SOURCE_COMMIT="$first" bash "$check"
test "$(git rev-parse HEAD)" = "$first"
echo "Verified pinned main checkout and rejection of invalid refs and side commits."
