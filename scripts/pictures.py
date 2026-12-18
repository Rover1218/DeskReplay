"""The README's pictures and the Microsoft Store's, with the app's own windows (shots.py).

    python scripts/pictures.py     (needs Pillow, numpy and ffmpeg)

It writes docs/pictures and dist/store-pictures. The Store wants whole screens.
"""

from PIL import Image

import film
import race
import shots
from race import H, W

OUT = film.PICTURES
STORE = film.DIST / "store-pictures"
# Windows on a whole screen, for the Store, in this order after the game with the badge.
STORE_PAGES = ["home", "video", "sound", "hotkeys", "saving"]


def save(picture, path, width=None):
    if width:
        size = (width, round(picture.height * width / picture.width))
        picture = picture.resize(size, Image.LANCZOS)
    picture.convert("RGB").save(path, optimize=True)


def on_desktop(back, window):
    img = back.copy()
    at = ((img.width - window.width) // 2, (img.height - window.height) // 2)
    film.put(img, window, at, shadow=40)
    return img


def with_badge(game, badge):
    """The end of a race, just after its clip was saved."""
    picture = game.frame(film.PRESS)
    img = game.frame(film.SAVED + 1)
    badge = film.Film.with_picture(badge, picture)
    margin = round(16 * badge.width / 324)
    film.put(img, badge, (W - margin - badge.width, margin), shadow=24)
    return img


def trailer_art(back):
    """Shown behind the Store's trailer. The Store wants no text and no window on it."""
    img = back.copy()
    icon = film.logo(440)
    film.put(img, icon, ((W - 440) // 2, 270), shadow=50)
    return img


def main():
    STORE.mkdir(parents=True, exist_ok=True)
    back = film.wallpaper(W, H)
    pages, _ = shots.windows("dark", 130)
    light, _ = shots.windows("light", 130)
    _, badges = shots.windows("dark", 168)
    game = race.Race()

    race_won = with_badge(game, badges["clip-0"])
    save(race_won, STORE / "1-badge.png")
    for i, name in enumerate(STORE_PAGES, 2):
        save(on_desktop(back, pages[name]), STORE / f"{i}-{name}.png")

    save(trailer_art(back), STORE / "trailer-art.png")

    # The README shows windows close up: the desktop only a little around them.
    near = (270, 45, W - 270, H - 45)
    save(race_won, OUT / "badge.png", 1100)
    for name in ("home", "video", "sound", "hotkeys", "saving"):
        save(on_desktop(back, pages[name]).crop(near), OUT / f"{name}.png", 1100)
    save(on_desktop(back, light["home"]).crop(near), OUT / "home-light.png", 1100)
    setup = on_desktop(back, shots.setup("dark", 130))
    save(setup.crop((510, 45, W - 510, H - 45)), OUT / "setup.png", 760)


if __name__ == "__main__":
    main()
