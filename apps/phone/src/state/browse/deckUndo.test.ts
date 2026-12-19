import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import type { ReactElement } from "react";
import { createStore } from "zustand/vanilla";
import * as tabsState from "../tabs/tabsState.ts";
import * as spaces from "../tabs/spaces.ts";
import { deckGeometry } from "../../lib/deckGeometry.ts";
import * as pullGeometry from "../../lib/deckPull.ts";
import * as coverRules from "../../lib/pageCover.ts";
import * as tabModels from "../tabs/tabModels.ts";
import { neighboursToWarm } from "./neighbourWarmth.ts";
import type { PageEngineEvent, PageState } from "../pages/store.ts";
import * as words from "../../lib/sharedWords.ts";
import { drawnPages } from "./drawnPages.ts";
import type { ToastCard } from "../toasts/store.ts";
import { nodeDatabase } from "../../../test/nodeDatabase.ts";
import { createHistoryLog } from "../history/historyLog.ts";
import { openStore, STORE_HEALTH_WORDS } from "../store/opening.ts";
import { migrate, SCHEMA_VERSION } from "../store/schema.ts";
import * as browserDatabase from "../store/browserDatabase.ts";
import * as received from "../tabs/received.ts";
import * as linkRules from "../links/linkRules.ts";
import { serialQueue } from "../../lib/serialQueue.ts";

function load<T>(relative: string, modules: Record<string, unknown>): T {
  const path = fileURLToPath(new URL(relative, import.meta.url));
  const source = ts.transpileModule(readFileSync(path, "utf8"), {
    fileName: path,
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.ReactJSX },
  }).outputText;
  const module = { exports: {} };
  const require = createRequire(path);
  new Function("exports", "require", "module", "__filename", "__dirname", source)(
    module.exports,
    (name: string) => name in modules ? modules[name] : ["zustand", "react/jsx-runtime"].includes(name) ? require(name) : {},
    module, path, dirname(path),
  );
  return module.exports as T;
}

function harness(os: "ios" | "android", browseModules: Record<string, unknown> = {}) {
  const noop = () => undefined;
  let toast: ToastCard | null = null;
  const counts: string[] = [];
  const visits: string[] = [];
  let onPageEvent: ((event: PageEngineEvent) => void) | undefined;
  let idle: (() => Promise<void>) | undefined;
  const search = { open: false, incognitoOnCancel: null as boolean | null };
  const database = {};
  const rows = new Map<string, tabsState.TabsData["open"][number]>();
  const telemetry = load<typeof import("../telemetry/telemetry.ts")>("../telemetry/telemetry.ts", {
    "../../lib/telemetryGate": { createGate: () => ({ count: (field: string) => counts.push(field) }) },
    "../app/launchFlags": { isDemoSession: () => false },
  });
  const tabs = load<typeof import("../tabs/store.ts")>("../tabs/store.ts", {
    "./tabsState": tabsState,
    "../../lib/sharedWords": words,
    "../telemetry/telemetry": telemetry,
    "../toasts/store": { showToast: (card: ToastCard) => { toast = card; } },
    "../store/database": { tabDatabase: () => database, isDurableTabDatabase: () => true },
    "../store/browserDatabase": {
      commitTabChanges: (_db: unknown, change: { put: tabsState.TabsData["open"]; remove: string[] }) => {
        for (const tab of change.put) rows.set(tab.id, tab);
        for (const id of change.remove) rows.delete(id);
        return [];
      },
      readArchivedTab: (_db: unknown, id: string) => rows.get(id) ?? null,
      readTabState: () => null,
    },
    "./pictures": { forTheDatabase: (tab: unknown) => tab, forgetPictures: noop },
    "./warmPictures": { forgetWarmPictures: noop },
    "./privatePages": { privatePagesRefused: () => false },
    "../settings/store": { currentPreferences: () => ({ autoArchiveDays: 30 }) },
    "../pages/store": { endPages: noop, deletePageSnapshots: noop, snapshotsCommitted: noop, savePageState: async () => null },
    "../../platform/lab": { labTrace: noop },
  });
  let data: tabsState.TabsData = { ...tabsState.emptyTabs(), spaces: { current: "home", defaultId: "home", known: ["home", "work"] } };
  for (const [index, id] of ["d", "a", "c", "b"].entries()) {
    data = tabsState.openTab(data, { url: `https://${id}.example/`, origin: "typed", isPrivate: false, profileSyncId: "home" }, index + 1, id).change.data;
  }
  tabs.useTabs.setState(data);
  const browse = load<typeof import("./store.ts")>("./store.ts", {
    "react-native": { Platform: { OS: os } },
    "../tabs/store": tabs,
    "../tabs/tabsState": tabsState,
    "../tabs/spaces": spaces,
    "../store/database": { browserDatabaseHealth: () => "durable" },
    "../../lib/sharedWords": words,
    "../telemetry/telemetry": telemetry,
    "../toasts/store": { showToast: (card: ToastCard) => { toast = card; } },
    "../search/store": {
      searchState: () => search,
      applySearchEngine: noop,
      dismissSearch: () => { search.open = false; search.incognitoOnCancel = null; },
      presentSearch: (_origin: string, _query: string, was: boolean) => { search.open = true; search.incognitoOnCancel = was; },
    },
    "../sync/store": {
      pickSpace: (space: string) => tabs.applyTabSpaces({ ...tabs.currentTabs().spaces, current: space }),
      syncData: () => ({ pickedProfileId: null }),
    },
    "../library/store": { useLibrary: createStore(() => ({ open: false })) },
    "../onboarding/store": { useOnboarding: createStore(() => ({ showing: false })) },
    "../settings/nav": { settingsNav: () => ({ open: false }) },
    "../settings/store": { loadPreferences: noop, currentPreferences: () => ({ hasFinishedOnboarding: true }) },
    "../settings/widgetColor": { followColorInWidgets: noop },
    "../settings/appIcon": { noteAppIconThemeChoices: noop },
    "../history/store": { history: () => ({ pruneBefore: noop, record: (url: string) => { visits.push(url); } }) },
    "../tabs/tabModels": tabModels,
    "../pages/toneMemory": { rememberPageTones: noop, restorePageTones: noop },
    "../../lib/whenIdle": { whenIdle: (callback: () => Promise<void>) => { idle = callback; return noop; } },
    "./neighbourWarmth": { neighboursToWarm },
    "../page/store": { pageUi: () => ({ menuOpen: false, readerTabId: null, press: null }) },
    "./deckPull": { deckPull: { stage: { value: 0 } }, PULL_STAGE: { idle: 0 }, deckPullGrowing: () => null, deckPullArmed: () => null, showPulledPage: noop },
    "./deckTurn": { deckRevisionOf: () => "", noteDeckRevision: noop },
    "./drawnPages": { drawnPages },
    "../app/screenLayout": { useScreenLayout: createStore(() => ({ layout: { name: "phone" } })) },
    "../pages/store": {
      settled: async (run: () => unknown) => run(),
      storeNavigation: noop,
      pageNavigation: () => null,
      livePageIds: async () => [],
      warmPageInBackground: async () => true,
      listenToPages: (receive: typeof onPageEvent) => { onPageEvent = receive; },
    },
    "../../platform/links": { setHidesFromRecents: noop },
    "../../platform/lab": { labTrace: noop },
    "../app/interactionPerf": { markTiming: noop },
    "./archiveCard": { hideArchiveCard: noop },
    ...browseModules,
  });
  browse.useBrowse.setState({ surface: "deck" });
  const undo = () => {
    assert.ok(toast?.action);
    return toast.action.run;
  };
  const visible = () => tabsState.deckOrder(tabs.currentTabs()).filter((tab) => tab.isPrivate === tabs.useTabs.getState().incognito).map((tab) => tab.id);
  return { tabs, browse, counts, search, undo, visible, rows, visits, waitForIdle: () => idle?.(), sendPageEvent: (event: PageEngineEvent) => onPageEvent?.(event) };
}

function shareAddHarness(t: { after(run: () => void): void }, fallback = false, removeShareAdd: () => boolean = () => true) {
  const dir = mkdtempSync(join(tmpdir(), "ardia-share-add-"));
  const file = join(dir, "browser.db");
  const db = nodeDatabase(fallback ? ":memory:" : file);
  t.after(() => {
    db.close();
    rmSync(dir, { recursive: true, force: true });
  });
  const noop = () => undefined;
  const database = load<typeof import("../store/database.ts")>("../store/database.ts", {
    "./opening": { openStore },
    "../../platform/database": {
      openSqlDatabase: () => {
        if (fallback) throw new Error("SQLITE_CANTOPEN");
        return db;
      },
      openExistingSqlDatabase: () => null,
      openMemoryDatabase: () => db,
      SYNCED_COMMITS: "PRAGMA synchronous = FULL",
    },
    "../app/launchFlags": { isDemoSession: () => false, launchArguments: () => ({ isDemo: false }) },
  });
  const acknowledged: string[] = [];
  let id = 0;
  const loadTabs = () => load<typeof import("../tabs/store.ts")>("../tabs/store.ts", {
    "./tabsState": tabsState,
    "./received": received,
    "../telemetry/telemetry": { countUsage: noop },
    "../../lib/ids": { newUuid: () => `tab-${++id}` },
    "../../platform/links": { acknowledgeShareAdd: (id: string) => {
      acknowledged.push(id);
      return removeShareAdd();
    } },
    "../../platform/lab": { labTrace: noop },
    "../store/database": database,
    "../store/browserDatabase": browserDatabase,
    "./pictures": { forTheDatabase: (tab: unknown) => tab, forgetPictures: noop },
    "./warmPictures": { forgetWarmPictures: noop },
    "../pages/store": { endPages: noop, deletePageSnapshots: noop, snapshotsCommitted: noop, savePageState: async () => null },
  });
  const shared = { key: "request", url: "https://example.com/", title: "Example", profileSyncId: null };
  return { tabs: loadTabs(), reloadTabs: loadTabs, database, acknowledged, shared, file };
}

test("Share Add stays pending in the native inbox when SQLite falls back to memory", (t) => {
  const { tabs, database, acknowledged, shared } = shareAddHarness(t, true);
  assert.equal(database.browserDatabaseStatus().health, "unreadable");
  assert.ok(tabs.addTabFromShare(shared));
  const afterInsert = acknowledged.splice(0);
  assert.equal(tabs.addTabFromShare(shared), null);
  assert.deepEqual({ afterInsert, afterReplay: acknowledged }, { afterInsert: [], afterReplay: [] });
});

for (const clearArchive of [false, true]) {
  test(`Share Add is acknowledged only after a busy SQLite database commits ${clearArchive ? "Delete All Archived Tabs" : "the individual archive deletion"}`, (t) => {
    const { tabs, database, acknowledged, shared, file } = shareAddHarness(t);
    t.mock.timers.enable({ apis: ["setTimeout"] });
    const db = database.tabDatabase();
    const blocker = nodeDatabase(file);
    blocker.exec("BEGIN IMMEDIATE");
    try {
      const tab = tabs.addTabFromShare(shared);
      assert.ok(tab);
      tabs.closeTabById(tab.id);
      if (clearArchive) tabs.clearArchivedTabs();
      else assert.equal(tabs.deleteArchivedTabsById([tab.id]), 1);
      assert.equal(tabs.tabWritesPending(), true);
      assert.deepEqual(acknowledged, []);
      assert.equal(tabs.addTabFromShare(shared), null);
    } finally {
      blocker.exec("ROLLBACK");
      blocker.close();
    }
    assert.equal(tabs.flushTabWrites(), true);
    assert.deepEqual(acknowledged, [shared.key]);
    assert.equal(browserDatabase.readOpenTabs(db).length, 0);
    assert.equal(browserDatabase.countArchivedTabs(db), 0);
    assert.equal(tabs.flushTabWrites(), true);
    assert.deepEqual(acknowledged, [shared.key]);
  });
}

test("a committed Share Add deletion survives removal failures and an inbox replay", (t) => {
  let attempts = 0;
  let canRemove = false;
  let inInbox = true;
  const { tabs, reloadTabs, database, shared } = shareAddHarness(t, false, () => {
    if (!canRemove) {
      if (++attempts % 2 === 0) throw new Error("native inbox is unavailable");
      return false;
    }
    inInbox = false;
    return true;
  });
  const tab = tabs.addTabFromShare(shared);
  assert.ok(tab);
  tabs.closeTabById(tab.id);
  assert.equal(tabs.deleteArchivedTabsById([tab.id]), 1);
  assert.equal(browserDatabase.countArchivedTabs(database.tabDatabase()), 0);
  assert.equal(inInbox, true);

  assert.ok(attempts >= 2);
  canRemove = true;
  const relaunched = reloadTabs();
  assert.equal(relaunched.addTabFromShare(shared), null);
  assert.equal(inInbox, false);
  assert.deepEqual(browserDatabase.pendingShareAddAcknowledgements(database.tabDatabase()), []);
  assert.equal(browserDatabase.readOpenTabs(database.tabDatabase()).length, 0);
});

test("a queued Share Add replay cannot recreate a tab after deletion acknowledges the inbox", async (t) => {
  let inInbox = true;
  let canRemove = false;
  const { tabs, database, shared } = shareAddHarness(t, false, () => {
    if (!canRemove) return false;
    inInbox = false;
    return true;
  });
  const tab = tabs.addTabFromShare(shared);
  assert.ok(tab);
  assert.equal(inInbox, true);
  const replay = Promise.resolve().then(() => tabs.addTabFromShare(shared));
  canRemove = true;
  tabs.closeTabById(tab.id);
  assert.equal(tabs.deleteArchivedTabsById([tab.id]), 1);
  assert.equal(inInbox, false);
  assert.equal(await replay, null);
  assert.equal(browserDatabase.readOpenTabs(database.tabDatabase()).length, 0);
});

test("clearing 4097 archived Share Adds keeps the first receipt for a queued replay", async (t) => {
  t.mock.timers.enable({ apis: ["Date"], now: 100_000 });
  const { tabs, database, acknowledged, shared } = shareAddHarness(t);
  const db = database.tabDatabase();
  db.run(`WITH RECURSIVE shares(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM shares WHERE n < 4097)
    INSERT INTO tabs (id, url, title, created, lastActive, archivedAt, position, origin, receivedKey)
    SELECT 'tab-' || n, 'https://example.com/', 'Example', 1, 1, 1, n, 'share', 'share-request-' || n FROM shares`);
  db.run("INSERT INTO share_add_acknowledgements (key) SELECT receivedKey FROM tabs ORDER BY position");
  const first = { ...shared, key: "request-1" };
  const replay = Promise.resolve().then(() => tabs.addTabFromShare(first));
  tabs.clearArchivedTabs();
  assert.equal(acknowledged.length, 4097);
  assert.equal(acknowledged[0], first.key);
  assert.equal(browserDatabase.countArchivedTabs(db), 0);
  assert.equal(browserDatabase.shareAddAcknowledgement(db, "share-request-1")?.acknowledgedAt, 100_000);
  assert.equal(await replay, null);
  assert.equal(browserDatabase.readOpenTabs(db).length, 0);

  browserDatabase.recordShareAddAcknowledgement(db, "share-request-4097", 160_001);
  assert.equal(browserDatabase.shareAddAcknowledgement(db, "share-request-1"), null);
});

test("Share Open stays in the inbox through onboarding and a restart until JS opens it", async () => {
  const link = { kind: "open", source: "share", url: "https://example.com/", shareOpenId: "share-open-id" } as const;
  let pending: typeof link | null = link;
  const events: string[] = [];
  const noop = () => undefined;
  async function start(showing: boolean, live: boolean) {
    const held = load("../links/heldLinks.ts", { "./linkRules": linkRules });
    let onLink: (link: typeof pending) => void = noop;
    const links = load<typeof import("../links/links.ts")>("../links/links.ts", {
      "react-native": { Platform: { OS: "ios" }, AppState: { addEventListener: noop } },
      "../../platform/links": {
        initialLink: async () => live ? null : pending,
        addLinkListener: (listen: typeof onLink) => { onLink = listen; },
        acknowledgeOpen: async (id: string) => { events.push(id); pending = null; },
      },
      "../browse/store": {
        useBrowse: { setState: noop },
        forgetTabFromAnotherApp: noop,
        openPageFromAnotherApp: (url: string) => events.push(url),
      },
      "../onboarding/store": { useOnboarding: createStore(() => ({ showing })) },
      "../voice/store": { canSearchByVoice: () => false, closeVoiceSearch: noop },
      "../tabs/store": { useTabs: { getState: () => ({ incognito: false }) } },
      "../sync/store": { syncData: () => ({ status: { isEnabled: false } }) },
      "../search/store": { dismissSearch: noop },
      "../settings/nav": { closeSettings: noop },
      "../library/store": { closeLibrary: noop },
      "../page/actions": { closeFind: noop, closePageMenu: noop, closeReader: noop },
      "../store/database": { browserDatabase: () => ({}) },
      "../store/browserDatabase": { readPreferences: () => ({}), writePreference: noop },
      "../app/bootState": { useBoot: { getState: () => ({ failures: 0 }) } },
      "../pages/store": { settled: (run: () => unknown) => run() },
      "../telemetry/telemetry": { countPublicUsage: noop },
      "../../lib/serialQueue": { serialQueue },
      "./heldLinks": held,
      "./linkRules": linkRules,
    });
    links.startLinks();
    await new Promise<void>((resolve) => setImmediate(resolve));
    if (live && pending) onLink(pending);
    await new Promise<void>((resolve) => setImmediate(resolve));
  }

  await start(true, false);
  assert.deepEqual(events, []);
  assert.equal(pending, link);
  await start(false, true);
  assert.deepEqual(events, [link.url, link.shareOpenId]);
  assert.equal(pending, null);
  await start(false, false);
  assert.deepEqual(events, [link.url, link.shareOpenId]);
});

test("Close All Undo returns the manually restored front tab and persists every member's final rank", () => {
  const h = harness("ios");
  h.browse.closeAllFromDeck();
  assert.equal(h.tabs.restoreArchivedTab(h.rows.get("b")!), true);
  const front = h.tabs.reopenClosedTab();
  assert.equal(front?.id, "b");
  assert.deepEqual(h.visible(), ["d", "a", "c", "b"]);
  assert.equal(h.tabs.currentTabs().selectedId, "b");
  const persisted = [...h.rows.values()];
  assert.deepEqual(h.tabs.currentTabs().open, h.tabs.currentTabs().open.map((tab) => h.rows.get(tab.id)));
  const relaunched = tabsState.launchTabs(persisted, 0);
  assert.deepEqual(tabsState.deckOrder(relaunched).map((tab) => tab.id), ["d", "a", "c", "b"]);
  assert.equal(relaunched.selectedId, "b");
});

for (const os of ["ios", "android"] as const) {
  for (const privateSearch of [false, true]) {
    test(`${os}: Close All Undo returns an already restored survivor and leaves ${privateSearch ? "Incognito" : "regular"} search`, (t) => {
      const h = harness(os);
      h.browse.closeAllFromDeck();
      const undo = h.undo();
      assert.equal(h.tabs.deleteArchivedTabsById(["b", "c"]), 2);
      for (const id of ["a", "d"]) assert.equal(h.tabs.restoreArchivedTab(h.rows.get(id)!), true);
      assert.deepEqual(h.visible(), ["a", "d"]);
      if (privateSearch) h.browse.newIncognitoTab();
      else h.browse.newTab();
      h.browse.useBrowse.setState({ sheet: "archive" });
      assert.equal(h.search.open, true);
      const reopen = t.mock.method(h.tabs, "reopenClosedTab");
      undo();
      assert.equal(reopen.mock.calls[0]?.result?.id, "a");
      assert.equal(h.tabs.useTabs.getState().incognito, false);
      assert.equal(h.search.open, false);
      assert.equal(h.search.incognitoOnCancel, null);
      assert.equal(h.browse.useBrowse.getState().sheet, null);
      assert.equal(h.browse.useBrowse.getState().surface, "deck");
      assert.deepEqual(h.visible(), ["d", "a"]);
      assert.equal(h.tabs.currentTabs().selectedId, "a");
      assert.deepEqual(h.tabs.currentTabs().undo, []);
      assert.deepEqual(h.counts, privateSearch ? [] : ["close_all_undone"]);
      undo();
      assert.equal(h.tabs.reopenClosedTab(), null);
      assert.deepEqual(h.counts, privateSearch ? [] : ["close_all_undone"]);
    });

    test(`${os}: Close All Undo leaves ${privateSearch ? "Incognito" : "regular"} search, restores space, order and front card`, () => {
      const h = harness(os);
      h.browse.closeAllFromDeck();
      const undo = h.undo();
      assert.equal(h.browse.useBrowse.getState().surface, "start");
      h.tabs.applyTabSpaces({ ...h.tabs.currentTabs().spaces, current: "work" });
      if (privateSearch) h.browse.newIncognitoTab();
      else h.browse.newTab();
      h.browse.useBrowse.setState({ sheet: "archive" });
      assert.equal(h.search.open, true);
      undo();
      assert.equal(h.tabs.useTabs.getState().incognito, false);
      assert.equal(h.search.open, false);
      assert.equal(h.search.incognitoOnCancel, null);
      assert.equal(h.browse.useBrowse.getState().sheet, null);
      assert.equal(h.browse.useBrowse.getState().surface, "deck");
      assert.equal(h.tabs.currentTabs().spaces.current, "home");
      assert.deepEqual(h.visible(), ["d", "a", "c", "b"]);
      assert.equal(h.tabs.currentTabs().selectedId, "b");
      assert.equal(h.counts.filter((field) => field === "close_all_undone").length, privateSearch ? 0 : 1);
      undo();
      assert.equal(h.counts.filter((field) => field === "close_all_undone").length, privateSearch ? 0 : 1);
    });
  }
}

for (const selected of [false, true]) {
  for (const from of [null, "home"]) {
    test(`Move to Space Undo restores a ${selected ? "selected" : "background"} tab from ${from}`, () => {
      const h = harness("ios");
      const id = selected ? "b" : "a";
      h.tabs.useTabs.setState((state) => ({ open: state.open.map((tab) => tab.id === id ? { ...tab, profileSyncId: from } : tab) }));
      h.tabs.moveTabToSpace(id, "work", "Work");
      const undo = h.undo();
      assert.equal(tabsState.findTab(h.tabs.currentTabs(), id)?.profileSyncId, "work");
      undo();
      assert.equal(tabsState.findTab(h.tabs.currentTabs(), id)?.profileSyncId, from);
      assert.equal(h.tabs.currentTabs().selectedId, "b");
      assert.ok(h.visible().includes(id));
      assert.deepEqual(h.counts, ["tabs_moved_to_space", "move_to_space_undone"]);
      undo();
      assert.deepEqual(h.counts, ["tabs_moved_to_space", "move_to_space_undone"]);
    });
  }
}

test("Move Undo preserves Incognito search and its private front tab", () => {
  const h = harness("android");
  h.tabs.moveTabToSpace("b", "work", "Work");
  const undo = h.undo();
  h.browse.newIncognitoTab();
  const privateTab = tabsState.openTab(h.tabs.currentTabs(), { url: "https://private.example/", origin: "typed", isPrivate: true }, 10, "private");
  h.tabs.useTabs.setState(privateTab.change.data);
  undo();
  assert.equal(tabsState.findTab(h.tabs.currentTabs(), "b")?.profileSyncId, "home");
  assert.equal(h.tabs.useTabs.getState().incognito, true);
  assert.equal(h.tabs.currentTabs().selectedId, "private");
  assert.equal(h.search.open, true);
  assert.deepEqual(h.visible(), ["private"]);
  assert.deepEqual(h.counts, ["tabs_moved_to_space"]);
});

test("Move Undo preserves a newly selected space and does nothing after its tab closes", () => {
  const h = harness("android");
  h.tabs.moveTabToSpace("b", "work", "Work");
  const undo = h.undo();
  h.tabs.applyTabSpaces({ ...h.tabs.currentTabs().spaces, current: "work" });
  undo();
  assert.equal(h.tabs.currentTabs().spaces.current, "work");
  assert.equal(h.tabs.currentTabs().selectedId, null);
  h.tabs.closeTabById("b");
  undo();
  assert.deepEqual(h.counts, ["tabs_moved_to_space", "move_to_space_undone"]);
});

test("a subsequent close permanently invalidates Close All Undo even if the newer archive is deleted", () => {
  const h = harness("ios");
  h.browse.closeAllFromDeck();
  const undo = h.undo();
  const made = tabsState.openTab(h.tabs.currentTabs(), { url: "https://new.example/", origin: "typed", isPrivate: false }, 10, "new");
  h.tabs.useTabs.setState(made.change.data);
  h.tabs.closeTabById("new");
  h.tabs.deleteArchivedTabsById(["new"]);
  undo();
  assert.deepEqual(h.visible(), []);
  assert.deepEqual(h.counts, []);
});

test("deleting part of the archive preserves eligible Close All Undo and the surviving deck order", () => {
  const h = harness("ios");
  h.browse.closeAllFromDeck();
  const undo = h.undo();
  assert.equal(h.tabs.deleteArchivedTabsById(["a"]), 1);
  undo();
  assert.deepEqual(h.visible(), ["d", "c", "b"]);
  assert.equal(h.tabs.currentTabs().selectedId, "b");
  assert.deepEqual(h.counts, ["close_all_undone"]);
});

const noop = () => undefined;
const nullValue = () => null;
const appearance = () => ({ dark: false, canvas: "#fff" });
const styleSheet = { create: <T,>(styles: T) => styles };

for (const damage of ["a damaged visits index", "a renamed visits column"]) {
  test(`startup quarantines a database with ${damage} and reports recovery when the UI is ready`, (t) => {
    t.mock.timers.enable({ apis: ["setInterval"] });
    const directory = mkdtempSync(join(tmpdir(), "ardia-visits-"));
    t.after(() => rmSync(directory, { recursive: true, force: true }));
    const file = join(directory, "browser.db");
    const quarantined = join(directory, "browser.db.corrupt-1700");
    const seeded = nodeDatabase(file);
    seeded.exec("PRAGMA page_size = 1024");
    migrate(seeded);
    seeded.run("INSERT INTO visits (url, title, visitedAt, transition) VALUES (?, ?, 1, 'link')", ["https://old.example/", "Old"]);
    if (damage === "a renamed visits column") {
      seeded.exec("ALTER TABLE visits RENAME COLUMN visitedAt TO oldVisitedAt");
      assert.equal(seeded.first<{ user_version: number }>("PRAGMA user_version")?.user_version, SCHEMA_VERSION);
      assert.equal(seeded.first<{ integrity_check: string }>("PRAGMA integrity_check(1)")?.integrity_check, "ok");
      seeded.close();
    } else {
      const index = seeded.first<{ rootpage: number }>("SELECT rootpage FROM sqlite_schema WHERE name = 'visits_visitedAt'");
      seeded.close();
      assert.ok(index);
      const bytes = readFileSync(file);
      bytes[(index.rootpage - 1) * 1024] = 0xff;
      writeFileSync(file, bytes);
    }
    const damaged = readFileSync(file);

    const store = openStore({
      open: () => nodeDatabase(file),
      openReadOnly: () => existsSync(file) ? nodeDatabase(file, true) : null,
      openMemory: () => nodeDatabase(),
      setAside: (stamp) => {
        renameSync(file, join(directory, `browser.db.corrupt-${stamp}`));
        return true;
      },
    }, () => 1700);
    const warnings: string[][] = [];
    let acknowledged = false;
    const { browse, tabs } = harness("ios", {
      "../history/store": { history: () => createHistoryLog(store.db) },
      "../store/database": { browserDatabaseHealth: () => store.health },
      "../store/opening": { STORE_HEALTH_WORDS },
      "../../platform/database": { acknowledgeBrowserDatabaseRecovery: () => { acknowledged = true; } },
      "../toasts/store": { showToast: (message: string, icon: string) => warnings.push([message, icon]) },
    });
    t.mock.method(tabs, "loadTabs", noop);
    t.mock.method(tabs, "archiveDueTabs", noop);
    t.mock.method(tabs, "onTabWritesStalled", noop);
    browse.startBrowser();
    assert.deepEqual(readFileSync(quarantined), damaged);
    assert.equal(store.health, "recovered");
    assert.equal(store.quarantined, true);
    assert.deepEqual(warnings, []);
    assert.equal(acknowledged, false);
    browse.tellStoreHealth();
    assert.deepEqual(warnings, [[STORE_HEALTH_WORDS.recovered, "warning"]]);
    assert.ok(acknowledged);
    assert.equal(createHistoryLog(store.db).record("https://new.example/", "New", "link", null, 2)?.id, 1);
  });
}

test("a primed deck page defers requests and warm visits until the card opens", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval", "setTimeout"] });
  const h = harness("ios");
  const { browse, tabs } = h;
  t.mock.method(tabs, "loadTabs", noop);
  t.mock.method(tabs, "onTabWritesStalled", noop);
  browse.startBrowser();
  browse.useBrowse.setState({ surface: "browsing" });
  const selected = tabs.currentTabs().selectedId;
  assert.equal(selected, "b");
  browse.pageStateChanged("b", { title: "", isLoading: false } as PageState);
  h.waitForIdle();
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.ok(h.counts.includes("tab_neighbours_warmed"));
  const visit = "https://c.example/visited";
  h.sendPageEvent({ name: "page.visited", pageId: "c", url: visit, title: "A held visit", kind: "link" });

  const { PageSurface } = load<typeof import("../../components/browsing/PageSurface.tsx")>("../../components/browsing/PageSurface.tsx", {
    react: {
      useCallback: <T,>(value: T) => value,
      useEffect: noop,
      useLayoutEffect: (effect: () => void) => effect(),
      useMemo: <T,>(factory: () => T) => factory(),
      useRef: <T,>(current: T) => ({ current }),
      useState: <T,>(initialize: () => T) => [initialize(), noop],
    },
    "react-native": { Platform: { OS: "ios" }, StyleSheet: styleSheet },
    "../../state/browse/store": browse,
    "../../state/browse/hooks": {
      useArrivalCover: nullValue, useNavigation: nullValue, useOpeningCover: nullValue, usePageArriving: nullValue,
      usePageCovered: nullValue, usePageTone: nullValue, usePageVeiled: nullValue,
    },
    "../../lib/pageTone": { shownTone: nullValue },
    "../../state/browse/destination": { useDestinationCover: nullValue },
    "../../state/tabs/store": tabs,
    "../../state/media/store": { useMiniPlayerRoom: () => 0 },
    "../../state/toasts/store": { useToastRoom: () => 0 },
    "../../state/tabs/hooks": { useCanReopen: () => false },
    "../../state/settings/hooks": { usePreferences: nullValue },
    "../../state/settings/settingsRules": { pageSwipe: nullValue },
    "../../lib/profileLook": { nativeLookColors: nullValue },
    "../ui": { PageView: "PageView", usePageTheme: appearance, useProfileLook: appearance, useTheme: appearance },
  });
  const prompts: string[] = [];
  const { PageRequestHost } = load<typeof import("../../components/browsing/PageRequests.tsx")>("../../components/browsing/PageRequests.tsx", {
    react: { useState: (value: unknown) => [value], useEffect: (effect: () => void) => effect() },
    "react-native": { Platform: { OS: "ios" }, StyleSheet: styleSheet },
    "../../state/page/hooks": { usePageRequest: () => ({ id: "alert" }) },
    "../../state/page/pagePrompts": { requestPlan: () => ({ kind: "dialog", dialog: {} }) },
    "./systemRequest": { presentSystemRequest: (request: { id: string }) => prompts.push(request.id) },
    "../ui": { useTheme: appearance, dialogLayout: {}, font: {}, radius: {}, space: {} },
  });
  const tab = tabsState.findTab(tabs.currentTabs(), "c")!;
  browse.useBrowse.setState({ surface: "deck" });
  const renderPage = () => {
    const primed = browse.useBrowse.getState().primed === tab.id;
    const native = PageSurface({ tab, toneBottom: 0, primed });
    const dialog = PageRequestHost({ tabId: tab.id, suspended: native.props.primed });
    if (dialog) dialog.type(dialog.props);
  };

  browse.primePage(tab.id);
  renderPage();
  assert.deepEqual(prompts, []);
  assert.deepEqual(h.visits, []);
  assert.equal(h.counts.includes("tab_switches_warm"), false);
  browse.unprimePage();
  assert.equal(tabs.currentTabs().selectedId, selected);
  assert.equal(browse.useBrowse.getState().opening, null);
  assert.deepEqual(h.visits, []);
  assert.deepEqual(prompts, []);

  browse.primePage(tab.id);
  renderPage();
  browse.beginOpeningTab(tab.id);
  renderPage();
  assert.equal(tabs.currentTabs().selectedId, tab.id);
  assert.equal(browse.useBrowse.getState().primed, null);
  assert.equal(h.counts.filter((field) => field === "tab_switches_warm").length, 1);
  assert.deepEqual(h.visits, [visit]);
  assert.deepEqual(prompts, ["alert"]);
});

test("the same cover replaces its placeholder with the opening card face and keeps its width", () => {
  const { browse, tabs } = harness("ios");
  const tab = tabsState.findTab(tabs.currentTabs(), "c")!;
  const slots: unknown[] = [];
  let cursor = 0;
  let changed = false;
  const { PageCover } = load<typeof import("../../components/browsing/PageCover.tsx")>("../../components/browsing/PageCover.tsx", {
    react: {
      memo: <T,>(component: T) => component,
      useEffect: noop,
      useState: <T,>(initial: T | (() => T)) => {
        const index = cursor++;
        if (!(index in slots)) slots[index] = typeof initial === "function" ? (initial as () => T)() : initial;
        return [slots[index], (value: T) => { slots[index] = value; changed = true; }];
      },
    },
    "react-native": { Platform: { OS: "ios" }, Dimensions: { get: () => ({ width: 400, height: 800 }) }, useWindowDimensions: () => ({ width: 400, height: 800 }), StyleSheet: styleSheet },
    "react-native-reanimated": { default: { View: "AnimatedView" }, useAnimatedProps: nullValue, useAnimatedStyle: nullValue, useSharedValue: (value: number) => ({ value }) },
    "../../lib/pageCover": coverRules,
    "../../state/app/interactionPerf": { countRender: noop },
    "../../state/browse/hooks": { useDeckOpeningPage: () => browse.useBrowse.getState().opening === tab.id, usePageTone: nullValue },
    "../../state/browse/store": {
      ...browse,
      useBrowse: Object.assign((select: (state: ReturnType<typeof browse.useBrowse.getState>) => unknown) => select(browse.useBrowse.getState()), browse.useBrowse),
    },
    "../../state/pages/store": { pageNavigation: nullValue },
    "../../state/search/omnibox": { display: (url: string) => new URL(url) },
    "../../state/app/launchFlags": { launchArguments: () => ({ loadFreeze: null }) },
    "../../state/tabs/store": tabs,
    "../../state/tabs/tabsState": tabsState,
    "../../state/tabs/warmPictures": { useWarmPicture: nullValue },
    "../ui": { usePageTheme: appearance, TabFace: "TabFace" },
    "./PageLoadingPlaceholder": { PageLoadingPlaceholder: "Placeholder" },
    "../../state/browse/destination": { destinationCovers: () => false },
    "../../lib/sharedWords": words,
  });
  const face = () => {
    let tree: ReturnType<typeof PageCover>;
    do {
      cursor = 0;
      changed = false;
      tree = PageCover({ tab });
    } while (changed);
    return (tree as ReactElement<{ children: ReactElement<{ cardWidth?: number; children: ReactElement }> }>).props.children;
  };
  browse.primePage(tab.id);
  assert.equal(face().type, "Placeholder");
  browse.beginOpeningTab(tab.id, false, 196);
  const opening = face();
  assert.equal(opening.props.cardWidth, 196);
  assert.equal(opening.props.children.type, "TabFace");
  browse.useBrowse.setState({ opening: null, openingCardWidth: null });
  assert.equal(face().props.cardWidth, 196);
});

function growthHarness() {
  const springs: Array<(finished: boolean) => void> = [];
  const identity = (value: unknown) => value;
  const motion = load<typeof import("./deckPull.ts")>("./deckPull.ts", {
    "react-native": { Platform: { OS: "ios" } },
    "react-native-reanimated": {
      makeMutable: (value: unknown) => ({ value }),
      ReduceMotion: { Never: "never" },
      runOnJS: identity,
      runOnUI: identity,
      withSpring: (to: number, _config: unknown, finish?: (finished: boolean) => void) => {
        if (finish) springs.push(finish);
        return 1 - to;
      },
      withTiming: identity,
    },
    "../../lib/deckPull": pullGeometry,
    "../../platform/lab": { labTrace: () => undefined },
  });
  const geometry = deckGeometry(440, 956, 62, 34, 0, "ios", "redesigned", 48, 55);
  const target = pullGeometry.stackPullTarget(geometry, "a", 0, 0, 0);
  const landings: Array<{ id: string; interrupted: boolean }> = [];
  const grow = (steady = false) =>
    motion.growDeckPull(target, () => undefined, (id, interrupted) => landings.push({ id, interrupted }), steady);
  return { motion, springs, landings, grow };
}

test("only the live growing page can interrupt the spring and its matching completion runs once", () => {
  const { motion, springs, landings, grow } = growthHarness();
  assert.equal(grow(), true);
  assert.equal(motion.landGrowingPage("a"), false);
  motion.showGrowingPageLive("a");
  assert.equal(motion.landGrowingPage("b"), false);
  assert.equal(motion.landGrowingPage("a"), true);
  assert.equal(motion.deckPull.shrink.value, 0);
  assert.equal(motion.deckPull.reveal.value, 0);
  springs[0]!(false);
  assert.equal(motion.landGrowingPage("a"), false);
  springs[0]!(false);
  assert.deepEqual(landings, [{ id: "a", interrupted: true }]);

  motion.endDeckPull();
  assert.equal(grow(), true);
  motion.showGrowingPageLive("a");
  springs[0]!(true);
  assert.equal(landings.length, 1);
  motion.deckPull.shrink.value = 0;
  springs[1]!(true);
  assert.equal(motion.landGrowingPage("a"), false);
  assert.deepEqual(landings, [{ id: "a", interrupted: true }, { id: "a", interrupted: false }]);
  motion.endDeckPull();
});

test("Reduce Motion allows touches when its live fade begins without interrupting a spring", () => {
  const { motion, springs, landings, grow } = growthHarness();
  assert.equal(grow(true), true);
  assert.deepEqual(springs, []);
  motion.showGrowingPageLive("a");
  assert.equal(motion.growingPageIsLive("a"), false);
  motion.showGrowingPage("a");
  assert.equal(motion.growingPageIsLive("a"), true);
  assert.equal(motion.landGrowingPage("a"), false);
  assert.deepEqual(landings, [{ id: "a", interrupted: false }]);
  motion.endDeckPull();
});
