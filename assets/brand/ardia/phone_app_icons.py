#!/usr/bin/env python3
"""The phone's App Icon choices, derived from the Mac's. Run from the repo root (numpy, Pillow, SciPy):

  python3 assets/brand/ardia/phone_app_icons.py            write every file
  python3 assets/brand/ardia/phone_app_icons.py --report   only print how closely each icon matches the Mac's render

Reads the Mac's finished 512 px choices (crates/ardia-app/resources/app-icons/<id>.png) and the
iPhone icon's 1024 px painted layers (apps/phone/ios/App/AppIcon.icon/Assets). A painted choice is those layers with
the colour map that turns the default painting into the Mac's render of that choice, on that render's plate gradient.
A minimal choice is the Mac flat render's three shapes, traced at 1024 px, in that render's colours.

Writes, for each id: the iPhone alternate icon and its Settings picture (apps/phone/ios/App/Assets.xcassets), the
Android adaptive icon (packages/phone/android/res-launcher; the minimal ones share one themed-icon layer, and each
takes its painted twin's plate, which the Mac's renders put within 2 of 255 of its own; Default has none to share) and
the Settings picture React Native shows (apps/phone/assets/appIcons)."""
import json
import sys
from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

ROOT = Path(__file__).resolve().parents[3]
MAC_CHOICES = ROOT / "crates/ardia-app/resources/app-icons"
MAC_DEFAULT = ROOT / "apps/browser/assets/app-icon.png"
LAYERS = ROOT / "apps/phone/ios/App/AppIcon.icon/Assets"
IOS_SETS = ROOT / "apps/phone/ios/App/Assets.xcassets"
ANDROID_RES = ROOT / "packages/phone/android/res-launcher"
PICTURES = ROOT / "apps/phone/assets/appIcons"

COLOURS = ["default", "midnight", "daylight", "plum", "ocean", "mono", "noir"]
PAINTED = COLOURS
MINIMAL = [f"{colour}-flat" for colour in COLOURS]
PARTS = ["back", "front", "sun"]

CANVAS = 1024
TILE = 412
TILE_AT = 50
PICTURE = 240
ADAPTIVE = 432
ADAPTIVE_ART = 260
ADAPTIVE_ART_AT = 86
ADAPTIVE_VISIBLE = (18, 90)
TRACE = 4
PAINTED_MONOCHROME = "ic_launcher_monochrome"
MINIMAL_MONOCHROME = "ic_launcher_minimal_monochrome"
SHARES_NO_PLATE = "default-flat"
COMPARE_EDGE = 12
COMPARE_CORNER = 110


def rgba(path):
    return np.asarray(Image.open(path).convert("RGBA")).astype(np.float64) / 255


def resized(plane, size):
    return np.asarray(Image.fromarray(plane.astype(np.float32), "F").resize((size, size), Image.LANCZOS)).astype(np.float64)


def scaled(image, size):
    premultiplied = image.copy()
    premultiplied[..., :3] *= premultiplied[..., 3:]
    planes = np.stack([resized(premultiplied[..., channel], size) for channel in range(4)], -1)
    alpha = np.clip(planes[..., 3:], 0, 1)
    colour = np.clip(planes[..., :3] / np.clip(alpha, 1e-6, 1), 0, 1)
    return np.concatenate([colour, alpha], -1)


def mac_tile(name):
    path = MAC_DEFAULT if name == "default" else MAC_CHOICES / f"{name}.png"
    return rgba(path)[TILE_AT : TILE_AT + TILE, TILE_AT : TILE_AT + TILE, :3]


def terms(colour):
    r, g, b = colour[..., 0], colour[..., 1], colour[..., 2]
    return np.stack([np.ones_like(r), r, g, b, r * r, g * g, b * b, r * g, r * b, g * b], -1)


def gradient_fit(tile, where):
    rows = np.nonzero(where)[0] / (TILE - 1)
    design = np.stack([np.ones_like(rows), rows], 1)
    fit = np.linalg.lstsq(design, tile[where], rcond=None)[0]
    return np.clip(fit[0], 0, 1), np.clip(fit[0] + fit[1], 0, 1)


def plate(size, top, bottom):
    ramp = np.linspace(0, 1, size)[:, None, None]
    return np.broadcast_to(top * (1 - ramp) + bottom * ramp, (size, size, 3)).copy()


def over(base, layer):
    return base * (1 - layer[..., 3:]) + layer[..., :3] * layer[..., 3:]


def stacked(layers):
    size = layers[0].shape[0]
    colour = np.zeros((size, size, 3))
    alpha = np.zeros((size, size, 1))
    for layer in layers:
        colour = colour * (1 - layer[..., 3:]) + layer[..., :3] * layer[..., 3:]
        alpha = alpha * (1 - layer[..., 3:]) + layer[..., 3:]
    return np.concatenate([np.clip(colour / np.clip(alpha, 1e-6, 1), 0, 1), alpha], -1)


def composed(top, bottom, layers):
    picture = plate(CANVAS, top, bottom)
    for layer in layers:
        picture = over(picture, layer)
    return picture


def away_from_corners(rows, columns):
    def near_edge(at):
        return (at < COMPARE_CORNER) | (at > TILE - 1 - COMPARE_CORNER)

    within = (rows > COMPARE_EDGE) & (rows < TILE - 1 - COMPARE_EDGE) & (columns > COMPARE_EDGE) & (columns < TILE - 1 - COMPARE_EDGE)
    return within & ~(near_edge(rows) & near_edge(columns))


def match(name, top, bottom, layers):
    inside = away_from_corners(*np.mgrid[0:TILE, 0:TILE])
    small = scaled(np.concatenate([composed(top, bottom, layers), np.ones((CANVAS, CANVAS, 1))], -1), TILE)[..., :3]
    return float(np.sqrt(((small[inside] - mac_tile(name)[inside]) ** 2).mean()))


class Painting:
    def __init__(self):
        self.full = {part: rgba(LAYERS / f"{part}-light.png") for part in PARTS}
        self.small = {part: scaled(layer, TILE) for part, layer in self.full.items()}
        back, front, sun = (self.small[part][..., 3] for part in PARTS)
        rows, columns = np.mgrid[0:TILE, 0:TILE]
        self.only = {
            "sun": sun > 0.995,
            "front": (front > 0.995) & (sun < 0.003),
            "back": (back > 0.995) & (front < 0.003) & (sun < 0.003),
        }
        self.bare = (sun < 0.002) & (front < 0.002) & (back < 0.002) & (columns > 100) & (columns < 312) & (rows > 8) & (rows < 404)

    def choice(self, name):
        tile = mac_tile(name)
        top, bottom = gradient_fit(tile, self.bare)
        layers = []
        for part in PARTS:
            layer = self.full[part].copy()
            if name != "default":
                where = self.only[part]
                recolour = np.linalg.lstsq(terms(self.small[part][where][:, :3]), tile[where], rcond=None)[0]
                layer[..., :3] = np.clip(terms(layer[..., :3]) @ recolour, 0, 1)
            layers.append(layer)
        return top, bottom, layers


class Tracing:
    def __init__(self):
        tile = mac_tile("default-flat")
        self.rows, self.columns = np.mgrid[0:TILE, 0:TILE]
        self.bare = self.margins()
        top, bottom = gradient_fit(tile, self.bare)
        distance = np.abs(tile - plate(TILE, top, bottom)).max(-1)
        inner = (self.rows > 14) & (self.rows < 398) & (self.columns > 14) & (self.columns < 398)
        labels, count = ndimage.label((distance > 0.04) & inner)
        sizes = ndimage.sum(np.ones_like(labels), labels, range(1, count + 1))
        kept = [int(label) + 1 for label in np.argsort(sizes)[-3:]]
        centres = {label: ndimage.center_of_mass(labels == label) for label in kept}
        sun = min(kept, key=lambda label: centres[label][0])
        back = min((label for label in kept if label != sun), key=lambda label: centres[label][1])
        front = next(label for label in kept if label not in (sun, back))
        self.region = {"sun": labels == sun, "back": labels == back, "front": labels == front}
        self.core = {part: ndimage.binary_erosion(region, iterations=4) for part, region in self.region.items()}
        self.mask = {}
        for part in PARTS:
            near = ndimage.binary_dilation(self.region[part], iterations=3)
            colour = np.median(tile[self.core[part]], 0)
            base = plate(TILE, top, bottom)
            span = colour - base
            cover = np.clip(((tile - base) * span).sum(-1) / np.clip((span * span).sum(-1), 1e-6, None), 0, 1)
            self.mask[part] = self.traced(np.where(near, cover, 0))

    def margins(self):
        sides = ((self.columns > 10) & (self.columns < 34) | (self.columns > 378) & (self.columns < 402)) & (self.rows > 110) & (self.rows < 302)
        ends = ((self.rows > 8) & (self.rows < 32) | (self.rows > 380) & (self.rows < 404)) & (self.columns > 110) & (self.columns < 302)
        return sides | ends

    def traced(self, cover):
        fine = CANVAS * TRACE
        image = Image.fromarray(cover.astype(np.float32), "F").resize((fine, fine), Image.BICUBIC)
        smooth = ndimage.gaussian_filter(np.asarray(image).astype(np.float64), TRACE * 0.9)
        hard = (smooth > 0.5).astype(np.float64)
        return hard.reshape(CANVAS, TRACE, CANVAS, TRACE).mean((1, 3))

    def choice(self, name):
        tile = mac_tile(name)
        top, bottom = gradient_fit(tile, self.bare)
        layers = []
        for part in PARTS:
            colour = np.median(tile[self.core[part]], 0)
            layer = np.empty((CANVAS, CANVAS, 4))
            layer[..., :3] = colour
            layer[..., 3] = self.mask[part]
            layers.append(layer)
        return top, bottom, layers


def bytes_of(colour):
    return (np.clip(colour, 0, 1) * 255).round().astype(np.uint8)


def hex_of(colour):
    return "#FF%02X%02X%02X" % tuple(int(v) for v in bytes_of(colour))


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, separators=(",", ":")) + "\n")


def square(top, bottom, layers, size):
    image = Image.fromarray(bytes_of(composed(top, bottom, layers)), "RGB")
    return image if size == CANVAS else image.resize((size, size), Image.LANCZOS)


def write_iphone(name, top, bottom, layers):
    icon = IOS_SETS / f"AppIcon-{name}.appiconset"
    write_json(icon / "Contents.json", {"images": [{"filename": "icon.png", "idiom": "universal", "platform": "ios", "size": "1024x1024"}], "info": {"author": "xcode", "version": 1}})
    square(top, bottom, layers, CANVAS).save(icon / "icon.png", optimize=True)
    picture = IOS_SETS / f"AppIconPreview-{name}.imageset"
    write_json(picture / "Contents.json", {"images": [{"filename": f"AppIconPreview-{name}.png", "idiom": "universal"}], "info": {"author": "xcode", "version": 1}})
    square(top, bottom, layers, PICTURE).save(picture / f"AppIconPreview-{name}.png", optimize=True)


def write_picture(name, top, bottom, layers):
    PICTURES.mkdir(parents=True, exist_ok=True)
    square(top, bottom, layers, PICTURE).save(PICTURES / f"{name}.png", optimize=True)


BACKGROUND = """<vector xmlns:android="http://schemas.android.com/apk/res/android" xmlns:aapt="http://schemas.android.com/aapt" android:width="108dp" android:height="108dp" android:viewportWidth="108" android:viewportHeight="108">
    <path android:pathData="M0,0 H108 V108 H0 Z">
        <aapt:attr name="android:fillColor"><gradient android:type="linear" android:startX="0" android:startY="{start}" android:endX="0" android:endY="{end}" android:startColor="{top}" android:endColor="{bottom}" /></aapt:attr>
    </path>
</vector>
"""

ADAPTIVE_ICON = """<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@drawable/ic_launcher_{plate}_background" />
    <foreground android:drawable="@drawable/ic_launcher_{resource}_foreground" />
    <monochrome android:drawable="@drawable/{monochrome}" />
</adaptive-icon>
"""


def adaptive_layer(layers):
    art = scaled(stacked(layers), ADAPTIVE_ART)
    layer = np.zeros((ADAPTIVE, ADAPTIVE, 4))
    layer[ADAPTIVE_ART_AT : ADAPTIVE_ART_AT + ADAPTIVE_ART, ADAPTIVE_ART_AT : ADAPTIVE_ART_AT + ADAPTIVE_ART] = art
    return Image.fromarray(bytes_of(layer), "RGBA")


def write_minimal_monochrome(layers):
    shapes = []
    for layer in layers:
        shape = layer.copy()
        shape[..., :3] = 0
        shapes.append(shape)
    bitmaps = ANDROID_RES / "drawable-xxxhdpi"
    bitmaps.mkdir(parents=True, exist_ok=True)
    adaptive_layer(shapes).save(bitmaps / f"{MINIMAL_MONOCHROME}.webp", lossless=True, quality=100, method=6)


def write_android(name, top, bottom, layers, lossless):
    resource = name.replace("-", "_")
    bitmaps = ANDROID_RES / "drawable-xxxhdpi"
    bitmaps.mkdir(parents=True, exist_ok=True)
    image = adaptive_layer(layers)
    if lossless:
        image.save(bitmaps / f"ic_launcher_{resource}_foreground.webp", lossless=True, quality=100, method=6)
    else:
        image.save(bitmaps / f"ic_launcher_{resource}_foreground.webp", quality=92, alpha_quality=100, method=6)
    start, end = ADAPTIVE_VISIBLE
    plate_of = resource if resource in PAINTED or name == SHARES_NO_PLATE else resource.removesuffix("_flat")
    if plate_of == resource:
        (ANDROID_RES / "drawable" / f"ic_launcher_{resource}_background.xml").write_text(BACKGROUND.format(start=start, end=end, top=hex_of(top), bottom=hex_of(bottom)))
    monochrome = MINIMAL_MONOCHROME if lossless else PAINTED_MONOCHROME
    (ANDROID_RES / "mipmap-anydpi-v26" / f"ic_launcher_{resource}.xml").write_text(ADAPTIVE_ICON.format(resource=resource, plate=plate_of, monochrome=monochrome))


def main():
    if sys.argv[1:] not in ([], ["--report"]):
        print(__doc__)
        sys.exit(0 if sys.argv[1:] == ["--help"] else 2)
    report_only = bool(sys.argv[1:])
    painting = Painting()
    tracing = Tracing()
    for name in PAINTED + MINIMAL:
        source = tracing if name in MINIMAL else painting
        top, bottom, layers = source.choice(name)
        print(f"{name:14s} matches the Mac's render within {match(name, top, bottom, layers) * 255:.1f} of 255 (rms, square picture)")
        if report_only:
            continue
        write_picture(name, top, bottom, layers)
        if name == "default-flat":
            write_minimal_monochrome(layers)
        if name == "default":
            continue
        write_iphone(name, top, bottom, layers)
        write_android(name, top, bottom, layers, lossless=name in MINIMAL)
    print("On Android a minimal icon other than Default then takes its painted twin's plate.")


main()
