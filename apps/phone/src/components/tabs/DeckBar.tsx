import { destinationWords } from "../../lib/sharedWords";
import { useEffect, useRef, type ComponentProps } from "react";
import { haptics } from "../../state/app/haptics";
import { StyleSheet, View, type ViewInstance } from "react-native";
import { noteDeckBarTop, watchDeckBar } from "../../state/toasts/store";
import type { FrostVariant } from "@ardia/phone-native";
import { backdropColors, browseLayout, capsule, LookGlass, PlateSymbol, PressInPlace, SurfaceInkProvider, tabsLayout, useBackdropDark, useDrawsGlass, useTheme, type SymbolName } from "../ui";
import { backdropIsDark, compositeOver } from "../../lib/readableInk";
import { NoticeDot, dotBesideGlyph, withUpdateWords } from "../settings/UpdateDot";
import { useUpdateDot } from "../../state/appUpdate/store";

export type DeckBarFrost = { source: string; variant: FrostVariant; incognito?: boolean };

type Props = {
  leading: { icon: SymbolName; label: string; onPress: () => void } | null;
  plusLabel: string;
  frost: DeckBarFrost;
  onPlus: () => void;
  onPlusMenu: () => void;
  onSettings: () => void;
  covered?: boolean;
};

type PlateProps = ComponentProps<typeof LookGlass>;

function PlainPlate({ cornerRadius, fill, incognito = false, style, children }: PlateProps) {
  const theme = useTheme();
  const dark = backdropIsDark([compositeOver(fill, backdropColors(theme, "deck", incognito)[0]!)]);
  return (
    <View testID="deckBarPlain" style={[style, { backgroundColor: fill, borderRadius: cornerRadius }]}>
      <SurfaceInkProvider dark={dark}>{children}</SurfaceInkProvider>
    </View>
  );
}

export function DeckBar({ leading, plusLabel, frost, onPlus, onPlusMenu, onSettings, covered = false }: Props) {
  const Plate = covered ? PlainPlate : LookGlass;
  const theme = useTheme();
  const deckDark = useBackdropDark("deck", frost.incognito ?? false);
  const updateDot = useUpdateDot();
  const plus = tabsLayout.barPlus;
  const glass = useDrawsGlass();
  const sideSize = (name: SymbolName) => (glass ? (GLASS_GLYPHS[name] ?? GLASS_GLYPHS.gearshape) : FROST_ICONS.side);
  const edge = glass ? null : [styles.edge, { borderColor: theme.controlEdge }];
  const row = useRef<ViewInstance>(null);
  const measure = () =>
    row.current?.measureInWindow((_x, y, _width, height) => {
      if (height > 0) noteDeckBarTop(y);
    });
  useEffect(() => {
    watchDeckBar(measure);
    return () => watchDeckBar(null);
  }, []);
  return (
    <View ref={row} style={styles.row} onLayout={measure}>
      <View style={styles.side}>
        {leading ? (
          <PressInPlace label={leading.label} onPress={leading.onPress} onPressIn={haptics.barPress} style={styles.hit}>
            <Plate {...frost} dark={deckDark} shape="circle" cornerRadius={circleRadius} fill={theme.deckControl} style={[styles.circle, edge]}>
              <View pointerEvents="none">
                <PlateSymbol name={leading.icon} size={sideSize(leading.icon)} role="secondaryLabel" />
              </View>
            </Plate>
          </PressInPlace>
        ) : null}
      </View>
      <PressInPlace
        label={plusLabel}
        hint="Touch and hold for more options."
        onPress={onPlus}
        onLongPress={onPlusMenu}
        onPressIn={haptics.barPress}
        style={{ width: plus.width, height: plus.height }}
      >
        <Plate {...frost} dark={deckDark} shape="capsule" cornerRadius={capsule(plus.height)} fill={theme.deckControl} style={[styles.plus, edge]}>
          <View pointerEvents="none">
            <PlateSymbol name="plus" size={glass ? GLASS_GLYPHS.plus : FROST_ICONS.plus} />
          </View>
        </Plate>
      </PressInPlace>
      <View style={[styles.side, styles.end]}>
        <PressInPlace label={withUpdateWords(destinationWords.settings, updateDot)} onPress={onSettings} onPressIn={haptics.barPress} style={styles.hit}>
          <Plate {...frost} dark={deckDark} shape="circle" cornerRadius={circleRadius} fill={theme.deckControl} style={[styles.circle, edge]}>
            <View pointerEvents="none">
              <PlateSymbol name="gearshape" size={sideSize("gearshape")} role="secondaryLabel" />
            </View>
          </Plate>
          {updateDot ? <NoticeDot style={dotBesideGlyph(browseLayout.hitTarget)} /> : null}
        </PressInPlace>
      </View>
    </View>
  );
}

const circleRadius = capsule(tabsLayout.barCircle);
const FROST_ICONS = { side: 17, plus: 22 } as const;
const GLASS_GLYPHS: Partial<Record<SymbolName, number>> & { gearshape: number; plus: number } = { laptop: 24.6, gearshape: 18, plus: 24.5 };

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center", height: browseLayout.hitTarget },
  side: { flex: 1, alignItems: "flex-start" },
  end: { alignItems: "flex-end" },
  hit: { width: browseLayout.hitTarget, height: browseLayout.hitTarget, alignItems: "center", justifyContent: "center" },
  circle: {
    width: tabsLayout.barCircle,
    height: tabsLayout.barCircle,
    alignItems: "center",
    justifyContent: "center",
  },
  plus: { flex: 1, alignItems: "center", justifyContent: "center" },
  edge: { borderWidth: StyleSheet.hairlineWidth },
});
