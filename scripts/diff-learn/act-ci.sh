#!/bin/sh
# CI_CMD stub for the act stage, run in the promotion worktree: logs the branch; a branch with "ci-always" is always
# red, one with "ci-once" is red on its first run only (the marker lives outside the worktree, in CI_STATE).
branch=$(git rev-parse --abbrev-ref HEAD)
echo "ci $branch" >>"$CI_LOG"
case $branch in
  *ci-always*) echo "red: always"; exit 1 ;;
  *ci-once*)
    mkdir -p "$CI_STATE"
    if [ ! -f "$CI_STATE/once" ]; then touch "$CI_STATE/once"; echo "red: once"; exit 1; fi ;;
esac
echo "ci ok"
