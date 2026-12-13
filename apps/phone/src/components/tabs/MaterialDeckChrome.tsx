import type { SpaceSwipeGesture } from "./SpacePager";
import { actionWords, listWords } from "../../lib/sharedWords";
import { useEffect, useRef } from "react";
import { Platform, Pressable, StyleSheet, Text, useWindowDimensions, View, type ViewInstance } from "react-native";
import Animated, { useAnimatedStyle, useSharedValue, type SharedValue } from "react-native-reanimated";
import { boundedBottomBarSide } from "../../lib/bottomBarSpan";
import { withAlpha } from "../../lib/color";
import type { MaterialScheme } from "@ardia/phone-native/src/materialSchemes.ts";
import { menuOpenedHaptic } from "../../state/browse/tabMenus";
import { useCanReopen } from "../../state/tabs/hooks";
import { noteDeckBarTop, watchDeckBar } from "../../state/toasts/store";
import { Symbol } from "../ui";
import { MATERIAL_STATE } from "../ui/materialRoles";
import { materialBottomBar, materialDuration, materialMove, materialShape, materialSize, materialType } from "../ui/materialTokens";
import { MenuTrigger } from "../ui/MenuTrigger";
import { MaterialBottomBar, MaterialBarIconButton as MaterialIconButton } from "../ui/MaterialBottomBar";

import { useMaterialBarRegistration } from "../browsing/PersistentMaterialBar";
import { useKeyboardHeight } from "../search/useKeyboardHeight";
import { useSearchTabs } from "./DeckBottomBar";
import { deckMoreMenuItems, useDeckSpaces } from "./DeckHeader";
import { MATERIAL_DECK, useDeckScheme } from "./MaterialDeckLayout";
import { dotBesideGlyph, NoticeDot, withUpdateWords } from "../settings/UpdateDot";
import { useUpdateDot } from "../../state/appUpdate/store";

export { MaterialBarIconButton as MaterialIconButton } from "../ui/MaterialBottomBar";

type Menus = { menusShown: boolean; onMenu: (open: boolean) => void };

type AnimatedOpacityStyle = ReturnType<typeof useAnimatedStyle>;

type ChromeProps = Menus & {
  shown: boolean;
  spaceSwipe: SpaceSwipeGesture;
  barBlocked?: boolean;
  inputFenced?: SharedValue<boolean>;
  safeTop: number;
  safeSide: number;
  safeBottom: number;
  deckHeight: number;
  incognito: boolean;
  privateCount: number;
  chromeStyle?: AnimatedOpacityStyle;
  onQuery: (needle: string) => void;
  onCloseIncognito: () => void;
  onCloseAll?: () => void;
};

const ripple = (scheme: MaterialScheme, on: string = scheme.onSurface) => ({ color: withAlpha(on, MATERIAL_STATE.pressed), foreground: true });

export function MaterialDeckChrome({ shown, spaceSwipe, barBlocked, inputFenced, safeTop, safeSide, safeBottom, deckHeight, incognito, privateCount, chromeStyle, onQuery, onCloseIncognito, onCloseAll, menusShown, onMenu }: ChromeProps) {
  return (
    <>
      <MaterialDeckTopBar safeTop={safeTop} safeSide={safeSide} incognito={incognito} chromeStyle={chromeStyle} menusShown={menusShown} onMenu={onMenu} />
      <MaterialDeckBottomRow shown={shown} spaceSwipe={spaceSwipe} barBlocked={barBlocked} inputFenced={inputFenced} safeSide={safeSide} safeBottom={safeBottom} deckHeight={deckHeight} incognito={incognito} privateCount={privateCount} onCloseIncognito={onCloseIncognito} onCloseAll={onCloseAll} chromeStyle={chromeStyle} onQuery={onQuery} menusShown={menusShown} onMenu={onMenu} />
    </>
  );
}

export function MaterialDeckBackdrop({ incognito }: { incognito: boolean }) {
  const scheme = useDeckScheme(incognito);
  return <View testID="materialDeckBackdrop" pointerEvents="none" style={[StyleSheet.absoluteFill, { backgroundColor: scheme.surface }]} />;
}

type TopBarProps = Menus & { safeTop: number; safeSide: number; incognito: boolean; chromeStyle?: AnimatedOpacityStyle };

export function MaterialDeckTopBar({ safeTop, safeSide, incognito, chromeStyle, menusShown, onMenu }: TopBarProps) {
  const scheme = useDeckScheme(incognito);
  const updateDot = useUpdateDot();
  const { syncEnabled, spaces, current, spaceItems } = useDeckSpaces();
  const side = safeSide + MATERIAL_DECK.barSide;
  const below = safeTop + materialSize.topAppBar;
  const menu = { trigger: "tap" as const, fixedOrder: true, haptic: menuOpenedHaptic, disabled: !menusShown, privately: incognito, onOpen: () => onMenu(true), onClose: () => onMenu(false) };
  const moreItems = deckMoreMenuItems({ syncEnabled, material: true, updateDot });
  const title = current?.name ?? "Tabs";
  return (
    <Animated.View testID="materialDeckTopBar" pointerEvents="box-none" style={[styles.topBar, { paddingTop: safeTop, height: safeTop + materialSize.topAppBar, paddingHorizontal: side }, chromeStyle]}>
      <View style={styles.titleSlot}>
        {current && spaces.length > 1 ? (
          <MenuTrigger items={spaceItems} {...menu} place={{ top: below, left: side + MATERIAL_DECK.titleInset }}>
            {({ onPress }) => (
              <Pressable
                testID="materialDeckSpace"
                accessibilityRole="button"
                accessibilityLabel={`Space, ${current.name}`}
                accessibilityHint="Shows your Mac’s spaces."
                android_ripple={ripple(scheme)}
                onPress={onPress}
                style={styles.spaceButton}
              >
                <Text numberOfLines={1} style={[materialType.titleMedium, styles.shrink, { color: scheme.onSurface }]}>
                  {current.name}
                </Text>
                <Symbol name="chevronDown" size={materialSize.icon} color={scheme.onSurfaceVariant} />
              </Pressable>
            )}
          </MenuTrigger>
        ) : (
          <Text testID="materialDeckTitle" accessibilityRole="header" numberOfLines={1} style={[materialType.titleMedium, styles.title, { color: scheme.onSurface }]}>
            {title}
          </Text>
        )}
      </View>
      <MenuTrigger items={moreItems} {...menu} place={{ top: below, right: side }}>
        {({ onPress }) => (
          <View>
            <MaterialIconButton testID="materialDeckMore" icon="ellipsis" label={withUpdateWords(actionWords.more, updateDot)} scheme={scheme} turned onPress={onPress ?? noop} />
            {updateDot ? <NoticeDot style={dotBesideGlyph(materialSize.touchTarget)} /> : null}
          </View>
        )}
      </MenuTrigger>
    </Animated.View>
  );
}

type BottomProps = Menus & { spaceSwipe: SpaceSwipeGesture; barBlocked?: boolean; inputFenced?: SharedValue<boolean>; shown: boolean; safeSide: number; safeBottom: number; deckHeight: number; incognito: boolean; privateCount?: number; onCloseIncognito?: () => void; onCloseAll?: () => void; chromeStyle?: AnimatedOpacityStyle; onQuery: (needle: string) => void };

export const materialKeyboardLift = (keyboard: number, safeBottom: number, os: string) => Math.max(0, keyboard + MATERIAL_DECK.keyboardGap - (os === "android" ? 0 : safeBottom) - materialBottomBar.inset);

export function MaterialDeckBottomRow({ shown, spaceSwipe, barBlocked = false, inputFenced, safeSide, safeBottom, incognito, privateCount = 0, onCloseIncognito, onCloseAll, chromeStyle, onQuery, menusShown, onMenu }: BottomProps) {
  const scheme = useDeckScheme(incognito);
  const canReopen = useCanReopen();
  const search = useSearchTabs(shown, incognito, onQuery);
  const { focused } = search;
  const keyboard = useKeyboardHeight(shown);
  const lift = focused && keyboard > 0 ? materialKeyboardLift(keyboard, safeBottom, Platform.OS) : 0;
  const rise = useSharedValue(0);
  useEffect(() => {
    rise.value = materialMove(-lift, "emphasized", materialDuration.short4);
  }, [lift]);
  const riseStyle = useAnimatedStyle(() => ({ transform: [{ translateY: rise.value }] }));
  const row = useRef<ViewInstance>(null);
  const measure = () =>
    row.current?.measureInWindow((_x, y, _width, height) => {
      if (height > 0) noteDeckBarTop(y);
    });
  const hosted = useMaterialBarRegistration("deck", {
    bar: { isTabOverview: true, scheme, search, incognito, privateCount, onCloseIncognito, onCloseAll, canReopen, menusShown, onMenu, container: { ref: row, onLayout: measure, style: riseStyle } },
    gesture: spaceSwipe,
    hidden: !shown,
    blocked: !menusShown || barBlocked,
    fenced: inputFenced,
    measure,
  });
  useEffect(() => {
    if (hosted) return;
    watchDeckBar(measure);
    return () => watchDeckBar(null);
  }, [hosted]);
  const { width } = useWindowDimensions();
  if (hosted) return null;
  const side = boundedBottomBarSide(width, { left: safeSide, right: safeSide }, materialBottomBar.edge);
  return (
    <MaterialBottomBar
      isTabOverview
      gesture={spaceSwipe}
      scheme={scheme}
      search={search}
      incognito={incognito}
      privateCount={privateCount}
      onCloseIncognito={onCloseIncognito}
      onCloseAll={onCloseAll}
      canReopen={canReopen}
      menusShown={menusShown}
      onMenu={onMenu}
      container={{ ref: row, testID: "materialDeckBottomRow", onLayout: measure, pointerEvents: barBlocked ? "none" : "auto", style: [styles.bottomRow, { bottom: safeBottom + materialBottomBar.inset, left: side, right: side }, riseStyle, chromeStyle] }}
    />
  );
}

export function MaterialDeckEmpty({ centerY, showsArchive, onArchive, searching = false, incognito }: { centerY: number; showsArchive: boolean; onArchive: () => void; searching?: boolean; incognito: boolean }) {
  const scheme = useDeckScheme(incognito);
  return (
    <View testID="materialDeckEmpty" pointerEvents="box-none" style={[styles.empty, { top: centerY - materialSize.listItemTwoLine }]}>
      <Text style={[materialType.titleLarge, styles.centered, { color: scheme.onSurface }]}>{searching ? listWords.noResults : "No Open Tabs"}</Text>
      {searching ? null : <Text style={[materialType.bodyMedium, styles.centered, { color: scheme.onSurfaceVariant }]}>Tabs you open appear here. Inactive tabs move to the Archive.</Text>}
      {showsArchive && !searching ? (
        <Pressable accessibilityRole="button" android_ripple={ripple(scheme, scheme.primary)} onPress={onArchive} style={styles.textButton}>
          <Text style={[materialType.labelLarge, { color: scheme.primary }]}>Open Archive</Text>
        </Pressable>
      ) : null}
    </View>
  );
}

const noop = () => undefined;

const styles = StyleSheet.create({
  topBar: { position: "absolute", top: 0, left: 0, right: 0, flexDirection: "row", alignItems: "center" },
  titleSlot: { flex: 1, flexDirection: "row", alignItems: "center", minWidth: 0 },
  title: { paddingHorizontal: MATERIAL_DECK.titleInset, flexShrink: 1 },
  shrink: { flexShrink: 1 },
  spaceButton: { flexDirection: "row", alignItems: "center", gap: 4, minHeight: materialSize.touchTarget, paddingLeft: MATERIAL_DECK.titleInset, paddingRight: 8, borderRadius: materialShape.full, overflow: "hidden", flexShrink: 1 },
  chip: { flexDirection: "row", alignItems: "center", gap: 8, height: MATERIAL_DECK.chipHeight, paddingHorizontal: 12, borderRadius: materialShape.small, overflow: "hidden", marginHorizontal: 4 },
  count: { fontVariant: ["tabular-nums"] },
  bottomRow: { position: "absolute" },
  empty: { position: "absolute", left: 24, right: 24, alignItems: "center", gap: 8 },
  centered: { textAlign: "center" },
  textButton: { minHeight: materialSize.touchTarget, minWidth: materialSize.touchTarget, paddingHorizontal: 12, justifyContent: "center", alignItems: "center", borderRadius: materialShape.full, overflow: "hidden", marginTop: 8 },
});
