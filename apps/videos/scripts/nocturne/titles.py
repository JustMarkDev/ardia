import io
import json
from pathlib import Path

faces = json.loads(Path("src/design/system.json").read_text())["faces"]

from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont
from PIL import Image, ImageDraw, ImageFont


def font(name, size, **axes):
    face = TTFont("public/" + faces[name]["file"])
    instantiateVariableFont(face, axes, inplace=True)
    face.flavor = None
    buffer = io.BytesIO()
    face.save(buffer)
    buffer.seek(0)
    return ImageFont.truetype(buffer, size)


captions = [
    (236, ["Ardia", "Nightly"]),
    (146, ["One site.", "Two accounts."]),
    (164, ["Tab previews", "match your", "theme."]),
    (152, ["Hover for the", "bookmark", "button."]),
]
atlas = Image.new("L", (1440, 6400))
draw = ImageDraw.Draw(atlas)
for row, (size, lines) in enumerate(captions):
    face = font("sans", size, wght=520, opsz=32)
    for index, line in enumerate(lines):
        if draw.textlength(line, face) > 1000:
            raise ValueError(f"Caption extends into the browser: {line}")
        y = row * 640 + 320 + (index - (len(lines) - 1) * .5) * size * .99
        draw.text((16, y), line, font=face, fill=255, anchor="lm")
draw.text((23, 595), "0.2.51-nightly.6", font=font("mono", 51, wght=450), anchor="lm", fill=255)
label = font("sans", 190, wght=640, opsz=32)
detail = font("sans", 103, wght=510, opsz=32)
version = font("mono", 62, wght=500)
for i, (name, description) in enumerate([("Before", "One shared sign-in"), ("After", "Separate sign-ins")]):
    y = (4+i)*640
    draw.text((16, y+226), name, font=label, fill=255, anchor="lm")
    draw.text((18, y+411), description, font=detail, fill=255, anchor="lm")
    y += 1280
    draw.text((720, y+220), name, font=label, fill=255, anchor="mm")
    draw.text((720, y+400), f"nightly.{5+i}", font=version, fill=255, anchor="mm")
draw.text((720, 8*640+320), "Tab previews", font=label, fill=255, anchor="mm")
symbols = ImageFont.truetype("/System/Library/Fonts/Apple Symbols.ttf", 165)
for i, key in enumerate("⌥⌘↑"):
    draw.text((122+i*177, 9*640+320), key, font=symbols, fill=255, anchor="mm")
draw.text((633, 9*640+320), "Previous tab", font=detail, fill=255, anchor="lm")
atlas.convert("RGB").save("public/nocturne/titles.png")
