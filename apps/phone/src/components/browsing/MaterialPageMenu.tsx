import { FilledTonalButton, Host, RNHostView, Row as ComposeRow, Spacer, Text as ComposeText } from "@expo/ui/jetpack-compose";
import { fillMaxSize, testID, weight, width } from "@expo/ui/jetpack-compose/modifiers";
import { Children, type ReactNode } from "react";
import { Platform, ScrollView, StyleSheet, Text, useWindowDimensions, View } from "react-native";
import { GesturePressable as Pressable } from "../ui/GesturePressable";
import Animated, { FadeIn, FadeOut } from "react-native-reanimated";
import { withAlpha } from "../../lib/color";
import { copy } from "../../lib/platformCopy";
import { actionWords, blockingWords } from "../../lib/sharedWords";
import {
  addCurrentToHomeScreen,
  canAddPagesToHomeScreen,
  canPrintPages,
  canSummarizePages,
  chooseMenuAction,
  closeMenuSubpage,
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
  showFind,
  showReader,
  summarizeCurrentPage,
} from "../../state/page/actions";
import { orderedMenuActions, type MenuActionId } from "../../state/page/menuActionOrder";
import { menuSwitchHint, type MenuModel, type MenuSwitch } from "../../state/page/pageMenu";
import { useMenuActionOrder, useTitleFeedback } from "../../state/page/hooks";
import type { MenuPage } from "../../state/page/store";
import { useIsPinned, useSendTargets } from "../../state/sync/hooks";
import { syncOffered } from "../../state/sync/offer";
import { useTab } from "../../state/tabs/hooks";
import { usePageSummariesEnabled } from "../../state/pageSummary/enabled";
import { MaterialSettingsSheetSurface } from "../settings/MaterialSettingsKit";
import { ThisSiteSections } from "../settings/ThisSite";
import { Favicon, iconRoles, MaterialIconButton, space, Symbol, Toggle, type MenuItem, type SymbolName } from "../ui";
import { MATERIAL_STATE } from "../ui/materialRoles";
import { useMaterialRipple } from "../ui/MaterialSurfaces";
import { useMaterialTheme } from "../ui/materialTheme";
import { materialDuration, materialShape, materialSize, materialType } from "../ui/materialTokens";
import { MenuTrigger } from "../ui/MenuTrigger";
import { barAddress } from "./FloatingBar";
import { AddressButton, useMenuAddress } from "./pageMenuAddress";
import { pageMenuCards } from "./pageMenuTokens";

const TONAL_BUTTON_HEIGHT = 40;
const SEND_MENU_WIDTH = 250;
const TITLE_IN = FadeIn.duration(materialDuration.short4);
const TITLE_OUT = FadeOut.duration(materialDuration.short2);


export function MaterialPageMenu({ tabId, model, page = "main", onTranslate }: { tabId: string; model: MenuModel; page?: MenuPage; onTranslate: () => void }) {
  if (page === "siteSettings") {
    return (
      <>
        <MaterialSiteSettingsHeader onBack={closeMenuSubpage} />
        <ScrollView testID="materialPageMenuSiteSettings" contentContainerStyle={styles.column} bounces={false}>
          <MaterialSiteSettingsContent />
        </ScrollView>
      </>
    );
  }
  return (
    <ScrollView testID="materialPageMenu" contentContainerStyle={styles.column} bounces={false}>
      <MenuHeader tabId={tabId} model={model} />
      <MaterialPageMenuItems tabId={tabId} model={model} onTranslate={onTranslate} />
    </ScrollView>
  );
}

export function MaterialSiteSettingsHeader({ onBack }: { onBack: () => void }) {
  const { scheme } = useMaterialTheme();
  return (
    <View testID="materialSiteSettingsHeader" style={styles.subpageHeader}>
      <MaterialIconButton testID="siteSettingsSheetBack" icon="arrowRight" flipped label="Back" ink={scheme.onSurface} onPress={onBack} />
      <Text accessibilityRole="header" numberOfLines={1} style={[materialType.titleLarge, styles.flex, { color: scheme.onSurface }]}>
        Site Settings
      </Text>
    </View>
  );
}

export function MaterialSiteSettingsContent() {
  return (
    <MaterialSettingsSheetSurface>
      <ThisSiteSections />
    </MaterialSettingsSheetSurface>
  );
}

export function MaterialPageMenuItems({ tabId, model, onTranslate, onFind = showFind }: { tabId: string; model: MenuModel; onTranslate: () => void; onFind?: () => void }) {
  const large = useWindowDimensions().fontScale >= copy().menuLargeTextScale;
  const devices = useSendTargets(tabId);
  const offersSummary = usePageSummariesEnabled() && canSummarizePages();
  const tab = useTab(tabId);
  const sends = model.isWebPage && devices.length > 0;
  const prints = canPrintPages();
  const addsToHomeScreen = model.isWebPage && !tab?.isPrivate && canAddPagesToHomeScreen();
  const actions = orderedMenuActions<PageAction>(
    [
      { id: "reader", icon: "docPlaintext", title: "Reader", onPress: () => chooseMenuAction("reader", showReader) },
      { id: "copyLink", icon: iconRoles.copyLink, title: actionWords.copyLink, onPress: () => chooseMenuAction("copyLink", copyCurrentLink) },
      { id: "share", icon: iconRoles.share, title: actionWords.share, onPress: () => chooseMenuAction("share", shareCurrentPage) },
    ],
    useMenuActionOrder(),
  );
  return (
    <>
      {large ? (
        <Group>
          {actions.map((action) => <ListRow key={action.title} {...action} enabled={model.tiles} />)}
        </Group>
      ) : Platform.OS === "android" ? (
        <NativePageActions actions={actions} enabled={model.tiles} />
      ) : (
        <View testID="materialPageMenuActions" style={styles.actions}>
          {actions.map((action) => <TonalButton key={action.title} {...action} enabled={model.tiles} />)}
        </View>
      )}
      <Groups>
        <Group>
          <ListRow icon="textMagnifyingglass" title="Find on Page" enabled={model.find} onPress={() => chooseMenuAction("find", onFind)} />
          {model.pageRows ? (
            <SwitchRow
              which="blockers"
              icon={model.blockersEnabled ? "handRaised" : "handRaisedSlash"}
              title={blockingWords.contentBlockers}
              value={model.blockersEnabled}
              enabled={model.siteSwitches}
              supporting={model.blockedCount ? `${model.blockedCount} blocked` : null}
              onChange={setBlockersOn}
            />
          ) : null}
          {model.pageRows && model.offersOpenInApp ? <ListRow icon="arrowUpForwardAppFill" title="Open in App" enabled onPress={openCurrentInApp} /> : null}
          {model.pageRows && model.offersDefaultBrowser ? <ListRow icon="safariFill" title="Open in Default Browser" enabled onPress={openInDefaultBrowser} /> : null}
          {offersSummary ? <ListRow icon="sparkles" title="Summarize Page" enabled={model.summarize} onPress={summarizeCurrentPage} /> : null}
          {sends ? <SendRow devices={devices} /> : null}
          {model.pageRows ? <ListRow icon="translate" title={model.translateTitle} enabled={model.translate} onPress={onTranslate} /> : null}
          {prints ? <ListRow icon="printer" title="Print" enabled={model.print} onPress={printCurrentPage} /> : null}
          {addsToHomeScreen ? <ListRow icon="addToHomeScreen" title="Add to Home screen" enabled={model.addToHomeScreen} onPress={addCurrentToHomeScreen} /> : null}
          {model.isWebPage ? <ListRow icon="gearshape" title="Site Settings" enabled onPress={openSiteSettings} /> : null}
        </Group>
      </Groups>
    </>
  );
}

function MenuHeader({ tabId, model }: { tabId: string; model: MenuModel }) {
  const { scheme } = useMaterialTheme();
  const ripple = useMaterialRipple();
  const tab = useTab(tabId);
  const title = useMenuAddress(tabId);
  const feedback = useTitleFeedback();
  const shown = feedback ?? title;
  const address = tab ? barAddress(tab) : null;
  return (
    <View testID="materialPageMenuHeader">
      <AddressButton
        testID="pageMenuTitle"
        label={shown}
        hint="Edits the search"
        ripple={ripple}
        onPress={editPageQuery}
        style={styles.titleRow}
        lineHeight={feedback ? materialType.titleMedium.lineHeight : materialType.bodyMedium.lineHeight}
        lines={pageMenuCards.addressLines}
        leading={address?.pageUrl && !address.isPrivate ? (
          <Favicon iconUrl={address.iconUrl} pageUrl={address.pageUrl} size={materialSize.icon} />
        ) : (
          <Symbol name={address?.isPrivate ? "eyes" : "magnifyingglass"} size={materialSize.icon} color={scheme.onSurfaceVariant} />
        )}
      >
        <Animated.Text key={shown} entering={TITLE_IN} exiting={TITLE_OUT} numberOfLines={1} ellipsizeMode="tail" style={[feedback ? materialType.titleMedium : materialType.bodyMedium, { color: feedback ? scheme.primary : scheme.onSurface }]}>
          {shown}
        </Animated.Text>
      </AddressButton>
      <View testID="materialPageMenuNav" style={styles.nav}>
        <IconButton icon="chevronLeft" label="Back" enabled={model.back} onPress={menuBack} />
        <IconButton icon="chevronRight" label="Forward" enabled={model.forward} onPress={menuForward} />
        {model.reload === "stop" ? <IconButton icon={iconRoles.stopLoading} label={actionWords.stopLoading} enabled onPress={menuStop} /> : <IconButton icon={iconRoles.reload} label={actionWords.reload} enabled={model.reloadEnabled} onPress={menuReload} />}
        {syncOffered() ? <PinButton tabId={tabId} enabled={model.isWebPage} /> : null}
      </View>
    </View>
  );
}

function PinButton({ tabId, enabled }: { tabId: string; enabled: boolean }) {
  const tab = useTab(tabId);
  const pinned = useIsPinned(tabId);
  return <IconButton icon={pinned ? "starFill" : "star"} label={pinned ? "Pinned to Mac" : "Pin to Mac"} enabled={enabled && !tab?.isPrivate} selected={pinned} onPress={pinCurrentToMac} />;
}

function IconButton({ icon, label, enabled, selected, onPress }: { icon: SymbolName; label: string; enabled: boolean; selected?: boolean; onPress: () => void }) {
  return <MaterialIconButton testID={`materialMenuIcon:${label}`} icon={icon} label={label} enabled={enabled} selected={selected} onPress={onPress} />;
}

type PageAction = { id: MenuActionId; icon: SymbolName; title: string; onPress: () => void };

function NativePageActions({ actions, enabled }: { actions: PageAction[]; enabled: boolean }) {
  const { scheme, dark } = useMaterialTheme();
  const colors = {
    containerColor: scheme.secondaryContainer,
    contentColor: scheme.onSecondaryContainer,
    disabledContainerColor: withAlpha(scheme.onSurface, MATERIAL_STATE.disabledContainer),
    disabledContentColor: withAlpha(scheme.onSurface, MATERIAL_STATE.disabledContent),
  };
  return (
    <View testID="materialPageMenuActions" style={styles.nativeActions}>
      <Host colorScheme={dark ? "dark" : "light"} style={styles.actionHost}>
        <ComposeRow modifiers={[fillMaxSize()]} horizontalArrangement={{ spacedBy: 8 }} verticalAlignment="center">
          {actions.map(({ icon, title, onPress }) => (
            <FilledTonalButton
              key={title}
              enabled={enabled}
              onClick={onPress}
              colors={colors}
              contentPadding={{ start: 8, end: 8 }}
              modifiers={[weight(1), testID(`materialMenuAction:${title}`)]}
            >
              <RNHostView matchContents>
                <View pointerEvents="none" importantForAccessibility="no-hide-descendants">
                  <Symbol name={icon} size={18} color={enabled ? colors.contentColor : colors.disabledContentColor} />
                </View>
              </RNHostView>
              <Spacer modifiers={[width(6)]} />
              <ComposeText style={{ typography: "labelLarge" }} maxLines={1} overflow="ellipsis">{title}</ComposeText>
            </FilledTonalButton>
          ))}
        </ComposeRow>
      </Host>
    </View>
  );
}

function TonalButton({ icon, title, enabled, onPress }: PageAction & { enabled: boolean }) {
  const { scheme } = useMaterialTheme();
  const ripple = useMaterialRipple();
  const ink = enabled ? scheme.onSecondaryContainer : withAlpha(scheme.onSurface, MATERIAL_STATE.disabledContent);
  const fill = enabled ? scheme.secondaryContainer : withAlpha(scheme.onSurface, MATERIAL_STATE.disabledContainer);
  return (
    <Pressable
      testID={`materialMenuAction:${title}`}
      accessibilityRole="button"
      accessibilityLabel={title}
      accessibilityState={{ disabled: !enabled }}
      disabled={!enabled}
      android_ripple={ripple}
      hitSlop={(materialSize.touchTarget - TONAL_BUTTON_HEIGHT) / 2}
      onPress={onPress}
      style={[styles.tonal, { backgroundColor: fill }]}
    >
      <Symbol name={icon} size={18} color={ink} />
      <Text numberOfLines={1} ellipsizeMode="tail" style={[materialType.labelLarge, styles.tonalLabel, { color: ink }]}>
        {title}
      </Text>
    </Pressable>
  );
}

function Groups({ children }: { children: ReactNode }) {
  return <View style={styles.groups}>{children}</View>;
}

function Group({ children }: { children: ReactNode }) {
  const { scheme } = useMaterialTheme();
  const rows = Children.toArray(children);
  if (!rows.length) return null;
  return (
    <View testID="materialMenuGroup" style={[styles.group, { backgroundColor: scheme.surfaceContainerHighest }]}>
      {rows}
    </View>
  );
}

function RowContent({ icon, title, enabled, supporting, trailing }: { icon: SymbolName; title: string; enabled: boolean; supporting?: string | null; trailing?: ReactNode }) {
  const { scheme } = useMaterialTheme();
  const off = withAlpha(scheme.onSurface, MATERIAL_STATE.disabledContent);
  return (
    <>
      <Symbol name={icon} size={materialSize.icon} color={enabled ? scheme.onSurfaceVariant : off} />
      <View style={styles.flex}>
        <Text style={[materialType.bodyLarge, { color: enabled ? scheme.onSurface : off }]}>
          {title}
        </Text>
        {supporting ? (
          <Text style={[materialType.bodyMedium, styles.digits, { color: enabled ? scheme.onSurfaceVariant : off }]}>
            {supporting}
          </Text>
        ) : null}
      </View>
      {trailing}
    </>
  );
}

function ListRow({ icon, title, enabled, onPress }: { icon: SymbolName; title: string; enabled: boolean; onPress: () => void }) {
  const ripple = useMaterialRipple();
  return (
    <Pressable testID={`pageMenuRow:${title}`} accessibilityRole="button" accessibilityState={{ disabled: !enabled }} disabled={!enabled} android_ripple={ripple} onPress={onPress} style={styles.row}>
      <RowContent icon={icon} title={title} enabled={enabled} />
    </Pressable>
  );
}

function SendRow({ devices }: { devices: ReturnType<typeof useSendTargets> }) {
  const { scheme } = useMaterialTheme();
  const ripple = useMaterialRipple();
  if (devices.length === 1) return <ListRow icon="paperplane" title={`Send to ${devices[0]!.name}`} enabled onPress={() => sendCurrentTab(devices[0]!)} />;
  const items: MenuItem[] = devices.map((device) => ({ label: device.name, icon: device.kind === "mac" ? "laptop" : "iphone", systemImage: device.kind === "mac" ? "laptopcomputer" : "iphone", onPress: () => sendCurrentTab(device) }));
  return (
    <MenuTrigger items={items} trigger="tap" frost={null} place={{ left: materialSize.touchTarget, width: SEND_MENU_WIDTH }}>
      {({ onPress }) => (
        <Pressable testID="pageMenuRow:Send to Device" accessibilityRole="button" android_ripple={ripple} onPress={onPress ? () => onPress() : undefined} style={styles.row}>
          <RowContent icon="paperplane" title="Send to Device" enabled trailing={<Symbol name="chevronDown" size={materialSize.icon} color={scheme.onSurfaceVariant} />} />
        </Pressable>
      )}
    </MenuTrigger>
  );
}

function SwitchRow({ which, icon, title, value, enabled, supporting, onChange }: { which: MenuSwitch; icon: SymbolName; title: string; value: boolean; enabled: boolean; supporting?: string | null; onChange: (value: boolean) => void }) {
  const ripple = useMaterialRipple();
  const label = supporting ? `${title}, ${supporting}` : title;
  return (
    <Pressable
      testID={`menuToggle:${title}`}
      accessible
      accessibilityRole="switch"
      accessibilityLabel={label}
      accessibilityHint={menuSwitchHint(which)}
      accessibilityState={{ checked: value, disabled: !enabled }}
      disabled={!enabled}
      android_ripple={ripple}
      onPress={() => onChange(!value)}
      style={[styles.row, supporting ? styles.rowTwoLine : null]}
    >
      <RowContent
        icon={icon}
        title={title}
        enabled={enabled}
        supporting={supporting}
        trailing={
          <View importantForAccessibility="no-hide-descendants" accessibilityElementsHidden pointerEvents="none">
            <Toggle label={title} value={value} disabled={!enabled} onChange={onChange} />
          </View>
        }
      />
    </Pressable>
  );
}

const styles = StyleSheet.create({
  column: { paddingBottom: 16 },
  subpageHeader: { flexDirection: "row", alignItems: "center", gap: 4, minHeight: materialSize.touchTarget, paddingLeft: 4, paddingRight: 16 },
  groups: { gap: 12, paddingHorizontal: 16, paddingTop: 8 },
  group: { borderRadius: materialShape.largeIncreased, overflow: "hidden" },
  flex: { flex: 1, minWidth: 0 },
  titleRow: { flexDirection: "row", alignItems: "center", gap: 16, minHeight: materialSize.listItemOneLine, paddingHorizontal: 24, paddingVertical: space.s },
  nav: { flexDirection: "row", alignItems: "center", justifyContent: "space-around", paddingHorizontal: 12, minHeight: materialSize.touchTarget + 8 },
  actions: { flexDirection: "row", gap: 8, paddingHorizontal: 16, paddingVertical: 8 },
  nativeActions: { paddingHorizontal: 16, paddingVertical: 4 },
  actionHost: { height: materialSize.touchTarget },
  tonal: { flexGrow: 1, flexShrink: 1, height: TONAL_BUTTON_HEIGHT, borderRadius: materialShape.full, overflow: "hidden", flexDirection: "row", alignItems: "center", justifyContent: "center", gap: 6, paddingHorizontal: 10 },
  tonalLabel: { flexShrink: 1 },
  row: { flexDirection: "row", alignItems: "center", gap: 16, minHeight: materialSize.listItemOneLine, paddingLeft: 16, paddingRight: 16, paddingVertical: 8 },
  rowTwoLine: { minHeight: materialSize.listItemTwoLine },
  digits: { fontVariant: ["tabular-nums"] },
});
