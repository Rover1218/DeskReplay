"""The logos for the Store's package and the README, drawn by the app's own icon code at each
size, so none is scaled up.

    python scripts/make-logos.py        (needs Pillow)
"""
import os
import subprocess

from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ASSETS = os.path.join(ROOT, "package", "store", "Assets")
PICTURES = os.path.join(ROOT, "docs", "pictures")


def icon(size):
    """The app's icon at exactly `size` pixels."""
    run = ["cargo", "run", "--quiet", "--release", "--bin", "draw_icon", "--", str(size)]
    raw = subprocess.run(run, cwd=ROOT, check=True, capture_output=True).stdout
    return Image.frombytes("RGBA", (size, size), raw)


def on_tile(size, part):
    """The icon in the middle of an empty tile, taking up `part` of it."""
    tile = Image.new("RGBA", (size, size))
    small = icon(round(size * part))
    at = (size - small.width) // 2
    tile.paste(small, (at, at))
    return tile


def main():
    os.makedirs(ASSETS, exist_ok=True)
    os.makedirs(PICTURES, exist_ok=True)
    save = lambda img, *name: img.save(os.path.join(*name), optimize=True)
    for scale in (1, 2):
        save(icon(50 * scale), ASSETS, f"StoreLogo.scale-{scale}00.png")
        save(on_tile(150 * scale, 0.6), ASSETS, f"Square150x150Logo.scale-{scale}00.png")
        save(icon(44 * scale), ASSETS, f"Square44x44Logo.scale-{scale}00.png")
    for size in (16, 20, 24, 32, 40, 48, 64, 256):
        drawn = icon(size)
        # The same without a coloured plate behind it, on dark and on light.
        for form in ("", "_altform-unplated", "_altform-lightunplated"):
            save(drawn, ASSETS, f"Square44x44Logo.targetsize-{size}{form}.png")
    # Large, since the pictures and the film show it too (film.py makes it smaller).
    save(icon(512), PICTURES, "logo.png")


if __name__ == "__main__":
    main()
