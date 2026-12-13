import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import type { PageEngineEvent } from "../../platform/pages.ts";
import { nextZoomLevel } from "./pageMenu.ts";
import { dismissToast, showToast, useToasts, watchToastOutcomes } from "../toasts/store.ts";

const PAGE_DIR = dirname(fileURLToPath(import.meta.url));
const ACTIONS_PATH = resolve(PAGE_DIR, "actions.ts");
const PAGE_MENU_WORDS_PATH = resolve(PAGE_DIR, "..", "..", "components", "browsing", "PageMenuWords.tsx");

type StoreState = Record<string, unknown>;

function createStore<T extends StoreState>(initial: T) {
  let state = { ...initial };
  const listeners = new Set<(next: T, prev: T) => void>();
  return {
    getState: () => state,
    setState: (patch: Partial<T> | ((cur: T) => Partial<T>)) => {
      const prev = state;
      const delta = typeof patch === "function" ? patch(prev) : patch;
      state = { ...prev, ...delta };
      for (const listener of listeners) listener(state, prev);
    },
    subscribe: (listener: (next: T, prev: T) => void) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

function loadActions({ os, sharesWithPrint, holdZoom }: { os: "ios" | "android"; sharesWithPrint: boolean; holdZoom?: Promise<void> }) {
  const tab = { id: "tab-1", url: "https://example.com/article", title: "Example", isPrivate: false };
  const pageUiStore = createStore({
    menuOpen: false,
    menuOpening: 0,
    siteSettingsOpening: 0,
    menuPage: "main",
    menuDocked: false,
    titleFeedback: null,
    menuSite: null,
    menuTranslation: null,
    zoomLevels: [0.85, 1, 1.15, 1.25],
    translationAsk: null,
    findOpen: false,
    findIsPrivate: false,
    findQuery: "",
    readerTabId: null,
    press: null,
  });
  const tabsStore = createStore({ selectedId: tab.id, tabs: [tab] });
  const pagesStore = createStore({ navigation: { [tab.id]: { url: tab.url, isLoading: false, pageZoom: 1, navigationGeneration: 1 } } });
  const browseStore = createStore({ surface: "browsing" });
  const libraryStore = createStore({ open: false });

  const sharePageCalls: Array<{ pageId: string; url: string; title: string }> = [];
  const shareLinkCalls: Array<{ url: string; title: string }> = [];
  const zoomCalls: Array<{ pageId: string; zoom: number; url: string | undefined; generation: number | undefined }> = [];
  const zoomByUrl = new Map<string, number>();
  let nativeGeneration = 1;
  const writeZoom = async (pageId: string, zoom: number, url?: string, generation?: number) => {
    zoomCalls.push({ pageId, zoom, url, generation });
    await holdZoom;
    const current = pagesStore.getState().navigation[pageId]?.url;
    if (!current || (url !== undefined && url !== current) || (generation !== undefined && generation !== nativeGeneration)) return null;
    zoomByUrl.set(current, zoom);
    return zoom;
  };
  let pageListener: ((event: PageEngineEvent) => void) | undefined;

  const mocks: Record<string, unknown> = {
    "react-native": { Platform: { OS: os } },
    "@ardia/core/src/cleanUrl.ts": { cleanUrl: (u: string) => u, cleanLinkTitle: (t: string, u: string) => t || u },
    "../../platform/blocking": { blocking: { isEnabledForSite: async () => true, setEnabledForSite: async () => undefined } },
    "../media/store": { returnToMediaTab: () => undefined, startMediaSettings: () => undefined, takeMediaEvent: () => undefined, webVideoCount: () => 0 },
    "../app/haptics": { haptic: () => undefined },
    "../../platform/downloads": { downloads: {} },
    "../../platform/pages": {
      pages: {
        nightShade: async () => ({ mode: "disabled" }),
        capabilities: async () => ({ pageZoomLevels: [0.85, 1, 1.15, 1.25] }),
        translation: async () => null,
        sharesWithPrint: () => sharesWithPrint,
        canPrint: () => true,
        canAddToHomeScreen: () => false,
        canSummarize: () => false,
        hasSystemFind: () => false,
        setPageZoom: writeZoom,
        zoomIn: (pageId: string) => writeZoom(pageId, 1.15),
        zoomOut: (pageId: string) => writeZoom(pageId, 1),
      },
    },
    "../privacy/pageTrips": { whileAwayForPage: async <T,>(fn: () => Promise<T>) => fn() },
    "../../platform/system": {
      copyLink: async () => undefined,
      openExternal: async () => true,
      preferredLanguage: () => "en",
      shareLink: async (url: string, title: string) => {
        shareLinkCalls.push({ url, title });
      },
      sharePageWithPrint: async (pageId: string, url: string, title: string) => {
        sharePageCalls.push({ pageId, url, title });
        return null;
      },
      syncOffered: () => false,
    },
    "../browse/store": {
      cancelSearch: () => undefined,
      closeArchive: () => undefined,
      closeTabBackToOpeningApp: () => false,
      deckPullCommitted: () => undefined,
      openTab: () => undefined,
      showDeck: () => undefined,
      takeSheetFromSettings: () => undefined,
      useBrowse: browseStore,
    },
    "../search/omnibox": { display: (url: string) => ({ host: new URL(url).host }) },
    "../search/store": { prepareSearch: () => undefined, presentSearch: () => undefined, searchState: () => ({}) },
    "../settings/store": { currentPreferences: () => ({ pageMenuActionUses: "" }), setPreference: () => undefined },
    "../pages/store": {
      listenToPages: (listener: (event: PageEngineEvent) => void) => {
        pageListener = listener;
        return () => { pageListener = undefined; };
      },
      openPageInBackground: () => undefined,
      pageHandle: () => null,
      pageIsFullscreen: () => false,
      pageRequest: () => null,
      settled: async <T,>(fn: () => Promise<T>, fallback: T) => {
        try {
          return await fn();
        } catch {
          return fallback;
        }
      },
      storeFind: () => undefined,
      storeFullscreen: () => undefined,
      storeRequest: () => undefined,
      usePages: pagesStore,
    },
    "../tabs/store": {
      closeTabById: () => undefined,
      currentTabs: () => tabsStore.getState(),
      openNewTab: () => undefined,
      useTabs: tabsStore,
    },
    "../tabs/tabModels": { isSyncableUrl: (u: string) => u.startsWith("http://") || u.startsWith("https://") },
    "../tabs/tabsState": { findTab: (s: { tabs: Array<typeof tab> }, id: string) => s.tabs.find((t) => t.id === id) },
    "./pageMenu": { nextZoomLevel, blockersToast: () => "", searchQuery: () => null, translationAsks: () => false, translationUrl: (u: string) => u },
    "./pagePrompts": { backLayer: () => null, pressPlan: () => null },
    "./pageDownloads": {
      downloadCancelledElsewhere: () => undefined,
      downloadDropped: () => undefined,
      downloadFinished: () => undefined,
      downloadRetryRequested: () => undefined,
      downloadsProgressed: () => undefined,
      downloadStarted: () => undefined,
      watchDownloadSlot: () => undefined,
    },
    "../onboarding/store": { onboardingBack: () => false },
    "../settings/sitePermissions": { refreshSitePermissions: () => undefined },
    "../settings/actions": { refreshSettings: () => undefined },
    "../settings/appearance": { notePageDark: () => undefined },
    "../settings/nav": { openSettings: () => undefined, openSettingsPage: () => undefined, popSettings: () => undefined, pushSettings: () => undefined },
    "../sync/actions": { pinToMac: async () => "failed", sendTab: async () => false },
    "./linkCopy": { linkToCopy: (u: string) => u },
    "./store": { pageUi: () => pageUiStore.getState(), usePageUi: pageUiStore },
    "./menuTiming": { endMenuTiming: () => undefined, markMenuPhase: () => undefined, markMenuPressed: () => undefined },
    "./findTiming": { markFindPhase: () => undefined, markFindPressed: () => undefined },
    "../voice/store": { closeVoiceSearch: () => undefined, useVoice: createStore({ open: false }) },
    "../../platform/network": { addOnlineAgainListener: () => () => undefined },
    "../telemetry/telemetry": { countUsage: () => undefined, usageCountingWindow: () => () => undefined },
    "../../lib/telemetrySchema": { geminiNanoMissingCount: () => undefined, pageSummaryOpenedCount: () => undefined, pageSummarySettledCounts: () => [] },
    "../pageSummary/enabled": { pageSummariesEnabled: () => false, pageSummariesRevision: () => 0, refreshPageSummariesEnabled: () => undefined },
    "../browse/archiveCard": { dismissArchiveCard: () => undefined },
    "../../lib/platformCopy": { copy: () => ({ pinFeedbackInMenu: false, alreadyPinnedToast: "" }) },
    "../../platform/launch": { launchValues: () => ({}) },
    "../sync/store": { syncData: () => ({}) },
    "../library/store": { libraryBack: () => false, useLibrary: libraryStore, closeLibrary: () => undefined },
    "../toasts/store": { showToast },
  };

  const source = readFileSync(ACTIONS_PATH, "utf8");
  const transpiled = ts.transpileModule(source, {
    fileName: ACTIONS_PATH,
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true },
  }).outputText;
  const fallbackRequire = createRequire(ACTIONS_PATH);
  const exportsObj: Record<string, unknown> = {};
  const moduleObj = { exports: exportsObj };
  const customRequire = (specifier: string): unknown => (specifier in mocks ? mocks[specifier] : fallbackRequire(specifier));
  const fn = new Function("exports", "require", "module", "__filename", "__dirname", transpiled);
  fn(exportsObj, customRequire, moduleObj, ACTIONS_PATH, dirname(ACTIONS_PATH));
  return {
    actions: moduleObj.exports as {
      openPageMenu: () => Promise<void>;
      shareCurrentPage: () => void;
      startPageUi: () => void;
      openSiteSettings: () => void;
      closeMenuSubpageFromNative: (token: number) => void;
      closePageMenu: () => void;
      resetSiteZoom: typeof import("./actions.ts").resetSiteZoom;
      stepSiteZoom: typeof import("./actions.ts").stepSiteZoom;
      zoomIn: () => void;
      zoomOut: () => void;
      pageMenuPresentation: (event: { phase: "appear" | "disappear" | "release" | "dismiss"; token: number }) => void;
      pageMenuHidden: (token?: number | null) => void;
      shareOverPageMenu?: unknown;
    },
    pageUiStore,
    sharePageCalls,
    shareLinkCalls,
    zoomCalls,
    zoomByUrl,
    navigate: (url: string, isLoading = false) => {
      nativeGeneration++;
      pagesStore.setState({ navigation: { [tab.id]: { url, isLoading, pageZoom: zoomByUrl.get(url) ?? 1, navigationGeneration: nativeGeneration } } });
    },
    startUnreportedReload: () => { nativeGeneration++; },
    currentZoomContext: () => {
      const actions = moduleObj.exports as typeof import("./actions.ts");
      const navigation = pagesStore.getState().navigation[tab.id];
      const context = actions.siteSettingsZoomContext(tab.id, pageUiStore.getState().siteSettingsOpening, navigation);
      assert.ok(context);
      return context;
    },
    emitPageEvent: (event: PageEngineEvent) => pageListener?.(event),
    tab,
  };
}

test("two external app launch failures each fire error feedback on the same visible toast", () => {
  const { actions, emitPageEvent, tab } = loadActions({ os: "ios", sharesWithPrint: true });
  actions.startPageUi();
  const feedback: string[] = [];
  const stopFeedback = watchToastOutcomes((event) => feedback.push(event));
  const failure: PageEngineEvent = { name: "page.externalAppMissing", pageId: tab.id, url: "example-app:open" };
  try {
    emitPageEvent(failure);
    const first = useToasts.getState().toast;
    assert.ok(first);
    emitPageEvent(failure);
    assert.equal(useToasts.getState().toast?.id, first.id);
    assert.deepEqual(feedback, ["error", "error"]);
  } finally {
    stopFeedback();
    dismissToast();
  }
});

test("iPhone sharing from the page menu dismisses the menu first, then opens the share sheet once hidden", async () => {
  const { actions, pageUiStore, sharePageCalls, tab } = loadActions({ os: "ios", sharesWithPrint: true });
  assert.equal("shareOverPageMenu" in actions, false);
  const wordsSource = readFileSync(PAGE_MENU_WORDS_PATH, "utf8");
  assert.equal(wordsSource.includes("shareOverPageMenu"), false);

  await actions.openPageMenu();
  const token = pageUiStore.getState().menuOpening as number;
  assert.equal(pageUiStore.getState().menuOpen, true);

  actions.shareCurrentPage();
  assert.equal(pageUiStore.getState().menuOpen, false);
  assert.equal(sharePageCalls.length, 0);

  actions.pageMenuPresentation({ phase: "disappear", token });
  await Promise.resolve();
  assert.deepEqual(sharePageCalls, [{ pageId: tab.id, url: tab.url, title: tab.title }]);
});

test("sharing when the page menu is already closed presents immediately", async () => {
  const { actions, pageUiStore, sharePageCalls, tab } = loadActions({ os: "ios", sharesWithPrint: true });
  assert.equal(pageUiStore.getState().menuOpen, false);

  actions.shareCurrentPage();
  await Promise.resolve();
  assert.deepEqual(sharePageCalls, [{ pageId: tab.id, url: tab.url, title: tab.title }]);
});

test("Android sharing from the page menu dismisses the menu first, then opens the share sheet once hidden", async () => {
  const { actions, pageUiStore, shareLinkCalls, tab } = loadActions({ os: "android", sharesWithPrint: false });
  await actions.openPageMenu();
  const token = pageUiStore.getState().menuOpening as number;
  assert.equal(pageUiStore.getState().menuOpen, true);

  actions.shareCurrentPage();
  assert.equal(pageUiStore.getState().menuOpen, false);
  assert.equal(shareLinkCalls.length, 0);

  actions.pageMenuHidden(token);
  await Promise.resolve();
  assert.deepEqual(shareLinkCalls, [{ url: tab.url, title: tab.title }]);
});


function holdZoomWrites() {
  let release = () => {};
  const promise = new Promise<void>((resolve) => { release = resolve; });
  return { promise, release };
}

test("two queued zoom presses on site A leave site B's saved zoom alone", async () => {
  const hold = holdZoomWrites();
  const { actions, navigate, tab, zoomCalls, zoomByUrl } = loadActions({ os: "ios", sharesWithPrint: true, holdZoom: hold.promise });
  const siteB = "https://other.example/";
  await actions.openPageMenu();
  actions.openSiteSettings();
  zoomByUrl.set(siteB, 0.85);

  actions.zoomIn();
  actions.zoomIn();
  await Promise.resolve();
  assert.deepEqual(zoomCalls, [{ pageId: tab.id, zoom: 1.15, url: tab.url, generation: 1 }]);
  navigate(siteB);
  hold.release();
  await new Promise<void>((resolve) => setImmediate(resolve));

  assert.equal(zoomCalls.length, 1);
  assert.equal(zoomByUrl.get(siteB), 0.85);
});

test("plus then minus before JS sees any new zoom sends both steps", async () => {
  const hold = holdZoomWrites();
  const { actions, currentZoomContext, tab, zoomCalls, zoomByUrl } = loadActions({ os: "ios", sharesWithPrint: true, holdZoom: hold.promise });
  await actions.openPageMenu();
  actions.openSiteSettings();
  const context = currentZoomContext();
  actions.stepSiteZoom(1, context);
  actions.stepSiteZoom(-1, context);
  await Promise.resolve();
  hold.release();
  await new Promise<void>((resolve) => setImmediate(resolve));

  assert.deepEqual(zoomCalls.map(({ zoom }) => zoom), [1.15, 1]);
  assert.equal(zoomByUrl.get(tab.url), 1);
});

test("a delayed native zoom tap cannot target the next site even if Site Settings reopens", async () => {
  const { actions, currentZoomContext, navigate, zoomCalls, zoomByUrl } = loadActions({ os: "ios", sharesWithPrint: true });
  const siteB = "https://other.example/";
  await actions.openPageMenu();
  actions.openSiteSettings();
  const siteAContext = currentZoomContext();
  zoomByUrl.set(siteB, 0.85);
  navigate(siteB);
  actions.stepSiteZoom(1, siteAContext);
  actions.openSiteSettings();
  actions.stepSiteZoom(1, siteAContext);
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.deepEqual(zoomCalls, []);
  assert.equal(zoomByUrl.get(siteB), 0.85);

  actions.stepSiteZoom(1, currentZoomContext());
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.equal(zoomByUrl.get(siteB), 1);
});

test("a delayed Reset Zoom tap leaves the next site's saved zoom intact", async () => {
  const { actions, currentZoomContext, navigate, pageUiStore, zoomCalls, zoomByUrl } = loadActions({ os: "ios", sharesWithPrint: true });
  const siteB = "https://other.example/";
  await actions.openPageMenu();
  actions.openSiteSettings();
  const siteAContext = currentZoomContext();

  zoomByUrl.set(siteB, 1.5);
  navigate(siteB);
  assert.equal(pageUiStore.getState().menuPage, "main");
  actions.resetSiteZoom(siteAContext);
  await new Promise<void>((resolve) => setImmediate(resolve));

  assert.deepEqual(zoomCalls, []);
  assert.equal(zoomByUrl.get(siteB), 1.5);
});

test("native zoom receives the generation before an unreported same-URL reload", async () => {
  const hold = holdZoomWrites();
  const { actions, currentZoomContext, startUnreportedReload, tab, zoomCalls, zoomByUrl } = loadActions({ os: "ios", sharesWithPrint: true, holdZoom: hold.promise });
  await actions.openPageMenu();
  actions.openSiteSettings();
  zoomByUrl.set(tab.url, 1);

  actions.stepSiteZoom(1, currentZoomContext());
  await Promise.resolve();
  assert.deepEqual(zoomCalls, [{ pageId: tab.id, zoom: 1.15, url: tab.url, generation: 1 }]);
  startUnreportedReload();
  hold.release();
  await new Promise<void>((resolve) => setImmediate(resolve));

  assert.equal(zoomByUrl.get(tab.url), 1);
});

test("same-tab URL changes pop Site Settings as soon as the new URL is reported", async () => {
  const { actions, navigate, pageUiStore } = loadActions({ os: "ios", sharesWithPrint: true });
  await actions.openPageMenu();
  actions.openSiteSettings();
  assert.equal(pageUiStore.getState().menuPage, "siteSettings");

  navigate("https://other.example/", true);

  assert.equal(pageUiStore.getState().menuPage, "main");
  assert.equal(pageUiStore.getState().menuOpen, true);
});

test("a native pop from the previous presentation leaves reopened Site Settings in place", async () => {
  const { actions, pageUiStore } = loadActions({ os: "ios", sharesWithPrint: true });
  await actions.openPageMenu();
  actions.openSiteSettings();
  const previous = pageUiStore.getState().menuOpening;
  actions.closePageMenu();

  await actions.openPageMenu();
  actions.openSiteSettings();
  actions.closeMenuSubpageFromNative(previous);
  assert.equal(pageUiStore.getState().menuPage, "siteSettings");
  actions.closeMenuSubpageFromNative(pageUiStore.getState().menuOpening);
  assert.equal(pageUiStore.getState().menuPage, "main");
});

test("Content Blockers adds the count to the switch label and preserves its native value", () => {
  const words = readFileSync(PAGE_MENU_WORDS_PATH, "utf8");
  assert.ok(words.includes('label={detail ? `${title}, Blocked ${detail}` : title}'));
  assert.doesNotMatch(words, /accessibilityValue/);
});
