import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const PAGE_DIR = dirname(fileURLToPath(import.meta.url));
const ACTIONS_PATH = resolve(PAGE_DIR, "actions.ts");

function loadActions({
  tabs,
  initialRequest,
  answerResult = true,
  visitResult = true,
}: {
  tabs: Array<{ id: string; url: string; title: string; isPrivate: boolean }>;
  initialRequest?: { id: string } | null;
  answerResult?: boolean;
  visitResult?: boolean;
}) {
  const counts: string[] = [];
  const storedRequests: Array<{ pageId: string; request: unknown }> = [];
  const reloads: string[] = [];
  const visitCalls: Array<{ pageId: string; token: string }> = [];
  let onlineListener: (() => void) | null = null;
  let activeRequest: { id: string } | null = initialRequest ?? null;

  const mocks: Record<string, unknown> = {
    "react-native": { Platform: { OS: "ios" } },
    "@ardia/core/src/cleanUrl.ts": { cleanUrl: (u: string) => u, cleanLinkTitle: (t: string, u: string) => t || u },
    "../../platform/blocking": { blocking: { isEnabledForSite: async () => true, setEnabledForSite: async () => undefined } },
    "../media/store": { returnToMediaTab: () => undefined, startMediaSettings: () => undefined, takeMediaEvent: () => undefined, webVideoCount: () => 0 },
    "../../platform/downloads": { downloads: {} },
    "../../platform/pages": {
      pages: {
        visitDespiteCertificate: async (pageId: string, token: string) => {
          visitCalls.push({ pageId, token });
          return visitResult;
        },
        answerRequest: async () => answerResult,
      },
    },
    "../privacy/pageTrips": { whileAwayForPage: async <T,>(_req: unknown, _ans: unknown, fn: () => Promise<T>) => fn() },
    "../../platform/system": {
      copyLink: async () => undefined,
      openExternal: async () => true,
      preferredLanguage: () => "en",
      shareLink: async () => undefined,
      sharePageWithPrint: async () => null,
      supportsNativePageMenu: () => false,
      supportsHomeScreenPinning: () => false,
    },
    "../../lib/sharedWords": {
      actionWords: {},
      blockingWords: { enabledToast: () => "", disabledToast: () => "" },
    },
    "../app/haptics": { haptic: () => undefined },
    "../app/launchFlags": { launchValues: () => ({}) },
    "../browse/store": {
      cancelSearch: () => undefined,
      closeArchive: () => undefined,
      closeTabBackToOpeningApp: () => false,
      closeTabById: () => undefined,
      deckPullCommitted: () => undefined,
      openNewTab: () => tabs[0],
      openTab: () => undefined,
      showDeck: () => undefined,
      takeSheetFromSettings: () => undefined,
      useBrowse: { getState: () => ({ surface: "browsing" }), subscribe: () => () => undefined },
    },
    "../search/omnibox": { display: (url: string) => ({ host: new URL(url).host }) },
    "../library/store": {
      bookmarkPage: () => undefined,
      closeLibrary: () => undefined,
      hasBookmark: () => false,
      libraryBack: () => false,
      removeBookmarkByUrl: () => undefined,
      useLibrary: { getState: () => ({ open: false }) },
    },
    "../pages/store": {
      listenToPages: () => () => undefined,
      openPageInBackground: () => undefined,
      pageHandle: (id: string) => ({ reload: () => reloads.push(id) }),
      pageIsFullscreen: () => false,
      pageRequest: () => activeRequest,
      settled: <T,>(fn: () => Promise<T>, fallback: T) => Promise.resolve().then(fn).catch(() => fallback),
      storeFind: () => undefined,
      storeFullscreen: () => undefined,
      storeRequest: (pageId: string, request: { id: string } | null) => {
        activeRequest = request;
        storedRequests.push({ pageId, request });
      },
      usePages: { getState: () => ({ navigation: {} }), subscribe: () => () => undefined },
    },
    "../search/store": { prepareSearch: () => undefined, presentSearch: () => undefined, searchState: () => ({ open: false }) },
    "../settings/actions": { refreshSettings: async () => undefined },
    "../settings/sitePermissions": { refreshSitePermissions: async () => undefined },
    "../settings/appearance": { notePageDark: () => undefined },
    "../settings/nav": { openSettings: () => undefined, openSettingsPage: () => undefined, popSettings: () => undefined, pushSettings: () => undefined },
    "../settings/store": { currentPreferences: () => ({ pageMenuActionUses: "" }), setPreference: () => undefined, useSettings: { getState: () => ({}) } },
    "../onboarding/store": { onboardingBack: () => false },
    "../voice/store": { closeVoiceSearch: () => undefined, useVoice: { getState: () => ({ open: false }) } },
    "../pageSummary/enabled": { pageSummariesEnabled: () => false, pageSummariesRevision: () => 0, refreshPageSummariesEnabled: () => undefined },
    "../browse/archiveCard": { dismissArchiveCard: () => undefined },
    "../../lib/platformCopy": { copy: () => ({ pinFeedbackInMenu: false, alreadyPinnedToast: "" }) },
    "../../platform/launch": { launchValues: () => ({}) },
    "../sync/actions": { pinToMac: async () => "failed", sendTab: async () => false },
    "../sync/store": { syncData: () => ({ devices: [], pins: [] }) },
    "../tabs/store": {
      closeTabById: () => undefined,
      currentTabs: () => ({ selectedId: tabs[0]?.id ?? null, open: tabs.filter((t) => !t.isPrivate), privates: tabs.filter((t) => t.isPrivate) }),
      openNewTab: () => tabs[0],
      useTabs: { getState: () => ({ selectedId: tabs[0]?.id ?? null }), subscribe: () => () => undefined },
    },
    "../tabs/tabsState": { findTab: (state: { open: typeof tabs; privates: typeof tabs }, id: string) => [...state.open, ...state.privates].find((t) => t.id === id) },
    "../tabs/tabModels": { isSyncableUrl: () => true },
    "../toasts/store": { showToast: () => undefined },
    "./linkCopy": { linkToCopy: () => ({ text: "", acknowledgement: "" }) },
    "./menuTiming": { endMenuTiming: () => undefined, markMenuPhase: () => undefined, markMenuPressed: () => undefined },
    "./findTiming": { markFindPhase: () => undefined, markFindPressed: () => undefined },
    "./pageMenu": {
      blockersToast: () => "",
      searchQuery: () => null,
      translationAsks: () => false,
      translationUrl: (u: string) => u,
    },
    "./pagePrompts": { backLayer: () => null, pressPlan: () => ({ kind: "none" }) },
    "./store": { pageUi: () => ({}), usePageUi: { getState: () => ({}), setState: () => undefined } },
    "../telemetry/telemetry": {
      countUsage: (field: string) => counts.push(field),
      usageCountingWindow: () => (field: string) => counts.push(field),
    },
    "../telemetry/videoAssistant": { countVideoAssistant: () => undefined },
    "../../lib/telemetrySchema": {
      geminiNanoMissingCount: () => [],
      pageSummaryOpenedCount: () => null,
      pageSummarySettledCounts: () => [],
    },
    "../../platform/network": {
      addOnlineAgainListener: (listener: () => void) => {
        onlineListener = listener;
        return { remove: () => undefined };
      },
    },
    "./pageDownloads": {
      downloadCancelledElsewhere: () => undefined,
      downloadDropped: () => undefined,
      downloadFinished: () => undefined,
      downloadRetryRequested: async () => undefined,
      downloadsProgressed: () => undefined,
      downloadStarted: () => undefined,
      watchDownloadSlot: () => undefined,
    },
  };

  const source = readFileSync(ACTIONS_PATH, "utf8");
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true },
    fileName: ACTIONS_PATH,
  });
  const baseRequire = createRequire(ACTIONS_PATH);
  const customRequire = (specifier: string) => {
    if (specifier in mocks) return mocks[specifier];
    return baseRequire(specifier);
  };
  const mod = { exports: {} as Record<string, unknown> };
  new Function("require", "module", "exports", outputText)(customRequire, mod, mod.exports);
  return {
    actions: mod.exports as {
      answerRequest: (pageId: string, request: { id: string; kind: string; fileName?: string; canView?: boolean; host: string; title: string; message: string | null }, answer: { type: "accept" | "dismiss" }) => void;
      visitDespiteCertificate: (tabId: string, token: string) => void;
      retryPageByPerson: (tabId: string) => void;
      retryWhenOnline: (tabId: string) => () => void;
    },
    counts,
    storedRequests,
    reloads,
    visitCalls,
    triggerOnline: () => onlineListener?.(),
    getActiveRequest: () => activeRequest,
  };
}

test("answerRequest drops stale answers without wiping a newer pending request, and counts download prompt answers only for accepted non-private requests", async () => {
  const tab = { id: "t1", url: "https://files.example/", title: "Files", isPrivate: false };
  const newer = { id: "req-2" };
  const staleHarness = loadActions({ tabs: [tab], initialRequest: newer, answerResult: false });
  staleHarness.actions.answerRequest(
    tab.id,
    { id: "req-1", kind: "download", fileName: "old.zip", canView: false, host: "files.example", title: "Download “old.zip”?", message: null },
    { type: "accept" },
  );
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(staleHarness.storedRequests, []);
  assert.equal(staleHarness.getActiveRequest(), newer);
  assert.deepEqual(staleHarness.counts, []);

  const current = { id: "req-2" };
  const liveHarness = loadActions({ tabs: [tab], initialRequest: current, answerResult: true });
  liveHarness.actions.answerRequest(
    tab.id,
    { id: "req-2", kind: "download", fileName: "new.zip", canView: false, host: "files.example", title: "Download “new.zip”?", message: null },
    { type: "accept" },
  );
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(liveHarness.getActiveRequest(), null);
  assert.deepEqual(liveHarness.counts, ["download_prompts_accepted"]);

  const privateTab = { id: "p1", url: "https://files.example/", title: "Files", isPrivate: true };
  const privateHarness = loadActions({ tabs: [privateTab], initialRequest: { id: "req-3" }, answerResult: true });
  privateHarness.actions.answerRequest(
    privateTab.id,
    { id: "req-3", kind: "download", fileName: "secret.pdf", canView: true, host: "files.example", title: "Download “secret.pdf”?", message: null },
    { type: "dismiss" },
  );
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(privateHarness.counts, []);
});

test("visitDespiteCertificate and retryPageByPerson count only non-private accepted actions and ignore removed tabs", async () => {
  const normal = { id: "t1", url: "https://bad.example:8443/", title: "Bad", isPrivate: false };
  const priv = { id: "p1", url: "https://bad.example:8443/", title: "Bad", isPrivate: true };
  const ok = loadActions({ tabs: [normal, priv], visitResult: true });
  ok.actions.visitDespiteCertificate(normal.id, "tok-normal");
  ok.actions.visitDespiteCertificate(priv.id, "tok-private");
  ok.actions.visitDespiteCertificate(normal.id, "");
  ok.actions.retryPageByPerson(normal.id);
  ok.actions.retryPageByPerson(priv.id);
  ok.actions.retryPageByPerson("removed-tab");
  ok.actions.retryWhenOnline("removed-tab");
  ok.triggerOnline();
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(ok.visitCalls, [
    { pageId: normal.id, token: "tok-normal" },
    { pageId: priv.id, token: "tok-private" },
  ]);
  assert.deepEqual(ok.counts, ["pages_retried", "certificate_warnings_bypassed"]);
  assert.deepEqual(ok.reloads, [normal.id, priv.id, "removed-tab", "removed-tab"]);

  const refused = loadActions({ tabs: [normal], visitResult: false });
  refused.actions.visitDespiteCertificate(normal.id, "tok-stale");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(refused.visitCalls, [{ pageId: normal.id, token: "tok-stale" }]);
  assert.deepEqual(refused.counts, []);
});
