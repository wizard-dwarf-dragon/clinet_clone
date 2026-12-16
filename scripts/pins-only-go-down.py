#!/usr/bin/env python3
"""The build check's pinned numbers only go down (restructure-plan.md, phase 0).

The build check (crates/tools/build-check) fails when the code has more rendering reach-ins, or more
files in a mixed crate, than its pinned lists allow. Nothing in it stops someone from raising a pin
by hand in the same change. This check closes that gap: it walks every commit since the base and
compares each commit's pinned lists with its parent's, then the working tree's with the last
commit's. It fails if any count went up, any file was added or any list was deleted, anywhere on
that way.

    scripts/pins-only-go-down.py [BASE]

BASE is a commit or branch to start from. Without it, the fork point with `main` is used, or the last
commit (HEAD) when there is no `main` here (a single-branch clone). A list a commit's parent does
not have yet starts at that commit and is not compared. Outside a git checkout (a downloaded archive)
there is no history to compare, and the check says so and passes.

What this does not see: a change to how the build check counts (crates/tools/build-check) followed
by lowering the pins. Such a change is a change of our rules, reviewed as one.
"""

import subprocess
import sys
from pathlib import Path

PINNED = "crates/tools/build-check/pinned"
# The counted lists, each line "folder kind count": the rendering reach-ins, Bevy's rendering types
# named outside the adapters, and the files of the mixed crates that use an adapter.
COUNTED = [f"{PINNED}/reach-ins.txt", f"{PINNED}/rendering-types.txt", f"{PINNED}/adapter-files.txt"]
MIXED_FILES = f"{PINNED}/mixed-crate-files.txt"
TREE = None  # stands for the working tree in a comparison


def git(root: Path, *args: str) -> subprocess.CompletedProcess:
    return subprocess.run(["git", *args], cwd=root, capture_output=True, text=True)


def read(root: Path, rev, path: str):
    """The file's text at a commit (or in the working tree), or None when it does not exist."""
    if rev is TREE:
        try:
            return (root / path).read_text()
        except OSError:
            return None
    out = git(root, "show", f"{rev}:{path}")
    return out.stdout if out.returncode == 0 else None


def name(rev) -> str:
    return "the working tree" if rev is TREE else rev[:12]


def counts(text: str, path: str, where: str) -> dict:
    found = {}
    for line in text.splitlines():
        parts = line.split()
        if not parts:
            continue
        if len(parts) != 3 or not (parts[2].isascii() and parts[2].isdigit()):
            sys.exit(f"pins: bad line in {path} ({where}): {line!r}")
        found[(parts[0], parts[1])] = int(parts[2])
    return found


def file_list(text: str) -> set:
    return {line for line in text.splitlines() if line.strip()}


def raised(root: Path, before, after) -> list:
    """What `after` raised against `before`. A list `before` does not have starts at `after`."""
    broken = []
    for path in COUNTED + [MIXED_FILES]:
        old_text, new_text = read(root, before, path), read(root, after, path)
        if old_text is None:
            continue
        if new_text is None:
            broken.append(f"{name(after)}: a pinned list was deleted: {path}")
        elif path == MIXED_FILES:
            added = file_list(new_text) - file_list(old_text)
            broken += [f"{name(after)}: new mixed-crate file allowed: {f}" for f in sorted(added)]
        else:
            old = counts(old_text, path, name(before))
            new = counts(new_text, path, name(after))
            for key in sorted(new):
                if new[key] > old.get(key, 0):
                    broken.append(
                        f"{name(after)}: {key[0]} {key[1]}: {new[key]}, was {old.get(key, 0)}"
                    )
    return broken


def main() -> int:
    root = Path(__file__).resolve().parent.parent
    if len(sys.argv) > 2:
        sys.exit(__doc__)
    if git(root, "rev-parse", "--is-inside-work-tree").returncode != 0:
        print("pins ok: not a git checkout, so there is no history to compare")
        return 0
    if len(sys.argv) == 2:
        base = sys.argv[1]
    else:
        found = git(root, "merge-base", "HEAD", "main")
        base = found.stdout.strip() if found.returncode == 0 else "HEAD"
    if git(root, "rev-parse", "--verify", "--quiet", f"{base}^{{commit}}").returncode != 0:
        sys.exit(f"pins: the base {base!r} is not a commit here (fetch it first)")

    walk = git(root, "rev-list", "--reverse", "--first-parent", f"{base}..HEAD")
    if walk.returncode != 0:
        sys.exit(f"pins: cannot list the commits since {base!r}: {walk.stderr.strip()}")
    head = git(root, "rev-parse", "HEAD").stdout.strip()
    pairs, parent = [], git(root, "rev-parse", base).stdout.strip()
    for commit in walk.stdout.split():
        pairs.append((parent, commit))
        parent = commit
    pairs.append((head, TREE))

    broken = []
    for before, after in pairs:
        broken += raised(root, before, after)
    if broken:
        print(f"PINS RAISED since {base[:12]}: the pinned numbers only go down "
              "(restructure-plan.md, phase 0). New rendering goes through the rendering "
              "interface, and new files go in their package folder:")
        print("  " + "\n  ".join(broken))
        return 1
    print(f"pins ok: nothing raised in {len(pairs) - 1} commit(s) since {base[:12]} "
          "or in the working tree")
    return 0


if __name__ == "__main__":
    sys.exit(main())
