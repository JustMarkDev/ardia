import { DEMO_SETTINGS, PERSONAL, writeSession } from "./sessions-lib.mjs";
import { titleOf, urlOf } from "./stand-ins.mjs";

const NOW = Date.now();
const T = (id, site, extra = {}) => ({ id, profileId: "default", url: site ? urlOf(site) : "", title: site ? titleOf(site) : "", lastActiveAt: NOW, createdAt: NOW, ...extra });
const tile = (id, site, extra = {}) => T(id, site, { pinned: true, pinnedUrl: urlOf(site), ...extra });
const FRAME = [40, 40, 1500, 960];
const LOOK = { ...DEMO_SETTINGS, addressBar: "toolbar", newTabButtonPosition: "bottom", interfaceScale: 1.5, sidebarWidth: 250, cliControl: true, warnBeforeClosingWindow: false, warnBeforeClosingLastTab: false };
const build = (file, { profiles = [PERSONAL], tabs, active, activeTabIds, frame = FRAME, settings = {} }) =>
  writeSession(file, { profiles, tabs, active, activeTabIds, frame, settings: { ...LOOK, ...settings } });

const TILES = [tile("p1", "mail"), tile("p2", "calendar"), tile("p3", "chat"), tile("p4", "notes")];

build("session-0251n6-containers.json", {
  tabs: [
    ...TILES,
    T("t1", "docpad"),
    T("t2", "roadmap", { containerId: "default-work" }),
    T("t3", "changelog", { containerId: "default-work" }),
    T("t4", "library", { containerId: "default-banking" }),
    T("t5", "groceries", { containerId: "default-shopping" }),
    T("t6", "eats", { containerId: "default-shopping" }),
    T("t7", "weather", { containerId: "default-personal" }),
  ],
  active: "t2",
  settings: { sidebarWidth: 330, interfaceScale: 1.25 },
});

build("session-0251n6-copyurl.json", {
  tabs: [...TILES, T("t1", "docpad"), T("t2", "lexicon"), T("t3", "crumbs")],
  active: "t1",
  settings: { interfaceScale: 1.25 },
});

build("session-0251n6-handoff.json", {
  tabs: [T("t1", "docpad"), T("t2", "forum"), T("t3", "lexicon"), T("t4", "weather")],
  active: "t2",
  settings: { interfaceScale: 1 },
});

build("session-0251n6-rename.json", {
  tabs: [T("t1", "docpad"), T("t2", "ferry"), T("t3", "hostel"), T("t4", "eats"), T("t5", "trails"), T("t6", "library")],
  active: "t1",
  settings: { sidebarWidth: 330, interfaceScale: 1.25 },
});
