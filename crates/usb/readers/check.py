#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pyrekordbox==0.5.0"]
# ///
"""Checks the USB export with readers other people wrote.

The export's own tests read a key back with our code, so a mistake the writer and the
reader share goes unseen. This writes keys (new, added to, replaced, large) from made-up
music and compares what three independent readers find on them with what went in:

    export.pdb                          rekordcrate    (pdb_read/)
    exportLibrary.db, analysis files    pyrekordbox
    Engine Library                      libdjinterop   (engine_read.cpp)

    crates/usb/readers/check.py [--keep | --fetch]

Needs uv, cargo, cmake and ffmpeg, and the network the first time. Everything goes in
target/usb-readers; --keep leaves the keys there. --fetch only downloads what the check
needs, so that CI can tell a network failure from a bad key. It says nothing about what a player
accepts beyond what these readers do.
"""

import argparse
import hashlib
import json
import os
import shutil
import sqlite3
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
WORK = REPO / "target" / "usb-readers"
JOBS = max(1, min(6, (os.cpu_count() or 2) // 2))
OFFSET_MS = -5.0
LARGE = 600
CUE, FADE_IN, LOOP = 0, 1, 5
# (extension, sample rate, seconds, encoder options)
FILES = [
    ("mp3", 44100, 30, ["-b:a", "128k"]),
    ("flac", 48000, 30, []),
    ("wav", 44100, 30, []),
    ("m4a", 44100, 30, ["-c:a", "aac"]),
    ("aiff", 48000, 30, []),
    ("mp3", 48000, 30, ["-b:a", "320k"]),
    ("wav", 48000, 30, []),
    ("flac", 44100, 30, []),
]
SMALL = ("mp3", 44100, 6, ["-b:a", "128k"])
TITLES = [
    "Alpha",
    "Bêta Été",
    "Гамма",
    "デルタ",
    "A title that goes on for much longer than the screen of any player would ever show it",
    'Quotes "and" it\'s / a slash: 100%',
    "Zeta",
    "Eta",
]


def run(args, **options):
    done = subprocess.run([str(a) for a in args], capture_output=True, text=True, **options)
    if done.returncode:
        raise RuntimeError(f"{args[0]}: {(done.stderr or done.stdout)[-3000:]}")
    return done.stdout


# --- what goes on the keys -----------------------------------------------------------------


def make_audio(path, kind, tone, cover=None):
    _, rate, seconds, options = kind
    source = f"sine=frequency={tone}:duration={seconds}:sample_rate={rate}"
    picture = ["-i", cover, "-map", "0", "-map", "1", "-c:v", "copy",
               "-disposition:v", "attached_pic"] if cover else []
    run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", source, *picture,
         "-ac", "2", *options, path])


def cue(start_s, slot=None, name="", colour=None, len_s=0.0, kind=CUE):
    return {"kind": LOOP if len_s else kind, "start_s": start_s, "len_s": len_s,
            "slot": slot, "name": name, "color": colour}


def track(i, path, kind):
    ext, rate, seconds, _ = kind
    return {
        "path": str(path), "title": f"{TITLES[i % len(TITLES)]} {i}",
        "artist": f"Artiste {i % 3}" if i != 6 else "", "album": f"Album {i % 4}" if i != 6 else "",
        "genre": f"Genre {i % 2}", "musical_key": i % 24, "rating": 51 * (i % 6),
        "bpm": [127.99, 140.0, 174.0, 92.5, 120.0][i % 5],
        "anchor_s": [0.3, 0.02, 4.1][i % 3], "duration_s": float(seconds),
        "cues": [
            cue(1.0, 0), cue(2.5, 1, "Peak é", "#FF8000"), cue(3.0, 2, "Hot loop", "#00FF00", 1.5),
            cue(5.5, 7, "H"), cue(4.0, None, "Memory"), cue(4.5, None, "Long loop", None, 1.0),
            cue(2.0, None, "In", kind=FADE_IN),
        ],
        "rate": rate,
    }


def playlist(path, tracks):
    return {"folders": path[:-1], "name": path[-1], "tracks": tracks}


def plan(work):
    """The exports to run, and for each key the tracks and lists it must end up with."""
    music = work / "music"
    music.mkdir(parents=True)
    cover = music / "cover.png"
    run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "color=red:size=600x400",
         "-frames:v", "1", cover])
    paths = [music / f"t{i}.{kind[0]}" for i, kind in enumerate(FILES)]
    small = music / "small.mp3"
    with ThreadPoolExecutor(JOBS) as pool:
        list(pool.map(lambda i: make_audio(paths[i], FILES[i], 110 * (i + 1),
                                           cover if i == 0 else None), range(len(FILES))))
    make_audio(small, SMALL, 220)
    eight = [track(i, p, k) for i, (p, k) in enumerate(zip(paths, FILES))]
    large = []
    for i in range(LARGE):
        path = music / f"l{i}.mp3"
        os.link(small, path)
        large.append(track(i, path, SMALL))
    moved = eight[3] | {"cues": [cue(1.75, 0, "Moved"), *eight[3]["cues"][1:]]}

    first = [playlist(["Gigs", "2026", "Set"], [4, 3, 2, 1, 0]), playlist(["Top"], [0, 2])]
    every = list(reversed(range(LARGE)))
    key = {name: work / name for name in ("new", "added", "replaced", "large")}

    def export(dest, tracks, lists, merge=False):
        return {"dest": str(key[dest]), "merge": merge, "tracks": tracks, "playlists": lists}

    exports = [
        export("new", eight, first),
        export("added", eight[:5], first),
        export("added", [moved, *eight[5:]], [playlist(["Gigs", "More"], [1, 0])], merge=True),
        export("replaced", eight, first),
        export("replaced", eight[:2], [playlist(["Top"], [1])]),
        export("large", large, [playlist(["Everything"], every)]),
    ]
    titles = [t["title"] for t in eight]
    first_lists = {("Gigs", "2026", "Set"): titles[4::-1], ("Top",): [titles[0], titles[2]]}
    expected = {
        "new": (eight, first_lists),
        "added": ([*eight[:3], moved, *eight[4:]],
                  first_lists | {("Gigs", "More"): [titles[5], titles[3]]}),
        "replaced": (eight[:2], {("Top",): [titles[1]]}),
        "large": (large, {("Everything",): [large[i]["title"] for i in every]}),
    }
    spec = work / "spec.json"
    spec.write_text(json.dumps({"today": "2026-12-25", "offset_ms": OFFSET_MS, "exports": exports}))
    return spec, {name: (key[name], *want) for name, want in expected.items()}


# --- what the readers must say -------------------------------------------------------------


def wheel(musical_key):
    """Steps up the circle of fifths from C (or A minor), and whether the key is minor."""
    minor = musical_key >= 12
    return ((musical_key % 12 + (3 if minor else 0)) * 7) % 12, minor


def camelot(musical_key):
    steps, minor = wheel(musical_key)
    return f"{(steps + 7) % 12 + 1}{'A' if minor else 'B'}"


class Findings:
    """What differs, each kind of difference shown a few times at most."""

    def __init__(self, where):
        self.where, self.seen, self.checked = where, {}, 0

    def same(self, what, title, got, want, within=None):
        self.checked += 1
        good = got == want if within is None else got is not None and abs(got - want) <= within
        if not good:
            self.seen.setdefault(what, []).append(f"{title}: {got!r}, expected {want!r}")

    def report(self):
        for what, cases in self.seen.items():
            print(f"  FAIL {self.where}: {what} ({len(cases)})")
            for case in cases[:3]:
                print(f"         {case}")
        if not self.seen:
            print(f"  ok   {self.where} ({self.checked} values)")
        return not self.seen


def by_title(find, rows, want):
    find.same("the tracks", "titles", sorted(r["title"] for r in rows),
              sorted(t["title"] for t in want))
    rows = {r["title"]: r for r in rows}
    return [(rows[t["title"]], t) for t in want if t["title"] in rows]


def same_facts(find, row, t):
    for name in ("artist", "album", "genre"):
        find.same(name, t["title"], row[name], t[name])
    find.same("tempo", t["title"], row["bpm"], t["bpm"], 0.006)


def same_audio(find, key, row, t):
    on_key = (key / row["path"].lstrip("/")).resolve()
    find.same("its audio file is on the key", t["title"], on_key.is_file(), True)
    if on_key.is_file():
        digest = [hashlib.sha256(p.read_bytes()).hexdigest() for p in (on_key, Path(t["path"]))]
        find.same("the audio is the source's", t["title"], digest[0], digest[1])


def same_cover(find, key, path, t):
    has = t["path"].endswith("t0.mp3")
    find.same("has a cover", t["title"], bool(path), has)
    if path:
        file = key / path.lstrip("/")
        find.same("its cover is a JPEG", t["title"],
                  file.is_file() and file.read_bytes()[:2] == b"\xff\xd8", True)


def check_pdb(key, tracks, lists):
    find = Findings("export.pdb (rekordcrate)")
    got = json.loads(run([WORK / "pdb_read/debug/pdb-read", key]))
    for row, t in by_title(find, got["tracks"], tracks):
        same_facts(find, row, t)
        same_audio(find, key, row, t)
        same_cover(find, key, row["cover"], t)
        find.same("key", t["title"], row["key"], camelot(t["musical_key"]))
        find.same("stars", t["title"], row["rating"], t["rating"] // 51)
        find.same("seconds", t["title"], row["duration_s"], int(t["duration_s"]))
        find.same("size", t["title"], row["file_bytes"], os.path.getsize(t["path"]))
        find.same("sample rate", t["title"], row["rate"], t["rate"])
    titles = {r["id"]: r["title"] for r in got["tracks"]}
    same_lists(find, [(tuple(p["path"]), [titles.get(i) for i in p["tracks"]])
                      for p in got["playlists"]], lists)
    return find


def same_lists(find, found, want):
    """`found` in pairs of path and titles, so a list that is there twice shows."""
    find.same("the playlists", "names", sorted(path for path, _ in found), sorted(want))
    got = dict(found)
    for path in want.keys() & got.keys():
        find.same("a playlist's tracks", "/".join(path), got[path], want[path])


def check_onelibrary(key, tracks, lists):
    from pyrekordbox import OneLibrary

    find = Findings("exportLibrary.db (pyrekordbox)")
    db = OneLibrary(key / "PIONEER/rekordbox/exportLibrary.db")
    names = {kind: {getattr(r, f"{kind}_id"): r.name for r in getattr(db, f"get_{kind}")()}
             for kind in ("artist", "album", "genre", "key")}
    images = {r.image_id: r.path for r in db.get_image()}
    rows, analysis = [], {}
    for c in db.get_content():
        rows.append({
            "id": c.content_id, "title": c.title, "path": c.path, "bpm": c.bpmx100 / 100,
            "artist": names["artist"].get(c.artist_id_artist, ""),
            "album": names["album"].get(c.album_id, ""),
            "genre": names["genre"].get(c.genre_id, ""), "key": names["key"].get(c.key_id, ""),
            "rating": c.rating, "seconds": c.length, "rate": c.samplingRate,
            "cover": images.get(c.image_id, ""), "analysis": c.analysisDataFilePath,
        })
    for row, t in by_title(find, rows, tracks):
        same_facts(find, row, t)
        same_audio(find, key, row, t)
        same_cover(find, key, row["cover"], t)
        find.same("key", t["title"], row["key"], camelot(t["musical_key"]))
        find.same("stars", t["title"], row["rating"], t["rating"] // 51)
        find.same("seconds", t["title"], row["seconds"], int(t["duration_s"]))
        find.same("sample rate", t["title"], row["rate"], t["rate"])
        analysis[t["title"]] = (row["analysis"], row["path"])
    titles = {r["id"]: r["title"] for r in rows}
    nodes = {p.playlist_id: p for p in db.get_playlist()}
    members = {}
    for m in sorted(db.get_playlist_content(), key=lambda m: m.sequenceNo):
        members.setdefault(m.playlist_id, []).append(titles.get(m.content_id))

    def path_of(node):
        above = nodes.get(node.playlist_id_parent)
        return (*(path_of(above) if above else ()), node.name)

    folders = {p.playlist_id_parent for p in nodes.values()}
    same_lists(find, [(path_of(p), members.get(i, [])) for i, p in nodes.items()
                      if i not in folders], lists)
    db.close()
    return find, analysis


def check_analysis(key, tracks, analysis):
    from pyrekordbox.anlz import AnlzFile

    find = Findings("analysis files (pyrekordbox)")
    for t in tracks:
        title = t["title"]
        if title not in analysis:
            find.same("an analysis file", title, None, "one")
            continue
        path, audio = analysis[title]
        files = {ext: AnlzFile.parse_file((key / path.lstrip("/")).with_suffix(ext))
                 for ext in (".DAT", ".EXT", ".2EX")}
        for ext, parsed in files.items():
            find.same(f"the audio's path in {ext}", title, parsed.get("path"), audio)
        same_grid(find, files[".DAT"], t)
        same_cues(find, files[".EXT"], t)
        for ext, tag in ((".DAT", "PWAV"), (".EXT", "PWV3"), (".EXT", "PWV5"), (".2EX", "PWV7")):
            find.same(f"a waveform ({tag})", title, tag in files[ext].tag_types, True)
    return find


def same_grid(find, dat, t):
    beats, tempos, times = dat.get("beat_grid")
    beat_s = 60 / t["bpm"]
    anchor = t["anchor_s"] + OFFSET_MS / 1000
    find.same("the grid's tempo", t["title"], {round(float(b), 2) for b in tempos}, {t["bpm"]})
    apart = [(float(at) - anchor) / beat_s for at in times]
    off_ms = max(abs(n - round(n)) for n in apart) * beat_s * 1000
    find.same("beats on the grid (ms off)", t["title"], off_ms, 0, 1.0)
    bars = [round(n) % 4 + 1 for n in apart]
    find.same("beats counted from the anchor", t["title"], [int(b) for b in beats], bars)
    covered = float(times[-1]) > t["duration_s"] - 2 * beat_s
    find.same("the grid reaches the end", t["title"], covered, True)


def same_cues(find, ext, t):
    def on_key(seconds):
        return int(seconds * 1000 + OFFSET_MS)

    got = sorted(
        (e.hot_cue, e.time, e.loop_time if int(e.type) == 2 else None, e.comment.rstrip("\0"))
        for tag in ext.getall_tags("PCO2") for e in tag.content.entries)
    want = sorted(
        ((c["slot"] + 1) if c["slot"] is not None else 0, on_key(c["start_s"]),
         on_key(c["start_s"] + c["len_s"]) if c["len_s"] else None, c["name"])
        for c in t["cues"])
    find.same("cues and loops", t["title"], got, want)
    colours = {e.hot_cue: f"#{e.color_red:02X}{e.color_green:02X}{e.color_blue:02X}"
               for tag in ext.getall_tags("PCO2") for e in tag.content.entries if e.hot_cue}
    for c in t["cues"]:
        if c["color"]:
            find.same("a cue's colour", t["title"], colours.get(c["slot"] + 1), c["color"])


def check_engine(key, tracks, lists):
    find = Findings("Engine Library (libdjinterop)")
    got = json.loads(run([WORK / "engine/engine_read", key]))
    covers = engine_covers(key)
    for row, t in by_title(find, got["tracks"], tracks):
        title, rate = t["title"], t["rate"]
        same_facts(find, row, t)
        same_audio(find, key / "Engine Library", row, t)
        steps, minor = wheel(t["musical_key"])
        find.same("key", title, row["key"], steps * 2 + minor)
        find.same("rating", title, row["rating"], t["rating"] // 51 * 20)
        find.same("seconds", title, row["duration_ms"], int(t["duration_s"]) * 1000)
        find.same("size", title, row["file_bytes"], os.path.getsize(t["path"]))
        find.same("sample rate", title, row["rate"], rate)
        find.same("samples", title, row["samples"], t["duration_s"] * rate, 0.1 * rate)
        find.same("a waveform", title, row["waveform"] > 0, True)
        find.same("main cue", title, row["main_cue"], t["anchor_s"] * rate, rate / 1000)
        find.same("its cover is a JPEG", title, covers.get(row["id"], b"")[:2],
                  b"\xff\xd8" if t["path"].endswith("t0.mp3") else b"")
        same_engine_grid(find, row["grid"], t)
        same_engine_cues(find, row, t)
    titles = {r["id"]: r["title"] for r in got["tracks"]}
    found = []

    def walk(nodes, above):
        for node in nodes:
            path = (*above, node["name"])
            if not node["children"]:
                found.append((path, [titles.get(i) for i in node["tracks"]]))
            walk(node["children"], path)

    walk(got["playlists"], ())
    same_lists(find, found, lists)
    return find


def engine_covers(key):
    """Each track's cover, asked of the database itself: the reader does not give covers."""
    db = sqlite3.connect(key / "Engine Library/Database2/m.db")
    rows = db.execute("SELECT t.id, a.albumArt FROM Track t JOIN AlbumArt a ON a.id = t.albumArtId "
                      "WHERE a.albumArt IS NOT NULL").fetchall()
    db.close()
    return dict(rows)


def same_engine_grid(find, grid, t):
    title, rate = t["title"], t["rate"]
    find.same("grid markers", title, len(grid), 2)
    if len(grid) != 2:
        return
    (first, start), (last, end) = grid
    beat = 60 / t["bpm"] * rate
    find.same("the grid's tempo", title, (end - start) / (last - first), beat, beat / 1e5)
    beats = (t["anchor_s"] * rate - start) / beat + first
    find.same("a bar starts on the anchor (samples off)", title,
              abs(beats / 4 - round(beats / 4)) * 4 * beat, 0, rate / 1000)
    find.same("the grid covers the track", title,
              start <= 0 and end >= t["duration_s"] * rate, True)


def same_engine_cues(find, row, t):
    title, rate, near = t["title"], t["rate"], t["rate"] / 1000
    for kind, looped in (("cues", False), ("loops", True)):
        want = sum(bool(c["len_s"]) == looped and (looped or c["slot"] is not None)
                   for c in t["cues"])
        find.same(f"how many {kind}", title, sum(s is not None for s in row[kind]), want)
    for c in t["cues"]:
        hot, looped = c["slot"] is not None, bool(c["len_s"])
        if not hot and not looped:
            continue  # The library has no place for a memory cue.
        slots = row["loops" if looped else "cues"]
        held = slots[c["slot"]] if hot else next(
            (s for s in slots if s and s["name"] == c["name"]), None)
        find.same("a cue or loop in its place", title, held is not None, True)
        if held is None:
            continue
        find.same("a cue's name", title, held["name"], c["name"])
        find.same("a cue's place", title, held["at"], c["start_s"] * rate, near)
        if looped:
            end = (c["start_s"] + c["len_s"]) * rate
            find.same("a loop's end", title, held["end"], end, near)
        if c["color"]:
            find.same("a cue's colour", title, held["colour"], c["color"])


# --- the run --------------------------------------------------------------------------------


def fetch():
    """Downloads the readers and the crates; configuring the Engine reader downloads it."""
    run(["cargo", "fetch", "--locked"], cwd=REPO)
    run(["cargo", "fetch", "--locked"], cwd=HERE / "pdb_read")
    run(["cmake", "-S", HERE, "-B", WORK / "engine", "-DCMAKE_BUILD_TYPE=Release",
         "-DBUILD_TESTING=OFF"])


def build():
    """Builds the key writer and the two compiled readers, one beside the other."""
    jobs = str(max(1, JOBS // 2))
    pdb = os.environ | {"CARGO_TARGET_DIR": str(WORK / "pdb_read")}
    steps = [
        lambda: run(["cmake", "--build", WORK / "engine", "--target", "engine_read", "-j", jobs]),
        lambda: run(["cargo", "build", "--locked", "-j", jobs], cwd=HERE / "pdb_read", env=pdb),
        lambda: run(["cargo", "build", "-p", "fades-usb", "--example", "write_keys", "-j", jobs],
                    cwd=REPO, env=os.environ | {"CARGO_TARGET_DIR": str(REPO / "target")}),
    ]
    with ThreadPoolExecutor() as pool:
        for step in [pool.submit(s) for s in steps]:
            step.result()


def check_key(key, tracks, lists):
    one, analysis = check_onelibrary(key, tracks, lists)
    return [check_pdb(key, tracks, lists), one, check_analysis(key, tracks, analysis),
            check_engine(key, tracks, lists)]


def main():
    args = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    args.add_argument("--keep", action="store_true", help="leave the keys in target/usb-readers")
    args.add_argument("--fetch", action="store_true", help="only download what the check needs")
    chosen = args.parse_args()
    os.nice(10)
    WORK.mkdir(parents=True, exist_ok=True)
    fetch()
    if chosen.fetch:
        return 0
    build()
    keys = WORK / "keys"
    shutil.rmtree(keys, ignore_errors=True)
    good = True
    try:
        spec, expected = plan(keys)
        run([REPO / "target/debug/examples/write_keys", spec])
        for name, (key, tracks, lists) in expected.items():
            print(f"{name}: {len(tracks)} tracks, {len(lists)} playlists")
            for find in check_key(key, tracks, lists):
                good = find.report() and good
    finally:
        if not chosen.keep:
            shutil.rmtree(keys, ignore_errors=True)
    print("The readers agree with what was exported." if good else "The readers found differences.")
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main())
