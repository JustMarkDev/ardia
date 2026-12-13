import { useRef, type ComponentProps, type ReactNode } from "react";
import { StyleSheet, Text, TextInput, View, type ViewInstance } from "react-native";
import { GestureDetector, type Gesture } from "react-native-gesture-handler";
import { GesturePressable as Pressable } from "./GesturePressable";
import Animated from "react-native-reanimated";
import { withAlpha } from "../../lib/color";
import type { MaterialScheme } from "@ardia/phone-native/src/materialSchemes.ts";
import { usePageInsecure } from "../../state/browse/hooks";
import { newTab, switchDeckIncognito } from "../../state/browse/store";
import { menuOpenedHaptic } from "../../state/browse/tabMenus";
import type { BrowserTab } from "../../state/tabs/tabModels";
import { barAddress, spokenAddress } from "../browsing/FloatingBar";
import { NotSecureLock } from "../browsing/NotSecureLock";
import { DownloadIndicator } from "../browsing/DownloadIndicator";
import { openPageMenuFrom } from "../browsing/pageMenuOpener";
import { TabsMenuTrigger } from "../browsing/tabsMenu";
import { AddressMenuTrigger } from "../browsing/addressMenu";
import { plusMenuItems } from "../tabs/ChromeButtons";
import type { SearchTabs } from "../tabs/DeckBottomBar";
import { MATERIAL_DECK } from "../tabs/MaterialDeckLayout";
import { Favicon, screenReaderActions, Symbol, type SymbolName } from "./index";
import { LoadWash, materialWashTint, type LoadWashValues } from "./LoadWash";
import { IncognitoEyes } from "./IncognitoEyes";
import { MaterialIconButton } from "./MaterialIconButton";
import { MenuTrigger } from "./MenuTrigger";
import { useMaterialRipple } from "./MaterialSurfaces";
import { materialBottomBar, materialShape, materialSize, materialType } from "./materialTokens";
import { actionWords, incognitoWords } from "../../lib/sharedWords";

export type MaterialPageBarProps = {
  tab: BrowserTab;
  order: BrowserTab[];
  canGoBack?: boolean;
  canGoForward?: boolean;
  addressDocked?: boolean;
  addressGesture?: ReturnType<typeof Gesture.Pan>;
  wash?: LoadWashValues | null;
  onTabs: () => void;
  onTabsMenu: () => void;
  onStep: (delta: -1 | 1) => void;
  onAddress: () => void;
  onBack: () => void;
  onForward: () => void;
  onMore: () => void;
  onSiteSettings: () => void;
};

type OverviewProps = {
  search: SearchTabs;
  incognito: boolean;
  privateCount?: number;
  onCloseIncognito?: () => void;
  onCloseAll?: () => void;
  canReopen: boolean;
  menusShown: boolean;
  onMenu: (open: boolean) => void;
};

export type MaterialStartBarProps = {
  incognito: boolean;
  onSearch: () => void;
};

type BarGesture = ReturnType<typeof Gesture.Pan> | ReturnType<typeof Gesture.Race>;

export type MaterialBottomBarProps = { scheme: MaterialScheme; container?: ComponentProps<typeof Animated.View>; gesture?: BarGesture } & (
  | ({ isTabOverview: false; isStart?: false } & MaterialPageBarProps)
  | ({ isTabOverview: true; isStart?: false } & OverviewProps)
  | ({ isStart: true; isTabOverview?: false } & MaterialStartBarProps)
);

const TAB_COUNT_BOX = 20;
const FIELD_ICON = 20;
const MAX_COUNT = 99;

export const tabCountLabel = (count: number) => (count > MAX_COUNT ? `${MAX_COUNT}+` : String(count));

export function MaterialBottomBar(props: MaterialBottomBarProps) {
  const { scheme, container, gesture } = props;
  return (
    <MaterialBottomBarSurface scheme={scheme} container={container} gesture={gesture}>
      {props.isStart ? <StartControls {...props} /> : props.isTabOverview ? <OverviewControls {...props} /> : <PageControls {...props} />}
    </MaterialBottomBarSurface>
  );
}

export function MaterialBottomBarSurface({ scheme, container, gesture, children }: { scheme: MaterialScheme; container?: ComponentProps<typeof Animated.View>; gesture?: BarGesture; children: ReactNode }) {
  const surface = (
    <Animated.View {...container} style={[styles.row, { backgroundColor: scheme.surfaceContainer }, container?.style]}>
      {children}
    </Animated.View>
  );
  return gesture ? <GestureDetector gesture={gesture}>{surface}</GestureDetector> : surface;
}

function PageControls({ scheme, tab, order, canGoBack = false, canGoForward = false, addressDocked, addressGesture, wash, onTabs, onTabsMenu, onStep, onAddress, onBack, onForward, onMore, onSiteSettings }: MaterialPageBarProps & { scheme: MaterialScheme }) {
  const field = useMaterialRipple();
  const insecure = usePageInsecure(tab.id, tab.url);
  const address = barAddress(tab, insecure);
  const count = order.length;
  const addressField = useRef<ViewInstance>(null);
  const menuButton = useRef<ViewInstance>(null);
  const openMenuFromField = () => openPageMenuFrom(() => addressField.current, onMore);
  const addressContainer = (
      <View style={styles.fieldContainer}>
        <AddressMenuTrigger tab={tab} onMore={openMenuFromField} style={styles.fieldContainer}>
          {({ onLongPress, screenReaderActions: addressActions }) => (
            <Pressable
              testID="materialAddressField"
              longPressLabel={onLongPress ? "Link Options" : "Page Menu"}
              accessibilityRole="button"
              accessibilityLabel="Address"
              accessibilityValue={{ text: spokenAddress(address) }}
              accessibilityHint="Opens search with this page’s address. Touch and hold for link options."
              ref={addressField}
              {...screenReaderActions([{ name: "activate", run: onAddress }, ...addressActions])}
              android_ripple={field}
              onPress={onAddress}
              onLongPress={onLongPress ? () => onLongPress() : openMenuFromField}
              style={[styles.fieldContainer, styles.fieldPressable, { backgroundColor: scheme.surfaceContainerHigh }, addressDocked ? styles.docked : null]}
            >
              {wash ? <LoadWash testID="materialBarLoadWash" values={wash} tint={materialWashTint(scheme, tab.isPrivate)} cornerRadius={materialShape.full} /> : null}
              <MaterialAddressContent address={address} scheme={scheme} testID="materialBarHost" />
              <DownloadIndicator testID="materialBarDownloads" ink={scheme.onSurfaceVariant} scheme={scheme} gesture />
              <MaterialIconButton
                testID="materialBarSiteSettings"
                icon="ellipsis"
                iconSize={FIELD_ICON}
                buttonRef={menuButton}
                label="Page Menu"
                scheme={scheme}
                size="compact"
                turned
                onPress={() => openPageMenuFrom(() => menuButton.current, onSiteSettings)}
              />
            </Pressable>
          )}
        </AddressMenuTrigger>
      </View>
  );
  return (
    <>
      <TabsMenuTrigger order={order} onTabsMenu={onTabsMenu} style={styles.iconSlot}>
        {({ onLongPress, screenReaderActions: menuActions }) => (
          <MaterialIconButton
            testID="materialBarTabs"
            label="Tabs"
            value={{ text: `${count} ${count === 1 ? "tab" : "tabs"}` }}
            hint="Touch and hold for recent tabs."
            longPressLabel={onLongPress ? "Recent Tabs" : undefined}
            scheme={scheme}
            {...screenReaderActions([
              { name: "activate", run: onTabs },
              ...menuActions,
              { name: "previousTab", label: "Previous Tab", run: () => onStep(-1) },
              { name: "nextTab", label: "Next Tab", run: () => onStep(1) },
            ])}
            onPress={onTabs}
            onLongPress={onLongPress ? () => onLongPress() : undefined}
          >
            <View testID="materialTabCount" style={[styles.countBox, { borderColor: scheme.onSurfaceVariant }]}>
              <Text style={[materialType.labelSmall, styles.count, { color: scheme.onSurfaceVariant }]}>{tabCountLabel(count)}</Text>
            </View>
          </MaterialIconButton>
        )}
      </TabsMenuTrigger>
      {addressGesture ? <GestureDetector gesture={addressGesture}>{addressContainer}</GestureDetector> : addressContainer}
      <View testID="materialBarNav" style={styles.navGroup}>
        <MaterialIconButton
          testID="materialBarBack"
          icon="chevronLeft"
          label="Back"
          scheme={scheme}
          size={canGoForward ? "narrow" : undefined}
          enabled={canGoBack}
          onPress={onBack}
        />
        {canGoForward ? (
          <MaterialIconButton
            testID="materialBarForward"
            icon="chevronRight"
            label="Forward"
            scheme={scheme}
            size="narrow"
            enabled={canGoForward}
            onPress={onForward}
          />
        ) : null}
      </View>
    </>
  );
}

export function MaterialAddressContent({ address, scheme, testID }: { address: ReturnType<typeof barAddress>; scheme: MaterialScheme; testID: string }) {
  return (
    <>
      {address.isPrivate ? <Symbol name="eyes" size={materialSize.icon} color={scheme.onSurfaceVariant} /> : null}
      {address.insecure ? (
        <NotSecureLock testID="materialBarNotSecure" size={FIELD_ICON} color={scheme.error} />
      ) : address.isPrivate ? null : address.pageUrl ? (
        <Favicon iconUrl={address.iconUrl} pageUrl={address.pageUrl} size={FIELD_ICON} />
      ) : (
        <Symbol name="magnifyingglass" size={materialSize.icon} color={scheme.onSurfaceVariant} />
      )}
      <Text testID={testID} numberOfLines={1} ellipsizeMode="tail" style={[materialType.bodyLarge, styles.host, { color: scheme.onSurface }]}>
        {address.host}
      </Text>
    </>
  );
}

function OverviewControls({ scheme, search, incognito, privateCount = 0, onCloseIncognito, onCloseAll, canReopen, menusShown, onMenu }: OverviewProps & { scheme: MaterialScheme }) {
  const { input, text, change, focus, blur } = search;
  const fabLabel = incognito ? actionWords.newIncognitoTab : actionWords.newTab;
  const closesIncognito = menusShown && privateCount > 0 && onCloseIncognito !== undefined;
  const closeItems = onCloseIncognito ? [{ label: incognitoWords.closeIncognitoTabs, icon: "xmark" as const, destructive: true, onPress: onCloseIncognito }] : [];
  return (
    <>
      <MenuTrigger
        items={closeItems}
        trigger="longPress"
        frost={null}
        haptic={menuOpenedHaptic}
        disabled={!closesIncognito}
        onOpen={() => onMenu(true)}
        onClose={() => onMenu(false)}
        place={{ bottom: materialBottomBar.field + MATERIAL_DECK.keyboardGap, left: 0 }}
        style={styles.fabSlot}
      >
        {({ onLongPress }) => (
          <MaterialIconButton
            testID="materialDeckIncognito"
            label="Incognito"
            value={{ text: incognito ? "On" : "Off" }}
            hint={incognito ? "Shows your tabs." : "Shows your Incognito tabs."}
            scheme={scheme}
            onPress={switchDeckIncognito}
            onLongPress={closesIncognito && onLongPress ? () => onLongPress() : undefined}
            longPressLabel={closesIncognito ? incognitoWords.closeIncognitoTabs : undefined}
          >
            <IncognitoEyes incognito={incognito} size={materialSize.icon} color={scheme.onSurfaceVariant} />
          </MaterialIconButton>
        )}
      </MenuTrigger>
      <Pressable accessible={false} onPress={() => input.current?.focus()} style={[styles.fieldContainer, styles.fieldPressable, { backgroundColor: scheme.surfaceContainerHigh }]} testID="materialDeckSearch">
        <View pointerEvents="none">
          <Symbol name="magnifyingglass" size={materialSize.icon} color={scheme.onSurfaceVariant} />
        </View>
        <TextInput
          ref={input}
          testID="deckSearchField"
          accessibilityLabel="Search Tabs"
          placeholder="Search Tabs"
          placeholderTextColor={scheme.onSurfaceVariant}
          cursorColor={scheme.secondary}
          selectionColor={withAlpha(scheme.secondary, 0.4)}
          value={text}
          onChangeText={change}
          onFocus={focus}
          onBlur={blur}
          onSubmitEditing={() => input.current?.blur()}
          autoCapitalize="none"
          autoCorrect={false}
          returnKeyType="search"
          style={[materialType.bodyLarge, styles.field, { color: scheme.onSurface }]}
        />
        {text ? <MaterialBarIconButton testID="materialDeckSearchClear" icon="xmark" label={actionWords.clearText} scheme={scheme} onPress={() => change("")} /> : null}
      </Pressable>
      <MenuTrigger
        items={plusMenuItems(incognito, canReopen, onCloseAll)}
        trigger="longPress"
        frost={null}
        privately={incognito}
        haptic={menuOpenedHaptic}
        disabled={!menusShown}
        onOpen={() => onMenu(true)}
        onClose={() => onMenu(false)}
        place={{ bottom: materialBottomBar.field + MATERIAL_DECK.keyboardGap, right: 0 }}
        style={styles.fabSlot}
      >
        {({ onLongPress }) => (
          <MaterialIconButton
            testID="materialDeckFab"
            icon="plus"
            label={fabLabel}
            hint={menusShown ? "Touch and hold for more options." : undefined}
            longPressLabel={menusShown && onLongPress ? "More Options" : undefined}
            scheme={scheme}
            onPress={newTab}
            onLongPress={menusShown && onLongPress ? () => onLongPress() : undefined}
          />
        )}
      </MenuTrigger>
    </>
  );
}

function StartControls({ scheme, incognito, onSearch }: MaterialStartBarProps & { scheme: MaterialScheme }) {
  const field = useMaterialRipple();
  return (
    <View style={styles.fieldContainer}>
      <Pressable
        testID="materialStartSearch"
        accessibilityRole="button"
        accessibilityLabel={incognito ? actionWords.newIncognitoTab : actionWords.newTab}
        accessibilityHint="Opens search."
        android_ripple={field}
        onPress={onSearch}
        style={[styles.fieldContainer, styles.fieldPressable, styles.startField, { backgroundColor: scheme.surfaceContainerHigh }]}
      >
        <Symbol name="magnifyingglass" size={materialSize.icon} color={scheme.onSurfaceVariant} />
        <Text numberOfLines={1} style={[materialType.bodyLarge, styles.host, { color: scheme.onSurfaceVariant }]}>
          Search or type address
        </Text>
      </Pressable>
    </View>
  );
}

export function MaterialBarIconButton({ testID, icon, label, hint, scheme, turned = false, onPress }: { testID: string; icon: SymbolName; label: string; hint?: string; scheme: MaterialScheme; turned?: boolean; onPress: () => void }) {
  return <MaterialIconButton testID={testID} icon={icon} label={label} hint={hint} scheme={scheme} turned={turned} onPress={onPress} />;
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center", gap: materialBottomBar.gap, paddingHorizontal: materialBottomBar.pad, height: materialBottomBar.height, borderRadius: materialShape.full, elevation: 3 },
  fieldContainer: { flex: 1, height: materialBottomBar.field, borderRadius: materialShape.full, overflow: "hidden" },
  fieldPressable: { flexDirection: "row", alignItems: "center", gap: 8, paddingLeft: 12, paddingRight: 4 },
  startField: { paddingRight: 16 },
  field: { flex: 1, paddingVertical: 0, includeFontPadding: false },
  fabSlot: { width: materialBottomBar.field, height: materialBottomBar.field },
  host: { flex: 1 },
  docked: { opacity: 0 },
  iconSlot: { width: materialSize.touchTarget, height: materialSize.touchTarget },
  navGroup: { flexDirection: "row", alignItems: "center", height: materialSize.touchTarget },
  countBox: { minWidth: TAB_COUNT_BOX, height: TAB_COUNT_BOX, borderWidth: 2, borderRadius: materialShape.extraSmall, alignItems: "center", justifyContent: "center", paddingHorizontal: 2 },
  count: { textAlign: "center" },
});
