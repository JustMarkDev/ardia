import base64
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

from PIL import Image

from phone_app_icons import MAC, ROOT, SOURCE

OUT = ROOT / "output/brand/ardia/final"
UI = ROOT / "crates/ardia-ui/assets"
ENGINE = ROOT / "engine/chromium/src"
LZ = Image.Resampling.LANCZOS


def desktop():
    tile = Image.open(SOURCE / "app-icon.png").convert("RGBA")
    catalog = MAC / "AppIcon.appiconset"
    for entry in json.loads((catalog / "Contents.json").read_text())["images"]:
        size = int(entry["size"].split("x")[0]) * int(entry["scale"][0])
        shutil.copyfile(OUT / f"icon-{size}.png", catalog / entry["filename"])
    for target in (UI / "ntp-mark").glob("*.png"):
        profile, part = target.stem.split("-")
        prefix = "ntp-mark" if profile == "green" else f"ntp-mark-{profile}"
        shutil.copyfile(OUT / f"{prefix}-{part}@2x.png", target)
    shutil.copyfile(OUT / "new-tab-mark@2x.png", UI / "new-tab-mark.png")
    tile_512 = tile.resize((512, 512), LZ)
    for dest in (
        UI / "app-icon.png",
        UI / "onboarding/app-icon.png",
        ROOT / "apps/browser/assets/app-icon.png",
        ROOT / "extras/raycast-ardia/assets/icon.png",
    ):
        tile_512.save(dest)
    action = ROOT / "apps/phone/ios/Action/Assets.xcassets/AppIcon.appiconset/OpenInArdia.png"
    mask = Image.open(OUT / "new-tab-mark-512.png").resize((606, 606), LZ)
    image = Image.new("RGBA", (1024, 1024))
    image.paste(mask, (209, 209))
    image.save(action)


def web():
    tile = Image.open(SOURCE / "app-icon.png").convert("RGBA")
    tile.resize((256, 256), LZ).save(ROOT / "apps/site/src/assets/app-icon.png")
    shutil.copyfile(SOURCE / "app-icon.svg", ROOT / "apps/site/src/assets/app-icon.svg")
    tile.resize((64, 64), LZ).save(ROOT / "apps/site/public/favicon.png")
    tile.save(ROOT / "apps/site/public/favicon.ico", sizes=[(16, 16), (32, 32), (48, 48)])
    tile.resize((128, 128), LZ).save(ROOT / "apps/dashboard/public/app-icon.png")
    tile.resize((64, 64), LZ).save(ROOT / "apps/dashboard/public/favicon.png")
    for folder in ("apps/docs", "apps/site/public"):
        shutil.copyfile(OUT / "apple-touch-icon.png", ROOT / folder / ("apple-icon.png" if folder == "apps/docs" else "apple-touch-icon.png"))
    shutil.copyfile(ROOT / "apps/site/public/favicon.ico", ROOT / "apps/docs/public/favicon.ico")
    shutil.copyfile(ROOT / "apps/site/public/favicon.png", ROOT / "apps/docs/icon.png")


def engine():
    tile = Image.open(SOURCE / "app-icon.png").convert("RGBA")
    theme = ENGINE / "chrome/app/theme/chromium"
    logos = list(ENGINE.glob("**/chromium/product_logo*.png"))
    logos.extend(theme.parent / f"default_{density}_percent/common/favicon_ntp.png" for density in (100, 200))
    for path in logos:
        with Image.open(path) as old:
            size = old.width
        side = round(size * .92)
        output = Image.new("RGBA", (size, size))
        margin = (size - side) // 2
        output.paste(tile.resize((side, side), LZ), (margin, margin))
        output.save(path)
    payload = base64.b64encode((theme / "product_logo_256.png").read_bytes()).decode()
    for name in ("product_logo", "product_logo_animation"):
        (theme / f"{name}.svg").write_text(f'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="256" height="256" viewBox="0 0 256 256"><image width="256" height="256" xlink:href="data:image/png;base64,{payload}"/></svg>\n')
    sizes = [(n, n) for n in (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)]
    tile.save(ROOT / "scripts/windows/engine/inputs/Ardia.ico", sizes=sizes)
    with tempfile.TemporaryDirectory() as directory:
        temp = Path(directory)
        catalog = temp / "Ardia.xcassets"
        shutil.copytree(MAC / "AppIcon.appiconset", catalog / "AppIcon.appiconset")
        subprocess.run(["xcrun", "actool", "--compile", temp, "--app-icon", "AppIcon", "--platform", "macosx",
                        "--minimum-deployment-target", "12.0", "--output-partial-info-plist", temp / "icon.plist",
                        catalog], check=True, stdout=subprocess.DEVNULL)
        shutil.copyfile(temp / "AppIcon.icns", theme / "mac/app.icns")
        shutil.copyfile(temp / "Assets.car", theme / "mac/Assets.car")


if __name__ == "__main__":
    desktop()
    web()
    engine()
