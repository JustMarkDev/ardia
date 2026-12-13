import { PlatformColor } from "react-native";
import { Button, Form, HStack, Label, Section, Spacer, Toggle } from "@expo/ui/swift-ui";
import { accessibilityLabel, accessibilityValue, buttonStyle, disabled, foregroundStyle, monospacedDigit, navigationBarTitleDisplayMode, navigationTitle, tint } from "@expo/ui/swift-ui/modifiers";
import { PERMISSION_NAMES, sortedPermissions, type PermissionKind } from "../../lib/sitePermissionNames";
import { siteOrigin } from "../../lib/siteOrigin";
import { resetSiteZoom, setBlockersOn, setDesktopSite, setNightShadeOn, siteSettingsZoomContext, stepSiteZoom } from "../../state/page/actions";
import type { MenuModel } from "../../state/page/pageMenu";
import { usePageUi } from "../../state/page/store";
import { usePages } from "../../state/pages/store";
import { revokeSiteAccess, useSitePermissions } from "../../state/settings/sitePermissions";
import { useTab } from "../../state/tabs/hooks";
import { THIS_SITE_FALLBACK, useThisSite } from "../settings/ThisSite";
import { modifierList, PageZoomStepper, settingsSwitchStyle } from "../ui";
import type { SFSymbolName } from "../ui/sfSymbolNames";
import { useHeldSwitch } from "./heldSwitch";
import { blockingWords } from "../../lib/sharedWords";

const PRIMARY = { type: "hierarchical", style: "primary" } as const;
const SECONDARY = { type: "hierarchical", style: "secondary" } as const;
const PERMISSION_SYMBOLS: Record<PermissionKind, SFSymbolName> = { camera: "camera", microphone: "mic", location: "location" };

const switchModifiers = (enabled = true) => modifierList(settingsSwitchStyle(), disabled(!enabled));

function RowLabel({ title, systemImage }: { title: string; systemImage: SFSymbolName }) {
  return <Label title={title} systemImage={systemImage} modifiers={[foregroundStyle(PRIMARY)]} />;
}

function SiteSwitch({ title, systemImage, value, enabled = true, onChange }: { title: string; systemImage: SFSymbolName; value: boolean; enabled?: boolean; onChange: (on: boolean) => void }) {
  const [shown, change] = useHeldSwitch(value, onChange);
  return (
    <Toggle isOn={shown} onIsOnChange={change} modifiers={switchModifiers(enabled)}>
      <RowLabel title={title} systemImage={systemImage} />
    </Toggle>
  );
}

function ZoomRow({ model, context }: { model: MenuModel; context: string | null }) {
  const percent = model.zoomPercent;
  return (
    <HStack spacing={12}>
      <RowLabel title="Page Zoom" systemImage="textformat.size" />
      <Spacer />
      <Button key={context} label={percent} onPress={() => resetSiteZoom(context)} modifiers={[buttonStyle("borderless"), monospacedDigit(), foregroundStyle(SECONDARY), disabled(!model.isWebPage || context === null), accessibilityLabel("Reset Zoom"), accessibilityValue(percent)]} />
      <PageZoomStepper percent={percent} context={context ?? ""} canIncrement={context !== null && model.zoomIn} canDecrement={context !== null && model.zoomOut} onStep={stepSiteZoom} />
    </HStack>
  );
}

function SitePermissions({ origin }: { origin: string }) {
  const grant = useSitePermissions((s) => s.grants.find((one) => siteOrigin(one.origin) === origin));
  const kinds = grant ? sortedPermissions(grant.permissions) : [];
  if (!grant || !kinds.length) return null;
  return (
    <Section title="Permissions">
      {kinds.map((kind) => (
        <Toggle key={kind} isOn onIsOnChange={(on) => (on ? undefined : void revokeSiteAccess(grant.origin, kind))} modifiers={switchModifiers()}>
          <RowLabel title={PERMISSION_NAMES[kind]} systemImage={PERMISSION_SYMBOLS[kind]} />
        </Toggle>
      ))}
    </Section>
  );
}

export function SystemSitePage() {
  const site = useThisSite({ whileClosed: true });
  const isPrivate = useTab(site?.tabId ?? "")?.isPrivate ?? false;
  const siteOpening = usePageUi((ui) => ui.siteSettingsOpening);
  const zoomContext = usePages((pages) => site ? siteSettingsZoomContext(site.tabId, siteOpening, pages.navigation[site.tabId]) : null);
  const model = site?.model;
  return (
    <Form modifiers={modifierList(navigationTitle(site?.host ?? THIS_SITE_FALLBACK), navigationBarTitleDisplayMode("inline"), tint(PlatformColor("systemBlue")))}>
      {model ? (
        <Section>
          <SiteSwitch title={blockingWords.contentBlockers} systemImage={model.blockersEnabled ? "hand.raised" : "hand.raised.slash"} value={model.blockersEnabled} enabled={model.siteSwitches} onChange={setBlockersOn} />
          <SiteSwitch title="Night Shade" systemImage={model.nightShadeOn ? "moon.fill" : "moon"} value={model.nightShadeOn} enabled={model.siteSwitches} onChange={setNightShadeOn} />
          <ZoomRow model={model} context={zoomContext} />
          <SiteSwitch title="Desktop Site" systemImage="desktopcomputer" value={model.desktopSite} enabled={model.isWebPage} onChange={setDesktopSite} />
        </Section>
      ) : null}
      {site?.origin && !isPrivate ? <SitePermissions origin={site.origin} /> : null}
    </Form>
  );
}
