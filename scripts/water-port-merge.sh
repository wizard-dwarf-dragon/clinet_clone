#!/usr/bin/env bash
# Rebuild the three-way merge for the Improved Water port, from scratch, into $1 (default
# ./water-port-merge).
#
# Why a merge at all: benilla-octo's history is one squash of an old upstream, so git has no
# common ancestor with deepthought84/benilla-watershader and `git merge` has nothing to work
# from. Both forks DO descend from samwhosung/benilla, though, so the ancestor exists -- it is
# just not in our object store. This stitches one together: three commits (base, ours, theirs)
# with the base as the parent of the other two, after which an ordinary `git merge` is a real
# three-way merge and conflicts appear only where both forks touched the same hunk.
#
# The result is a scratch repo. Nothing here writes to benilla-octo.
set -euo pipefail

OUT="${1:-$PWD/water-port-merge}"
UPSTREAM=https://github.com/samwhosung/benilla
THEIRS=https://github.com/deepthought84/benilla-watershader
OURS="$(git rev-parse --show-toplevel)"

rm -rf "$OUT"
mkdir -p "$OUT"
cd "$OUT"

echo "== cloning $THEIRS (history only, blobs on demand)"
git clone -q --no-checkout --filter=blob:none "$THEIRS" theirs-clone
git -C theirs-clone remote add up "$UPSTREAM"
git -C theirs-clone fetch -q --filter=blob:none up

BASE="$(git -C theirs-clone merge-base HEAD up/main)"
echo "== merge base with upstream: $BASE"
echo "   his delta:  $(git -C theirs-clone rev-list --count "$BASE"..HEAD) commits"
echo "   upstream ahead of it by $(git -C theirs-clone rev-list --count "$BASE"..up/main)"

git init -q -b base repo
cd repo
git config user.email merge@local
git config user.name merge

echo "== base tree"
git -C ../theirs-clone archive "$BASE" | tar x
git add -A -f >/dev/null
git commit -q -m "base: samwhosung/benilla $BASE"

echo "== ours (benilla-octo HEAD, tracked files only)"
git checkout -q -b ours
find . -mindepth 1 -maxdepth 1 ! -name .git -exec rm -rf {} +
git -C "$OURS" archive HEAD | tar x
git add -A -f >/dev/null
git commit -q -m "ours: benilla-octo $(git -C "$OURS" rev-parse --short HEAD)"

echo "== theirs (benilla-watershader HEAD)"
git checkout -q -b theirs base
find . -mindepth 1 -maxdepth 1 ! -name .git -exec rm -rf {} +
git -C ../theirs-clone archive HEAD | tar x
git add -A -f >/dev/null
git commit -q -m "theirs: benilla-watershader"

echo "== merging"
git checkout -q ours
git merge --no-commit --no-ff theirs >/dev/null 2>&1 || true
echo
echo "conflicted files:"
git diff --name-only --diff-filter=U | sed 's/^/  /'
echo
echo "repo: $OUT/repo   (branch ours, mid-merge)"
