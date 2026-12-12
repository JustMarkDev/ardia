import { Children, useEffect, useState, type ReactNode, type RefObject } from "react";
import { ScrollView, StyleSheet, Text, useWindowDimensions, View, type ScrollViewInstance, type ScrollViewProps } from "react-native";
import Animated, { FadeIn, FadeOut, LayoutAnimationConfig, ReduceMotion, useAnimatedStyle, useSharedValue, withTiming } from "react-native-reanimated";
import { addressParts } from "../../lib/addressParts";
import { copy } from "../../lib/platformCopy";
import { actionWords, blockingWords } from "../../lib/sharedWords";
import {
  addCurrentToHomeScreen,
  canAddPagesToHomeScreen,
  canPrintPages,
  canSummarizePages,
  summarizeCurrentPage,
  copyCurrentLink,
  editPageQuery,
  menuBack,
  menuForward,
  menuReload,
  menuStop,
  openCurrentInApp,
  openInDefaultBrowser,
  openSiteSettings,
  pinCurrentToMac,
  printCurrentPage,
  sendCurrentTab,
  setBlockersOn,
  shareCurrentPage,
  shareOffersPrint,
  showFind,
  showReader,
  toggleMenuMore,
} from "../../state/page/actions";
import { actionColumns } from "../../state/page/menuActionColumns";
import { menuSwitchHint, type MenuModel, type MenuSwitch } from "../../state/page/pageMenu";
import { useMenuMoreShown, useTitleFeedback } from "../../state/page/hooks";
import { useIsPinned, useSendTargets } from "../../state/sync/hooks";
import { useTab } from "../../state/tabs/hooks";
import { Host, Toggle } from "@expo/ui/swift-ui";
import { accessibilityHint, disabled, labelsHidden } from "@expo/ui/swift-ui/modifiers";
import { font, iconRoles, modifierList, pageMenuLayout, pageMenuMotion, Press, PressInPlace, settingsSwitchStyle, SheetScrollView, smoothCorners, space, Symbol, ToggleRow as SharedToggleRow, useReduceMotion, useTheme, type MenuItem, type SymbolName } from "../ui";
import { useHeldSwitch } from "./heldSwitch";
import { MenuTrigger } from "../ui/MenuTrigger";
import { syncOffered } from "../../state/sync/offer";
import { usePageSummariesEnabled } from "../../state/pageSummary/enabled";
import { fillCurrentPassword, usePasswordFillOffered } from "../../state/page/passwords";
import { AddressButton, useMenuAddress } from "./pageMenuAddress";
import { pageMenuCards, pageMenuInkFrom } from "./pageMenuTokens";

export const usePageMenuInk = () => pageMenuInkFrom(useTheme());

const useAccessibilityText = () => useWindowDimensions().fontScale >= copy().menuLargeTextScale;

type Action = { icon: SymbolName; label: string; enabled: boolean; onPress: () => void };

function inRows<T>(items: T[], perRow: number): T[][] {
  const rows: T[][] = [];
  for (let at = 0; at < items.length; at += perRow) rows.push(items.slice(at, at + perRow));
  return rows;
}

function useActionColumns(labels: readonly string[]) {
  const { width, fontScale } = useWindowDimensions();
  const [measured, setMeasured] = useState<number | null>(null);
  const estimated = width - pageMenuCards.padding * 2;
  const available = measured ?? estimated;
  const columns = actionColumns(labels, available, pageMenuCards.tileGap, { fontSize: font.caption.fontSize, fontScale, advance: pageMenuCards.captionAdvance, maxLines: pageMenuCards.captionLines });
  return { columns, measure: (next: number) => (next > 0 ? setMeasured((now) => (Math.abs((now ?? estimated) - next) < 0.5 ? now : next)) : undefined) };
}

function MenuScroll({ scrollRef, showing, ...props }: ScrollViewProps & { scrollRef?: RefObject<ScrollViewInstance | null>; showing?: number }) {
  return scrollRef ? <ScrollView ref={scrollRef} bounces={false} overScrollMode="never" {...props} /> : <SheetScrollView bounces={false} overScrollMode="never" topFor={showing} {...props} />;
}

export type MenuEdges = { top: number; bottom: number };

type PageMenuWordsProps = { tabId: string; model: MenuModel; onTranslate: () => void; nativeControls?: boolean; scrollRef?: RefObject<ScrollViewInstance | null>; onContentHeight?: (height: number) => void; showing?: number; edges?: MenuEdges };

export function PageMenuWords({ tabId, model, onTranslate, nativeControls = false, scrollRef, onContentHeight, showing, edges }: PageMenuWordsProps) {
  const large = useAccessibilityText();
  const devices = useSendTargets(tabId);
  const offersSummary = usePageSummariesEnabled() && canSummarizePages();
  const isPrivate = useTab(tabId)?.isPrivate ?? false;
  const offersPasswords = usePasswordFillOffered(tabId);
  const actions: Action[] = [
    { icon: "docPlaintext", label: "Reader", enabled: model.tiles, onPress: showReader },
    { icon: "textMagnifyingglass", label: "Find on Page", enabled: model.find, onPress: showFind },
    { icon: iconRoles.copyLink, label: actionWords.copyLink, enabled: model.tiles, onPress: copyCurrentLink },
    { icon: iconRoles.share, label: actionWords.share, enabled: model.tiles, onPress: shareCurrentPage },
  ];
  const { columns, measure } = useActionColumns(actions.map((action) => action.label));
  const compact = columns === actions.length;
  const summarizes = offersSummary;
  const sends = model.isWebPage && devices.length > 0;
  const blocks = model.pageRows;
  const translates = model.pageRows;
  const prints = canPrintPages() && !shareOffersPrint();
  const addsToHomeScreen = model.isWebPage && !isPrivate && canAddPagesToHomeScreen();
  const siteSettings = model.isWebPage;
  const openInApp = model.pageRows && model.offersOpenInApp;
  const defaultBrowser = model.pageRows && model.offersDefaultBrowser;
  const moreShown = useMenuMoreShown();
  const more = summarizes || sends || translates || prints || addsToHomeScreen;
  const external = openInApp || defaultBrowser;
  const lastGroup = more ? "more" : external ? "external" : "page";
  const lastBottom = (group: typeof lastGroup) => (group === lastGroup ? edges?.bottom : undefined);
  return (
    <MenuScroll scrollRef={scrollRef} showing={showing} testID="pageMenuWords" style={styles.scroll} contentContainerStyle={[styles.column, large ? styles.largeBottom : null]} bounces={false} onContentSizeChange={onContentHeight ? (width, height) => (width > pageMenuCards.padding * 2 + 1 ? onContentHeight(height) : undefined) : undefined}>
      <NavigationBar tabId={tabId} model={model} large={large} topRadius={edges?.top} />
      <View testID="pageMenuActions" style={styles.actionRows} onLayout={(event) => measure(event.nativeEvent.layout.width)}>
        {inRows(actions, columns).map((row, index) => (
          <View key={index} testID="pageMenuActionRow" style={styles.actions}>
            {row.map((action) => (
              <ActionTile key={action.label} {...action} compact={compact} large={large} />
            ))}
          </View>
        ))}
      </View>
      <Group bottomRadius={lastBottom("page")}>
        {offersPasswords ? <Row icon="lockFill" title="Fill Password" enabled onPress={fillCurrentPassword} /> : null}
        {blocks ? (
          <ToggleRow which="blockers" icon={model.blockersEnabled ? "handRaised" : "handRaisedSlash"} title={blockingWords.contentBlockers} value={model.blockersEnabled} enabled={model.siteSwitches} detail={model.blockedCount} systemSwitch={nativeControls} onChange={setBlockersOn} />
        ) : null}
        {siteSettings ? <Row icon="gearshape" title="Site Settings" enabled pushes={nativeControls} onPress={openSiteSettings} /> : null}
      </Group>
      {external ? (
        <Group bottomRadius={lastBottom("external")}>
          {openInApp ? <Row icon="arrowUpForwardAppFill" title="Open in App" enabled onPress={openCurrentInApp} /> : null}
          {defaultBrowser ? <Row icon="arrowUpForwardAppFill" title="Open in Default Browser" enabled onPress={openInDefaultBrowser} /> : null}
        </Group>
      ) : null}
      {more ? (
        <Group
          bottomRadius={lastBottom("more")}
          after={
            <MoreRows shown={moreShown}>
              {summarizes ? <Row icon="sparkles" title="Summarize Page" enabled={model.summarize} onPress={summarizeCurrentPage} /> : null}
              {sends ? <SendRow devices={devices} /> : null}
              {translates ? <Row icon="translate" title={model.translateTitle} enabled={model.translate} onPress={onTranslate} /> : null}
              {prints ? <Row icon="printer" title="Print" enabled={model.print} onPress={printCurrentPage} /> : null}
              {addsToHomeScreen ? <Row icon="addToHomeScreen" title="Add to Home screen" enabled={model.addToHomeScreen} onPress={addCurrentToHomeScreen} /> : null}
            </MoreRows>
          }
        >
          <MoreRow shown={moreShown} />
        </Group>
      ) : null}
    </MenuScroll>
  );
}

function NavigationBar({ tabId, model, large, topRadius }: { tabId: string; model: MenuModel; large: boolean; topRadius?: number }) {
  const theme = useTheme();
  const ink = usePageMenuInk();
  const address = useMenuAddress(tabId);
  const feedback = useTitleFeedback();
  const shown = feedback ?? address;
  const titleButton = (
    <AddressButton testID="pageMenuTitle" label={shown} hint="Edits the search" onPress={editPageQuery} pressKind="text" style={large ? styles.titleBelow : styles.title} lineHeight={feedback ? font.body.lineHeight : font.subheadline.lineHeight} lines={feedback ? pageMenuCards.feedbackLines : large ? pageMenuCards.addressLinesBelow : pageMenuCards.addressLines}>
      <LayoutAnimationConfig skipEntering>
        <Animated.Text
          key={shown}
          entering={TITLE_IN}
          exiting={TITLE_OUT}
          style={[feedback ? font.body : font.subheadline, large && !feedback ? styles.leading : styles.centered, feedback ? styles.feedback : null, { color: feedback ? theme.spaceAccentInk : theme.label }]}
          numberOfLines={feedback ? pageMenuCards.feedbackLines : large ? pageMenuCards.addressLinesBelow : pageMenuCards.addressLines}
          ellipsizeMode="tail"
        >
          {feedback || large ? shown : <AddressWords address={shown} />}
        </Animated.Text>
      </LayoutAnimationConfig>
    </AddressButton>
  );
  return (
    <View testID="pageMenuCapsule" style={[styles.navigation, { backgroundColor: ink.cell }, topRadius === undefined ? null : { borderTopLeftRadius: topRadius, borderTopRightRadius: topRadius }]}>
      <View testID="pageMenuCapsuleRow" style={styles.navigationRow}>
        <BarButton icon="chevronLeft" label="Back" enabled={model.back} onPress={menuBack} />
        <BarButton icon="chevronRight" label="Forward" enabled={model.forward} onPress={menuForward} />
        {large ? <View style={styles.fill} /> : titleButton}
        {syncOffered() ? <PinButton tabId={tabId} enabled={model.isWebPage} /> : null}
        {model.reload === "stop" ? <BarButton icon={iconRoles.stopLoading} label={actionWords.stopLoading} enabled onPress={menuStop} /> : <BarButton icon={iconRoles.reload} label={actionWords.reload} enabled={model.reloadEnabled} onPress={menuReload} />}
      </View>
      {large ? <View style={[styles.navigationDivider, { backgroundColor: ink.separator }]} /> : null}
      {large ? titleButton : null}
    </View>
  );
}

function AddressWords({ address }: { address: string }) {
  const theme = useTheme();
  const { host, tail } = addressParts(address);
  return (
    <>
      <Text style={styles.host}>{host}</Text>
      {tail ? <Text style={{ color: theme.secondaryLabel }}>{tail}</Text> : null}
    </>
  );
}

function PinButton({ tabId, enabled }: { tabId: string; enabled: boolean }) {
  const tab = useTab(tabId);
  const pinned = useIsPinned(tabId);
  return <BarButton icon={pinned ? "starFill" : "star"} label={pinned ? "Pinned to Mac" : "Pin to Mac"} enabled={enabled && !tab?.isPrivate} onPress={pinCurrentToMac} />;
}

function BarButton({ icon, label, enabled, onPress }: { icon: SymbolName; label: string; enabled: boolean; onPress: () => void }) {
  const theme = useTheme();
  return (
    <PressInPlace label={label} disabled={!enabled} onPress={onPress} style={styles.barButton}>
      <Symbol name={icon} size={pageMenuCards.barGlyph} color={enabled ? theme.label : theme.tertiaryLabel} />
    </PressInPlace>
  );
}

function ActionTile({ icon, label, enabled, compact, large, onPress }: Action & { compact: boolean; large: boolean }) {
  const theme = useTheme();
  const ink = usePageMenuInk();
  return (
    <View testID={`pageMenuAction:${label}`} style={styles.action}>
      <PressInPlace label={label} disabled={!enabled} onPress={onPress} grow style={styles.actionPress}>
        <View style={[styles.tile, compact ? styles.tileCompact : styles.tileLarge, { backgroundColor: ink.cell }]}>
          <Symbol name={icon} size={pageMenuCards.tileGlyph} color={enabled ? theme.label : theme.tertiaryLabel} />
        </View>
        <Text
          testID={`pageMenuActionCaption:${label}`}
          importantForAccessibility="no"
          accessibilityElementsHidden
          style={[font.caption, styles.medium, styles.centered, { color: enabled ? theme.secondaryLabel : theme.tertiaryLabel }]}
          numberOfLines={large ? undefined : pageMenuCards.captionLines}
        >
          {label}
        </Text>
      </PressInPlace>
    </View>
  );
}

function Group({ children, bottomRadius, after }: { children: ReactNode; bottomRadius?: number; after?: ReactNode }) {
  const ink = usePageMenuInk();
  const rows = Children.toArray(children);
  if (!rows.length) return null;
  return (
    <View testID="pageMenuGroup" style={[styles.group, { backgroundColor: ink.cell }, bottomRadius === undefined ? null : { borderBottomLeftRadius: bottomRadius, borderBottomRightRadius: bottomRadius }]}>
      <DividedRows rows={rows} />
      {after}
    </View>
  );
}

function DividedRows({ rows, leadingDivider = false }: { rows: ReactNode[]; leadingDivider?: boolean }) {
  const ink = usePageMenuInk();
  return rows.map((row, index) => (
    <View key={index}>
      {index > 0 || leadingDivider ? <View style={[styles.divider, { backgroundColor: ink.separator }]} /> : null}
      {row}
    </View>
  ));
}

function MoreRows({ shown, children }: { shown: boolean; children: ReactNode }) {
  const reduceMotion = useReduceMotion();
  const height = useSharedValue(0);
  const reveal = useSharedValue(shown ? 1 : 0);
  useEffect(() => {
    reveal.value = withTiming(shown ? 1 : 0, shown ? pageMenuMotion.rowsIn : pageMenuMotion.rowsOut);
  }, [shown, reveal]);
  const clip = useAnimatedStyle(() => ({
    height: height.value * (reduceMotion ? Number(shown) : reveal.value),
  }), [shown, reduceMotion]);
  const fade = useAnimatedStyle(() => ({ opacity: reveal.value }));
  return (
    <Animated.View testID="pageMenuMoreRows" collapsable={false} pointerEvents={shown ? "auto" : "none"} accessibilityElementsHidden={!shown} importantForAccessibility={shown ? "auto" : "no-hide-descendants"} style={[styles.moreClip, clip, fade]}>
      <View style={styles.moreContent} onLayout={(event) => { height.value = event.nativeEvent.layout.height; }}>
        <DividedRows rows={Children.toArray(children)} leadingDivider />
      </View>
    </Animated.View>
  );
}

function RowIcon({ name, enabled }: { name: SymbolName; enabled: boolean }) {
  const theme = useTheme();
  return (
    <View style={styles.icon}>
      <Symbol name={name} size={pageMenuCards.rowGlyph} color={enabled ? theme.label : theme.tertiaryLabel} />
    </View>
  );
}

function Row({ icon, title, enabled, pushes = false, onPress }: { icon: SymbolName; title: string; enabled: boolean; pushes?: boolean; onPress: () => void }) {
  const theme = useTheme();
  return (
    <Press kind="row" testID={`pageMenuRow:${title}`} accessibilityRole="button" accessibilityState={{ disabled: !enabled }} disabled={!enabled} onPress={onPress} style={styles.row}>
      <RowIcon name={icon} enabled={enabled} />
      <Text style={[font.body, styles.rowTitle, { color: enabled ? theme.label : theme.tertiaryLabel }]}>{title}</Text>
      {pushes ? <Symbol name="chevronRight" size={pageMenuCards.sendChevron} color={theme.tertiaryLabel} /> : null}
    </Press>
  );
}

function MoreRow({ shown }: { shown: boolean }) {
  const theme = useTheme();
  return (
    <Press kind="row" testID={`pageMenuRow:${actionWords.moreActions}`} accessibilityRole="button" accessibilityState={{ expanded: shown }} onPress={toggleMenuMore} style={styles.row}>
      <RowIcon name="ellipsis" enabled />
      <Text style={[font.body, styles.rowTitle, { color: theme.label }]}>{actionWords.moreActions}</Text>
      <MoreChevron shown={shown} />
    </Press>
  );
}

function MoreChevron({ shown }: { shown: boolean }) {
  const theme = useTheme();
  const reduceMotion = useReduceMotion();
  const turn = useSharedValue(shown ? 1 : 0);
  useEffect(() => {
    turn.value = reduceMotion ? (shown ? 1 : 0) : withTiming(shown ? 1 : 0, pageMenuMotion.chevron);
  }, [shown, reduceMotion, turn]);
  const turned = useAnimatedStyle(() => ({ transform: [{ rotate: `${turn.value * 180}deg` }] }));
  return (
    <Animated.View testID="pageMenuMoreChevron" style={turned}>
      <Symbol name="chevronDown" size={pageMenuCards.sendChevron} color={theme.tertiaryLabel} />
    </Animated.View>
  );
}

export function SendRow({ devices }: { devices: ReturnType<typeof useSendTargets> }) {
  const theme = useTheme();
  if (devices.length === 1) return <Row icon="paperplane" title={`Send to ${devices[0]!.name}`} enabled onPress={() => sendCurrentTab(devices[0]!)} />;
  const items: MenuItem[] = devices.map((device) => ({ label: device.name, icon: device.kind === "mac" ? "laptop" : "iphone", systemImage: device.kind === "mac" ? "laptopcomputer" : "iphone", onPress: () => sendCurrentTab(device) }));
  return (
    <MenuTrigger items={items} trigger="tap" place={{ left: space.xxl, width: pageMenuCards.sendMenuWidth }}>
      {({ onPress }) => (
        <Press kind="row" testID="pageMenuRow:Send to Device" accessibilityRole="button" onPress={onPress} style={styles.row}>
          <RowIcon name="paperplane" enabled />
          <Text style={[font.body, styles.rowTitle, { color: theme.label }]}>Send to Device</Text>
          <Symbol name="chevronUpChevronDown" size={pageMenuCards.sendChevron} color={theme.tertiaryLabel} />
        </Press>
      )}
    </MenuTrigger>
  );
}

type ToggleRowProps = { which: MenuSwitch; icon: SymbolName; title: string; value: boolean; enabled: boolean; detail?: string | null; systemSwitch?: boolean; onChange: (value: boolean) => void };

function ToggleRow({ which, icon, title, value, enabled, detail, systemSwitch = false, onChange }: ToggleRowProps) {
  const theme = useTheme();
  const words = (
    <View style={styles.toggleWords} accessibilityElementsHidden={systemSwitch} importantForAccessibility={systemSwitch ? "no-hide-descendants" : "auto"}>
      <RowIcon name={icon} enabled={enabled} />
      <Text style={[font.body, styles.rowTitle, { color: enabled ? theme.label : theme.tertiaryLabel }]}>{title}</Text>
      {detail ? <Text style={[font.subheadline, styles.digits, { color: theme.secondaryLabel }]}>{detail}</Text> : null}
    </View>
  );
  if (systemSwitch) {
    return (
      <View testID={`menuToggle:${title}`} style={[styles.row, styles.systemSwitchRow]}>
        <View style={styles.fill}>{words}</View>
        <SystemSwitch title={title} detail={detail} hint={menuSwitchHint(which)} value={value} enabled={enabled} onChange={onChange} />
      </View>
    );
  }
  return (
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
      {words}
    </SharedToggleRow>
  );
}

function SystemSwitch({ title, detail, hint, value, enabled, onChange }: { title: string; detail?: string | null; hint?: string; value: boolean; enabled: boolean; onChange: (value: boolean) => void }) {
  const [shown, change] = useHeldSwitch(value, onChange);
  return (
    <Host matchContents>
      <Toggle isOn={shown} label={detail ? `${title}, Blocked ${detail}` : title} onIsOnChange={change} modifiers={modifierList(labelsHidden(), settingsSwitchStyle(), disabled(!enabled), hint ? accessibilityHint(hint) : null)} />
    </Host>
  );
}

const TITLE_IN = FadeIn.duration(pageMenuMotion.titleFade).reduceMotion(ReduceMotion.Never);
const TITLE_OUT = FadeOut.duration(pageMenuMotion.titleFade).reduceMotion(ReduceMotion.Never);
const LABEL_START = pageMenuCards.rowInset + pageMenuCards.iconSlot + pageMenuCards.iconGap;

const styles = StyleSheet.create({
  scroll: { flexGrow: 0, flexShrink: 1 },
  column: { padding: pageMenuCards.padding, gap: pageMenuCards.sectionGap },
  largeBottom: { paddingBottom: pageMenuCards.padding + pageMenuLayout.accessibilityBottom },
  navigation: { paddingHorizontal: space.xs, overflow: "hidden", borderRadius: pageMenuCards.navigationRadius, ...smoothCorners },
  navigationRow: { flexDirection: "row", alignItems: "center", minHeight: pageMenuCards.barHeight },
  barButton: { minWidth: pageMenuCards.barButton, minHeight: pageMenuCards.barHeight, alignItems: "center", justifyContent: "center" },
  navigationDivider: { height: pageMenuCards.divider, marginHorizontal: pageMenuCards.rowInset },
  title: { flex: 1, paddingHorizontal: space.xs, paddingVertical: space.xs, justifyContent: "center", minHeight: pageMenuCards.barHeight },
  titleBelow: { paddingHorizontal: space.s, paddingVertical: space.m },
  fill: { flex: 1 },
  centered: { textAlign: "center" },
  leading: { textAlign: "left" },
  feedback: { fontWeight: "600" },
  host: { fontWeight: "600" },
  actionRows: { gap: pageMenuCards.tileGap },
  actions: { flexDirection: "row", gap: pageMenuCards.tileGap },
  action: { flex: 1 },
  actionPress: { gap: pageMenuCards.tileLabelGap, alignItems: "stretch" },
  tile: { borderRadius: pageMenuCards.tileRadius, ...smoothCorners, alignItems: "center", justifyContent: "center" },
  tileCompact: { height: pageMenuCards.tileHeight },
  tileLarge: { minHeight: pageMenuCards.largeTextTileHeight },
  medium: { fontWeight: "500" },
  moreClip: { overflow: "hidden" },
  moreContent: { position: "absolute", top: 0, left: 0, right: 0 },
  group: { borderRadius: pageMenuCards.groupRadius, ...smoothCorners, overflow: "hidden" },
  divider: { height: pageMenuCards.divider, marginLeft: LABEL_START },
  row: { flexDirection: "row", alignItems: "center", minHeight: pageMenuCards.rowHeight, paddingHorizontal: pageMenuCards.rowInset, gap: pageMenuCards.iconGap },
  toggleRow: { minHeight: pageMenuCards.rowHeight, paddingHorizontal: pageMenuCards.rowInset, paddingVertical: space.none, gap: pageMenuCards.iconGap },
  toggleWords: { flexDirection: "row", alignItems: "center", gap: pageMenuCards.iconGap },
  systemSwitchRow: { paddingVertical: space.none },
  icon: { width: pageMenuCards.iconSlot, alignItems: "center" },
  rowTitle: { flex: 1, paddingVertical: space.s },
  digits: { fontVariant: ["tabular-nums"] },
});
