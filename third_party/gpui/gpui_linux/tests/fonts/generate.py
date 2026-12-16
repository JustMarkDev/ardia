from pathlib import Path

from fontTools.feaLib.builder import addOpenTypeFeaturesFromString
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib.tables.TupleVariation import TupleVariation


def rectangle(right):
    pen = TTGlyphPen(None)
    pen.moveTo((50, 0))
    pen.lineTo((50, 700))
    pen.lineTo((right, 700))
    pen.lineTo((right, 0))
    pen.closePath()
    return pen.glyph()


def build(name, family, letters, *, weight=700, axis=None, mono=False, initial=False):
    font = FontBuilder(1000, isTTF=True)
    font.font.recalcTimestamp = False
    font.font["head"].created = font.font["head"].modified = 3800000000
    glyphs = {
        ".notdef": TTGlyphPen(None).glyph(),
        "space": TTGlyphPen(None).glyph(),
        "bar": rectangle(150 if axis else 300),
    }
    cmap = {ord(ch): "space" if ch == " " else "bar" for ch in letters}
    if initial:
        cmap[0xFE91] = "joined"
        glyphs["joined"] = rectangle(300)
    font.setupGlyphOrder(list(glyphs))
    font.setupCharacterMap(cmap)
    font.setupGlyf(glyphs)
    font.setupHorizontalMetrics({g: (400, 50 if g in ("bar", "joined") else 0) for g in glyphs})
    font.setupHorizontalHeader(ascent=800, descent=-200)
    style = "Regular" if axis or weight == 400 else "Bold"
    font.setupNameTable({
        "familyName": family, "styleName": style, "fullName": f"{family} {style}",
        "psName": f"{family.replace(' ', '')}-{style}",
    })
    font.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800, usWinDescent=200,
                  usWeightClass=400 if axis else weight, fsType=0)
    font.setupPost(isFixedPitch=int(mono))
    if axis:
        font.setupFvar([("wght", 400, 400, axis, "Weight")], [])
        deltas = [(0, 0), (0, 0), (150, 0), (150, 0)] + [(0, 0)] * 4
        font.setupGvar({"bar": [TupleVariation({"wght": (0, 1, 1)}, deltas)]})
    if initial:
        addOpenTypeFeaturesFromString(
            font.font, "languagesystem arab dflt; feature init { sub bar by joined; } init;"
        )
    font.save(Path(__file__).with_name(f"{name}.ttf"))


if __name__ == "__main__":
    cjk = "。のメーㄅ中한，Ａａ"
    arabic = "،؛؟بـ"
    build("Primary", "Ardia Test Primary", " Im", axis=700)
    build("Fallback", "Ardia Test Fallback", " lmłαก฿" + arabic + cjk, axis=900)
    build("Static", "Ardia Test Static", " Imǀα")
    build("Han", "Noto Sans CJK SC", " Imǀ" + cjk)
    build("Kana", "Noto Sans CJK JP", "。の", weight=400)
    build("Thai", "Noto Sans Thai", " ก฿")
    build("Arabic", "Noto Sans Arabic", " " + arabic + "ے")
    build("Mono", "Ardia Test Mono", " Imںεἐ\u0301", axis=700, mono=True)
    build("MonoSymbols", "DejaVu Sans Mono", " Հبث→ε\u0313έ", mono=True)
    build("Common", "DejaVu Sans", " I\u034fԱՀبـں\u200c\u200d→\ufe0e\ufe0f", weight=400, initial=True)
