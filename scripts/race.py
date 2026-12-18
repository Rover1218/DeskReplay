"""Night Race: a made-up racing game for DeskReplay's pictures and film. Everything in it is
drawn here, so nobody's game is shown. `Race.frame(t)` gives its picture at `t` seconds.

    python scripts/race.py 3.2 race.png      (one picture, to look at)
"""

import math
import random
import sys

import numpy as np
from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

W, H = 1920, 1080
HORIZON = 0.45 * H
# How wide the road is: half of it, in pixels, at one screen height under the horizon.
ROAD = 1.02 * W
NEAREST = 1 - HORIZON / H
BOLD, BLACK = "seguisb.ttf", "seguibl.ttf"

# What happens when, in seconds.
BOOST, PASS, WON = 1.5, 2.45, 3.5
OWN_DEPTH = 1 / 0.40

RED = ((255, 96, 78), (190, 22, 24), (84, 8, 14))
BLUE = ((96, 206, 226), (20, 112, 158), (6, 36, 66))


def ease(t):
    t = min(1.0, max(0.0, t))
    return t * t * (3 - 2 * t)


def mix(a, b, k):
    return tuple(round(x + (y - x) * k) for x, y in zip(a, b))


def font(name, size):
    return ImageFont.truetype(name, size)


# ---- The cars, seen from behind ----

def shade(size, top, middle, bottom, turn):
    """A picture that goes from `top` over `middle` at `turn` (0 to 1) to `bottom`."""
    w, h = size
    k = np.linspace(0, 1, h)[:, None]
    up, down = np.clip(k / turn, 0, 1), np.clip((k - turn) / (1 - turn), 0, 1)
    a, b, c = (np.array(x, float)[None] for x in (top, middle, bottom))
    rows = np.where(k < turn, a + (b - a) * up, b + (c - b) * down)
    return Image.fromarray(np.repeat(rows[:, None], w, 1).astype("uint8"), "RGB")


class Painter:
    """Draws soft shapes on a see-through picture; sizes are for a car 1000 wide."""

    def __init__(self, w, h, n=2):
        self.n, self.img = n, Image.new("RGBA", (w * n, h * n))

    def mask(self, draw, blur=0):
        mask = Image.new("L", self.img.size)
        draw(ImageDraw.Draw(mask), lambda *p: [v * self.n for v in p])
        return mask.filter(ImageFilter.GaussianBlur(blur * self.n)) if blur else mask

    def fill(self, mask, colour):
        """`colour` is one, or three from top to bottom of the shape."""
        box = mask.getbbox()
        if not box:
            return
        if isinstance(colour[0], tuple):
            paint = shade((box[2] - box[0], box[3] - box[1]), *colour, 0.45)
        else:
            paint = Image.new("RGB", (box[2] - box[0], box[3] - box[1]), colour[:3])
        layer = Image.new("RGBA", self.img.size)
        layer.paste(paint, box[:2])
        strength = colour[3] / 255 if len(colour) == 4 else 1
        layer.putalpha(mask.point(lambda v: round(v * strength)))
        self.img.alpha_composite(layer)

    def polygon(self, points, colour, blur=0):
        self.fill(self.mask(lambda d, s: d.polygon(s(*points), fill=255), blur), colour)

    def rounded(self, box, r, colour, blur=0):
        draw = lambda d, s: d.rounded_rectangle(s(*box), r * self.n, fill=255)
        self.fill(self.mask(draw, blur), colour)

    def ellipse(self, box, colour, blur=0):
        self.fill(self.mask(lambda d, s: d.ellipse(s(*box), fill=255), blur), colour)


def mirrored(points, middle=500):
    """The other half of a shape whose left half is given from top to bottom."""
    pairs = list(zip(points[::2], points[1::2]))
    other = [(2 * middle - x, y) for x, y in reversed(pairs)]
    return [v for p in pairs + other for v in p]


def car(colours):
    """1000 x 560, standing on the lower edge."""
    light, body, dark = colours
    p = Painter(1000, 560)
    for x in (70, 770):  # wheels
        p.rounded((x, 330, x + 160, 548), 34, ((20, 20, 26), (12, 12, 16), (4, 4, 6)))
        p.rounded((x + 26, 356, x + 134, 530), 24, (26, 27, 34))
    p.polygon(mirrored([330, 60, 236, 206]), (dark, body, dark))  # the roof and its pillars
    p.polygon(mirrored([352, 80, 276, 204]), ((58, 74, 104), (18, 24, 42), (10, 12, 22)))
    p.polygon([360, 84, 470, 84, 372, 200, 296, 200], (150, 180, 220, 46))
    p.polygon(mirrored([336, 58, 366, 44]), (light, body, body))
    p.polygon(mirrored([236, 200, 92, 250, 60, 330, 64, 440, 110, 492]), (light, body, dark))
    p.polygon(mirrored([236, 202, 130, 240, 128, 246]), light + (150,), blur=3)
    p.polygon(mirrored([150, 262, 122, 300, 128, 336]), ((12, 10, 16), (22, 16, 22), (10, 8, 12)))
    p.rounded((150, 286, 850, 300), 7, (255, 70, 58))  # the light across the back
    p.rounded((150, 290, 850, 296), 3, (255, 214, 200))
    for x in (150, 742):
        p.rounded((x, 276, x + 108, 316), 12, (255, 58, 48))
        p.rounded((x + 10, 288, x + 98, 304), 8, (255, 206, 190))
    p.rounded((418, 352, 582, 392), 6, (214, 218, 226))
    p.polygon(mirrored([180, 412, 150, 470, 196, 520]), ((16, 16, 22), (10, 10, 14), (4, 4, 6)))
    for x in range(330, 700, 68):
        p.polygon([x, 430, x + 8, 430, x + 10, 514, x - 4, 514], (40, 42, 52))
    for x in (226, 702):
        p.ellipse((x, 446, x + 72, 500), ((150, 154, 166), (70, 74, 86), (30, 32, 40)))
        p.ellipse((x + 10, 454, x + 62, 494), (8, 8, 10))
    for x in (250, 724):  # the wing
        p.polygon([x, 168, x + 26, 168, x + 34, 232, x - 4, 232], dark)
    p.rounded((110, 138, 890, 172), 12, (light, body, dark))
    p.rounded((124, 141, 876, 148), 3, (255, 255, 255, 70))
    return p.img.resize((1000, 560), Image.LANCZOS)


def glow(size, colour, power=2.2):
    """A round light that fades to nothing at its edge."""
    y, x = np.mgrid[-1:1:size * 1j, -1:1:size * 1j]
    strength = np.clip(1 - np.hypot(x, y), 0, 1) ** power
    return (strength[..., None] * np.array(colour, float)).astype("float32")


# ---- The city behind ----

def city(w, h, seed):
    """Sky, moon and houses; wider than the screen, to turn with the road."""
    rng = random.Random(seed)
    y, x = np.mgrid[0:1:h * 1j, 0:1:w * 1j]
    top, low = np.array((7, 12, 34.0)), np.array((40, 58, 104.0))
    sky = top + (low - top) * (y[..., None] ** 1.6)
    warm = np.exp(-(((x - 0.55) / 0.26) ** 2)) * np.clip(y, 0, 1) ** 4
    sky += warm[..., None] * np.array((196, 96, 44.0))
    img = Image.fromarray(np.clip(sky, 0, 255).astype("uint8"), "RGB")
    d = ImageDraw.Draw(img)
    for _ in range(260):
        sx, sy, b = rng.randrange(w), rng.random() ** 1.5 * h * 0.7, rng.randrange(70, 190)
        d.ellipse((sx, sy, sx + 2, sy + 2), fill=(b, b, min(255, b + 30)))
    moon = Image.new("L", (w, h))
    mx, my, r = round(w * 0.33), round(h * 0.3), round(h * 0.075)
    ImageDraw.Draw(moon).ellipse((mx - r, my - r, mx + r, my + r), fill=255)
    halo = moon.filter(ImageFilter.GaussianBlur(h * 0.09))
    img.paste((150, 172, 220), mask=halo.point(lambda v: round(v * 0.5)))
    img.paste((240, 240, 228), mask=moon.filter(ImageFilter.GaussianBlur(1.2)))
    for far, colour, lit in ((0.62, (24, 34, 70), 0.10), (1.0, (11, 16, 38), 0.2)):
        houses(d, rng, w, h, far, colour, lit)
    return img


def houses(d, rng, w, h, size, colour, lit):
    x = -40
    while x < w:
        wide = rng.randrange(60, 150)
        tall = h * (0.1 + 0.34 * rng.random() ** 1.7) * (0.75 + 0.5 * size)
        tall *= 0.6 + 0.7 * math.exp(-(((x / w) - 0.56) / 0.2) ** 2)
        top = h - tall
        d.rectangle((x, top, x + wide, h), fill=colour)
        if rng.random() < 0.3:
            d.rectangle((x + wide * 0.46, top - 34, x + wide * 0.5, top), fill=colour)
            d.ellipse((x + wide * 0.44, top - 38, x + wide * 0.52, top - 32), fill=(255, 70, 60))
        for wy in range(int(top) + 12, h - 8, 15):
            for wx in range(int(x) + 8, int(x + wide) - 10, 13):
                if rng.random() < lit:
                    warm = rng.choice([(255, 206, 128), (255, 176, 96), (170, 206, 255)])
                    d.rectangle((wx, wy, wx + 5, wy + 7), fill=mix(colour, warm, 0.35 + 0.6 * size * rng.random()))
        x += wide + rng.choice([0, 0, 6, 24])


# ---- The game ----

class Race:
    def __init__(self):
        self.city = city(round(W * 1.5), round(HORIZON) + 2, seed=7)
        self.own, self.rival = car(RED), car(BLUE)
        y = np.arange(H, dtype="float32")[:, None]
        self.depth = np.clip((y - HORIZON) / H, 1e-4, None)  # 0 at the horizon
        self.x = np.arange(W, dtype="float32")[None]
        self.lamp = glow(420, (255, 188, 110))
        self.red = glow(420, (255, 46, 34))
        self.flame = glow(200, (120, 190, 255), 1.6)
        sy, sx = np.mgrid[-1:1:H * 1j, -1:1:W * 1j]
        self.corner = np.clip(1.12 - 0.42 * (sx**2 + sy**2), 0.4, 1)[..., None].astype("float32")
        self.rng = random.Random(3)
        self.drops = [(self.rng.uniform(-3, 3), self.rng.uniform(0.1, 2.4), self.rng.uniform(0, 9))
                      for _ in range(150)]

    # How things move.

    def travelled(self, t):
        fast = max(0.0, t - BOOST)
        return 15.0 * t + 3.2 * min(fast, 1.4) ** 2 + 8.9 * max(0.0, fast - 1.4)

    def speed(self, t):
        return 268 + 46 * ease((t - BOOST) / 1.6) + 1.6 * math.sin(t * 9)

    def bend(self, t):
        return 0.55 * math.sin(t * 0.62 + 0.5) - 0.12

    def own_lane(self, t):
        return 0.30 - 0.72 * ease((t - BOOST + 0.15) / 0.8) + 0.36 * ease((t - PASS - 0.5) / 1.0)

    def rival_depth(self, t):
        """Its distance: far ahead, then beside, then behind the camera."""
        gap = 1.5 + 0.7 * math.cos(t * 1.1) - 2.0 * ease((t - BOOST) / 1.6) - 1.4 * max(0, t - PASS)
        return OWN_DEPTH + gap

    def middle(self, depth, t):
        """Where the road's middle is at a depth (0 at the horizon), in pixels."""
        far = (1 - np.clip(depth / NEAREST, 0, 1)) ** 3
        return W / 2 + self.bend(t) * W * 0.34 * far - self.own_lane(t) * ROAD * depth * 0.62

    def place(self, side, distance, t):
        """Where something stands: x, y and the pixels of one road half there."""
        depth = 1 / distance
        size = ROAD * depth
        return float(self.middle(depth, t)) + side * size, HORIZON + depth * H, size

    # What is drawn, from the back to the front.

    def sky(self, t):
        turn = W * 0.25 + 260 * math.sin(t * 0.62 + 0.5) * 0.5
        img = Image.new("RGB", (W, H))
        img.paste(self.city, (round(-turn), 0))
        return np.asarray(img, dtype="float32").copy()

    def ground(self, out, t):
        rows = slice(int(HORIZON) + 1, H)
        depth = self.depth[rows]
        distance = 1 / depth
        along = distance * 1.0 + self.travelled(t)
        step = distance**2 / H  # how much of the road one row covers
        side = (self.x - self.middle(depth, t)) / (ROAD * depth)
        edge = 1.6 / (ROAD * depth)

        def band(at, half):
            """1 where `side` is within `half` of `at`, soft at the edges."""
            return np.clip((half - np.abs(side - at)) / edge + 0.5, 0, 1)

        def blocks(length, share):
            """1 on a part of every `length`, grey where too far away to tell apart."""
            k = (along % length) / length
            sharp = np.clip((share / 2 - np.abs(k - share / 2)) * length / step + 0.5, 0, 1)
            far = np.clip(step / length * 2.4, 0, 1)
            return sharp * (1 - far) + share * far

        fog = np.exp(-distance * 0.028)
        grass = np.array((9, 16, 24.0)) + blocks(2.4, 0.5)[..., None] * np.array((4, 7, 9.0))
        colour = np.broadcast_to(grass, (*side.shape, 3)).copy()

        def lay(strength, paint):
            colour[...] += (np.array(paint, float) - colour) * strength[..., None]

        grain = np.sin(side * 91 + np.sin(along * 7) * 2) * 1.6
        lay(band(0, 1.0), (30, 33, 46))
        colour += (band(0, 1.0) * grain)[..., None]
        kerb = blocks(0.9, 0.5) * np.ones_like(side)
        for s in (-1.05, 1.05):
            lay(band(s, 0.065) * (1 - kerb), (206, 208, 216))
            lay(band(s, 0.065) * kerb, (196, 30, 34))
        for s in (-0.9, 0.9):
            lay(band(s, 0.014) * 0.85, (226, 228, 236))
        for s in (-0.31, 0.31):
            lay(band(s, 0.013) * blocks(2.2, 0.45), (226, 228, 236))
        finish = self.finish_distance(t)
        if finish > 0:
            rows_of_squares = (along - self.travelled(t) - finish + 0.35) / 0.35
            on = band(0, 1.0) * ((rows_of_squares > -1) & (rows_of_squares < 1))
            squares = (np.floor(side * 8) + np.floor(rows_of_squares * 2)) % 2
            lay(on, (16, 16, 20))
            lay(on * squares, (240, 240, 244))
        # The wet road mirrors the light over the city.
        shine = np.exp(-(((self.x - W * 0.53 - self.bend(t) * 140) / (W * 0.16)) ** 2))
        wet = band(0, 1.0) * shine * np.exp(-depth * 4.2)
        colour += wet[..., None] * np.array((122, 70, 44.0))
        haze = np.array((56, 56, 84.0))
        out[rows] = haze + (colour - haze) * fog[..., None]

    def finish_distance(self, t):
        return 2.4 + self.travelled(WON) - self.travelled(t)

    def add(self, out, light, x, y, size, strength):
        """Adds a round light `size` pixels wide with its middle at x, y."""
        size = int(min(size, 2400))
        if size < 4 or strength <= 0:
            return
        picture = Image.fromarray(light.clip(0, 255).astype("uint8"), "RGB")
        small = np.asarray(picture.resize((size, size), Image.BILINEAR), dtype="float32")
        left, top = round(x - size / 2), round(y - size / 2)
        x0, y0, x1, y1 = max(0, left), max(0, top), min(W, left + size), min(H, top + size)
        if x1 > x0 and y1 > y0:
            out[y0:y1, x0:x1] += small[y0 - top:y1 - top, x0 - left:x1 - left] * strength

    def lamps(self, out, t):
        """Street lamps at both sides, the far ones first."""
        gap = 5.0
        first = gap - self.travelled(t) % gap
        img = Image.fromarray(out.clip(0, 255).astype("uint8"), "RGB")
        d = ImageDraw.Draw(img)
        lights = []
        for i in range(13, -1, -1):
            distance = first + i * gap
            if distance < 1.15:
                continue
            fade = math.exp(-distance * 0.028)
            for s in (-1, 1):
                x, y, size = self.place(s * 1.34, distance, t)
                top, arm = y - size * 1.5, x - s * size * 0.34
                wide = max(1, round(size * 0.022))
                colour = mix((52, 54, 84), (22, 25, 38), fade)
                d.line((x, y, x, top), fill=colour, width=wide)
                d.line((x, top, arm, top - size * 0.05), fill=colour, width=wide)
                d.rounded_rectangle((arm - size * 0.07, top - size * 0.07, arm + size * 0.07,
                                     top - size * 0.035), 2, fill=mix(colour, (255, 224, 170), fade))
                lights.append((arm, top - size * 0.04, size, fade, distance))
        out[:] = np.asarray(img, dtype="float32")
        for x, y, size, fade, distance in lights:
            self.add(out, self.lamp, x, y, size * 1.15, 0.75 * fade)
            # And its light on the road.
            self.add(out, self.lamp, x, HORIZON + H / distance, size * 1.3, 0.13 * fade)

    def gate(self, out, t):
        """The finish: a bar across the road with a chequered pattern."""
        distance = self.finish_distance(t)
        if not 0.95 < distance < 70:
            return
        fade = math.exp(-distance * 0.02)
        left, y, size = self.place(-1.25, distance, t)
        right = left + 2.5 * size
        high, tall = y - 1.32 * size, 0.34 * size
        img = Image.fromarray(out.clip(0, 255).astype("uint8"), "RGB")
        d = ImageDraw.Draw(img)
        dark = mix((56, 56, 84), (18, 20, 30), fade)
        white = mix((56, 56, 84), (244, 244, 248), fade)
        for x in (left, right):
            d.rectangle((x - size * 0.035, high, x + size * 0.035, y), fill=dark)
        d.rectangle((left - size * 0.035, high, right + size * 0.035, high + tall), fill=dark)
        n, cell = 50, (right - left) / 50
        if cell >= 1:
            for i in range(n):
                for row in range(2):
                    for edge_y in (high, high + tall - 2 * cell):
                        if (i + row) % 2:
                            x, top = left + i * cell, edge_y + row * cell
                            d.rectangle((x, top, x + cell, top + cell), fill=white)
        letters = round(tall * 0.44)
        if letters > 5:
            at = ((left + right) / 2, high + tall / 2)
            d.text(at, "FINISH", font=font(BLACK, min(letters, 300)), fill=white, anchor="mm")
        out[:] = np.asarray(img, dtype="float32")

    def vehicle(self, out, picture, x, y, size, t, burning=0.0, lean=0.0):
        """A car whose wheels stand at y, one road half being `size` pixels."""
        wide = round(size * 0.56)
        if wide < 6 or x + wide < 0 or x - wide > W or y - wide > H:
            return
        tall = round(wide * 0.56)
        y += math.sin(t * 31 + x * 0.001) * size * 0.0022
        shadow = Image.new("L", (W, H))
        ImageDraw.Draw(shadow).ellipse((x - wide * 0.56, y - tall * 0.13, x + wide * 0.56,
                                        y + tall * 0.1), fill=215)
        shadow = shadow.filter(ImageFilter.GaussianBlur(max(1, wide * 0.03)))
        out *= 1 - np.asarray(shadow, dtype="float32")[..., None] / 255
        # The red light it throws on the wet road.
        self.add(out, self.red, x, y + tall * 0.1, wide * 1.5, 0.3)
        small = picture.resize((wide, tall), Image.LANCZOS)
        if lean:
            small = small.rotate(lean, Image.BICUBIC, expand=True)
        img = Image.fromarray(out.clip(0, 255).astype("uint8"), "RGB")
        img.paste(small, (round(x - small.width / 2), round(y - small.height)), small)
        out[:] = np.asarray(img, dtype="float32")
        for s in (-1, 1):
            self.add(out, self.red, x + s * wide * 0.295, y - tall * 0.47, wide * 0.34, 0.55)
            if burning > 0:
                flicker = 0.85 + 0.15 * math.sin(t * 70 + s)
                self.add(out, self.flame, x + s * wide * 0.238, y - tall * 0.155,
                         wide * 0.26 * burning * flicker, 1.5 * burning)

    def streaks(self, out, t):
        """Drops of rain that fly past."""
        layer = Image.new("L", (W, H))
        d = ImageDraw.Draw(layer)
        fast = 0.5 + 0.5 * ease((t - BOOST) / 0.6)
        for side, high, start in self.drops:
            distance = 9 - (start + self.travelled(t) * 0.9) % 9 + 0.5
            x0, y0, s0 = self.place(side, distance, t)
            x1, y1, s1 = self.place(side, distance + 0.5 * fast, t)
            light = round(90 * fast * min(1, 2.5 / distance))
            d.line((x0, y0 - high * s0, x1, y1 - high * s1), fill=light, width=1 + (distance < 2))
        out += np.asarray(layer, dtype="float32")[..., None] * np.array((0.62, 0.74, 1.0), "float32")

    def rush(self, img, t):
        """The edges blur outwards with speed."""
        k = 0.35 + 0.65 * ease((t - BOOST) / 0.5)
        soft = img
        for i, part in ((1, 0.5), (2, 0.34), (3, 0.25)):
            m = 1 + 0.012 * i * k
            big = img.resize((round(W * m), round(H * m)), Image.BILINEAR)
            left, top = (big.width - W) // 2, round((big.height - H) * HORIZON / H)
            soft = Image.blend(soft, big.crop((left, top, left + W, top + H)), part)
        if not hasattr(self, "edges"):
            y, x = np.mgrid[0:H, 0:W]
            far = np.hypot((x - W / 2) / (W / 2), (y - HORIZON) / (H * 0.62))
            less = np.where(y < HORIZON, 0.3, 1.0)  # the sky stands still
            strength = (np.clip(far - 0.42, 0, 1) * 1.5).clip(0, 1) * less
            self.edges = Image.fromarray(strength * 255).convert("L")
        return Image.composite(soft, img, self.edges)

    def frame(self, t, with_numbers=True):
        out = self.sky(t)
        self.ground(out, t)
        self.gate(out, t) if self.finish_distance(t) > self.rival_depth(t) else None
        self.lamps(out, t)
        rival, own = self.rival_depth(t), OWN_DEPTH
        boost = ease((t - BOOST) / 0.2) * (1 - ease((t - WON - 0.5) / 0.5))

        def draw_rival():
            if rival > 1.0:
                self.vehicle(out, self.rival, *self.place(0.40, rival, t), t)

        def draw_own():
            x, y, size = self.place(self.own_lane(t), own, t)
            turn = (self.own_lane(t + 0.05) - self.own_lane(t - 0.05)) * -26
            self.vehicle(out, self.own, x, y, size, t, boost, turn)

        for draw in (draw_rival, draw_own) if rival > own else (draw_own, draw_rival):
            draw()
        if 0.95 < self.finish_distance(t) <= rival:
            self.gate(out, t)
        self.streaks(out, t)
        flash = math.exp(-((t - WON) / 0.12) ** 2) * 60
        out = (out + flash) * self.corner
        img = self.rush(Image.fromarray(out.clip(0, 255).astype("uint8"), "RGB"), t)
        if with_numbers:
            self.numbers(img, t)
        return img

    # The numbers on the screen.

    def numbers(self, img, t):
        layer = Image.new("RGBA", img.size)
        d = ImageDraw.Draw(layer)
        ahead = t >= PASS
        pop = 1 + 0.5 * (1 - ease((t - PASS) / 0.35)) if ahead else 1
        place = "1" if ahead else "2"
        big = font(BLACK, round(150 * pop))
        d.text((76, 190), place, font=big, fill=(255, 214, 92) if ahead else "white", anchor="ls")
        wide = d.textlength(place, font=big)
        d.text((84 + wide, 190), "st" if ahead else "nd", font=font(BOLD, 54), fill="white", anchor="ls")
        d.text((80, 244), "LAP 3 / 3", font=font(BOLD, 34), fill=(226, 230, 240), anchor="ls")
        self.dial(d, t)
        if t > WON:
            k = ease((t - WON) / 0.3)
            size = round(210 - 60 * k)
            for text, f, y, colour in (("YOU WIN", font(BLACK, size), 330, (255, 214, 92)),
                                       ("by 0.04 seconds", font(BOLD, 50), 438, (255, 255, 255))):
                d.text((W / 2, y), text, font=f, fill=colour + (round(255 * k),), anchor="mm")
        shadow = layer.getchannel("A").filter(ImageFilter.GaussianBlur(9))
        img.paste((0, 0, 0), mask=shadow.point(lambda v: round(v * 0.7)))
        img.paste(layer, (0, 0), layer)

    def dial(self, d, t):
        x, y, r = W - 210, H - 190, 132
        speed = self.speed(t)
        d.arc((x - r, y - r, x + r, y + r), 140, 400, fill=(255, 255, 255, 70), width=14)
        d.arc((x - r, y - r, x + r, y + r), 140, 140 + 260 * speed / 340, fill=(255, 84, 70, 255), width=14)
        d.text((x, y + 6), f"{speed:.0f}", font=font(BLACK, 84), fill="white", anchor="mm")
        d.text((x, y + 66), "km/h", font=font(BOLD, 30), fill=(214, 220, 232), anchor="mm")


if __name__ == "__main__":
    Race().frame(float(sys.argv[1])).save(sys.argv[2])
