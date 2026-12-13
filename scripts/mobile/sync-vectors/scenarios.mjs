import { compact } from "../../../packages/sync/src/scope.ts";
import { Clock } from "../../../packages/sync/src/hlc.ts";
import { DAY, Folder, MAC, Mac, PHONE, Recorder, START, Trace } from "./harness.mjs";

let trace = new Trace();

export const P1 = "profileoneaaaaaaaaaaaaaaaa";
export const P2 = "profiletwoaaaaaaaaaaaaaaaa";
export const P3 = "profilethreeaaaaaaaaaaaaaa";
const s1 = `p:${P1}`;
const s2 = `p:${P2}`;
const s3 = `p:${P3}`;
const MINI = "macminiaaaaaaaaaaaaaaaaaaa";

function seedMac(mac) {
  mac.put("app", `dev:${MAC}`, { n: "MacBook Pro", k: "mac", f: ["send"], v: "1.2.3", os: "macOS 27", o: [P2, P1, P3] });
  mac.put("app", `prof:${P1}`, { n: "Personal", c: "blue", i: null, d: true });
  mac.put("app", `prof:${P2}`, { n: "Work", c: "green", i: "briefcase" });
  mac.put("app", `prof:${P3}`, { n: "School", c: "pink", i: null });
  mac.put("app", `share:${P3}`, { o: P1 });
  mac.put("app", `pth:${P1}`, { t: { stops: [{ color: { r: 1, g: 0.5, b: 0, a: 1 }, x: 0, y: 0 }, { color: { r: 0, g: 0, b: 1, a: 0.5 }, x: 1, y: 1 }], intensity: 0.6, grain: 0, texture: "grain", translucency: 1, mode: "auto", dark: { stops: [{ color: { r: 0.1, g: 0.2, b: 0.3 }, x: 2, y: -1 }], texture: "tweed", angle: -90 } } });
  mac.put("app", `pth:${P1}:angle`, { a: 45 });
  mac.put("app", `pth:${P2}`, { preset: true });
  mac.put("app", `prof:${P3}`, { n: "School", c: "pink", i: null, th: { stops: [{ color: { r: 0, g: 1, b: 0, a: 1 } }], mode: "light", intensity: 1, grain: 0.3, translucency: 0.5, angle: 370 } });
  mac.put("app", "set:searchEngine", { v: "duckduckgo" });
  mac.put("app", "set:customSearchUrl", { v: "" });
  mac.put("app", "set:customSearchEngines", { v: [{ id: "c1", name: "Docs", keyword: "docs", url: "https://docs.example/?q=%s" }, { id: 7 }] });
  mac.put("app", "set:appearance", { v: "dark" });
  mac.put("app", "set:interfaceStyle", { v: "classic" });
  mac.put("app", "set:shortcuts", { v: { newTab: "cmd+t" } });
  mac.put("app", "pta:x", { apps: ["a"], extra: { nested: [1, 2.5, "ü"] } });
  mac.put("app", "zz:future", { kind: "unknown", n: 1e21, deep: { a: [null, true, -0.5] } });
  mac.put(s1, `tabs:${MAC}`, { n: "MacBook Pro", tabs: [{ u: "https://news.example/", t: "News" }, { u: "https://mail.example/", t: "Mail" }, { u: "https://news.example/", t: "News" }, { u: "netnyahoo://yahu", t: "Game" }] });
  mac.put(s1, "pin:t:t1", { g: null, u: "https://calendar.example/", t: null, i: null, ti: "Calendar", pos: "1" });
  mac.put(s1, "pin:t:t2", { g: null, u: "https://a.example/", t: "A", i: null, ti: "A page", pos: "2" });
  mac.put(s1, "pin:t:t3", { g: null, u: "https://b.example/", t: null, i: "star", ti: "B page", pos: "3" });
  mac.put(s1, "tilefold:t2", { f: "F" });
  mac.put(s1, "tilefold:t3", { f: "F" });
  mac.put(s1, "tilefold:n:F", { n: "Reading" });
  mac.put(s1, "pin:t:r1", { g: null, u: "https://r1.example/", t: null, i: null, ti: "Row one", pos: "4" });
  mac.put(s1, "pin:t:r2", { g: null, u: "https://r2.example/", t: null, i: null, ti: "Row two", pos: "5" });
  mac.put(s1, "pinrow:r1", 1);
  mac.put(s1, "pinrow:r2", 1);
  mac.put(s1, "pinrow:t1", 0);
  mac.put(s1, "pin:g:G1", { n: "Projects", i: null, c: "blue", pos: "6" });
  mac.put(s1, "pin:t:m1", { g: "G1", u: "https://m1.example/", t: null, i: null, ti: "Member one", pos: "1" });
  mac.put(s1, "pin:t:m2", { g: "G1", u: "https://m2.example/", t: null, i: null, ti: "Member two", pos: "2" });
  mac.put(s1, "pinn:g:N1", { n: "Sub", i: null, c: "red", p: "G1" });
  mac.put(s1, "pinn:g:L1", { n: "Loop one", p: "L2" });
  mac.put(s1, "pinn:g:L2", { n: "Loop two", p: "L1" });
  mac.put(s1, "pinn:t:m2", { g: "N1" });
  mac.put(s1, "pord:g:G1", { a: "r1" });
  mac.put(s1, "plet:x", { l: "A" });
  mac.put(s1, "bm:f1", { k: "f", p: "bar", t: "Work", a: 1, pos: "1" });
  mac.put(s1, "bm:b1", { k: "u", p: "f1", t: "Docs", u: "https://docs.example/", a: 2, pos: "2" });
  mac.put(s1, "bm:b0", { k: "u", p: "f1", t: "Wiki", u: "https://wiki.example/", a: 3, pos: "1" });
  mac.put(s1, "bm:orphan", { k: "u", p: "gone", t: "Orphan", u: "https://orphan.example/", a: 4, pos: "5" });
  mac.put(s1, "bm:c1", { k: "f", p: "c2", t: "Loop A", a: 5, pos: "1" });
  mac.put(s1, "bm:c2", { k: "f", p: "c1", t: "Loop B", a: 6, pos: "1" });
  mac.put(s1, "bm:legacy", { k: "u", p: "bar", t: "Game", u: "netnyahoo://yahu", a: 7, pos: "2" });
  mac.put(s1, "bm:weird", { k: "x", p: "bar", t: "Unknown kind", future: true });
  mac.put(s1, "pws:https://bank.example\nluke", { o: "https://bank.example", u: "luke", s: "c2VhbGVkLWxvZ2lu" });
  mac.put(s1, "pws:http://plain.example\nluke", { o: "http://plain.example", u: "luke", s: "c2VhbGVkLWxvZ2lu" });
  mac.put(s1, "pws:https://wrong.example\nluke", { o: "https://other.example", u: "luke", s: "c2VhbGVkLWxvZ2lu" });
  mac.put(s1, "ext:abc", { on: true, inc: false, pin: true });
  mac.put(s1, "otab:t:1", { u: "https://open.example/", extra: "kept" });
  mac.put(s1, "h:https://read.example/", { t: "Reading", n: 1, vt: [START - 2 * DAY] });
  mac.put(s2, `tabs:${MAC}`, { n: "MacBook Pro", tabs: [{ u: "https://work.example/", t: "Work" }] });
  mac.put(s3, `tabs:${MAC}`, { n: "MacBook Pro", tabs: [] });
}

async function joined(device = PHONE) {
  const folder = new Folder();
  const mac = new Mac(folder);
  seedMac(mac);
  await mac.sync();
  folder.now += 1000;
  const phone = new Recorder(trace, folder, device);
  await phone.launch();
  return { folder, mac, phone };
}

const tabs = (list) => list.map(([u, t, at, p]) => ({ u, t, at, ...(p === undefined ? {} : { p }) }));

export const scenarios = {
  async join() {
    const { folder, mac, phone } = await joined();
    await phone.cycle({ name: "iPhone", tabs: tabs([["https://phone.example/", "Phone", START], ["about:blank", "Blank", START + 5], ["https://work-phone.example/", "Work", START, P2], ["https://nowhere.example/", "Lost", START, "missing"]]), visits: [{ u: "https://both.example/", t: "Both", vt: [START - DAY], p: P1 }] });
    await mac.sync();
    folder.now += 15_000;
    await phone.cycle({ name: "iPhone", tabs: tabs([["https://phone.example/", "Phone", START]]), visits: [] });
    folder.now += 15_000;
    await phone.cycle({ name: "iPhone", tabs: tabs([["https://phone.example/", "Phone", START]]), visits: [] });
    await phone.call("forgetView", {});
    await phone.cycle({ name: "iPhone" });
    await phone.call("view", {});
    folder.now += 2 * DAY;
    await phone.cycle({ name: "My iPhone" });
  },
  async manyTabs() {
    const { phone } = await joined();
    await phone.cycle({ name: "iPhone", tabs: Array.from({ length: 40 }, (_, i) => ({ u: `https://site${i}.example/`, t: `Site ${i} ü`, at: START + (i % 7) * 10 + i })) });
  },
  async history() {
    const { folder, mac, phone } = await joined();
    const read = "https://read.example/";
    const fresh = "https://fresh.example/";
    const visits = [{ u: read, t: "Reading on phone", vt: [START - DAY, START - DAY + 1, NaN] }, { u: fresh, t: "Fresh", vt: [START - 3 * DAY] }, { u: "https://old.example/", t: "Old", vt: [START - 120 * DAY] }, { u: "ftp://x.example/", t: "No", vt: [START] }, { u: fresh, t: "", vt: [START - 2 * DAY], p: P3 }];
    await phone.cycle({ name: "iPhone", visits });
    await mac.sync();
    folder.now += 60_000;
    mac.put(s1, `h:${read}`, { t: "Reading", n: 3, vt: [START - 2 * DAY, START - DAY, folder.now] });
    await mac.sync();
    folder.now += 15_000;
    await phone.cycle({ name: "iPhone", visits: [...visits, { u: read, t: "Again", vt: [folder.now - 5000] }] });
    folder.now += 60_000;
    mac.remove(s1, `h:${fresh}`);
    await mac.sync();
    folder.now += 15_000;
    await phone.cycle({ name: "iPhone", visits });
    for (let i = 0; i < 2; i++) {
      folder.now += 15_000;
      await phone.cycle({ name: "iPhone", visits, fetchedDue: [read] });
    }
    await phone.call("removalsDone", { items: [{ profile: P1, urls: [fresh] }, { profile: P3, urls: [fresh, "https://never.example/"] }] });
    folder.now += 60_000;
    await phone.cycle({ name: "iPhone", visits: [{ u: fresh, t: "Fresh again", vt: [START - 3 * DAY, folder.now] }] });
    await mac.sync();
    mac.put(s1, "h:https://many.example/", { t: "Many", n: 200, vt: Array.from({ length: 60 }, (_, i) => START - i * 1000).concat([START, START]) });
    await mac.sync();
    folder.now += 15_000;
    await phone.cycle({ name: "iPhone", visits: [{ u: "https://many.example/", t: "", vt: [START - 500, START - 999_999] }] });
  },
  async sends() {
    const { folder, mac, phone } = await joined();
    await phone.cycle({ name: "iPhone" });
    await phone.call("send", { profile: P1, key: "11111111-1111-4111-8111-111111111111", u: "https://shared.example/", t: "Shared", to: MAC, at: folder.now });
    await phone.call("sendPublished", { key: "11111111-1111-4111-8111-111111111111" });
    await phone.call("send", { profile: "notaprofile", key: "77777777-7777-4777-8777-777777777777", u: "https://x.example/", t: "X", to: MAC, at: folder.now });
    folder.now += 1000;
    await phone.cycle({ name: "iPhone" });
    await phone.call("sendPublished", { key: "11111111-1111-4111-8111-111111111111" });
    await phone.call("sendPublished", { key: "nothing" });
    await mac.sync();
    mac.remove(s1, "send:11111111-1111-4111-8111-111111111111");
    const incoming = "send:22222222-2222-4222-8222-222222222222";
    mac.put(s1, incoming, { u: "https://from-mac.example/", t: "From Mac", to: PHONE, from: MAC, at: folder.now });
    mac.put(s1, "send:33333333-3333-4333-8333-333333333333", { u: "https://other.example/", t: "Other", to: "someoneelse", from: MAC, at: folder.now });
    mac.put(s1, "send:44444444-4444-4444-8444-444444444444", { u: "javascript:alert(1)", t: "Bad", to: PHONE, from: MAC, at: folder.now - 5 });
    mac.put(s2, "send:55555555-5555-4555-8555-555555555555", { u: "https://work.example/x", to: PHONE, from: "unknowndevice", at: "soon" });
    await mac.sync();
    folder.now += 1000;
    await phone.cycle({ name: "iPhone" });
    await phone.launch();
    await phone.cycle({ name: "iPhone" });
    await phone.call("acknowledge", { items: [{ profile: P1, key: incoming }, { profile: P1, key: incoming }, { profile: P2, key: "send:55555555-5555-4555-8555-555555555555" }] });
    await phone.launch();
    folder.now += 1000;
    await phone.cycle({ name: "iPhone" });
    await mac.sync();
    folder.now += 1000;
    await phone.cycle({ name: "iPhone" });
    await phone.call("send", { profile: P1, key: "66666666-6666-4666-8666-666666666666", u: "https://later.example/", t: "Later", to: "offline", at: folder.now });
    await phone.call("send", { profile: P1, key: "66666666-6666-4666-8666-666666666666", u: "https://later.example/", t: "Later", to: "offline", at: folder.now });
    await phone.cycle({ name: "iPhone" });
    folder.now += 8 * DAY;
    await phone.cycle({ name: "iPhone" });
    folder.now += 2 * DAY;
    await phone.cycle({ name: "iPhone" });
  },
  async bookmarks() {
    const { folder, mac, phone } = await joined();
    await phone.cycle({ name: "iPhone" });
    await phone.call("addBookmark", { profile: P1, key: "55555555-5555-4555-8555-555555555555", u: "https://saved.example/", t: "Saved", at: folder.now });
    await phone.call("addBookmark", { profile: P3, key: "66666666-6666-4666-8666-666666666666", u: "https://saved2.example/", t: "Saved two", at: folder.now });
    await phone.call("addBookmark", { profile: P1, key: "77777777-7777-4777-8777-777777777777", u: "https://saved.example/", t: "Saved", at: folder.now });
    await phone.call("addBookmark", { profile: P1, key: "88888888-8888-4888-8888-888888888888", u: "ardia://game", t: "Game", at: folder.now });
    await phone.call("addBookmark", { profile: "nope", key: "99999999-9999-4999-8999-999999999999", u: "https://x.example/", t: "X", at: folder.now });
    await phone.cycle({ name: "iPhone" });
    await mac.sync();
    await phone.call("removeBookmark", { profile: P1, key: "f1" });
    await phone.call("removeBookmark", { profile: P1, key: "missing" });
    folder.now += 1000;
    await phone.cycle({ name: "iPhone" });
    await mac.sync();
    folder.now += 1000;
    await phone.cycle({ name: "iPhone" });
  },
  async logins() {
    const { folder, mac, phone } = await joined();
    mac.put(s1, "pws:https://shop.example\nzed", { o: "https://shop.example", u: "zed", s: "c2VhbGVkLXplZA==" });
    await mac.sync();
    folder.now += 1000;
    await phone.cycle({ name: "iPhone" });
    const save = (origin, username, sealed, profile = P1, owner = P1, at = folder.now) => phone.call("saveLogin", { profile, owner, origin, username, sealed, at });
    await save("https://shop.example", "ada", "c3RhbGU=");
    await save("https://shop.example", "ada", "c2VhbGVkLWFkYQ==");
    await save("https://bank.example", "luke", "dXBkYXRlZC1sdWtl");
    for (const [o, u, s] of [["http://plain.example", "ada", "c3RhbGU="], ["https://path.example/login", "ada", "c3RhbGU="], ["https://shop.example", "x".repeat(513), "c3RhbGU="], ["https://shop.example", "ada", "not a seal"], ["https://shop.example", "ada", ""], ["https://1.2.3.4", "ip", "c3RhbGU="], ["https://300.1.1.1", "ip", "c3RhbGU="], ["https://host.example:443", "p", "c3RhbGU="], ["https://host.example:8443", "p", "c3RhbGU="]]) await save(o, u, s);
    await save("https://shop.example", "ada", "c2VhbGVkLWFkYQ==", P3, P3);
    await save("https://shop.example", "ada", "c2VhbGVkLWFkYQ==", "gone", "gone");
    folder.now += 1000;
    await phone.cycle({ name: "iPhone" });
    await mac.sync();
    await save("https://shop.example", "zed", "c3RhbGUtemVk");
    folder.now += 60_000;
    mac.put(s1, "pws:https://shop.example\nzed", { o: "https://shop.example", u: "zed", s: "bmV3ZXItemVk" });
    await mac.sync();
    folder.now += 1000;
    await phone.cycle({ name: "iPhone" });
    await save("https://school.example", "ada", "c2Nob29sLWFkYQ==", P3, P1);
    folder.now += 1000;
    mac.put("app", `share:${P3}`, { o: P2 });
    await mac.sync();
    folder.now += 1000;
    await phone.cycle({ name: "iPhone" });
    await save("https://expired.example", "ada", "ZXhwaXJlZC1hZGE=");
    folder.now += 11 * 60_000;
    await phone.cycle({ name: "iPhone" });
  },
  async crashBefore() {
    await crash("before");
  },
  async crashAfter() {
    await crash("after");
  },
  async damagedAndNewer() {
    const { folder, mac, phone } = await joined();
    await phone.cycle({ name: "iPhone" });
    const op = (k, v) => ({ k, h: new Clock(MAC, null, () => folder.now).tick(), v });
    const late = JSON.stringify({ v: 1, kind: "log", device: MAC, seq: 999, at: folder.now, ops: [op("bm:late", { k: "u", p: "other", t: "Late", u: "https://late.example/", a: 1, pos: "y" })] });
    const id = folder.add(s1, late, true);
    folder.add(s1, JSON.stringify({ v: 2, kind: "log", device: MAC, seq: 1000, at: folder.now, ops: [op("bm:v2", { k: "u", p: "other", t: "V2", u: "https://v2.example/", a: 1, pos: "z" })], more: "fields" }));
    folder.add(s1, JSON.stringify({ v: 1, kind: "delta", device: MAC, at: folder.now }));
    folder.add(s1, JSON.stringify({ v: 1, kind: "log", device: MAC, seq: 1001, at: folder.now, extra: { a: 1 }, ops: [{ ...op("zz:new", { a: [1, { b: "c" }] }), extra: true }] }));
    folder.add(s1, "{\"v\":1,\"kind\":\"log\"");
    folder.add(s1, "not json");
    await phone.cycle({ name: "iPhone" });
    folder.scope(s1).get(id).partial = false;
    await phone.cycle({ name: "iPhone" });
    folder.now += 2 * DAY;
    await phone.cycle({ name: "iPhone" });
    await mac.sync();
  },
  async chainMissing() {
    const { folder, phone } = await joined();
    await phone.cycle({ name: "iPhone" });
    folder.chain = false;
    await phone.cycle({ name: "iPhone", tabs: tabs([["https://x.example/", "X", START]]) });
  },
  async changeFolder() {
    const { folder, phone } = await joined();
    await phone.cycle({ name: "iPhone" });
    await phone.call("send", { profile: P1, key: "pending-folder-send", u: "https://pending.example/", t: "Pending", to: MAC, at: folder.now });
    phone.failWrite = "before";
    await phone.cycle({ name: "iPhone" });
    phone.failWrite = null;
    await phone.call("changeFolder", { folder: "new-folder" });
    for (const [k] of folder.scopes) if (k !== "app") folder.scopes.delete(k);
    folder.now += 1000;
    await phone.launch({ folder: "new-folder" });
    await phone.cycle({ name: "iPhone" });
    await phone.launch({ folder: "other-folder" });
  },
  async retire() {
    const { folder, mac, phone } = await joined();
    await phone.cycle({ name: "iPhone", tabs: tabs([["https://phone.example/", "Phone", START]]) });
    await phone.call("saveLogin", { profile: P1, owner: P1, origin: "https://bank.example", username: "new", sealed: "bmV3", at: folder.now });
    await mac.sync();
    folder.now += 1000;
    await phone.cycle({ name: "iPhone", retiring: true });
    await phone.cycle({ name: "iPhone", retiring: true });
    await mac.sync();
  },
  async startOver() {
    const { folder, mac, phone } = await joined("oldphoneaaaaaaaaaaaaaaaaaa");
    await phone.cycle({ name: "iPhone", tabs: tabs([["https://phone.example/", "Phone", START]]) });
    await mac.sync();
    folder.now += 1000;
    const fresh = new Recorder(trace, folder, PHONE, "fresh");
    await fresh.launch({ ghosts: ["oldphoneaaaaaaaaaaaaaaaaaa", PHONE] });
    await fresh.cycle({ name: "iPhone", tabs: tabs([["https://new.example/", "New", START]]) });
    await fresh.cycle({ name: "iPhone", tabs: null });
    folder.now += 31 * DAY;
    await fresh.cycle({ name: "iPhone" });
  },
  async conflicts() {
    const { folder, mac, phone } = await joined();
    const mini = new Mac(folder, MINI);
    mini.put("app", `dev:${MINI}`, { n: "Mac mini", k: "mac", f: ["send"], o: [P3, P1] });
    mini.put(s1, "bm:b1", { k: "u", p: "f1", t: "Docs (mini)", u: "https://docs.example/", a: 2, pos: "2" });
    await mini.sync(["app", s1]);
    mac.put(s1, "bm:b1", { k: "u", p: "f1", t: "Docs (pro)", u: "https://docs.example/", a: 2, pos: "2" });
    await mac.sync();
    folder.now += 1000;
    await phone.cycle({ name: "iPhone", visits: [{ u: "https://both.example/", t: "Phone", vt: [START] }] });
    folder.now += 10 * DAY;
    mini.put(s1, "h:https://both.example/", { t: "Future", n: 1, vt: [folder.now + DAY] });
    await mini.sync([s1]);
    folder.now -= 10 * DAY;
    await phone.cycle({ name: "iPhone", visits: [{ u: "https://both.example/", t: "Phone", vt: [START, folder.now] }] });
    folder.now += 1000;
    mac.remove("app", `dev:${MAC}`);
    await mac.sync(["app"]);
    await phone.cycle({ name: "iPhone" });
    const twin = new Recorder(trace, folder, PHONE, "twin");
    await twin.launch();
    await twin.cycle({ name: "Twin", tabs: tabs([["https://twin.example/", "Twin", START]]) });
    await phone.launch();
    folder.now += 1000;
    await phone.cycle({ name: "iPhone", tabs: tabs([["https://phone.example/", "Phone", START]]) });
  },
  async snapshotJoin() {
    const folder = new Folder();
    const mac = new Mac(folder);
    seedMac(mac);
    await mac.sync();
    for (let i = 0; i < 5; i++) {
      folder.now += 1000;
      mac.put(s1, `bm:extra${i}`, { k: "u", p: "other", t: `Extra ${i}`, u: `https://extra${i}.example/`, a: i, pos: `${i + 6}` });
      if (i === 2) mac.remove(s1, "bm:orphan");
      await mac.sync([s1]);
    }
    folder.now += 2 * 3_600_000;
    await compact(mac.scopes[s1], folder.transport(), s1, MAC, folder.now, {}, true);
    folder.now += 1000;
    mac.put(s1, "bm:afterSnapshot", { k: "u", p: "other", t: "After", u: "https://after.example/", a: 9, pos: "z" });
    await mac.sync([s1]);
    const phone = new Recorder(trace, folder);
    await phone.launch();
    await phone.cycle({ name: "iPhone" });
    folder.now += 46 * DAY;
    mac.remove(s1, "bm:extra1");
    await mac.sync([s1]);
    await compact(mac.scopes[s1], folder.transport(), s1, MAC, folder.now, {}, true);
    await phone.cycle({ name: "iPhone" });
  },
  async loadRefusals() {
    const { phone } = await joined();
    await phone.cycle({ name: "iPhone" });
    const state = JSON.parse(phone.stateJSON);
    await phone.loadWith({ device: PHONE, state: null, journal: {} });
    await phone.loadWith({ device: PHONE, state: { ...state, device: "someoneelse" }, journal: {} });
    await phone.loadWith({ device: PHONE, state: { ...state, v: 2 }, journal: {} });
    await phone.loadWith({ device: PHONE, state: { ...state, future: { keep: ["me"] } }, journal: {} });
    await phone.cycle({ name: "iPhone" });
    await phone.loadWith({ device: "brandnewaaaaaaaaaaaaaaaaaa", state: null, journal: {}, fresh: true });
  },
};

async function crash(when) {
  const { folder, phone } = await joined();
  await phone.cycle({ name: "iPhone" });
  phone.failWrite = when;
  folder.now += 1000;
  await phone.cycle({ name: "iPhone", tabs: tabs([["https://crash.example/", "Crash", folder.now]]) });
  phone.failWrite = null;
  await phone.launch();
  folder.now += 1000;
  await phone.cycle({ name: "iPhone", tabs: tabs([["https://crash.example/", "Crash", folder.now - 1000]]) });
  folder.now += 1000;
  await phone.cycle({ name: "iPhone", tabs: tabs([["https://next.example/", "Next", folder.now]]) });
}

export async function record(name) {
  trace = new Trace();
  await scenarios[name]();
  return { name, steps: trace.steps };
}
