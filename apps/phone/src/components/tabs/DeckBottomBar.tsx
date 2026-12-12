import { GestureDetector } from "react-native-gesture-handler";
import type { SpaceSwipeGesture } from "./SpacePager";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ComponentProps, type MutableRefObject, type ReactNode, type RefObject } from "react";
import { IncognitoEyes } from "../ui/IncognitoEyes";
import { actionWords, destinationWords, incognitoWords } from "../../lib/sharedWords";
import { Platform, Pressable, StyleSheet, TextInput, View, type StyleProp, type TextInputInstance, type ViewInstance, type ViewStyle } from "react-native";
import Animated, { dispatchCommand, runOnJS, useAnimatedKeyboard, useAnimatedReaction, useAnimatedRef, useAnimatedStyle, useEvent, useSharedValue, withSpring, withTiming, type SharedValue } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { floatingBarCenter } from "../../lib/deckGeometry";
import { haptics } from "../../state/app/haptics";
import { deckHitAccepted, newTabFromDeckPlus, openSpacesFromDeck, switchDeckIncognito } from "../../state/browse/store";
import { DECK_PLUS_MORPH_IDS, reportBarPill } from "../../state/search/stageBar";
import { useSyncEnabled } from "../../state/sync/hooks";
import { menuOpenedHaptic } from "../../state/browse/tabMenus";
import { countUsage } from "../../state/telemetry/telemetry";
import { noteDeckBarTop, watchDeckBar } from "../../state/toasts/store";
import { capsule, controlSize, deckChromeLayout, deckChromeMotion, FieldAccessory, iconRoles, iPhoneOr, PlateInk, ToggleIconButton, tabsCurve, tabsLayout, tabsMotion, useBackdropDark, useReduceMotion, type MenuItem, SystemGlyph } from "../ui";
import { MenuTrigger } from "../ui/MenuTrigger";
import { PressedGlyph } from "../ui/PressInPlace";
import { FabricCatchUp } from "../ui/FabricCatchUp";
import { ChromeGlass } from "../browsing/ChromeGlass";
import { BarGlassGroup, useBarGlassGroup } from "../browsing/BarGlass";
import { TintedBar } from "../browsing/barTint";
import { deckLook } from "./deckLook";
import { useKeyboardTopFromBottom } from "../search/useKeyboardHeight";
import { FadingGlyphs, GlassCircleButton, PlusMenuButton, type ChromeFade } from "./ChromeButtons";
import { besideStrip, DECK_STRIP_SLOTS, deckBarSpan, deckSpacesMenu, deckSpacesSlot, incognitoInHeader, type BottomBarLayout } from "../../lib/bottomBarSpan";
import { DeckHitTarget, useGroupHitOrigin } from "./DeckHitTarget";
import { DeckMoreButton, DeckSpacesSwitcher, useDeckSpaces } from "./DeckHeader";
import type { MenuOpener } from "../ui/MenuTrigger";
import { claimDeckSearchFocus } from "../../state/browse/deckTurn";

type Props = {
  spaceSwipe: SpaceSwipeGesture;
  spaceSwipeActive: boolean;
  searchOpener?: MutableRefObject<(() => void) | null>;
  moreOpener?: MenuOpener;
  spacesOpener?: MenuOpener;
  shown: boolean;
  barCenterY: number;
  deckHeight: number;
  width: number;
  layout: BottomBarLayout;
  incognito: boolean;
  privateCount?: number;
  onCloseIncognito?: () => void;
  onCloseAll?: () => void;
  onQuery: (needle: string) => void;
  menusShown?: boolean;
  onMenu?: (open: boolean) => void;
  hits?: boolean;
} & ChromeFade;


export const SPACES_HINT = "Shows your Mac’s spaces.";

export function IncognitoSwitch({ incognito, dark, onLongPress, screenReaderLongPress, diameter = controlSize.bar, underlay = false, glassShown, glassShownMs, glyphFade }: { incognito: boolean; dark: boolean; onLongPress?: () => void; screenReaderLongPress?: () => void; diameter?: number; underlay?: boolean } & ChromeFade) {
  const size = { width: diameter, height: diameter };
  return (
    <ToggleIconButton
      testID="deckBarIncognitoSwitch"
      label="Incognito"
      hint={incognito ? "Shows your tabs." : "Shows your Incognito tabs."}
      checked={incognito}
      onChange={switchIncognitoSide}
      onLongPress={onLongPress}
      longPressLabel={onLongPress ? incognitoWords.closeIncognitoTabs : undefined}
      screenReaderLongPress={screenReaderLongPress}
      onPressIn={haptics.barPress}
      visual={diameter}
      dims="glyph"
      scales={false}
    >
      <ChromeGlass testID="deckBarIncognito" shape="circle" cornerRadius={capsule(diameter)} incognito={incognito} dark={dark || incognito} shown={glassShown} shownMs={glassShownMs} underlay={underlay} style={[styles.centered, size]}>
        <FadingGlyphs testID="deckBarIncognitoGlyph" pointerEvents="none" fade={glyphFade} style={[styles.centered, size]}>
          <PressedGlyph>
            <PlateInk>{(plate) => <IncognitoEyes incognito={incognito} size={Math.round((deckChromeLayout.incognitoEyes * diameter) / controlSize.bar)} color={plate.roles.label} />}</PlateInk>
          </PressedGlyph>
        </FadingGlyphs>
      </ChromeGlass>
    </ToggleIconButton>
  );
}


export function IncognitoSwitchMenu({ incognito, dark, privateCount, onCloseIncognito, menusShown, onMenu, place, drawn = false, hits, originX = 0, originY, diameter = controlSize.bar, underlay = false, ...fade }: { incognito: boolean; dark: boolean; privateCount: number; onCloseIncognito?: () => void; menusShown: boolean; onMenu?: (open: boolean) => void; place: ViewStyle; drawn?: boolean; hits: boolean; originX?: number; originY: number; diameter?: number; underlay?: boolean } & ChromeFade) {
  const closeIncognito: MenuItem[] = onCloseIncognito ? [{ label: incognitoWords.closeIncognitoTabs, icon: "xmark", destructive: true, onPress: onCloseIncognito }] : [];
  const switchMenuShown = menusShown && privateCount > 0 && closeIncognito.length > 0;
  const size = { width: diameter, height: diameter };
  return (
    <DeckHitTarget control="privacy" live={hits} originX={originX} originY={originY} style={size}>
      <MenuTrigger items={closeIncognito} trigger="longPress" haptic={menuOpenedHaptic} disabled={!switchMenuShown} onOpen={() => onMenu?.(true)} onClose={() => onMenu?.(false)} place={place} drawn={drawn} style={size}>
        {({ onLongPress }) => <IncognitoSwitch incognito={incognito} dark={dark} diameter={diameter} underlay={underlay} onLongPress={switchMenuShown ? (onLongPress ?? holdOwnedByMenu) : undefined} screenReaderLongPress={switchMenuShown && !onLongPress ? onCloseIncognito : undefined} {...fade} />}
      </MenuTrigger>
    </DeckHitTarget>
  );
}

const switchIncognitoSide = () => switchDeckIncognito();

const holdOwnedByMenu = () => undefined;

const LIVE_KEYBOARD = Platform.OS === "ios";

function LiveKeyboardTop({ into }: { into: SharedValue<number> }) {
  const keyboard = useAnimatedKeyboard();
  useAnimatedReaction(
    () => keyboard.height.value,
    (height) => {
      into.value = height;
    },
  );
  useEffect(
    () => () => {
      into.value = 0;
    },
    [into],
  );
  return null;
}

const KEYBOARD_DOWN = 0;
const KEYBOARD_LEAVING = 1;
const KEYBOARD_OURS = 2;

export const deckBarAboveKeyboard = (deckHeight: number, keyboard: number) => {
  "worklet";
  return deckHeight - keyboard - deckChromeLayout.barGap - controlSize.bar / 2;
};

export const deckBarLift = (centerY: number, deckHeight: number, keyboardTop: number) => {
  "worklet";
  return keyboardTop > 0 ? Math.max(0, centerY - deckBarAboveKeyboard(deckHeight, keyboardTop)) : 0;
};

export type SearchTabs = { input: RefObject<TextInputInstance | null>; text: string; focused: boolean; change: (next: string) => void; focus: () => void; blur: () => void };

export function useSearchTabs(shown: boolean, incognito: boolean, onQuery: (needle: string) => void): SearchTabs {
  const [text, setText] = useState("");
  const [focused, setFocused] = useState(false);
  const needle = useRef("");
  const input = useRef<TextInputInstance>(null);
  useEffect(() => {
    if (shown) return;
    input.current?.blur();
    needle.current = "";
    setText("");
    setFocused(false);
  }, [shown]);
  const change = (next: string) => {
    setText(next);
    const trimmed = next.trim();
    if (trimmed === needle.current) return;
    needle.current = trimmed;
    onQuery(trimmed);
  };
  const focus = () => {
    setFocused(true);
    if (!incognito) countUsage("search_tabs_opened");
  };
  return { input, text, focused, change, focus, blur: () => setFocused(false) };
}

const TurnTextInput = Animated.createAnimatedComponent(TextInput) as unknown as (props: ComponentProps<typeof TextInput> & { onFocusOnTurn?: unknown }) => ReactNode;

export function SearchTabsField({ search, testID = "deckSearchTabs", style, incognito = false, glassShown, glassShownMs, glyphFade }: { search: SearchTabs; testID?: string; style?: StyleProp<ViewStyle>; incognito?: boolean } & ChromeFade) {
  const dark = useBackdropDark("deck", incognito);
  const { input, text, change, focus, blur } = search;
  const nativeField = useAnimatedRef<TextInput>();
  const fieldRef = useCallback(
    (node: TextInputInstance | null) => {
      input.current = node;
      nativeField(node as never);
    },
    [input, nativeField],
  );
  const focusOnTurn = useEvent(() => {
    "worklet";
    const claimed = claimDeckSearchFocus();
    if (claimed === "refused") dispatchCommand(nativeField, "blur");
    else if (claimed) runOnJS(deckHitAccepted)(claimed);
  }, ["onFocus"]);
  return (
    <Pressable accessible={false} onPress={() => input.current?.focus()} style={style} collapsable={false}>
      <ChromeGlass testID={testID} shape="capsule" cornerRadius={deckLook.fieldCorner} incognito={incognito} dark={dark} shown={glassShown} shownMs={glassShownMs} style={[styles.search, { paddingRight: text ? deckLook.clearTrail : deckChromeLayout.searchTrail }]}>
        <PlateInk>
        {(plate) => (
        <FadingGlyphs testID={`${testID}Content`} fade={glyphFade} style={styles.searchRow}>
            <View pointerEvents="none" style={styles.searchGlyph}>
              <SystemGlyph testID="deckSearchGlyph" systemName="magnifyingglass" pointSize={14} weight="medium" fitted name="magnifyingglass" size={deckChromeLayout.searchGlyph} color={plate.roles.secondaryLabel} />
            </View>
            <TurnTextInput
              ref={fieldRef}
              onFocusOnTurn={focusOnTurn}
              testID="deckSearchField"
              accessibilityLabel="Search Tabs"
              placeholder="Search Tabs"
              placeholderTextColor={plate.roles.tertiaryLabel}
              selectionColor={plate.roles.formAccent}
              value={text}
              onChangeText={change}
              onFocus={focus}
              onBlur={blur}
              onSubmitEditing={() => input.current?.blur()}
              autoCapitalize="none"
              autoCorrect={false}
              returnKeyType="search"
              keyboardAppearance={plate.dark ? "dark" : "light"}
              maxFontSizeMultiplier={deckChromeLayout.searchMaxTextScale}
              style={[styles.field, { color: plate.roles.label }]}
            />
            {text ? (
              <FieldAccessory testID="deckSearchClear" icon={iconRoles.clearText} label={actionWords.clearText} color={plate.roles.secondaryLabel} onPress={() => change("")} />
            ) : null}
        </FadingGlyphs>
        )}
        </PlateInk>
      </ChromeGlass>
    </Pressable>
  );
}

export function DeckBottomBar({ spaceSwipe, spaceSwipeActive, searchOpener, moreOpener, spacesOpener, shown, barCenterY, deckHeight, width, layout, incognito, privateCount = 0, onCloseIncognito, onCloseAll, onQuery, menusShown = true, onMenu, hits = false, glassShown, glassShownMs, glyphFade }: Props) {
  const fade = { glassShown, glassShownMs, glyphFade };
  const dark = useBackdropDark("deck", incognito);
  const search = useSearchTabs(shown, incognito, onQuery);
  const { focused } = search;
  useLayoutEffect(() => {
    if (!searchOpener) return;
    searchOpener.current = () => search.input.current?.focus();
    return () => {
      searchOpener.current = null;
    };
  }, [searchOpener, search.input]);
  const row = useRef<ViewInstance>(null);
  const keyboard = useKeyboardTopFromBottom(shown && !LIVE_KEYBOARD);
  const keyboardTop = useSharedValue(0);
  const safeArea = useSafeAreaInsets();
  const barCenterFromBottom = floatingBarCenter(safeArea.bottom, "android");
  const centerY = iPhoneOr(barCenterY, deckHeight - barCenterFromBottom);
  const rest = iPhoneOr<ViewStyle>({ top: centerY - controlSize.bar / 2 }, { bottom: barCenterFromBottom - controlSize.bar / 2 });
  const focusedNow = useSharedValue(focused);
  const typing = useSharedValue(focused);
  useLayoutEffect(() => {
    focusedNow.value = focused;
  }, [focused]);
  useAnimatedReaction(
    () => (focusedNow.value ? KEYBOARD_OURS : keyboardTop.value > 0 ? KEYBOARD_LEAVING : KEYBOARD_DOWN),
    (now) => {
      if (now === KEYBOARD_OURS) typing.value = true;
      else if (now === KEYBOARD_DOWN) typing.value = false;
    },
  );
  const timedLift = focused && keyboard > 0 ? deckBarLift(centerY, deckHeight, keyboard) : 0;
  const rise = useSharedValue(0);
  useEffect(() => {
    if (!LIVE_KEYBOARD) rise.value = withTiming(-timedLift, { duration: deckChromeMotion.keyboard, easing: tabsCurve.easeOut });
  }, [timedLift]);
  const riseNow = () => {
    "worklet";
    if (!LIVE_KEYBOARD) return rise.value;
    return typing.value ? -deckBarLift(centerY, deckHeight, keyboardTop.value) : 0;
  };
  const riseStyle = useAnimatedStyle(() => {
    if (!LIVE_KEYBOARD) return { transform: [{ translateY: rise.value }] };
    return { transform: [{ translateY: typing.value ? -deckBarLift(centerY, deckHeight, keyboardTop.value) : 0 }] };
  }, [centerY, deckHeight]);
  const { strip } = layout;
  const stripped = strip !== null;
  useLayoutEffect(() => (shown && !stripped ? reportBarPill("deckPlus") : undefined), [shown, stripped]);
  const span = deckBarSpan(width, layout, safeArea, deckChromeLayout.barSide);
  const rowHits = hits && !strip;
  const rowTop = centerY - controlSize.bar / 2;
  const groupNative = useBarGlassGroup();
  const groupOrigin = useGroupHitOrigin(groupNative, span.left, rowTop);
  const [coverOffset, setCoverOffset] = useState({ x: 0, y: 0 });
  const slots = strip ? DECK_STRIP_SLOTS : null;
  const plusTop = slots?.plus ?? 0;
  const besideSlot = (top: number) => (strip ? { bottom: deckHeight - centerY - controlSize.bar / 2 - top, ...besideStrip(strip, width, tabsLayout.menuWidth, deckChromeLayout.menuGap) } : null);
  const plusPlace = besideSlot(plusTop) ?? { bottom: deckHeight - centerY + controlSize.bar / 2 + deckChromeLayout.menuGap, right: span.right, width: tabsLayout.menuWidth };
  const switchPlace = (slots ? besideSlot(slots.incognito) : null) ?? { bottom: deckHeight - centerY + controlSize.bar / 2 + deckChromeLayout.menuGap, left: span.left, width: tabsLayout.menuWidth };
  const incognitoSwitch = <IncognitoSwitchMenu incognito={incognito} dark={dark} privateCount={privateCount} onCloseIncognito={onCloseIncognito} menusShown={menusShown} onMenu={onMenu} place={switchPlace} drawn={strip !== null} hits={rowHits} originX={groupOrigin.originX} originY={groupOrigin.originY} {...fade} />;
  const syncs = useSyncEnabled();
  const leading = incognitoInHeader(syncs, layout) ? (
    <DeckHitTarget control="sheet" live={rowHits} originX={groupOrigin.originX} originY={groupOrigin.originY} style={styles.circleHit}>
      <GlassCircleButton icon="laptop" label={destinationWords.spaces} hint={SPACES_HINT} testID="deckBarSpaces" dark={dark} incognito={incognito} onPress={openSpacesFromDeck} {...fade} />
    </DeckHitTarget>
  ) : (
    incognitoSwitch
  );
  const { spaces, current } = useDeckSpaces();
  const spacesSlot = current && spaces.length > 1 ? deckSpacesSlot(width, span, strip, deckChromeLayout.barGap) : null;
  const covers = spacesSlot?.covered ?? false;
  const opened = search.focused || search.text !== "";
  const covered = covers && opened;
  const reduceMotion = useReduceMotion();
  const cover = useSharedValue(covered ? 1 : 0);
  useLayoutEffect(() => {
    cover.value = reduceMotion ? withTiming(covered ? 1 : 0, { duration: tabsMotion.barCollapseReduced }) : withSpring(covered ? 1 : 0, tabsMotion.barCollapse);
  }, [covered, reduceMotion]);
  const [switcherWidth, setSwitcherWidth] = useState(0);
  const coverReach = useSharedValue(0);
  const noteSwitcherWidth = (next: number) => {
    if (next <= 0) return;
    coverReach.value = next + deckChromeLayout.barGap;
    setSwitcherWidth(next);
  };
  const coverSide = spacesSlot?.anchor === "end" ? "marginRight" : "marginLeft";
  const fieldCovers = useAnimatedStyle(() => (covers ? { [coverSide]: -Math.max(cover.value, 0) * coverReach.value } : {}), [covers, coverSide]);
  const switcherFade = useAnimatedStyle(() => (covers ? { opacity: 1 - Math.min(Math.max(cover.value, 0), 1) } : {}), [covers]);
  const spacesMenu = spacesSlot ? { bottom: deckHeight - centerY + controlSize.bar / 2 + deckChromeLayout.menuGap, ...deckSpacesMenu(spacesSlot, switcherWidth, tabsLayout.menuWidth) } : null;
  const switcher =
    spacesSlot && spacesMenu ? (
      <DeckSpacesSwitcher
        opener={spacesOpener}
        height={controlSize.bar}
        place={spacesMenu}
        drawn
        live={hits}
        originX={groupOrigin.originX}
        originY={groupOrigin.originY}
        hitStyle={[styles.switcherSlot, { maxWidth: spacesSlot.maxWidth }]}
        fade={switcherFade}
        covered={covered}
        onWidth={noteSwitcherWidth}
        truncates
        menusShown={menusShown}
        onMenu={onMenu}
        {...fade}
      />
    ) : null;
  const plus = (
    <DeckHitTarget control="plus" live={rowHits} originX={groupOrigin.originX} originY={groupOrigin.originY} style={styles.circleHit}>
      <PlusMenuButton width={controlSize.bar} label={incognito ? actionWords.newIncognitoTab : actionWords.newTab} testID="deckBarPlus" dark={dark} incognito={incognito} place={plusPlace} drawn={strip !== null} menusShown={menusShown} morphIds={shown && !strip ? DECK_PLUS_MORPH_IDS : undefined} onPlus={newTabFromDeckPlus} onMenu={onMenu} onCloseAll={onCloseAll} {...fade} />
    </DeckHitTarget>
  );
  const measure = () =>
    row.current?.measureInWindow((_x, y, _width, height) => {
      if (height > 0) noteDeckBarTop(y);
    });
  useEffect(() => {
    watchDeckBar(measure);
    return () => watchDeckBar(null);
  }, []);
  const searchField = (
    <DeckHitTarget control="search" live={rowHits} originX={groupOrigin.originX + (covers ? coverOffset.x : 0)} originY={groupOrigin.originY + (covers ? coverOffset.y : 0)} style={styles.searchHit}>
      <SearchTabsField search={search} style={styles.searchHit} incognito={incognito} {...fade} />
    </DeckHitTarget>
  );
  return (
    <TintedBar>
    <Animated.View pointerEvents="box-none" style={[styles.place, rest, riseStyle]}>
      {shown ? <FabricCatchUp motion={riseNow} testID="deckBarFabricCatchUp" /> : null}
      {shown && LIVE_KEYBOARD ? <LiveKeyboardTop into={keyboardTop} /> : null}
      <GestureDetector gesture={spaceSwipe}>
        <View ref={row} testID="deckBottomBar" onLayout={measure} collapsable={false} pointerEvents={spaceSwipeActive ? "auto" : "box-none"} style={[styles.bar, { paddingLeft: span.left, paddingRight: span.right }]}>
          <BarGlassGroup incognito={incognito} dark={dark} followsPage={false} onLayout={groupOrigin.onGroupLayout} style={styles.group}>
            {strip ? null : leading}
            {spacesSlot?.anchor === "start" ? switcher : null}
            {covers ? (
              <Animated.View
                testID="deckSearchCover"
                collapsable={false}
                onLayout={(event) => {
                  const { x, y } = event.nativeEvent.layout;
                  setCoverOffset((prev) => (prev.x === x && prev.y === y ? prev : { x, y }));
                }}
                pointerEvents="box-none"
                style={[styles.searchHit, styles.above, fieldCovers]}
              >
                {searchField}
              </Animated.View>
            ) : (
              searchField
            )}
            {spacesSlot?.anchor === "end" ? switcher : null}
            {strip ? null : plus}
          </BarGlassGroup>
        </View>
      </GestureDetector>
      {strip ? <View testID="deckStripPlus" pointerEvents="box-none" style={[styles.strip, { left: strip.centerX - controlSize.bar / 2, top: plusTop }]}>{plus}</View> : null}
      {strip && slots ? <View testID="deckStripIncognito" pointerEvents="box-none" style={[styles.strip, { left: strip.centerX - controlSize.bar / 2, top: slots.incognito }]}>{incognitoSwitch}</View> : null}
      {strip && slots ? (
        <View testID="deckStripMore" pointerEvents="box-none" style={[styles.strip, { left: strip.centerX - controlSize.bar / 2, top: slots.more }]}>
          <DeckMoreButton opener={moreOpener} place={besideSlot(slots.more)!} drawn diameter={controlSize.bar} testID="deckBarMore" live={hits} originX={strip.centerX - controlSize.bar / 2} originY={rowTop + slots.more} hitStyle={styles.circleHit} dark={dark} menusShown={menusShown} onMenu={onMenu} {...fade} />
        </View>
      ) : null}
    </Animated.View>
    </TintedBar>
  );
}

const styles = StyleSheet.create({
  place: { position: "absolute", left: 0, right: 0 },
  centered: { alignItems: "center", justifyContent: "center" },
  bar: { height: controlSize.bar, flexDirection: "row", alignItems: "center", gap: deckChromeLayout.barGap },
  group: { flex: 1, height: controlSize.bar, flexDirection: "row", alignItems: "center", gap: deckChromeLayout.barGap },
  strip: { position: "absolute", width: controlSize.bar, height: controlSize.bar },
  searchHit: { flex: 1, height: controlSize.bar },
  circleHit: { width: controlSize.bar, height: controlSize.bar },
  above: { zIndex: 1 },
  switcherSlot: { flexShrink: 1, height: controlSize.bar, alignItems: "flex-start" },
  search: { flex: 1, paddingLeft: deckChromeLayout.searchLead },
  searchRow: { flex: 1, flexDirection: "row", alignItems: "center", gap: deckChromeLayout.searchSpacing },
  searchGlyph: { width: deckChromeLayout.searchGlyph, height: deckChromeLayout.searchGlyph, alignItems: "center", justifyContent: "center" },
  field: { flex: 1, paddingVertical: 0, fontSize: deckChromeLayout.searchText },
});
