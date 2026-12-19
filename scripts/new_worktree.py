#!/usr/bin/env python3
"""Makes a worktree that takes little space: worktrees/NAME on branch NAME.

Two things make a plain one large: every crate from outside is compiled
again, and Cargo keeps caches for faster rebuilds. This one starts with the
main checkout's compiled outside crates as clones (on macOS a clone takes no
space until it changes) and keeps no such caches (`worktrees/.cargo/config.toml`,
for every worktree in the folder).

    new_worktree.py NAME [--from main] [--repo DIR --at DIR]

--repo and --at make one of another repo that builds on this one, below
this repo's `worktrees` folder.

Remove it with `git worktree remove worktrees/NAME` when it is merged.
"""

import argparse
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
CONFIG = """# Written by scripts/new_worktree.py, for every worktree in this folder:
# no caches for faster rebuilds, they take more space than all the rest.
[build]
incremental = false
"""
# How a folder says it is a cache (https://bford.info/cachedir/).
CACHE_TAG = "Signature: 8a477f597d28d172789f06886806bc55\n"


def run(*command, **options):
    return subprocess.run(command, check=True, **options)


def main_checkout(repo):
    """The main checkout of a repo, also when called from a worktree."""
    git = run("git", "-C", repo, "rev-parse", "--path-format=absolute", "--git-common-dir", capture_output=True, text=True)
    return Path(git.stdout.strip()).parent


def outside_crates(build):
    """The compiled crates that are not the repo's own: those are compiled
    for each worktree, their path is part of what they are."""
    return sorted(c for c in build.iterdir() if c.is_dir() and not c.name.startswith("fades"))


def clone_crates(checkout, worktree):
    build, target = checkout / "target" / "debug" / "build", worktree / "target"
    if sys.platform != "darwin" or not build.is_dir():
        return 0
    crates = outside_crates(build)
    (target / "debug" / "build").mkdir(parents=True)
    # As Cargo marks the folders it makes: nothing to back up.
    (target / "CACHEDIR.TAG").write_text(CACHE_TAG)
    run("tmutil", "addexclusion", target)
    run("cp", "-cRp", *crates, target / "debug" / "build")
    return len(crates)


def main(arguments):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("name")
    parser.add_argument("--from", dest="base", default="main")
    parser.add_argument("--repo", type=Path, default=REPO)
    parser.add_argument("--at", type=Path)
    options = parser.parse_args(arguments)
    checkout = main_checkout(options.repo.resolve())
    folder = main_checkout(REPO) / "worktrees"
    worktree = options.at.absolute() if options.at else folder / options.name
    run("git", "-C", checkout, "worktree", "add", "-b", options.name, worktree, options.base)
    config = folder / ".cargo" / "config.toml"
    if not config.exists():
        config.parent.mkdir(exist_ok=True)
        config.write_text(CONFIG)
    print(f"{worktree}: starts with {clone_crates(checkout, worktree)} compiled crates")


if __name__ == "__main__":
    main(sys.argv[1:])
