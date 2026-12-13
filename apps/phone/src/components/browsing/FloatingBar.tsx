import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, type ComponentProps, type RefObject } from "react";
import { searchState } from "../../state/search/store";
import { markShownFrame } from "../../platform/lab";
import { Platform, Pressable, StyleSheet, Text, View, type GestureResponderEvent, type ViewInstance } from "react-native";
import Animated, { ReduceMotion, runOnJS, useAnimatedProps, useAnimatedStyle, useSharedValue, withSpring, withTiming, type SharedValue } from "react-native-reanimated";
import { Gesture, GestureDetector } from "react-native-gesture-handler";
import { tabSwitchCuts } from "../../state/browse/tabSwitch";
import { pageBarPreviewShown } from "../../state/browse/deckPull";
import { canCutDeckFromTap, cutDeckFromTabsTap, tabsPressedOnPhone, useBrowse } from "../../state/browse/store";
import { deckTurn } from "../../state/browse/deckTurn";
import { focusForScreenReader } from "../ui/coverFocus";
import { isTouchRelease } from "../../state/search/standbyReveal";
import { currentTabs } from "../../state/tabs/store";
import { useBarReturn } from "./barReturn";
import { AddressFace, AddressLeaf, DestinationFallbackLeaf } from "./AddressFace";
import { DownloadIndicator } from "./DownloadIndicator";
import { destination, destinationAddresses, destinationLeafShows, destinationStandsIn } from "../../state/browse/destination";
import { UiFrameMark, uiFrameMarkStyle } from "../ui/UiFrameMark";
import { NotSecureLock } from "./NotSecureLock";
import { haptics } from "../../state/app/haptics";
import { TabsMenuTrigger } from "./tabsMenu";
import { AddressMenuTrigger } from "./addressMenu";
import { display } from "../../state/search/omnibox";
import type { BrowserTab } from "../../state/tabs/tabModels";
import { capsule, chromeLayout, floatingBarLayout, LoadWash, PlateInk, PressInPlace, Symbol, tabsMotion, useReduceMotion, useWashTint, type ColorRoles, type LoadWashValues } from "../ui";
import { openPageMenuFrom } from "./pageMenuOpener";
import { privateMark } from "../ui/IncognitoSpecs";
import { PressedGlyph } from "../ui/PressInPlace";
import { glassFadeMs } from "../ui/motion";
import { useFoldGlyphs, type BarFoldLook } from "./HostPill";
import { useGlassTrace } from "../../state/search/searchTiming";
import { barReturnedToPage, deckPull } from "../../state/browse/deckPull";
import { FabricCatchUp } from "../ui/FabricCatchUp";
import { useDeckOwnsBar, usePageInsecure } from "../../state/browse/hooks";
import { pageIsInsecure, type PageSecuritySnapshot } from "../../lib/addressSecurity";
import { usePageBusy } from "../../state/page/hooks";
import { PullGhost, PullGlyphs } from "./PagePull";
import { DeckLeadingGlyph, PlusGlyph, SearchTabsGlyph, SearchTabsGlyphs } from "../tabs/DeckBarGlyphs";
import { DUO_PLUS_ABOVE, type DuoSqueeze } from "../../lib/bottomBarSpan";
import { navControlWidth, navForwardWidth } from "../../lib/barNavLayout";
import { pageWords } from "../../lib/sharedWords";
import { BarGlass, barMergeTravel, useBarSystemGlass } from "./BarGlass";

type Props = {
  tab: BrowserTab;
  preview?: BrowserTab | null;
  standsIn?: boolean;
  privateLook?: boolean;
  order: BrowserTab[];
  roles: ColorRoles;
  dark: boolean;
  canGoBack?: boolean;
  canGoForward?: boolean;
  anchors?: boolean;
  duo?: DuoBar | null;
  deckLeadsWithSpaces?: boolean;
  addressGesture?: ReturnType<typeof Gesture.Pan>;
  onTabs: () => void;
  onTabsMenu: () => void;
  onStep: (delta: -1 | 1) => void;
  onAddress: () => void;
  onBack: () => void;
  onForward: () => void;
  onMore: () => void;
  fold?: BarFoldLook | null;
  wash?: LoadWashValues | null;
  swipe?: SwipeAddresses | null;
  handover?: HandOverFocus;
};

export type HandOverFocus = { target: "address" | "pill" | null; pill: RefObject<ViewInstance | null> };

export type SwipeAddresses = { offset: SharedValue<number>; from: SharedValue<string>; landed: SharedValue<string>; cursor: SharedValue<string>; span: number; left: BrowserTab | null; right: BrowserTab | null; spoken?: Record<string, string> };

const NO_SPOKEN_LINE: Record<string, string> = {};

export function landedSpoken(landed: string, table: Record<string, string>, otherwise: string): string {
  "worklet";
  return landed !== "" && table[landed] !== undefined ? table[landed] : otherwise;
}

export function landedSide(from: string, shownId: string, at: number, span: number): -1 | 0 | 1 {
  "worklet";
  return from === shownId && span > 0 && Math.abs(Math.abs(at) - span) < 1 ? (at > 0 ? -1 : 1) : 0;
}

export function hereShown(cursor: string, ownerId: string, leftId: string, rightId: string): boolean {
  "worklet";
  return cursor === "" || cursor === ownerId || (cursor !== leftId && cursor !== rightId);
}

export function landedLeafShown(cursor: string, leafId: string, ownerId: string): boolean {
  "worklet";
  return cursor !== "" && cursor === leafId && cursor !== ownerId;
}

export function landedBackHere(landed: string, cursor: string, ownerId: string): boolean {
  "worklet";
  return landed !== "" && landed === ownerId && cursor === ownerId;
}

function useHereAddress(swipe: SwipeAddresses | null, ownerId: string) {
  const idle = useSharedValue("");
  const cursor = swipe?.cursor ?? idle;
  const leftId = swipe?.left?.id ?? "";
  const rightId = swipe?.right?.id ?? "";
  return useAnimatedStyle(() => {
    const at = cursor.value;
    return { opacity: hereShown(at, ownerId, leftId, rightId) ? 1 : 0 };
  }, [ownerId, leftId, rightId]);
}

type LandedLeafProps = { tab: BrowserTab; side: -1 | 0 | 1; ownerId: string; cursor: SharedValue<string> };

function LandedLeaf({ tab, side, ownerId, cursor }: LandedLeafProps) {
  const insecure = usePageInsecure(tab.id, tab.url);
  const shown = useAnimatedStyle(() => {
    const at = cursor.value;
    return { opacity: landedLeafShown(at, tab.id, ownerId) ? 1 : 0 };
  }, [tab.id, ownerId]);
  const marked = useAnimatedStyle(() => {
    const at = cursor.value;
    return { opacity: landedLeafShown(at, tab.id, ownerId) ? 1 : 0 };
  }, [tab.id, ownerId]);
  const named = side < 0 ? "Left" : side > 0 ? "Right" : "Self";
  return (
    <Animated.View testID={`floatingBarLanded${named}`} collapsable={false} pointerEvents="none" importantForAccessibility="no-hide-descendants" accessibilityElementsHidden style={[StyleSheet.absoluteFill, styles.addressStack, shown]}>
      <AddressLeaf address={barAddress(tab, insecure)} testIDPrefix={`floatingBar${named}`} style={styles.addressHit} centered />
      {side !== 0 ? <UiFrameMark testID="landedBarMark" markWhenShown={`dest-bar:${tab.id}`} style={[uiFrameMarkStyle, marked]} /> : null}
    </Animated.View>
  );
}

function landedLeaves(swipe: SwipeAddresses, tab: BrowserTab): { tab: BrowserTab; side: -1 | 0 | 1 }[] {
  const leaves: { tab: BrowserTab; side: -1 | 0 | 1 }[] = [];
  if (swipe.left) leaves.push({ tab: swipe.left, side: -1 });
  leaves.push({ tab, side: 0 });
  if (swipe.right) leaves.push({ tab: swipe.right, side: 1 });
  return leaves;
}

export function spokenDestination(side: -1 | 0 | 1, here: string, left: string, right: string, lifted: string, shownId: string, previewShown: number, table: Record<string, { spoken: string }>): string {
  "worklet";
  if (side < 0) return left;
  if (side > 0) return right;
  if (previewShown > 0 && lifted !== "" && lifted !== shownId && table[lifted]) return table[lifted].spoken;
  return here;
}

type BarWords = { shownId: string; here: string; left: string; right: string; leftId: string; rightId: string; span: number; table: Record<string, string> };

function useBarWords(swipe: SwipeAddresses | null, shownId: string, here: string) {
  const leftInsecure = usePageInsecure(swipe?.left?.id ?? null, swipe?.left?.url ?? null);
  const rightInsecure = usePageInsecure(swipe?.right?.id ?? null, swipe?.right?.url ?? null);
  const left = swipe?.left ? spokenAddress(barAddress(swipe.left, leftInsecure)) : "";
  const right = swipe?.right ? spokenAddress(barAddress(swipe.right, rightInsecure)) : "";
  const leftId = swipe?.left?.id ?? "";
  const rightId = swipe?.right?.id ?? "";
  const span = swipe?.span ?? 0;
  const table = swipe?.spoken ?? NO_SPOKEN_LINE;
  const next: BarWords = { shownId, here, left, right, leftId, rightId, span, table };
  const words = useSharedValue<BarWords>(next);
  useLayoutEffect(() => {
    words.value = { shownId, here, left, right, leftId, rightId, span, table };
  }, [words, shownId, here, left, right, leftId, rightId, span, table]);
  const idle = useSharedValue(0);
  const nobody = useSharedValue("");
  const notLanded = useSharedValue("");
  const nowhere = useSharedValue("");
  return { words, offset: swipe?.offset ?? idle, from: swipe?.from ?? nobody, landed: swipe?.landed ?? notLanded, cursor: swipe?.cursor ?? nowhere };
}

function useSpokenAddress(swipe: SwipeAddresses | null, shownId: string, here: string) {
  const { words, offset, from, landed, cursor } = useBarWords(swipe, shownId, here);
  const spoken = useAnimatedProps(() => {
    const now = words.value;
    const at = offset.value;
    const started = from.value;
    const onScreen = cursor.value;
    const lifted = destination.id.value;
    const previewShown = pageBarPreviewShown.value;
    const table = destinationAddresses.value;
    const side = landedSide(started, now.shownId, at, now.span);
    return { accessibilityValue: { text: landedSpoken(onScreen !== now.shownId ? onScreen : "", now.table, spokenDestination(side, now.here, now.left, now.right, lifted, now.shownId, previewShown, table)) } };
  });
  const backShown = useAnimatedStyle(() => {
    const arrived = landed.value;
    const onScreen = cursor.value;
    return { opacity: landedBackHere(arrived, onScreen, shownId) ? 1 : 0 };
  }, [shownId]);
  return { spoken, backShown };
}

const SPEAKS_LANDED_ADDRESS = Platform.OS === "android";

export type DuoBar = { stripLeft: number; stripTop: number; squeeze: DuoSqueeze | null; progress: SharedValue<number>; collapsed: boolean };

export type BarAddress = { tabId: string; host: string; insecure: boolean; isPrivate: boolean; iconUrl: string | null; pageUrl: string | null };

const AUTHORITY_PORT = /^[a-z][a-z0-9+.-]*:\/\/(?:[^/?#@]*@)?(?:\[[^\]]*\]|[^/?#:]*):0*(\d+)(?=[/?#]|$)/i;

export function withoutPort(host: string, url: string): string {
  const port = AUTHORITY_PORT.exec(url)?.[1];
  return port && host.endsWith(`:${port}`) ? host.slice(0, -port.length - 1) : host;
}

export function siteHost(url: string): string | null {
  if (!/^[a-z][a-z0-9+.-]*:\/\/[^/?#]/i.test(url)) return null;
  return withoutPort(display(url).host, url) || null;
}

export const spokenAddress = (address: BarAddress | null): string => (address ? [address.isPrivate ? "Incognito" : null, address.insecure ? "Not Secure" : null, address.host].filter(Boolean).join(", ") : "");

export function barAddress(tab: BrowserTab, security?: PageSecuritySnapshot | boolean | null): BarAddress {
  const shown = display(tab.url);
  const insecure = typeof security === "boolean" ? security : pageIsInsecure(tab.url, security);
  return {
    tabId: tab.id,
    host: withoutPort(shown.host, tab.url) || tab.title || pageWords.untitledTab,
    insecure,
    isPrivate: tab.isPrivate,
    iconUrl: tab.faviconUrl,
    pageUrl: tab.url || null,
  };
}

export function FloatingBar({ tab, preview = null, standsIn = false, privateLook, order, roles, dark, canGoBack = false, canGoForward = false, anchors = true, duo = null, deckLeadsWithSpaces = false, addressGesture, fold = null, wash = null, swipe = null, handover, onTabs, onTabsMenu, onStep, onAddress, onBack, onForward, onMore }: Props) {
  const previewId = preview?.id ?? null;
  const previewHides = useAnimatedStyle(() => {
    const lifted = destination.id.value;
    const previewShown = pageBarPreviewShown.value;
    return { opacity: destinationStandsIn(lifted, tab.id, previewShown) ? 0 : 1 };
  }, [tab.id]);
  const previewShows = useAnimatedStyle(() => {
    const lifted = destination.id.value;
    const previewShown = pageBarPreviewShown.value;
    return { opacity: destinationLeafShows(lifted, tab.id, previewId, previewShown) ? 1 : 0 };
  }, [tab.id, previewId]);
  const looksPrivate = privateLook ?? tab.isPrivate;
  const styledTab = looksPrivate === tab.isPrivate ? tab : { ...tab, isPrivate: looksPrivate };
  useLayoutEffect(() => markShownFrame(`bar:${tab.id}`), [tab.id]);
  const landedHere = useHereAddress(swipe, tab.id);
  const washTint = useWashTint(looksPrivate, dark);
  const insecure = usePageInsecure(tab.id, tab.url);
  const previewInsecure = usePageInsecure(preview?.id ?? null, preview?.url ?? null);
  const address = barAddress(tab, insecure);
  const { spoken, backShown } = useSpokenAddress(swipe, tab.id, spokenAddress(address));
  const menuButton = useRef<ViewInstance>(null);
  const returning = useBarReturn();
  const handed = useDeckOwnsBar();
  const wasHanded = useRef(handed);
  useEffect(() => {
    if (wasHanded.current && !handed) barReturnedToPage();
    wasHanded.current = handed;
  });
  const addressButton = useRef<ViewInstance>(null);
  const shownTab = useRef(tab.id);
  const focusOwed = useRef<string | null>(null);
  if (shownTab.current !== tab.id) {
    shownTab.current = tab.id;
    focusOwed.current = tab.id;
  }
  const focusTarget = handover ? handover.target : "address";
  const pill = handover?.pill;
  useEffect(() => {
    const destination = tab.id;
    if (handed || focusOwed.current !== destination) return;
    if (focusTarget === null) {
      focusOwed.current = null;
      return;
    }
    const within = focusTarget === "pill";
    const cancel = focusForScreenReader(
      () => {
        focusOwed.current = null;
        return within ? pill?.current : addressButton.current;
      },
      () => currentTabs().selectedId === destination && useBrowse.getState().surface === "browsing" && !deckPull.cut.value && !searchState().open,
      { handover: { within } },
    );
    return () => {
      cancel();
      if (focusOwed.current === destination) focusOwed.current = null;
    };
  }, [tab.id, handed, focusTarget]);
  const swaps = handed || wasHanded.current;
  const handedBack = swaps ? { ...returning, centreGlass: { shown: returning.centreGlass.shown && !handed, shownMs: 0 }, sidesGlass: { shown: returning.sidesGlass.shown && !handed, shownMs: 0 }, plusGlass: { shown: returning.plusGlass.shown && !handed, shownMs: 0 } } : returning;
  const back = useFoldedGlass(handedBack, fold?.glass ?? true);
  useGlassTrace("address", back.centreGlass);
  useGlassTrace("sides", back.sidesGlass);
  const centreFold = useFoldGlyphs(fold);
  const ids = anchors ? back.ids : null;
  const inStrip = duo !== null;
  const idle = useSharedValue(0);
  const progress = duo?.progress ?? idle;
  const squeeze = duo?.squeeze ?? null;
  const squeezed = squeeze !== null && (duo?.collapsed ?? false);
  const squeezedBusy = usePageBusy(squeezed ? address.tabId : null);
  const shut = (value: number) => {
    "worklet";
    return Math.min(Math.max(value, 0), 1);
  };
  const centreSqueeze = useAnimatedStyle(() => (squeeze ? { marginLeft: squeeze.marginLeft * shut(progress.value), marginRight: squeeze.marginRight * shut(progress.value) } : { marginLeft: 0, marginRight: 0 }), [squeeze]);
  const addressFade = useAnimatedStyle(() => (squeeze ? { opacity: 1 - shut(progress.value) } : { opacity: 1 }), [squeeze]);
  const dotsFade = useAnimatedStyle(() => (squeeze && address.insecure ? { opacity: 1 - shut(progress.value) } : { opacity: 1 }), [squeeze, address.insecure]);
  const lockFade = useAnimatedStyle(() => ({ opacity: shut(progress.value) }));
  const reduceMotion = useReduceMotion();
  const merges = useBarSystemGlass() && fold !== null && !reduceMotion;
  const foldProgress = fold?.progress ?? idle;
  const leadingMerge = useAnimatedStyle(() => ({ transform: [{ translateX: merges ? barMergeTravel(foldProgress.value, reduceMotion) : 0 }] }), [merges, reduceMotion]);
  const trailingMerge = useAnimatedStyle(() => ({ transform: [{ translateX: merges ? -barMergeTravel(foldProgress.value, reduceMotion) : 0 }] }), [merges, reduceMotion]);
  const leading = (
    <Animated.View testID="floatingBarLeading" collapsable={false} style={back.leading} pointerEvents={back.sidesShown ? "box-none" : "none"} importantForAccessibility={back.sidesShown ? "auto" : "no-hide-descendants"} accessibilityElementsHidden={!back.sidesShown}>
      <Animated.View testID="floatingBarLeadingMerge" collapsable={false} style={leadingMerge} pointerEvents="box-none">
        <FloatingTabsButton tab={styledTab} order={order} roles={roles} dark={dark} testID="floatingBarTabs" glass={back.sidesGlass} glyphs={back.leadingGlyphs} fold={fold} ghost={!handed} ghostSpaces={deckLeadsWithSpaces} swipe={swipe} onTabs={onTabs} onTabsMenu={onTabsMenu} onStep={onStep} />
      </Animated.View>
    </Animated.View>
  );
  const trailing = (
    <Animated.View testID="floatingBarTrailing" collapsable={false} style={back.trailing} pointerEvents={back.sidesShown ? "box-none" : "none"} importantForAccessibility={back.sidesShown ? "auto" : "no-hide-descendants"} accessibilityElementsHidden={!back.sidesShown}>
      <Animated.View testID="floatingBarTrailingMerge" collapsable={false} style={trailingMerge} pointerEvents="box-none">
        <FloatingNavButton tab={styledTab} dark={dark} testID="floatingBarNav" glass={back.sidesGlass} glyphs={back.trailingGlyphs} fold={fold} ghost={!handed} canGoBack={canGoBack} canGoForward={canGoForward} expands={!inStrip} onBack={onBack} onForward={onForward} />
      </Animated.View>
    </Animated.View>
  );
  const addressVisual = (
      <View testID="floatingBarAddressVisual" nativeID={ids?.anchor} collapsable={false} style={styles.addressSlot}>
      <BarGlass testID="floatingBarAddress" shape="capsule" cornerRadius={capsule(floatingBarLayout.control)} incognito={looksPrivate} dark={dark} barShadow={chromeLayout.barCastsShadow} shown={back.centreGlass.shown} shownMs={back.centreGlass.shownMs} style={[styles.address, squeeze ? styles.squeezes : null]}>
        <Animated.View testID="floatingBarCentreGlyphs" nativeID={ids?.face} collapsable={false} style={[styles.addressRow, back.centreGlyphs]}>
        <Animated.View testID="floatingBarFoldGlyphs" collapsable={false} style={[styles.addressRow, centreFold]}>
        <PullGlyphs style={styles.addressRow}>
        {wash ? <LoadWash testID="floatingBarLoadWash" values={wash} tint={washTint} cornerRadius={capsule(floatingBarLayout.control)} /> : null}
        <Animated.View testID="floatingBarAddressFade" collapsable={false} style={[styles.addressFade, addressFade]} pointerEvents={squeezed ? "none" : "box-none"} importantForAccessibility={squeezed ? "no-hide-descendants" : "auto"} accessibilityElementsHidden={squeezed}>
        <Animated.View testID="floatingBarAddressStack" collapsable={false} style={[styles.addressStack, landedHere, previewHides]} pointerEvents="box-none">
          <AddressMenuTrigger tab={tab} onMore={() => openPageMenuFrom(() => menuButton.current, onMore)} style={styles.addressStack}>
            {({ onLongPress, screenReaderActions }) => (
              <AddressFace address={address} testIDPrefix="floatingBar" style={styles.addressHit} onPress={onAddress} onLongPress={onLongPress} onPressIn={haptics.barPress} actions={screenReaderActions} hasMenu pressRef={addressButton} spoken={SPEAKS_LANDED_ADDRESS && tabSwitchCuts() ? spoken : undefined} centered />
            )}
          </AddressMenuTrigger>
        </Animated.View>
        {preview ? (
          <Animated.View testID="floatingBarPreview" collapsable={false} pointerEvents="none" importantForAccessibility="no-hide-descendants" accessibilityElementsHidden style={[StyleSheet.absoluteFill, styles.addressStack, previewShows]}>
            <AddressLeaf address={barAddress(preview, previewInsecure)} testIDPrefix="floatingBarPreview" style={styles.addressHit} centered />
          </Animated.View>
        ) : null}
        {standsIn ? <DestinationFallbackLeaf shownId={tab.id} leafId={previewId} style={styles.addressHit} centered /> : null}
        {swipe ? landedLeaves(swipe, tab).map((leaf) => <LandedLeaf key={leaf.tab.id} tab={leaf.tab} side={leaf.side} ownerId={tab.id} cursor={swipe.cursor} />) : null}
        </Animated.View>
        {squeezed ? null : <DownloadIndicator testID="floatingBarDownloads" />}
        <PressInPlace ref={menuButton} label={squeezed ? `Page Menu, ${spokenAddress(address)}` : "Page Menu"} busy={squeezed ? squeezedBusy : undefined} onPress={() => openPageMenuFrom(() => menuButton.current, onMore)} onPressIn={haptics.barPress} scales={false} round style={styles.menu}>
          <Animated.View style={[styles.menuGlyph, dotsFade]}>
            <PlateInk>{(plate) => <Symbol name="ellipsis" size={floatingBarLayout.menuSymbol} color={plate.chrome.foreground} />}</PlateInk>
          </Animated.View>
          {squeeze && address.insecure ? (
            <Animated.View style={[styles.menuGlyph, styles.menuLock, lockFade]}>
              <PlateInk>{(plate) => <NotSecureLock testID="floatingBarMoreNotSecure" size={floatingBarLayout.siteIcon} color={plate.chrome.notSecure} />}</PlateInk>
            </Animated.View>
          ) : null}
        </PressInPlace>
        </PullGlyphs>
        </Animated.View>
        </Animated.View>
        {handed ? null : (
          <PullGhost style={squeeze ? styles.ghostEnd : styles.ghostRow}>
            {squeeze ? (
              <View testID="floatingBarSearchGhost" style={styles.ghostSlot}>
                <SearchTabsGlyph />
              </View>
            ) : (
              <SearchTabsGlyphs />
            )}
          </PullGhost>
        )}
      </BarGlass>
      </View>
  );
  return (
    <>
    <View testID="floatingBar" style={styles.row} pointerEvents="box-none">
      {inStrip ? null : leading}
      <Animated.View testID="floatingBarCentre" collapsable={false} style={[styles.addressSlot, centreSqueeze]} pointerEvents={back.sidesShown ? "box-none" : "none"} importantForAccessibility={back.centreShown ? "auto" : "no-hide-descendants"} accessibilityElementsHidden={!back.centreShown}>
      {addressGesture ? <GestureDetector gesture={addressGesture}>{addressVisual}</GestureDetector> : addressVisual}
      {!back.centreShown && back.sidesShown && !squeezed ? (
        <Pressable testID="floatingBarReopen" accessible={false} importantForAccessibility="no" onPress={onAddress} onPressIn={haptics.barPress} style={StyleSheet.absoluteFill} />
      ) : null}
      </Animated.View>
      {inStrip ? null : trailing}
    </View>
    {fold ? <BarMotionCatchUp fold={fold} /> : null}
    {swipe ? <UiFrameMark testID="landedBarMark" markWhenShown={`dest-bar:${tab.id}`} style={[uiFrameMarkStyle, backShown]} /> : null}
    {inStrip ? (
      <Animated.View testID="floatingBarStrip" pointerEvents="box-none" style={[styles.strip, { left: duo.stripLeft, top: duo.stripTop }]}>
        {trailing}
        {leading}
      </Animated.View>
    ) : null}
    </>
  );
}

type ButtonProps = { tab: BrowserTab; dark: boolean; testID: string; glass?: { shown: boolean; shownMs: number }; glyphs?: ComponentProps<typeof Animated.View>["style"]; fold?: BarFoldLook | null; ghost?: boolean };

function BarMotionCatchUp({ fold }: { fold: BarFoldLook }) {
  const progress = fold.progress;
  const barMotionNow = () => {
    "worklet";
    return progress.value + deckPull.barBack.value + deckPull.shrink.value + deckPull.stage.value;
  };
  return <FabricCatchUp motion={barMotionNow} testID="floatingBarFabricCatchUp" />;
}

function useFoldedGlass<Back extends { centreGlass: { shown: boolean; shownMs: number }; sidesGlass: { shown: boolean; shownMs: number }; plusGlass: { shown: boolean; shownMs: number } }>(back: Back, unfolded: boolean): Back {
  const was = useRef(unfolded);
  const flips = was.current !== unfolded;
  useEffect(() => {
    was.current = unfolded;
  }, [unfolded]);
  if (unfolded && !flips) return back;
  const fade = (glass: { shown: boolean; shownMs: number }) => ({ shown: glass.shown && unfolded, shownMs: flips && Platform.OS !== "android" ? glassFadeMs : glass.shownMs });
  return { ...back, centreGlass: fade(back.centreGlass), sidesGlass: fade(back.sidesGlass), plusGlass: fade(back.plusGlass) };
}

const TABS_LONG_PRESS_MS = 500;
const TABS_TAP_OUTLASTS_HOLD_MS = 150;
const TABS_PRESS_DRIFT = 24;

export function FloatingTabsButton({ tab, order, roles, dark, testID, glass, glyphs, fold = null, ghost = false, ghostSpaces = false, swipe = null, onTabs, onTabsMenu, onStep }: ButtonProps & { order: BrowserTab[]; roles: ColorRoles; ghostSpaces?: boolean; swipe?: SwipeAddresses | null; onTabs: () => void; onTabsMenu: () => void; onStep: (delta: -1 | 1) => void }) {
  const count = order.length;
  const foldGlyphs = useFoldGlyphs(fold);
  const tabsNow = useRef(onTabs);
  tabsNow.current = onTabs;
  const callTabs = useCallback((phone: number) => tabsPressedOnPhone(phone, () => tabsNow.current()), []);
  const pressTabs = useCallback((event?: unknown) => {
    if (tabSwitchCuts() && isTouchRelease(event)) return;
    tabsNow.current();
  }, []);
  const holdNow = useRef<((event?: GestureResponderEvent) => void) | undefined>(undefined);
  const holdTabs = useCallback((phone: number, pageX: number, pageY: number) => tabsPressedOnPhone(phone, () => holdNow.current?.({ nativeEvent: { pageX, pageY } } as GestureResponderEvent)), []);
  const pressHeld = useCallback((event?: GestureResponderEvent) => {
    if (tabSwitchCuts() && isTouchRelease(event)) return;
    holdNow.current?.(event);
  }, []);
  const tabId = tab.id;
  const swipeOffset = swipe?.offset ?? null;
  const swipeFrom = swipe?.from ?? null;
  const swipeSpan = swipe?.span ?? 0;
  const tabsPress = useMemo(() => {
    const hold = Gesture.LongPress()
      .withTestId(`${testID}Hold`)
      .minDuration(TABS_LONG_PRESS_MS)
      .maxDistance(TABS_PRESS_DRIFT)
      .shouldCancelWhenOutside(false)
      .enabled(tabSwitchCuts())
      .onStart((event) => {
        runOnJS(holdTabs)(deckTurn.phone.value, event.absoluteX, event.absoluteY);
      });
    const tap = Gesture.Tap()
      .withTestId(`${testID}Tap`)
      .maxDuration(TABS_LONG_PRESS_MS + TABS_TAP_OUTLASTS_HOLD_MS)
      .maxDistance(TABS_PRESS_DRIFT)
      .shouldCancelWhenOutside(false)
      .enabled(tabSwitchCuts())
      .onBegin(() => {
        deckPull.warm.value = true;
      })
      .onFinalize(() => {
        deckPull.warm.value = false;
      })
      .onEnd((_event, success) => {
        if (!success) return;
        const swipeLanded = swipeFrom !== null && swipeOffset !== null && swipeFrom.value === tabId && swipeSpan > 0 && Math.abs(Math.abs(swipeOffset.value) - swipeSpan) < 1;
        if (!swipeLanded && canCutDeckFromTap(tabId)) cutDeckFromTabsTap(tabId);
        else runOnJS(callTabs)(deckTurn.phone.value);
      });
    return Gesture.Race(hold, tap);
  }, [tabId, testID, callTabs, holdTabs, swipeOffset, swipeFrom, swipeSpan]);
  return (
    <TabsMenuTrigger order={order} onTabsMenu={onTabsMenu}>
      {({ onLongPress, screenReaderActions }) => {
        holdNow.current = onLongPress;
        return (
        <GestureDetector gesture={tabsPress}>
        <PressInPlace
          label="Tabs"
          value={`${count} ${count === 1 ? "tab" : "tabs"}`}
          hint="Touch and hold for recent tabs."
          longPressLabel="Recent Tabs"
          actions={[
            ...screenReaderActions,
            { name: "previousTab", label: "Previous Tab", run: () => onStep(-1) },
            { name: "nextTab", label: "Next Tab", run: () => onStep(1) },
          ]}
          onPress={pressTabs}
          onPressIn={haptics.barPress}
          onLongPress={onLongPress ? pressHeld : undefined}
          dims="glyph"
          scales={false}
          round
          style={styles.circleHit}
        >
          <BarGlass testID={testID} shape="circle" cornerRadius={capsule(floatingBarLayout.control)} incognito={tab.isPrivate} dark={dark} barShadow={chromeLayout.barCastsShadow} shown={glass?.shown} shownMs={glass?.shownMs} style={styles.circle}>
            <PullGlyphs>
              <Animated.View collapsable={false} style={foldGlyphs}>
                <PressedGlyph>
                  <Animated.View testID={`${testID}Glyphs`} pointerEvents="none" style={glyphs}>
                    <PlateInk>{(plate) => <TabCount count={count} color={plate.chrome.foreground} />}</PlateInk>
                  </Animated.View>
                </PressedGlyph>
              </Animated.View>
            </PullGlyphs>
            {ghost ? (
              <PullGhost style={styles.ghost}>
                <DeckLeadingGlyph spaces={ghostSpaces} incognito={tab.isPrivate} />
              </PullGhost>
            ) : null}
          </BarGlass>
        </PressInPlace>
        </GestureDetector>
        );
      }}
    </TabsMenuTrigger>
  );
}

const MOST_TABS_COUNTED = 99;

export const tabCountShown = (count: number) => (count > MOST_TABS_COUNTED ? `${MOST_TABS_COUNTED}+` : String(count));

function TabCount({ count, color }: { count: number; color: string }) {
  return (
    <View testID="floatingBarTabCount" style={[styles.tabCount, { borderColor: color }]}>
      <Text testID="floatingBarTabCountText" maxFontSizeMultiplier={1} numberOfLines={1} style={[styles.tabCountText, { color }]}>
        {tabCountShown(count)}
      </Text>
    </View>
  );
}

export function FloatingNavButton({
  tab,
  dark,
  testID,
  glass,
  glyphs,
  fold = null,
  ghost = false,
  canGoBack = false,
  canGoForward = false,
  expands = true,
  onBack,
  onForward,
}: ButtonProps & { canGoBack?: boolean; canGoForward?: boolean; expands?: boolean; onBack: () => void; onForward: () => void }) {
  const foldGlyphs = useFoldGlyphs(fold);
  const reduceMotion = useReduceMotion();
  const showForward = expands && canGoForward;
  const expand = useSharedValue(showForward ? 1 : 0);
  useLayoutEffect(() => {
    const target = showForward ? 1 : 0;
    expand.value = reduceMotion ? withTiming(target, { duration: tabsMotion.barCollapseReduced, reduceMotion: ReduceMotion.Never }) : withSpring(target, tabsMotion.barCollapse);
  }, [showForward, reduceMotion, expand]);
  const slotWidth = useAnimatedStyle(() => ({ width: navControlWidth(floatingBarLayout.control, expand.value) }), []);
  const forwardWidth = useAnimatedStyle(() => ({ width: navForwardWidth(floatingBarLayout.control, expand.value) }), []);
  const forwardOpacity = useAnimatedStyle(() => ({ opacity: Math.min(Math.max(expand.value, 0), 1) }), []);
  return (
    <Animated.View testID={`${testID}Slot`} collapsable={false} style={[styles.navSlot, slotWidth]}>
      <BarGlass testID={testID} shape="capsule" cornerRadius={capsule(floatingBarLayout.control)} incognito={tab.isPrivate} dark={dark} barShadow={chromeLayout.barCastsShadow} shown={glass?.shown} shownMs={glass?.shownMs} style={styles.navSurface}>
        <PullGlyphs style={styles.navRow}>
          <Animated.View collapsable={false} style={[styles.navRow, foldGlyphs]}>
            <Animated.View testID={`${testID}Glyphs`} collapsable={false} style={[styles.navRow, glyphs]}>
              <PressInPlace label="Back" disabled={!canGoBack} onPress={onBack} onPressIn={haptics.barPress} grow dims="glyph" scales={false} round style={styles.navHit}>
                <View testID={`${testID}Back`} pointerEvents="none" style={styles.navHit}>
                  <PressedGlyph>
                    <PlateInk>{(plate) => <Symbol name="chevronLeft" size={floatingBarLayout.glyph} weight="medium" color={canGoBack ? plate.chrome.foreground : plate.roles.foregroundTertiary} />}</PlateInk>
                  </PressedGlyph>
                </View>
              </PressInPlace>
              <Animated.View testID={`${testID}ForwardSlot`} collapsable={false} style={[styles.forwardSlot, forwardWidth]} pointerEvents={showForward ? "box-none" : "none"} importantForAccessibility={showForward ? "auto" : "no-hide-descendants"} accessibilityElementsHidden={!showForward}>
                <Animated.View collapsable={false} style={[styles.forwardFace, forwardOpacity]}>
                  <PressInPlace label="Forward" disabled={!showForward} onPress={onForward} onPressIn={haptics.barPress} grow dims="glyph" scales={false} round style={styles.navHit}>
                    <View testID={`${testID}Forward`} pointerEvents="none" style={styles.navHit}>
                      <PressedGlyph>
                        <PlateInk>{(plate) => <Symbol name="chevronRight" size={floatingBarLayout.glyph} weight="medium" color={plate.chrome.foreground} />}</PlateInk>
                      </PressedGlyph>
                    </View>
                  </PressInPlace>
                </Animated.View>
              </Animated.View>
            </Animated.View>
          </Animated.View>
        </PullGlyphs>
        {ghost ? (
          <PullGhost style={styles.ghost}>
            <PlusGlyph />
          </PullGhost>
        ) : null}
      </BarGlass>
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: floatingBarLayout.gap,
    paddingHorizontal: chromeLayout.barSideInset,
    height: floatingBarLayout.control,
  },
  circleHit: { width: floatingBarLayout.control, height: floatingBarLayout.control },
  navSlot: { height: floatingBarLayout.control },
  navSurface: { flex: 1, height: floatingBarLayout.control, flexDirection: "row", alignItems: "center", overflow: "hidden" },
  navRow: { flex: 1, alignSelf: "stretch", flexDirection: "row", alignItems: "center" },
  navHit: { flex: 1, height: floatingBarLayout.control, alignItems: "center", justifyContent: "center" },
  forwardSlot: { height: floatingBarLayout.control, overflow: "hidden", flexDirection: "row", alignItems: "center" },
  forwardFace: { flex: 1, alignSelf: "stretch", flexDirection: "row", alignItems: "center" },
  strip: { position: "absolute", width: floatingBarLayout.control, gap: DUO_PLUS_ABOVE - floatingBarLayout.control },
  squeezes: { overflow: "hidden" },
  addressFade: { flex: 1, alignSelf: "stretch", flexDirection: "row" },
  addressStack: { flex: 1, flexDirection: "row" },
  menuGlyph: { alignItems: "center", justifyContent: "center" },
  menuLock: { position: "absolute", top: 0, bottom: 0, left: 0, right: 0 },
  circle: { width: floatingBarLayout.control, height: floatingBarLayout.control, alignItems: "center", justifyContent: "center" },
  addressSlot: { flex: 1, height: floatingBarLayout.control },
  address: { flex: 1, height: floatingBarLayout.control, flexDirection: "row", alignItems: "center" },
  addressRow: { flex: 1, alignSelf: "stretch", flexDirection: "row", alignItems: "center" },
  addressHit: { flex: 1, height: floatingBarLayout.control, flexDirection: "row", alignItems: "center", justifyContent: "center", gap: floatingBarLayout.addressSpacing, paddingLeft: floatingBarLayout.control },
  tabCount: { minWidth: floatingBarLayout.tabCount, height: floatingBarLayout.tabCount, paddingHorizontal: 3, borderWidth: floatingBarLayout.tabCountStroke, borderRadius: floatingBarLayout.tabCountCorner, alignItems: "center", justifyContent: "center" },
  tabCountText: { fontSize: floatingBarLayout.tabCountText, fontWeight: "600", fontVariant: ["tabular-nums"], textAlign: "center" },
  menu: { width: floatingBarLayout.control, height: floatingBarLayout.control, alignItems: "center", justifyContent: "center" },
  ghost: { alignItems: "center", justifyContent: "center" },
  ghostRow: { flexDirection: "row", alignItems: "center" },
  ghostEnd: { flexDirection: "row", alignItems: "center", justifyContent: "flex-end" },
  ghostSlot: { width: floatingBarLayout.control, height: floatingBarLayout.control, alignItems: "center", justifyContent: "center" },
});
