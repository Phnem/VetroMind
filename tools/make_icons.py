#!/usr/bin/env python3
"""Draws the app icon for every platform from one description. Run from anywhere; needs Pillow.

The mark is the V of Vetro Collection with a four-pointed star in place of its sun. Coordinates are those of the
108 dp Android adaptive canvas, of which launchers show the middle 72 dp.
"""
import math
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw

ROOT = Path(__file__).resolve().parent.parent / "app-kmp" / "composeApp"
RES = ROOT / "src" / "androidMain" / "res"

TOP, BOTTOM = "#242A38", "#11141D"
V_COLOR, STAR_COLOR = "#D6ECF6", "#4FC3EF"


def v_point(x, y):
    """A point of the original logo, placed on the canvas as Vetro Collection places it."""
    return (52.3125 + 0.118125 * (x - 878), 55.6875 + 0.118125 * (y - 389))


V = [v_point(*p) for p in [(694, 258), (774, 258), (912, 464), (904, 504), (862, 520)]]
V_STROKE = 40 * 0.118125


def star_point(x, y):
    """A point measured on the sketch, placed on the canvas at the sketch's proportions."""
    return (69.2 + (x - 1265) * 0.0501, 46 + (y - 801) * 0.0501)


# The sketch's star as cubic segments: four round tips joined by sides that bow towards the middle.
STAR_START = (1247, 600)
STAR = [
    ((1249, 578), (1281, 578), (1283, 600)),
    ((1300, 720), (1350, 767), (1468, 783)),
    ((1490, 785), (1490, 817), (1468, 819)),
    ((1350, 835), (1300, 885), (1283, 1004)),
    ((1281, 1026), (1249, 1026), (1247, 1004)),
    ((1230, 885), (1180, 835), (1062, 819)),
    ((1040, 817), (1040, 785), (1062, 783)),
    ((1180, 767), (1230, 720), (1247, 600)),
]


def num(value):
    return f"{value:.2f}".rstrip("0").rstrip(".")


def pair(point):
    return f"{num(point[0])},{num(point[1])}"


def v_path():
    return "M" + "L".join(pair(p) for p in V) + "Z"


def star_path():
    curves = "".join("C" + " ".join(pair(star_point(*p)) for p in c) for c in STAR)
    return "M" + pair(star_point(*STAR_START)) + curves + "Z"


def vector(body, size=108, viewport=(0, 0, 108, 108), extra=""):
    x, y, w, h = viewport
    if x or y:
        body = f'    <group android:translateX="{num(-x)}" android:translateY="{num(-y)}">\n{body}    </group>\n'
    return ('<?xml version="1.0" encoding="utf-8"?>\n<!-- Written by tools/make_icons.py. -->\n'
            f'<vector xmlns:android="http://schemas.android.com/apk/res/android"{extra}\n'
            f'    android:width="{size}dp"\n    android:height="{size}dp"\n'
            f'    android:viewportWidth="{num(w)}"\n    android:viewportHeight="{num(h)}">\n{body}</vector>\n')


def mark(v_color, star_color):
    return (f'    <path\n        android:fillColor="{v_color}"\n        android:strokeColor="{v_color}"\n'
            f'        android:strokeWidth="{num(V_STROKE)}"\n        android:strokeLineJoin="round"\n'
            f'        android:pathData="{v_path()}" />\n'
            f'    <path\n        android:fillColor="{star_color}"\n        android:pathData="{star_path()}" />\n')


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="\n")


def android():
    gradient = (
        '    <path android:pathData="M0,0h108v108h-108z">\n'
        '        <aapt:attr name="android:fillColor">\n'
        '            <gradient android:type="linear" android:startX="0" android:startY="18"\n'
        '                android:endX="0" android:endY="90"\n'
        f'                android:startColor="{TOP}" android:endColor="{BOTTOM}" />\n'
        '        </aapt:attr>\n    </path>\n')
    write(RES / "drawable" / "ic_launcher_background.xml",
          vector(gradient, extra='\n    xmlns:aapt="http://schemas.android.com/aapt"'))
    write(RES / "drawable" / "ic_launcher_foreground.xml", vector(mark(V_COLOR, STAR_COLOR)))
    write(RES / "drawable" / "ic_launcher_monochrome.xml", vector(mark("#FF000000", "#FF000000")))
    # Status bar icons are drawn from the alpha alone and get no margin from the system.
    write(RES / "drawable" / "ic_stat_vetro.xml",
          vector(mark("#FFFFFFFF", "#FFFFFFFF"), size=24, viewport=(26, 25.5, 56, 56)))
    adaptive = ('<?xml version="1.0" encoding="utf-8"?>\n'
                '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
                '    <background android:drawable="@drawable/ic_launcher_background" />\n'
                '    <foreground android:drawable="@drawable/ic_launcher_foreground" />\n'
                '    <monochrome android:drawable="@drawable/ic_launcher_monochrome" />\n'
                '</adaptive-icon>\n')
    for name in ("ic_launcher", "ic_launcher_round"):
        write(RES / "mipmap-anydpi-v26" / f"{name}.xml", adaptive)


def bezier(a, b, c, d, steps=48):
    for i in range(1, steps + 1):
        t = i / steps
        u = 1 - t
        yield tuple(u ** 3 * a[k] + 3 * u * u * t * b[k] + 3 * u * t * t * c[k] + t ** 3 * d[k] for k in (0, 1))


def squircle(size, inset):
    half = size / 2 - inset
    points = []
    for i in range(720):
        angle = math.tau * i / 720
        c, s = math.cos(angle), math.sin(angle)
        points.append((size / 2 + half * math.copysign(abs(c) ** (2 / 4.6), c),
                       size / 2 + half * math.copysign(abs(s) ** (2 / 4.6), s)))
    return points


def raster(pixels):
    """The desktop icon: the rounded tile with its rim, corners transparent."""
    scale = 4
    size = pixels * scale
    margin = size * (0.0 if pixels <= 32 else 0.035)
    # Small sizes show a tighter window, so the mark does not turn into specks.
    low, high = (22, 86) if pixels <= 32 else (18, 90)

    def at(p):
        return tuple(margin + (p[k] - low) / (high - low) * (size - 2 * margin) for k in (0, 1))

    gradient = Image.new("RGBA", (1, size))
    top, bottom = (tuple(int(c[i:i + 2], 16) for i in (1, 3, 5)) for c in (TOP, BOTTOM))
    for y in range(size):
        t = y / (size - 1)
        gradient.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)) + (255,))
    tile = gradient.resize((size, size))
    mask = Image.new("L", (size, size), 0)
    ImageDraw.Draw(mask).polygon(squircle(size, margin), fill=255)
    if pixels > 32:
        rim = Image.new("RGBA", (size, size), (0, 0, 0, 0))
        width = max(scale, round(size * 0.005))
        outline = squircle(size, margin + width / 2)
        ImageDraw.Draw(rim).line(outline + outline[:2], fill=(255, 255, 255, 46), width=width, joint="curve")
        tile.alpha_composite(rim)

    draw = ImageDraw.Draw(tile)
    v = [at(p) for p in V]
    stroke = V_STROKE / (high - low) * (size - 2 * margin)
    draw.polygon(v, fill=V_COLOR)
    # A round-joined stroke, built exactly: Pillow's own wide lines come out thinner than the circles at the joints.
    for (ax, ay), (bx, by) in zip(v, v[1:] + v[:1]):
        length = math.hypot(bx - ax, by - ay)
        nx, ny = (ay - by) / length * stroke / 2, (bx - ax) / length * stroke / 2
        draw.polygon([(ax + nx, ay + ny), (bx + nx, by + ny), (bx - nx, by - ny), (ax - nx, ay - ny)], fill=V_COLOR)
    for x, y in v:
        draw.ellipse((x - stroke / 2, y - stroke / 2, x + stroke / 2, y + stroke / 2), fill=V_COLOR)
    star, last = [], STAR_START
    for first, second, end in STAR:
        star.extend(bezier(last, first, second, end))
        last = end
    draw.polygon([at(star_point(*p)) for p in star], fill=STAR_COLOR)

    tile.putalpha(ImageChops.multiply(tile.getchannel("A"), mask))
    return tile.resize((pixels, pixels), Image.LANCZOS)


def desktop():
    icons = ROOT / "icons"
    icons.mkdir(exist_ok=True)
    resources = ROOT / "src" / "desktopMain" / "resources"
    resources.mkdir(parents=True, exist_ok=True)
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    images = [raster(s) for s in sizes]
    images[-1].save(icons / "vetro-mind.ico", sizes=[(s, s) for s in sizes], append_images=images[:-1])
    raster(512).save(icons / "vetro-mind.png")
    raster(1024).save(icons / "vetro-mind.icns", append_images=[raster(s) for s in (16, 32, 64, 128, 256, 512)])
    raster(256).save(resources / "icon.png")


if __name__ == "__main__":
    android()
    desktop()
