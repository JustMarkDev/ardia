import { useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { Animated, Easing, Platform, PlatformColor, StyleSheet, useWindowDimensions, View, type ScrollViewInstance } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { BottomSheet, Button, ConfirmationDialog, Group, Host, NavigationStack, RNHostView, Text, Toolbar, ToolbarItem, VStack, ZStack } from "@expo/ui/swift-ui";
import { accessibilityHidden, animation, Animation, background, disabled, ignoreSafeArea, offset, opacity, presentationBackground, presentationDetents, presentationDragIndicator, type PresentationDetent } from "@expo/ui/swift-ui/modifiers";
import { askTranslation, closeMenuSubpageFromNative, confirmTranslation, isCurrentShowing, pageMenuHostGone, pageMenuPresentation, releaseTranslationAsk, type MenuPresentation } from "../../state/page/actions";
import { usePageUi } from "../../state/page/store";
import { useMenuModel, useMenuOpen, useMenuOpening, useMenuPage, usePageQuiet, useTranslationAsk } from "../../state/page/hooks";
import { markMenuPhase } from "../../state/page/menuTiming";
import { concentricRadius, menuLayout, modifierList, navigationBarHidden, pageMenuMotion, settingsUIAvailable, useReduceMotion, tabsLayout } from "../ui";
import { screenCornerRadius } from "../../state/app/displayCorner";
import { pageMenuCards } from "./pageMenuTokens";
import type { Design } from "../../lib/design";
import { PageMenuWords, usePageMenuInk } from "./PageMenuWords";
import { SystemSitePage } from "./SystemSitePage";

const contentLaidOut = () => markMenuPhase("laidOut");
const presentationIgnored = () => undefined;
const UNMEASURED_DETENTS: PresentationDetent[] = ["medium", "large"];

let lastMenuHeight: number | null = null;

export const menuDetents = (height: number | null, bottomInset = 0): PresentationDetent[] => (height ? [{ height: Math.max(1, height - Math.max(0, Math.round(bottomInset))) }] : UNMEASURED_DETENTS);

export const usesSystemPageMenu = (design: Design) => design === "redesigned" && Platform.OS === "ios" && settingsUIAvailable();

export function SystemPageMenuHost({ tabId }: { tabId: string }) {
  const open = useMenuOpen();
  const [armed, setArmed] = useState(open);
  const quiet = usePageQuiet(tabId, armed);
  if (!armed && (open || quiet)) setArmed(true);
  const shownToken = useRef<number | null>(null);
  useEffect(() => () => pageMenuHostGone(shownToken.current), []);
  if (!armed && !open) return null;
  return <SystemPageMenu tabId={tabId} open={open} shownToken={shownToken} onPresentation={pageMenuPresentation} />;
}

type SystemPageMenuProps = { tabId: string; open: boolean; shownToken?: RefObject<number | null>; onPresentation: (presentation: MenuPresentation) => void };

export function SystemPageMenu({ tabId, open, shownToken, onPresentation }: SystemPageMenuProps) {
  const scroll = useRef<ScrollViewInstance | null>(null);
  const token = useMenuOpening();
  useLayoutEffect(() => {
    if (open) markMenuPhase("rendered");
  }, [open]);
  const presentation = (event: MenuPresentation) => {
    if (event.phase === "appear" && shownToken && event.token > 0) shownToken.current = event.token;
    if (event.phase === "dismiss" && isCurrentShowing(event.token) && !usePageUi.getState().menuOpen) scroll.current?.scrollTo({ y: 0, animated: false });
    onPresentation(event);
  };
  return (
    <Host testID="systemPageMenuSheet" style={styles.anchor} pointerEvents="none">
      <BottomSheet isPresented={open} keepsContentMounted presentationToken={token} onIsPresentedChange={presentationIgnored} onPresentation={presentation}>
        <SystemPageMenuContent tabId={tabId} scroll={scroll} token={token} />
      </BottomSheet>
    </Host>
  );
}

function MenuDetents({ siteOpen, menuHeight, children, site }: { siteOpen: boolean; menuHeight: number | null; children: ReactNode; site: ReactNode }) {
  const reduceMotion = useReduceMotion();
  const [amount, setAmount] = useState(0);
  const [progress] = useState(() => new Animated.Value(0));
  const lastTarget = useRef(0);
  useLayoutEffect(() => {
    const target = siteOpen ? 1 : 0;
    if (lastTarget.current === target && !reduceMotion) return;
    lastTarget.current = target;
    if (reduceMotion) {
      progress.setValue(target);
      setAmount(target);
      return;
    }
    const listener = progress.addListener(({ value }) => setAmount(value));
    const resize = Animated.timing(progress, { toValue: target, duration: pageMenuMotion.siteSeconds * 1000, easing: Easing.inOut(Easing.quad), useNativeDriver: false });
    resize.start();
    return () => {
      resize.stop();
      progress.removeListener(listener);
    };
  }, [siteOpen, progress, reduceMotion]);
  const { top, bottom } = useSafeAreaInsets();
  const { width, height: windowHeight } = useWindowDimensions();
  const [expanded, setExpanded] = useState(false);
  const large = expanded || width > windowHeight;
  const siteHeight = large ? windowHeight - top : windowHeight * MEDIUM_DETENT_SHARE + bottom;
  const ink = usePageMenuInk();
  const height = menuHeight === null ? null : menuHeight + (siteHeight - menuHeight) * amount;
  const detents = amount === 1 ? SITE_PAGE_DETENTS : menuDetents(height, bottom);
  const selection = amount === 1 && large ? "large" : detents[0];
  const onSelectionChange = (value: PresentationDetent) => {
    if (siteOpen && amount === 1 && (value === "medium" || value === "large")) setExpanded(value === "large");
  };
  const layer = (visible: boolean, shift: number) => [
    opacity(visible ? 1 : 0),
    offset({ y: visible || reduceMotion ? 0 : shift }),
    animation(Animation.easeOut({ duration: visible ? pageMenuMotion.siteSeconds : pageMenuMotion.siteFadeOut }), visible),
    disabled(!visible),
    accessibilityHidden(!visible),
  ];
  return (
    <Group modifiers={[presentationDetents(detents, { selection, onSelectionChange }), presentationDragIndicator("hidden"), presentationBackground(ink.solid)]}>
      <ZStack modifiers={[background(PlatformColor("systemGroupedBackground"))]}>
        <NavigationStack modifiers={layer(!siteOpen, -pageMenuMotion.siteShift)}>{children}</NavigationStack>
        <NavigationStack modifiers={layer(siteOpen, pageMenuMotion.siteShift)}>{site}</NavigationStack>
      </ZStack>
    </Group>
  );
}

function SystemPageMenuContent({ tabId, scroll, token }: { tabId: string; token: number; scroll: RefObject<ScrollViewInstance | null> }) {
  const siteOpen = useMenuPage() === "siteSettings";
  const [menuHeight, setMenuHeight] = useState(lastMenuHeight);
  const insets = useSafeAreaInsets();
  const windowHeight = useWindowDimensions().height;
  const outgrowsWindow = menuHeight !== null && menuHeight > windowHeight - insets.top - insets.bottom;
  const measured = (height: number) => {
    if (height <= 0) return;
    const fitted = Math.ceil(height);
    lastMenuHeight = fitted;
    setMenuHeight((now) => (now === fitted ? now : fitted));
  };
  const site = (
    <Toolbar>
      <SystemSitePage token={token} />
      <Toolbar.Content>
        <ToolbarItem placement="topBarLeading">
          <Button label={SITE_BACK.label} systemImage={SITE_BACK.systemImage} onPress={() => closeMenuSubpageFromNative(token)} />
        </ToolbarItem>
      </Toolbar.Content>
    </Toolbar>
  );
  return (
    <MenuDetents key={token} siteOpen={siteOpen} menuHeight={menuHeight} site={site}>
      <PageMenuSheetWords tabId={tabId} scroll={scroll} sideInset={Math.max(insets.left, insets.right)} clearsBottomInset={outgrowsWindow} onContentHeight={measured} />
    </MenuDetents>
  );
}

const SCREEN_BOTTOM_RADIUS = Math.max(menuLayout.sheetRadius, screenCornerRadius(tabsLayout.displayCornerRadius));
const FLOATING_SHEET_INSET = 8;
const SITE_PAGE_DETENTS: PresentationDetent[] = ["medium", "large"];
const MEDIUM_DETENT_SHARE = 0.5;
const SITE_BACK = { label: "Back", systemImage: "chevron.left" } as const;
export const SYSTEM_MENU_EDGES = { top: concentricRadius(menuLayout.sheetRadius, pageMenuCards.padding), bottom: concentricRadius(concentricRadius(SCREEN_BOTTOM_RADIUS, FLOATING_SHEET_INSET), pageMenuCards.padding) } as const;

type PageMenuSheetWordsProps = { tabId: string; scroll: RefObject<ScrollViewInstance | null>; sideInset: number; clearsBottomInset: boolean; onContentHeight: (height: number) => void };

function PageMenuSheetWords({ tabId, scroll, sideInset, clearsBottomInset, onContentHeight }: PageMenuSheetWordsProps) {
  const ink = usePageMenuInk();
  const model = useMenuModel(tabId);
  const ask = useTranslationAsk();
  return (
    <ConfirmationDialog title="Translate with Google?" isPresented={ask !== null} onIsPresentedChange={(presented) => (presented ? undefined : releaseTranslationAsk(ask))} titleVisibility="visible">
      <ConfirmationDialog.Trigger>
        <VStack spacing={0} modifiers={modifierList(ignoreSafeArea({ edges: "horizontal" }), clearsBottomInset ? null : ignoreSafeArea({ edges: "bottom" }), navigationBarHidden(true))}>
          <RNHostView>
            <View testID="systemPageMenuFill" style={[styles.fill, { backgroundColor: ink.solid, paddingHorizontal: sideInset }]} onLayout={contentLaidOut}>
              <PageMenuWords tabId={tabId} model={model} onTranslate={askTranslation} nativeControls scrollRef={scroll} onContentHeight={onContentHeight} edges={SYSTEM_MENU_EDGES} />
            </View>
          </RNHostView>
        </VStack>
      </ConfirmationDialog.Trigger>
      <ConfirmationDialog.Actions>
        <Button label="Translate" onPress={() => confirmTranslation(ask)} />
      </ConfirmationDialog.Actions>
      <ConfirmationDialog.Message>
        <Text>Google will see this page’s address.</Text>
      </ConfirmationDialog.Message>
    </ConfirmationDialog>
  );
}

const styles = StyleSheet.create({
  anchor: { position: "absolute", width: 0, height: 0 },
  fill: { flex: 1 },
});
