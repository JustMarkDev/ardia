import { createContext, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { BackHandler, Platform, Pressable, ScrollView, StyleSheet, Text, View, useWindowDimensions, type ScrollViewInstance, type StyleProp, type ViewStyle, type ViewInstance } from "react-native";
import { lookIsNative, MaterialMenuView, materialMenuIsNative, type MaterialMenuItem } from "@ardia/phone-native";
import Animated, { Easing, runOnJS, useAnimatedStyle, useSharedValue, withDelay, withSpring, withTiming } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { withAlpha } from "../../lib/color";
import { menuTint } from "../../lib/menuTint";
import { insetRect, keepAbove, MENU_MARGIN, menuAt, menuHeight, menuOnTrigger, menuShrink, roomAbove, type MenuAlign, type MenuLimits, type Point, type Rect } from "../../lib/menuPlace";
import { useReduceMotion } from "./contrast";
import { focusForScreenReader } from "./coverFocus";
import { useDesign } from "./design";
import { FabricCatchUp } from "./FabricCatchUp";
import { LookFrost, SURFACES_FROST, useSolidChrome, usesGlass } from "./LookViews";
import { MATERIAL_STATE } from "./materialRoles";
import { MATERIAL_MENU_GROUP_GAP, materialMenuFill, materialMenuGroups, materialMenuHeight, materialMenuWidth, useMaterialBack } from "./MaterialSurfaces";
import { useMaterialTheme } from "./materialTheme";
import { materialMotion, materialMove, materialShape, materialSize, materialType } from "./materialTokens";
import { materialSymbolFor, materialSymbolIcon } from "./MaterialSymbol";
import { menuSfName } from "./sfSymbolNames";
import { menuMotion, reducedMotionMs } from "./motion";
import { measureAnchor, Portal, useOverlayFrame, usePortalLeaving, usePortalLeft } from "./Overlay";
import { Symbol } from "./Symbol";
import type { SymbolName } from "./symbolPaths";
import { useTheme } from "./theme";
import { drawnMenuInk as menuInk, drawnMenuLook as menuLook } from "./menuTokens";
import { concentricRadius, font, ink, smoothCorners, startLayout } from "./tokens";

export type MenuAction = { label: string; icon?: SymbolName; systemImage?: string; destructive?: boolean; checked?: boolean; disabled?: boolean; dot?: boolean; onPress: () => void };

export type MenuSubmenu = { label: string; icon?: SymbolName; systemImage?: string; disabled?: boolean; children: MenuItem[] };

export type MenuItem = MenuAction | MenuSubmenu | "divider" | { heading: string };

export const isSubmenu = (item: MenuAction | MenuSubmenu): item is MenuSubmenu => "children" in item;

export const submenuPage = (submenu: MenuSubmenu): MenuItem[] => [{ heading: submenu.label }, ...submenu.children];

let drawnMenuOpened: (privately: boolean) => void = () => undefined;

export const onDrawnMenuOpened = (handler: (privately: boolean) => void) => {
  drawnMenuOpened = handler;
};

export const countDrawnMenuOpened = (privately = false) => drawnMenuOpened(privately);

let drawnMenuActionChosen: (privately: boolean) => void = () => undefined;

export const onDrawnMenuActionChosen = (handler: (privately: boolean) => void) => {
  drawnMenuActionChosen = handler;
};

const MENU_SCALE_STEPS = 50;

export type MenuPlacer = (height: number, keepBelow?: boolean, pageWidth?: number) => { place: ViewStyle; origin: string; maxHeight?: number; shrink?: { x: number; y: number }; anchor?: Rect };

const MenuFrostContext = createContext<string | null>(SURFACES_FROST);

export const MenuFrostProvider = MenuFrostContext.Provider;

export const useMenuFrost = () => useContext(MenuFrostContext);

const MenuFloorContext = createContext<number | null>(null);

export const MenuFloorProvider = MenuFloorContext.Provider;

export const useMenuFloor = () => useContext(MenuFloorContext);

const PRESS = menuLook.pressInset;

const MATERIAL = !menuLook.frosted;
const FROSTED = Platform.OS !== "android" && menuLook.frosted;

export const menuDrawsGlass = (frost: "thin" | "glass", source: string | null, nativeLook: boolean, nativeGlass: boolean, solidChrome: boolean) => frost === "glass" && source !== null && nativeLook && nativeGlass && !solidChrome;

function useMenuGlass(source: string | null) {
  const solidChrome = useSolidChrome();
  return FROSTED && menuDrawsGlass(menuLook.frost, source, lookIsNative(), usesGlass(), solidChrome);
}

const CHECK_TRAILING = menuLook.checkSide === "trailing";

const SCRIM_ACCESSIBILITY = Platform.OS === "android" ? ({ accessible: false, importantForAccessibility: "no" } as const) : ({ accessibilityLabel: "Dismiss" } as const);
const CHECK_SHIFT = CHECK_TRAILING ? 0 : menuLook.labelInsetChecked - menuLook.labelInset;

type Props = { items: MenuItem[]; place?: ViewStyle; placer?: MenuPlacer; anchorRect?: Rect | null; onDismiss: (chosen?: boolean) => void; dimmed?: boolean; origin?: string; frost?: string | null; glassSource?: string; shown?: boolean; privately?: boolean; spaceTint?: string | null };

const menuDot = { width: startLayout.pageDot, height: startLayout.pageDot, borderRadius: startLayout.pageDot / 2 } as const;

export function Menu(props: Props) {
  if (useDesign() === "material") return materialMenuIsNative() ? <NativeMaterialMenu {...props} /> : <MaterialMenu {...props} />;
  return <ClassicMenu {...props} />;
}

function convertMaterialItems(items: MenuItem[], prefix: string, actions: Map<string, () => void>): MaterialMenuItem[] {
  return items.map((item, index) => {
    const id = `${prefix}${index}`;
    if (item === "divider") return { kind: "divider" };
    if ("heading" in item) return { kind: "heading", label: item.heading };
    const drawn = item.icon ? materialSymbolFor(item.icon) : null;
    const iconData = drawn ? materialSymbolIcon(drawn) : null;
    const systemImage = item.systemImage ?? menuSfName(item.icon);
    if (isSubmenu(item)) {
      return {
        kind: "submenu",
        id,
        label: item.label,
        iconViewBox: iconData?.viewBox,
        iconPaths: iconData?.paths,
        systemImage,
        disabled: item.disabled,
        children: convertMaterialItems(item.children, `${id}.`, actions),
      };
    }
    actions.set(id, item.onPress);
    return {
      kind: "action",
      id,
      label: item.label,
      iconViewBox: iconData?.viewBox,
      iconPaths: iconData?.paths,
      systemImage,
      destructive: item.destructive,
      checked: item.checked,
      disabled: item.disabled,
      dot: item.dot,
    };
  });
}

function NativeMaterialMenu({ items, place, placer, anchorRect, onDismiss, origin = "top", shown = true, privately = false }: Props) {
  const { scheme, dark } = useMaterialTheme(privately);
  const leaving = usePortalLeaving();
  const left = usePortalLeft();
  const window = useWindowDimensions();
  const insets = useSafeAreaInsets();
  const dismissed = useRef(false);
  const { nativeItems, actions } = useMemo(() => {
    const map = new Map<string, () => void>();
    return { nativeItems: convertMaterialItems(items, "", map), actions: map };
  }, [items]);

  const handleDismiss = () => {
    if (dismissed.current) return;
    dismissed.current = true;
    onDismiss();
  };

  useEffect(() => {
    countDrawnMenuOpened(privately);
  }, []);

  const openedWidth = useRef(window.width);
  useEffect(() => {
    if (openedWidth.current !== window.width) handleDismiss();
  }, [window.width]);

  useEffect(() => {
    if (!leaving) return;
    const timer = setTimeout(left, materialMotion.menuExit.durationMs);
    return () => clearTimeout(timer);
  }, [leaving, left]);

  const width = Math.min(materialMenuWidth(items), Math.max(1, window.width - insets.left - insets.right - MENU_MARGIN * 2));
  const spot = !anchorRect && placer ? placer(materialMenuHeight(items, false), undefined, width) : { place: place ?? {}, origin };
  const resolvedAnchor = anchorRect ?? spot.anchor ?? null;
  const anchorStyle: ViewStyle = resolvedAnchor
    ? {
        position: "absolute",
        left: resolvedAnchor.x,
        top: resolvedAnchor.y,
        width: Math.max(1, resolvedAnchor.width),
        height: Math.max(1, resolvedAnchor.height),
      }
    : {
        position: "absolute",
        left: spot.place.left,
        right: spot.place.right,
        top: spot.place.top,
        bottom: spot.place.bottom,
        width: 1,
        height: 1,
      };
  const preferAbove = resolvedAnchor ? resolvedAnchor.y > window.height * 0.6 : spot.origin.includes("bottom");

  const handleSelect = (id: string) => {
    if (dismissed.current) return;
    dismissed.current = true;
    drawnMenuActionChosen(privately);
    const run = actions.get(id);
    onDismiss(true);
    run?.();
  };

  return (
    <MaterialMenuView
      testID="materialMenu"
      pointerEvents="none"
      style={anchorStyle}
      expanded={shown && !leaving}
      preferAbove={preferAbove}
      items={nativeItems}
      appearance={{ dark, scheme }}
      onSelect={handleSelect}
      onDismiss={handleDismiss}
    />
  );
}

function MaterialMenu({ items, place, placer, onDismiss, origin = "top", shown = true, privately = false }: Props) {
  const { scheme, dark } = useMaterialTheme(privately);
  const fill = materialMenuFill(scheme, dark);
  const ripple = { color: withAlpha(scheme.onSurface, MATERIAL_STATE.pressed), borderless: false, foreground: true };
  const reduceMotion = useReduceMotion();
  const [pages, setPages] = useState<MenuSubmenu[]>([]);
  const page = pages[pages.length - 1] ?? null;
  const openPage = (submenu: MenuSubmenu) => setPages((now) => [...now, submenu]);
  const backPage = () => setPages((now) => now.slice(0, -1));
  const leaving = usePortalLeaving();
  const left = usePortalLeft();
  const rows = page ? page.children : items;
  const window = useWindowDimensions();
  const insets = useSafeAreaInsets();
  const width = Math.min(materialMenuWidth(rows), Math.max(1, window.width - insets.left - insets.right - MENU_MARGIN * 2));
  const [content, setContent] = useState<number | null>(null);
  const revealed = shown && (placer === undefined || content !== null);
  const side = useRef<boolean | undefined>(undefined);
  const spot = placer ? placer(content ?? materialMenuHeight(rows, page !== null), side.current, width) : { place: place ?? {}, origin, maxHeight: undefined, shrink: undefined };
  if (revealed && placer && side.current === undefined) side.current = spot.origin.includes("top");
  const firstRow = useRef<ViewInstance>(null);
  const rowsScroll = useRef<ScrollViewInstance>(null);
  const chosen = useRef(false);
  const openedWidth = useRef(window.width);
  useLayoutEffect(() => {
    rowsScroll.current?.scrollTo({ y: 0, animated: false });
  }, [page]);
  useEffect(() => {
    if (openedWidth.current !== window.width) onDismiss();
  }, [window.width]);
  useEffect(() => {
    countDrawnMenuOpened(privately);
  }, []);
  useEffect(() => {
    if (!revealed || leaving) return;
    return focusForScreenReader(() => firstRow.current);
  }, [revealed, page, leaving]);
  useMaterialBack(!leaving, { onCommit: () => (page ? backPage() : onDismiss()), onSwipe: privately ? () => undefined : undefined });
  const opened = useSharedValue(reduceMotion ? 1 : 0);
  useEffect(() => {
    if (!revealed || leaving || reduceMotion) return;
    opened.value = materialMove(1, materialMotion.menuEnter.easing, materialMotion.menuEnter.durationMs);
  }, [revealed]);
  useEffect(() => {
    if (!leaving) return;
    const exitMs = reduceMotion ? reducedMotionMs(materialMotion.menuExit.durationMs) : materialMotion.menuExit.durationMs;
    if (exitMs === 0) {
      opened.value = 0;
      left();
      return;
    }
    opened.value = materialMove(0, materialMotion.menuExit.easing, exitMs, (finished) => {
      "worklet";
      if (finished) runOnJS(left)();
    });
  }, [leaving]);
  const enter = useAnimatedStyle(() => ({
    opacity: leaving ? opened.value : revealed ? Math.min(1, opened.value * 3) : 0,
    transform: [{ scaleY: 0.8 + 0.2 * opened.value }],
  }));
  const openingScale = () => {
    "worklet";
    return Math.round(opened.value * MENU_SCALE_STEPS) / MENU_SCALE_STEPS;
  };
  const choose = (action: () => void) => {
    if (chosen.current) return;
    chosen.current = true;
    drawnMenuActionChosen(privately);
    onDismiss(true);
    action();
  };
  const firstEnabled = page ? -1 : rows.findIndex((item) => typeof item === "object" && !("heading" in item) && !item.disabled);
  const rowGroups = materialMenuGroups(rows);
  const groups = page && rowGroups.length === 0 ? [[]] : rowGroups;
  return (
    <View style={StyleSheet.absoluteFill} pointerEvents={revealed && !leaving ? "auto" : "none"} collapsable={false} accessibilityElementsHidden={!revealed || leaving} importantForAccessibility={revealed && !leaving ? "auto" : "no-hide-descendants"}>
      <Pressable testID="drawnMenuScrim" {...SCRIM_ACCESSIBILITY} style={[StyleSheet.absoluteFill, { backgroundColor: ink.clear }]} onPress={() => onDismiss()} />
      <Animated.View
        testID="materialMenu"
        accessibilityRole="menu"
        accessibilityViewIsModal
        style={[materialStyles.menu, { transformOrigin: spot.origin }, spot.place, { width: Math.min(width, typeof spot.place.width === "number" ? spot.place.width : width) }, spot.maxHeight === undefined ? null : { maxHeight: spot.maxHeight }, revealed ? null : styles.unseen, enter]}
      >
        <ScrollView ref={rowsScroll} testID="drawnMenuRows" keyboardShouldPersistTaps="handled" style={styles.scroll} contentContainerStyle={materialStyles.groups} bounces={false} overScrollMode="never" onContentSizeChange={(_width, height) => setContent(height)}>
          {groups.map((group, groupIndex) => (
            <View key={groupIndex} testID="materialMenuGroup" style={[materialStyles.menuGroup, { backgroundColor: fill }]}>
              {page && groupIndex === 0 ? (
                <Pressable ref={firstRow} accessibilityRole="button" accessibilityLabel={`Back, ${page.label}`} android_ripple={ripple} onPress={backPage} style={materialStyles.menuItem}>
                  <Symbol name="chevronLeft" size={materialSize.icon} color={scheme.onSurfaceVariant} />
                  <Text numberOfLines={1} style={[materialType.titleSmall, materialStyles.menuLabel, { color: scheme.onSurface }]}>
                    {page.label}
                  </Text>
                </Pressable>
              ) : null}
              {group.map(({ entry, index }) => {
                if ("heading" in entry)
                  return (
                    <Text key={`h${index}`} accessibilityRole="header" style={[materialType.titleSmall, materialStyles.menuHeading, { color: scheme.onSurfaceVariant }]}>
                      {entry.heading}
                    </Text>
                  );
                if (isSubmenu(entry)) {
                  const color = entry.disabled ? withAlpha(scheme.onSurface, MATERIAL_STATE.disabledContent) : scheme.onSurface;
                  const iconColor = entry.disabled ? color : scheme.onSurfaceVariant;
                  return (
                    <Pressable
                      key={`${index}:${entry.label}`}
                      ref={index === firstEnabled ? firstRow : undefined}
                      accessibilityRole="menuitem"
                      accessibilityLabel={entry.label}
                      accessibilityState={{ disabled: entry.disabled, expanded: false }}
                      disabled={entry.disabled}
                      android_ripple={ripple}
                      onPress={() => openPage(entry)}
                      style={materialStyles.menuItem}
                    >
                      {entry.icon ? <Symbol name={entry.icon} size={materialSize.icon} color={iconColor} /> : null}
                      <Text numberOfLines={1} style={[materialType.labelLarge, materialStyles.menuLabel, { color }]}>
                        {entry.label}
                      </Text>
                      <Symbol name="chevronRight" size={materialSize.icon} color={iconColor} />
                    </Pressable>
                  );
                }
                const color = entry.disabled ? withAlpha(scheme.onSurface, MATERIAL_STATE.disabledContent) : entry.destructive ? scheme.error : scheme.onSurface;
                const iconColor = entry.disabled ? color : entry.destructive ? scheme.error : scheme.onSurfaceVariant;
                return (
                  <Pressable
                    key={`${index}:${entry.label}`}
                    ref={index === firstEnabled ? firstRow : undefined}
                    accessibilityRole="menuitem"
                    accessibilityLabel={entry.label}
                    accessibilityState={{ checked: entry.checked, disabled: entry.disabled }}
                    disabled={entry.disabled}
                    android_ripple={ripple}
                    onPress={() => choose(entry.onPress)}
                    style={materialStyles.menuItem}
                  >
                    {entry.icon ? <Symbol name={entry.icon} size={materialSize.icon} color={iconColor} /> : null}
                    <Text numberOfLines={1} style={[materialType.labelLarge, materialStyles.menuLabel, { color }]}>
                      {entry.label}
                    </Text>
                    {entry.dot ? <View testID="menuItemDot" style={[menuDot, { backgroundColor: scheme.primary }]} /> : null}
                    {entry.checked ? <Symbol name="checkmark" size={materialSize.icon} color={scheme.primary} /> : null}
                  </Pressable>
                );
              })}
            </View>
          ))}
        </ScrollView>
        {revealed && !leaving && !reduceMotion ? <FabricCatchUp motion={openingScale} testID="menuFabricCatchUp" /> : null}
      </Animated.View>
    </View>
  );
}

function ClassicMenu({ items, place, placer, onDismiss, dimmed = false, origin = "top", frost, glassSource, shown = true, privately = false, spaceTint }: Props) {
  const theme = useTheme();
  const menuDark = theme.dark;
  const tint = spaceTint && !privately ? menuTint(spaceTint, menuDark) : null;
  const basePaint = menuDark ? menuInk.dark : menuInk.light;
  const paint = tint ? { ...basePaint, icon: tint.accent } : basePaint;
  const reduceMotion = useReduceMotion();
  const frostAround = useMenuFrost();
  const frostSource = frost === undefined ? frostAround : frost;
  const glassFace = useMenuGlass(glassSource ?? frostSource);
  const source = glassFace ? glassSource ?? frostSource : frostSource;
  const [pages, setPages] = useState<MenuSubmenu[]>([]);
  const page = pages[pages.length - 1] ?? null;
  const openPage = (submenu: MenuSubmenu) => setPages((now) => [...now, submenu]);
  const backPage = () => setPages((now) => now.slice(0, -1));
  const leaving = usePortalLeaving();
  const left = usePortalLeft();
  const rows = page ? page.children : items;
  const [content, setContent] = useState<number | null>(null);
  const revealed = shown && (placer === undefined || content !== null);
  const side = useRef<boolean | undefined>(undefined);
  const spot = placer ? placer(content ?? menuHeight(rows, menuLook) + (page ? menuLook.row : 0), side.current) : { place: place ?? {}, origin, maxHeight: undefined, shrink: undefined };
  const shrinkX = spot.shrink?.x ?? menuMotion.fromScale;
  const shrinkY = spot.shrink?.y ?? menuMotion.fromScale;
  const fromScale = menuMotion.fromScale;
  if (revealed && placer && side.current === undefined) side.current = spot.origin.includes("top");
  const firstRow = useRef<ViewInstance>(null);
  const chosen = useRef(false);
  const window = useWindowDimensions();
  const openedWidth = useRef(window.width);
  useEffect(() => {
    if (openedWidth.current !== window.width) onDismiss();
  }, [window.width]);
  useEffect(() => {
    countDrawnMenuOpened(privately);
  }, []);
  useEffect(() => {
    if (!revealed || leaving) return;
    return focusForScreenReader(() => firstRow.current);
  }, [revealed, page, leaving]);
  useEffect(() => {
    if (leaving) return;
    const back = BackHandler.addEventListener("hardwareBackPress", () => {
      if (page) backPage();
      else onDismiss();
      return true;
    });
    return () => back.remove();
  }, [onDismiss, page, leaving]);
  const opened = useSharedValue(reduceMotion ? 1 : 0);
  const closed = useSharedValue(0);
  const glass = useSharedValue(1);
  const shownContent = useSharedValue(1);
  const dim = useSharedValue(reduceMotion ? 1 : 0);
  useEffect(() => {
    if (!revealed || leaving || reduceMotion) return;
    opened.value = withSpring(1, menuMotion.open);
    dim.value = withTiming(1, { duration: menuMotion.heldOpen });
  }, [revealed]);
  useEffect(() => {
    if (!leaving) return;
    const closing = dimmed ? menuMotion.heldClose : menuMotion.close;
    if (reduceMotion) {
      glass.value = withTiming(0, { duration: menuMotion.contentFade }, (finished) => finished && runOnJS(left)());
      shownContent.value = withTiming(0, { duration: menuMotion.contentFade });
      dim.value = withTiming(0, { duration: menuMotion.contentFade });
      return;
    }
    closed.value = withTiming(1, { duration: closing, easing: Easing.linear });
    glass.value = dimmed ? withTiming(0, { duration: closing, easing: Easing.in(Easing.cubic) }, (finished) => finished && runOnJS(left)()) : withDelay(closing - menuMotion.glassFade, withTiming(0, { duration: menuMotion.glassFade }, (finished) => finished && runOnJS(left)()));
    shownContent.value = withTiming(0, { duration: dimmed ? closing : menuMotion.contentFade });
    dim.value = withTiming(0, { duration: menuMotion.heldClose });
  }, [leaving]);
  const grow = useAnimatedStyle(() => {
    const open = fromScale + (1 - fromScale) * opened.value;
    return { transform: [{ scaleX: open * (1 + (shrinkX - 1) * closed.value) }, { scaleY: open * (1 + (shrinkY - 1) * closed.value) }] };
  });
  const openingScale = () => {
    "worklet";
    return Math.round(opened.value * MENU_SCALE_STEPS) / MENU_SCALE_STEPS;
  };
  const dimStyle = useAnimatedStyle(() => ({ opacity: dim.value }));
  const fade = useAnimatedStyle(() => ({ opacity: glass.value }));
  const rowsFade = useAnimatedStyle(() => ({ opacity: shownContent.value }));
  const choose = (action: () => void) => {
    if (chosen.current) return;
    chosen.current = true;
    drawnMenuActionChosen(privately);
    onDismiss(true);
    action();
  };
  const firstEnabled = page ? -1 : rows.findIndex((item) => typeof item === "object" && !("heading" in item) && !item.disabled);
  const checks = rows.some((item) => typeof item === "object" && !("heading" in item) && !isSubmenu(item) && item.checked === true);
  const leading = menuLook.iconSide === "leading";
  const shift = checks ? CHECK_SHIFT : 0;
  const iconsShown = !MATERIAL || page !== null || rows.every((item) => typeof item !== "object" || "heading" in item || item.icon !== undefined);
  const iconGutter = (MATERIAL && page !== null) || (!MATERIAL && iconsShown && rows.some((item) => typeof item === "object" && !("heading" in item) && item.icon !== undefined));
  const labelLeft = (icon: boolean) => ((icon || iconGutter) && leading ? menuLook.labelInsetIcon : menuLook.labelInset) + shift - PRESS;
  const iconLeft = menuLook.iconCentre + shift - PRESS - menuLook.iconSlot / 2;
  const pressed = (on: boolean, disabled?: boolean) => [styles.row, on && !MATERIAL ? { backgroundColor: paint.highlight } : null, disabled ? styles.disabled : null];
  const ripple = MATERIAL ? { android_ripple: { color: paint.highlight } } : null;
  const label = (text: string, color: string, bold = false) => (
    <Text numberOfLines={menuLook.labelLines} style={[menuLook.label, styles.label, bold ? styles.bold : null, { color }]}>
      {text}
    </Text>
  );
  const drawn = rows.map((item, index) => {
    if (item === "divider")
      return (
        <View key={`d${index}`} testID="drawnMenuGap" style={styles.divider}>
          {menuLook.dividerLine > 0 ? <View testID="drawnMenuRule" style={[styles.dividerLine, { backgroundColor: paint.divider }]} /> : null}
        </View>
      );
    if ("heading" in item)
      return (
        <Text key={`h${index}`} accessibilityRole="header" style={[font.footnote, styles.heading, { paddingLeft: labelLeft(false) + PRESS, color: paint.heading }]}>
          {item.heading}
        </Text>
      );
    const icon = leading && iconsShown && item.icon ? item.icon : null;
    if (isSubmenu(item))
      return (
        <Pressable
          key={`${index}:${item.label}`}
          ref={index === firstEnabled ? firstRow : undefined}
          accessibilityRole="menuitem"
          accessibilityLabel={item.label}
          accessibilityState={{ disabled: item.disabled, expanded: false }}
          disabled={item.disabled}
          onPress={() => openPage(item)}
          {...ripple}
          style={({ pressed: on }) => [...pressed(on, item.disabled), { paddingLeft: labelLeft(icon !== null), paddingRight: styles.chevronRoom.paddingRight }]}
        >
          {icon ? <MenuIcon name={icon} color={paint.icon} left={iconLeft} /> : null}
          {label(item.label, paint.label)}
          <View style={styles.chevron}>
            <Symbol name="chevronRight" size={menuLook.chevronSize} color={paint.label} />
          </View>
        </Pressable>
      );
    const color = item.destructive ? paint.destructive : paint.label;
    return (
      <Pressable
        key={`${index}:${item.label}`}
        ref={index === firstEnabled ? firstRow : undefined}
        accessibilityRole="menuitem"
        accessibilityLabel={item.label}
        accessibilityState={{ checked: item.checked, disabled: item.disabled }}
        disabled={item.disabled}
        onPress={() => choose(item.onPress)}
        {...ripple}
        style={({ pressed: on }) => [...pressed(on, item.disabled), { paddingLeft: labelLeft(icon !== null) }, CHECK_TRAILING && checks ? styles.checkRoom : null]}
      >
        {item.checked ? (
          <View style={CHECK_TRAILING ? styles.checkTrailing : styles.check}>
            <Symbol name="checkmark" size={menuLook.checkSize} color={color} />
          </View>
        ) : null}
        {icon ? <MenuIcon name={icon} color={item.destructive ? color : paint.icon} left={iconLeft} /> : null}
        {label(item.label, color)}
        {item.dot ? <View testID="menuItemDot" style={[menuDot, { backgroundColor: theme.spaceAccent }]} /> : null}
        {!leading && item.icon ? <Symbol name={item.icon} size={menuLook.iconSize} color={color} /> : null}
      </Pressable>
    );
  });
  return (
    <View style={StyleSheet.absoluteFill} pointerEvents={revealed && !leaving ? "auto" : "none"} collapsable={false} accessibilityElementsHidden={!revealed || leaving} importantForAccessibility={revealed && !leaving ? "auto" : "no-hide-descendants"}>
      {dimmed && !MATERIAL ? <Animated.View pointerEvents="none" style={[StyleSheet.absoluteFill, { backgroundColor: paint.dim }, dimStyle]} /> : null}
      <Pressable testID="drawnMenuScrim" {...SCRIM_ACCESSIBILITY} style={[StyleSheet.absoluteFill, { backgroundColor: ink.clear }]} onPress={() => onDismiss()} />
      <Animated.View pointerEvents="box-none" style={[StyleSheet.absoluteFill, fade]}>
      <Animated.View
        testID="drawnMenu"
        accessibilityRole="menu"
        accessibilityViewIsModal
        style={[styles.panel, { boxShadow: menuLook.shadow, borderColor: glassFace ? ink.clear : paint.rim, transformOrigin: spot.origin }, spot.place, spot.maxHeight === undefined ? null : { maxHeight: spot.maxHeight }, revealed ? null : styles.unseen, grow]}
      >
        <MenuMaterial source={source} glass={glassFace} privately={privately} dark={menuDark} fill={paint.fill} solid={paint.solid} radius={concentricRadius(menuLook.radius, menuLook.rim)} style={[styles.material, spot.maxHeight === undefined ? null : { maxHeight: spot.maxHeight - 2 * menuLook.rim }]}>
          {!FROSTED || glassFace ? null : <View pointerEvents="none" style={[styles.specular, { backgroundColor: paint.specular }]} />}
          {tint ? <View testID="drawnMenuTint" pointerEvents="none" style={[StyleSheet.absoluteFill, { backgroundColor: tint.wash }]} /> : null}
          <ScrollView testID="drawnMenuRows" keyboardShouldPersistTaps="handled" style={styles.scroll} contentContainerStyle={styles.rows} bounces={false} overScrollMode="never" onContentSizeChange={(_width, height) => setContent(height + 2 * menuLook.rim)}>
          <Animated.View style={rowsFade}>
          {page ? (
            <Pressable ref={firstRow} accessibilityRole="button" accessibilityLabel={`Back, ${page.label}`} onPress={backPage} {...ripple} style={({ pressed: on }) => [...pressed(on), { paddingLeft: labelLeft(true) }]}>
              <MenuIcon name="chevronLeft" color={paint.icon} left={iconLeft} />
              {label(page.label, paint.label, true)}
            </Pressable>
          ) : null}
          {drawn}
          </Animated.View>
          </ScrollView>
        </MenuMaterial>
        {revealed && !leaving && !reduceMotion ? <FabricCatchUp motion={openingScale} testID="menuFabricCatchUp" /> : null}
      </Animated.View>
      </Animated.View>
    </View>
  );
}

export function MenuMaterial({ source, glass = false, privately = false, dark, fill, solid, radius, style, children }: { source: string | null; glass?: boolean; privately?: boolean; dark: boolean; fill: string; solid: string; radius: number; style?: StyleProp<ViewStyle>; children: ReactNode }) {
  if (!FROSTED || !source || !lookIsNative()) return <View style={[style, { backgroundColor: solid, borderRadius: radius }]}>{children}</View>;
  return (
    <LookFrost source={source} variant={glass ? "glass" : "thin"} privately={privately} overlay={glass} cornerRadius={radius} fill={ink.clear} dark={dark} style={style}>
      {glass ? null : <View testID="menuMaterialFill" pointerEvents="none" style={[StyleSheet.absoluteFill, { backgroundColor: fill }]} />}
      {children}
    </LookFrost>
  );
}

function MenuIcon({ name, color, left }: { name: SymbolName; color: string; left: number }) {
  return (
    <View style={[styles.iconSlot, { left }]}>
      <Symbol name={name} size={menuLook.iconSize} color={color} />
    </View>
  );
}

type Insets = { top: number; bottom: number; left: number; right: number };

export function pointPlacer(at: Point, screen: { width: number; height: number }, insets: Insets, width: number, limits?: MenuLimits): MenuPlacer {
  const host = { x: 0, y: 0, width: screen.width, height: screen.height };
  return (height, keepBelow, pageWidth = width) => {
    pageWidth = Math.min(pageWidth, Math.max(1, screen.width - insets.left - insets.right - MENU_MARGIN * 2));
    const spot = menuAt(at, host, insetRect(host, insets), pageWidth, height, MENU_MARGIN, keepBelow, limits);
    return { place: { left: spot.left, top: spot.top, width: pageWidth }, origin: spot.origin, maxHeight: spot.height, anchor: { x: at.x, y: at.y, width: 1, height: 1 } };
  };
}

function triggerPlacer(row: Rect, host: Rect, insets: Insets, width: number, align?: MenuAlign, clearAnchor = false, floor?: number | null): MenuPlacer {
  return (height, keepBelow, pageWidth = width) => {
    if (host.width > 0) pageWidth = Math.min(pageWidth, Math.max(1, host.width - insets.left - insets.right - MENU_MARGIN * 2));
    const room = roomAbove(host.width > 0 ? insetRect(host, insets) : host, floor);
    const spot = keepAbove(menuOnTrigger(row, host, room, pageWidth, height, MENU_MARGIN, keepBelow, align, clearAnchor), floor === null || floor === undefined ? null : floor - host.y - MENU_MARGIN, room.y - host.y + MENU_MARGIN);
    return { place: { left: spot.left, top: spot.top, width: pageWidth }, origin: spot.origin, maxHeight: spot.height, shrink: menuShrink(row, pageWidth, spot.height) };
  };
}

function fixedPlacer(place: ViewStyle, host: Rect, insets: Insets, width: number): MenuPlacer {
  return (height, _keepBelow, pageWidth = width) => {
    if (host.width > 0) pageWidth = Math.min(pageWidth, Math.max(1, host.width - insets.left - insets.right - MENU_MARGIN * 2));
    const room = host.width > 0 ? insetRect(host, insets) : host;
    const safeLeft = room.x - host.x + MENU_MARGIN;
    const safeRight = host.x + host.width - room.x - room.width + MENU_MARGIN;
    const left = host.width > 0 && typeof place.left === "number" ? Math.max(safeLeft, Math.min(place.left, host.width - safeRight - pageWidth)) : place.left;
    const right = host.width > 0 && typeof place.right === "number" ? Math.max(safeRight, Math.min(place.right, host.width - safeLeft - pageWidth)) : place.right;
    const fittedPlace = { ...place, width: pageWidth, left, right };
    if (typeof place.top !== "number") return { place: fittedPlace, origin: place.bottom !== undefined ? "bottom" : "top" };
    const roomTop = room.y + MENU_MARGIN;
    const roomBottom = room.y + room.height - MENU_MARGIN;
    const fitted = Math.min(height, roomBottom - roomTop);
    const top = Math.max(roomTop, Math.min(place.top, roomBottom - fitted)) - host.y;
    return { place: { ...fittedPlace, top }, origin: "top", maxHeight: fitted };
  };
}

const EXIT_SLACK_MS = 32;

export const menuExitMs = (dimmed?: boolean) => (dimmed ? menuMotion.heldClose : menuMotion.close) + EXIT_SLACK_MS;

const widthOf = (place: ViewStyle) => (typeof place.width === "number" ? place.width : menuLook.width);

type FloatingProps = Omit<Props, "shown" | "origin" | "placer" | "place"> & { place?: ViewStyle; anchor?: RefObject<ViewInstance | null>; anchorShift?: number; at?: Point | null; align?: MenuAlign; floor?: number | null };

export function FloatingMenu({ items, place = {}, onDismiss, anchor, anchorShift = 0, at, align, floor, dimmed, frost, privately, spaceTint }: FloatingProps) {
  const material = useDesign() === "material";
  const hostFrame = useOverlayFrame();
  const insets = useSafeAreaInsets();
  const screen = useWindowDimensions();
  const frostAround = useMenuFrost();
  const width = material ? materialMenuWidth(items) : widthOf(place);
  const [measured, setMeasured] = useState<{ host: Rect; row: Rect | null } | null>(null);
  useEffect(() => {
    if (at && !anchor) return;
    let live = true;
    void Promise.all([hostFrame(), anchor ? measureAnchor(anchor) : Promise.resolve(null)]).then(([host, row]) => {
      if (live) setMeasured({ host, row: row && row.height > 0 ? { ...row, y: row.y + anchorShift } : null });
    });
    return () => {
      live = false;
    };
  }, []);
  const heldWithoutPoint = dimmed && !at && measured?.row ? { x: measured.row.x, y: measured.row.y + measured.row.height } : null;
  const point = at ?? heldWithoutPoint;
  const placer = point ? (anchor && !measured ? undefined : pointPlacer(point, screen, insets, width, { control: measured?.row, floor })) : measured ? (measured.row ? triggerPlacer(measured.row, measured.host, insets, width, align, material, floor) : fixedPlacer(place, measured.host, insets, width)) : undefined;
  const anchorRect: Rect | null = point
    ? { x: point.x, y: point.y, width: 1, height: 1 }
    : measured?.row
      ? { x: measured.row.x - measured.host.x, y: measured.row.y - measured.host.y, width: measured.row.width, height: measured.row.height }
      : null;
  return (
    <Portal exitMs={menuExitMs(dimmed)}>
      <Menu items={items} place={{ ...place, width }} placer={placer} anchorRect={anchorRect} shown={placer !== undefined} dimmed={dimmed} privately={privately} spaceTint={spaceTint} frost={frost === undefined ? frostAround : frost} onDismiss={onDismiss} />
    </Portal>
  );
}

const materialStyles = StyleSheet.create({
  menu: { position: "absolute" },
  groups: { gap: MATERIAL_MENU_GROUP_GAP },
  menuGroup: { borderRadius: materialShape.large, paddingVertical: 4, elevation: 3, overflow: "hidden" },
  menuItem: { flexDirection: "row", alignItems: "center", gap: 12, minHeight: materialSize.touchTarget, paddingHorizontal: 12 },
  menuLabel: { flex: 1 },
  menuHeading: { paddingHorizontal: 12, paddingVertical: 8 },
});

const styles = StyleSheet.create({
  panel: { position: "absolute", minWidth: menuLook.width, borderRadius: menuLook.radius, borderWidth: menuLook.rim, ...smoothCorners },
  unseen: { opacity: 0 },
  material: { overflow: "hidden", ...smoothCorners },
  scroll: { flexGrow: 0 },
  rows: { paddingVertical: menuLook.padding / 2 },
  specular: { position: "absolute", top: 0, left: 0, right: 0, height: 1 },
  row: { flexDirection: "row", alignItems: "center", marginHorizontal: PRESS, minHeight: menuLook.row, paddingVertical: (menuLook.row - menuLook.label.lineHeight) / 2, paddingRight: menuLook.labelInset - PRESS, borderRadius: menuLook.pressRadius, ...smoothCorners },
  chevronRoom: { paddingRight: menuLook.trailingInset - PRESS + menuLook.chevronSize + 8 },
  chevron: { position: "absolute", right: menuLook.trailingInset - PRESS, top: 0, bottom: 0, justifyContent: "center" },
  label: { flex: 1 },
  bold: { fontWeight: "600" },
  heading: { minHeight: menuLook.heading, paddingTop: 8, paddingRight: menuLook.labelInset },
  divider: { height: menuLook.divider, justifyContent: "center" },
  dividerLine: { height: menuLook.dividerLine, marginHorizontal: menuLook.dividerInset },
  check: { position: "absolute", left: menuLook.checkLeft - PRESS, top: 0, bottom: 0, justifyContent: "center" },
  checkTrailing: { position: "absolute", right: menuLook.trailingInset - PRESS, top: 0, bottom: 0, justifyContent: "center" },
  checkRoom: { paddingRight: menuLook.trailingInset - PRESS + menuLook.checkSize + 12 },
  iconSlot: { position: "absolute", width: menuLook.iconSlot, top: 0, bottom: 0, alignItems: "center", justifyContent: "center" },
  disabled: { opacity: menuLook.disabledOpacity },
});
