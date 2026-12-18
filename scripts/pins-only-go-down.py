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

Every list in the pinned folder is guarded: the list of mixed-crate files by its name, every other
`*.txt` as a counted list ("folder kind count" lines). A list added to the build check is guarded
from the commit that adds it, with nothing to name here.

A recount is the one exception. A counted list's first line, `# counter N`, names the version of
the counter that measured it (none: 1). A commit that changes how a list is counted raises that
version and re-measures the list, so its numbers may go up or down there: that commit is reported
as a recount and the list is not compared across it. A version may never go down. Each recount is
a change of our rules, reviewed as one, and recorded in docs/architecture/ledger.md, section 5.

What this does not see: a change to how the build check counts (crates/tools/build-check) without
a new counter version. Such a change is a change of our rules too, reviewed as one. A crate that moves
to its package folder renames its folder in the counted lists, so its counts show here as raised
under the new name: such a move is a change of our rules too, reviewed as one, and this check is
then run from the moving commit (BASE) on.
"""

import subprocess
import sys
from pathlib import Path

PINNED = "crates/tools/build-check/pinned"
# The one list that is a list of files; every other list in PINNED is counted.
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


def lists(root: Path, rev) -> set:
    """The paths of the pinned lists at a commit (or in the working tree)."""
    if rev is TREE:
        return {f"{PINNED}/{p.name}" for p in (root / PINNED).glob("*.txt")}
    out = git(root, "ls-tree", "--name-only", f"{rev}:{PINNED}")
    if out.returncode != 0:
        return set()
    return {f"{PINNED}/{n}" for n in out.stdout.split() if n.endswith(".txt")}


def name(rev) -> str:
    return "the working tree" if rev is TREE else rev[:12]


def version(text: str) -> int:
    """The version of the counter that measured a counted list: its first line, or 1."""
    first = text.splitlines()[0] if text.strip() else ""
    return int(first.split()[2]) if first.startswith("# counter ") else 1


def counts(text: str, path: str, where: str) -> dict:
    found = {}
    for line in text.splitlines():
        parts = line.split()
        if not parts or line.startswith("#"):
            continue
        if len(parts) != 3 or not (parts[2].isascii() and parts[2].isdigit()):
            sys.exit(f"pins: bad line in {path} ({where}): {line!r}")
        found[(parts[0], parts[1])] = int(parts[2])
    return found


def file_list(text: str) -> set:
    return {line for line in text.splitlines() if line.strip()}


def raised(root: Path, before, after, recounts: list) -> list:
    """What `after` raised against `before`. A list `before` does not have starts at `after`; a
    list `after` recounted (a newer counter) is noted in `recounts` and not compared."""
    broken = []
    for path in sorted(lists(root, before)):
        old_text, new_text = read(root, before, path), read(root, after, path)
        if old_text is None:
            continue
        if new_text is None:
            broken.append(f"{name(after)}: a pinned list was deleted: {path}")
        elif path == MIXED_FILES:
            added = file_list(new_text) - file_list(old_text)
            broken += [f"{name(after)}: new mixed-crate file allowed: {f}" for f in sorted(added)]
        elif version(new_text) < version(old_text):
            broken.append(f"{name(after)}: {path}: counter {version(new_text)}, "
                          f"was {version(old_text)}: a counter version never goes down")
        elif version(new_text) > version(old_text):
            recounts.append(f"{name(after)}: {path} recounted by counter {version(new_text)} "
                            f"(was {version(old_text)}), not compared")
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

    broken, recounts = [], []
    for before, after in pairs:
        broken += raised(root, before, after, recounts)
    if recounts:
        print("pins: recounts (each recorded in docs/architecture/ledger.md, section 5):")
        print("  " + "\n  ".join(recounts))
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
