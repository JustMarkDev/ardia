#!/usr/bin/env python3
import argparse
import atexit
import json
import plistlib
import re
import shutil
import subprocess
import tempfile
import uuid
from pathlib import Path

from PIL import Image, ImageChops, ImageColor, ImageFilter, ImageOps, ImageStat

ROOT = Path(__file__).resolve().parents[3]
MAC = ROOT / "crates/ardia-app/resources"
PHONE = ROOT / "apps/phone"
IOS = PHONE / "ios/App/Assets.xcassets"
RES = ROOT / "packages/phone/android/res-launcher"
SOURCE = Path(__file__).parent / "source"
ICTOOL = Path("/Applications/Xcode.app/Contents/Applications/Icon Composer.app/Contents/Executables/ictool")
PARTS = ("back", "front", "sun")
SUN = "FCE08B DF9A26"
LZ = Image.Resampling.LANCZOS
PALETTES = {
    "default": ("C5D9EA 9BB9D2", "F8FCFF 92BBE0", "2E6B80 0D2733", SUN),
    "midnight": ("263B54 0B1425", "B2CFEC 628ABA", "5780A8 203C60", "FFDF9A F4AF4D"),
    "daylight": ("F5E4D6 E4C7B2", "FFE1B7 DBAC98", "956478 4B3B55", "FFD681 F28747"),
    "plum": ("EBCDDC A77499", "FFE5F0 C591BB", "804F79 392540", "FFE6AD F6B477"),
    "ocean": ("A8D9EF 4478BA", "D0F4FF 7FB9DB", "235C92 102E58", "FFE8AC F4BD61"),
    "mono": ("DFE3E8 BEC5CD", "D2D6D9 92999E", "4D5358 191C20", "D1D4D7 A6A9AE"),
    "noir": ("333438 0D0F13", "EEEEEF ADAFB3", "83868B 43454A", "FFFFFF D9DCDE"),
}

_TOOLS_CACHE = None
_MARK_PATHS = None


def _mark_paths():
    global _MARK_PATHS
    if _MARK_PATHS is None:
        svg = (ROOT / "apps/site/src/assets/ardia-mark.svg").read_text()
        _MARK_PATHS = {
            part: re.search(rf'<path id="{part}" d="([^"]+)"', svg).group(1)
            for part in PARTS
        }
    return _MARK_PATHS


def _vector_layer_svg(part, colors):
    top, bottom = colors.split()
    if part == "back":
        stops = (
            f'<stop offset="0%" stop-color="#{top}" stop-opacity="0.94"/>'
            f'<stop offset="100%" stop-color="#{bottom}" stop-opacity="0.80"/>'
        )
    else:
        stops = (
            f'<stop offset="0%" stop-color="#{top}"/>'
            f'<stop offset="100%" stop-color="#{bottom}"/>'
        )
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024" fill="none">'
        f'<defs><linearGradient id="g" x1="0.5" y1="0" x2="0.5" y2="1">{stops}</linearGradient></defs>'
        f'<path d="{_mark_paths()[part]}" fill="url(#g)"/>'
        "</svg>\n"
    )


def _capture_tools():
    global _TOOLS_CACHE
    if _TOOLS_CACHE is not None:
        return _TOOLS_CACHE
    work = Path(tempfile.mkdtemp(prefix="ardia-icon-tools-"))
    atexit.register(shutil.rmtree, work, True)
    stub_src = work / "stub.c"
    stub_src.write_text("int main(void){return 0;}\n")
    stub_bin = work / "Stub"
    subprocess.run(["clang", "-O0", "-o", str(stub_bin), str(stub_src)], check=True)
    swift_src = work / "capture.swift"
    swift_src.write_text(
        "import AppKit\n"
        "let appPath = CommandLine.arguments[1]\n"
        "let outPath = CommandLine.arguments[2]\n"
        "let icon = NSWorkspace.shared.icon(forFile: appPath)\n"
        "icon.size = NSSize(width: 1024, height: 1024)\n"
        "let rep = NSBitmapImageRep(\n"
        "    bitmapDataPlanes: nil,\n"
        "    pixelsWide: 2048, pixelsHigh: 2048,\n"
        "    bitsPerSample: 8, samplesPerPixel: 4,\n"
        "    hasAlpha: true, isPlanar: false,\n"
        "    colorSpaceName: .calibratedRGB,\n"
        "    bytesPerRow: 0, bitsPerPixel: 0\n"
        ")!\n"
        "rep.size = NSSize(width: 1024, height: 1024)\n"
        "NSGraphicsContext.saveGraphicsState()\n"
        "let ctx = NSGraphicsContext(bitmapImageRep: rep)!\n"
        "NSGraphicsContext.current = ctx\n"
        "ctx.imageInterpolation = .high\n"
        "NSAppearance(named: .aqua)!.performAsCurrentDrawingAppearance {\n"
        "    icon.draw(in: NSRect(x: 0, y: 0, width: 1024, height: 1024), from: .zero, operation: .sourceOver, fraction: 1.0)\n"
        "}\n"
        "NSGraphicsContext.restoreGraphicsState()\n"
        "let png = rep.representation(using: .png, properties: [:])!\n"
        "try png.write(to: URL(fileURLWithPath: outPath))\n"
    )
    cap_bin = work / "capture"
    subprocess.run(["swiftc", "-O", "-o", str(cap_bin), str(swift_src)], check=True)
    _TOOLS_CACHE = (stub_bin, cap_bin)
    return _TOOLS_CACHE


def capture_mac_icon(icon_dir):
    icon_dir = Path(icon_dir).resolve()
    stub_bin, cap_bin = _capture_tools()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        tag = uuid.uuid4().hex[:10]
        app = root / f"ArdiaCap-{tag}.app"
        macos = app / "Contents/MacOS"
        res = app / "Contents/Resources"
        macos.mkdir(parents=True)
        res.mkdir(parents=True)
        shutil.copy2(stub_bin, macos / "Stub")
        subprocess.run(
            [
                "xcrun", "actool",
                "--compile", str(res),
                "--app-icon", icon_dir.stem,
                "--platform", "macosx",
                "--minimum-deployment-target", "26.0",
                "--output-partial-info-plist", str(root / "partial.plist"),
                str(icon_dir),
            ],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        plist = {
            "CFBundleExecutable": "Stub",
            "CFBundleIdentifier": f"dev.ardia.iconcap.{tag}",
            "CFBundleIconName": icon_dir.stem,
            "CFBundleIconFile": icon_dir.stem,
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": "1.0",
            "CFBundleVersion": "1",
        }
        (app / "Contents/Info.plist").write_bytes(plistlib.dumps(plist))
        subprocess.run(["codesign", "--force", "--sign", "-", str(app)], check=True, stderr=subprocess.DEVNULL)
        ns_path = root / "mac-2048.png"
        subprocess.run([str(cap_bin), str(app), str(ns_path)], check=True)
        ic_mask_path = root / "ic-mac.png"
        subprocess.run(
            [
                ICTOOL, str(icon_dir),
                "--export-image", "--output-file", str(ic_mask_path),
                "--platform", "macOS", "--rendition", "Default",
                "--width", "1024", "--height", "1024", "--scale", "1",
                "--design-generation", "27",
            ],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        raw = Image.open(ns_path).convert("RGBA")
        solid_box = raw.getchannel("A").point(lambda v: 255 if v >= 240 else 0).getbbox()
        tile = raw.crop(solid_box).resize((1024, 1024), LZ)
        tile.putalpha(Image.open(ic_mask_path).convert("RGBA").getchannel("A"))
        return raw.copy(), tile.copy()


def gradient(colors, height=1024):
    top, bottom = colors.split()
    ramp = Image.linear_gradient("L").resize((1, height))
    return ImageOps.colorize(ramp, "#" + top, "#" + bottom).resize((1024, height))


def layer(part, colors, flat=False):
    mask = Image.open(MAC / f"AppIcon.icon/Assets/{part}-light.png").getchannel("A")
    _, y, _, end = mask.getbbox()
    fill = gradient(colors, end - y)
    if flat:
        fill = Image.new("RGB", fill.size, fill.getpixel((0, fill.height // 2)))
    image = Image.new("RGBA", mask.size)
    image.paste(fill, (0, y))
    image.putalpha(mask)
    return image


def glass(name, plate, colors):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        if name == "default":
            icon = MAC / "AppIcon.icon"
        else:
            icon = root / "Ardia.icon"
            shutil.copytree(MAC / "AppIcon.icon", icon)
            config = icon / "icon.json"
            doc = json.loads(config.read_text())
            doc["fill-specializations"][0]["value"]["linear-gradient"] = [
                "srgb:" + ",".join(f"{v / 255:.5f}" for v in ImageColor.getrgb("#" + color)) + ",1.00000"
                for color in plate.split()
            ]
            config.write_text(json.dumps(doc))
            for part, color in zip(PARTS, colors):
                (icon / f"Assets/{part}-light.svg").write_text(_vector_layer_svg(part, color))
        mac_raw, mac_tile = capture_mac_icon(icon)
        ios_path = root / "ios-tile.png"
        subprocess.run(
            [
                ICTOOL, str(icon),
                "--export-image", "--output-file", str(ios_path),
                "--platform", "iOS", "--rendition", "Default",
                "--width", "1024", "--height", "1024", "--scale", "1",
                "--design-generation", "27",
            ],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        ios_tile = Image.open(ios_path).convert("RGBA").copy()
        return mac_raw, mac_tile, ios_tile


def mac_icon(tile, size):
    side = round(size * 412 / 512)
    pos = (size - side) // 2
    face = tile.resize((side, side), LZ)
    shadow = Image.new("L", (size, size))
    shadow.paste(face.getchannel("A"), (pos, pos + round(3 * size / 512)))
    image = Image.new("RGBA", shadow.size)
    image.putalpha(shadow.filter(ImageFilter.GaussianBlur(7 * size / 512)).point(lambda a: a * .30))
    image.alpha_composite(face, (pos, pos))
    return image


def silhouette(parts):
    back, front, sun = [image.getchannel("A") for image in parts]
    seam = front.filter(ImageFilter.MaxFilter(65))
    glyph = Image.new("RGBA", back.size)
    glyph.putalpha(ImageChops.lighter(ImageChops.subtract(back, seam), ImageChops.lighter(front, sun)))
    return glyph


def adaptive_layer(foreground):
    image = Image.new("RGBA", (432, 432))
    image.paste(foreground.resize((260, 260), LZ), (86, 86))
    return image


def android(name, plate, foreground, parts):
    resource = name.replace("-", "_")
    bitmaps = RES / "drawable-xxxhdpi"
    filename = "ic_launcher_foreground" if name == "default" else f"ic_launcher_{resource}_foreground"
    adaptive_layer(foreground).save(bitmaps / f"{filename}.webp", lossless=True, method=6)
    if name == "default":
        return
    if name == "default-flat":
        adaptive_layer(silhouette(parts)).save(bitmaps / "ic_launcher_minimal_monochrome.webp", lossless=True, method=6)
    if name.endswith("-flat") and name != "default-flat":
        return
    top, bottom = plate.split()
    (RES / f"drawable/ic_launcher_{resource}_background.xml").write_text(f'''<vector xmlns:android="http://schemas.android.com/apk/res/android" xmlns:aapt="http://schemas.android.com/aapt" android:width="108dp" android:height="108dp" android:viewportWidth="108" android:viewportHeight="108">
    <path android:pathData="M0,0 H108 V108 H0 Z">
        <aapt:attr name="android:fillColor"><gradient android:type="linear" android:startX="0" android:startY="18" android:endX="0" android:endY="90" android:startColor="#FF{top}" android:endColor="#FF{bottom}" /></aapt:attr>
    </path>
</vector>
''')


def write_choice(name, palette, flat):
    plate, *colors = palette
    parts = [layer(part, color, flat) for part, color in zip(PARTS, colors)]
    foreground = Image.new("RGBA", (1024, 1024))
    for part in parts:
        foreground.alpha_composite(part)
    square = gradient(plate)
    if flat:
        name += "-flat"
        square.paste(foreground, mask=foreground)
        tile = square.convert("RGBA")
        tile.putalpha(Image.open(SOURCE / "app-icon.png").getchannel("A"))
        mac_512 = mac_icon(tile, 512)
    else:
        mac_raw, mac_tile, ios_tile = glass(name, plate, colors)
        if name == "default":
            mac_tile.save(SOURCE / "app-icon.png")
        mac_512 = mac_raw.resize((512, 512), LZ)
        square.paste(ios_tile, mask=ios_tile)
        mask = foreground.getchannel("A")
        foreground = square.convert("RGBA")
        foreground.putalpha(mask)
    android(name, plate, foreground, parts)
    preview = square.resize((240, 240), LZ)
    preview.save(PHONE / f"assets/appIcons/{name}.png")
    if name == "default":
        picture = square.resize((360, 360), LZ)
        picture.save(PHONE / "assets/appIconPreview.png")
        picture.save(IOS / "AppIconPreview.imageset/AppIconPreview.png")
        return
    mac_512.save(MAC / f"app-icons/{name}.png")
    square.save(IOS / f"AppIcon-{name}.appiconset/icon.png")
    preview.save(IOS / f"AppIconPreview-{name}.imageset/AppIconPreview-{name}.png")


def report(name):
    path = MAC / ("AppIcon.appiconset/icon_512x512_1x.png" if name == "default" else f"app-icons/{name}.png")
    tile = Image.open(path).convert("RGB").crop((50, 50, 462, 462)).resize((240, 240), LZ)
    preview = Image.open(PHONE / f"assets/appIcons/{name}.png")
    diff = ImageChops.difference(tile, preview).crop((24, 24, 216, 216))
    print(f"{name:14s} maximum channel RMS {max(ImageStat.Stat(diff).rms):.2f} / 255")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--report", action="store_true")
    args = parser.parse_args()
    for flat in (False, True):
        for name, palette in PALETTES.items():
            if not args.report:
                write_choice(name, palette, flat)
            report(name + "-flat" if flat else name)
