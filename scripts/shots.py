"""Pictures of DeskReplay's own windows, with made-up clips and names.

A test copy of the app draws them off screen (see src/app/sample.rs and snapshot.rs). It has
a folder of its own, so it touches neither real settings nor real clips, and makes no sound.
"""

import json
import os
import subprocess
import tempfile
import time
from datetime import datetime, timedelta
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
PROGRAM = TARGET / "release" / "deskreplay.exe"
PAGES = ["home", "video", "sound", "hotkeys", "saving", "pc", "about"]
# The badges that snapshot.rs makes before those of the clips.
OTHER_BADGES = ["sample", "plain", "paused", "muted", "problem", "writing"]
# Made-up clips: folder, minutes ago, seconds, MB.
CLIPS = [
    ("Night Race", 2, 120, 287),
    ("Desktop", 34, 120, 96),
    ("Night Race", 51, 120, 291),
    ("Sky Islands", 60 * 22, 120, 274),
    ("Sky Islands", 60 * 23 + 17, 97, 203),
    ("Desktop", 60 * 47, 120, 88),
]
# When these pictures are made: the same for all of them, so that they fit together.
NOW = datetime.now()
# At most this long for the app to take all its pictures.
LONGEST = 60


def run(*command, **more):
    subprocess.run([str(c) for c in command], check=True, capture_output=True, **more)


def short_video(path, seconds):
    run("ffmpeg", "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=black:s=64x36:r=1",
        "-t", seconds, "-c:v", "libx264", "-movflags", "+faststart", path)


def make_bigger(path, size):
    """Adds an empty part to a video, which takes no room on the disk."""
    run("fsutil", "sparse", "setflag", path)
    with open(path, "r+b") as f:
        end = f.seek(0, os.SEEK_END)
        f.write((1).to_bytes(4, "big") + b"free" + (size - end).to_bytes(8, "big"))
        f.truncate(size)


def make_clips(folder, clips):
    """Their times are just before now, so the list says "Today" and "Yesterday"."""
    for game, minutes, seconds, megabytes in clips:
        when = NOW - timedelta(minutes=minutes, seconds=minutes % 47)
        path = folder / game / f"{game} {when:%Y-%m-%d %H-%M-%S}.mp4"
        path.parent.mkdir(parents=True, exist_ok=True)
        short_video(path, seconds)
        make_bigger(path, int(megabytes * 1024 * 1024))
        os.utime(path, (when.timestamp(), when.timestamp()))


def settings(clips):
    """Silent, without a microphone, and on the game chip. The hotkeys are the app's own."""
    return {"clips_folder": str(clips), "chip": "Game", "save_sound": False, "badge": False,
            "mic": False, "system_sound": True, "start_with_windows": False}


def take(theme, dpi, *flags, clips=CLIPS):
    """Runs a test copy until it has saved its pictures; returns them by file name."""
    with tempfile.TemporaryDirectory(prefix="deskreplay-", ignore_cleanup_errors=True) as place:
        place = Path(place)
        home, out = place / "home", place / "out"
        home.mkdir()
        if "--setup" not in flags:  # a new install has no settings yet
            make_clips(home / "clips", clips)
            (home / "settings.json").write_text(json.dumps(settings(home / "clips")))
        env = {**os.environ, "DESKREPLAY_HOME": str(home), "DESKREPLAY_SAMPLE": str(dpi),
               "DESKREPLAY_THEME": theme}
        subprocess.run([str(PROGRAM), *flags, "--snapshot", str(out)], env=env, check=True,
                       timeout=LONGEST)
        time.sleep(0.5)
        return {f.stem: Image.open(f).convert("RGB") for f in sorted(out.glob("*.bmp"))}


def windows(theme, dpi=144, clips=CLIPS):
    """The pages of the main window, by name, and the badges."""
    made = take(theme, dpi, clips=clips)
    pages = {name: as_window(made[f"page-{i}"], dpi) for i, name in enumerate(PAGES)}
    names = OTHER_BADGES + [f"clip-{i}" for i in range(len(clips))]
    badges = {name: rounded(made[f"badge-{i}"], 8 * dpi / 96) for i, name in enumerate(names)}
    return pages, badges


def setup(theme, dpi=144):
    return as_window(take(theme, dpi, "--setup")["setup"], dpi)


def rounded(picture, radius):
    """With Windows 11's round corners."""
    n = 4
    mask = Image.new("L", (picture.width * n, picture.height * n))
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, mask.width - 1, mask.height - 1),
                                           radius * n, fill=255)
    whole = picture.convert("RGBA")
    whole.putalpha(mask.resize(picture.size, Image.LANCZOS))
    return whole


def as_window(picture, dpi):
    """Cuts off the unseen edges by which Windows lets a window be resized: they are black."""
    middle = picture.height // 2
    seen = [x for x in range(picture.width) if picture.getpixel((x, middle)) != (0, 0, 0)]
    top = next(y for y in range(picture.height)
               if picture.getpixel((picture.width // 2, y)) != (0, 0, 0))
    bottom = next(y for y in range(picture.height - 1, 0, -1)
                  if picture.getpixel((picture.width // 2, y)) != (0, 0, 0))
    return rounded(picture.crop((seen[0], top, seen[-1] + 1, bottom + 1)), 8 * dpi / 96)


if __name__ == "__main__":
    out = ROOT / "dist" / "shots"
    out.mkdir(parents=True, exist_ok=True)
    for look in ("dark", "light"):
        pages, badges = windows(look)
        for name, picture in {**pages, **badges, "setup": setup(look)}.items():
            picture.save(out / f"{look}-{name}.png")
