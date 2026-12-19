#!/usr/bin/env python3
"""Deletes debug build files that no build has used lately.

Cargo never deletes any: every set of features, every changed dependency and
every test program leaves its copy behind. Two kinds go, each as a whole:
the caches for faster rebuilds (`incremental/*`) and the compiled units
(`build/<crate>/<hash>`). Ours go after a day. The crates from outside stay a
week: they are small, and new worktrees start with them (`new_worktree.py`).
What a build still needs, it makes again.

A unit was last used when one of its files was last read or written: a build
that takes a unit as it is reads it. Release builds are left alone, and so is
a folder in which Cargo is at work (its lock is held).

    clean_builds.py [--hours 24] [--dry-run] [--daily] TARGET...

--daily does nothing for a target already cleaned in the last 20 hours, for
calls from a build.
"""

import argparse
import contextlib
import fcntl
import shutil
import sys
import time
from pathlib import Path

LOCKS = (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock")
STAMP = ".builds-cleaned"
DAILY_S = 20 * 3600
# The least a crate from outside stays.
OUTSIDE_S = 7 * 24 * 3600


def debug_folders(target):
    """The debug folders of a target folder, those of other systems too."""
    return [d for d in (target / "debug", *target.glob("*/debug")) if (d / LOCKS[0]).is_file()]


def units(debug):
    """Everything in a debug folder that goes or stays as a whole."""
    return [u for u in (*debug.glob("incremental/*"), *debug.glob("build/*/*")) if u.is_dir()]


def is_outside(unit):
    """Whether a unit is a crate from outside, not one of ours."""
    return unit.parent.parent.name == "build" and not unit.parent.name.startswith("fades")


def use_of(unit):
    """When a unit was last read or written, and the bytes it takes."""
    last, size = unit.stat().st_mtime, 0
    for path in unit.rglob("*"):
        stat = path.lstat()
        size += stat.st_blocks * 512
        if not path.is_dir():
            last = max(last, stat.st_atime, stat.st_mtime)
    return last, size


@contextlib.contextmanager
def held(debug):
    """Cargo's locks on a debug folder; says whether they could be had."""
    files = [open(debug / name, "rb") for name in LOCKS if (debug / name).is_file()]
    try:
        for file in files:
            fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield True
    except BlockingIOError:
        yield False
    finally:
        for file in files:
            file.close()


def clean(debug, unused_s, dry_run=False):
    """Deletes the units not used for `unused_s`, crates from outside not for
    [`OUTSIDE_S`] either: how many, their bytes and the bytes that stay, or
    None when Cargo is at work in the folder."""
    now = time.time()
    with held(debug) as free:
        if not free:
            return None
        count = gone = kept = 0
        for unit in units(debug):
            last, size = use_of(unit)
            if now - last < (max(unused_s, OUTSIDE_S) if is_outside(unit) else unused_s):
                kept += size
                continue
            count, gone = count + 1, gone + size
            if not dry_run:
                shutil.rmtree(unit)
        return count, gone, kept


def main(arguments):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--hours", type=float, default=24)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--daily", action="store_true")
    parser.add_argument("targets", nargs="+", type=Path)
    options = parser.parse_args(arguments)
    now = time.time()
    for target in options.targets:
        stamp = target / STAMP
        if options.daily and stamp.is_file() and now - stamp.stat().st_mtime < DAILY_S:
            continue
        done = True
        for debug in debug_folders(target):
            result = clean(debug, options.hours * 3600, options.dry_run)
            if result is None:
                done = False
                print(f"{debug}: a build is running, left alone")
                continue
            count, gone, kept = result
            verb = "would delete" if options.dry_run else "deleted"
            print(f"{debug}: {verb} {count} unused units, {gone / 2**30:.1f} GB; {kept / 2**30:.1f} GB stay")
        if done and target.is_dir() and not options.dry_run:
            stamp.touch()


if __name__ == "__main__":
    main(sys.argv[1:])
