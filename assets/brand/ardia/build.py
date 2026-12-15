from pathlib import Path

from PIL import Image

from phone_app_icons import MAC, PARTS, SOURCE, SUN, capture_mac_icon, gradient, layer, silhouette

OUT = Path("output/brand/ardia/final")
OUT.mkdir(parents=True, exist_ok=True)
LZ = Image.Resampling.LANCZOS

PROFILES = {
    "plum": ("F7DAEB D09ABA", "905579 4B2B48"),
    "blue": ("D9EDFF 8BBEE8", "326CA0 163651"),
    "purple": ("E9E6FF B0AFE9", "6863AB 373260"),
    "pink": ("FFE6EC EDAAC0", "B35C82 693148"),
    "red": ("FFE2D9 EEA494", "B45457 612D39"),
    "orange": ("FFE8D6 F1AF82", "B86141 69372A"),
    "yellow": ("FFF0CE F6CF83", "A77932 5D4324"),
    "neutral": ("E7ECF4 ACB7C5", "535E6B 242C35"),
}


def fit(image, size, fraction, bottom=False):
    side = round(size * fraction)
    result = Image.new("RGBA", (size, size))
    result.paste(image.resize((side, side), LZ), ((size - side) // 2, size - side if bottom else (size - side) // 2))
    return result


native_mac, _ = capture_mac_icon(MAC / "AppIcon.icon")
tile = Image.open(SOURCE / "app-icon.png").convert("RGBA")
square = gradient("C5D9EA 9BB9D2")
square.paste(tile, mask=tile)
square.save(OUT / "tile-square-1024.png")
square.resize((180, 180), LZ).save(OUT / "apple-touch-icon.png")
for px in (16, 32, 64, 128, 180, 256, 512, 1024):
    native_mac.resize((px, px), LZ).save(OUT / f"icon-{px}.png")

base = [Image.open(MAC / f"AppIcon.icon/Assets/{part}-light.png").convert("RGBA") for part in PARTS]
mark = Image.open(SOURCE / "mark.png").convert("RGBA")
bounds = mark.getbbox()
mark.crop(bounds).save(OUT / "mark-trim.png")
glyph = silhouette(base)
glyph = glyph.crop(glyph.getbbox())
fit(glyph, 512, 1).save(OUT / "new-tab-mark-512.png")

for scale in (1, 2, 3):
    suffix = "" if scale == 1 else f"@{scale}x"
    fit(glyph, 16 * scale, 1).save(OUT / f"new-tab-mark{suffix}.png")
    for name in ["green", *PROFILES]:
        parts = base
        if name != "green":
            colors = (*PROFILES[name], "FFF1CF FFD581" if name in ("orange", "yellow") else SUN)
            parts = [layer(part, color) for part, color in zip(PARTS, colors)]
        prefix = "ntp-mark" if name == "green" else f"ntp-mark-{name}"
        full = Image.new("RGBA", (100 * scale, 100 * scale))
        for part, image in zip(PARTS, parts):
            small = fit(image.crop(bounds), 100 * scale, .94, bottom=True)
            small.save(OUT / f"{prefix}-{part}{suffix}.png")
            full.alpha_composite(small)
        full.save(OUT / f"{prefix}{suffix}.png")
