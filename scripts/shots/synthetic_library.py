#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Builds a synthetic music library for the website's screenshots.

Everything it makes is invented: artist and track names, labels, cover art
(colour gradients with rings or stripes, no text) and the audio itself (a
kick, hats, a clap, a bass line and a minor chord, all synthesized by ffmpeg
expressions, at a set tempo and key, with an intro, a break and a drop so the
analysis finds sections). Nothing is read from the user's music or library.

    synthetic_library.py OUT [--repo CHECKOUT] [--models DIR] [--jobs N] [--force]

OUT gets:

    music/             the tracks (MP3 with tags and an embedded cover)
    music/Loops/       short loops for the sample decks (WAV)
    covers/            the cover pictures (PNG)
    shots/<name>.json  one settings file per picture (see shots.md)
    shot.sh            runs one picture: shot.sh NAME [deck files...]
    models/            hard links to the stem and similarity models, when found
    Stems/ Samples/ Sample Sets/ Recordings/   the folders the settings point to

It never starts the app. Needs ffmpeg on the PATH; Python standard library
only. Each track takes a few seconds of one processor; --jobs runs several
ffmpeg processes at once (default 2, at nice 19).
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path

RATE = 44_100
BARS = 64
DEFAULT_MODELS = Path.home() / "Library/Application Support/Fades/models"
MODEL_SUFFIX = ".onnx"
DEFAULT_ORT = (
    Path.home()
    / "Library/Application Support/pyinstaller/bincache00py31364bit/arm64/adhoc"
    / "no-entitlements/onnxruntime/capi/libonnxruntime.1.24.4.dylib"
)

NOTES = {"C": 0, "C#": 1, "D": 2, "D#": 3, "E": 4, "F": 5, "F#": 6, "G": 7, "G#": 8, "A": 9, "A#": 10, "B": 11}


@dataclass(frozen=True)
class Track:
    artist: str
    title: str
    bpm: float
    key: str  # root of a minor key
    genre: str
    label: str
    year: int
    colors: tuple[str, str, str]
    pattern: str  # cover pattern: rings, stripes or waves


# Invented names only. The first two are the decks of the main picture.
TRACKS = (
    Track("Lumen Field", "Night Signals", 124, "A", "House", "Quiet Orbit", 2024, ("0x1b2a6b", "0x3fa7d6", "0xf2e8cf"), "rings"),
    Track("Harbor Static", "Copper Tide", 125, "E", "Techno", "Low Window", 2023, ("0x3b1f0f", "0xc8642c", "0xf5c26b"), "stripes"),
    Track("Vela Moss", "Paper Lanterns", 122, "D", "Deep House", "Quiet Orbit", 2022, ("0x0f3d2e", "0x5fb48a", "0xe9f5db"), "waves"),
    Track("Orrin Kade", "Glass Arcade", 128, "G", "Electro", "Northside Tapes", 2025, ("0x2a0f3d", "0xb04bd6", "0xffd6f5"), "rings"),
    Track("Tessaly Drift", "Slow Meridian", 120, "B", "Downtempo", "Low Window", 2021, ("0x102030", "0x406080", "0xd0e0f0"), "waves"),
    Track("Quiet Engines", "Northbound Lights", 126, "F#", "Techno", "Northside Tapes", 2024, ("0x1d1d1d", "0x7a7a7a", "0xe0e0e0"), "stripes"),
    Track("Saltglass", "Harbour Lines", 124, "C", "House", "Tidal Room", 2023, ("0x08304a", "0x2f8fbf", "0xa8e6ff"), "rings"),
    Track("Neon Fathom", "Deep Fathom", 127, "F", "Breaks", "Tidal Room", 2025, ("0x3d0a14", "0xd63a5b", "0xffc2cf"), "waves"),
    Track("Brightwater Unit", "Overpass", 123, "G#", "Deep House", "Quiet Orbit", 2022, ("0x2e2a0b", "0xbfae3a", "0xfff6c2"), "stripes"),
    Track("Kilo Marsh", "Marsh Lights", 125, "D#", "Electro", "Northside Tapes", 2024, ("0x0b2e1c", "0x3abf7a", "0xc2ffd9"), "rings"),
    Track("Pale Circuit", "Circuit Garden", 124, "A#", "House", "Low Window", 2025, ("0x24123d", "0x6a4bd6", "0xd9d2ff"), "waves"),
    Track("Amber Relay", "Relay Bloom", 126, "C#", "Techno", "Tidal Room", 2023, ("0x3d2408", "0xd68a2a", "0xffe2b8"), "stripes"),
)


@dataclass(frozen=True)
class Loop:
    name: str
    beats: int
    parts: tuple[str, ...]  # kick, hat, clap, bass, pad, lead


LOOP_BPM = 124
LOOP_KEY = "A"
LOOPS = (
    Loop("Bass Pulse", 8, ("bass",)),
    Loop("Drop Two", 8, ("kick", "clap", "bass")),
    Loop("Lead Hook", 8, ("lead",)),
    Loop("Pad Swell", 8, ("pad",)),
    Loop("Beat Intro", 4, ("kick", "hat")),
    Loop("Full Drop", 8, ("kick", "hat", "clap", "bass", "pad")),
)


def root_hz(key: str) -> float:
    """The key's root in the bass octave (A1 = 55 Hz)."""
    return 55.0 * 2 ** (((NOTES[key] - 9) % 12) / 12)


def parts(bpm: float, key: str, noise: int) -> dict[str, str]:
    """The ffmpeg expression of each part, in t (seconds). `noise` and
    `noise + 1` name the noise generators (ffmpeg keeps ten: 0 to 9)."""
    b = 60.0 / bpm
    f0 = root_hz(key)
    f1, f3, f5 = f0 * 4, f0 * 4 * 2 ** (3 / 12), f0 * 4 * 2 ** (7 / 12)
    return {
        "kick": f"sin(2*PI*(45*mod(t,{b})+3*(1-exp(-30*mod(t,{b})))))*exp(-8*mod(t,{b}))",
        "hat": f"(2*random({noise})-1)*exp(-70*mod(t+{b / 2},{b}))*0.18",
        "clap": f"(2*random({noise + 1})-1)*exp(-25*mod(t+{b},{2 * b}))*0.25",
        "bass": f"(sin(2*PI*{f0}*t)+0.35*sin(4*PI*{f0}*t))*exp(-5*mod(t+{b / 4},{b / 2}))*0.35",
        "pad": (
            f"(sin(2*PI*{f1}*t)+sin(2*PI*{f3}*t)+sin(2*PI*{f5}*t))*0.06"
            f"*(0.6+0.4*sin(2*PI*t/{8 * b}))"
        ),
        "lead": f"sin(2*PI*{f1 * 2}*t)*exp(-9*mod(t,{b / 2}))*lt(mod(t,{2 * b}),{1.5 * b})*0.2",
    }


def bars(first: int, last: int, b: float) -> str:
    """1 between bar `first` and bar `last` (both included), else 0."""
    return f"between(floor(t/{4 * b}),{first},{last})"


def track_expr(bpm: float, key: str, noise: int) -> str:
    """A whole track: intro, build, break, drop, outro (64 bars)."""
    b = 60.0 / bpm
    p = parts(bpm, key, noise)
    gates = {
        "kick": f"({bars(0, 23, b)}+{bars(32, 63, b)})",
        "hat": f"({bars(0, 23, b)}+{bars(32, 63, b)})",
        "clap": bars(32, 55, b),
        "bass": f"({bars(8, 23, b)}+{bars(32, 55, b)})",
        "pad": bars(8, 55, b),
        "lead": bars(40, 55, b),
    }
    mix = "+".join(f"({p[name]})*{gate}" for name, gate in gates.items())
    return f"0.45*({mix})"


def loop_expr(loop: Loop, noise: int) -> str:
    p = parts(LOOP_BPM, LOOP_KEY, noise)
    return "0.5*(" + "+".join(f"({p[name]})" for name in loop.parts) + ")"


def ffmpeg(args: list[str]) -> None:
    cmd = ["nice", "-n", "19", "ffmpeg", "-hide_banner", "-loglevel", "error", "-y", *args]
    result = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        raise RuntimeError(f"ffmpeg failed ({' '.join(args[:6])}…): {result.stderr.strip()}")


def cover_filter(track: Track, index: int) -> str:
    c0, c1, c2 = track.colors
    shape = {
        "rings": "hypot(X-W/2,Y-H/2)/9",
        "stripes": "(X+Y)/14",
        "waves": "Y/11+3*sin(X/37)",
    }[track.pattern]
    light = f"(0.78+0.22*sin({shape}))"
    return (
        f"gradients=s=600x600:c0={c0}:c1={c1}:c2={c2}:n=3:x0=0:y0=0:x1=600:y1=600"
        f":seed={index + 1}:speed=0:d=1,format=gbrp,"
        f"geq=r='r(X,Y)*{light}':g='g(X,Y)*{light}':b='b(X,Y)*{light}'"
    )


def make_cover(track: Track, index: int, path: Path) -> None:
    ffmpeg(["-f", "lavfi", "-i", cover_filter(track, index), "-frames:v", "1", "-pix_fmt", "rgb24", str(path)])


def make_track(track: Track, index: int, cover: Path, path: Path) -> None:
    expr = track_expr(track.bpm, track.key, noise=0)
    seconds = BARS * 4 * 60.0 / track.bpm
    source = f"aevalsrc=exprs='{expr}|{expr.replace('random(0)', 'random(2)')}':s={RATE}:d={seconds:.3f}"
    ffmpeg([
        "-f", "lavfi", "-i", source, "-i", str(cover),
        "-map", "0:a", "-map", "1:v", "-c:a", "libmp3lame", "-b:a", "192k", "-c:v", "png",
        "-disposition:v", "attached_pic", "-id3v2_version", "3",
        "-metadata", f"artist={track.artist}", "-metadata", f"title={track.title}",
        "-metadata", f"album={track.title}", "-metadata", f"genre={track.genre}",
        "-metadata", f"publisher={track.label}", "-metadata", f"date={track.year}",
        "-metadata", "comment=Synthetic track for the Fades screenshots",
        "-metadata:s:v", "title=Album cover", "-metadata:s:v", "comment=Cover (front)",
        str(path),
    ])


def make_loop(loop: Loop, index: int, path: Path) -> None:
    seconds = loop.beats * 60.0 / LOOP_BPM
    expr = loop_expr(loop, noise=0)
    ffmpeg([
        "-f", "lavfi", "-i", f"aevalsrc=exprs='{expr}|{expr}':s={RATE}:d={seconds:.4f}",
        "-c:a", "pcm_s16le", "-metadata", f"title={loop.name}", "-metadata", "artist=Fades Loops",
        str(path),
    ])


def link_models(src: Path, dst: Path) -> list[str]:
    """Hard links the models (no copy, no change to the originals); the
    compiled cache is left out, the app makes its own in `dst`."""
    if not src.is_dir():
        return []
    dst.mkdir(parents=True, exist_ok=True)
    linked = []
    for model in sorted(src.glob(f"*{MODEL_SUFFIX}")):
        target = dst / model.name
        if not target.exists():
            try:
                os.link(model, target)
            except OSError:
                shutil.copy2(model, target)
        linked.append(model.name)
    return linked


def track_file(out: Path, track: Track) -> Path:
    return out / "music" / f"{track.artist} - {track.title}.mp3"


def base_settings(out: Path) -> dict:
    """What every picture shares: every feature on, the synthetic folders,
    no stems unless a picture asks for them."""
    return {
        "features": [],
        "music_folders": [str(out / "music")],
        "import_folders_at_startup": True,
        "auto_analyze_import": True,
        "auto_analyze_on_load": True,
        "stems_dir": str(out / "Stems"),
        "samples_dir": str(out / "Samples"),
        "sets_dir": str(out / "Sample Sets"),
        "recordings_dir": str(out / "Recordings"),
        "stems_beside_track": False,
        "realtime_stems": False,
        "stems_default_load": "Track",
        "deck_count": 2,
        "deck_sizes": ["Full", "Full", "Full", "Full"],
        "show_fx": True,
        "show_browser": True,
        "global_left_loop_recorder": False,
        "fx_units": 2,
        "fx_routing": ["Insert", "Insert", "Insert", "Insert"],
        "fx_panel_mode": ["Group", "Group", "Group", "Group"],
        "fx_pattern_kits": ["", "", "", ""],
        "show_tooltips": False,
        "not_guest_drives": mounted_drive_names(),
        "status": {"clock_bpm": 124.0, "fx": None},
    }


def mounted_drive_names() -> list[str]:
    """Every drive mounted on this machine now, by volume name, so none of
    them opens as a guest library in the pictures (the app lists each drive
    the collection and music folders are not on, such as a work volume or
    a disk image, under GUESTS in the browser)."""
    volumes = Path("/Volumes")
    if not volumes.is_dir():
        return []
    return sorted(p.name for p in volumes.iterdir() if not p.name.startswith("."))


def unit(mode: str, kinds: list[str], on: bool = True) -> dict:
    return {
        "controls": {"mode": mode, "on": on, "dry_wet": 0.6, "kinds": kinds, "amounts": [0.5, 0.4, 0.3],
                     "slot_on": [True, True, False], "assign": [True, False, False, False]},
    }


def shot_settings(out: Path) -> dict[str, dict]:
    """One settings file per picture. The effects come from the final set
    (`EffectKind::ALL` in crates/fx/src/effects/mod.rs)."""
    shots: dict[str, dict] = {}

    def shot(name: str, **changes: object) -> None:
        settings = base_settings(out)
        settings.update(changes)
        shots[name] = settings

    group = ["Delay", "Reverb", "Chorus"]
    single = ["Flanger", "None", "None"]
    fx_two = [unit("Group", group), unit("Single", single), unit("Group", group, False), unit("Group", group, False)]
    shot("prime", realtime_stems=False)
    shot("screenshot", status={"clock_bpm": 124.0, "fx": fx_two})
    shot("stems", realtime_stems=True, stems_default_load="Stems")
    shot("effects", fx_panel_mode=["Group", "Single", "Group", "Group"], status={"clock_bpm": 124.0, "fx": fx_two})
    drum = [unit("DrumMachine", group), unit("Group", group, False), unit("Group", group, False), unit("Group", group, False)]
    shot("drum-machine", fx_panel_mode=["DrumMachine", "Group", "Group", "Group"],
         fx_pattern_kits=["club-kit", "", "", ""], status={"clock_bpm": 124.0, "fx": drum})
    shot("drum-machine-patterns", fx_pattern_kits=["club-kit", "", "", ""])
    sample_b = {"clock_bpm": 124.0, "fx": fx_two,
                "decks": [{"deck_kind": "Track"}, {"deck_kind": "SampleDeck"}, {}, {}]}
    shot("sample-decks", global_left_loop_recorder=True, status=sample_b)
    shot("loop-recorder", global_left_loop_recorder=True)
    shot("save-as-loop")
    shot("saved-loops")
    shot("s4-screens")
    return shots


SHOT_SH = """#!/bin/sh
# One picture on the synthetic library: shot.sh NAME [files for decks A, B...]
# Settings come from shots/NAME.json (copied fresh each run). Without LIVE it
# is a snapshot: the window opens behind every other one, without focus, saves
# NAME.png here and quits. LIVE=1 opens a normal window for the pictures that
# need clicks (it takes the screen: only after the User's go).
# Before any run: the S4 MK2 unplugged. See docs/site/shots.md in Fades-Plus.
OUT=$(cd "$(dirname "$0")" && pwd)
REPO=${FADES_REPO:-%(repo)s}
NAME=$1; shift
[ -f "$OUT/shots/$NAME.json" ] || { echo "no shots/$NAME.json"; exit 1; }
cp "$OUT/shots/$NAME.json" "$OUT/settings.json"
rm -f "$OUT/ui-state.ron"
export FADES_NO_UPDATE_CHECK=1 ORT_DYLIB_PATH="${ORT_DYLIB_PATH:-%(ort)s}"
export FADES_SETTINGS="$OUT/settings.json" FADES_LIBRARY="$OUT/library.sqlite" FADES_MAPPINGS="$OUT/mappings.json"
if [ -n "$LIVE" ]; then
  exec nice -n 10 "$REPO/target/release/Fades" "$@" > "$OUT/$NAME.log" 2>&1
fi
FADES_SNAPSHOT_FRAMES=${FRAMES:-900} FADES_SNAPSHOT="$OUT/$NAME.png" \\
  timeout "${TIMEOUT:-120}" nice -n 10 "$REPO/target/release/Fades" "$@" > "$OUT/$NAME.log" 2>&1
ls -la "$OUT/$NAME.png"
"""


def write_settings(out: Path, repo: Path) -> None:
    (out / "shots").mkdir(parents=True, exist_ok=True)
    for name, settings in shot_settings(out).items():
        (out / "shots" / f"{name}.json").write_text(json.dumps(settings, indent=2) + "\n")
    script = out / "shot.sh"
    script.write_text(SHOT_SH % {"repo": repo, "ort": DEFAULT_ORT})
    script.chmod(0o755)


def build(out: Path, jobs: int, force: bool) -> None:
    for folder in ("music/Loops", "covers", "Stems", "Samples", "Sample Sets", "Recordings"):
        (out / folder).mkdir(parents=True, exist_ok=True)

    def one_track(item: tuple[int, Track]) -> str:
        index, track = item
        cover = out / "covers" / f"{index + 1:02d}.png"
        path = track_file(out, track)
        if force or not cover.exists():
            make_cover(track, index, cover)
        if force or not path.exists():
            make_track(track, index, cover, path)
        return path.name

    def one_loop(item: tuple[int, Loop]) -> str:
        index, loop = item
        path = out / "music" / "Loops" / f"{loop.name}.wav"
        if force or not path.exists():
            make_loop(loop, index, path)
        return path.name

    with ThreadPoolExecutor(max_workers=max(1, jobs)) as pool:
        for name in pool.map(one_track, enumerate(TRACKS)):
            print("track", name)
        for name in pool.map(one_loop, enumerate(LOOPS)):
            print("loop ", name)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("out", type=Path, help="folder to fill (outside the repository's tracked files)")
    parser.add_argument("--models", type=Path, default=DEFAULT_MODELS, help="models to hard-link (stems, similarity)")
    parser.add_argument("--jobs", type=int, default=2, help="ffmpeg processes at once")
    parser.add_argument("--force", action="store_true", help="make the audio and covers again")
    parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parents[2],
                        help="checkout whose target/release/Fades shot.sh runs")
    parser.add_argument("--settings-only", action="store_true", help="write only shots/ and shot.sh")
    args = parser.parse_args()
    if shutil.which("ffmpeg") is None and not args.settings_only:
        print("ffmpeg is needed", file=sys.stderr)
        return 1
    out = args.out.resolve()
    repo = args.repo.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if not args.settings_only:
        build(out, args.jobs, args.force)
        linked = link_models(args.models, out / "models")
        print("models", ", ".join(linked) if linked else f"none found in {args.models}")
    write_settings(out, repo)
    print(f"settings: {out / 'shots'}; run: {out / 'shot.sh'} NAME")
    return 0


if __name__ == "__main__":
    sys.exit(main())
