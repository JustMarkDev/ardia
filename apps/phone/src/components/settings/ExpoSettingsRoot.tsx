import { PlatformColor } from "react-native";
import { Form, HStack, Image, NavigationLink, Section, Text, VStack } from "@expo/ui/swift-ui";
import { accessibilityElement, contentTransition, font, foregroundStyle, listSectionSpacing, navigationBarTitleDisplayMode, navigationTitle, padding, tint } from "@expo/ui/swift-ui/modifiers";
import { useSyncStatus } from "../../state/sync/hooks";
import { syncRowSubtitle } from "../../state/sync/syncRules";
import { settingsRouteKey } from "../../state/settings/nav";
import { neverBounces, contentMargins, modifierList, settingsChrome, settingsLayout, SettingsIconTile, settingsTint, settingsUIAvailable, useWarningInk } from "../ui";
import { ExpoPaneLabel } from "./ExpoRowLabel";
import { ExpoSettingsDone } from "./ExpoSettingsDone";
import { visibleSettingsPaneGroups, type SettingsPanePage } from "./settingsRootPanes";
import { syncOffered } from "../../state/sync/offer";
import { browseForMeOffered } from "../../state/browseForMe/store";
import { pageSummariesSwitchable } from "../../state/pageSummary/enabled";
import { destinationWords } from "../../lib/sharedWords";

const PANE_SYSTEM_IMAGES: Record<SettingsPanePage, string> = {
  general: "gearshape.fill",
  passwords: "key.fill",
  tabs: "square.on.square.fill",
  pictureInPicture: "pip.fill",
  appearance: "circle.lefthalf.filled",
  search: "magnifyingglass",
  siteSettings: "globe",
  experimental: "sparkles",
};

const SYNC_TILE = 56;
const SECTION_SPACING = 12;
const PANE_ROW_EXTRA_HEIGHT = 4;

const experimentalOffered = () => browseForMeOffered() || pageSummariesSwitchable();

export function ExpoSettingsRoot() {
  return (
    <ExpoSettingsDone>
      <Form modifiers={modifierList(navigationTitle(destinationWords.settings), navigationBarTitleDisplayMode("inline"), tint(PlatformColor("systemBlue")), settingsChrome(), neverBounces(), contentMargins({ edges: "top", length: settingsLayout.expoListTop }))}>
        {syncOffered() ? (
          <Section modifiers={[listSectionSpacing(SECTION_SPACING)]}>
            <NavigationLink value={settingsRouteKey({ page: "sync" })}>
              <SyncRow />
            </NavigationLink>
          </Section>
        ) : null}
        {visibleSettingsPaneGroups(experimentalOffered).map((group) => (
          <Section key={group[0]!.page} modifiers={[listSectionSpacing(SECTION_SPACING)]}>
            {group.map((pane) => (
              <NavigationLink key={pane.page} value={settingsRouteKey({ page: pane.page })} modifiers={[padding({ vertical: PANE_ROW_EXTRA_HEIGHT / 2 })]}>
                <ExpoPaneLabel title={pane.title} systemImage={PANE_SYSTEM_IMAGES[pane.page]} tint={pane.tint} />
              </NavigationLink>
            ))}
          </Section>
        ))}
      </Form>
    </ExpoSettingsDone>
  );
}

function SyncRow() {
  const warningInk = useWarningInk();
  const line = syncRowSubtitle(useSyncStatus());
  return (
    <HStack spacing={14} modifiers={[padding({ vertical: 6 }), accessibilityElement("combine")]}>
      {settingsUIAvailable() ? (
        <SettingsIconTile systemImage="macbook.and.iphone" tint="sync" baseSide={SYNC_TILE} />
      ) : (
        <Image systemName="macbook.and.iphone" size={SYNC_TILE / 2} color={settingsTint.sync} />
      )}
      <VStack alignment="leading" spacing={2}>
        <Text modifiers={[font({ textStyle: "headline" })]}>{destinationWords.sync}</Text>
        <Text modifiers={[font({ textStyle: "subheadline" }), foregroundStyle(line.isWarning ? warningInk : { type: "hierarchical", style: "secondary" }), contentTransition("opacity")]}>{line.text}</Text>
      </VStack>
    </HStack>
  );
}
