import { Pressable, StyleSheet, Text, View } from "react-native";
import { liveTab } from "../../state/tabs/tabIndex";
import { resetSiteZoom, setBlockersOn, setDesktopSite, setNightShadeOn, siteSettingsInMenu, siteSettingsZoomContext, zoomIn, zoomOut } from "../../state/page/actions";
import { useMenuModel } from "../../state/page/hooks";
import type { MenuModel } from "../../state/page/pageMenu";
import { usePageUi } from "../../state/page/store";
import { usePages } from "../../state/pages/store";
import { display } from "../../state/search/omnibox";
import { useTabs } from "../../state/tabs/store";
import { useSelectedTabId } from "../../state/tabs/hooks";
import { font, MaterialIconButton, settingsLayout, settingsTint, smoothCorners, Symbol, useDesign, useTheme, type PressKind, Press } from "../ui";
import { useMaterialTheme } from "../ui/materialTheme";
import { materialShape, materialSize, materialType } from "../ui/materialTokens";
import { MaterialSettingsLeading } from "./MaterialSettingsKit";
import { Divider, Group, IconTile, ToggleRow } from "./SettingsKit";
import { AllowedSites } from "./SitePages";
import { siteOrigin } from "../../lib/siteOrigin";
import { blockingWords } from "../../lib/sharedWords";

export const THIS_SITE_FALLBACK = "This Site";

export function useThisSite({ whileClosed = false }: { whileClosed?: boolean } = {}): { tabId: string; host: string; origin: string | null; model: MenuModel } | null {
  const tabId = useSelectedTabId() ?? "";
  const model = useMenuModel(tabId);
  const url = usePages((s) => s.navigation[tabId]?.url) ?? null;
  const tabUrl = useTabs((s) => liveTab(s, tabId)?.url ?? null);
  const inMenu = usePageUi(siteSettingsInMenu);
  if ((!inMenu && !whileClosed) || !tabId || !model.pageRows || !model.isWebPage) return null;
  const shown = url ?? tabUrl;
  return { tabId, host: (shown && display(shown).host) || THIS_SITE_FALLBACK, origin: siteOrigin(shown), model };
}

export function ThisSiteGroup() {
  const site = useThisSite();
  if (!site) return null;
  const { host, model, tabId } = site;
  return (
    <Group header={host}>
      <ToggleRow title={blockingWords.contentBlockers} icon={model.blockersEnabled ? "handRaised" : "handRaisedSlash"} tint={settingsTint.ads} value={model.blockersEnabled} detail={model.blockedCount ? `${model.blockedCount} blocked` : undefined} disabled={!model.siteSwitches} divider onChange={setBlockersOn} />
      <ToggleRow title="Night Shade" icon="moonFill" tint={settingsTint.nightShade} value={model.nightShadeOn} disabled={!model.siteSwitches} divider onChange={setNightShadeOn} />
      <ZoomRow model={model} tabId={tabId} />
      <ToggleRow title="Desktop Site" icon="desktop" tint={settingsTint.neutral} value={model.desktopSite} onChange={setDesktopSite} />
    </Group>
  );
}

export function ThisSiteSections() {
  const site = useThisSite();
  const isPrivate = useTabs((s) => s.privates.some((tab) => tab.id === site?.tabId));
  if (!site) return null;
  return (
    <>
      <ThisSiteGroup />
      {isPrivate || !site.origin ? null : <AllowedSites origin={site.origin} />}
    </>
  );
}

function ZoomRow({ model, tabId }: { model: MenuModel; tabId: string }) {
  const siteOpening = usePageUi((ui) => ui.siteSettingsOpening);
  const context = usePages((pages) => siteSettingsZoomContext(tabId, siteOpening, pages.navigation[tabId]));
  const props = { model, context };
  return useDesign() === "material" ? <MaterialZoomRow {...props} /> : <ClassicZoomRow {...props} />;
}

type ZoomRowProps = { model: MenuModel; context: string | null };

function ClassicZoomRow({ model, context }: ZoomRowProps) {
  const theme = useTheme();
  const ink = (on: boolean) => (on ? theme.label : theme.tertiaryLabel);
  return (
    <View>
      <View testID="siteSettingsZoom" style={styles.row}>
        <View style={styles.label}>
          <IconTile icon="textformatSize" tint={settingsTint.blue} />
          <Text style={[font.body, styles.labelText, { color: theme.label }]}>Page Zoom</Text>
        </View>
        <View style={styles.stepper}>
          <View pointerEvents="none" style={[styles.plate, { backgroundColor: theme.tertiaryFill }]} />
          <ZoomSegment kind="icon" label="Zoom Out" enabled={model.zoomOut} onPress={zoomOut} style={styles.stepButton}>
            <Symbol name="minus" size={STEP_GLYPH} color={ink(model.zoomOut)} />
          </ZoomSegment>
          <ZoomSegment key={context} kind="text" label="Reset Zoom" value={model.zoomPercent} enabled={context !== null && model.isWebPage} onPress={() => resetSiteZoom(context)} style={styles.stepReset}>
            <Text testID="siteSettingsZoomPercent" style={[font.subheadline, styles.digits, { color: ink(model.isWebPage) }]}>
              {model.zoomPercent}
            </Text>
          </ZoomSegment>
          <ZoomSegment kind="icon" label="Zoom In" enabled={model.zoomIn} onPress={zoomIn} style={styles.stepButton}>
            <Symbol name="plus" size={STEP_GLYPH} color={ink(model.zoomIn)} />
          </ZoomSegment>
        </View>
      </View>
      <Divider />
    </View>
  );
}

function ZoomSegment({ kind, label, value, enabled, onPress, style, children }: { kind: PressKind; label: string; value?: string; enabled: boolean; onPress: () => void; style: object; children: React.ReactNode }) {
  return (
    <Press kind={kind} accessibilityRole="button" accessibilityLabel={label} accessibilityValue={value ? { text: value } : undefined} accessibilityState={{ disabled: !enabled }} disabled={!enabled} onPress={onPress} style={style}>
      {children}
    </Press>
  );
}

function MaterialZoomRow({ model, context }: ZoomRowProps) {
  const { scheme } = useMaterialTheme();
  return (
    <View testID="siteSettingsZoom" style={styles.materialRow}>
      <MaterialSettingsLeading icon="textformatSize" />
      <Text style={[materialType.bodyLarge, styles.labelText, { color: scheme.onSurface }]}>Page Zoom</Text>
      <View style={styles.materialStepper}>
        <MaterialIconButton icon="minus" label="Zoom Out" enabled={model.zoomOut} onPress={zoomOut} />
        <Pressable key={context} accessibilityRole="button" accessibilityLabel="Reset Zoom" accessibilityValue={{ text: model.zoomPercent }} disabled={context === null || !model.isWebPage} onPress={() => resetSiteZoom(context)} style={styles.materialReset}>
          <Text testID="siteSettingsZoomPercent" style={[materialType.labelLarge, styles.digits, { color: scheme.onSurface }]}>
            {model.zoomPercent}
          </Text>
        </Pressable>
        <MaterialIconButton icon="plus" label="Zoom In" enabled={model.zoomIn} onPress={zoomIn} />
      </View>
    </View>
  );
}

const STEP_GLYPH = 15;
const STEP_HEIGHT = 32;
const STEP_BUTTON = 40;
const STEP_RESET = 56;

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center", minHeight: settingsLayout.rowMinHeight, paddingHorizontal: settingsLayout.rowInset, gap: settingsLayout.labelGap },
  label: { flexDirection: "row", alignItems: "center", gap: settingsLayout.labelGap, flexShrink: 1, flexGrow: 1 },
  labelText: { flexShrink: 1, flexGrow: 1 },
  stepper: { flexDirection: "row", alignItems: "center", height: STEP_HEIGHT },
  plate: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0, borderRadius: STEP_HEIGHT / 2, ...smoothCorners },
  stepButton: { width: STEP_BUTTON, height: STEP_HEIGHT, alignItems: "center", justifyContent: "center" },
  stepReset: { minWidth: STEP_RESET, height: STEP_HEIGHT, alignItems: "center", justifyContent: "center" },
  digits: { fontVariant: ["tabular-nums"] },
  materialRow: { flexDirection: "row", alignItems: "center", gap: 16, minHeight: materialSize.listItemOneLine, paddingLeft: 16, paddingRight: 4, paddingVertical: 8 },
  materialStepper: { flexDirection: "row", alignItems: "center" },
  materialReset: { minWidth: materialSize.touchTarget, paddingHorizontal: 4, height: materialSize.touchTarget, alignItems: "center", justifyContent: "center", borderRadius: materialShape.full, overflow: "hidden" },
});
