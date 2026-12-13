import { countUsage } from "../../state/telemetry/telemetry";
import { usePageInsecure } from "../../state/browse/hooks";
import { Activity, memo, useCallback, useEffect, useLayoutEffect, useState, type ReactNode } from "react";
import { Platform, Pressable, ScrollView, StyleSheet, Text, useWindowDimensions, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Animated, { FadeIn, FadeOut, LayoutAnimationConfig, ReduceMotion, useAnimatedScrollHandler, useAnimatedStyle, useSharedValue, type SharedValue } from "react-native-reanimated";
import { copy } from "../../lib/platformCopy";
import { actionWords, blockingWords } from "../../lib/sharedWords";
import type { MaterialScheme } from "@ardia/phone-native/src/materialSchemes.ts";
import type { Design } from "../../lib/design";
import {
  addCurrentToHomeScreen,
  canAddPagesToHomeScreen,
  canPrintPages,
  canSummarizePages,
  printCurrentPage,
  closeMenuSubpage,
  closePageMenu,
  copyCurrentLink,
  editDockedPageQuery,
  editPageQuery,
  menuBack,
  menuForward,
  menuReload,
  menuStop,
  openCurrentInApp,
  openInDefaultBrowser,
  pinCurrentToMac,
  sendCurrentTab,
  openSiteSettings,
  pageMenuPresentation,
  releaseTranslationAsk,
  type MenuPresentation,
  pageMenuHidden,
  setBlockersOn,
  shareCurrentPage,
  showFind,
  showDockedFind,
  showReader,
  summarizeCurrentPage,
  askTranslation,
  cancelTranslationAsk,
  confirmTranslation,
} from "../../state/page/actions";
import { menuSwitchHint, type MenuModel, type MenuSwitch } from "../../state/page/pageMenu";
import { useMenuDocked, useMenuModel, useMenuOpen, useMenuOpening, useMenuPage, usePageQuiet, useTitleFeedback, useTranslationAsk } from "../../state/page/hooks";
import { endMenuTiming, markMenuPhase } from "../../state/page/menuTiming";
import { pageUi, type MenuPage } from "../../state/page/store";
import { ThisSiteSections } from "../settings/ThisSite";
import { useIsPinned, useSendTargets } from "../../state/sync/hooks";
import { useSearchFromDockedMenu, useSearchOpen, useSearchSession } from "../../state/search/hooks";
import { cancelSearch } from "../../state/browse/store";
import { useTab } from "../../state/tabs/hooks";
import type { BrowserTab } from "../../state/tabs/tabModels";
import { concentricRadius, ConfirmDialog, FloatingMenu, font, iconRoles, MaterialIconButton, menuLayout, PressInPlace, shape, Sheet, smoothCorners, space, stroke, Symbol, tabsMotion, ToggleRow as SharedToggleRow, useDesign, usePressStyle, useTheme, type SymbolName } from "../ui";
import { MaterialPageMenu, MaterialPageMenuItems, MaterialSiteSettingsContent, MaterialSiteSettingsHeader } from "./MaterialPageMenu";
import { countSearchExpansion, MaterialSearchField, MaterialSearchResults, useMaterialSheetSearch } from "../search/MaterialSearchView";
import { barAddress } from "./FloatingBar";
import { PageMenuWords, usePageMenuInk } from "./PageMenuWords";
import { useMenuToneCoverage, type MenuToneCoverage } from "./pageMenuTone";
import { AddressButton, useMenuAddress } from "./pageMenuAddress";
import { classicPageMenu, pageMenuCards } from "./pageMenuTokens";
import { SystemPageMenu, usesSystemPageMenu } from "./SystemPageMenu";
import { MaterialAddressContent } from "../ui/MaterialBottomBar";
import { FABRIC_CATCH_UP_PING_MS } from "../ui/FabricCatchUp";
import { useMaterialTheme } from "../ui/materialTheme";
import { MaterialSheet, useMaterialRipple } from "../ui/MaterialSurfaces";
import { materialBottomBar, materialShape, materialSize, materialType } from "../ui/materialTokens";
import { syncOffered } from "../../state/sync/offer";
import { usePageSummariesEnabled } from "../../state/pageSummary/enabled";
import { fillCurrentPassword, usePasswordFillOffered } from "../../state/page/passwords";

const PAGE_MENU_LIST_HEIGHT_RATIO = 0.52;
const countPageMenuExpansion = () => countUsage("site_settings_sheet_expanded");
const menuArrived = () => markMenuPhase("appeared");
const MENU_CATCH_UP_PING_MS = Platform.OS === "android" ? FABRIC_CATCH_UP_PING_MS : undefined;
const FLOATING_MENU = Platform.OS === "android";

type PageMenuProps = { tabId: string; open: boolean; onHidden: (showing: number) => void; onToneCoverage?: MenuToneCoverage };

export const usesWarmPageMenu = (design: Design, systemMenu: boolean) => design === "redesigned" && !systemMenu;

export const WarmPageMenuHost = memo(function WarmPageMenuHost({ tabId, onToneCoverage }: { tabId: string; onToneCoverage?: MenuToneCoverage }) {
  const open = useMenuOpen();
  const [armed, setArmed] = useState(open);
  const quiet = usePageQuiet(tabId, armed);
  if (!armed && (open || quiet)) setArmed(true);
  return armed ? <ArmedPageMenu tabId={tabId} open={open} onToneCoverage={onToneCoverage} /> : null;
});

function ArmedPageMenu({ tabId, open, onToneCoverage }: { tabId: string; open: boolean; onToneCoverage?: MenuToneCoverage }) {
  const opening = useMenuOpening();
  const [showing, setShowing] = useState<number | null>(open ? opening : null);
  if (open && showing !== opening) setShowing(opening);
  const hidden = useCallback((gone: number) => setShowing((now) => (now === gone ? null : now)), []);
  const live = open || showing !== null;
  const model = useMenuModel(tabId, live);
  return (
    <Activity mode={live ? "visible" : "hidden"}>
      <DrawnPageMenu tabId={tabId} model={model} open={open} onHidden={hidden} onToneCoverage={onToneCoverage} />
    </Activity>
  );
}

export function PageMenu(props: PageMenuProps) {
  if (usesSystemPageMenu(useDesign())) return <SystemPageMenu tabId={props.tabId} open={props.open} onPresentation={(event) => presentSystemPageMenu(event, props.onHidden)} />;
  return <ColdPageMenu {...props} />;
}

function ColdPageMenu(props: PageMenuProps) {
  return <DrawnPageMenu {...props} model={useMenuModel(props.tabId)} />;
}

function presentSystemPageMenu(event: MenuPresentation, onHidden: (showing: number) => void) {
  pageMenuPresentation(event);
  if (event.phase === "dismiss") onHidden(event.token);
}

function DrawnPageMenu({ tabId, model, open, onHidden, onToneCoverage }: PageMenuProps & { model: MenuModel }) {
  const opening = useMenuOpening();
  useLayoutEffect(() => {
    if (open) markMenuPhase("rendered");
  }, [open, opening]);
  const ask = useTranslationAsk();
  const tab = useTab(tabId);
  const isPrivate = tab?.isPrivate ?? false;
  const translate = askTranslation;
  const page = useMenuPage();
  const docked = useMenuDocked();
  const design = useDesign();
  const redesigned = design === "redesigned";
  const ink = usePageMenuInk();
  const toneHidden = useMenuToneCoverage(open, design === "material" && docked ? undefined : onToneCoverage);
  const hidden = () => {
    toneHidden();
    onHidden(opening);
    pageMenuHidden(opening);
    if (!pageUi().menuOpen && pageUi().menuOpening === opening) endMenuTiming();
  };
  const confirmation = ask ? (
    <ConfirmDialog
      confirmation={{ title: "Translate with Google?", message: "Google will see this page’s address.", action: "Translate", destructive: false, run: () => confirmTranslation(ask) }}
      onClose={() => releaseTranslationAsk(ask)}
    />
  ) : null;
  const tappedAway = isPrivate ? undefined : () => countUsage("page_menu_tapped_away");
  const [wordsHeight, setWordsHeight] = useState<number | null>(null);
  const [siteHeight, setSiteHeight] = useState<number | null>(null);
  if (design === "material" && docked) {
    return <DockedPageMenu tabId={tabId} tab={tab} model={model} page={page} open={open} onHidden={hidden} onTranslate={translate} onToneCoverage={onToneCoverage}>{confirmation}</DockedPageMenu>;
  }
  if (redesigned) {
    const fittedHeight = page === "siteSettings" ? (siteHeight ?? wordsHeight) : wordsHeight;
    const hiddenOnMain = () => {
      hidden();
      if (!pageUi().menuOpen && pageUi().menuOpening === opening && pageUi().menuPage !== "main") closeMenuSubpage();
    };
    return (
      <Sheet open={open} onDismiss={closePageMenu} onHidden={hiddenOnMain} onShown={menuArrived} fill={ink.solid} onTapAway={tappedAway} grabber floating={FLOATING_MENU} halfOpen={FLOATING_MENU && page === "siteSettings"} catchUpPingMs={MENU_CATCH_UP_PING_MS} contentHeight={fittedHeight ?? undefined}>
        {confirmation}
        <LayoutAnimationConfig skipEntering>
          <Animated.View key={page} entering={FadeIn.duration(tabsMotion.surfaceFade).reduceMotion(ReduceMotion.Never)} exiting={FadeOut.duration(tabsMotion.surfaceFade).reduceMotion(ReduceMotion.Never)} style={styles.subpageSwap}>
            {page === "siteSettings" ? <MenuSiteSettings onContentHeight={setSiteHeight} /> : <PageMenuWords tabId={tabId} model={model} onTranslate={translate} showing={opening} edges={SHEET_MENU_EDGES} onContentHeight={setWordsHeight} />}
          </Animated.View>
        </LayoutAnimationConfig>
      </Sheet>
    );
  }
  return (
    <Sheet open={open} onDismiss={closePageMenu} onBack={design === "material" && page === "siteSettings" ? closeMenuSubpage : undefined} onHidden={hidden} onTapAway={tappedAway}>
      {confirmation}
      {design === "material" ? (
        <MaterialPageMenu tabId={tabId} model={model} page={page} onTranslate={translate} />
      ) : (
        <LayoutAnimationConfig skipEntering>
          <Animated.View key={page} entering={FadeIn.duration(tabsMotion.surfaceFade).reduceMotion(ReduceMotion.Never)} exiting={FadeOut.duration(tabsMotion.surfaceFade).reduceMotion(ReduceMotion.Never)}>
            {page === "siteSettings" ? <MenuSiteSettings /> : <MenuMain tabId={tabId} model={model} onTranslate={translate} />}
          </Animated.View>
        </LayoutAnimationConfig>
      )}
    </Sheet>
  );
}

const SHEET_MENU_EDGES = { top: concentricRadius(menuLayout.sheetRadius, pageMenuCards.padding), bottom: pageMenuCards.groupRadius } as const;

function DockedPageMenu({ tabId, tab, model, page, open, onHidden, onTranslate, onToneCoverage, children }: { tabId: string; tab: BrowserTab | null; model: MenuModel; page: MenuPage; open: boolean; onHidden: () => void; onTranslate: () => void; onToneCoverage?: MenuToneCoverage; children: ReactNode }) {
  const { height } = useWindowDimensions();
  const { top, bottom } = useSafeAreaInsets();
  const { scheme: sheetScheme, dark: sheetDark } = useMaterialTheme();
  const { scheme } = useMaterialTheme(tab?.isPrivate);
  const lightIncognitoBar = !sheetDark && Boolean(tab?.isPrivate);
  const scrollY = useSharedValue(0);
  const searchOpen = useSearchOpen();
  const searchFromMenu = useSearchFromDockedMenu();
  const session = useSearchSession();
  const startsSearch = Platform.OS === "android" && searchFromMenu && searchOpen;
  const [keepsSearch, setKeepsSearch] = useState(false);
  const searching = startsSearch || (!open && keepsSearch && searchFromMenu);
  const search = useMaterialSheetSearch(searching);
  const sheetOpen = searching ? searchOpen : open;
  const toneHidden = useMenuToneCoverage(sheetOpen, onToneCoverage);
  const hidden = () => {
    toneHidden();
    onHidden();
  };
  useEffect(() => {
    if (startsSearch || open) setKeepsSearch(startsSearch);
  }, [startsSearch, open]);
  useEffect(() => {
    scrollY.value = 0;
  }, [page, searching, scrollY]);
  const onScroll = useAnimatedScrollHandler((event) => {
    scrollY.value = event.contentOffset.y;
  });
  const listHeight = Math.max(0, (height - top - bottom) * PAGE_MENU_LIST_HEIGHT_RATIO);
  const addressHeight = tab ? materialBottomBar.field + materialBottomBar.inset : 0;
  const compactMaxHeight = !searching && page === "main" ? height : listHeight + materialSize.touchTarget + addressHeight + bottom;
  const [mainItemsHeight, setMainItemsHeight] = useState<number | null>(null);
  const fitHeight = !searching && page !== "siteSettings" && mainItemsHeight !== null ? mainItemsHeight + materialSize.touchTarget + addressHeight + bottom : undefined;
  return (
    <MaterialSheet
      open={sheetOpen}
      onDismiss={searching ? cancelSearch : closePageMenu}
      onBack={!searching && page === "siteSettings" ? closeMenuSubpage : undefined}
      onHidden={hidden}
      search={searching ? search : undefined}
      expandableList={{ scrollY, compactMaxHeight, fitHeight, onExpand: searching ? countSearchExpansion : tab?.isPrivate ? undefined : countPageMenuExpansion }}
      dockedBar={tab ? (spread) => searching ? <MaterialSearchField key={session} open={searchOpen} dockedMenu spread={spread} /> : <DockedMainPageMenuBar tab={tab} model={model} spread={spread} /> : undefined}
      dockedBarReserved={searching || page !== "siteSettings"}
      dockedBarColor={!searching && page !== "siteSettings" ? (lightIncognitoBar ? sheetScheme.surfaceContainerLow : scheme.surfaceContainerHigh) : undefined}
    >
      {children}
      {searching ? <MaterialSearchResults key={session} scrollY={scrollY} /> : page === "siteSettings" ? (
        <>
          <MaterialSiteSettingsHeader onBack={closeMenuSubpage} />
          <Animated.ScrollView key="siteSettings" testID="dockedPageMenuSiteSettings" onScroll={onScroll} scrollEventThrottle={16} keyboardShouldPersistTaps="handled" contentContainerStyle={styles.dockedMenuItems} bounces={false}>
            <MaterialSiteSettingsContent />
          </Animated.ScrollView>
        </>
      ) : (
        <Animated.ScrollView key="main" testID="dockedPageMenuList" onScroll={onScroll} scrollEventThrottle={16} keyboardShouldPersistTaps="handled" contentContainerStyle={styles.dockedMenuItems} bounces={false} onContentSizeChange={(_width, itemsHeight) => setMainItemsHeight(itemsHeight)}>
          <MaterialPageMenuItems tabId={tabId} model={model} onTranslate={onTranslate} onFind={showDockedFind} />
        </Animated.ScrollView>
      )}
    </MaterialSheet>
  );
}

const DOCKED_BUTTON = materialSize.iconButton;

function DockedMainPageMenuBar({ tab, model, spread }: { tab: BrowserTab; model: MenuModel; spread: SharedValue<number> }) {
  const { scheme: sheetScheme, dark: sheetDark } = useMaterialTheme();
  const { scheme: tabScheme } = useMaterialTheme(tab.isPrivate);
  const scheme = !sheetDark && tab.isPrivate ? sheetScheme : tabScheme;
  const ripple = useMaterialRipple(true);
  const insecure = usePageInsecure(tab.id, tab.url);
  const address = barAddress(tab, insecure);
  const title = useMenuAddress(tab.id);
  const feedback = useTitleFeedback();
  const pinned = useIsPinned(tab.id);
  const labelColor = scheme.onSurface;
  const iconColor = scheme.onSurfaceVariant;
  const barStyle = useAnimatedStyle(() => ({ paddingLeft: 4 * spread.value }));
  const navWidth = useAnimatedStyle(() => ({ width: DOCKED_BUTTON * 2 * spread.value }));
  const pinWidth = useAnimatedStyle(() => ({ width: DOCKED_BUTTON * spread.value }));
  const spreadShown = useAnimatedStyle(() => ({ opacity: Math.max(0, 2 * spread.value - 1) }));
  const reloadSlotStyle = useAnimatedStyle(() => ({ width: materialSize.touchTarget - (materialSize.touchTarget - DOCKED_BUTTON) * spread.value }));
  const expandedStyle = useAnimatedStyle(() => ({ opacity: Math.max(0, 2 * spread.value - 1) }));
  const collapsedStyle = useAnimatedStyle(() => ({ opacity: Math.max(0, 1 - 2 * spread.value) }));
  const reloadStyle = useAnimatedStyle(() => ({ opacity: Math.max(0, 2 * spread.value - 1) }));
  const dotsStyle = useAnimatedStyle(() => ({ opacity: Math.max(0, 1 - 2 * spread.value) }));
  return (
    <Animated.View testID="dockedPageMenuBar" style={[styles.siteAddressBar, barStyle]}>
      <Animated.View pointerEvents="none" importantForAccessibility="no-hide-descendants" style={[styles.siteAddressContent, collapsedStyle]}>
        <MaterialAddressContent address={address} scheme={scheme} testID="siteSettingsAddressHost" />
      </Animated.View>
      <Animated.View testID="dockedPageMenuHistory" style={[styles.siteNavGroup, navWidth, spreadShown]}>
        <DockedMenuButton id="siteSettingsBack" label="Back" icon="chevronLeft" scheme={scheme} enabled={model.back} onPress={menuBack} />
        <DockedMenuButton id="siteSettingsForward" label="Forward" icon="chevronRight" scheme={scheme} enabled={model.forward} onPress={menuForward} />
      </Animated.View>
      <View style={styles.dockedTitleSlot}>
        <Animated.View testID="dockedPageMenuTitleSlot" style={[StyleSheet.absoluteFill, expandedStyle]}>
          <AddressButton testID="dockedPageMenuTitle" label={address.isPrivate ? `${feedback ?? title}, Incognito` : feedback ?? title} hint="Edits the search" ripple={ripple} onPress={Platform.OS === "android" ? editDockedPageQuery : editPageQuery} style={styles.dockedTitleButton} lineHeight={feedback ? materialType.bodyLarge.lineHeight : materialType.bodyMedium.lineHeight} lines={pageMenuCards.dockedAddressLines} leading={address.isPrivate ? <Symbol name="eyes" size={materialSize.icon} color={iconColor} /> : undefined}>
            <Text numberOfLines={1} ellipsizeMode="tail" style={[feedback ? materialType.bodyLarge : materialType.bodyMedium, styles.centered, { color: feedback && !address.isPrivate ? scheme.primary : labelColor }]}>{feedback ?? title}</Text>
          </AddressButton>
        </Animated.View>
      </View>
      {syncOffered() ? (
        <Animated.View style={[styles.siteNavSlot, styles.siteHiddenNav, pinWidth, spreadShown]}>
          <DockedMenuButton id="dockedPageMenuPin" label={pinned ? "Pinned to Mac" : "Pin to Mac"} icon={pinned ? "starFill" : "star"} scheme={scheme} enabled={model.isWebPage && !tab.isPrivate} selected={pinned} onPress={pinCurrentToMac} />
        </Animated.View>
      ) : null}
      <Animated.View style={[styles.siteNavSlot, reloadSlotStyle]}>
        <Animated.View pointerEvents="none" importantForAccessibility="no-hide-descendants" style={[styles.siteAddressDots, dotsStyle]}>
          <Symbol name="ellipsis" size={20} color={iconColor} />
        </Animated.View>
        <Animated.View style={reloadStyle}>
          {model.reload === "stop" ? (
            <DockedMenuButton id="dockedPageMenuReload" label={actionWords.stopLoading} icon={iconRoles.stopLoading} scheme={scheme} enabled onPress={menuStop} />
          ) : (
            <DockedMenuButton id="dockedPageMenuReload" label={actionWords.reload} icon={iconRoles.reload} scheme={scheme} enabled={model.reloadEnabled} onPress={menuReload} />
          )}
        </Animated.View>
      </Animated.View>
    </Animated.View>
  );
}

function DockedMenuButton({ id, label, icon, scheme, enabled, selected, onPress }: { id: string; label: string; icon: SymbolName; scheme: MaterialScheme; enabled: boolean; selected?: boolean; onPress: () => void }) {
  return <MaterialIconButton testID={id} label={label} icon={icon} scheme={scheme} size="narrow" enabled={enabled} selected={selected} onPress={onPress} />;
}

function MenuMain({ tabId, model, onTranslate }: { tabId: string; model: MenuModel; onTranslate: () => void }) {
  const { fontScale } = useWindowDimensions();
  const large = fontScale >= copy().menuLargeTextScale;
  const offersSummary = usePageSummariesEnabled() && canSummarizePages();
  const isPrivate = useTab(tabId)?.isPrivate ?? false;
  const addsToHomeScreen = model.isWebPage && !isPrivate && canAddPagesToHomeScreen();
  const offersPasswords = usePasswordFillOffered(tabId);
  const tools = offersSummary || model.pageRows || addsToHomeScreen;
  return (
    <ScrollView contentContainerStyle={styles.column} bounces={false}>
      <NavigationCapsule tabId={tabId} />
      {large ? (
        <Group>
          <Row icon="docPlaintext" title="Reader" enabled={model.tiles} onPress={showReader} />
          <Row icon={iconRoles.copyLink} title={actionWords.copyLink} enabled={model.tiles} onPress={copyCurrentLink} />
          <Row icon={iconRoles.share} title={actionWords.share} enabled={model.tiles} divider={false} onPress={shareCurrentPage} />
        </Group>
      ) : (
        <View style={styles.tiles}>
          <Tile icon="docPlaintext" title="Reader" enabled={model.tiles} onPress={showReader} />
          <Tile icon={iconRoles.copyLink} title={actionWords.copyLink} enabled={model.tiles} onPress={copyCurrentLink} />
          <Tile icon={iconRoles.share} title={actionWords.share} enabled={model.tiles} onPress={shareCurrentPage} />
        </View>
      )}
      <Group>
        <Row icon="textMagnifyingglass" title="Find on Page" enabled={model.find} divider={offersPasswords} onPress={showFind} />
        {offersPasswords ? <Row icon="lockFill" title="Fill Password" enabled divider={false} onPress={fillCurrentPassword} /> : null}
      </Group>
      {model.pageRows ? (
        <>
          <Group>
            <ToggleRow
              which="blockers"
              icon={model.blockersEnabled ? "handRaised" : "handRaisedSlash"}
              title={blockingWords.contentBlockers}
              value={model.blockersEnabled}
              enabled={model.siteSwitches}
              detail={model.blockedCount}
              divider={model.offersOpenInApp || model.offersDefaultBrowser}
              onChange={setBlockersOn}
            />
            {model.offersOpenInApp ? (
              <Row icon="arrowUpForwardAppFill" title="Open in App" enabled divider={model.offersDefaultBrowser} onPress={openCurrentInApp} />
            ) : null}
            {model.offersDefaultBrowser ? (
              <Row icon="safariFill" title="Open in Default Browser" enabled divider={false} onPress={openInDefaultBrowser} />
            ) : null}
          </Group>
        </>
      ) : null}
      {tools ? (
        <Group>
          {offersSummary ? <Row icon="sparkles" title="Summarize Page" enabled={model.summarize} divider={model.pageRows || addsToHomeScreen} onPress={summarizeCurrentPage} /> : null}
          {model.pageRows ? <SendRow tabId={tabId} enabled={model.isWebPage} /> : null}
          {model.pageRows ? <Row icon="translate" title={model.translateTitle} enabled={model.translate} divider={canPrintPages() || addsToHomeScreen} onPress={onTranslate} /> : null}
          {model.pageRows && canPrintPages() ? <Row icon="printer" title="Print" enabled={model.print} divider={addsToHomeScreen} onPress={printCurrentPage} /> : null}
          {addsToHomeScreen ? <Row icon="addToHomeScreen" title="Add to Home screen" enabled={model.addToHomeScreen} divider={false} onPress={addCurrentToHomeScreen} /> : null}
        </Group>
      ) : null}
      {model.isWebPage ? (
        <Group>
          <Row icon="gearshape" title="Site Settings" enabled divider={false} onPress={openSiteSettings} />
        </Group>
      ) : null}
    </ScrollView>
  );
}

function MenuSiteSettings({ onContentHeight }: { onContentHeight?: (height: number) => void }) {
  const theme = useTheme();
  return (
    <ScrollView contentContainerStyle={styles.subpage} bounces={false} onContentSizeChange={onContentHeight ? (width, height) => (pageUi().menuOpen && width > pageMenuCards.padding * 2 + 1 ? onContentHeight(height) : undefined) : undefined}>
      <View style={styles.subpageBar}>
        <CapsuleButton icon="chevronLeft" label="Back" enabled onPress={closeMenuSubpage} />
        <Text accessibilityRole="header" style={[font.body, styles.subpageTitle, { color: theme.label }]} numberOfLines={1}>
          Site Settings
        </Text>
        <View style={styles.subpageBalance} />
      </View>
      <ThisSiteSections />
    </ScrollView>
  );
}


function NavigationCapsule({ tabId }: { tabId: string }) {
  const theme = useTheme();
  const model = useMenuModel(tabId);
  const title = useMenuAddress(tabId);
  const feedback = useTitleFeedback();
  const { fontScale } = useWindowDimensions();
  const below = copy().menuTitleBelowAtLargeText && fontScale > ACCESSIBILITY_TEXT;
  const shown = feedback ?? title;
  const titleButton = (
    <AddressButton testID="pageMenuTitle" label={shown} hint="Edits the search" onPress={editPageQuery} pressKind="text" style={below ? styles.titleBelow : styles.title} lineHeight={feedback ? font.body.lineHeight : font.subheadline.lineHeight} lines={feedback ? pageMenuCards.feedbackLines : below ? pageMenuCards.addressLinesBelow : pageMenuCards.addressLines}>
      <Animated.Text
        key={shown}
        entering={TITLE_IN}
        exiting={TITLE_OUT}
        style={[feedback ? font.body : font.subheadline, styles.centered, feedback ? styles.feedback : null, { color: feedback ? theme.spaceAccentInk : theme.label }]}
        numberOfLines={feedback ? pageMenuCards.feedbackLines : pageMenuCards.addressLines}
        ellipsizeMode="tail"
      >
        {shown}
      </Animated.Text>
    </AddressButton>
  );
  return (
    <>
      <View style={[styles.capsule, { backgroundColor: theme.groupFill }]}>
        <CapsuleButton icon="chevronLeft" label="Back" enabled={model.back} onPress={menuBack} />
        <CapsuleButton icon="chevronRight" label="Forward" enabled={model.forward} onPress={menuForward} />
        {below ? <View style={styles.fill} /> : titleButton}
        {syncOffered() ? <PinButton tabId={tabId} enabled={model.isWebPage} /> : null}
        {model.reload === "stop" ? (
          <CapsuleButton icon={iconRoles.stopLoading} label={actionWords.stopLoading} enabled onPress={menuStop} />
        ) : (
          <CapsuleButton icon={iconRoles.reload} label={actionWords.reload} enabled={model.reloadEnabled} onPress={menuReload} />
        )}
      </View>
      {below ? titleButton : null}
    </>
  );
}

function PinButton({ tabId, enabled }: { tabId: string; enabled: boolean }) {
  const theme = useTheme();
  const tab = useTab(tabId);
  const pinned = useIsPinned(tabId);
  const can = enabled && !tab?.isPrivate;
  return (
    <PressInPlace label={pinned ? "Pinned to Mac" : "Pin to Mac"} disabled={!can} onPress={pinCurrentToMac} style={styles.capsuleButton}>
      <Symbol name={pinned ? "starFill" : "star"} size={19} color={can ? theme.label : theme.tertiaryLabel} />
    </PressInPlace>
  );
}

function SendRow({ tabId, enabled }: { tabId: string; enabled: boolean }) {
  const devices = useSendTargets(tabId);
  const [menuAt, setMenuAt] = useState<number | null>(null);
  if (!enabled || !devices.length) return null;
  if (devices.length === 1) return <Row icon="paperplane" title={`Send to ${devices[0]!.name}`} enabled onPress={() => sendCurrentTab(devices[0]!)} />;
  return (
    <>
      <RowWithEvent icon="paperplane" title="Send to Device" onPress={(y) => setMenuAt(y)} />
      {menuAt !== null ? (
        <FloatingMenu
          items={devices.map((device) => ({ label: device.name, icon: device.kind === "mac" ? "laptop" : "iphone", onPress: () => sendCurrentTab(device) }))}
          place={{ top: menuAt, left: space.xxl, width: 250 }}
          onDismiss={() => setMenuAt(null)}
        />
      ) : null}
    </>
  );
}

function RowWithEvent({ icon, title, onPress }: { icon: SymbolName; title: string; onPress: (y: number) => void }) {
  const theme = useTheme();
  const rowStyle = usePressStyle("row", { style: styles.row });
  return (
    <View>
      <Pressable accessibilityRole="button" onPress={(event) => onPress(event.nativeEvent.pageY)} style={rowStyle}>
        <View style={styles.icon}>
          <Symbol name={icon} size={classicPageMenu.rowGlyph} color={theme.secondaryLabel} />
        </View>
        <Text style={[font.body, styles.rowTitle, { color: theme.label }]}>{title}</Text>
        <Symbol name="chevronDown" size={14} color={theme.tertiaryLabel} />
      </Pressable>
      <Divider />
    </View>
  );
}

function CapsuleButton({ icon, label, enabled, onPress }: { icon: SymbolName; label: string; enabled: boolean; onPress: () => void }) {
  const theme = useTheme();
  return (
    <PressInPlace label={label} disabled={!enabled} onPress={onPress} style={styles.capsuleButton}>
      <Symbol name={icon} size={19} color={enabled ? theme.label : theme.tertiaryLabel} />
    </PressInPlace>
  );
}

function Tile({ icon, title, enabled, onPress }: { icon: SymbolName; title: string; enabled: boolean; onPress: () => void }) {
  const theme = useTheme();
  const ink = enabled ? theme.label : theme.tertiaryLabel;
  return (
    <PressInPlace label={title} disabled={!enabled} onPress={onPress} grow style={[styles.tile, { backgroundColor: theme.groupFill }]}>
      <Symbol name={icon} size={22} color={ink} />
      <Text style={[font.footnote, styles.medium, { color: ink }]} numberOfLines={1}>
        {title}
      </Text>
    </PressInPlace>
  );
}

function Group({ children }: { children: ReactNode }) {
  const theme = useTheme();
  return <View style={[styles.group, { backgroundColor: theme.groupFill }]}>{children}</View>;
}

function Divider() {
  const theme = useTheme();
  return <View style={[styles.divider, { backgroundColor: theme.separator }]} />;
}

type RowProps = { icon: SymbolName; title: string; enabled: boolean; divider?: boolean; onPress: () => void };

function Row({ icon, title, enabled, divider = true, onPress }: RowProps) {
  const theme = useTheme();
  const rowStyle = usePressStyle("row", { style: styles.row });
  return (
    <View>
      <Pressable accessibilityRole="button" accessibilityState={{ disabled: !enabled }} disabled={!enabled} onPress={onPress} style={rowStyle}>
        <View style={styles.icon}>
          <Symbol name={icon} size={classicPageMenu.rowGlyph} color={theme.secondaryLabel} />
        </View>
        <Text style={[font.body, styles.rowTitle, { color: enabled ? theme.label : theme.tertiaryLabel }]}>{title}</Text>
      </Pressable>
      {divider ? <Divider /> : null}
    </View>
  );
}

type ToggleRowProps = { which: MenuSwitch; icon: SymbolName; title: string; value: boolean; enabled: boolean; detail?: string | null; divider?: boolean; onChange: (value: boolean) => void };

function ToggleRow({ which, icon, title, value, enabled, detail, divider = true, onChange }: ToggleRowProps) {
  const theme = useTheme();
  return (
    <View>
      <SharedToggleRow
        testID={`menuToggle:${title}`}
        press={copy().menuRowTogglesSwitch ? "row" : "knob"}
        label={detail ? `${title}, Blocked ${detail}` : title}
        hint={menuSwitchHint(which)}
        value={value}
        disabled={!enabled}
        onChange={onChange}
        style={styles.toggleRow}
      >
        <View style={styles.toggleWords}>
          <View style={styles.icon}>
            <Symbol name={icon} size={classicPageMenu.rowGlyph} color={theme.secondaryLabel} />
          </View>
          <Text style={[font.body, styles.rowTitle, { color: enabled ? theme.label : theme.tertiaryLabel }]}>{title}</Text>
          {detail ? <Text style={[font.subheadline, styles.digits, { color: theme.secondaryLabel }]}>{detail}</Text> : null}
        </View>
      </SharedToggleRow>
      {divider ? <Divider /> : null}
    </View>
  );
}

const ACCESSIBILITY_TEXT = 1.6;
const TITLE_IN = FadeIn.duration(tabsMotion.fade).reduceMotion(ReduceMotion.Never);
const TITLE_OUT = FadeOut.duration(tabsMotion.fade).reduceMotion(ReduceMotion.Never);

const styles = StyleSheet.create({
  subpageSwap: { flexShrink: 1 },
  siteAddressBar: { flex: 1, flexDirection: "row", alignItems: "center", borderRadius: materialShape.full, paddingRight: 4, overflow: "hidden" },
  dockedTitleSlot: { flex: 1, minWidth: 0, height: "100%" },
  dockedTitleButton: { flex: 1, flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 6, paddingHorizontal: 4 },
  dockedMenuItems: { paddingBottom: 16 },
  siteAddressContent: { ...StyleSheet.absoluteFill, right: materialSize.touchTarget, flexDirection: "row", alignItems: "center", gap: 8, paddingLeft: 12 },
  siteNavGroup: { width: 0, opacity: 0, flexDirection: "row", height: materialSize.touchTarget, overflow: "hidden" },
  siteHiddenNav: { width: 0, opacity: 0 },
  siteNavSlot: { width: materialSize.touchTarget, height: materialSize.touchTarget, overflow: "hidden", alignItems: "center", justifyContent: "center" },
  siteAddressDots: { ...StyleSheet.absoluteFill, alignItems: "center", justifyContent: "center", transform: [{ rotate: "90deg" }] },
  column: { padding: menuLayout.inset, gap: menuLayout.inset },
  subpage: { paddingVertical: menuLayout.inset, gap: space.l },
  subpageBar: { flexDirection: "row", alignItems: "center", paddingHorizontal: space.tight },
  subpageTitle: { flex: 1, textAlign: "center", fontWeight: "600" },
  subpageBalance: { width: 44 },
  capsule: {
    flexDirection: "row",
    alignItems: "center",
    minHeight: menuLayout.capsuleHeight,
    borderRadius: shape.card,
    ...smoothCorners,
    paddingHorizontal: space.xs,
  },
  capsuleButton: { minWidth: 44, minHeight: menuLayout.capsuleHeight, alignItems: "center", justifyContent: "center" },
  title: { flex: 1, paddingHorizontal: space.xs, paddingVertical: space.xs, justifyContent: "center", minHeight: menuLayout.capsuleHeight },
  titleBelow: { paddingHorizontal: space.l, paddingTop: space.s, justifyContent: "center" },
  fill: { flex: 1 },
  centered: { textAlign: "center" },
  feedback: { fontWeight: "600" },
  tiles: { flexDirection: "row", gap: space.s },
  tile: {
    minHeight: menuLayout.tileHeight,
    borderRadius: shape.card,
    ...smoothCorners,
    alignItems: "center",
    justifyContent: "center",
    gap: space.xs + 2,
    paddingVertical: space.m,
  },
  medium: { fontWeight: "500" },
  group: { borderRadius: shape.card, ...smoothCorners, overflow: "hidden" },
  row: { flexDirection: "row", alignItems: "center", minHeight: menuLayout.rowHeight, paddingHorizontal: space.l, gap: space.m },
  icon: { width: menuLayout.iconSlot, alignItems: "center" },
  rowTitle: { flex: 1, paddingVertical: space.s },
  divider: { height: stroke.hairline, marginLeft: space.l + menuLayout.iconSlot + space.m },
  digits: { fontVariant: ["tabular-nums"] },
  toggleRow: { minHeight: menuLayout.rowHeight, paddingHorizontal: space.l, paddingVertical: space.none, gap: space.m },
  toggleWords: { flexDirection: "row", alignItems: "center", gap: space.m },
});
