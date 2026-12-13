import { useContext, useEffect, useMemo, useRef, type ReactNode, type Ref } from "react";
import { themeAccent, themePalette } from "@ardia/core/src/theme.ts";
import { StyleSheet, Text, useWindowDimensions, View, type ViewInstance } from "react-native";
import Animated, { Easing, ReduceMotion, useAnimatedStyle, useSharedValue, withTiming } from "react-native-reanimated";
import { contrastBetween } from "../../lib/color";
import { linearGradientCss } from "../../lib/gradient";
import { wallpaperColorsEnabled } from "../../lib/material/schemePick";
import { rainbow } from "../../lib/themeEditor";
import { ANDROID_INTERFACE_STYLES, androidInterfaceStyleChange, androidInterfaceStylesStack, appearanceColorSection, BAR_MATCH_WORDS, BAR_TINT_NAMES, BAR_TINT_WORDS, BAR_TINTS, barMatchOffered, PLUS_MENU_TINT_WORDS, INTERFACE_STYLE_NAMES, offeredScheme, SCHEME_CHOICES, SCHEME_NAMES, selectedAndroidInterfaceStyle, type AndroidInterfaceStyle } from "../../lib/appearance";
import { syncOffered } from "../../state/sync/offer";
import { setBarMatchesPage, setColorChoice, setDynamicColors, setGlassClarity, setInterfaceStyle, setBarTint, setSchemeChoice, setTintsNewTabMenu, settleGlassClarity } from "../../state/settings/actions";
import { useAppearanceSummary } from "../../state/settings/appearance";
import { chooseCustomTheme, resetPresetTheme } from "../../state/settings/customTheme";
import { selectedSwatch } from "../../state/settings/themeDraft";
import { usePreferences } from "../../state/settings/hooks";
import { popSettings, pushSettings } from "../../state/settings/nav";
import { matchMyMac } from "../../state/sync/actions";
import { useSyncEnabled } from "../../state/sync/hooks";
import { capsule, concentricRadius, font, ink, materialYouOffered, PROFILE_COLORS, settingsLayout, settingsMotion, settingsTint, space, Symbol, themeEditorLayout, useDesign, useProfileLook, useReduceMotion, useTheme, type ProfileColor, Press } from "../ui";
import { MaterialCheckRow, MaterialSettingsLeading } from "./MaterialSettingsKit";
import { useMaterialYouSwitch } from "./materialYouSwitch";
import { Divider, Group, IconTile, NavRow, PickerRow, SettingsFormColorsContext, SettingsPage, ToggleRow } from "./SettingsKit";
import { actionWords } from "../../lib/sharedWords";
import { GLASS_CLARITY_ENDS, GLASS_CLARITY_WORDS, glassClarityText, useGlassClarityOffer, useSettlesGlassClarity } from "./glassClarity";
import { ThemeSlider } from "./ThemeControls";
import { AppIconGroup } from "./AppIconPage";
import { InterfaceDeckPreview } from "./InterfaceDeckPreview";
import { AppearancePreview, InterfaceStylePictures } from "./AppearancePreview";

const COLORS = Object.keys(PROFILE_COLORS) as ProfileColor[];

export const colorName = (choice: string) => (choice === "custom" ? "Custom" : (PROFILE_COLORS[choice as ProfileColor]?.name ?? choice));

const RAINBOW = rainbow(themeEditorLayout.rainbowStops);

export function AppearanceRow() {
  const look = useProfileLook();
  const summary = useAppearanceSummary(colorName);
  return <NavRow title="Appearance" icon="paintpaletteFill" tint={look.swatch} value={summary} onPress={() => pushSettings({ page: "appearance" })} />;
}

export function AppearancePage() {
  const syncEnabled = useSyncEnabled();
  const offersSync = syncOffered();
  const android = materialYouOffered();
  const material = usePreferences((p) => android && p.materialYou);
  const wallpaper = usePreferences((p) => material && wallpaperColorsEnabled(p.colorChoice, p.dynamicColors));
  const scheme = offeredScheme(usePreferences((p) => p.schemeChoice), offersSync);
  const schemeChoices = offersSync ? SCHEME_CHOICES : SCHEME_CHOICES.filter((choice) => choice !== "matchMac");
  const selectedStyle = useRef<ViewInstance>(null);
  const { reveal, change } = useMaterialYouSwitch(material, () => selectedStyle.current);
  const glass = useGlassClarityOffer();
  const barMatch = barMatchOffered(useDesign());
  const colorSection = appearanceColorSection(material, wallpaper);
  const options = (
    <>
      <Group header={android ? actionWords.color : undefined} footer={colorSection.footer}>
        {colorSection.showsDynamicColors ? <ToggleRow title="Dynamic Colors" value={wallpaper} onChange={setDynamicColors} /> : null}
        {colorSection.showsColorSwatches ? <ColorRow labelled={false} showLabel={!android} customAvailable={colorSection.customAvailable} /> : null}
        {syncEnabled ? <MatchMyMac labelled={false} /> : null}
      </Group>
      {android ? null : (
        <Group header="Interface style">
          <View style={styles.picturesBox}>
            <InterfaceStylePictures />
          </View>
        </Group>
      )}
      {glass === "hidden" ? null : <GlassGroup reduced={glass === "reduced"} />}
      {barMatch ? <BarMatchGroup /> : null}
      {barMatch ? <BarTintGroup /> : null}
      <Group header="Light or dark" footer={offersSync ? "Match My Mac follows your Mac. System follows this device." : "System follows this device."}>
        {schemeChoices.map((choice, index) => (
          <CheckRow key={choice} title={SCHEME_NAMES[choice]} checked={scheme === choice} divider={index < schemeChoices.length - 1} onPress={() => setSchemeChoice(choice)} />
        ))}
      </Group>
      <AppIconGroup />
    </>
  );
  return (
    <SettingsPage title="Appearance" onBack={popSettings} revealRef={reveal}>
      {android ? (
        <AndroidInterfaceStyles material={material} selectedRef={selectedStyle} onMaterialYou={change} />
      ) : (
        <Group>
          <View style={styles.previewBox}>
            <AppearancePreview radius={PREVIEW_RADIUS} />
          </View>
        </Group>
      )}
      {android ? <AppearanceOptions material={material}>{options}</AppearanceOptions> : options}
    </SettingsPage>
  );
}

function AppearanceOptions({ material, children }: { material: boolean; children: ReactNode }) {
  const reducedMotion = useReduceMotion();
  const progress = useSharedValue(reducedMotion ? 1 : 0);
  useEffect(() => {
    progress.value = reducedMotion ? 1 : withTiming(1, { duration: 140, easing: Easing.out(Easing.cubic), reduceMotion: ReduceMotion.System });
  }, [progress, reducedMotion]);
  const entrance = useAnimatedStyle(() => ({
    opacity: 0.8 + progress.value * 0.2,
    transform: [{ translateY: 4 * (1 - progress.value) }],
  }));
  return <Animated.View testID="appearanceOptions" style={[material ? null : styles.optionSpacing, entrance]}>{children}</Animated.View>;
}

function GlassGroup({ reduced }: { reduced: boolean }) {
  const clarity = usePreferences((p) => p.glassClarity);
  useSettlesGlassClarity();
  return (
    <Group header={GLASS_CLARITY_WORDS.section}>
      <ThemeSlider
        title={GLASS_CLARITY_WORDS.clarity}
        accessibilityName={GLASS_CLARITY_WORDS.accessibility}
        value={clarity}
        valueText={glassClarityText(clarity)}
        ends={GLASS_CLARITY_ENDS}
        disabled={reduced}
        onChange={setGlassClarity}
        onCancel={settleGlassClarity}
      />
    </Group>
  );
}

function BarMatchGroup() {
  const matches = usePreferences((p) => p.barMatchesPage);
  return (
    <Group footer={BAR_MATCH_WORDS.footer}>
      <ToggleRow title={BAR_MATCH_WORDS.title} value={matches} onChange={setBarMatchesPage} />
    </Group>
  );
}

const BAR_TINT_OPTIONS = BAR_TINTS.map((id) => ({ id, title: BAR_TINT_NAMES[id] }));

function BarTintGroup() {
  const choice = usePreferences((p) => p.barTint);
  const tintsMenu = usePreferences((p) => p.tintsNewTabMenu);
  return (
    <Group footer={materialYouOffered() ? "Uses the current Space’s color for the bar or the new tab button. The start page already uses that color." : BAR_TINT_WORDS.footer}>
      <PickerRow title={BAR_TINT_WORDS.title} options={BAR_TINT_OPTIONS} selected={choice} divider onSelect={setBarTint} />
      <ToggleRow title={PLUS_MENU_TINT_WORDS.title} value={tintsMenu} onChange={setTintsNewTabMenu} />
    </Group>
  );
}

function AndroidInterfaceStyles({ material, selectedRef, onMaterialYou }: { material: boolean; selectedRef: Ref<ViewInstance>; onMaterialYou: (value: boolean) => void }) {
  const interfaceStyle = usePreferences((p) => p.interfaceStyle);
  const stacks = androidInterfaceStylesStack(useWindowDimensions().fontScale, settingsLayout.accessibilityFontScale);
  const selected = selectedAndroidInterfaceStyle(material);
  const select = (choice: AndroidInterfaceStyle) => {
    const next = androidInterfaceStyleChange({ material, interfaceStyle }, choice);
    if (!next) return;
    if (next.interfaceStyle !== undefined) setInterfaceStyle(next.interfaceStyle);
    if (next.materialYou !== undefined) onMaterialYou(next.materialYou);
  };
  return (
    <Group header="Interface style">
      <View accessibilityRole="radiogroup" accessibilityLabel="Interface style" style={[styles.specimens, stacks ? styles.specimensStacked : null]}>
        {ANDROID_INTERFACE_STYLES.map((choice) => (
          <InterfaceSpecimen key={choice} choice={choice} selected={selected === choice} stacked={stacks} selectedRef={selected === choice ? selectedRef : undefined} onPress={() => select(choice)} />
        ))}
      </View>
    </Group>
  );
}

function InterfaceSpecimen({ choice, selected, stacked, selectedRef, onPress }: { choice: AndroidInterfaceStyle; selected: boolean; stacked: boolean; selectedRef?: Ref<ViewInstance>; onPress: () => void }) {
  const theme = useTheme();
  const material = choice === "material";
  const label = material ? "Material 3" : INTERFACE_STYLE_NAMES.classic;
  return (
    <Press
      kind="text"
      ref={selectedRef}
      testID={`interfaceStyle:${choice}`}
      role="radio"
      accessibilityLabel={label}
      checked={selected}
      onPress={onPress}
      style={[styles.specimen, stacked ? styles.specimenStacked : null]}
    >
      <>
          <View style={[styles.specimenRing, stacked ? styles.specimenRingStacked : null, { borderColor: selected ? theme.formAccent : ink.clear }]}>
            <InterfaceDeckPreview choice={choice} />
            {selected ? (
              <View pointerEvents="none" style={[styles.specimenCheck, { backgroundColor: theme.formAccent }]}>
                <Symbol name="checkmark" size={10} color={contrastBetween(theme.formAccent, ink.white) >= contrastBetween(theme.formAccent, ink.black) ? ink.white : ink.black} />
              </View>
            ) : null}
          </View>
          <Text style={[font.caption, styles.specimenLabel, stacked ? styles.specimenLabelStacked : null, selected ? styles.specimenLabelSelected : null, { color: selected ? theme.label : theme.secondaryLabel }]}>{label}</Text>
      </>
    </Press>
  );
}

export function CheckRow(props: Parameters<typeof ClassicCheckRow>[0]) {
  return useDesign() === "material" ? <MaterialCheckRow {...props} /> : <ClassicCheckRow {...props} />;
}

function ClassicCheckRow({ title, checked, divider, onPress, disabled = false }: { title: string; checked: boolean; divider: boolean; onPress: () => void; disabled?: boolean }) {
  const theme = useTheme();
  const accent = useContext(SettingsFormColorsContext)?.formAccent ?? theme.formAccent;
  return (
    <View>
      <Press kind="row"
        accessibilityRole="button"
        accessibilityLabel={title}
        accessibilityState={{ selected: checked, ...(disabled ? { disabled } : {}) }}
        disabled={disabled}
        onPress={onPress}
        style={styles.row}
      >
        <Text style={[font.body, styles.fill, { color: disabled ? theme.secondaryLabel : theme.label }]}>{title}</Text>
        {checked ? <Symbol name="checkmark" size={18} color={accent} /> : null}
      </Press>
      {divider ? <Divider /> : null}
    </View>
  );
}

export function MatchMyMac({ labelled = true }: { labelled?: boolean }) {
  const theme = useTheme();
  const chosen = usePreferences((p) => p.colorChoice);
  const look = useProfileLook();
  return (
    <>
      <View style={[styles.divider, labelled ? styles.dividerPastIcon : null, { backgroundColor: theme.separator }]} />
      <ToggleRow title="Match My Mac" icon={labelled ? "laptop" : undefined} tint={labelled ? settingsTint.neutral : undefined} value={chosen === null} onChange={(on) => matchMyMac(on, look)} />
    </>
  );
}

export function ColorRow({ labelled = true, showLabel = true, plainIcon = false, customAvailable = true, presetsAvailable = true }: { labelled?: boolean; showLabel?: boolean; plainIcon?: boolean; customAvailable?: boolean; presetsAvailable?: boolean }) {
  const theme = useTheme();
  const look = useProfileLook();
  const choice = usePreferences((p) => p.colorChoice);
  const material = useDesign() === "material";
  const selected = usePreferences((p) => selectedSwatch(p, look, material));
  const custom = selected === "custom";
  const editedPreset = usePreferences((p) => (!material && p.colorChoice && p.colorChoice !== "custom" && p.presetThemes[p.colorChoice] ? p.colorChoice : null));
  return (
    <>
      <View style={[styles.colorRow, labelled ? null : styles.colorRowPlain]}>
        {showLabel ? <View style={[styles.colorLabel, plainIcon ? styles.plainColorLabel : null]}>
          {labelled ? plainIcon ? <MaterialSettingsLeading icon="paintpaletteFill" /> : <IconTile icon="paintpaletteFill" tint={look.swatch} /> : null}
          <Text style={[font.body, { color: theme.label }]}>{actionWords.color}</Text>
        </View> : null}
        <View style={[styles.swatches, material ? null : styles.swatchGrid]} accessibilityRole="radiogroup">
          {COLORS.map((color) => (
            <Swatch key={color} color={color} selected={color === selected} grid={!material} disabled={!presetsAvailable} />
          ))}
          {material ? null : <CustomSwatch selected={custom} disabled={!customAvailable} />}
        </View>
      </View>
      {customAvailable ? (
        <>
          <Divider />
          <NavRow title="Edit Theme" onPress={() => pushSettings({ page: "theme" })} />
        </>
      ) : null}
      {customAvailable && editedPreset ? (
        <>
          <Divider />
          <NavRow title={`Reset to ${PROFILE_COLORS[editedPreset].name}`} onPress={() => resetPresetTheme(editedPreset)} />
        </>
      ) : null}
    </>
  );
}

function SwatchRing({ ring, selected, children }: { ring: string; selected: boolean; children: ReactNode }) {
  const shown = useSharedValue(selected ? 1 : 0);
  useEffect(() => {
    shown.value = withTiming(selected ? 1 : 0, settingsMotion.swatchPick);
  }, [selected, shown]);
  const ringStyle = useAnimatedStyle(() => ({ opacity: shown.value }));
  const discStyle = useAnimatedStyle(() => ({ transform: [{ scale: 1 - (1 - PICKED_DISC) * shown.value }] }));
  return (
    <View style={styles.ringBox}>
      <Animated.View testID="swatchRing" style={[StyleSheet.absoluteFill, styles.ring, { borderColor: ring }, ringStyle]} />
      <Animated.View testID="swatchDisc" style={discStyle}>
        {children}
      </Animated.View>
    </View>
  );
}

function CustomSwatch({ selected, disabled }: { selected: boolean; disabled: boolean }) {
  const look = useProfileLook();
  const saved = usePreferences((p) => p.customTheme);
  const colors = useMemo(() => (saved ? themePalette(saved) : RAINBOW), [saved]);
  const ring = useMemo(() => (saved ? themeAccent(saved) : settingsTint.neutral), [saved]);
  const side = settingsLayout.swatch;
  return (
    <Press kind="icon"
      accessibilityRole="radio"
      accessibilityLabel="Custom"
      accessibilityState={{ selected, ...(disabled ? { disabled } : {}) }}
      disabled={disabled}
      onPress={() => chooseCustomTheme(look)}
      style={CUSTOM_SWATCH_HIT}
    >
      <SwatchRing ring={ring} selected={selected}>
        <View testID="customSwatch" style={[styles.swatch, { experimental_backgroundImage: linearGradientCss(colors, true, side, side) }]} />
      </SwatchRing>
    </Press>
  );
}

function Swatch({ color, selected, grid, disabled }: { color: ProfileColor; selected: boolean; grid: boolean; disabled: boolean }) {
  const edits = usePreferences((p) => (grid ? (p.presetThemes[color] ?? null) : null));
  const swatch = edits ? themeAccent(edits) : PROFILE_COLORS[color].swatch;
  const colors = useMemo(() => (edits ? themePalette(edits) : null), [edits]);
  const side = settingsLayout.swatch;
  return (
    <Press kind="icon"
      accessibilityRole="radio"
      accessibilityLabel={edits ? `${PROFILE_COLORS[color].name}, edited` : PROFILE_COLORS[color].name}
      accessibilityState={{ selected, ...(disabled ? { disabled } : {}) }}
      disabled={disabled}
      onPress={() => setColorChoice(color)}
      style={grid ? CUSTOM_SWATCH_HIT : styles.swatchHit}
    >
      <SwatchRing ring={swatch} selected={selected}>
        <View style={[styles.swatch, colors ? { experimental_backgroundImage: linearGradientCss(colors, true, side, side) } : { backgroundColor: swatch }]} />
      </SwatchRing>
    </Press>
  );
}

const PREVIEW_RADIUS = concentricRadius(settingsLayout.groupRadius, space.m);

const RING = settingsLayout.swatch + (settingsLayout.swatchGap + settingsLayout.swatchRing) * 2;

const PICKED_DISC = (RING - 2 * (2 * (settingsLayout.swatchGap + settingsLayout.swatchRing) - settingsLayout.swatchRing)) / settingsLayout.swatch;

const SPECIMEN_RADIUS = 9;
const SPECIMEN_RING = 2;
const SPECIMEN_RING_GAP = 2;

const styles = StyleSheet.create({
  fill: { flex: 1 },
  optionSpacing: { gap: space.xxl },
  specimens: { flexDirection: "row", gap: space.s, paddingHorizontal: space.m, paddingTop: space.m, paddingBottom: space.s },
  specimensStacked: { flexDirection: "column" },
  specimen: { flex: 1, gap: space.xs, alignItems: "stretch" },
  specimenStacked: { flex: 0, flexDirection: "row", alignItems: "center", gap: space.m },
  specimenRing: { padding: SPECIMEN_RING_GAP, borderWidth: SPECIMEN_RING, borderRadius: SPECIMEN_RADIUS + SPECIMEN_RING_GAP + SPECIMEN_RING },
  specimenRingStacked: { width: "40%", maxWidth: 172 },
  specimenLabel: { textAlign: "center" },
  specimenLabelStacked: { flex: 1, textAlign: "left" },
  specimenLabelSelected: { fontWeight: "600" },
  specimenCheck: { position: "absolute", top: SPECIMEN_RING_GAP + space.xs, left: SPECIMEN_RING_GAP + space.xs, width: 16, height: 16, borderRadius: capsule(16), alignItems: "center", justifyContent: "center", elevation: 2 },
  previewBox: { padding: space.m },
  picturesBox: { paddingHorizontal: settingsLayout.rowInset },
  row: { flexDirection: "row", alignItems: "center", gap: space.s, minHeight: settingsLayout.rowMinHeight, paddingHorizontal: settingsLayout.rowInset, paddingVertical: space.s },
  divider: { height: StyleSheet.hairlineWidth, marginLeft: settingsLayout.rowInset },
  dividerPastIcon: { marginLeft: settingsLayout.rowInset + settingsLayout.tile + settingsLayout.labelGap },
  colorRow: { paddingHorizontal: settingsLayout.rowInset, paddingVertical: space.m, gap: space.m },
  colorRowPlain: { gap: space.s },
  plainColorLabel: { gap: 16 },
  colorLabel: { flexDirection: "row", alignItems: "center", gap: settingsLayout.labelGap },
  swatches: { flexDirection: "row" },
  swatchGrid: { flexWrap: "wrap" },
  swatchCell: { flex: 0, width: "20%" },
  swatchHit: { flex: 1, minHeight: 44, alignItems: "center", justifyContent: "center" },
  ringBox: { width: RING, height: RING, alignItems: "center", justifyContent: "center" },
  ring: { borderRadius: capsule(RING), borderWidth: settingsLayout.swatchRing },
  swatch: { width: settingsLayout.swatch, height: settingsLayout.swatch, borderRadius: capsule(settingsLayout.swatch) },
});

const CUSTOM_SWATCH_HIT = [styles.swatchHit, styles.swatchCell];
