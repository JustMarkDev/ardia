import { StyleSheet, View } from "react-native";
import { mixColors, withAlpha } from "../../lib/color";
import type { AndroidInterfaceStyle } from "../../lib/appearance";
import { capsule, PlateInk, smoothCorners, space, Symbol, useProfileLook, useTheme } from "../ui";
import { IncognitoEyes } from "../ui/IncognitoEyes";
import { useMaterialPreviewTheme } from "../ui/materialTheme";
import { MaterialBottomBarSurface } from "../ui/MaterialBottomBar";
import { materialBottomBar, materialShape, materialSize } from "../ui/materialTokens";
import { appearancePreviewInk } from "./appearancePreviewTokens";
import { ChromeGlass } from "../browsing/ChromeGlass";

const CONTROL = 17;
const GLYPH = 9;
const MATERIAL_PREVIEW_SCALE = 0.30;
const materialPreviewSize = (size: number) => size * MATERIAL_PREVIEW_SCALE;
const MATERIAL_GLYPH = materialPreviewSize(materialSize.icon);

export function InterfaceDeckPreview({ choice }: { choice: AndroidInterfaceStyle }) {
  const theme = useTheme();
  const look = useProfileLook();
  const { scheme, dark: materialDark } = useMaterialPreviewTheme();
  const material = choice === "material";
  const dark = material ? materialDark : theme.dark;
  const page = dark ? appearancePreviewInk.dark : appearancePreviewInk.light;
  const accent = material ? scheme.primary : look.swatch;
  const wash = mixColors(theme.canvas, accent, dark ? 0.24 : 0.20);
  const band = mixColors(theme.canvas, accent, dark ? 0.62 : 0.48);
  const backdrop = `linear-gradient(180deg, ${theme.canvas} 0%, ${wash} 46%, ${band} 100%)`;
  const sceneBase = material ? scheme.surface : theme.canvas;
  const backPage = mixColors(page.page, sceneBase, 0.55);
  const middlePage = mixColors(page.page, sceneBase, 0.28);
  const sceneColors = material ? { backgroundColor: scheme.surface } : { backgroundColor: theme.canvas, experimental_backgroundImage: backdrop };
  const cards = (
    <View style={[styles.scene, sceneColors]}>
      <View style={[styles.card, styles.backCard, { backgroundColor: backPage, borderColor: page.rule }]} />
      <View style={[styles.card, styles.middleCard, { backgroundColor: middlePage, borderColor: page.rule }]} />
      <View style={[styles.card, styles.frontCard, { backgroundColor: page.page, borderColor: page.rule }]}>
        <View style={[styles.line, { backgroundColor: page.rule }]} />
        <View style={[styles.line, styles.accentLine, { backgroundColor: withAlpha(accent, 0.55) }]} />
        <View style={[styles.line, styles.shortLine, { backgroundColor: page.line }]} />
      </View>
    </View>
  );
  return (
    <View testID={`interfaceDeckPreview:${choice}`} accessible={false} importantForAccessibility="no-hide-descendants" pointerEvents="none" style={styles.frame}>
      {material ? (
        <>
          {cards}
          <MaterialBottomBarSurface scheme={scheme} container={{ style: styles.materialBar }}>
            <View style={styles.materialControl}><IncognitoEyes incognito={false} size={MATERIAL_GLYPH} color={scheme.onSurfaceVariant} /></View>
            <View style={[styles.materialField, { backgroundColor: scheme.surfaceContainerHigh }]}>
              <Symbol name="magnifyingglass" size={MATERIAL_GLYPH} color={scheme.onSurfaceVariant} />
            </View>
            <View style={styles.materialControl}><Symbol name="plus" size={MATERIAL_GLYPH} color={scheme.onSurfaceVariant} /></View>
          </MaterialBottomBarSurface>
        </>
      ) : (
        <>
          {cards}
          <View style={styles.bar}>
            <ChromeGlass shape="circle" cornerRadius={capsule(CONTROL)} style={styles.icon} surface="classic" dark={dark} incognito={false} interactive={false} tellsTone={false}>
              <PlateInk>{(plate) => <IncognitoEyes incognito={false} size={GLYPH} color={plate.chrome.foreground} />}</PlateInk>
            </ChromeGlass>
            <ChromeGlass shape="capsule" cornerRadius={capsule(CONTROL)} style={styles.field} surface="classic" dark={dark} incognito={false} interactive={false} tellsTone={false}>
              <PlateInk>{(plate) => <Symbol name="magnifyingglass" size={GLYPH} color={plate.chrome.secondary} />}</PlateInk>
            </ChromeGlass>
            <ChromeGlass shape="circle" cornerRadius={capsule(CONTROL)} style={styles.icon} surface="classic" dark={dark} incognito={false} interactive={false} tellsTone={false}>
              <PlateInk>{(plate) => <Symbol name="plus" size={GLYPH} color={plate.chrome.foreground} />}</PlateInk>
            </ChromeGlass>
          </View>
        </>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  frame: { aspectRatio: 3 / 2, borderRadius: 9, overflow: "hidden", ...smoothCorners },
  scene: { ...StyleSheet.absoluteFill, overflow: "hidden" },
  materialBar: {
    position: "absolute",
    bottom: materialPreviewSize(materialBottomBar.inset) + 2,
    left: materialPreviewSize(materialBottomBar.edge),
    right: materialPreviewSize(materialBottomBar.edge),
    height: materialPreviewSize(materialBottomBar.height),
    paddingHorizontal: materialPreviewSize(materialBottomBar.pad),
    gap: materialPreviewSize(materialBottomBar.gap),
    elevation: 1,
  },
  materialField: { flex: 1, height: materialPreviewSize(materialBottomBar.field), flexDirection: "row", alignItems: "center", borderRadius: materialShape.full, paddingLeft: 4 },
  materialControl: { width: materialPreviewSize(materialBottomBar.field), alignItems: "center", justifyContent: "center" },
  card: { position: "absolute", top: "-14%", width: "70%", height: "81%", borderWidth: StyleSheet.hairlineWidth, borderRadius: 8, justifyContent: "flex-end", padding: space.xs, paddingBottom: 14, gap: 3 },
  backCard: { left: "5%", height: "67%" },
  middleCard: { left: "13%", height: "74%" },
  frontCard: { right: "5%" },
  line: { height: 2, borderRadius: 1 },
  accentLine: { width: "83%" },
  shortLine: { width: "61%" },
  bar: { position: "absolute", bottom: 0, left: 0, right: 0, padding: space.xs, flexDirection: "row", alignItems: "center", gap: 3 },
  icon: { width: CONTROL, height: CONTROL, alignItems: "center", justifyContent: "center" },
  field: { flex: 1, height: CONTROL, alignItems: "flex-start", justifyContent: "center", paddingLeft: space.xs },
});
