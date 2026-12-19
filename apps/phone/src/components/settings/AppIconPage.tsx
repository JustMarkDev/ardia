import { useContext, useEffect, useState } from "react";
import { Platform, Pressable, StyleSheet, Text, useWindowDimensions, View } from "react-native";
import { APP_ICON_COPY, APP_ICON_STYLE_NAMES, appIconAccessibilityLabel, appIconRows, appIconsInStyle, appIconStylesOffered, appIconSummary, DEFAULT_APP_ICON, nameOf, pickedAppIcon, styleOf, type AppIconStyle } from "../../lib/appIcons";
import { chooseAppIcon, refreshAppIcon, setAppIconTintWithTheme, useAppIcon, useAppIconOffered, useDefaultAppIcon } from "../../state/settings/appIcon";
import { usePreferences } from "../../state/settings/hooks";
import { popSettings, pushSettings } from "../../state/settings/nav";
import { appIconPickerLayout, capsule, concentricRadius, controlSize, font, settingsLayout, space, useDesign, useTheme, Press } from "../ui";
import { AppIconPicture, appIconPictureCorner } from "../ui/AppIconPicture";
import { useMaterialRipple } from "../ui/MaterialSurfaces";
import { useMaterialTheme } from "../ui/materialTheme";
import { materialType } from "../ui/materialTokens";
import { Group, NavRow, SettingsFormColorsContext, SettingsPage, ToggleRow } from "./SettingsKit";

const RING_INSET = appIconPickerLayout.ringGap + appIconPickerLayout.ringStroke;
const RING_SIDE = appIconPickerLayout.tile + RING_INSET * 2;
const RING_CORNER = appIconPictureCorner(appIconPickerLayout.tile) + RING_INSET;
const CLASSIC_SEGMENT = appIconPickerLayout.segmentHeight - space.tight * 2;
const CLASSIC_SLOP = (controlSize.hitTarget - CLASSIC_SEGMENT) / 2;

export function AppIconGroup() {
  const offered = useAppIconOffered();
  const current = useAppIcon((s) => s.current);
  if (!offered) return null;
  return (
    <Group>
      <NavRow title={APP_ICON_COPY.title} value={appIconSummary(current)} onPress={() => pushSettings({ page: "appIcon" })} />
    </Group>
  );
}

export function useShownAppIconStyle(): [AppIconStyle, (style: AppIconStyle) => void, AppIconStyle[]] {
  const current = useAppIcon((s) => s.current);
  const offered = useAppIcon((s) => s.offered);
  const [picked, setPicked] = useState<AppIconStyle | null>(null);
  const styles = appIconStylesOffered(offered);
  const wanted = picked ?? styleOf(current);
  return [styles.includes(wanted) ? wanted : (styles[0] ?? "glass"), setPicked, styles];
}

export function AppIconPage() {
  const offered = useAppIcon((s) => s.offered);
  const current = useAppIcon((s) => pickedAppIcon(s.current));
  const [style, setStyle, styles] = useShownAppIconStyle();
  const { fontScale } = useWindowDimensions();
  const perRow = fontScale >= settingsLayout.accessibilityFontScale ? appIconPickerLayout.roomyPerRow : appIconPickerLayout.perRow;
  useEffect(() => {
    void refreshAppIcon();
  }, []);
  return (
    <SettingsPage title={APP_ICON_COPY.title} onBack={popSettings}>
      <Group footer={Platform.OS === "android" ? APP_ICON_COPY.androidFooter : undefined}>
        {styles.length > 1 ? <StyleSwitch styles={styles} shown={style} onShow={setStyle} /> : null}
        <View accessibilityRole="radiogroup" style={grid.rows}>
          {appIconRows(appIconsInStyle(offered, style), perRow).map((row) => (
            <View key={row.join()} style={grid.row}>
              {row.map((id) => (
                <IconChoice key={id} id={id} selected={id === current} width={`${100 / perRow}%`} />
              ))}
            </View>
          ))}
        </View>
      </Group>
      <TintGroup />
    </SettingsPage>
  );
}

function TintGroup() {
  const tinted = useAppIcon((s) => s.tints.length > 0);
  const on = usePreferences((p) => p.appIconTintWithTheme);
  if (!tinted) return null;
  return (
    <Group footer={APP_ICON_COPY.tintFooter}>
      <ToggleRow title={APP_ICON_COPY.tint} value={on} onChange={setAppIconTintWithTheme} />
    </Group>
  );
}

function StyleSwitch(props: { styles: AppIconStyle[]; shown: AppIconStyle; onShow: (style: AppIconStyle) => void }) {
  const design = useDesign();
  return Platform.OS === "android" && design === "material" ? <MaterialStyleSwitch {...props} /> : <ClassicStyleSwitch {...props} />;
}

function ClassicStyleSwitch({ styles, shown, onShow }: { styles: AppIconStyle[]; shown: AppIconStyle; onShow: (style: AppIconStyle) => void }) {
  const theme = useTheme();
  const thumb = theme.dark ? theme.tileFill : theme.groupFill;
  return (
    <View accessibilityRole="tablist" style={[classic.track, { backgroundColor: theme.tertiaryFill }]}>
      {styles.map((style) => {
        const selected = style === shown;
        return (
          <Pressable key={style} accessibilityRole="tab" accessibilityLabel={APP_ICON_STYLE_NAMES[style]} accessibilityState={{ selected }} hitSlop={{ top: CLASSIC_SLOP, bottom: CLASSIC_SLOP }} onPress={() => onShow(style)} style={classic.slot}>
            {selected ? <View key="thumb" testID="appIconStyleThumb" style={[StyleSheet.absoluteFill, classic.thumb, { backgroundColor: thumb }]} /> : null}
            <Text style={[font.subheadline, selected ? classic.selectedLabel : null, { color: selected ? theme.label : theme.secondaryLabel }]} numberOfLines={1}>
              {APP_ICON_STYLE_NAMES[style]}
            </Text>
          </Pressable>
        );
      })}
    </View>
  );
}

function MaterialStyleSwitch({ styles, shown, onShow }: { styles: AppIconStyle[]; shown: AppIconStyle; onShow: (style: AppIconStyle) => void }) {
  const { dark, scheme } = useMaterialTheme();
  const { Host, SegmentedButton, SingleChoiceSegmentedButtonRow, Text: ComposeText } = require("@expo/ui/jetpack-compose") as typeof import("@expo/ui/jetpack-compose");
  const { fillMaxWidth } = require("@expo/ui/jetpack-compose/modifiers") as typeof import("@expo/ui/jetpack-compose/modifiers");
  const colors = {
    activeContainerColor: scheme.secondaryContainer,
    activeContentColor: scheme.onSecondaryContainer,
    activeBorderColor: scheme.outline,
    inactiveContentColor: scheme.onSurface,
    inactiveBorderColor: scheme.outline,
  };
  return (
    <Host matchContents={{ vertical: true }} style={material.track} colorScheme={dark ? "dark" : "light"}>
      <SingleChoiceSegmentedButtonRow modifiers={[fillMaxWidth()]}>
        {styles.map((style) => (
          <SegmentedButton key={style} selected={style === shown} colors={colors} onClick={() => onShow(style)}>
            <SegmentedButton.Label>
              <ComposeText>{APP_ICON_STYLE_NAMES[style]}</ComposeText>
            </SegmentedButton.Label>
          </SegmentedButton>
        ))}
      </SingleChoiceSegmentedButtonRow>
    </Host>
  );
}

function IconChoice({ id, selected, width }: { id: string; selected: boolean; width: `${number}%` }) {
  const isMaterial = useDesign() === "material";
  const theme = useTheme();
  const { scheme } = useMaterialTheme();
  const formAccent = useContext(SettingsFormColorsContext)?.formAccent ?? theme.formAccent;
  const ring = isMaterial ? scheme.primary : formAccent;
  const label = isMaterial ? scheme.onSurface : theme.label;
  const ripple = useMaterialRipple();
  const defaultIcon = useDefaultAppIcon();
  const choiceProps = {
    testID: `appIconChoice:${id}`,
    accessibilityRole: "radio" as const,
    accessibilityLabel: appIconAccessibilityLabel(id),
    accessibilityState: { selected, checked: selected },
    onPress: () => chooseAppIcon(id),
  };
  const picture = (
    <>
      {selected ? <View testID="appIconRing" style={[StyleSheet.absoluteFill, grid.ring, { borderColor: ring }]} /> : null}
      <AppIconPicture icon={id === DEFAULT_APP_ICON ? defaultIcon : id} side={appIconPickerLayout.tile} />
    </>
  );
  const title = (
    <Text style={[isMaterial ? materialType.bodyMedium : font.footnote, grid.name, selected ? grid.selectedName : null, { color: label }]} numberOfLines={2}>
      {nameOf(id)}
    </Text>
  );
  if (isMaterial) {
    return (
      <Pressable {...choiceProps} style={[grid.cell, { width }]} android_ripple={ripple}>
        <Pressable
          accessible={false}
          focusable={false}
          importantForAccessibility="no-hide-descendants"
          onPress={choiceProps.onPress}
          style={[grid.ringBox, grid.rippleClip]}
          android_ripple={ripple}
        >
          {picture}
        </Pressable>
        <View pointerEvents="none" importantForAccessibility="no-hide-descendants" style={grid.titleBox}>
          {title}
        </View>
      </Pressable>
    );
  }
  return (
    <Press kind="icon" {...choiceProps} style={[grid.cell, { width }]}>
      <View style={grid.ringBox}>{picture}</View>
      {title}
    </Press>
  );
}

const grid = StyleSheet.create({
  rows: { paddingVertical: space.m, gap: space.m },
  row: { flexDirection: "row", paddingHorizontal: space.s },
  cell: { alignItems: "center", gap: space.xs, minHeight: settingsLayout.rowMinHeight, paddingVertical: space.xs },
  ringBox: { width: RING_SIDE, height: RING_SIDE, alignItems: "center", justifyContent: "center" },
  ring: { borderWidth: appIconPickerLayout.ringStroke, borderRadius: RING_CORNER },
  rippleClip: { borderRadius: RING_CORNER, overflow: "hidden" },
  titleBox: { maxWidth: "100%" },
  name: { textAlign: "center", paddingHorizontal: space.xs },
  selectedName: { fontWeight: "600" },
});

const classic = StyleSheet.create({
  track: { flexDirection: "row", marginHorizontal: settingsLayout.rowInset, marginTop: space.m, padding: space.tight, borderRadius: capsule(appIconPickerLayout.segmentHeight) },
  slot: { flex: 1, minHeight: CLASSIC_SEGMENT, alignItems: "center", justifyContent: "center" },
  thumb: { borderRadius: capsule(concentricRadius(appIconPickerLayout.segmentHeight, space.tight * 2)) },
  selectedLabel: { fontWeight: "600" },
});

const material = StyleSheet.create({
  track: { margin: space.l },
});
