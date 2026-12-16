import { DEMO_SETTINGS, PERSONAL, writeSession } from "./sessions-lib.mjs";
import { titleOf, urlOf } from "./stand-ins.mjs";

const NOW = Date.now();
const T = (id, site, extra = {}) => ({ id, profileId: "default", url: site ? urlOf(site) : "", title: site ? titleOf(site) : "", lastActiveAt: NOW, createdAt: NOW, ...extra });
const tile = (id, site) => T(id, site, { pinned: true, pinnedUrl: urlOf(site) });
const folder = (id, name, tabIds, extra = {}) => ({ id, windowId: "w1", profileId: "default", name, icon: null, color: null, collapsed: false, pinned: false, tabIds, createdAt: 1, ...extra });
const FRAME = [40, 40, 1500, 960];
const LOOK = { ...DEMO_SETTINGS, addressBar: "toolbar", newTabButtonPosition: "bottom", interfaceScale: 1.5, sidebarWidth: 250, cliControl: true, warnBeforeClosingWindow: false, warnBeforeClosingLastTab: false };
const build = (file, { tabs, groups, active, frame = FRAME, settings = {} }) => writeSession(file, { profiles: [PERSONAL], tabs, groups, active, frame, settings: { ...LOOK, ...settings } });

const TILES = [tile("p1", "mail"), tile("p2", "calendar"), tile("p3", "chat"), tile("p4", "notes")];
const TRIP = [T("g1", "ferry", { groupId: "trip" }), T("g2", "hostel", { groupId: "trip" }), T("g3", "eats", { groupId: "trip" })];

build("session-0251n5-size.json", {
  tabs: [...TILES, ...TRIP, T("t1", "docpad"), T("t2", "lexicon"), T("t3", "crumbs"), T("t4", "dailyledger")],
  groups: [folder("trip", "Weekend trip", TRIP.map((t) => t.id), { color: "orange" })],
  active: "t1",
  settings: { sidebarWidth: 330, interfaceScale: 1.25 },
});

build("session-0251n5-player.json", {
  tabs: [...TILES, T("t1", "docpad"), T("m1", "coastline"), T("m2", "deskradio"), T("m3", "fieldnotes"), T("t2", "lexicon")],
  active: "t1",
});

build("session-0251n5-newtab.json", {
  tabs: [...TILES, T("t1", "docpad"), T("t2", "lexicon"), T("t3", "crumbs")],
  active: "t1",
  settings: { newTabPosition: "bottom", sidebarWidth: 360 },
});

build("session-0251n5-switch.json", {
  tabs: [T("t1", "docpad"), T("t2", "roadmap"), T("t3", "changelog"), T("t4", "crumbs"), T("t5", "weather")],
  active: "t1",
});
