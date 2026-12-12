import { useEffect, type ReactNode } from "react";
import { Platform } from "react-native";
import { refreshDefaultBrowser, useDefaultBrowser } from "../../state/settings/defaultBrowser";
import { offersDefaultBrowser } from "../../state/settings/settingsRules";
import { useSyncEnabled, useSyncView } from "../../state/sync/hooks";
import { syncedEngineName } from "../../state/sync/syncRules";
import { showOnboardingFromSettings } from "../../state/onboarding/store";
import { exportOpenTabs, setAppLinks, setArchiveInterval, setAutoPictureInPicture, setKeepsPlaying, setMediaSkipSeconds, setMiniPlayer, setMiniPlayerEverySpace, setSearchSuggestions, useEngines } from "../../state/settings/actions";
import { MEDIA_SKIP_CHOICES, type MediaSkipSeconds } from "../../state/settings/preferences";
import { PICTURE_IN_PICTURE_COPY } from "../../state/media/copy";
import { isSplit } from "../../state/tabs/spaces";
import { useTabs } from "../../state/tabs/store";
import { usePreferences } from "../../state/settings/hooks";
import { setClearsDataOnExit } from "../../state/privacy/store";
import { CLEAR_ON_EXIT_COPY } from "../../state/privacy/copy";
import { popSettings, pushSettings, type SettingsCategory } from "../../state/settings/nav";
import { AUTO_ARCHIVE_INTERVALS, autoArchiveTitle, type AutoArchiveInterval } from "../../state/tabs/tabModels";
import { PHONE_SHARING_COPY } from "../../lib/telemetryCopy";
import { TABS_STYLE_FOOTER } from "../../lib/appearance";
import { countUsage, setUsageSharing, useUsageSharing } from "../../state/telemetry/telemetry";
import { setDeckGrid, useDeckGrid } from "../../state/browse/deckGrid";
import { useIncognito } from "../../state/tabs/hooks";
import { browseForMeOffered, refreshChatGPTConnected, useChatGPTConnected } from "../../state/browseForMe/store";
import { browseForMeRowValue } from "../../state/browseForMe/copy";
import { pageSummaryChoiceOffered, refreshPageSummaryProvider, usePageSummaryProvider } from "../../state/pageSummary/store";
import { PAGE_SUMMARY_COPY, pageSummaryRowValue } from "../../state/pageSummary/copy";
import { refreshPageSummariesEnabled, usePageSummariesEnabled } from "../../state/pageSummary/enabled";
import { settingsTint, type SymbolName } from "../ui";
import { CheckRow } from "./AppearancePage";
import { Group, NavRow, PickerRow, SettingsPage, ToggleRow } from "./SettingsKit";
import { visibleSettingsPaneGroups, type SettingsPanePage } from "./settingsRootPanes";
import { useUpdateDot } from "../../state/appUpdate/store";

const PANE_ICONS: Record<SettingsPanePage, SymbolName> = {
  general: "gearshapeFill",
  passwords: "lockFill",
  tabs: "squareOnSquareFill",
  pictureInPicture: "video",
  appearance: "circleLefthalfFill",
  search: "magnifyingglass",
  siteSettings: "globe",
  experimental: "sparkles",
};

export const experimentalPaneOffered = () => browseForMeOffered() || pageSummaryChoiceOffered();

const SKIP_LENGTHS = MEDIA_SKIP_CHOICES.map((choice) => ({ id: String(choice), title: PICTURE_IN_PICTURE_COPY.seconds(choice) }));

const APP_LINKS = [
  { id: "ardia" as const, title: "Ardia" },
  { id: "app" as const, title: "App" },
];

const INTERVALS = (Object.keys(AUTO_ARCHIVE_INTERVALS) as AutoArchiveInterval[]).map((id) => ({ id, title: autoArchiveTitle(id) }));

export function SettingsPaneList({ sidebar, selected, onSelect }: { sidebar: boolean; selected: SettingsCategory | null; onSelect: (page: SettingsCategory) => void }) {
  const groups = visibleSettingsPaneGroups(experimentalPaneOffered);
  const updateDot = useUpdateDot();
  return (
    <>
      {groups.map((panes) => (
        <Group key={panes[0]!.page}>
          {panes.map((pane, index) => (
            <NavRow key={pane.page} title={pane.title} icon={PANE_ICONS[pane.page]} tint={settingsTint[pane.tint]} dot={pane.page === "general" && updateDot} chevron={!sidebar} selected={sidebar ? pane.page === selected : undefined} divider={index < panes.length - 1} onPress={() => onSelect(pane.page)} />
          ))}
        </Group>
      ))}
    </>
  );
}

function Pane({ title, children }: { title: string; children: ReactNode }) {
  useEffect(() => countUsage("settings_panes_opened"), []);
  return (
    <SettingsPage title={title} onBack={popSettings}>
      {children}
    </SettingsPage>
  );
}

export function GeneralPane() {
  const updateDot = useUpdateDot();
  const appLinks = useEngines((s) => s.appLinks);
  const sharing = useUsageSharing((s) => s.sharing);
  const clearsOnExit = usePreferences((p) => p.clearsDataOnExit);
  const offersDefault = offersDefaultBrowser(useDefaultBrowser((s) => s.status));
  useEffect(() => {
    void refreshDefaultBrowser();
  }, []);
  return (
    <Pane title="General">
      {offersDefault ? (
        <Group header="Default browser">
          <NavRow title="Default browser" detail="Make Ardia your default browser." onPress={() => pushSettings({ page: "defaultBrowser" })} />
        </Group>
      ) : null}
      <Group header="Links" footer="Links to apps you have, like YouTube or Maps.">
        <PickerRow title="Open app links in" options={APP_LINKS} selected={appLinks} onSelect={setAppLinks} />
      </Group>
      <Group header="Privacy">
        <NavRow title="Clear browsing data" detail="History, cookies and cached files." divider onPress={() => pushSettings({ page: "clearData" })} />
        <ToggleRow title={CLEAR_ON_EXIT_COPY.title} detail={CLEAR_ON_EXIT_COPY.detail} value={clearsOnExit} divider onChange={setClearsDataOnExit} />
        <ToggleRow title={PHONE_SHARING_COPY.toggle} value={sharing} divider onChange={(on) => setUsageSharing(on, "settings")} />
        <NavRow title={PHONE_SHARING_COPY.whatsSent} onPress={() => pushSettings({ page: "whatsSent" })} />
      </Group>
      <Group header="About">
        <NavRow title="Set up Ardia again" detail="Shows the welcome screens again." chevron={false} divider onPress={showOnboardingFromSettings} />
        <NavRow title="About Ardia" dot={updateDot} onPress={() => pushSettings({ page: "about" })} />
      </Group>
    </Pane>
  );
}

export function TabsPane() {
  const interval = usePreferences((p) => p.autoArchiveInterval);
  const material = usePreferences((p) => p.materialYou);
  const grid = useDeckGrid() && !material;
  const incognito = useIncognito();
  return (
    <Pane title="Tabs">
      <Group header="Tab view" footer={material ? "Grid is available with Material You off." : TABS_STYLE_FOOTER}>
        <CheckRow title="Stack" checked={!grid} disabled={material} divider onPress={() => setDeckGrid(false, !incognito)} />
        <CheckRow title="Grid" checked={grid} disabled={material} divider={false} onPress={() => setDeckGrid(true, !incognito)} />
      </Group>
      <Group header="Clean up" footer="Moves tabs you haven't used in this long to the Archive.">
        <PickerRow title="Archive inactive tabs" options={INTERVALS} selected={interval} onSelect={setArchiveInterval} />
      </Group>
      <Group header="Export">
        <NavRow title="Export open tabs" detail="Share a list of every open tab." chevron={false} onPress={exportOpenTabs} />
      </Group>
    </Pane>
  );
}

const AUTOMATIC_PICTURE_IN_PICTURE_OFFERED = Platform.OS === "android";

export function PictureInPicturePane() {
  const keepsPlaying = usePreferences((p) => p.keepsPlaying);
  const miniPlayer = usePreferences((p) => p.miniPlayer);
  const everySpace = usePreferences((p) => p.miniPlayerEverySpace);
  const skip = usePreferences((p) => p.mediaSkipSeconds);
  const automatic = usePreferences((p) => p.autoPictureInPicture);
  const spaces = useTabs((s) => isSplit(s.spaces));
  return (
    <Pane title={PICTURE_IN_PICTURE_COPY.title}>
      <Group footer={PICTURE_IN_PICTURE_COPY.keepsPlayingFooter}>
        <ToggleRow title={PICTURE_IN_PICTURE_COPY.keepsPlaying} value={keepsPlaying} onChange={setKeepsPlaying} />
      </Group>
      {AUTOMATIC_PICTURE_IN_PICTURE_OFFERED ? (
        <Group footer={PICTURE_IN_PICTURE_COPY.automaticFooter}>
          <ToggleRow title={PICTURE_IN_PICTURE_COPY.automatic} value={automatic} onChange={setAutoPictureInPicture} />
        </Group>
      ) : null}
      <Group footer={PICTURE_IN_PICTURE_COPY.miniPlayerFooter}>
        <ToggleRow title={PICTURE_IN_PICTURE_COPY.miniPlayer} value={miniPlayer} onChange={setMiniPlayer} />
      </Group>
      {spaces && miniPlayer ? (
        <Group footer={PICTURE_IN_PICTURE_COPY.everySpaceFooter}>
          <ToggleRow title={PICTURE_IN_PICTURE_COPY.everySpace} value={everySpace} onChange={setMiniPlayerEverySpace} />
        </Group>
      ) : null}
      <Group footer={PICTURE_IN_PICTURE_COPY.skipLengthFooter}>
        <PickerRow
          title={PICTURE_IN_PICTURE_COPY.skipLength}
          options={SKIP_LENGTHS}
          selected={String(skip)}
          onSelect={(next) => {
            const chosen = MEDIA_SKIP_CHOICES.find((choice) => String(choice) === next);
            if (chosen) setMediaSkipSeconds(chosen as MediaSkipSeconds);
          }}
        />
      </Group>
    </Pane>
  );
}

export function SearchPane() {
  const engineId = usePreferences((p) => p.searchEngineId);
  const suggestions = usePreferences((p) => p.searchSuggestions);
  const engines = useEngines((s) => s.engines);
  const syncEnabled = useSyncEnabled();
  const synced = useSyncView().search;
  const engineName = syncEnabled && synced ? syncedEngineName(synced, engines) : (engines.find((engine) => engine.id === engineId)?.name ?? "");
  return (
    <Pane title="Search">
      <Group header="Search engine">
        <NavRow title="Search engine" value={engineName} divider onPress={() => pushSettings({ page: "searchEngine" })} />
        <ToggleRow title="Search suggestions" detail="Suggestions from your search engine as you type." value={suggestions} onChange={setSearchSuggestions} />
      </Group>
    </Pane>
  );
}

export function ExperimentalPane() {
  const chatGPT = useChatGPTConnected();
  const summaryProvider = usePageSummaryProvider();
  const summaries = usePageSummariesEnabled();
  useEffect(() => {
    void refreshChatGPTConnected();
    void refreshPageSummaryProvider();
    void refreshPageSummariesEnabled();
  }, []);
  return (
    <Pane title="Experimental">
      {browseForMeOffered() ? (
        <Group>
          <NavRow title="Browse for Me" value={browseForMeRowValue(chatGPT)} onPress={() => pushSettings({ page: "browseForMe" })} />
        </Group>
      ) : null}
      {pageSummaryChoiceOffered() ? (
        <Group>
          <NavRow title={PAGE_SUMMARY_COPY.title} value={pageSummaryRowValue(summaries, summaryProvider, chatGPT)} onPress={() => pushSettings({ page: "pageSummary" })} />
        </Group>
      ) : null}
    </Pane>
  );
}
