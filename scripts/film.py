"""DeskReplay's short film, and the picture shown with links to its page.

    python scripts/film.py          (needs Pillow, numpy and ffmpeg; takes some minutes)
    python scripts/film.py 4.6      (one moment, as dist/moment.png)

The windows and the badge are the app's own (shots.py); the game, the drawing and the desktop
are made up. It writes docs/pictures/film.webp (the README) and link.png, and in dist film.mp4
(1920 x 1080, also the Store's trailer), film-upright.mp4 and film-thumbnail.png.
"""

import math
import subprocess
import sys
from multiprocessing import Pool
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

import race
import shots
from race import BOLD, H, W, ease, mix

ROOT = Path(__file__).resolve().parent.parent
PICTURES, DIST = ROOT / "docs" / "pictures", ROOT / "dist"
FPS = 30
CORES = 4
PLAIN = "segoeui.ttf"
NAME, PITCH = "DeskReplay", "Instant replay for games and the desktop"
# No word about the price: the Store shows the same film.
LAST_LINE = "Open source. One small file."

# When things happen, in seconds. The game is `race.Race`, which starts with the film.
PRESS, SAVED = 4.45, 4.8
TO_APP, APP_IN = 7.9, 8.3
TO_DRAWING, DRAWN = 11.3, 14.3
PRESS_2, SAVED_2 = 14.5, 14.85
END, STOP = 17.4, 20.4
# As in src/app/badge.rs.
ENTER, STAY, LEAVE = 0.18, 4.0, 0.25
CAPTIONS = [
    (0.3, 2.5, "You are playing. DeskReplay runs quietly."),
    (PRESS + 0.5, TO_APP - 0.1, "One hotkey, and the last 2 minutes are saved"),
    (APP_IN + 0.4, TO_DRAWING - 0.1, "Every game gets its own folder"),
    (TO_DRAWING + 0.5, PRESS_2 - 0.8, "It records the desktop too"),
    (SAVED_2 + 0.3, END - 0.1, "Same hotkey, same badge"),
]
KEYS = ["Ctrl", "Shift", "F10"]
# The app's window leaves room for a caption, and the badge can be read in a small film.
APP_DPI, BADGE_DPI = 126, 180
# The clips saved in the film, newest first: the desktop, then the game.
SAVED_CLIPS = [("Desktop", 1, 120, 104), shots.CLIPS[0]]


def font(name, size):
    return ImageFont.truetype(name, size)


def fade(t, start, end, ramp=0.25):
    return ease((t - start) / ramp) * ease((end - t) / ramp)


def faded(picture, k):
    if k >= 0.999:
        return picture
    out = picture.copy()
    out.putalpha(picture.getchannel("A").point(lambda v: int(v * k)))
    return out


def put(img, picture, at, shadow=0):
    """Lays a picture with see-through parts on another, with a soft shadow under it."""
    x, y = round(at[0]), round(at[1])
    if shadow:
        n, room = 8, shadow * 3
        size = ((picture.width + 2 * room) // n, (picture.height + 2 * room) // n)
        small = Image.new("L", size)
        shape = picture.getchannel("A").resize((picture.width // n, picture.height // n))
        small.paste(shape, (room // n, (room + shadow // 2) // n))
        soft = small.filter(ImageFilter.GaussianBlur(shadow / n)).point(lambda v: int(v * 0.5))
        mask = soft.resize((size[0] * n, size[1] * n), Image.BICUBIC)
        img.paste((0, 0, 0), (x - room, y - room), mask)
    img.paste(picture, (x, y), picture)


def wallpaper(w, h):
    """Soft evening hills."""
    n = 4  # drawn small: it is smooth, and the hills are drawn after
    sky = Image.new("RGB", (w // n, h // n))
    px = sky.load()
    for y in range(h // n):
        for x in range(w // n):
            u, v = x * n / w, y * n / h
            glow = max(0, 1 - math.hypot(u - 0.3, (v - 0.55) * 0.8) * 1.9) ** 2
            low = mix((24, 40, 96), (232, 132, 118), min(1, v * 1.25))
            px[x, y] = tuple(int(min(255, a + g * glow)) for a, g in zip(low, (70, 90, 50)))
    img = sky.resize((w, h), Image.BICUBIC).filter(ImageFilter.GaussianBlur(6))
    big_w, big_h = 2 * w, 2 * h  # drawn big, for smooth edges
    for i, colour in enumerate([(120, 84, 130), (74, 62, 116), (44, 44, 92), (22, 26, 60)]):
        hill = Image.new("L", (big_w, big_h), 0)
        top = [(x, big_h * (0.6 + 0.1 * i + 0.05 * math.sin(x / big_w * (5 + i * 1.7) + i * 2.1)
                            + 0.015 * math.sin(x / big_w * 17 + i))) for x in range(0, big_w + 8, 8)]
        ImageDraw.Draw(hill).polygon(top + [(big_w, big_h), (0, big_h)], fill=255)
        img.paste(colour, mask=hill.resize((w, h), Image.LANCZOS))
    return img


def words(text, f, wide=W, high=110, strong=200):
    """White text with a soft shadow, in the middle of a see-through strip."""
    img = Image.new("RGBA", (wide, high))
    at = (wide // 2, high // 2)
    ImageDraw.Draw(img).text(at, text, font=f, fill=(0, 0, 0, strong), anchor="mm")
    img = img.filter(ImageFilter.GaussianBlur(10))
    ImageDraw.Draw(img).text(at, text, font=f, fill="white", anchor="mm")
    return img


def arrow(size=2.2):
    n = 4
    points = [(0, 0), (0, 16.5), (3.9, 12.9), (6.4, 18.6), (9, 17.5), (6.5, 11.9), (11.7, 11.7)]
    img = Image.new("RGBA", (round(16 * size * n), round(22 * size * n)))
    ImageDraw.Draw(img).polygon([((x + 1) * size * n, (y + 1) * size * n) for x, y in points],
                                fill="white", outline="black", width=round(size * n))
    return img.resize((img.width // n, img.height // n), Image.LANCZOS)


def logo(size):
    return Image.open(PICTURES / "logo.png").convert("RGBA").resize((size, size), Image.LANCZOS)


# ---- The keys that are pressed ----

def key(text, down):
    """A key of a keyboard; `down` from 0 to 1."""
    f = font(BOLD, 40)
    wide = max(104, round(f.getlength(text)) + 60)
    n = 2
    img = Image.new("RGBA", (wide * n, 112 * n))
    d = ImageDraw.Draw(img)
    top = round(8 * down) * n
    d.rounded_rectangle((0, 12 * n, wide * n - 1, 112 * n - 1), 18 * n, fill=(20, 22, 32, 255))
    face = mix((246, 247, 251), (96, 205, 255), down)
    d.rounded_rectangle((0, top, wide * n - 1, top + 98 * n), 18 * n, fill=face + (255,))
    d.text((wide * n / 2, top + 47 * n), text, font=font(BOLD, 40 * n), fill=(24, 26, 38), anchor="mm")
    return img.resize((wide, 112), Image.LANCZOS)


def keys(img, t, press, y=900):
    k = fade(t, press - 0.75, press + 0.75, 0.2)
    if k <= 0.01:
        return
    down = ease((t - press + 0.07) / 0.07) * (1 - ease((t - press - 0.16) / 0.12))
    made = [key(text, down) for text in KEYS]
    gap = 20
    x = (W - sum(m.width for m in made) - gap * (len(made) - 1)) / 2
    for picture in made:
        put(img, faded(picture, k), (x, y), 0)
        x += picture.width + gap


# ---- A drawing program, for the desktop ----

class Drawing:
    """A made-up one, in which a mountain is drawn line by line."""

    SIZE = (1330, 830)
    # The lines: colour, width, points on the paper from 0 to 1.
    LINES = [
        ((74, 84, 128), 11, [(0.07, 0.80), (0.20, 0.52), (0.28, 0.62), (0.45, 0.24), (0.60, 0.56),
                             (0.69, 0.42), (0.93, 0.80)]),
        ((255, 255, 255), 9, [(0.385, 0.385), (0.42, 0.43), (0.45, 0.37), (0.49, 0.44), (0.53, 0.40)]),
        ((250, 156, 92), 13, [(0.80 + 0.055 * math.cos(a / 60 * 2 * math.pi),
                               0.22 + 0.095 * math.sin(a / 60 * 2 * math.pi)) for a in range(61)]),
        ((74, 160, 190), 10, [(0.05 + 0.9 * i / 160, 0.87 + 0.016 * math.sin(i * 0.24)) for i in range(161)]),
    ]
    COLOURS = [(74, 84, 128), (250, 156, 92), (74, 160, 190), (120, 190, 110), (238, 96, 96), (250, 210, 90)]

    def __init__(self):
        w, h = self.SIZE
        n = 2
        img = Image.new("RGB", (w * n, h * n), (32, 34, 44))
        d = ImageDraw.Draw(img)
        s = lambda *v: [x * n for x in v]
        d.text(s(28, 28), "Sketch", font=font(PLAIN, 22 * n), fill=(230, 232, 240), anchor="lm")
        for i, x in enumerate((w - 130, w - 82, w - 34)):
            if i == 0:
                d.line(s(x - 7, 28, x + 7, 28), fill=(190, 194, 206), width=n * 2)
            elif i == 1:
                d.rectangle(s(x - 6, 22, x + 6, 34), outline=(190, 194, 206), width=n * 2)
            else:
                d.line(s(x - 6, 22, x + 6, 34), fill=(190, 194, 206), width=n * 2)
                d.line(s(x - 6, 34, x + 6, 22), fill=(190, 194, 206), width=n * 2)
        for i, colour in enumerate(self.COLOURS):
            y = 108 + i * 62
            d.ellipse(s(26, y, 64, y + 38), fill=colour)
        self.paper = (92, 62, w - 26, h - 26)
        d.rounded_rectangle(s(*self.paper), 8 * n, fill=(38, 44, 66))
        self.window = shots.rounded(img.resize(self.SIZE, Image.LANCZOS), 14)
        self.steps = [(i, j) for i, line in enumerate(self.LINES) for j in range(len(line[2]) - 1)]
        lengths = [self.length(*step) for step in self.steps]
        self.ends = [sum(lengths[:i + 1]) / sum(lengths) for i in range(len(lengths))]

    def length(self, line, part):
        (ax, ay), (bx, by) = self.LINES[line][2][part:part + 2]
        return math.hypot((bx - ax) * 1.6, by - ay)

    def at(self, point):
        left, top, right, bottom = self.paper
        return left + point[0] * (right - left), top + point[1] * (bottom - top)

    def drawn(self, k):
        """The window with a part `k` of the drawing done, and where the pen is."""
        n = 2
        layer = Image.new("RGBA", (self.SIZE[0] * n, self.SIZE[1] * n))
        d = ImageDraw.Draw(layer)
        pen, begin = self.at(self.LINES[0][2][0]), 0.0
        for (line, part), end in zip(self.steps, self.ends):
            if k <= begin:
                break
            share = min(1, (k - begin) / (end - begin))
            colour, width, points = self.LINES[line]
            a, b = self.at(points[part]), self.at(points[part + 1])
            pen = (a[0] + (b[0] - a[0]) * share, a[1] + (b[1] - a[1]) * share)
            d.line([v * n for v in (*a, *pen)], fill=colour, width=width * n)
            for x, y in (a, pen):
                r = width * n / 2
                d.ellipse((x * n - r, y * n - r, x * n + r, y * n + r), fill=colour)
            begin = end
        img = self.window.copy()
        img.alpha_composite(layer.resize(self.SIZE, Image.LANCZOS))
        return img, pen


# ---- The film ----

class Film:
    def __init__(self):
        self.game = race.Race()
        self.back = wallpaper(W, H)
        pages, _ = shots.windows("dark", APP_DPI)
        _, badges = shots.windows("dark", BADGE_DPI, SAVED_CLIPS)
        self.app = pages["home"]
        self.badges = badges["clip-1"], badges["clip-0"]
        self.drawing, self.arrow = Drawing(), arrow()
        self.texts = {text: words(text, font(BOLD, 54)) for _, _, text in CAPTIONS}
        self.end_card = self.make_end()
        # What the badges show: how the clip ends, where the key was pressed.
        self.saved = (self.with_picture(self.badges[0], self.game.frame(PRESS)),
                      self.with_picture(self.badges[1], self.desk(PRESS_2)))

    @staticmethod
    def with_picture(badge, picture):
        """The app's badge, with another picture from a clip: 107 x 60 at (10, 10) of 324."""
        k = badge.width / 324
        small = shots.rounded(picture.resize((round(107 * k), round(60 * k)), Image.LANCZOS), 4 * k)
        out = badge.copy()
        out.alpha_composite(small, (round(10 * k), round(10 * k)))
        return out

    def badge(self, img, t, picture, saved):
        since = t - saved
        if since < 0 or since > ENTER + STAY + LEAVE:
            return
        if since < ENTER:
            shown = 1 - (1 - since / ENTER) ** 3
        elif since < ENTER + STAY:
            shown = 1
        else:
            shown = 1 - (since - ENTER - STAY) / LEAVE
        margin = 16 * picture.width / 324
        at = (W - margin - picture.width + margin * (1 - shown), margin)
        put(img, faded(picture, shown), at, shadow=26)

    def desk(self, t):
        """The desktop with DeskReplay's window, then with the drawing program."""
        img = self.back.copy()
        k = ease((t - TO_DRAWING) / 0.5)
        if t > TO_DRAWING:
            part = ease((t - TO_DRAWING - 0.6) / (DRAWN - TO_DRAWING - 0.6))
            window, pen = self.drawing.drawn(part)
            x, y = (W - window.width) / 2, 46 + 60 * (1 - k)
            put(img, faded(window, k), (x, y), shadow=40)
            if k > 0.9:
                put(img, self.arrow, (x + pen[0] - 2, y + pen[1] - 2))
        if k < 1:
            up = ease((t - APP_IN + 0.35) / 0.5)
            shown = up * (1 - k)
            at = ((W - self.app.width) / 2, 36 + 90 * (1 - up) + 60 * k)
            put(img, faded(self.app, shown), at, shadow=40)
        return img

    def make_end(self):
        layer = Image.new("RGBA", (W, H))
        picture = logo(190)
        layer.paste(picture, ((W - 190) // 2, 250), picture)
        for text, f, y in ((NAME, font(BOLD, 112), 480), (PITCH, font(PLAIN, 56), 620),
                           (LAST_LINE, font(PLAIN, 42), 712)):
            layer.alpha_composite(words(text, f, high=170), (0, y))
        return layer

    def frame(self, t):
        k = ease((t - TO_APP) / 0.4)
        if k < 1:
            img = self.game.frame(t)
            if k > 0:
                img = Image.blend(img, self.desk(t), k)
        else:
            img = self.desk(t)
        self.badge(img, t, self.saved[0], SAVED)
        self.badge(img, t, self.saved[1], SAVED_2)
        over = ease((t - END) / 0.45)
        if over > 0:
            soft = self.back.filter(ImageFilter.GaussianBlur(30))
            img = Image.blend(img, Image.blend(soft, Image.new("RGB", soft.size, (10, 12, 30)), 0.45), over)
            put(img, faded(self.end_card, ease((t - END - 0.2) / 0.4)), (0, 0))
        keys(img, t, PRESS)
        keys(img, t, PRESS_2)
        for start, end, text in CAPTIONS:
            k = fade(t, start, end)
            if k > 0.01:
                put(img, faded(self.texts[text], k), (0, H - 138))
        return img


# ---- Writing it ----

def link_picture(film):
    """1280 x 640, as GitHub asks for."""
    img = film.back.resize((1280, 720), Image.LANCZOS).crop((0, 60, 1280, 700))
    screen = film.game.frame(PRESS + 1.2)
    film.badge(screen, SAVED + 1, film.saved[0], SAVED)
    small = shots.rounded(screen.resize((640, 360), Image.LANCZOS), 14)
    put(img, small, (592, 140), shadow=30)
    picture = logo(96)
    put(img, picture, (68, 124))
    d = ImageDraw.Draw(img)
    d.text((70, 306), NAME, font=font(BOLD, 72), fill="white", anchor="ls")
    for i, text in enumerate(("Instant replay for games", "and the desktop.", "Light, free, open source.")):
        d.text((72, 366 + i * 46), text, font=font(PLAIN, 34), fill=(232, 234, 246), anchor="ls")
    img.save(PICTURES / "link.png", optimize=True)


def upright(frame, back):
    """1080 x 1920 for phones: the film in the middle, what it is above and below."""
    img = back.copy()
    img.paste(frame.resize((1080, 608), Image.LANCZOS), (0, 640))
    return img


def upright_back():
    back = wallpaper(1920, 1920).crop((300, 0, 1380, 1920)).filter(ImageFilter.GaussianBlur(24))
    back = Image.blend(back, Image.new("RGB", back.size, (10, 12, 30)), 0.35)
    for text, f, y in (("Save what", font(BOLD, 104), 250), ("just happened", font(BOLD, 104), 370),
                       (NAME, font(BOLD, 84), 1430), ("Open source", font(PLAIN, 48), 1530)):
        put(back, words(text, f, wide=1080, high=170), (0, y))
    put(back, logo(130), (475, 1310))
    return back


def encode(size, *how):
    command = ["ffmpeg", "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24",
               "-s", f"{size[0]}x{size[1]}", "-r", str(FPS), "-i", "-", *map(str, how)]
    return subprocess.Popen(command, stdin=subprocess.PIPE)


SHARED = {}


def share(film, back):
    SHARED.update(film=film, back=back)


def both(i):
    """Picture `i` of the film, wide and upright."""
    frame = SHARED["film"].frame(i / FPS)
    return frame.tobytes(), upright(frame, SHARED["back"]).tobytes()


def write(film):
    mp4 = ("-c:v", "libx264", "-crf", "18", "-preset", "slow", "-pix_fmt", "yuv420p",
           "-movflags", "+faststart")
    small = ("-vf", "fps=20,scale=900:-2:flags=lanczos", "-c:v", "libwebp_anim", "-quality", "80",
             "-compression_level", "6", "-loop", "0")
    wide = [encode((W, H), *mp4, DIST / "film.mp4"), encode((W, H), *small, PICTURES / "film.webp")]
    tall = encode((1080, 1920), *mp4, DIST / "film-upright.mp4")
    with Pool(CORES, share, (film, upright_back())) as pool:
        for frame, high in pool.imap(both, range(round(STOP * FPS))):
            for to in wide:
                to.stdin.write(frame)
            tall.stdin.write(high)
    for to in (*wide, tall):
        to.stdin.close()
        if to.wait() != 0:
            raise SystemExit("ffmpeg failed")


def main():
    DIST.mkdir(exist_ok=True)
    film = Film()
    if sys.argv[1:]:
        film.frame(float(sys.argv[1])).save(DIST / "moment.png")
        return
    link_picture(film)
    film.frame(SAVED + 1.2).save(DIST / "film-thumbnail.png", optimize=True)
    write(film)


if __name__ == "__main__":
    main()
