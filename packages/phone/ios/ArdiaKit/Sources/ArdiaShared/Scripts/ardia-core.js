"use strict";
(function () {
const __factories = new Map();
const __cache = new Map();
const __define = (path, factory) => __factories.set(path, factory);
const __export = (target, name, get) => Object.defineProperty(target, name, { get, enumerable: true, configurable: true });
const __exportAll = (target, source) => { for (const name of Object.keys(source)) if (name !== "default" && !(name in target)) __export(target, name, () => source[name]); };
const __require = (path) => {
  if (__cache.has(path)) return __cache.get(path);
  const exports = {};
  __cache.set(path, exports);
  __factories.get(path)(exports, __require);
  return exports;
};
__define("packages/core/src/mobile.ts", function (exports, __require) {
  __export(exports, "mobileLoadBangDocument", () => mobileLoadBangDocument);
  __export(exports, "mobileBangDocument", () => mobileBangDocument);
  __export(exports, "mobileSetSources", () => mobileSetSources);
  __export(exports, "mobileSetSearch", () => mobileSetSearch);
  __export(exports, "mobileEngines", () => mobileEngines);
  __export(exports, "mobileWarmBangs", () => mobileWarmBangs);
  __export(exports, "mobileSuggest", () => mobileSuggest);
  __export(exports, "mobileResolve", () => mobileResolve);
  __export(exports, "mobileSuggestRequest", () => mobileSuggestRequest);
  __export(exports, "mobileParseRemote", () => mobileParseRemote);
  __export(exports, "mobileFindScope", () => mobileFindScope);
  __export(exports, "mobileClean", () => mobileClean);
  __export(exports, "mobileDisplay", () => mobileDisplay);
  __exportAll(exports, __require("packages/core/src/index.ts"));
const { BANG_LIST, BANG_LIST_UNICODE } = __require("packages/core/src/bangList.ts");
const { bangDocument, bangTable, findBang, joinBangTables, readBangDocument, slimBangs } = __require("packages/core/src/bangs.ts");
const { cleanUrl } = __require("packages/core/src/cleanUrl.ts");
const { allEngines, engineById, parseSuggestions, suggestRequestUrl, validSearchTemplate } = __require("packages/core/src/engines.ts");
const { breadcrumb, fixupUrl, searchUrlFor, urlForDisplay } = __require("packages/core/src/omnibox.ts");
const { customSiteSearchesFrom, findScope, withoutEngineShortcuts } = __require("packages/core/src/siteSearch.ts");
const { buildSuggestions, prepareSuggestions } = __require("packages/core/src/suggest.ts");



class HostURL {
           protocol        ;
           hostname        ;
           href        ;
  constructor(url        ) {
    const match = /^([a-z][a-z0-9+.-]*:)(?:\/\/(?:[^@/?#]*@)?(\[[^\]]*\]|[^:/?#]*))?/i.exec(String(url));
    if (!match) throw new TypeError("Invalid URL");
    this.protocol = match[1] .toLowerCase();
    this.hostname = (match[2] ?? "").toLowerCase();
    this.href = String(url);
  }
}

const scope = globalThis                     ;
if (typeof scope.URL === "undefined") scope.URL = HostURL;

                     
                           
                            
                                              
                                          
  
                             
                             
                               
                           
                                    
                 
                          
                             
               
  
                                                                                                        

let source                   = { tabs: [], history: [], bookmarks: [] };
let engines                 = allEngines();
let customSites                     = [];
let engine               = engines[0] ;
let bangs                   = null;

const bangTableOnce = () => (bangs ??= joinBangTables([bangTable(BANG_LIST), bangTable(BANG_LIST_UNICODE)]));

function mobileLoadBangDocument(doc        )                {
  const read = readBangDocument(doc);
  if (!read) return null;
  bangs = read.table;
  return read.etag ?? "";
}

function mobileBangDocument(json        , etag               )                {
  const slim = slimBangs(json);
  if (!slim) return null;
  const doc = bangDocument(etag, slim);
  return mobileLoadBangDocument(doc) === null ? null : doc;
}

function mobileSetSources(next                  )          {
  source = { tabs: next.tabs ?? [], history: next.history ?? [], bookmarks: next.bookmarks ?? [] };
  return prepareSuggestions(source, Infinity);
}

function mobileSetSearch(search              )                                                               {
  const list = allEngines(search.customEngines ?? []);
  if (validSearchTemplate(search.customUrl)) list.push({ id: "custom", name: "Custom", keyword: "custom", url: search.customUrl, custom: true });
  engines = list;
  customSites = withoutEngineShortcuts(
    customSiteSearchesFrom(search.customSites ?? []),
    list.filter((e) => e.custom),
  );
  engine = engineById(engines, search.engineId ?? undefined);
  return { id: engine.id, name: engine.name, url: engine.url, suggests: Boolean(engine.suggestUrl) };
}

function mobileEngines()                                                               {
  return engines.map((e) => ({ id: e.id, name: e.name, url: e.url, custom: Boolean(e.custom) }));
}

function mobileWarmBangs()         {
  return bangTableOnce().size;
}

function mobileSuggest(text        , options                       = {})                   {
  const result = buildSuggestions(text, source, {
    engine,
    limit: options.limit ?? 8,
    preference: options.preference ?? "website",
    remote: options.remote ?? [],
    currentUrl: options.currentUrl ?? undefined,
    currentTabId: options.currentTabId ?? undefined,
    preventInline: options.preventInline ?? false,
    scope: options.scope ?? null,
    now: options.now,
    bangs: text.includes("!") ? bangTableOnce() : null,
  });
  return { items: result.items.filter((s) => s.kind === "page" || s.kind === "search" || s.kind === "calc"), completion: result.completion };
}

function mobileResolve(text        , scope                     = null)                          {
  const input = text.trim();
  if (!input) return null;
  if (scope) return { kind: "search", url: searchUrlFor(scope.url, input), query: input, engine: scope.name };
  const bang = input.includes("!") ? findBang(input, bangTableOnce()) : null;
  if (bang) return { kind: "bang", url: bang.url, query: bang.query, engine: bang.bang.name };
  if (input.startsWith("?")) {
    const query = input.slice(1).trim();
    return query ? { kind: "search", url: searchUrlFor(engine.url, query), query, engine: engine.name } : null;
  }
  const url = fixupUrl(input);
  if (url) return { kind: "url", url, query: input, engine: engine.name };
  return { kind: "search", url: searchUrlFor(engine.url, input), query: input, engine: engine.name };
}

function mobileSuggestRequest(text        , scope                     = null)                {
  const query = text.trim().replace(/^\?/, "").trim();
  if (!query || /^[a-z][a-z0-9+.-]*:\/\//i.test(query)) return null;
  if (query.includes("!") && findBang(query, bangTableOnce())) return null;
  if (scope && scope.kind !== "engine") return null;
  const from = scope?.kind === "engine" ? engineById(engines, scope.engineId) : engine;
  return suggestRequestUrl(from, query);
}

function mobileParseRemote(body        )           {
  try {
    return parseSuggestions(JSON.parse(body)).slice(0, 8);
  } catch {
    return [];
  }
}

function mobileFindScope(text        )                     {
  return findScope(text, { engines, customSites, hosts: [] });
}

function mobileClean(url        )         {
  return cleanUrl(url);
}

function mobileDisplay(url        , title = "")                                                     {
  return { display: urlForDisplay(url), ...breadcrumb(url, title) };
}

});
__define("packages/core/src/index.ts", function (exports, __require) {
  __exportAll(exports, __require("packages/core/src/anonymousIdentity.ts"));
  __exportAll(exports, __require("packages/core/src/appUrls.ts"));
  __exportAll(exports, __require("packages/core/src/bangs.ts"));
  __exportAll(exports, __require("packages/core/src/calculator.ts"));
  __exportAll(exports, __require("packages/core/src/cleanUrl.ts"));
  __exportAll(exports, __require("packages/core/src/engines.ts"));
  __exportAll(exports, __require("packages/core/src/errors.ts"));
  __exportAll(exports, __require("packages/core/src/extensionRows.ts"));
  __exportAll(exports, __require("packages/core/src/fuzzy.ts"));
  __exportAll(exports, __require("packages/core/src/idn.ts"));
  __exportAll(exports, __require("packages/core/src/ingestKeys.ts"));
  __exportAll(exports, __require("packages/core/src/omnibox.ts"));
  __exportAll(exports, __require("packages/core/src/openTabs.ts"));
  __exportAll(exports, __require("packages/core/src/providerConfig.ts"));
  __exportAll(exports, __require("packages/core/src/providerNetwork.ts"));
  __exportAll(exports, __require("packages/core/src/providerRows.ts"));
  __exportAll(exports, __require("packages/core/src/quickCreate.ts"));
  __exportAll(exports, __require("packages/core/src/secret.ts"));
  __exportAll(exports, __require("packages/core/src/siteSearch.ts"));
  __exportAll(exports, __require("packages/core/src/suggest.ts"));
  __exportAll(exports, __require("packages/core/src/suggestFetcher.ts"));
  __exportAll(exports, __require("packages/core/src/tabGroups.ts"));
  __exportAll(exports, __require("packages/core/src/textFragment.ts"));
  __exportAll(exports, __require("packages/core/src/theme.ts"));
  __exportAll(exports, __require("packages/core/src/webStore.ts"));


























});
__define("packages/core/src/anonymousIdentity.ts", function (exports, __require) {
  __export(exports, "IDENTITY_ADJECTIVES", () => IDENTITY_ADJECTIVES);
  __export(exports, "IDENTITY_ANIMALS", () => IDENTITY_ANIMALS);
  __export(exports, "hslHex", () => hslHex);
  __export(exports, "anonymousIdentity", () => anonymousIdentity);
const IDENTITY_ADJECTIVES = [
  "Agile", "Amber", "Amiable", "Astute", "Arctic", "Artful", "Autumn", "Azure",
  "Balmy", "Beaming", "Blissful", "Bold", "Bouncy", "Brave", "Breezy", "Bright",
  "Brisk", "Bubbly", "Buoyant", "Calm", "Candid", "Carefree", "Charming", "Cheerful",
  "Chipper", "Classy", "Clever", "Coastal", "Cordial", "Cosmic", "Cozy", "Crimson",
  "Curious", "Dapper", "Daring", "Dazzling", "Dreamy", "Eager", "Earnest", "Elated",
  "Electric", "Elegant", "Epic", "Fabled", "Fair", "Fearless", "Festive", "Fluent",
  "Fond", "Friendly", "Frosty", "Gallant", "Gentle", "Gilded", "Glad", "Gleaming",
  "Glowing", "Golden", "Graceful", "Grand", "Happy", "Hardy", "Harmonic", "Hearty",
  "Helpful", "Honest", "Hopeful", "Humble", "Jaunty", "Jolly", "Jovial", "Joyful",
  "Keen", "Kind", "Lively", "Loyal", "Lucky", "Lunar", "Magic", "Mellow",
  "Merry", "Mighty", "Misty", "Modest", "Mossy", "Nimble", "Noble", "Northern",
  "Ocean", "Peppy", "Placid", "Playful", "Plucky", "Polite", "Proud", "Quick",
  "Quiet", "Radiant", "Rapid", "Ready", "Regal", "Rosy", "Royal", "Rustic",
  "Serene", "Silver", "Sincere", "Snowy", "Solar", "Sparkly", "Spirited", "Steady",
  "Stellar", "Sterling", "Sunny", "Swift", "Tidy", "Tranquil", "Trusty", "Upbeat",
  "Valiant", "Velvet", "Vivid", "Warm", "Wise", "Witty", "Zany", "Zesty",
]         ;

const IDENTITY_ANIMALS = [
  "Albatross", "Alpaca", "Antelope", "Armadillo", "Badger", "Beaver", "Bison", "Bluebird",
  "Bobcat", "Buffalo", "Bunny", "Butterfly", "Camel", "Canary", "Capybara", "Caribou",
  "Cheetah", "Chickadee", "Chinchilla", "Chipmunk", "Cockatoo", "Condor", "Cardinal", "Cougar",
  "Coyote", "Crane", "Cricket", "Dingo", "Dolphin", "Dove", "Dragonfly", "Duckling",
  "Eagle", "Egret", "Elephant", "Elk", "Falcon", "Fawn", "Ferret", "Finch",
  "Firefly", "Flamingo", "Fox", "Gazelle", "Gecko", "Gibbon", "Giraffe", "Goldfinch",
  "Gopher", "Gorilla", "Grouse", "Hare", "Hawk", "Hedgehog", "Heron", "Hummingbird",
  "Ibex", "Ibis", "Iguana", "Impala", "Jackrabbit", "Jaguar", "Jay", "Kangaroo",
  "Kestrel", "Kingfisher", "Kitten", "Kiwi", "Koala", "Ladybug", "Lark", "Lemur",
  "Leopard", "Lion", "Llama", "Lobster", "Lynx", "Macaw", "Magpie", "Manatee",
  "Marmot", "Marten", "Meerkat", "Mink", "Mongoose", "Moose", "Narwhal", "Newt",
  "Nightingale", "Ocelot", "Octopus", "Oriole", "Osprey", "Ostrich", "Otter", "Owl",
  "Panda", "Panther", "Parrot", "Pelican", "Penguin", "Pheasant", "Platypus", "Puffin",
  "Puma", "Quail", "Quokka", "Rabbit", "Raccoon", "Raven", "Reindeer", "Robin",
  "Salmon", "Seahorse", "Seal", "Sparrow", "Squirrel", "Starling", "Stork", "Swallow",
  "Swan", "Tiger", "Toucan", "Turtle", "Walrus", "Whale", "Wombat", "Wren",
]         ;

                                                                                  
                                                                          

function fnv1a32(text        )         {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    hash ^= text.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return hash >>> 0;
}

function sequence(seed        ) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x9e3779b9) >>> 0;
    let z = state;
    z = Math.imul(z ^ (z >>> 16), 0x85ebca6b);
    z = Math.imul(z ^ (z >>> 13), 0xc2b2ae35);
    return (z ^ (z >>> 16)) >>> 0;
  };
}

const hex = (value        ) => Math.round(value * 255).toString(16).padStart(2, "0");

function hslHex(hue        , saturation        , lightness        )         {
  const s = saturation / 100;
  const l = lightness / 100;
  const k = (n        ) => (n + hue / 30) % 12;
  const a = s * Math.min(l, 1 - l);
  const channel = (n        ) => l - a * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1));
  return `#${hex(channel(0))}${hex(channel(8))}${hex(channel(4))}`;
}

const brightHue = (hue        ) => hue >= 45 && hue <= 200;

const gradientStop = (hue        , saturation        , lightness        ) => {
  const h = (hue + 360) % 360;
  return hslHex(h, saturation, brightHue(h) ? lightness - 10 : lightness);
};

function anonymousIdentity(id        )                    {
  const next = sequence(fnv1a32(id.trim().toLowerCase()));
  const adjective = IDENTITY_ADJECTIVES[next() % IDENTITY_ADJECTIVES.length] ;
  const animal = IDENTITY_ANIMALS[next() % IDENTITY_ANIMALS.length] ;
  const hue = next() % 360;
  const spread = 28 + (next() % 30);
  const direction = next() % 2 ? 1 : -1;
  const saturation = 68 + (next() % 18);
  const lightness = 54 + (next() % 10);
  const colors                           = [
    gradientStop(hue, saturation, lightness),
    gradientStop(hue + direction * spread, saturation, lightness + 4),
    gradientStop(hue + direction * spread * 2, saturation - 6, lightness - 4),
  ];
  return { name: `${adjective} ${animal}`, avatar: { colors, angle: next() % 360 } };
}

});
__define("packages/core/src/appUrls.ts", function (exports, __require) {
  __export(exports, "toAppUrl", () => toAppUrl);
  __export(exports, "toEngineUrl", () => toEngineUrl);
  __export(exports, "appUrlOrigin", () => appUrlOrigin);
  __export(exports, "appUrlRoute", () => appUrlRoute);
const APP_SCHEME = "ardia";

const APP_PREFIX = /^(view-source:)?ardia:(?:\/\/)?/i;
const ENGINE_PREFIX = /^(view-source:)?chrome:(?:\/\/)?/i;
const ABOUT_PAGE = /^about:(blank|srcdoc)([?#]|$)/i;
const ABOUT_ALIAS = /^about:([a-z][a-z0-9-]*)/i;

const APP_PAGE_HOSTS = ["history", "bookmarks", "downloads", "plugin"]         ;
                                                          

function split(url        , prefix        )                                                            {
  const m = prefix.exec(url);
  if (!m) return null;
  const after = url.slice(m[0].length);
  const host = /^[^/?#]*/.exec(after) [0];
  return { viewSource: m[1] ? "view-source:" : "", host: host.toLowerCase(), rest: after.slice(host.length) };
}

function toAppUrl(url        )         {
  const parts = split(url, APP_PREFIX) ?? split(url, ENGINE_PREFIX);
  if (parts) return parts.host ? `${parts.viewSource}${APP_SCHEME}://${parts.host}${parts.rest}` : url;
  if (ABOUT_PAGE.test(url)) return url;
  const about = ABOUT_ALIAS.exec(url);
  return about ? `${APP_SCHEME}://${about[1] .toLowerCase()}${url.slice(about[0].length)}` : url;
}

function toEngineUrl(url        )         {
  const parts = split(url, APP_PREFIX);
  return parts?.host ? `${parts.viewSource}chrome://${parts.host}${parts.rest}` : url;
}

const isAppUrl = (url                           ) => !!url && /^ardia:\/\/[^/?#]/i.test(url);

function appUrlParts(url        )                                                                     {
  if (!isAppUrl(url)) return null;
  const parts = split(url, APP_PREFIX) ;
  const m = /^([^?#]*)(\?[^#]*)?(#.*)?$/.exec(parts.rest) ;
  return { host: parts.host, path: m[1] ?? "", query: m[2] ?? "", hash: m[3] ?? "" };
}

function appUrlOrigin(url        )                {
  const parts = appUrlParts(toAppUrl(url));
  return parts ? `${APP_SCHEME}://${parts.host}` : null;
}

                  
                                       
                                                
                      
                                    

function appUrlRoute(url        )                     {
  const parts = appUrlParts(url);
  if (!parts) return null;
  if ((APP_PAGE_HOSTS                     ).includes(parts.host)) return { kind: "page", page: parts.host                };
  if (parts.host === "newtab") return { kind: "newTab" };
  if (parts.host === "settings") {
    const section = parts.path.split("/").filter(Boolean)[0];
    return { kind: "settings", section: section ?? null };
  }
  return { kind: "engine", url: toEngineUrl(url) };
}

});
__define("packages/core/src/bangs.ts", function (exports, __require) {
  __export(exports, "BANG_PLACEHOLDER", () => BANG_PLACEHOLDER);
  __export(exports, "MAX_BANG_LIST_CHARS", () => MAX_BANG_LIST_CHARS);
  __export(exports, "parseLooseJson", () => parseLooseJson);
  __export(exports, "isValidBangTemplate", () => isValidBangTemplate);
  __export(exports, "staysOnSite", () => staysOnSite);
  __export(exports, "slimBangs", () => slimBangs);
  __export(exports, "bangTable", () => bangTable);
  __export(exports, "checkedBangTable", () => checkedBangTable);
  __export(exports, "bangDocument", () => bangDocument);
  __export(exports, "readBangDocument", () => readBangDocument);
  __export(exports, "joinBangTables", () => joinBangTables);
  __export(exports, "findBang", () => findBang);
  __export(exports, "escapeSearchTerms", () => escapeSearchTerms);
  __export(exports, "fillBangTemplate", () => fillBangTemplate);
                                                                                     

                                                                                 

                                                                   

const BANG_PLACEHOLDER = "{searchTerms}";
const STORED_PLACEHOLDER = "{s}";
const MIN_BANGS = 1000;
const MAX_BANG_LIST_CHARS = 4_000_000;
const REQUIRED_TRIGGERS = ["gh", "w", "yt"];
const BANG_DOCUMENT = "ardia-bangs 1";

function endOfString(text        , from        )         {
  let at = from;
  for (;;) {
    const quote = text.indexOf('"', at);
    if (quote < 0) return text.length;
    let slashes = 0;
    while (text.charCodeAt(quote - 1 - slashes) === 92) slashes++;
    if (slashes % 2 === 0) return quote + 1;
    at = quote + 1;
  }
}

function skipBlank(text        , from        )         {
  let at = from;
  for (;;) {
    while (at < text.length && /\s/.test(text[at] )) at++;
    if (text.startsWith("//", at)) {
      const end = text.indexOf("\n", at);
      at = end < 0 ? text.length : end;
    } else if (text.startsWith("/*", at)) {
      const end = text.indexOf("*/", at + 2);
      at = end < 0 ? text.length : end + 2;
    } else return at;
  }
}

function parseLooseJson(text        )          {
  const parts           = [];
  const special = /["/,]/g;
  let from = 0;
  for (let m = special.exec(text); m; m = special.exec(text)) {
    const at = m.index;
    const c = m[0];
    if (c === '"') {
      special.lastIndex = endOfString(text, at + 1);
    } else if (c === "/") {
      const next = text[at + 1];
      if (next !== "/" && next !== "*") continue;
      parts.push(text.slice(from, at));
      const end = next === "/" ? text.indexOf("\n", at) : text.indexOf("*/", at + 2);
      from = end < 0 ? text.length : next === "/" ? end : end + 2;
      special.lastIndex = from;
    } else {
      const close = text[skipBlank(text, at + 1)];
      if (close === "]" || close === "}") {
        parts.push(text.slice(from, at));
        from = at + 1;
      }
    }
  }
  parts.push(text.slice(from));
  return JSON.parse(parts.join(""));
}

const VALID_TEMPLATE = /^https?:\/\/[a-z0-9.-]+(?::\d+)?(?:[/?#]\S*)?$/i;
const ORIGIN = /^([a-z][a-z0-9+.-]*):\/\/([^/?#\\]*)/i;

const isValidBangTemplate = (template        ) => VALID_TEMPLATE.test(template);

function staysOnSite(url        , template        )          {
  const to = ORIGIN.exec(url);
  const from = ORIGIN.exec(template);
  if (!to || !from || !from[2] || /[\s\x00-\x1f\x7f]/.test(url)) return false;
  return to[1] .toLowerCase() === from[1] .toLowerCase() && to[2] .toLowerCase() === from[2].toLowerCase();
}

const expandTemplate = (stored        ) =>
  (/^https?:\/\//i.test(stored) ? stored : `https://${stored}`).split(STORED_PLACEHOLDER).join(BANG_PLACEHOLDER);

function slimBangs(json        )                {
  let list         ;
  try {
    list = parseLooseJson(json);
  } catch {
    return null;
  }
  if (!Array.isArray(list)) return null;
  const seen = new Set        ();
  const lines           = [];
  for (const entry of list             ) {
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) continue;
    const { s, ts, u } = entry                           ;
    if (typeof s !== "string" || !Array.isArray(ts) || typeof u !== "string") continue;
    if (!isValidBangTemplate(u) || u.includes(STORED_PLACEHOLDER)) continue;
    const name = s.replace(/\s+/g, " ").trim();
    if (!name) continue;
    const triggers           = [];
    for (const t of ts) {
      if (typeof t !== "string") continue;
      const trigger = t.trim().toLowerCase();
      if (!trigger || /[\s!]/.test(trigger) || seen.has(trigger)) continue;
      seen.add(trigger);
      triggers.push(trigger);
    }
    if (!triggers.length) continue;
    const stored = u.replace(/^https:\/\//i, "").split(BANG_PLACEHOLDER).join(STORED_PLACEHOLDER);
    lines.push(`${triggers.join(" ")}\t${name}\t${stored}`);
  }
  return lines.length >= MIN_BANGS ? lines.join("\n") : null;
}

function homeOf(template        )         {
  const origin = /^https?:\/\/[^/?#]+/i.exec(template)?.[0];
  return origin ? `${origin}/` : template;
}

function indexTriggers(slim        )                      {
  const lines = new Map                ();
  for (let at = 0; at < slim.length; ) {
    let end = slim.indexOf("\n", at);
    if (end < 0) end = slim.length;
    const tab = slim.indexOf("\t", at);
    if (tab > at && tab < end) {
      for (let from = at; from < tab; ) {
        const space = slim.indexOf(" ", from);
        const stop = space < 0 || space > tab ? tab : space;
        const trigger = slim.slice(from, stop);
        if (trigger && !lines.has(trigger)) lines.set(trigger, at);
        from = stop + 1;
      }
    }
    at = end + 1;
  }
  return lines;
}

function bangTable(slim        )            {
  const lines = indexTriggers(slim);
  const parsed = new Map                     ();
  const get = (trigger        )                   => {
    const key = trigger.toLowerCase();
    const cached = parsed.get(key);
    if (cached !== undefined) return cached ?? undefined;
    const at = lines.get(key);
    let bang              = null;
    if (at !== undefined) {
      const end = slim.indexOf("\n", at);
      const [, name = "", stored = ""] = slim.slice(at, end < 0 ? slim.length : end).split("\t");
      const template = expandTemplate(stored);
      if (name && isValidBangTemplate(template)) bang = { trigger: key, name, template, home: homeOf(template) };
    }
    parsed.set(key, bang);
    return bang ?? undefined;
  };
  return { size: lines.size, get };
}

function checkedBangTable(slim        )                   {
  if (slim.length > MAX_BANG_LIST_CHARS) return null;
  let count = 0;
  for (const line of slim.split("\n")) {
    const [triggers, name, stored, extra] = line.split("\t");
    if (!triggers || !name || !stored || extra !== undefined || !/^[^\s!]+(?: [^\s!]+)*$/.test(triggers)) return null;
    if (!isValidBangTemplate(expandTemplate(stored))) return null;
    count++;
  }
  if (count < MIN_BANGS) return null;
  const table = bangTable(slim);
  return REQUIRED_TRIGGERS.every((t) => table.get(t)) ? table : null;
}

const bangDocument = (etag               , slim        ) => `${BANG_DOCUMENT}\t${etag ?? ""}\n${slim}`;

function readBangDocument(doc                           )                                                   {
  if (!doc || doc.length > MAX_BANG_LIST_CHARS + 1024) return null;
  const firstLine = doc.indexOf("\n");
  if (firstLine < 0) return null;
  const [magic, etag = "", extra] = doc.slice(0, firstLine).split("\t");
  if (magic !== BANG_DOCUMENT || extra !== undefined) return null;
  const table = checkedBangTable(doc.slice(firstLine + 1));
  return table ? { etag: etag || null, table } : null;
}

function joinBangTables(tables                      )            {
  return {
    size: tables.reduce((n, t) => n + t.size, 0),
    get: (trigger) => {
      for (const t of tables) {
        const bang = t.get(trigger);
        if (bang) return bang;
      }
      return undefined;
    },
  };
}

function findBang(text        , table                              )                   {
  if (!table || !text.includes("!") || text.trimStart().startsWith("?")) return null;
  const words = text.trim().split(/\s+/);
  const last = words.length - 1;
  for (const at of last > 0 ? [0, last] : [0]) {
    const word = words[at] ;
    if (word.length < 2 || word[0] !== "!") continue;
    const bang = table.get(word.slice(1));
    if (!bang) continue;
    const query = words.filter((_, i) => i !== at).join(" ");
    const url = query ? fillBangTemplate(bang.template, query) : bang.home;
    if (staysOnSite(url, bang.template)) return { bang, query, url };
  }
  return null;
}

function wellFormed(text        )         {
  return Array.from(text, (c) => (c.length === 1 && c.charCodeAt(0) >= 0xd800 && c.charCodeAt(0) <= 0xdfff ? "�" : c)).join("");
}

const PATH_UNSAFE = /[^\x21-\x7e]+|["#%:<>?[\\\]^`{|}]/g;

function escapeSearchTerms(terms        , inQuery         )         {
  const text = wellFormed(terms);
  return inQuery ? encodeURIComponent(text).replace(/%20/g, "+") : text.replace(PATH_UNSAFE, (m) => encodeURIComponent(m));
}

function fillBangTemplate(template        , terms        )         {
  const at = template.indexOf(BANG_PLACEHOLDER);
  if (at < 0) return template;
  const question = template.indexOf("?");
  const escaped = escapeSearchTerms(terms, question >= 0 && at > question);
  return template.split(BANG_PLACEHOLDER).join(escaped);
}

});
__define("packages/core/src/calculator.ts", function (exports, __require) {
  __export(exports, "evaluate", () => evaluate);
  __export(exports, "calculate", () => calculate);

                                                                                                            

const CONSTANTS                         = { pi: Math.PI, "π": Math.PI, e: Math.E, tau: 2 * Math.PI, "τ": 2 * Math.PI };

const FUNCTIONS                                                = {
  sqrt: Math.sqrt,
  cbrt: Math.cbrt,
  abs: Math.abs,
  sin: Math.sin,
  cos: Math.cos,
  tan: Math.tan,
  asin: Math.asin,
  acos: Math.acos,
  atan: Math.atan,
  sinh: Math.sinh,
  cosh: Math.cosh,
  tanh: Math.tanh,
  ln: Math.log,
  log: (x, base) => (base === undefined ? Math.log10(x) : Math.log(x) / Math.log(base)),
  log2: Math.log2,
  log10: Math.log10,
  exp: Math.exp,
  floor: Math.floor,
  ceil: Math.ceil,
  round: Math.round,
  min: Math.min,
  max: Math.max,
  pow: Math.pow,
};

const OPERATOR_ALIASES                         = { "×": "*", "·": "*", "÷": "/", "−": "-", "–": "-", "**": "^" };

function tokenize(source        )                 {
  const tokens          = [];
  let i = 0;
  while (i < source.length) {
    const rest = source.slice(i);
    const space = /^\s+/.exec(rest);
    if (space) {
      i += space[0].length;
      continue;
    }
    const num = /^(\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?/i.exec(rest);
    if (num) {
      tokens.push({ type: "num", value: Number(num[0]) });
      i += num[0].length;
      continue;
    }
    const op = /^(\*\*|[-+*/^%!(),×·÷−–°])/.exec(rest);
    if (op) {
      tokens.push({ type: "op", value: OPERATOR_ALIASES[op[0]] ?? op[0] });
      i += op[0].length;
      continue;
    }
    const id = /^([a-z][a-z0-9]*|π|τ)/i.exec(rest);
    if (id) {
      tokens.push({ type: "id", value: id[0].toLowerCase() });
      i += id[0].length;
      continue;
    }
    return null;
  }
  return tokens;
}

class Parser {
          i = 0;
                   tokens         ;
  constructor(tokens         ) {
    this.tokens = tokens;
  }

  parse()                {
    const value = this.expr();
    return this.i === this.tokens.length ? value : null;
  }

          peek(offset = 0)                    {
    return this.tokens[this.i + offset];
  }

          isOp(value        , offset = 0)          {
    const t = this.peek(offset);
    return t?.type === "op" && t.value === value;
  }

          isId(value        , offset = 0)          {
    const t = this.peek(offset);
    return t?.type === "id" && t.value === value;
  }

          startsPrimary(offset = 0)          {
    const t = this.peek(offset);
    return !!t && (t.type === "num" || (t.type === "id" && (t.value in CONSTANTS || t.value in FUNCTIONS)) || (t.type === "op" && t.value === "("));
  }

          expr()         {
    let value = this.term();
    while (this.isOp("+") || this.isOp("-")) {
      const op = (this.tokens[this.i++]                     ).value;
      const rhs = this.term();
      value = op === "+" ? value + rhs : value - rhs;
    }
    return value;
  }

          term()         {
    let value = this.unary();
    for (;;) {
      if (this.isOp("*") || this.isOp("/") || this.isId("mod") || this.isId("of") || this.isId("x")) {
        const t = this.tokens[this.i++] ;
        const rhs = this.unary();
        if (t.value === "/") value /= rhs;
        else if (t.value === "mod") value %= rhs;
        else value *= rhs;
      } else if (this.isOp("%") && this.startsPrimary(1)) {
        this.i++;
        value %= this.unary();
      } else if (this.peek()?.type !== "num" && this.startsPrimary()) {
        value *= this.unary();
      } else {
        return value;
      }
    }
  }

          unary()         {
    if (this.isOp("-")) {
      this.i++;
      return -this.unary();
    }
    if (this.isOp("+")) {
      this.i++;
      return this.unary();
    }
    return this.power();
  }

          power()         {
    const base = this.postfix();
    if (this.isOp("^")) {
      this.i++;
      return Math.pow(base, this.unary());
    }
    return base;
  }

          postfix()         {
    let value = this.primary();
    for (;;) {
      if (this.isOp("!")) {
        this.i++;
        value = factorial(value);
      } else if (this.isOp("%") && !this.startsPrimary(1)) {
        this.i++;
        value /= 100;
      } else if (this.isOp("°") || this.isId("deg") || this.isId("degrees")) {
        this.i++;
        value *= Math.PI / 180;
      } else {
        return value;
      }
    }
  }

          primary()         {
    const t = this.tokens[this.i++];
    if (!t) throw new SyntaxError("unexpected end");
    if (t.type === "num") return t.value;
    if (t.type === "op" && t.value === "(") {
      const value = this.expr();
      this.expect(")");
      return value;
    }
    if (t.type === "id" && t.value in CONSTANTS) return CONSTANTS[t.value] ;
    if (t.type === "id" && t.value in FUNCTIONS) {
      this.expect("(");
      const args = [this.expr()];
      while (this.isOp(",")) {
        this.i++;
        args.push(this.expr());
      }
      this.expect(")");
      return FUNCTIONS[t.value] (...args);
    }
    throw new SyntaxError(`unexpected ${t.value}`);
  }

          expect(op        ) {
    if (!this.isOp(op)) throw new SyntaxError(`expected ${op}`);
    this.i++;
  }
}

function factorial(n        )         {
  if (!Number.isInteger(n) || n < 0 || n > 170) return NaN;
  let out = 1;
  for (let k = 2; k <= n; k++) out *= k;
  return out;
}

function evaluate(expression        )                {
  const source = /[a-z]\s*\(/i.test(expression) ? expression : expression.replace(/(\d),(?=\d{3}(?!\d))/g, "$1");
  const tokens = tokenize(source);
  if (!tokens?.length) return null;
  try {
    const value = new Parser(tokens).parse();
    return value !== null && Number.isFinite(value) ? value : null;
  } catch {
    return null;
  }
}

function formatNumber(value        , digits = 12)         {
  if (value === 0) return "0";
  const rounded = Number(value.toPrecision(digits));
  const abs = Math.abs(rounded);
  if (abs >= 1e21 || abs < 1e-9) return rounded.toExponential().replace(/\.?0+e/, "e");
  return String(rounded);
}

                                                           

const UNITS                       = {};
function units(dim        , factor        , label        , ...names          ) {
  for (const name of [label, ...names]) UNITS[name.toLowerCase()] = { dim, factor, label };
}
units("length", 1, "m", "meter", "meters", "metre", "metres");
units("length", 1000, "km", "kilometer", "kilometers", "kilometre", "kilometres");
units("length", 0.01, "cm", "centimeter", "centimeters");
units("length", 0.001, "mm", "millimeter", "millimeters");
units("length", 1609.344, "mi", "mile", "miles");
units("length", 0.9144, "yd", "yard", "yards");
units("length", 0.3048, "ft", "foot", "feet");
units("length", 0.0254, "in", "inch", "inches");
units("length", 1852, "nmi", "nautical mile");
units("mass", 1, "kg", "kilogram", "kilograms", "kilo", "kilos");
units("mass", 0.001, "g", "gram", "grams");
units("mass", 1e-6, "mg", "milligram", "milligrams");
units("mass", 0.45359237, "lb", "lbs", "pound", "pounds");
units("mass", 0.028349523125, "oz", "ounce", "ounces");
units("mass", 6.35029318, "st", "stone", "stones");
units("mass", 1000, "t", "tonne", "tonnes");
units("volume", 1, "l", "liter", "liters", "litre", "litres");
units("volume", 0.001, "ml", "milliliter", "milliliters", "millilitre", "millilitres");
units("volume", 3.785411784, "gal", "gallon", "gallons");
units("volume", 0.946352946, "qt", "quart", "quarts");
units("volume", 0.473176473, "pt", "pint", "pints");
units("volume", 0.2365882365, "cup", "cups");
units("volume", 0.0295735295625, "fl oz", "floz");
units("volume", 0.01478676478125, "tbsp", "tablespoon", "tablespoons");
units("volume", 0.00492892159375, "tsp", "teaspoon", "teaspoons");
units("time", 0.001, "ms", "millisecond", "milliseconds");
units("time", 1, "s", "sec", "secs", "second", "seconds");
units("time", 60, "min", "mins", "minute", "minutes");
units("time", 3600, "h", "hr", "hrs", "hour", "hours");
units("time", 86400, "days", "day", "d");
units("time", 604800, "weeks", "week", "wk");
units("time", 31556952, "years", "year", "yr");
units("data", 0.125, "bits", "bit");
units("data", 1, "bytes", "byte", "B");
units("data", 1e3, "KB", "kilobyte", "kilobytes");
units("data", 1e6, "MB", "megabyte", "megabytes");
units("data", 1e9, "GB", "gigabyte", "gigabytes");
units("data", 1e12, "TB", "terabyte", "terabytes");
units("data", 1024, "KiB");
units("data", 1024 ** 2, "MiB");
units("data", 1024 ** 3, "GiB");
units("data", 1024 ** 4, "TiB");
units("speed", 1, "m/s");
units("speed", 1000 / 3600, "km/h", "kph", "kmh");
units("speed", 1609.344 / 3600, "mph");
units("speed", 1852 / 3600, "knots", "knot", "kn");

const TEMPERATURES                                  = {
  c: "C", "°c": "C", celsius: "C", f: "F", "°f": "F", fahrenheit: "F", k: "K", kelvin: "K",
};
const toCelsius = { C: (v        ) => v, F: (v        ) => ((v - 32) * 5) / 9, K: (v        ) => v - 273.15 };
const fromCelsius = { C: (v        ) => v, F: (v        ) => (v * 9) / 5 + 32, K: (v        ) => v + 273.15 };

const unitPattern = [...Object.keys(UNITS), ...Object.keys(TEMPERATURES)]
  .sort((a, b) => b.length - a.length)
  .map((u) => u.replace(/[/.]/g, "\\$&").replace(/ /g, "\\s*"))
  .join("|");
const CONVERSION = new RegExp(`^(.+?)\\s*(${unitPattern})\\s+(?:to|in|into|as|=|->|→)\\s+(${unitPattern})$`, "i");

function convert(input        )                                         {
  const m = CONVERSION.exec(input);
  if (!m) return null;
  const amount = evaluate(m[1] );
  if (amount === null) return null;
  const from = m[2] .toLowerCase().replace(/\s+/g, " ");
  const to = m[3] .toLowerCase().replace(/\s+/g, " ");
  const tFrom = TEMPERATURES[from];
  const tTo = TEMPERATURES[to];
  if (tFrom && tTo) return { value: fromCelsius[tTo](toCelsius[tFrom](amount)), unit: `°${tTo}`.replace("°K", "K") };
  const a = UNITS[from];
  const b = UNITS[to];
  if (!a || !b || a.dim !== b.dim) return null;
  return { value: (amount * a.factor) / b.factor, unit: b.label };
}

                                                                          

function calculate(raw        )                     {
  const expression = raw.trim().replace(/^=\s*/, "").replace(/\s*=\s*\??$/, "");
  if (!expression || expression.length > 200 || !/[\dπτ]|\b(pi|e|tau)\b/i.test(expression)) return null;
  if (/^\d{4}-\d{1,2}-\d{1,2}$/.test(expression) || /^\d+(\.\d+){2,}$/.test(expression)) return null;

  const converted = convert(expression);
  if (converted) {
    const display = `${formatNumber(converted.value, 9)} ${converted.unit}`;
    return { expression, value: converted.value, display };
  }
  const hasOperator = /[\w).πτ]\s*(\*\*|[-+*/^%×·÷−–]|mod|of|x)\s*[\d(.a-zπτ]/i.test(expression) || /[!%°]\s*$/.test(expression);
  const hasFunction = new RegExp(`\\b(${Object.keys(FUNCTIONS).join("|")})\\s*\\(`, "i").test(expression);
  if (!hasOperator && !hasFunction) return null;
  const value = evaluate(expression);
  if (value === null) return null;
  return { expression, value, display: formatNumber(value) };
}

});
__define("packages/core/src/cleanUrl.ts", function (exports, __require) {
  __export(exports, "cleanUrlReport", () => cleanUrlReport);
  __export(exports, "cleanUrl", () => cleanUrl);
  __export(exports, "cleanLinkTitle", () => cleanLinkTitle);
  __export(exports, "markdownLink", () => markdownLink);
  __export(exports, "linkLines", () => linkLines);

const GLOBAL_PARAMS = new Set([
  "gclid", "gclsrc", "dclid", "gbraid", "wbraid", "gad_source", "gad_campaignid", "_ga", "_gl", "srsltid",
  "fbclid", "igshid", "msclkid", "twclid", "ttclid", "li_fat_id", "yclid", "ysclid", "rdt_cid", "epik",
  "mc_cid", "mc_eid", "_hsenc", "_hsmi", "__hssc", "__hstc", "__hsfp", "hsctatracking", "mkt_tok", "elqtrackid",
  "elqtrack", "vero_id", "vero_conv", "_kx", "__s",
  "oly_anon_id", "oly_enc_id", "_openstat", "wickedid", "rb_clickid", "s_cid", "irclickid", "cjevent", "sscid",
  "zanpid", "ranmid", "raneaid", "ransiteid", "trk_contact", "trk_msg", "trk_module", "trk_sid",
]);

const GLOBAL_PREFIXES = ["utm_", "pk_", "mtm_", "piwik_", "matomo_", "hsa_", "stm_"];

const SITE_PARAMS                                                               = [
  { hosts: ["youtube.com", "youtu.be", "music.youtube.com"], params: ["si", "pp", "feature"] },
  { hosts: ["open.spotify.com"], params: ["si", "nd", "context"] },
  { hosts: ["instagram.com"], params: ["igsh", "img_index"] },
  { hosts: ["x.com", "twitter.com"], params: ["s", "t", "ref_src", "ref_url"] },
  { hosts: ["threads.net", "threads.com"], params: ["xmt", "slof"] },
  { hosts: ["tiktok.com"], params: ["is_from_webapp", "sender_device", "sender_web_id", "_r", "_t"] },
  { hosts: ["linkedin.com"], params: ["trk", "trackingid", "lipi", "midtoken", "midsig", "trkemail", "eid"] },
  { hosts: ["reddit.com"], params: ["share_id", "ref_source", "ref_campaign"] },
  { hosts: ["medium.com"], params: ["source"] },
  { hosts: ["facebook.com"], params: ["mibextid", "sfnsn", "rdid", "share_url"] },
  {
    hosts: ["amazon.com", "amazon.co.uk", "amazon.de", "amazon.fr", "amazon.it", "amazon.es", "amazon.ca", "amazon.co.jp", "amazon.in", "amazon.com.au"],
    params: ["_encoding", "psc", "ref", "ref_", "tag", "linkcode", "linkid", "camp", "creative", "creativeasin", "content-id", "crid", "sprefix", "qid", "sr", "dib", "dib_tag"],
    prefixes: ["pd_rd_", "pf_rd_"],
  },
];

function siteRules(hostname        ) {
  const host = hostname.toLowerCase().replace(/^www\./, "");
  return SITE_PARAMS.filter((r) => r.hosts.some((h) => host === h || host.endsWith(`.${h}`)));
}

function decodeName(raw        )         {
  try {
    return decodeURIComponent(raw.replace(/\+/g, " ")).toLowerCase();
  } catch {
    return raw.toLowerCase();
  }
}

function isTrackingParam(name        , hostname = "")          {
  const key = name.toLowerCase();
  if (GLOBAL_PARAMS.has(key) || GLOBAL_PREFIXES.some((p) => key.startsWith(p))) return true;
  return siteRules(hostname).some((r) => r.params.includes(key) || r.prefixes?.some((p) => key.startsWith(p)));
}

                                                                               
                                                                                                 
                                                                                     

function cleanUrlReport(url        )                 {
  const unchanged = Object.freeze({ url: url              , removedTracker: false });
  const match = /^([^?#]*)(\?[^#]*)?(#.*)?$/.exec(url);
  if (!match?.[2]) return unchanged;
  let hostname = "";
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return unchanged;
    hostname = parsed.hostname;
  } catch {
    return unchanged;
  }
  const [, base = "", query = "", hash = ""] = match;
  const pairs = query.slice(1).split("&");
  const tracks = (pair        ) => isTrackingParam(decodeName(pair.split("=")[0] ), hostname);
  const kept = pairs.filter((pair) => pair && !tracks(pair));
  if (kept.length === pairs.length) return unchanged;
  const cleaned = `${base}${kept.length ? `?${kept.join("&")}` : ""}${hash}`              ;
  return Object.freeze({ url: cleaned, removedTracker: pairs.some((pair) => pair !== "" && tracks(pair)) });
}

function cleanUrl(url        )             {
  return cleanUrlReport(url).url;
}

const LINE_BREAK_ESCAPES                         = { "\r": "%0D", "\n": "%0A" };

const markdownLabel = (text        ) => text.replace(/[\\[\]*_\x60<>~]/g, "\\$&").replace(/&(?=#?[A-Za-z0-9]+;)/g, "&amp;");

function markdownDestination(url        )         {
  const oneLine = url.replace(/[\r\n]/g, (character) => LINE_BREAK_ESCAPES[character] ).replace(/&(?=#?[A-Za-z0-9]+;)/g, "&amp;");
  return /[\s<>]/.test(oneLine) ? `<${oneLine.replace(/[<>\\]/g, "\\$&")}>` : oneLine.replace(/[()\\]/g, "\\$&");
}

                                                                                      

function cleanLinkTitle(title                           , url        )               {
  const oneLine = (title ?? "").replace(/\s*[\r\n\u2028\u2029]+\s*/g, " ").trim();
  if (!oneLine) return ""                ;
  return (oneLine === url.trim() ? cleanUrl(url) : cleanUrl(oneLine))                          ;
}

function markdownLink(title        , url        )           {
  const clean = cleanUrl(url);
  return `[${markdownLabel(cleanLinkTitle(title, url) || clean)}](${markdownDestination(clean)})`            ;
}

function linkLines(lines                     , markdown         )           {
  return (markdown && lines.length > 1 ? lines.map((line) => `- ${line}`).join("\n") : lines.join("\n"))            ;
}

});
__define("packages/core/src/engines.ts", function (exports, __require) {
  __export(exports, "BUILT_IN_ENGINES", () => BUILT_IN_ENGINES);
  __export(exports, "searchTemplateError", () => searchTemplateError);
  __export(exports, "validSearchTemplate", () => validSearchTemplate);
  __export(exports, "normalizeBrandColor", () => normalizeBrandColor);
  __export(exports, "validateBrandColor", () => validateBrandColor);
  __export(exports, "customEngineFrom", () => customEngineFrom);
  __export(exports, "customEnginesFrom", () => customEnginesFrom);
  __export(exports, "allEngines", () => allEngines);
  __export(exports, "extensionEngineId", () => extensionEngineId);
  __export(exports, "controllingExtensionEngine", () => controllingExtensionEngine);
  __export(exports, "engineById", () => engineById);
  __export(exports, "searchUrl", () => searchUrl);
  __export(exports, "MAX_SUGGEST_QUERY", () => MAX_SUGGEST_QUERY);
  __export(exports, "suggestRequestUrl", () => suggestRequestUrl);
  __export(exports, "templateHost", () => templateHost);
  __export(exports, "engineHost", () => engineHost);
  __export(exports, "suggestReplyJson", () => suggestReplyJson);
  __export(exports, "isSuggestReplyShape", () => isSuggestReplyShape);
  __export(exports, "parseRemoteSuggestions", () => parseRemoteSuggestions);
  __export(exports, "parseSuggestions", () => parseSuggestions);
  __export(exports, "validateEngine", () => validateEngine);
  __export(exports, "makeCustomEngine", () => makeCustomEngine);
const { hostOf, searchUrlFor } = __require("packages/core/src/omnibox.ts");

                            
             
               
                  
              
                      
                   
                                           
                      
  

                                                                                                                 

                                     
                  
                      
                        
               
                  
              
                      
                     
  

const BUILT_IN_ENGINES                          = [
  {
    id: "google",
    name: "Google",
    keyword: "google.com",
    url: "https://www.google.com/search?q=%s",
    suggestUrl: "https://www.google.com/complete/search?client=chrome&q=%s",
  },
  { id: "bing", name: "Bing", keyword: "bing.com", url: "https://www.bing.com/search?q=%s", suggestUrl: "https://api.bing.com/osjson.aspx?query=%s" },
  {
    id: "duckduckgo",
    name: "DuckDuckGo",
    keyword: "duckduckgo.com",
    url: "https://duckduckgo.com/?q=%s",
    suggestUrl: "https://duckduckgo.com/ac/?q=%s&type=list",
  },
  { id: "perplexity", name: "Perplexity", keyword: "perplexity.ai", url: "https://www.perplexity.ai/search?q=%s" },
  { id: "chatgpt", name: "ChatGPT", keyword: "chatgpt.com", url: "https://chatgpt.com/?q=%s" },
  { id: "claude", name: "Claude", keyword: "claude.ai", url: "https://claude.ai/new?q=%s" },
  {
    id: "ecosia",
    name: "Ecosia",
    keyword: "ecosia.org",
    url: "https://www.ecosia.org/search?q=%s",
    suggestUrl: "https://ac.ecosia.org/autocomplete?q=%s&type=list",
  },
  {
    id: "brave",
    name: "Brave Search",
    keyword: "search.brave.com",
    url: "https://search.brave.com/search?q=%s",
    suggestUrl: "https://search.brave.com/api/suggest?q=%s",
  },
  { id: "kagi", name: "Kagi", keyword: "kagi.com", url: "https://kagi.com/search?q=%s" },
  {
    id: "startpage",
    name: "Startpage",
    keyword: "startpage.com",
    url: "https://www.startpage.com/do/search?q=%s",
    suggestUrl: "https://www.startpage.com/osuggestions?q=%s",
  },
  {
    id: "yahoo",
    name: "Yahoo",
    keyword: "yahoo.com",
    url: "https://search.yahoo.com/search?p=%s",
    suggestUrl: "https://search.yahoo.com/sugg/ff?output=fxjson&command=%s",
  },
  {
    id: "baidu",
    name: "Baidu",
    keyword: "baidu.com",
    url: "https://www.baidu.com/s?wd=%s",
    suggestUrl: "https://www.baidu.com/su?action=opensearch&ie=utf-8&wd=%s",
  },
  {
    id: "yandex",
    name: "Yandex",
    keyword: "yandex.com",
    url: "https://yandex.com/search/?text=%s",
    suggestUrl: "https://suggest.yandex.com/suggest-ff.cgi?part=%s",
  },
];

const TEMPLATE_QUERY_PROBES = ["ardiaprobeone", "ardiaprobetwo"]         ;
const QUERY_IN_ADDRESS = "Put %s after the site's address, in its path or query.";
const FORBIDDEN_HOST_CHARACTER = /[\u0000-\u0020#%/:<>?@[\\\]^|\u007f]/;

                                                                                     

function validIpv6(text        )          {
  let address = text.toLowerCase();
  const embedded = /^(.*:)(\d{1,3}(?:\.\d{1,3}){3})$/.exec(address);
  if (embedded) {
    if (embedded[2] .split(".").some((part) => Number(part) > 255 || (part.length > 1 && part.startsWith("0")))) return false;
    address = `${embedded[1]}0:0`;
  }
  const halves = address.split("::");
  if (halves.length > 2) return false;
  const groupsOf = (half        ) => (half === "" ? [] : half.split(":"));
  const groups = halves.flatMap(groupsOf);
  if (!groups.every((group) => /^[0-9a-f]{1,4}$/.test(group))) return false;
  return halves.length === 2 ? groups.length <= 7 : groups.length === 8;
}

function canonicalHost(raw        )                {
  if (raw.startsWith("[")) return raw.endsWith("]") && validIpv6(raw.slice(1, -1)) ? raw.toLowerCase() : null;
  let decoded        ;
  try {
    decoded = decodeURIComponent(raw);
  } catch {
    return null;
  }
  return decoded && !FORBIDDEN_HOST_CHARACTER.test(decoded) ? decoded.toLowerCase() : null;
}

function templateSite(url        )                      {
  const flat = url.replace(/[\t\n\r]/g, "");
  const scheme = /^(https?):/i.exec(flat);
  if (!scheme) return null;
  const rest = flat.slice(scheme[0].length).replace(/^[/\\]+/, "");
  const authorityEnd = rest.search(/[/\\?#]/);
  const authority = authorityEnd < 0 ? rest : rest.slice(0, authorityEnd);
  const at = authority.lastIndexOf("@");
  const address = /^(\[[^\]]*\]|[^:]*)(?::(\d*))?$/.exec(authority.slice(at + 1));
  if (!address) return null;
  const host = canonicalHost(address[1] );
  if (!host) return null;
  const name = scheme[1] .toLowerCase();
  const port = address[2] ? Number(address[2]) : name === "https" ? 443 : 80;
  if (port > 65535) return null;
  return { scheme: name, host, port, userinfo: at < 0 ? "" : authority.slice(0, at) };
}

const sameSite = (a              , b              ) => a.scheme === b.scheme && a.host === b.host && a.port === b.port && a.userinfo === b.userinfo;

function searchTemplateError(url         )                {
  if (typeof url !== "string" || !/^https?:\/\/[^/?#\s]/i.test(url)) return "Enter a URL that starts with http:// or https://.";
  if (!url.includes("%s")) return "The URL must contain %s where the search terms go.";
  const afterScheme = url.slice(url.indexOf("://") + 3);
  const authorityEnd = afterScheme.search(/[/\\?#]/);
  const authority = authorityEnd < 0 ? afterScheme : afterScheme.slice(0, authorityEnd);
  if (authority.includes("%s")) return QUERY_IN_ADDRESS;
  const [one, two] = TEMPLATE_QUERY_PROBES.map((probe) => templateSite(url.split("%s").join(probe)));
  if (!one || !two) return "Enter a URL with a valid site address.";
  return sameSite(one, two) ? null : QUERY_IN_ADDRESS;
}

const validSearchTemplate = (url         )                => searchTemplateError(url) === null;

function normalizeBrandColor(raw         )                     {
  if (typeof raw !== "string") return undefined;
  const trimmed = raw.trim();
  if (!trimmed) return undefined;
  const digits = trimmed.startsWith("#") ? trimmed.slice(1) : trimmed;
  if (!/^[0-9a-f]+$/i.test(digits)) return undefined;
  if (digits.length === 3) {
    return `#${digits[0]}${digits[0]}${digits[1]}${digits[1]}${digits[2]}${digits[2]}`.toUpperCase();
  }
  if (digits.length === 6) return `#${digits.toUpperCase()}`;
  return undefined;
}

function validateBrandColor(raw                    )                {
  if (raw === undefined || !raw.trim()) return null;
  return normalizeBrandColor(raw) ? null : "Enter a hex colour like #D97757.";
}

function customEngineFrom(raw         )                            {
  if (!raw || typeof raw !== "object") return null;
  const { id, name, keyword, url, brandColor } = raw                           ;
  if (typeof id !== "string" || typeof name !== "string" || typeof keyword !== "string" || !validSearchTemplate(url)) return null;
  const normalized = normalizeBrandColor(brandColor);
  return normalized ? { id, name, keyword, url, brandColor: normalized } : { id, name, keyword, url };
}

const customEnginesFrom = (raw         )                       =>
  Array.isArray(raw) ? raw.flatMap((e) => customEngineFrom(e) ?? []) : [];

function allEngines(custom                                = [], extension                                   = [])                 {
  const engines                 = [...BUILT_IN_ENGINES, ...customEnginesFrom(custom).map((e) => ({ ...e, custom: true }))];
  const seen = new Set        ();
  for (const e of extension) {
    if (seen.has(e.extensionId)) continue;
    seen.add(e.extensionId);
    engines.push({
      id: extensionEngineId(e.extensionId),
      name: e.name,
      keyword: e.keyword,
      url: e.url,
      suggestUrl: e.suggestUrl || undefined,
      extension: { id: e.extensionId, name: e.extensionName },
    });
  }
  return engines;
}

const extensionEngineId = (extensionId        ) => `extension:${extensionId}`;

function controllingExtensionEngine(extension                                  )                                    {
  return extension.find((e) => e.isDefault);
}

function engineById(engines                         , id                    )               {
  return engines.find((e) => e.id === id) ?? BUILT_IN_ENGINES[0] ;
}

const searchUrl = (engine                           , query        ) => searchUrlFor(engine.url, query);

const MAX_SUGGEST_QUERY = 200;
const MAX_SUGGEST_URL = 2048;

const suggestRequestUrl = (engine              , query        ) => {
  const trimmed = query.trim();
  if (!engine.suggestUrl || engine.custom || !trimmed || trimmed.length > MAX_SUGGEST_QUERY) return null;
  const url = searchUrlFor(engine.suggestUrl, trimmed);
  return url.length <= MAX_SUGGEST_URL ? url : null;
};

function templateHost(template        )         {
  const probe = template.split("%s").join("q");
  const site = templateSite(probe);
  return site ? site.host.replace(/^www\./, "") : hostOf(probe);
}

const engineHost = (engine                           ) => templateHost(engine.url);

const NOT_QUERIES = new Set(["NAVIGATION", "PERSONALIZED_NAVIGATION", "CALCULATOR"]);
const SITES = new Set(["NAVIGATION", "PERSONALIZED_NAVIGATION"]);

                                                        
                                                                           

const suggestReplyJson = (text        )          => JSON.parse(text.replace(/^\)\]\}'\s*/, ""));

const isSuggestReplyShape = (body         )                                             =>
  Array.isArray(body) && Array.isArray(body[1]);

function parseRemoteSuggestions(body         )                    {
  if (!isSuggestReplyShape(body)) return { queries: [], sites: [] };
  const extras = body[4]                                                  ;
  const types = Array.isArray(extras?.["google:suggesttype"]) ? (extras["google:suggesttype"]             ) : [];
  const titles = Array.isArray(body[2]) ? (body[2]             ) : [];
  const queries           = [];
  const sites               = [];
  (body[1]             ).forEach((s, i) => {
    if (typeof s !== "string" || s.trim() === "") return;
    const type = String(types[i]);
    if (SITES.has(type)) {
      if (/^https?:\/\/[^\s/?#]+/i.test(s.trim())) sites.push({ url: s.trim(), title: typeof titles[i] === "string" ? (titles[i]          ).trim() : "" });
    } else if (!NOT_QUERIES.has(type)) queries.push(s.trim());
  });
  return { queries, sites };
}

const parseSuggestions = (body         )           => parseRemoteSuggestions(body).queries;

                                                                                              

function validateEngine(input             , engines                         , ignoreId         )                {
  const name = input.name.trim();
  const keyword = input.keyword.trim().toLowerCase();
  const url = input.url.trim();
  if (!name) return "Enter a name.";
  if (!keyword) return "Enter a shortcut.";
  if (/\s/.test(keyword)) return "The shortcut can't contain spaces.";
  const templateError = searchTemplateError(url);
  if (templateError) return templateError;
  const colorError = validateBrandColor(input.brandColor);
  if (colorError) return colorError;
  if (engines.some((e) => e.id !== ignoreId && e.keyword.toLowerCase() === keyword)) return `“${keyword}” is already used by another search engine.`;
  return null;
}

function makeCustomEngine(input             , id        )                     {
  const brandColor = normalizeBrandColor(input.brandColor);
  const base                     = { id, name: input.name.trim(), keyword: input.keyword.trim().toLowerCase(), url: input.url.trim() };
  return brandColor ? { ...base, brandColor } : base;
}

});
__define("packages/core/src/omnibox.ts", function (exports, __require) {
  __export(exports, "hostOf", () => hostOf);
  __export(exports, "hasKnownScheme", () => hasKnownScheme);
  __export(exports, "isJavaScriptUrl", () => isJavaScriptUrl);
  __export(exports, "isBookmarkletUrl", () => isBookmarkletUrl);
  __export(exports, "pageSuggestionAction", () => pageSuggestionAction);
  __export(exports, "withoutJavaScriptScheme", () => withoutJavaScriptScheme);
  __export(exports, "fixupUrl", () => fixupUrl);
  __export(exports, "sameAddress", () => sameAddress);
  __export(exports, "asciiHostOf", () => asciiHostOf);
  __export(exports, "spacedAddressGuess", () => spacedAddressGuess);
  __export(exports, "searchUrlFor", () => searchUrlFor);
  __export(exports, "resolveInput", () => resolveInput);
  __export(exports, "classifyPaste", () => classifyPaste);
  __export(exports, "sanitizePaste", () => sanitizePaste);
  __export(exports, "breadcrumb", () => breadcrumb);
  __export(exports, "urlForDisplay", () => urlForDisplay);
const { appUrlOrigin, toAppUrl } = __require("packages/core/src/appUrls.ts");
const { cleanUrl } = __require("packages/core/src/cleanUrl.ts");
const { displayHost, punycodeEncode } = __require("packages/core/src/idn.ts");
const { PSL_TLDS } = __require("packages/core/src/tlds.ts");

                                                                                                           

const URL_PARTS = /^([a-z][a-z0-9+.-]*):\/\/(?:[^@/?#]*@)?(\[[^\]]*\]|[^:/?#]*)(?::(\d+))?([^?#]*)(\?[^#]*)?(#.*)?$/i;

function parseUrl(url        )                   {
  const m = URL_PARTS.exec(url.trim());
  if (!m) return null;
  return { scheme: m[1] .toLowerCase(), host: m[2] .toLowerCase(), port: m[3] ?? "", path: m[4] ?? "", query: m[5] ?? "", hash: m[6] ?? "" };
}

function hostOf(url        )         {
  return (parseUrl(url)?.host ?? "").replace(/^www\./, "");
}

const KNOWN_SCHEMES = new Set([
  "http", "https", "file", "about", "data", "blob", "mailto", "tel", "sms", "facetime", "ftp", "view-source",
  "ardia", "chrome", "chrome-extension", "devtools", "x-apple.systempreferences", "itms-apps", "slack", "zoommtg", "vscode",
  "cursor", "notion", "figma", "spotify", "linear", "obsidian", "raycast",
]);

const NON_SEARCH_EXTRA_SCHEMES = new Set(["javascript", "vbscript", "edge"]);
const SCHEME_HEAD = /^([a-z][a-z0-9+.-]*):/i;

function hasKnownScheme(input        )          {
  const m = SCHEME_HEAD.exec(input);
  if (!m) return false;
  const scheme = m[1] .toLowerCase();
  return input.startsWith("://", scheme.length) || KNOWN_SCHEMES.has(scheme) || NON_SEARCH_EXTRA_SCHEMES.has(scheme);
}

const LOCAL_TLDS = new Set(["meta", "local", "localhost", "test", "internal", "lan"]);
let registries                         ;
const knownTld = (tld        ) => LOCAL_TLDS.has(tld) || (registries ??= new Set(PSL_TLDS.split(/\s+/))).has(tld);

const isIPv4 = (host        ) => /^(\d{1,3}\.){3}\d{1,3}$/.test(host) && host.split(".").every((octet) => Number(octet) <= 255);

function isLocalHost(host        )          {
  return (
    host === "localhost" ||
    !host.includes(".") ||
    host.startsWith("[") ||
    isIPv4(host) ||
    /\.(local|localhost|test|internal|lan|home\.arpa)$/.test(host)
  );
}

const LABEL_CHARS = /^[a-z0-9\u00a1-\uffff-]+$/i;
const isLabel = (part        ) => LABEL_CHARS.test(part) && part[0] !== "-" && !part.endsWith("-");
const isTld = (part        ) => (isLabel(part) && !/^\d/.test(part)) || /^xn--[a-z0-9-]+$/i.test(part);

function isHostName(name        )          {
  if (name.toLowerCase() === "localhost" || /^\[[0-9a-f:.]+\]$/i.test(name) || isIPv4(name)) return true;
  const labels = name.split(".");
  return labels.length === 1 ? isLabel(name) : labels.slice(0, -1).every(isLabel) && isTld(labels.at(-1) );
}

                                                                   

function matchHost(input        )                   {
  const end = input.search(/[/?#]/);
  const authority = end === -1 ? input : input.slice(0, end);
  const colon = authority.lastIndexOf(":");
  const port = colon !== -1 && /^:\d{1,5}$/.test(authority.slice(colon)) ? authority.slice(colon) : "";
  const bare = port ? authority.slice(0, colon) : authority;
  const name = bare.endsWith(".") ? bare.slice(0, -1) : bare;
  return isHostName(name) ? { authority, name, port } : null;
}

const JAVASCRIPT_URL = /^(?:view-source:[\u0000-\u0020]*)*javascript:/i;
const DIRECT_JAVASCRIPT_URL = /^javascript:/i;
const JAVASCRIPT_PREFIX = /^[\u0000-\u0020\u007f]*javascript:/i;

const cleanSchemePrefix = (url        ) => url.replace(/^[\u0000-\u0020]+/, "").replace(/[\t\n\r]/g, "");

const isJavaScriptUrl = (url        ) => JAVASCRIPT_URL.test(cleanSchemePrefix(url));

const isBookmarkletUrl = (url        ) => DIRECT_JAVASCRIPT_URL.test(cleanSchemePrefix(url));

function pageSuggestionAction(url        , tabId                    , openInsteadOfSwitch         )                                              {
  if (isJavaScriptUrl(url) && !isBookmarkletUrl(url)) return "block";
  if (tabId && !openInsteadOfSwitch) return "switch";
  if (isBookmarkletUrl(url)) return "bookmarklet";
  return "open";
}

function withoutJavaScriptScheme(text        )         {
  let out = text;
  while (JAVASCRIPT_PREFIX.test(out)) out = out.replace(JAVASCRIPT_PREFIX, "");
  return out;
}

function fixupUrl(raw        )                {
  const url = fixup(raw);
  return url && !isJavaScriptUrl(url) ? toAppUrl(url) : null;
}

                                                           

const WIKI_HOST = /(^|\.)(wikipedia|wiktionary|wikimedia|wikiquote|wikibooks|wikisource|wikinews|wikiversity|wikivoyage|wikidata|mediawiki)\.org$/;

function spacedAddress(input        )                       {
  if (!input.includes(" ") || /[^\S ]/.test(input)) return null;
  const end = input.search(/[/?#]/);
  if (end <= 0 || input.slice(0, end).includes(" ") || input.startsWith("/ ", end)) return null;
  const host = matchHost(input);
  if (!host) return null;
  const name = host.name.toLowerCase();
  if (KNOWN_SCHEMES.has(name) || name === "javascript") return null;
  const port = Number(host.port.slice(1));
  if (host.port && (port < 1 || port > 65535)) return null;
  const dotted = name.includes(".") && !/^[\d.]+$/.test(name);
  const ip = name.startsWith("[") || isIPv4(name);
  const local = name === "localhost" || ip || (!!host.port && !(dotted && !isLocalHost(name) && (port === 80 || port === 443)));
  if (!dotted && !local) return null;
  const rest = input.slice(host.authority.length);
  const wiki = WIKI_HOST.test(name) && /^\/wiki\/[^\s/?#]/.test(rest);
  const certain = local || wiki || /^[^\s?#]*\?(?:[^\s#]*&)?[^\s#&=]+=/.test(rest);
  return { escaped: input.replace(/ /g, "%20"), certain };
}

const MAX_LABEL_BYTES = 63;
const MAX_UTF16_UNITS_PER_FOLDED_POINT = 8;

function asciiLabel(label        )         {
  if (/^[\x00-\x7f]*$/.test(label)) return label.replace(/[A-Z]+/g, (upper) => upper.toLowerCase());
  if (label.length > MAX_LABEL_BYTES * MAX_UTF16_UNITS_PER_FOLDED_POINT) return label;
  const folded = Array.from(label.normalize("NFKC"), (c) => c.toLowerCase());
  if (folded.length > MAX_LABEL_BYTES) return label;
  const encoded = `xn--${punycodeEncode(folded.join(""))}`;
  return encoded.length > MAX_LABEL_BYTES ? label : encoded;
}

function addressKey(url        )         {
  const m = /^([a-z][a-z0-9+.-]*):\/\/([^/?#]*)(.*)$/i.exec(url.trim());
  if (!m) return url.trim();
  const scheme = m[1] .toLowerCase();
  const web = scheme === "http" || scheme === "https";
  const defaultPort = scheme === "https" ? 443 : scheme === "http" ? 80 : -1;
  const authority = m[2] .replace(/^[^:@[\]]+/, (host) => host.split(".").map(asciiLabel).join(".")).replace(/[A-Z]+/g, (upper) => upper.toLowerCase()).replace(/:(\d+)$/, (port, digits        ) => (!web ? port : Number(digits) === defaultPort ? "" : `:${Number(digits)}`));
  const rest = web && !m[3] .startsWith("/") ? `/${m[3]}` : m[3] ;
  return `${scheme}://${authority}${rest}`;
}

const sameAddress = (a        , b        ) => addressKey(a) === addressKey(b);

const asciiHostOf = (url        ) => hostOf(url).replace(/\.$/, "").split(".").map(asciiLabel).join(".");

function spacedAddressGuess(raw        )                {
  const spaced = spacedAddress(raw.trim());
  return spaced && !spaced.certain ? fixupUrl(spaced.escaped) : null;
}

function fixup(raw        )                {
  const trimmed = raw.trim();
  const spaced = spacedAddress(trimmed);
  const input = spaced?.certain ? spaced.escaped : trimmed;
  if (!input || (/\s/.test(input) && !/^([a-z][a-z0-9+.-]*:\/\/|\/[^\s/])/i.test(input))) return null;
  if (/^(about|data|mailto|tel|sms|facetime|view-source):/i.test(input)) return input;

  const scheme = /^([a-z][a-z0-9+.-]*):/i.exec(input)?.[1]?.toLowerCase();
  if (scheme && KNOWN_SCHEMES.has(scheme) && (input.slice(scheme.length + 1).startsWith("//") || !/^\d/.test(input.slice(scheme.length + 1)))) {
    return scheme + input.slice(scheme.length).replace(/\s/g, "%20");
  }
  if (scheme && !KNOWN_SCHEMES.has(scheme) && input.slice(scheme.length + 1).startsWith("//")) return input;
  if (input.startsWith("/") && !input.startsWith("//")) return `file://${input.replace(/\s/g, "%20")}`;

  if (!/[.:/?#[]/.test(input)) return input.toLowerCase() === "localhost" ? `http://${input}` : null;
  const host = matchHost(input);
  if (!host) return null;
  const name = host.name.toLowerCase();
  const numeric = /^[\d.]+$/.test(name);
  if (numeric && !name.includes(".")) return null;
  const dotted = name.includes(".") && !numeric && name.charCodeAt(0) !== 91;
  const tld = dotted ? name.slice(name.lastIndexOf(".") + 1) : "";
  const rest = input.slice(host.authority.length);
  const special = name === "localhost" || name.charCodeAt(0) === 91 || numeric;
  const proto = isLocalHost(name) ? "http" : "https";
  if (special || (dotted && (knownTld(tld) || tld.startsWith("xn--")))) return `${proto}://${input}`;
  if (!host.port && !rest.includes("/") && !rest.includes("?") && !rest.includes("#")) return null;
  const path = /^[^?#]*/.exec(rest) [0];
  const query = /\?[^#]*/.exec(rest)?.[0] ?? "";
  const fragment = /#.*/.exec(rest)?.[0] ?? "";
  const parts = (host.port ? 1 : 0) + (path ? 1 : 0) + (query.length > 1 ? 1 : 0) + (fragment.length > 1 ? 1 : 0);
  return host.port || path.endsWith("/") || parts > 1 ? `${proto}://${input}` : null;
}

const SURROGATE_PAIR_OR_LONE = /[\uD800-\uDBFF][\uDC00-\uDFFF]|[\uD800-\uDFFF]/g;

const wellFormed = (text        ) => text.replace(SURROGATE_PAIR_OR_LONE, (unit) => (unit.length === 2 ? unit : "\uFFFD"));

function searchUrlFor(template        , query        )         {
  const q = encodeURIComponent(wellFormed(query.trim()));
  return template.includes("%s") ? template.replace(/%s/g, q) : template + q;
}

function resolveInput(raw        , search        )         {
  const input = raw.trim();
  if (!input) return "";
  if (input.startsWith("?")) return input.length > 1 ? searchUrlFor(search, input.slice(1)) : "";
  return fixupUrl(input) ?? searchUrlFor(search, input);
}

                                                                                          

function classifyPaste(text        )                     {
  const trimmed = withoutJavaScriptScheme(text.trim()).trim();
  if (!trimmed) return null;
  const url = /\s/.test(trimmed) && !spacedAddress(trimmed)?.certain ? null : fixupUrl(trimmed);
  if (url && !/^(about|data):/i.test(url)) return { kind: "go", url: cleanUrl(url) };
  return { kind: "search", query: trimmed.replace(/\s+/g, " ").slice(0, 2000) };
}

function sanitizePaste(text        )         {
  if (!text) return "";
  const parts = text.trim().split(/(\s+)/);
  if (parts.length === 1 && !parts[0]) return " ";
  const spaced = parts.some((part, i) => i % 2 === 1 && !/[\r\n]/.test(part));
  return withoutJavaScriptScheme(parts.map((part, i) => (i % 2 === 0 || !/[\r\n]/.test(part) ? part : spaced ? " " : "")).join("")).trimStart();
}

const DEFAULT_PORTS                         = { http: "80", https: "443", ws: "80", wss: "443", ftp: "21" };

function breadcrumb(url        , title         )                                    {
  const parsed = parseUrl(url);
  const app = appUrlOrigin(url);
  const port = parsed?.port && parsed.port !== DEFAULT_PORTS[parsed.scheme] ? `:${parsed.port}` : "";
  const host = app ?? (parsed ? displayHost(parsed.host).replace(/^www\./, "") + port : url);
  const seen = new Set([host.toLowerCase(), ...(app && parsed ? [parsed.host] : [])]);
  const trail = (title ?? "")
    .split(/\s[|/·–—-]\s/)
    .map((s) => s.trim())
    .filter((s) => {
      const key = s.toLowerCase();
      if (!s || seen.has(key)) return false;
      seen.add(key);
      return true;
    });
  return { host, trail };
}

function urlForDisplay(url        )         {
  if (appUrlOrigin(url)) return toAppUrl(url).replace(/^([^/]*\/\/[^/?#]*)\/(?=[?#]|$)/, "$1");
  const authority = /^[a-z][a-z0-9+.-]*:\/\//i.exec(url);
  const rest = authority ? url.slice(authority[0].length).replace(/^[^/?#]*@/, "") : url;
  const host = /^[^/?#:]*/.exec(rest) [0];
  return (displayHost(host) + rest.slice(host.length)).replace(/^www\./i, "");
}

});
__define("packages/core/src/idn.ts", function (exports, __require) {
  __export(exports, "punycodeEncode", () => punycodeEncode);
  __export(exports, "displayHost", () => displayHost);
  __export(exports, "hostSpoofReason", () => hostSpoofReason);

const BASE = 36;
const T_MIN = 1;
const T_MAX = 26;
const SKEW = 38;
const DAMP = 700;
const INITIAL_BIAS = 72;
const INITIAL_N = 128;
const MAX_CODE_POINT = 0x10ffff;

function adapt(delta        , points        , first         )         {
  delta = first ? Math.floor(delta / DAMP) : delta >> 1;
  delta += Math.floor(delta / points);
  let k = 0;
  for (; delta > ((BASE - T_MIN) * T_MAX) >> 1; k += BASE) delta = Math.floor(delta / (BASE - T_MIN));
  return k + Math.floor(((BASE - T_MIN + 1) * delta) / (delta + SKEW));
}

const digitValue = (c        ) => (c >= 0x30 && c <= 0x39 ? c - 22 : c >= 0x41 && c <= 0x5a ? c - 0x41 : c >= 0x61 && c <= 0x7a ? c - 0x61 : BASE);
const digitChar = (d        ) => String.fromCharCode(d < 26 ? d + 0x61 : d + 22);

function punycodeDecode(input        )                {
  const output           = [];
  const delimiter = input.lastIndexOf("-");
  for (let j = 0; j < Math.max(delimiter, 0); j++) {
    const c = input.charCodeAt(j);
    if (c >= 0x80) return null;
    output.push(c);
  }
  let n = INITIAL_N;
  let bias = INITIAL_BIAS;
  let i = 0;
  for (let index = delimiter > 0 ? delimiter + 1 : 0; index < input.length; ) {
    const oldI = i;
    for (let w = 1, k = BASE; ; k += BASE) {
      if (index >= input.length) return null;
      const digit = digitValue(input.charCodeAt(index++));
      if (digit >= BASE || digit > Math.floor((MAX_CODE_POINT - i) / w)) return null;
      i += digit * w;
      const t = k <= bias ? T_MIN : k >= bias + T_MAX ? T_MAX : k - bias;
      if (digit < t) break;
      w *= BASE - t;
    }
    const points = output.length + 1;
    bias = adapt(i - oldI, points, oldI === 0);
    n += Math.floor(i / points);
    i %= points;
    if (n > MAX_CODE_POINT || (n >= 0xd800 && n <= 0xdfff)) return null;
    output.splice(i++, 0, n);
  }
  let decoded = "";
  for (const c of output) decoded += String.fromCodePoint(c);
  return decoded;
}

function punycodeEncode(input        )         {
  const points = Array.from(input, (c) => c.codePointAt(0) );
  let output = points.filter((c) => c < 0x80).map((c) => String.fromCharCode(c)).join("");
  const basic = output.length;
  let handled = basic;
  if (basic) output += "-";
  let n = INITIAL_N;
  let delta = 0;
  let bias = INITIAL_BIAS;
  while (handled < points.length) {
    let m = MAX_CODE_POINT + 1;
    for (const c of points) if (c >= n && c < m) m = c;
    delta += (m - n) * (handled + 1);
    n = m;
    for (const c of points) {
      if (c < n) delta++;
      if (c !== n) continue;
      let q = delta;
      for (let k = BASE; ; k += BASE) {
        const t = k <= bias ? T_MIN : k >= bias + T_MAX ? T_MAX : k - bias;
        if (q < t) break;
        output += digitChar(t + ((q - t) % (BASE - t)));
        q = Math.floor((q - t) / (BASE - t));
      }
      output += digitChar(q);
      bias = adapt(delta, handled + 1, handled === basic);
      delta = 0;
      handled++;
    }
    delta++;
    n++;
  }
  return output;
}

const SCRIPTS = [
  "Latin", "Greek", "Cyrillic", "Armenian", "Hebrew", "Arabic", "Thaana", "Devanagari", "Bengali", "Gurmukhi",
  "Gujarati", "Oriya", "Tamil", "Telugu", "Kannada", "Malayalam", "Sinhala", "Thai", "Lao", "Tibetan", "Myanmar",
  "Georgian", "Hangul", "Ethiopic", "Khmer", "Hiragana", "Katakana", "Bopomofo", "Han",
]         ;
                                       
function scx(name        )         {
  try {
    new RegExp(`\\p{Script_Extensions=${name}}`, "u");
    return `\\p{Script_Extensions=${name}}`;
  } catch {
    return `\\p{Script=${name}}`;
  }
}
const SCRIPT_TESTS = SCRIPTS.map((name) => [name, new RegExp(scx(name), "u")]         );
const COMMON = /[\p{Script=Common}\p{Script=Inherited}]/u;

const IDENTIFIER = /^[\p{Ll}\p{Lo}\p{Lm}\p{Mn}\p{Mc}\p{Nd}-]$/u;
const EXCLUDED = new RegExp(
  "[" +
    "\\u0138\\u0149\\u017f\\u01c4-\\u01cc\\u01dd\\u0180-\\u019f\\u01a2-\\u01ae\\u01b1-\\u01cc\\u01f1-\\u01f3\\u01f6\\u01f7" +
    "\\u021c\\u021d\\u0220-\\u0225\\u0234-\\u024f" +
    "\\u0250-\\u0258\\u025a-\\u02ff" +
    "\\u0305\\u030d\\u030e\\u0310\\u0312\\u0315-\\u031a\\u031c-\\u0322\\u0329-\\u032c\\u032f\\u0332-\\u0334\\u0336\\u0337\\u033a-\\u036f" +
    "\\u0370-\\u038f\\u03cf-\\u03ff\\u1f00-\\u1fff" +
    "\\u0482-\\u0489" +
    "\\u1d00-\\u1dbf\\u1dc0-\\u1dff\\u2c60-\\u2c7f\\ua720-\\ua7ff\\uab30-\\uab6f" +
    "\\u10a0-\\u10cf\\u1c90-\\u1cbf" +
    "\\u0964\\u0965\\u0970\\u0e2f\\u0e46\\u0eaf\\u0ec6\\u0f01-\\u0f1f\\u0f2a-\\u0f3f\\u104a-\\u104f\\u17d4-\\u17d6\\u17d8-\\u17db" +
    "\\u3031-\\u3035\\u303b\\u303c\\u3099\\u309a\\u309b\\u309c\\u309f\\u30a0\\u30ff\\u3131-\\u318e" +
    "]",
  "u",
);
const ALLOWED_COMMON = /^[-\u00b7\u30fb\u30fc\u3005-\u3007\u0300-\u0304\u0306-\u030c\u030f\u0311\u0313\u0314\u031b\u0323-\u0328\u032d\u032e\u0330\u0331\u0335\u0338\u0339]$/u;

function isAllowed(c        )          {
  if (ALLOWED_COMMON.test(c)) return true;
  if (!IDENTIFIER.test(c) || EXCLUDED.test(c)) return false;
  if (c.normalize("NFKC") !== c || c.toLowerCase() !== c) return false;
  return scriptsOf(c) !== null;
}

function scriptsOf(c        )                  {
  const scripts = SCRIPT_TESTS.filter(([, re]) => re.test(c)).map(([name]) => name);
  if (scripts.length) return scripts;
  return COMMON.test(c) ? [] : null;
}

function augmented(scripts          )              {
  const set = new Set        (scripts);
  if (set.has("Han")) ["Hanb", "Jpan", "Kore"].forEach((s) => set.add(s));
  if (set.has("Hiragana") || set.has("Katakana")) set.add("Jpan");
  if (set.has("Hangul")) set.add("Kore");
  if (set.has("Bopomofo")) set.add("Hanb");
  return set;
}

                                                                            

function restrictionLevel(chars          )              {
  if (chars.every((c) => c.charCodeAt(0) < 0x80)) return "ascii";
  const sets = chars.map((c) => augmented(scriptsOf(c) ?? [])).filter((s) => s.size);
  const intersect = (list               ) => list.reduce                    ((acc, s) => (acc ? new Set([...acc].filter((x) => s.has(x))) : new Set(s)), null);
  const all = intersect(sets);
  if (!all || all.size) return "single";
  const nonLatin = intersect(sets.filter((s) => !s.has("Latin")));
  if (!nonLatin || !nonLatin.size) return "minimal";
  if (["Hanb", "Jpan", "Kore"].some((s) => nonLatin.has(s))) return "highly";
  if (!nonLatin.has("Cyrillic") && !nonLatin.has("Greek")) return "moderately";
  return "minimal";
}

function digitSystems(chars          )              {
  const zeros = new Set        ();
  for (const c of chars) {
    if (!/\p{Nd}/u.test(c)) continue;
    const cp = c.codePointAt(0) ;
    let zero = cp;
    while (zero > 0 && /\p{Nd}/u.test(String.fromCodePoint(zero - 1)) && cp - zero < 9) zero--;
    zeros.add(zero);
  }
  return zeros;
}

const DEVIATIONS = /[\u00df\u03c2\u200c\u200d]/u;
const DIGIT_LOOKALIKES = /[θ२২੨૨೩೭Շзҙӡउওਤ੩૩౩ဒვპ੫丩ㄐճ৪੪୫૭୨౨]/u;
const KANA_EXCEPTIONS = /[\u3078-\u307a\u30d8-\u30da\u30fb-\u30fe]/u;
const COMBINING_DIACRITICS = /[\u0300-\u0339]/u;
const NON_ASCII_LATIN = /(?![a-z])\p{Script=Latin}/u;
const LGC_OR_ASCII = /^[\p{Script=Latin}\p{Script=Greek}\p{Script=Cyrillic}0-9._\u0300-\u0339-]*$/u;

const WHOLE_SCRIPT_CONFUSABLES                                                           = [
  { script: /\p{Script=Armenian}/u, lookalikes: /[ագզէլհյնոսւօՙ]/u, tlds: ["am"] },
  { script: /\p{Script=Cyrillic}/u, lookalikes: /[асԁеһіјӏорԗԛѕԝхуъЬҽпгѵѡ]/u, tlds: ["bg", "by", "kz", "pyc", "ru", "su", "ua", "uz"] },
  { script: /\p{Script=Ethiopic}/u, lookalikes: /[ሀሁሃሠሡሰሱሲቀቁበቡነኑኒከኮዐዑዕዖፀፁፐ]/u, tlds: ["er", "et"] },
  { script: /\p{Script=Georgian}/u, lookalikes: /[იოყჽ]/u, tlds: ["ge"] },
  { script: /\p{Script=Greek}/u, lookalikes: /[αικνρυωϲοτχ]/u, tlds: ["gr"] },
  { script: /\p{Script=Hebrew}/u, lookalikes: /[דוחיןסם]/u, tlds: ["il"] },
  { script: /\p{Script=Khmer}/u, lookalikes: /[ឧ]/u, tlds: ["kh"] },
  { script: /\p{Script=Lao}/u, lookalikes: /[ບປຍຮຣຨຫອພຟຝ໐]/u, tlds: ["la"] },
  { script: /\p{Script=Sinhala}/u, lookalikes: /[ථ]/u, tlds: ["lk"] },
  { script: /\p{Script=Thai}/u, lookalikes: /[ทนบพรหเแ๐ดลปฟม]/u, tlds: ["th"] },
];

const DANGEROUS = new RegExp(
  [
    `[^${scx("Katakana")}${scx("Hiragana")}${scx("Han")}][\\u30ce\\u30f3\\u30bd\\u30be\\u4e36\\u4e40\\u4e41\\u4e3f]`,
    `[\\u30ce\\u30f3\\u30bd\\u30be\\u4e36\\u4e40\\u4e41\\u4e3f][^${scx("Katakana")}${scx("Hiragana")}${scx("Han")}]`,
    `^[${scx("Katakana")}]+[\\u3078-\\u307a][${scx("Katakana")}]+$`,
    `^[${scx("Hiragana")}]+[\\u30d8-\\u30da][${scx("Hiragana")}]+$`,
    `[^${scx("Katakana")}${scx("Hiragana")}]\\u30fc|^\\u30fc`,
    `[^${scx("Katakana")}][\\u30fd\\u30fe]|^[\\u30fd\\u30fe]`,
    "[a-z]\\u30fb|\\u30fb[a-z]",
    `[^${scx("Han")}]\\u4e00|\\u4e00[^${scx("Han")}]`,
    `[^${scx("Bopomofo")}]\\u3127|\\u3127[^${scx("Bopomofo")}]`,
    `[^${scx("Latin")}${scx("Greek")}${scx("Cyrillic")}][\\u0300-\\u0339]`,
    "\\u0131[\\u0300-\\u0339]",
    "[ijl\\u0131]\\u0307",
    "[a-z][\\u0585\\u0581]|[\\u0585\\u0581][a-z]",
    `[${scx("Armenian")}][og]|[og][${scx("Armenian")}]`,
    `[^${scx("Arabic")}][\\u064b-\\u0652\\u0670]`,
    `[^${scx("Hebrew")}]\\u05b4`,
  ].join("|"),
  "u",
);

                  
             
                         
               
                  
                  
                        
                          
                     
                     
                           
                        
                      
                         

function labelSpoofReason(label        , tld        )                     {
  const chars = Array.from(label);
  if (!chars.length) return "invalid";
  if (!chars.every(isAllowed)) return "disallowedCharacter";
  for (let i = 1; i < chars.length; i++) if (chars[i] === chars[i - 1] && /\p{M}/u.test(chars[i] )) return "invisible";
  if (digitSystems(chars).size > 1) return "mixedNumbers";
  const level = restrictionLevel(chars);
  if (level === "minimal") return "mixedScripts";
  if (DEVIATIONS.test(label)) return "deviationCharacter";
  if (chars.length > 1 && tld !== "is" && /[þð]/u.test(label)) return "tldSpecificCharacter";
  if (chars.length > 1 && tld !== "az" && label.includes("ə")) return "tldSpecificCharacter";
  if (label.includes("·") && (tld !== "cat" || /[^l]·|·[^l]|^·|·$/u.test(label))) return "unsafeMiddleDot";
  if (level === "ascii") return null;
  if (DIGIT_LOOKALIKES.test(label) && chars.every((c) => /[0-9]/.test(c) || DIGIT_LOOKALIKES.test(c))) return "digitLookalikes";
  if (level === "single" && !KANA_EXCEPTIONS.test(label) && !COMBINING_DIACRITICS.test(label)) {
    const unicodeTld = decodeLabel(tld) ?? tld;
    for (const { script, lookalikes, tlds } of WHOLE_SCRIPT_CONFUSABLES) {
      const letters = chars.filter((c) => script.test(c));
      if (!letters.length || !letters.every((c) => lookalikes.test(c))) continue;
      const tldUsesScript = unicodeTld.length > 0 && Array.from(unicodeTld).every((c) => script.test(c));
      if (!tlds.includes(tld) && !tldUsesScript) return "wholeScriptConfusable";
    }
    return null;
  }
  if (NON_ASCII_LATIN.test(label) && !LGC_OR_ASCII.test(label)) return "nonAsciiLatinMixed";
  if (DANGEROUS.test(label)) return "dangerousPattern";
  return null;
}

function decodeLabel(label        )                {
  if (!/^xn--/i.test(label)) return null;
  const ascii = label.slice(4).toLowerCase();
  const unicode = punycodeDecode(ascii);
  if (!unicode || /^[\x00-\x7f]*$/.test(unicode)) return null;
  if (unicode.normalize("NFC") !== unicode || unicode.toLowerCase() !== unicode || punycodeEncode(unicode) !== ascii) return null;
  return unicode;
}

const TOP_DOMAINS = (
  "google.com youtube.com facebook.com instagram.com twitter.com x.com whatsapp.com wikipedia.org amazon.com " +
  "apple.com icloud.com microsoft.com live.com outlook.com office.com bing.com linkedin.com netflix.com yahoo.com " +
  "reddit.com tiktok.com github.com gitlab.com paypal.com ebay.com dropbox.com adobe.com spotify.com twitch.tv " +
  "discord.com slack.com zoom.us notion.so figma.com openai.com chatgpt.com anthropic.com claude.ai stripe.com " +
  "shopify.com coinbase.com binance.com kraken.com blockchain.com metamask.io chase.com bankofamerica.com " +
  "wellsfargo.com citi.com americanexpress.com capitalone.com hsbc.com barclays.co.uk santander.com revolut.com " +
  "wise.com venmo.com cash.app booking.com airbnb.com expedia.com uber.com lyft.com doordash.com walmart.com " +
  "target.com bestbuy.com costco.com etsy.com aliexpress.com alibaba.com temu.com shein.com baidu.com qq.com " +
  "weibo.com yandex.ru vk.com mail.ru ok.ru naver.com kakao.com line.me rakuten.co.jp yahoo.co.jp amazon.co.jp " +
  "amazon.co.uk amazon.de amazon.fr amazon.in bbc.co.uk bbc.com cnn.com nytimes.com theguardian.com " +
  "washingtonpost.com wsj.com bloomberg.com reuters.com forbes.com medium.com substack.com wordpress.com " +
  "blogger.com tumblr.com pinterest.com quora.com stackoverflow.com imdb.com steampowered.com steamcommunity.com " +
  "epicgames.com roblox.com playstation.com xbox.com nintendo.com ea.com battle.net salesforce.com atlassian.com " +
  "trello.com asana.com canva.com docusign.com okta.com cloudflare.com godaddy.com squarespace.com wix.com " +
  "mozilla.org duckduckgo.com proton.me protonmail.com gmail.com googledrive.com fedex.com ups.com usps.com dhl.com " +
  "fidelity.com schwab.com vanguard.com robinhood.com etrade.com morganstanley.com goldmansachs.com jpmorgan.com " +
  "usbank.com pnc.com truist.com tdbank.com citibank.com discover.com ally.com sofi.com chime.com usaa.com " +
  "navyfederal.org ameriprise.com edwardjones.com merrilledge.com interactivebrokers.com webull.com " +
  "intuit.com turbotax.com creditkarma.com experian.com equifax.com transunion.com zellepay.com klarna.com " +
  "affirm.com gemini.com crypto.com bitstamp.net okx.com bybit.com kucoin.com ledger.com trezor.io " +
  "irs.gov ssa.gov gov.uk"
).split(" ");

const CONFUSABLES                         = {
  ø: "o", đ: "d", ħ: "h", ı: "i", ł: "l", ŧ: "t", ð: "d", þ: "p", ə: "e", ß: "ss", œ: "oe", æ: "ae",
  а: "a", в: "b", е: "e", з: "3", и: "u", к: "k", м: "m", н: "h", о: "o", п: "n", р: "p", с: "c", т: "t", у: "y",
  х: "x", ь: "b", ѕ: "s", і: "i", ј: "j", ԁ: "d", һ: "h", ӏ: "l", ԛ: "q", ԝ: "w", ҽ: "e", ѵ: "v", ѡ: "w", г: "r",
  α: "a", ι: "i", κ: "k", ν: "v", ο: "o", ρ: "p", τ: "t", υ: "u", χ: "x", ω: "w", ϲ: "c",
  օ: "o", ս: "u", հ: "h", ց: "g", ք: "p", զ: "q", ո: "n",
  "0": "o", "1": "l", m: "rn", w: "vv",
};

function skeleton(text        )         {
  return Array.from(text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase(), (c) => CONFUSABLES[c] ?? c).join("");
}

let topSkeletons                             = null;

function similarTopDomain(host        )                {
  topSkeletons ??= new Map(TOP_DOMAINS.map((d) => [skeleton(d), d]));
  const bare = host.replace(/^www\./, "").replace(/\.$/, "");
  const labels = bare.split(".");
  for (const candidate of [bare, labels.slice(-2).join("."), labels.slice(-3).join(".")]) {
    const match = topSkeletons.get(skeleton(candidate));
    if (match && match !== candidate) return match;
  }
  return null;
}

const cache = new Map                ();

const tldOf = (labels          ) =>
  [labels.length - 1, labels.length - 2]
    .filter((at) => at > 0)
    .map((at) => labels[at])
    .find((label) => !!label) ?? "";

function displayHost(host        )         {
  if (!/(^|\.)xn--/i.test(host)) return host;
  const cached = cache.get(host);
  if (cached !== undefined) return cached;
  const labels = host.toLowerCase().split(".");
  const tld = tldOf(labels);
  let changed = false;
  const shown = labels.map((label) => {
    const unicode = decodeLabel(label);
    if (!unicode || labelSpoofReason(unicode, tld)) return label;
    changed = true;
    return unicode;
  });
  let result = changed ? shown.join(".") : host;
  if (changed && similarTopDomain(result)) result = host;
  if (cache.size > 500) cache.clear();
  cache.set(host, result);
  return result;
}

function hostSpoofReason(host        )                     {
  const labels = host.toLowerCase().split(".");
  const tld = tldOf(labels);
  for (const label of labels) {
    if (!/^xn--/.test(label)) continue;
    const unicode = decodeLabel(label);
    if (!unicode) return "invalid";
    const reason = labelSpoofReason(unicode, tld);
    if (reason) return reason;
  }
  return displayHost(host) === host && /(^|\.)xn--/.test(host.toLowerCase()) ? "topDomainLookalike" : null;
}

});
__define("packages/core/src/tlds.ts", function (exports, __require) {
  __export(exports, "PSL_TLDS", () => PSL_TLDS);
const PSL_TLDS =
`aaa aarp abb abbott abbvie abc able abogado abudhabi ac academy accenture accountant accountants aco actor ad ads
adult ae aeg aero aetna af afl africa ag agakhan agency ai aig airbus airforce airtel akdn al alibaba alipay allfinanz
allstate ally alsace alstom am amazon americanexpress americanfamily amex amfam amica amsterdam analytics android
anquan anz ao aol apartments app apple aq aquarelle ar arab aramco archi army arpa art arte as asda asia associates at
athleta attorney au auction audi audible audio auspost author auto autos aw aws ax axa az azure ba baby baidu banamex
band bank bar barcelona barclaycard barclays barefoot bargains baseball basketball bauhaus bayern bb bbc bbt bbva bcg
bcn bd be beats beauty beer berlin best bestbuy bet bf bg bh bharti bi bible bid bike bing bingo bio biz bj black
blackfriday blockbuster blog bloomberg blue bm bms bmw bn bnpparibas bo boats boehringer bofa bom bond boo book
booking bosch bostik boston bot boutique box br bradesco bridgestone broadway broker brother brussels bs bt build
builders business buy buzz bv bw by bz bzh ca cab cafe cal call calvinklein cam camera camp canon capetown capital
capitalone car caravan cards care career careers cars casa case cash casino cat catering catholic cba cbn cbre cc cd
center ceo cern cf cfa cfd cg ch chanel channel charity chase chat cheap chintai christmas chrome church ci cipriani
circle cisco citadel citi citic city ck cl claims cleaning click clinic clinique clothing cloud club clubmed cm cn co
coach codes coffee college cologne com commbank community company compare computer comsec condos construction
consulting contact contractors cooking cool coop corsica country coupon coupons courses cpa cr credit creditcard
creditunion cricket crown crs cruise cruises cu cuisinella cv cw cx cy cymru cyou cz dad dance data date dating datsun
day dclk dds de deal dealer deals degree delivery dell deloitte delta democrat dental dentist desi design dev dhl
diamonds diet digital direct directory discount discover dish diy dj dk dm dnp do docs doctor dog domains dot download
drive dtv dubai dupont durban dvag dvr dz earth eat ec eco edeka edu education ee eg email emerck energy engineer
engineering enterprises epson equipment er ericsson erni es esq estate et eu eurovision eus events exchange expert
exposed express extraspace fage fail fairwinds faith family fan fans farm farmers fashion fast fedex feedback ferrari
ferrero fi fidelity fido film final finance financial fire firestone firmdale fish fishing fit fitness fj fk flickr
flights flir florist flowers fly fm fo foo food football ford forex forsale forum foundation fox fr free fresenius frl
frogans frontier ftr fujitsu fun fund furniture futbol fyi ga gal gallery gallo gallup game games gap garden gay gb
gbiz gd gdn ge gea gent genting george gf gg ggee gh gi gift gifts gives giving gl glass gle global globo gm gmail
gmbh gmo gmx gn godaddy gold goldpoint golf goodyear goog google gop got gov gp gq gr grainger graphics gratis green
gripe grocery group gs gt gu gucci guge guide guitars guru gw gy hair hamburg hangout haus hbo hdfc hdfcbank health
healthcare help helsinki here hermes hiphop hisamitsu hitachi hiv hk hkt hm hn hockey holdings holiday homedepot
homegoods homes homesense honda horse hospital host hosting hot hotel hotels hotmail house how hr hsbc ht hu hughes
hyatt hyundai ibm icbc ice icu id ie ieee ifm ikano il im imamat imdb immo immobilien in inc industries infiniti info
ing ink institute insurance insure int international intuit investments io ipiranga iq ir irish is ismaili ist
istanbul it itau itv jaguar java jcb je jeep jetzt jewelry jio jll jm jmp jnj jo jobs joburg jot joy jp jpmorgan jprs
juegos juniper kaufen kddi ke kerryhotels kerryproperties kfh kg kh ki kia kids kim kindle kitchen kiwi km kn koeln
komatsu kosher kp kpmg kpn kr krd kred kuokgroup kw ky kyoto kz la lacaixa lamborghini lamer land landrover lanxess
lasalle lat latino latrobe law lawyer lb lc lds lease leclerc lefrak legal lego lexus lgbt li lidl life lifeinsurance
lifestyle lighting like lilly limited limo lincoln link live living lk llc llp loan loans locker locus lol london
lotte lotto love lpl lplfinancial lr ls lt ltd ltda lu lundbeck luxe luxury lv ly ma madrid maif maison makeup man
management mango map market marketing markets marriott marshalls mattel mba mc mckinsey md me med media meet melbourne
meme memorial men menu merck merckmsd mg mh miami microsoft mil mini mint mit mitsubishi mk ml mlb mls mm mma mn mo
mobi mobile moda moe moi mom monash money monster mormon mortgage moscow moto motorcycles mov movie mp mq mr ms msd mt
mtn mtr mu museum music mv mw mx my mz na nab nagoya name navy nba nc ne nec net netbank netflix network neustar new
news next nextdirect nexus nf nfl ng ngo nhk ni nico nike nikon ninja nissan nissay nl no nokia norton now nowruz
nowtv np nr nra nrw ntt nu nyc nz obi observer office okinawa olayan olayangroup ollo om omega one ong onion onl
online ooo open oracle orange org organic origins osaka otsuka ott ovh pa page panasonic paris pars partners parts
party pay pccw pe pet pf pfizer pg ph pharmacy phd philips phone photo photography photos physio pics pictet pictures
pid pin ping pink pioneer pizza pk pl place play playstation plumbing plus pm pn pnc pohl poker politie porn post pr
praxi press prime pro prod productions prof progressive promo properties property protection pru prudential ps pt pub
pw pwc py qa qpon quebec quest racing radio re read realestate realtor realty recipes red redumbrella rehab reise
reisen reit reliance ren rent rentals repair report republican rest restaurant review reviews rexroth rich richardli
ricoh ril rio rip ro rocks rodeo rogers room rs rsvp ru rugby ruhr run rw rwe ryukyu sa saarland safe safety sakura
sale salon samsclub samsung sandvik sandvikcoromant sanofi sap sarl sas save saxo sb sbi sbs sc scb schaeffler schmidt
scholarships school schule schwarz science scot sd se search seat secure security seek select sener services seven sew
sex sexy sfr sg sh shangrila sharp shell shia shiksha shoes shop shopping shouji show si silk sina singles site sj sk
ski skin sky skype sl sling sm smart smile sn sncf so soccer social softbank software sohu solar solutions song sony
soy spa space sport spot sr srl ss st stada staples star statebank statefarm stc stcgroup stockholm storage store
stream studio study style su sucks supplies supply support surf surgery suzuki sv swatch swiss sx sy sydney systems sz
tab taipei talk taobao target tatamotors tatar tattoo tax taxi tc tci td tdk team tech technology tel temasek tennis
teva tf tg th thd theater theatre tiaa tickets tienda tips tires tirol tj tjmaxx tjx tk tkmaxx tl tm tmall tn to today
tokyo tools top toray toshiba total tours town toyota toys tr trade trading training travel travelers
travelersinsurance trust trv tt tube tui tunes tushu tv tvs tw tz ua ubank ubs ug uk unicom university uno uol ups us
uy uz va vacations vana vanguard vc ve vegas ventures verisign versicherung vet vg vi viajes video vig viking villas
vin vip virgin visa vision viva vivo vlaanderen vn vodka volvo vote voting voto voyage vu wales walmart walter wang
wanggou watch watches weather weatherchannel webcam weber website wed wedding weibo weir wf whoswho wien wiki
williamhill win windows wine winners wme woodside work works world wow ws wtc wtf xbox xerox xihuan xin xxx xyz yachts
yahoo yamaxun yandex ye yodobashi yoga yokohama you youtube yt yun za zappos zara zero zip zm zone zuerich zw
vermögensberater vermögensberatung ελ ευ бг бел дети ею католик ком мкд мон москва онлайн орг рус рф сайт срб укр қаз
հայ ישראל קום ابوظبي ارامكو الاردن البحرين الجزائر السعودية السعوديه السعودیة السعودیۃ العليان المغرب اليمن امارات
ايران ایران بارت بازار بيتك بھارت تونس سودان سوريا سورية شبكة عراق عرب عمان فلسطين قطر كاثوليك كوم مصر مليسيا
موريتانيا موقع همراه پاكستان پاکستان ڀارت कॉम नेट भारत भारतम् भारोत संगठन বাংলা ভারত ভাৰত ਭਾਰਤ ભારત ଭାରତ இந்தியா
இலங்கை சிங்கப்பூர் భారత్ ಭಾರತ ഭാരതം ලංකා คอม ไทย ລາວ გე みんな アマゾン クラウド グーグル コム ストア セール ファッション ポイント 世界 中信 中国 中國 中文网 亚马逊
企业 佛山 信息 健康 八卦 公司 公益 台湾 台灣 商城 商店 商标 嘉里 嘉里大酒店 在线 大拿 天主教 娱乐 家電 广东 微博 慈善 我爱你 手机 招聘 政务 政府 新加坡 新闻 时尚 書籍 机构 淡马锡 游戏 澳門 澳门 点看
移动 组织机构 网址 网店 网站 网络 联通 臺灣 谷歌 购物 通販 集团 電訊盈科 飞利浦 食品 餐厅 香格里拉 香港 닷넷 닷컴 삼성 한국`;

});
__define("packages/core/src/errors.ts", function (exports, __require) {
  __export(exports, "ArdiaError", () => ArdiaError);
  __export(exports, "ardiaError", () => ardiaError);
class ArdiaError extends Error {
           code        ;

  constructor(code        , message        ) {
    super(message);
    this.code = code;
    this.name = "ArdiaError";
  }
}

const ardiaError = (error         )             =>
  error instanceof ArdiaError
    ? error
    : new ArdiaError(String((error                             )?.code ?? "ERR_UNKNOWN"), String((error                                )?.message ?? error));

});
__define("packages/core/src/extensionRows.ts", function (exports, __require) {
  __export(exports, "extensionSuggestions", () => extensionSuggestions);
const { matchActions } = __require("packages/core/src/fuzzy.ts");
                                               

                                  
             
                
                      
                  
                   
  

                                                            

const NONE                = { rows: [], exact: false };
const MIN_PARTIAL_QUERY = 3;
const MIN_SCORE = 50;

function extensionSuggestions(query        , extensions                               , limit = 2)                {
  if (!extensions.length) return NONE;
  const q = query.trim();
  const matches = matchActions(q, extensions, limit).filter((m) => m.exact || (q.length >= MIN_PARTIAL_QUERY && m.score >= MIN_SCORE));
  if (!matches.length) return NONE;
  const rows               = [];
  matches.forEach(({ action: x }, i) => {
    if (x.action) rows.push({ kind: "extension", id: x.id, title: x.title, icon: x.icon, open: "action" });
    if (x.options && (i === 0 || !x.action)) rows.push({ kind: "extension", id: x.id, title: x.title, icon: x.icon, open: "options" });
  });
  return rows.length ? { rows, exact: matches[0] .exact } : NONE;
}

});
__define("packages/core/src/fuzzy.ts", function (exports, __require) {
  __export(exports, "fuzzyScore", () => fuzzyScore);
  __export(exports, "matchActions", () => matchActions);
                                                                                          

                                                      
            
                
                 
  

const words = (text        ) => text.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean);

const isAlnum = (c        ) => (c >= 97 && c <= 122) || (c >= 48 && c <= 57);

function wordStarts(t        , out          )         {
  let n = 0;
  let prev = false;
  for (let p = 0; p < t.length; p++) {
    const on = isAlnum(t.charCodeAt(p));
    if (on && !prev) out[n++] = p;
    prev = on;
  }
  return n;
}

function isSubsequenceOfAlnum(token        , t        )          {
  let k = 0;
  for (let p = 0; p < t.length && k < token.length; p++) {
    const c = t.charCodeAt(p);
    if (c === token.charCodeAt(k) && isAlnum(c)) k++;
  }
  return k === token.length;
}

                                                     

function makePlan(q        )       {
  return { q, tokens: words(q) };
}

let memoRaw                    ;
let memoPlan                  ;

function planFor(query        )       {
  if (query !== memoRaw || !memoPlan) {
    memoRaw = query;
    memoPlan = makePlan(query.trim().toLowerCase());
  }
  return memoPlan;
}

let scratch           = [];

function scoreLowered(plan      , t        , starts                   , wc        )         {
  if (t === plan.q) return 1000;
  let score = t.startsWith(plan.q) ? 200 : 0;
  const tokens = plan.tokens;
  for (let k = 0; k < tokens.length; k++) {
    const token = tokens[k] ;
    let i = 0;
    while (i < wc && !t.startsWith(token, starts[i] )) i++;
    if (i < wc) {
      score += 60 + token.length * 4 - i * 2;
    } else if (token.length >= 3 && t.includes(token)) {
      score += 25 + token.length;
    } else if (token.length >= 2 && isSubsequenceOfAlnum(token, t)) {
      score += 8;
    } else {
      return 0;
    }
  }
  return score - wc;
}

function fuzzyScore(query        , text        )         {
  const plan = planFor(query);
  if (!plan.q) return 0;
  const t = text.toLowerCase();
  if (t === plan.q) return 1000;
  const wc = wordStarts(t, scratch);
  return scoreLowered(plan, t, scratch, wc);
}

                                                            

function nameOf(text        )       {
  const lower = text.toLowerCase();
  const starts           = [];
  const wc = wordStarts(lower, starts);
  return { lower, starts, wc };
}

                                                                                                                                          
const prepared = new WeakMap                                        ();

function sameKeywords(p          , keywords                               )          {
  if (p.keywords !== keywords) return false;
  if (!keywords) return true;
  if (keywords.length !== p.kw.length) return false;
  for (let k = 0; k < keywords.length; k++) if (keywords[k] !== p.kw[k]) return false;
  return true;
}

function preparedNames(actions                            )             {
  let list = prepared.get(actions);
  if (!list) prepared.set(actions, (list = []));
  for (let a = 0; a < actions.length; a++) {
    const action = actions[a] ;
    let p = list[a];
    if (!p || p.action !== action || p.title !== action.title || !sameKeywords(p, action.keywords)) {
      const kw = action.keywords ?? [];
      p = list[a] = {
        action,
        title: action.title,
        keywords: action.keywords,
        kw: [...kw],
        names: [action.title, ...kw].map(nameOf),
      };
    }
  }
  list.length = actions.length;
  return list;
}

function matchActions                           (query        , actions              , limit = 3)                   {
  const q = query.trim().toLowerCase().replace(/\s+/g, " ");
  if (q.length < 2) return [];
  const plan = makePlan(q);
  const names = preparedNames(actions);
  const cap = Math.trunc(limit);
  const top                   = [];
  const all                   = [];
  for (let a = 0; a < actions.length; a++) {
    const list = names[a] .names;
    let score = -Infinity;
    let exact = false;
    for (let i = 0; i < list.length; i++) {
      const n = list[i] ;
      if (n.lower === q) exact = true;
      const s = scoreLowered(plan, n.lower, n.starts, n.wc) - (i > 0 ? 5 : 0);
      if (s > score) score = s;
    }
    if (score <= 0) continue;
    const hit                 = { action: actions[a] , score, exact };
    if (!(cap >= 1)) {
      all.push(hit);
      continue;
    }
    let at = top.length;
    while (at > 0 && top[at - 1] .score < score) at--;
    if (at >= cap) continue;
    top.splice(at, 0, hit);
    if (top.length > cap) top.length = cap;
  }
  if (!(cap >= 1)) return all.sort((x, y) => y.score - x.score).slice(0, limit);
  return top;
}

});
__define("packages/core/src/ingestKeys.ts", function (exports, __require) {
  __export(exports, "APP_INGEST_KEY", () => APP_INGEST_KEY);
  __export(exports, "CLI_INGEST_KEY", () => CLI_INGEST_KEY);
  __export(exports, "SITE_INGEST_KEY", () => SITE_INGEST_KEY);
  __export(exports, "INGEST_KEY_HEADER", () => INGEST_KEY_HEADER);
  __export(exports, "INGEST_KEYS", () => INGEST_KEYS);
  __export(exports, "ingestSourceOf", () => ingestSourceOf);
const APP_INGEST_KEY = "ak_app_41b5d0762fd8ade6949ac2ac";
const CLI_INGEST_KEY = "ak_cli_67adb8ebc49841125eda860e";
const SITE_INGEST_KEY = "ak_site_6b26588b3764ae7d0f6d63d7";

const INGEST_KEY_HEADER = "X-Ardia-Key";

                                           

const INGEST_KEYS                                         = {
  app: APP_INGEST_KEY,
  cli: CLI_INGEST_KEY,
  site: SITE_INGEST_KEY,
};

function ingestSourceOf(key                           )                      {
  for (const [source, value] of Object.entries(INGEST_KEYS)) if (key === value) return source                ;
  return null;
}

});
__define("packages/core/src/openTabs.ts", function (exports, __require) {
  __export(exports, "recentTabSuggestions", () => recentTabSuggestions);
                                               

                                                                                                                  

function recentTabSuggestions(tabs                       , options                                       = {})               {
  const { exclude, limit = 8 } = options;
  return tabs
    .filter((t) => t.url && t.id !== exclude)
    .sort((a, b) => b.lastActiveAt - a.lastActiveAt)
    .slice(0, limit)
    .map((t) => ({ kind: "page", url: t.url, title: t.title, favicon: t.favicon, tabId: t.id }));
}

});
__define("packages/core/src/providerConfig.ts", function (exports, __require) {
  __export(exports, "PROVIDER_CONFIG_LIMITS", () => PROVIDER_CONFIG_LIMITS);
  __export(exports, "PROVIDER_ENTRY_KEYS", () => PROVIDER_ENTRY_KEYS);
  __export(exports, "QUERY_SLOT", () => QUERY_SLOT);
  __export(exports, "isProviderKeyword", () => isProviderKeyword);
  __export(exports, "isRemoteEndpoint", () => isRemoteEndpoint);
  __export(exports, "readProviderEntries", () => readProviderEntries);
  __export(exports, "isProviderEntryList", () => isProviderEntryList);
  __export(exports, "providerConfigs", () => providerConfigs);
const { hostOf } = __require("packages/core/src/omnibox.ts");
const { PROVIDER_LIMITS, providerIcon, providerUrl } = __require("packages/core/src/providerRows.ts");

                             
                   
                 
                   
                            
               
                   
  

                              
             
                
                   
                  
                           
               
                   
  

const PROVIDER_CONFIG_LIMITS = { providers: 32, rows: 200 }         ;

const PROVIDER_ENTRY_KEYS = ["keyword", "title", "global", "rows", "url", "suggest"]         ;
const ROW_KEYS = new Set(["title", "url", "subtitle", "icon"]);
const KEYWORD = /^[^\s/?#:@.!]{1,32}$/u;
const LOOPBACK = /^http:\/\/(?:127\.0\.0\.1|localhost|\[::1\])(?::\d{1,5})?[/?]/i;

const QUERY_SLOT = "{query}";

const isProviderKeyword = (value         )                  => typeof value === "string" && KEYWORD.test(value);

function isRemoteEndpoint(template        )          {
  if (!template.includes(QUERY_SLOT)) return false;
  const sample = template.split(QUERY_SLOT).join("q");
  return !!providerUrl(sample) && (/^https:\/\//i.test(sample) || LOOPBACK.test(sample));
}

const isTemplate = (template        ) => template.includes(QUERY_SLOT) && !!providerUrl(template.split(QUERY_SLOT).join("q"));

                                                                   

function checkRows(rows         , where        , problems          )                            {
  if (!Array.isArray(rows)) {
    problems.push(`${where}.rows must be a list of { title, url } rows`);
    return null;
  }
  if (rows.length > PROVIDER_CONFIG_LIMITS.rows) problems.push(`${where}.rows has more than ${PROVIDER_CONFIG_LIMITS.rows} rows; the rest are skipped`);
  const kept                     = [];
  rows.slice(0, PROVIDER_CONFIG_LIMITS.rows).forEach((row, i) => {
    const at = `${where}.rows[${i}]`;
    if (!row || typeof row !== "object" || Array.isArray(row)) return void problems.push(`${at} must be an object with title and url`);
    const r = row                           ;
    const unknown = Object.keys(r).filter((k) => !ROW_KEYS.has(k));
    if (unknown.length) return void problems.push(`${at}: ${unknown.join(", ")} isn't a row field (title, url, subtitle, icon)`);
    if (typeof r.title !== "string" || !r.title.trim()) return void problems.push(`${at}.title must be a string`);
    if (!providerUrl(r.url)) return void problems.push(`${at}.url must be an http or https URL`);
    if (r.subtitle !== undefined && typeof r.subtitle !== "string") return void problems.push(`${at}.subtitle must be a string`);
    if (r.icon !== undefined && r.icon !== null && !providerIcon(r.icon)) return void problems.push(`${at}.icon must be an https URL or a small data:image`);
    kept.push(r                    );
  });
  return kept;
}

function checkEntry(value         , where        )          {
  const problems           = [];
  const fail = (problem        )          => ({ entry: null, problems: [...problems, `${where}${problem}`] });
  if (!value || typeof value !== "object" || Array.isArray(value)) return fail(" must be an object");
  const v = value                           ;
  const unknown = Object.keys(v).filter((k) => !(PROVIDER_ENTRY_KEYS                     ).includes(k));
  if (unknown.length) return fail(`: ${unknown.join(", ")} isn't a provider field (${PROVIDER_ENTRY_KEYS.join(", ")})`);
  if (v.keyword !== undefined && !isProviderKeyword(v.keyword)) return fail(".keyword must be 1 to 32 characters without spaces or / ? # : @ . !");
  if (v.title !== undefined && (typeof v.title !== "string" || !v.title.trim() || v.title.length > PROVIDER_LIMITS.providerTitle))
    return fail(`.title must be a string of 1 to ${PROVIDER_LIMITS.providerTitle} characters`);
  if (v.global !== undefined && typeof v.global !== "boolean") return fail(".global must be true or false");
  if (v.global === true && v.keyword !== undefined) return fail(": a provider with a keyword shows only in its keyword mode; drop global or the keyword");
  if (v.url !== undefined && (typeof v.url !== "string" || !isTemplate(v.url))) return fail(`.url must be an http or https URL containing ${QUERY_SLOT}`);
  if (v.url !== undefined && v.keyword === undefined) return fail(".url needs a keyword: it turns what you type after the keyword into a link");
  if (v.suggest !== undefined && (typeof v.suggest !== "string" || !isRemoteEndpoint(v.suggest)))
    return fail(`.suggest must be an https URL containing ${QUERY_SLOT}`);
  if (v.suggest !== undefined && v.keyword === undefined && v.global !== true)
    return fail(".suggest without a keyword needs global: true, since it sends everything you type to that server");
  const rows = v.rows === undefined ? undefined : checkRows(v.rows, where, problems);
  if (rows === null) return { entry: null, problems };
  if (rows === undefined && v.url === undefined && v.suggest === undefined) return fail(" needs rows, url or suggest");
  if (rows !== undefined && !rows.length && v.url === undefined && v.suggest === undefined) return { entry: null, problems };
  return { entry: { ...(v                 ), ...(rows ? { rows } : {}) }, problems };
}

function readProviderEntries(value         , name = "omniboxProviders")                                                   {
  if (!Array.isArray(value)) return { entries: [], problems: [`${name} must be a list of providers`] };
  const entries                  = [];
  const problems           = [];
  const keywords = new Set        ();
  value.forEach((item, i) => {
    const where = `${name}[${i}]`;
    if (entries.length >= PROVIDER_CONFIG_LIMITS.providers) return void problems.push(`${where}: at most ${PROVIDER_CONFIG_LIMITS.providers} providers`);
    const checked = checkEntry(item, where);
    problems.push(...checked.problems);
    if (!checked.entry) return;
    const keyword = checked.entry.keyword?.toLowerCase();
    if (keyword && keywords.has(keyword)) return void problems.push(`${where}.keyword “${keyword}” is already used by another provider`);
    if (keyword) keywords.add(keyword);
    entries.push(checked.entry);
  });
  return { entries, problems };
}

const isProviderEntryList = (value         )                           =>
  Array.isArray(value) && readProviderEntries(value).problems.length === 0;

function entryTitle(e               )         {
  if (e.title) return e.title.trim();
  const host = hostOf((e.url ?? e.suggest ?? "").split(QUERY_SLOT).join("q"));
  return host || e.keyword || "Links";
}

function providerConfigs(entries                          )                   {
  const ids = new Set        ();
  return entries.map((e) => {
    const keyword = e.keyword?.toLowerCase();
    const title = entryTitle(e);
    let id = `config:${keyword ?? title.toLowerCase()}`;
    for (let n = 2; ids.has(id); n++) id = `config:${keyword ?? title.toLowerCase()}:${n}`;
    ids.add(id);
    return {
      id,
      title,
      ...(keyword ? { keyword } : {}),
      global: !keyword,
      rows: e.rows ?? [],
      ...(e.url ? { url: e.url } : {}),
      ...(e.suggest ? { suggest: e.suggest } : {}),
    };
  });
}

});
__define("packages/core/src/providerRows.ts", function (exports, __require) {
  __export(exports, "PROVIDER_LIMITS", () => PROVIDER_LIMITS);
  __export(exports, "providerText", () => providerText);
  __export(exports, "providerUrl", () => providerUrl);
  __export(exports, "providerIcon", () => providerIcon);
  __export(exports, "safeProviderRows", () => safeProviderRows);
  __export(exports, "fillProviderTemplate", () => fillProviderTemplate);
  __export(exports, "parseProviderReply", () => parseProviderReply);
  __export(exports, "matchProviderRows", () => matchProviderRows);
  __export(exports, "globalProviderRows", () => globalProviderRows);
const { pageKey } = __require("packages/core/src/pageText.ts");
                                                  

                                                                                                                       

                                                                                               

                                                                           

const PROVIDER_LIMITS = {
  title: 120,
  subtitle: 160,
  url: 4096,
  iconBytes: 16_384,
  rowsPerProvider: 20,
  rowsPerGlobalSection: 3,
  globalRows: 6,
  keyword: 32,
  providerTitle: 60,
}         ;

const HIDDEN = "\\u0000-\\u001f\\u007f-\\u009f\\u00ad\\u061c\\u200b-\\u200f\\u2028-\\u202e\\u2060-\\u206f\\ufeff\\ufff9-\\ufffb";
const HIDDEN_CHARACTERS = new RegExp(`[${HIDDEN}]`, "g");
const UNSAFE_IN_URL = new RegExp(`[\\s${HIDDEN}]`);
const WEB_URL = /^https?:\/\/([^/?#]+)(?:[/?#].*)?$/i;
const AUTHORITY = /^(?:\[[0-9a-f:.]+\]|[^:@\[\]]+)(?::\d{1,5})?$/i;
const IMAGE_DATA_URL = /^data:image\/(?:png|jpeg|gif|webp|x-icon|vnd\.microsoft\.icon);base64,[a-z0-9+/]+={0,2}$/i;

function providerText(value         , max        )         {
  if (typeof value !== "string") return "";
  const text = value.replace(HIDDEN_CHARACTERS, " ").replace(/\s+/g, " ").trim();
  if (text.length <= max) return text;
  return `${Array.from(text).slice(0, max - 1).join("").trimEnd()}…`;
}

function providerUrl(value         )                {
  if (typeof value !== "string") return null;
  const url = value.trim();
  if (!url || url.length > PROVIDER_LIMITS.url || UNSAFE_IN_URL.test(url)) return null;
  const authority = WEB_URL.exec(url)?.[1];
  return authority && AUTHORITY.test(authority) ? url : null;
}

function providerIcon(value         )                {
  if (typeof value !== "string" || !value) return null;
  if (/^data:/i.test(value)) return value.length <= PROVIDER_LIMITS.iconBytes && IMAGE_DATA_URL.test(value) ? value : null;
  return /^https?:\/\//i.test(value) ? providerUrl(value) : null;
}

function safeProviderRows(section                               , rows         , limit         = PROVIDER_LIMITS.rowsPerProvider)                       {
  if (!Array.isArray(rows)) return [];
  const out                       = [];
  const seen = new Set        ();
  const providerTitle = providerText(section.title, PROVIDER_LIMITS.providerTitle);
  for (const row of rows) {
    if (out.length >= limit) break;
    if (!row || typeof row !== "object") continue;
    const r = row                           ;
    const url = providerUrl(r.url);
    if (!url) continue;
    const key = pageKey(url);
    if (seen.has(key)) continue;
    seen.add(key);
    const title = providerText(r.title, PROVIDER_LIMITS.title) || url.slice(0, PROVIDER_LIMITS.title);
    const subtitle = providerText(r.subtitle, PROVIDER_LIMITS.subtitle);
    out.push({
      kind: "provider",
      providerId: section.id,
      provider: providerTitle,
      title,
      url,
      icon: providerIcon(r.icon),
      ...(subtitle ? { subtitle } : {}),
    });
  }
  return out;
}

function fillProviderTemplate(template        , query        )                {
  const q = query.trim();
  if (!q) return null;
  return providerUrl(template.split("{query}").join(encodeURIComponent(q)));
}

function parseProviderReply(body         , template         )                     {
  if (!Array.isArray(body)) return [];
  if (typeof body[0] === "string" && Array.isArray(body[1])) {
    const texts = body[1]             ;
    const details = Array.isArray(body[2]) ? (body[2]             ) : [];
    const urls = Array.isArray(body[3]) ? (body[3]             ) : [];
    const rows                     = [];
    texts.forEach((text, i) => {
      if (typeof text !== "string" || !text.trim()) return;
      const url = typeof urls[i] === "string" && urls[i] ? (urls[i]          ) : template ? fillProviderTemplate(template, text) : null;
      if (!url) return;
      const subtitle = details[i];
      rows.push({ title: text, url, ...(typeof subtitle === "string" && subtitle ? { subtitle } : {}) });
    });
    return rows;
  }
  return body.filter((row)                          => !!row && typeof row === "object" && !Array.isArray(row))                      ;
}

function matchProviderRows(rows                             , text        )                     {
  const tokens = text.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (!tokens.length) return [...rows];
  const scored                                                         = [];
  rows.forEach((row, at) => {
    const title = (row.title ?? "").toLowerCase();
    const haystack = `${title} ${(row.subtitle ?? "").toLowerCase()} ${(row.url ?? "").toLowerCase()}`;
    if (!tokens.every((t) => haystack.includes(t))) return;
    const first = tokens[0] ;
    const score = title.startsWith(first) ? 3 : new RegExp(`(^|[^a-z0-9])${first.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`).test(title) ? 2 : 1;
    scored.push({ row, score, at });
  });
  return scored.sort((a, b) => b.score - a.score || a.at - b.at).map((x) => x.row);
}

function globalProviderRows(sections                            , shown                       )                       {
  const taken = new Set        ();
  for (const s of shown) if ("url" in s && s.kind !== "search") taken.add(pageKey(s.url));
  const out                       = [];
  for (const section of sections) {
    let inSection = 0;
    for (const row of safeProviderRows(section, section.rows)) {
      if (out.length >= PROVIDER_LIMITS.globalRows || inSection >= PROVIDER_LIMITS.rowsPerGlobalSection) break;
      const key = pageKey(row.url);
      if (taken.has(key)) continue;
      taken.add(key);
      out.push(row);
      inSection++;
    }
  }
  return out;
}

});
__define("packages/core/src/pageText.ts", function (exports, __require) {
  __export(exports, "displayUrl", () => displayUrl);
  __export(exports, "documentKey", () => documentKey);
  __export(exports, "routeOf", () => routeOf);
  __export(exports, "pageKey", () => pageKey);
  __export(exports, "withRootSlash", () => withRootSlash);
  __export(exports, "pageTexts", () => pageTexts);
  __export(exports, "logVisits", () => logVisits);
  __export(exports, "shownWordsOf", () => shownWordsOf);
  __export(exports, "pageText", () => pageText);
  __export(exports, "tabPageText", () => tabPageText);
  __export(exports, "hostOfPage", () => hostOfPage);
  __export(exports, "hostPart", () => hostPart);
  __export(exports, "hostLowerOfPage", () => hostLowerOfPage);
  __export(exports, "originOfPage", () => originOfPage);
const { hostOf, urlForDisplay } = __require("packages/core/src/omnibox.ts");
                                                        

function displayUrl(url        )         {
  return urlForDisplay(url).replace(/\/$/, "");
}

const documentKey = (url        ) => {
  const at = url.indexOf("#");
  return (at < 0 ? url : url.slice(0, at)).replace(/\/$/, "");
};

const routeOf = (url        ) => {
  const at = url.indexOf("#");
  return at >= 0 && (url.startsWith("#/", at) || url.startsWith("#!/", at)) ? url.slice(at) : "";
};

const pageKey = (url        ) => documentKey(url) + routeOf(url);

const withRootSlash = (url        ) => url.replace(/^(https?:\/\/[^/?#]*)(?=[?#]|$)/i, "$1/");

                        
              
              
                    
                
                         
                     
                     
                     
                      
                       
                
                         
                     
  

const pageTexts = new WeakMap                  ();

const logVisitsOf           = [];
const logVisits = (visits        ) => (visits >= 0 && visits < 1024 && (visits | 0) === visits ? (logVisitsOf[visits] ??= Math.log2(1 + visits) * 8) : Math.log2(1 + visits) * 8);

const NOT_WORD = /[^a-z0-9]+/g;
const PLAIN_WORDS = /^[a-z0-9]+(?: [a-z0-9]+)*$/;
const wordsOf = (lower        ) => (PLAIN_WORDS.test(lower) ? ` ${lower}` : ` ${lower}`.replace(NOT_WORD, " "));
const shownWordsOf = (t          ) => (t.shownWords ??= wordsOf(t.shownLower));

const MAX_INDEXED_SHOWN = 2048;
const MAX_INDEXED_TITLE = 512;

function clipIndexed(text        , max        )         {
  if (text.length <= max) return text;
  const last = text.charCodeAt(max - 1);
  return text.slice(0, last >= 0xd800 && last <= 0xdbff ? max - 1 : max);
}

function pageText(row                                )           {
  let text = pageTexts.get(row);
  if (!text) {
    const rawShown = displayUrl(row.url);
    const shownClipped = rawShown.length > MAX_INDEXED_SHOWN;
    const shown = shownClipped ? clipIndexed(rawShown, MAX_INDEXED_SHOWN) : rawShown;
    const shownLower = shown.toLowerCase();
    const titleLower = clipIndexed(row.title, MAX_INDEXED_TITLE).toLowerCase();
    const document = documentKey(row.url);
    const route = routeOf(row.url);
    text = { url: row.url, key: document + route, shown, shownLower, titleLower, titleWords: wordsOf(titleLower) };
    if (shownClipped) text.shownClipped = true;
    if (route) text.document = document;
    pageTexts.set(row, text);
  }
  return text;
}

const renamedTexts = new WeakMap                                                          ();

function tabPageText(row                                                                         , listed           )           {
  const text = pageText(row);
  if (!row.customTitle) return text;
  const kept = renamedTexts.get(row);
  if (kept && kept.listed === listed) return kept.text;
  const titles = [row.customTitle.toLowerCase(), text.titleLower];
  if (listed && listed.titleLower !== text.titleLower) titles.push(listed.titleLower);
  const titleLower = titles.join("\n");
  const renamed = { ...(listed ?? text), titleLower, titleWords: wordsOf(titleLower) };
  renamedTexts.set(row, { listed, text: renamed });
  return renamed;
}

const hostOfPage = (t          ) => (t.host ??= hostOf(t.url));
const hostPart = (shown        ) => /^[^/?#]*/.exec(shown) [0];
const hostLowerOfPage = (t          ) => (t.hostLower ??= hostPart(t.shownLower));
const originOfPage = (t          ) => (t.origin === undefined ? (t.origin = /^https?:\/\/[^/?#]+/i.exec(t.url)?.[0] ?? null) : t.origin);

});
__define("packages/core/src/providerNetwork.ts", function (exports, __require) {
  __export(exports, "isPublicHost", () => isPublicHost);
  __export(exports, "remoteRequestAllowed", () => remoteRequestAllowed);
  __export(exports, "sha256Hex", () => sha256Hex);
  __export(exports, "providerApprovalKey", () => providerApprovalKey);
const { providerUrl } = __require("packages/core/src/providerRows.ts");

const LOOPBACK_TEST_HOST = "127.0.0.1";
const PRIVATE_SUFFIXES = /\.(?:localhost|local|internal|lan|home\.arpa|test|invalid|onion)$/i;
const DNS_NAME = /^(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z](?:[a-z0-9-]{0,61}[a-z0-9])?\.?$/;
const AUTHORITY = /^([a-z]+):\/\/([^/?#]*)(?:[/?#]|$)/i;

function isPublicHost(host        )          {
  const h = host.toLowerCase();
  if (!DNS_NAME.test(h)) return false;
  const bare = h.replace(/\.$/, "");
  return bare !== "localhost" && !PRIVATE_SUFFIXES.test(bare);
}

function plainAuthority(url        )                                          {
  if (/[\u0000-\u0020\u007f\\]/.test(url)) return null;
  const found = AUTHORITY.exec(url);
  if (!found) return null;
  const scheme = found[1] .toLowerCase();
  const authority = found[2] ;
  if (authority.includes("@") || authority.includes("%") || authority.startsWith("[")) return null;
  const colon = authority.indexOf(":");
  const host = colon < 0 ? authority : authority.slice(0, colon);
  if (colon >= 0) {
    const port = authority.slice(colon + 1);
    if (!/^[1-9]\d{0,4}$/.test(port) || Number(port) > 65535 || port === (scheme === "https" ? "443" : "80")) return null;
  }
  return { scheme, host };
}

function remoteRequestAllowed(url        , { allowLoopback = false }                              = {})          {
  if (!providerUrl(url)) return false;
  const parts = plainAuthority(url);
  if (!parts) return false;
  if (parts.scheme === "https" && isPublicHost(parts.host)) return true;
  return allowLoopback && parts.host === LOOPBACK_TEST_HOST;
}

function canonical(value         )         {
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (value && typeof value === "object")
    return `{${Object.keys(value)
      .sort()
      .filter((k) => (value                           )[k] !== undefined)
      .map((k) => `${JSON.stringify(k)}:${canonical((value                           )[k])}`)
      .join(",")}}`;
  return JSON.stringify(value) ?? "null";
}

const K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
  0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
  0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
  0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

function utf8(text        )           {
  const out           = [];
  for (const ch of text) {
    let c = ch.codePointAt(0) ;
    if (c >= 0xd800 && c <= 0xdfff) c = 0xfffd;
    if (c < 0x80) out.push(c);
    else if (c < 0x800) out.push(0xc0 | (c >> 6), 0x80 | (c & 63));
    else if (c < 0x10000) out.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
    else out.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 63), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
  }
  return out;
}

function sha256Hex(text        )         {
  const bytes = utf8(text);
  const bits = bytes.length * 8;
  bytes.push(0x80);
  while (bytes.length % 64 !== 56) bytes.push(0);
  for (let i = 7; i >= 0; i--) bytes.push(i >= 4 ? 0 : (bits >>> (i * 8)) & 255);
  const h = new Uint32Array([0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]);
  const w = new Uint32Array(64);
  const rotr = (x        , n        ) => (x >>> n) | (x << (32 - n));
  for (let at = 0; at < bytes.length; at += 64) {
    for (let i = 0; i < 16; i++) w[i] = (bytes[at + i * 4]  << 24) | (bytes[at + i * 4 + 1]  << 16) | (bytes[at + i * 4 + 2]  << 8) | bytes[at + i * 4 + 3] ;
    for (let i = 16; i < 64; i++) {
      const s0 = rotr(w[i - 15] , 7) ^ rotr(w[i - 15] , 18) ^ (w[i - 15]  >>> 3);
      const s1 = rotr(w[i - 2] , 17) ^ rotr(w[i - 2] , 19) ^ (w[i - 2]  >>> 10);
      w[i] = w[i - 16]  + s0 + w[i - 7]  + s1;
    }
    let [a, b, c, d, e, f, g, k] = [h[0] , h[1] , h[2] , h[3] , h[4] , h[5] , h[6] , h[7] ];
    for (let i = 0; i < 64; i++) {
      const t1 = (k + (rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25)) + ((e & f) ^ (~e & g)) + K[i]  + w[i] ) >>> 0;
      const t2 = ((rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) >>> 0;
      [k, g, f, e, d, c, b, a] = [g, f, e, (d + t1) >>> 0, c, b, a, (t1 + t2) >>> 0];
    }
    [a, b, c, d, e, f, g, k].forEach((v, i) => (h[i] = h[i]  + v));
  }
  return Array.from(h, (v) => v.toString(16).padStart(8, "0")).join("");
}

const providerApprovalKey = (definition         ) => `omnibox-provider:${sha256Hex(canonical(definition))}`;

});
__define("packages/core/src/quickCreate.ts", function (exports, __require) {
  __export(exports, "matchQuickCreate", () => matchQuickCreate);
                    
             
                
              
                             
               
  

const QUICK_CREATE                         = [
  { id: "doc", title: "New Google Doc", url: "https://docs.new", aliases: ["doc", "docs", "document", "google doc", "gdoc"], site: "docs.google.com" },
  { id: "sheet", title: "New Google Sheet", url: "https://sheets.new", aliases: ["sheet", "sheets", "spreadsheet", "google sheet"], site: "sheets.google.com" },
  { id: "slides", title: "New Google Slides", url: "https://slides.new", aliases: ["slides", "slide", "presentation", "deck", "google slides"], site: "slides.google.com" },
  { id: "form", title: "New Google Form", url: "https://forms.new", aliases: ["form", "forms", "survey", "google form"], site: "forms.google.com" },
  { id: "meeting", title: "New Google Calendar Event", url: "https://meeting.new", aliases: ["meeting", "event", "calendar", "invite"], site: "calendar.google.com" },
  { id: "meet", title: "New Google Meet", url: "https://meet.new", aliases: ["meet", "call", "video call", "google meet"], site: "meet.google.com" },
  { id: "notion", title: "New Notion Page", url: "https://notion.new", aliases: ["notion", "note", "page", "notion page"], site: "notion.so" },
  { id: "linear", title: "New Linear Issue", url: "https://linear.new", aliases: ["linear", "issue", "ticket", "linear issue"], site: "linear.app" },
  { id: "jira", title: "New Jira Issue", url: "https://jira.new", aliases: ["jira", "ticket", "issue", "jira issue"], site: "atlassian.com" },
  { id: "confluence", title: "New Confluence Page", url: "https://confluence.new", aliases: ["wiki", "confluence", "confluence page"], site: "atlassian.com" },
  { id: "gist", title: "New GitHub Gist", url: "https://gist.new", aliases: ["gist", "snippet", "github gist"], site: "github.com" },
  { id: "repo", title: "New GitHub Repository", url: "https://repo.new", aliases: ["repo", "repository", "github repo"], site: "github.com" },
  { id: "figma", title: "New Figma Design", url: "https://figma.new", aliases: ["figma", "design", "figma design"], site: "figma.com" },
  { id: "figjam", title: "New FigJam Board", url: "https://figjam.new", aliases: ["figjam", "whiteboard", "board"], site: "figma.com" },
  { id: "word", title: "New Word Document", url: "https://word.new", aliases: ["word", "word document"], site: "word.cloud.microsoft" },
  { id: "excel", title: "New Excel Workbook", url: "https://excel.new", aliases: ["excel", "workbook"], site: "excel.cloud.microsoft" },
  { id: "powerpoint", title: "New PowerPoint Presentation", url: "https://powerpoint.new", aliases: ["powerpoint", "ppt"], site: "powerpoint.cloud.microsoft" },
];

function matchQuickCreate(query        , limit = 3)                {
  const m = /^(?:new|create)(\s+(.*))?$/i.exec(query.trimStart());
  if (!m || !m[1]) return [];
  const rest = (m[2] ?? "").trim().toLowerCase().replace(/\s+/g, " ");
  if (!rest) return QUICK_CREATE.slice(0, limit);
  const rank = (c             ) => (c.aliases.includes(rest) ? 0 : c.aliases.some((a) => a.startsWith(rest)) ? 1 : Infinity);
  return QUICK_CREATE.map((c, order) => ({ c, r: rank(c), order }))
    .filter((x) => x.r !== Infinity)
    .sort((a, b) => a.r - b.r || a.order - b.order)
    .slice(0, limit)
    .map((x) => x.c);
}

});
__define("packages/core/src/secret.ts", function (exports, __require) {
  __export(exports, "SECRET_KINDS", () => SECRET_KINDS);
  __export(exports, "REDACTED_SECRET", () => REDACTED_SECRET);
  __export(exports, "SecretEscapeError", () => SecretEscapeError);
  __export(exports, "Secret", () => Secret);
  __export(exports, "asSecret", () => asSecret);
  __export(exports, "isSecret", () => isSecret);
  __export(exports, "reveal", () => reveal);
  __export(exports, "sameSecret", () => sameSecret);
  __export(exports, "noteSecretEscape", () => noteSecretEscape);
  __export(exports, "setSecretEscapeMode", () => setSecretEscapeMode);
  __export(exports, "onSecretEscape", () => onSecretEscape);
  __export(exports, "secretsDropped", () => secretsDropped);
  __export(exports, "withoutSecrets", () => withoutSecrets);
const SECRET_KINDS = ["password", "oauthToken", "oauthClientSecret", "apiToken", "pluginSecret", "syncPhrase", "devtoolsToken"]         ;

                                                       

                                                                              

                                         

const REDACTED_SECRET = "<secret>";

const plaintext = new WeakMap                ();
const kinds = new WeakMap                    ();
const listeners = new Set                                                 ();
let mode                   = "drop";
let dropped = 0;

class SecretEscapeError extends Error {
           where              ;
           kind            ;

  constructor(where              , kind            ) {
    super(`A ${kind} secret reached a ${where} sink`);
    this.name = "SecretEscapeError";
    this.where = where;
    this.kind = kind;
  }
}

class Secret                                    {
                   secretKind    ;

          constructor() {
    void this.secretKind;
  }

  get kind()    {
    return kinds.get(this)     ;
  }

  toJSON()            {
    noteSecretEscape("json", this);
    return undefined;
  }

  toString()         {
    noteSecretEscape("text", this);
    return REDACTED_SECRET;
  }

  valueOf()         {
    return this.toString();
  }
}

Object.defineProperty(Secret.prototype, Symbol.toPrimitive, { value: Secret.prototype.toString });
Object.defineProperty(Secret.prototype, Symbol.for("nodejs.util.inspect.custom"), { value: () => `Secret(${REDACTED_SECRET})` });

function asSecret                      (kind   , value        )            {
  if (typeof value !== "string") throw new TypeError("A secret is text");
  if (!SECRET_KINDS.includes(kind)) throw new TypeError("Unknown secret kind");
  const box = Object.create(Secret.prototype)             ;
  plaintext.set(box, value);
  kinds.set(box, kind);
  Object.freeze(box);
  return box;
}

const isSecret = (value         )                  => typeof value === "object" && value !== null && plaintext.has(value);

function reveal(secret        )         {
  const value = plaintext.get(secret);
  if (value === undefined) throw new TypeError("Not a secret");
  return value;
}

const sameSecret = (a                           , b                           )          =>
  !!a && !!b && (a === b || (a.kind === b.kind && reveal(a) === reveal(b)));

function noteSecretEscape(where              , secret        )       {
  const kind = kinds.get(secret) ?? "password";
  if (mode === "throw") throw new SecretEscapeError(where, kind);
  dropped++;
  for (const listener of listeners) {
    try {
      listener(where, kind);
    } catch {}
  }
}

function setSecretEscapeMode(next                  )                   {
  const previous = mode;
  mode = next;
  return previous;
}

function onSecretEscape(listener                                                 )             {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

const secretsDropped = () => dropped;

const isPlain = (value        ) => {
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
};

const scrubbable = (value        ) => Array.isArray(value) || isPlain(value) || value instanceof Map || value instanceof Set || value instanceof Error;

function holdsSecret(value         , seen                 )          {
  if (isSecret(value)) return true;
  if (!value || typeof value !== "object" || seen.has(value) || !scrubbable(value)) return false;
  seen.add(value);
  if (value instanceof Map) {
    for (const [key, item] of value) if (holdsSecret(key, seen) || holdsSecret(item, seen)) return true;
    return false;
  }
  if (value instanceof Set || Array.isArray(value)) {
    for (const item of value) if (holdsSecret(item, seen)) return true;
    return false;
  }
  for (const key of Reflect.ownKeys(value)) {
    const field = Object.getOwnPropertyDescriptor(value, key);
    if (!field || !("value" in field || field.enumerable)) continue;
    if (holdsSecret("value" in field ? field.value : Reflect.get(value, key), seen)) return true;
  }
  return false;
}

function scrub(value         , where              , copies                          )          {
  if (isSecret(value)) {
    noteSecretEscape(where, value);
    return undefined;
  }
  if (!value || typeof value !== "object" || !scrubbable(value)) return value;
  if (copies.has(value)) return copies.get(value);
  if (value instanceof Map) {
    const out = new Map();
    copies.set(value, out);
    for (const [key, item] of value) {
      const keptKey = scrub(key, where, copies);
      const kept = scrub(item, where, copies);
      if (!isSecret(key) && !isSecret(item)) out.set(keptKey, kept);
    }
    return out;
  }
  if (value instanceof Set) {
    const out = new Set();
    copies.set(value, out);
    for (const item of value) {
      const kept = scrub(item, where, copies);
      if (!isSecret(item)) out.add(kept);
    }
    return out;
  }
  if (Array.isArray(value)) {
    const out            = [];
    copies.set(value, out);
    for (const item of value) out.push(scrub(item, where, copies));
    return out;
  }
  const out = Object.create(Object.getPrototypeOf(value))                                ;
  copies.set(value, out);
  for (const key of Reflect.ownKeys(value)) {
    const field = Object.getOwnPropertyDescriptor(value, key);
    if (!field) continue;
    const data = "value" in field;
    if (!data && !field.enumerable) {
      Object.defineProperty(out, key, field);
      continue;
    }
    const item = data ? field.value : Reflect.get(value, key);
    if (isSecret(item)) {
      noteSecretEscape(where, item);
      continue;
    }
    const kept = scrub(item, where, copies);
    Object.defineProperty(out, key, data ? { ...field, value: kept } : { value: kept, writable: true, enumerable: true, configurable: true });
  }
  return out;
}

function withoutSecrets   (value   , where              )    {
  if (!holdsSecret(value, new WeakSet())) return value;
  return scrub(value, where, new WeakMap())     ;
}

                                               
                                           

                                                  
                       
           
                             
             
                        
              
                                                 
                 
                                             
                                                    
                              
                                                                                                  
                      
                       
                      

                                                                       

});
__define("packages/core/src/siteSearch.ts", function (exports, __require) {
  __export(exports, "MAX_CUSTOM_SITE_SEARCHES", () => MAX_CUSTOM_SITE_SEARCHES);
  __export(exports, "MAX_SITE_SEARCH_ID", () => MAX_SITE_SEARCH_ID);
  __export(exports, "MAX_SITE_SEARCH_NAME", () => MAX_SITE_SEARCH_NAME);
  __export(exports, "MAX_SITE_SEARCH_KEYWORD", () => MAX_SITE_SEARCH_KEYWORD);
  __export(exports, "MAX_SITE_SEARCH_URL", () => MAX_SITE_SEARCH_URL);
  __export(exports, "MAX_BRAND_COLOR_INPUT", () => MAX_BRAND_COLOR_INPUT);
  __export(exports, "customSiteSearchFrom", () => customSiteSearchFrom);
  __export(exports, "customSiteSearchesFrom", () => customSiteSearchesFrom);
  __export(exports, "withoutEngineShortcuts", () => withoutEngineShortcuts);
  __export(exports, "validateSiteSearch", () => validateSiteSearch);
  __export(exports, "makeCustomSiteSearch", () => makeCustomSiteSearch);
  __export(exports, "providerScope", () => providerScope);
  __export(exports, "findScope", () => findScope);
  __export(exports, "scopedSearchUrl", () => scopedSearchUrl);
  __export(exports, "offeredSiteSearch", () => offeredSiteSearch);
  __export(exports, "keywordBySpace", () => keywordBySpace);
  __export(exports, "asksForBackspace", () => asksForBackspace);
  __export(exports, "siteSearchKey", () => siteSearchKey);
const { BUILT_IN_ENGINES, engineHost, normalizeBrandColor, searchTemplateError, searchUrl, validSearchTemplate, validateBrandColor } = __require("packages/core/src/engines.ts");
const { hostOf, searchUrlFor } = __require("packages/core/src/omnibox.ts");

                                                                                       

                                
             
               
                  
              
                      
  

const MAX_CUSTOM_SITE_SEARCHES = 100;
const MAX_SITE_SEARCH_ID = 64;
const MAX_SITE_SEARCH_NAME = 64;
const MAX_SITE_SEARCH_KEYWORD = 64;
const MAX_SITE_SEARCH_URL = 2048;
const MAX_BRAND_COLOR_INPUT = 16;

const tooLong = (text        , max        ) => [...text].length > max;

function keywordKey(keyword        )         {
  return normalize(keyword) || keyword.trim().toLowerCase();
}

function builtInShortcut(keyword        )          {
  const key = keywordKey(keyword);
  return (
    BUILT_IN_ENGINES.some((e) => keywordKey(e.keyword) === key || keywordKey(engineHost(e)) === key) ||
    POPULAR_SITE_SEARCHES.some((s) => s.host === key || (s.keyword !== undefined && keywordKey(s.keyword) === key))
  );
}

function shortcutError(keyword        )                {
  if (!keyword) return "Enter a shortcut.";
  if (/\s/.test(keyword)) return "The shortcut can't contain spaces.";
  if (keyword.startsWith("!")) return "The shortcut can't start with !, which runs a bang.";
  if (tooLong(keyword, MAX_SITE_SEARCH_KEYWORD)) return `Keep the shortcut under ${MAX_SITE_SEARCH_KEYWORD} characters.`;
  if (builtInShortcut(keyword)) return `“${keyword}” is already a built-in search shortcut.`;
  return null;
}

function customSiteSearchFrom(raw         )                          {
  if (!raw || typeof raw !== "object") return null;
  const { id, name, keyword, url, brandColor } = raw                           ;
  if (typeof id !== "string" || typeof name !== "string" || typeof keyword !== "string" || typeof url !== "string") return null;
  const site = { id: id.trim(), name: name.trim(), keyword: keyword.trim().toLowerCase(), url: url.trim() };
  if (
    !site.id ||
    tooLong(site.id, MAX_SITE_SEARCH_ID) ||
    !site.name ||
    tooLong(site.name, MAX_SITE_SEARCH_NAME) ||
    shortcutError(site.keyword) ||
    tooLong(site.url, MAX_SITE_SEARCH_URL) ||
    !validSearchTemplate(site.url)
  ) {
    return null;
  }
  const normalized = typeof brandColor === "string" && !tooLong(brandColor, MAX_BRAND_COLOR_INPUT) ? normalizeBrandColor(brandColor) : undefined;
  return normalized ? { ...site, brandColor: normalized } : site;
}

function customSiteSearchesFrom(raw         )                     {
  if (!Array.isArray(raw)) return [];
  const ids = new Set        ();
  const keywords = new Set        ();
  const out                     = [];
  for (const entry of raw) {
    if (out.length >= MAX_CUSTOM_SITE_SEARCHES) break;
    const site = customSiteSearchFrom(entry);
    if (!site) continue;
    const key = keywordKey(site.keyword);
    if (ids.has(site.id) || keywords.has(key)) continue;
    ids.add(site.id);
    keywords.add(key);
    out.push(site);
  }
  return out;
}

function withoutEngineShortcuts(sites                             , engines                                          )                     {
  const taken = new Set(engines.map((e) => keywordKey(e.keyword)));
  return sites.filter((s) => !taken.has(keywordKey(s.keyword)));
}

function validateSiteSearch(
  input             ,
  sites                             ,
  engines                         ,
  ignoreId         ,
)                {
  const name = input.name.trim();
  const keyword = input.keyword.trim().toLowerCase();
  const url = input.url.trim();
  if (ignoreId === undefined && sites.length >= MAX_CUSTOM_SITE_SEARCHES) return `You can add up to ${MAX_CUSTOM_SITE_SEARCHES} site searches.`;
  if (!name) return "Enter a name.";
  if (tooLong(name, MAX_SITE_SEARCH_NAME)) return `Keep the name under ${MAX_SITE_SEARCH_NAME} characters.`;
  const keywordError = shortcutError(keyword);
  if (keywordError) return keywordError;
  if (tooLong(url, MAX_SITE_SEARCH_URL)) return `Keep the URL under ${MAX_SITE_SEARCH_URL} characters.`;
  const templateError = searchTemplateError(url);
  if (templateError) return templateError;
  if (input.brandColor !== undefined && tooLong(input.brandColor.trim(), MAX_BRAND_COLOR_INPUT)) return "Enter a hex colour like #D97757.";
  const colorError = validateBrandColor(input.brandColor);
  if (colorError) return colorError;
  const key = keywordKey(keyword);
  if (sites.some((s) => s.id !== ignoreId && keywordKey(s.keyword) === key)) {
    return `“${keyword}” is already used by another site search.`;
  }
  if (engines.some((e) => keywordKey(e.keyword) === key)) {
    return `“${keyword}” is already used by another search engine.`;
  }
  return null;
}

function makeCustomSiteSearch(input             , id        )                   {
  const brandColor = normalizeBrandColor(input.brandColor);
  const base                   = { id, name: input.name.trim(), keyword: input.keyword.trim().toLowerCase(), url: input.url.trim() };
  return brandColor ? { ...base, brandColor } : base;
}

const POPULAR_SITE_SEARCHES                        = [
  { host: "youtube.com", name: "YouTube", url: "https://www.youtube.com/results?search_query=%s" },
  { host: "wikipedia.org", name: "Wikipedia", url: "https://en.wikipedia.org/w/index.php?search=%s" },
  { host: "github.com", name: "GitHub", url: "https://github.com/search?q=%s" },
  { host: "amazon.com", name: "Amazon", url: "https://www.amazon.com/s?k=%s" },
  { host: "reddit.com", name: "Reddit", url: "https://www.reddit.com/search/?q=%s" },
  { host: "x.com", name: "X", url: "https://x.com/search?q=%s" },
  { host: "twitter.com", name: "X", url: "https://x.com/search?q=%s" },
  { host: "stackoverflow.com", name: "Stack Overflow", url: "https://stackoverflow.com/search?q=%s" },
  { host: "npmjs.com", name: "npm", url: "https://www.npmjs.com/search?q=%s" },
  { host: "maps.google.com", name: "Google Maps", url: "https://www.google.com/maps/search/%s", keyword: "maps" },
  { host: "drive.google.com", name: "Google Drive", url: "https://drive.google.com/drive/search?q=%s", keyword: "drive" },
  { host: "mail.google.com", name: "Gmail", url: "https://mail.google.com/mail/u/0/#search/%s", keyword: "gmail" },
  { host: "imdb.com", name: "IMDb", url: "https://www.imdb.com/find/?q=%s" },
  { host: "open.spotify.com", name: "Spotify", url: "https://open.spotify.com/search/%s" },
  { host: "linkedin.com", name: "LinkedIn", url: "https://www.linkedin.com/search/results/all/?keywords=%s" },
  { host: "ebay.com", name: "eBay", url: "https://www.ebay.com/sch/i.html?_nkw=%s" },
  { host: "pinterest.com", name: "Pinterest", url: "https://www.pinterest.com/search/pins/?q=%s" },
  { host: "news.ycombinator.com", name: "Hacker News", url: "https://hn.algolia.com/?q=%s" },
  { host: "developer.mozilla.org", name: "MDN", url: "https://developer.mozilla.org/en-US/search?q=%s" },
  { host: "figma.com", name: "Figma", url: "https://www.figma.com/files/search?q=%s" },
  { host: "notion.so", name: "Notion", url: "https://www.notion.so/search?q=%s" },
  { host: "apps.apple.com", name: "App Store", url: "https://www.apple.com/us/search/%s?src=serp" },
  { host: "translate.google.com", name: "Google Translate", url: "https://translate.google.com/?text=%s", keyword: "translate" },
];

                           
                                                   
               
               
              
                    
                      
                      
  

                                                                                                          

                     
                                   
                                            
                                
                            
                                         
  

function providerScope(text        , providers                             = [])                     {
  if (!providers.length) return null;
  const t = text.trim().toLowerCase();
  if (!t || /\s/.test(t)) return null;
  const p = providers.find((x) => x.keyword.toLowerCase() === t);
  return p ? { kind: "provider", name: p.title, host: p.host ?? "", url: p.url ?? "", providerId: p.id } : null;
}

function normalize(text        )         {
  return text.trim().toLowerCase().replace(/^[a-z]+:\/\//, "").replace(/^www\./, "").replace(/\/$/, "");
}

function siteLabel(host        )         {
  const parts = host.split(".");
  return parts.length >= 2 ? parts[parts.length - 2]  : host;
}

function customSiteScope(s                  )              {
  const brandColor = normalizeBrandColor(s.brandColor);
  const scope              = { kind: "site", name: s.name, host: engineHost(s), url: s.url };
  return brandColor ? { ...scope, brandColor } : scope;
}

function findExactCustomScope(text        , engines                         , customSites                             )                     {
  const exact = text.trim().toLowerCase();
  if (!exact) return null;
  const exactSite = customSites.find((s) => s.keyword.trim().toLowerCase() === exact);
  if (exactSite) return customSiteScope(exactSite);
  const exactEngine = engines.find((e) => e.custom && e.keyword.trim().toLowerCase() === exact);
  return exactEngine ? engineScope(exactEngine) : null;
}

function findCustomKeywordScope(
  text        ,
  normalized        ,
  engines                         ,
  customSites                             ,
)                     {
  const exactScope = findExactCustomScope(text, engines, customSites);
  if (exactScope) return exactScope;
  if (!normalized) return null;
  const normSite = customSites.find((s) => normalize(s.keyword) === normalized);
  if (normSite) return customSiteScope(normSite);
  const normEngine = engines.find((e) => e.custom && normalize(e.keyword) === normalized);
  return normEngine ? engineScope(normEngine) : null;
}

function findCustomHostScope(
  host        ,
  engines                         ,
  customSites                             ,
)                     {
  const site = customSites.find((s) => {
    const sHost = engineHost(s);
    return Boolean(sHost) && sHost === host;
  });
  if (site) return customSiteScope(site);
  const engine = engines.find((e) => {
    if (!e.custom) return false;
    const eHost = engineHost(e);
    return Boolean(eHost) && eHost === host;
  });
  return engine ? engineScope(engine) : null;
}

function findCustomLabelScope(
  t        ,
  host        ,
  engines                         ,
  customSites                             ,
)                     {
  if (t !== host || t.length < 3) return null;
  const site = customSites.find((s) => {
    const sHost = engineHost(s);
    return sHost.split(".").length === 2 && siteLabel(sHost) === t;
  });
  if (site) return customSiteScope(site);
  const engine = engines.find((e) => {
    if (!e.custom) return false;
    const eHost = engineHost(e);
    return eHost.split(".").length === 2 && siteLabel(eHost) === t;
  });
  return engine ? engineScope(engine) : null;
}

function findScope(text        , { engines, customSites = [], sites = POPULAR_SITE_SEARCHES, hosts = [], providers }              )                     {
  const provider = providerScope(text, providers);
  if (provider) return provider;
  if (/\s/.test(text.trim())) return null;
  const exactScope = findExactCustomScope(text, engines, customSites);
  if (exactScope) return exactScope;
  const t = normalize(text);
  if (!t) return null;
  const host = hostOf(`https://${t}`) || t;

  const customKeyword = findCustomKeywordScope(text, t, engines, customSites);
  if (customKeyword) return customKeyword;
  const customHost = findCustomHostScope(host, engines, customSites);
  if (customHost) return customHost;
  for (const e of engines) {
    if (e.custom) continue;
    const eHost = engineHost(e);
    if (e.keyword.toLowerCase() === host || eHost === host || (t.length >= 3 && t === siteLabel(eHost))) return engineScope(e);
  }
  for (const s of sites) {
    if (s.host === host || host.endsWith(`.${s.host}`) || s.keyword === t || (t === host && t.length >= 3 && s.host.split(".").length === 2 && siteLabel(s.host) === t)) {
      return { kind: "site", name: s.name, host: s.host, url: s.url };
    }
  }
  const customLabel = findCustomLabelScope(t, host, engines, customSites);
  if (customLabel) return customLabel;
  if (host.includes(".") && hosts.includes(host)) return { kind: "history", name: host, host, url: "" };
  return null;
}

function engineScope(e              )              {
  const brandColor = normalizeBrandColor(e.brandColor);
  const scope              = { kind: "engine", name: e.name, host: engineHost(e), url: e.url, engineId: e.id };
  return brandColor ? { ...scope, brandColor } : scope;
}

function scopedSearchUrl(scope             , query        , defaultEngine                           )         {
  if (scope.kind === "history") return searchUrl(defaultEngine, `site:${scope.host} ${query.trim()}`);
  if (scope.kind === "provider" && !scope.url) return searchUrl(defaultEngine, query);
  return searchUrlFor(scope.url, query);
}

function offeredSiteSearch(typed        , completion        , sources              )                     {
  const t = typed.trim();
  if (!t || /\s/.test(t)) return null;
  const provider = providerScope(typed, sources.providers);
  if (provider) return provider;
  const customKeyword = findCustomKeywordScope(typed, normalize(typed), sources.engines, sources.customSites ?? []);
  if (customKeyword) return customKeyword;
  const completed = findScope(typed + completion, sources);
  const direct = findScope(typed, sources);
  if (direct && direct.kind !== "history" && (!completed || completed.kind === "history")) return direct;
  return completed;
}

                                  
                
                     
                            
                              
                    
  

                                                                                                             

                    
                                                       
                                   
                                     

                                                        

function keywordBySpace(typed        , next        )                        {
  if (!typed.trim() || /\s$/.test(typed) || next !== `${typed} `) return null;
  return { keyword: typed, from: next };
}

function asksForBackspace(scope                    )          {
  return !!scope;
}

function siteSearchKey(key        , modifiers                        , state                    )                       {
  const { shiftKey, altKey, metaKey, ctrlKey } = modifiers;
  if (key === "Tab" && !shiftKey && !ctrlKey) {
    if (!state.scope && state.offered) return { kind: "enter", scope: state.offered, from: state.typed + state.completion };
    if (state.completion) return { kind: "accept", text: state.typed + state.completion };
    return null;
  }
  const plain = !shiftKey && !altKey && !metaKey && !ctrlKey;
  if (key === "Backspace" && plain && state.scope) return { kind: "leave", text: state.scopeFrom };
  return null;
}

});
__define("packages/core/src/suggest.ts", function (exports, __require) {
  __export(exports, "buildSuggestions", () => buildSuggestions);
  __export(exports, "displayUrl", () => __require("packages/core/src/pageText.ts")["displayUrl"]);
  __export(exports, "pageKey", () => __require("packages/core/src/pageText.ts")["pageKey"]);
  __export(exports, "withRootSlash", () => __require("packages/core/src/pageText.ts")["withRootSlash"]);
  __export(exports, "prepareSuggestions", () => __require("packages/core/src/candidatePool.ts")["prepareSuggestions"]);
  __export(exports, "dedupeSuggestions", () => __require("packages/core/src/suggestionRows.ts")["dedupeSuggestions"]);
  __export(exports, "listsRoutesApart", () => __require("packages/core/src/suggestionRows.ts")["listsRoutesApart"]);
  __export(exports, "suggestionKey", () => __require("packages/core/src/suggestionRows.ts")["suggestionKey"]);
const { findBang } = __require("packages/core/src/bangs.ts");
const { calculate } = __require("packages/core/src/calculator.ts");
const { NO_BOOKMARKS, poolFor, savedBookmark, savedVisit, tabsOver } = __require("packages/core/src/candidatePool.ts");
const { extensionSuggestions } = __require("packages/core/src/extensionRows.ts");
const { BUILT_IN_ENGINES, searchUrl } = __require("packages/core/src/engines.ts");
const { matchActions } = __require("packages/core/src/fuzzy.ts");
const { fixupUrl, hostOf, sameAddress, searchUrlFor, spacedAddressGuess } = __require("packages/core/src/omnibox.ts");
const { leadingRows, matchScore, matchScoreWord, narrowing, parseQuery, remember, TabList, TopList } = __require("packages/core/src/pageMatch.ts");
const { documentKey, hostLowerOfPage, hostOfPage, hostPart, originOfPage, pageKey, routeOf, withRootSlash } = __require("packages/core/src/pageText.ts");
const { globalProviderRows, providerUrl, safeProviderRows } = __require("packages/core/src/providerRows.ts");
const { matchQuickCreate } = __require("packages/core/src/quickCreate.ts");
const { scopedSearchUrl } = __require("packages/core/src/siteSearch.ts");
                                                                                                                     
const { actionRow, createRow, dedupeSuggestions, Output, pageSuggestion, suggestionKey } = __require("packages/core/src/suggestionRows.ts");

                                                                                                                                    




const DAY = 86_400_000;
const lowerOrigin = (url        ) => url.replace(/^[a-z][a-z0-9+.-]*:\/\/[^/?#]*/i, (origin) => origin.toLowerCase());
const withoutFragment = (url        ) => url.replace(/#.*$/, "");
function withoutLead(listed                   , lead                   )           {
  const rest           = [];
  for (const x of listed) {
    let inLead = false;
    for (const y of lead) if (y === x) inLead = true;
    if (!inLead) rest[rest.length] = x;
  }
  return rest;
}

function buildSuggestions(raw        , source                  , options                 = {})                   {
  const { limit = 8, now = Date.now(), engine = BUILT_IN_ENGINES[0] , preference = "website", remote = [], actions = [], scope, preventInline = false } = options;
  const query = raw.trim();
  if (scope?.kind === "provider") return providerScopeSuggestions(query, scope, options.providers ?? [], limit);
  if (!query) return { items: [], completion: "" };
  const bare = query[0] === "h" || query[0] === "H" ? query.replace(/^https?:\/\/(?=\S)/i, "") : query;
  const q = bare.toLowerCase();
  const tokens = q.split(/\s+/).filter(Boolean);

  const bang = scope ? null : findBang(query, options.bangs);
  if (bang) return bangSuggestions(bang, source, options, limit);

  if (!scope && query.startsWith("?")) {
    const text = query.slice(1).trim();
    if (!text) return { items: [], completion: "" };
    const out = new Output(limit);
    out.push({ kind: "search", query: text, url: searchUrl(engine, text), engine: engine.name });
    out.push(...dedupeSuggestions(remote, text).slice(0, 4).map((t)             => ({ kind: "search", query: t, url: searchUrl(engine, t), engine: engine.name, suggested: true })));
    return { items: out.items, completion: "" };
  }

  const pool = poolFor(source.history, source.bookmarks ?? NO_BOOKMARKS);
  const tabsNow = tabsOver(pool, source.tabs, options.currentTabId);
  const { tabIds, extra, renamed } = tabsNow;
  const currentKey = options.currentUrl ? pageKey(options.currentUrl) : null;
  const via = new Map                           ();
  const tag = (s            , as                                   )             => {
    if (as) via.set(s, as);
    return s;
  };
  const known = (url        ) => {
    const key = pageKey(url);
    let c = pool.byKey.get(key) ?? extra.find((x) => x.text.key === key);
    if (!c && !routeOf(url)) {
      const document = documentKey(url);
      c = pool.byDocument.get(document) ?? extra.find((x) => x.text.document === document);
    }
    if (!c) return undefined;
    const shown = { ...c, title: c.pageTitle ?? c.title };
    const opened = withRootSlash(url);
    if (withRootSlash(c.url) === opened) return pageSuggestion(shown, null);
    const visit = savedVisit(source.history, opened);
    const bookmark = savedBookmark(source.bookmarks ?? NO_BOOKMARKS, opened);
    const lent = visit ?? bookmark ?? shown;
    const row          = { url: visit?.url ?? opened, title: lent.title, favicon: lent.favicon, visits: visit?.visits ?? 0, bookmarked: bookmark !== undefined };
    return tag(pageSuggestion(row, null), "literal");
  };
  const openTabAt = (url        )                         => {
    if (!options.switchToOpenTab) return undefined;
    const opened = withRootSlash(lowerOrigin(url));
    if (!tabIds.has(pageKey(opened))) return undefined;
    const route = routeOf(opened);
    const tab = source.tabs.find((t) => {
      if (!t.url || t.id === options.currentTabId) return false;
      const at = withRootSlash(lowerOrigin(t.url));
      return withoutFragment(at) === withoutFragment(opened) && routeOf(at) === route;
    });
    if (!tab) return undefined;
    const visit = savedVisit(source.history, opened);
    const bookmark = savedBookmark(source.bookmarks ?? NO_BOOKMARKS, opened);
    const title = tab.customTitle || visit?.title || bookmark?.title || tab.title;
    return tag(pageSuggestion({ url: opened, title, favicon: tab.favicon ?? visit?.favicon ?? bookmark?.favicon ?? null, visits: visit?.visits ?? 0, bookmarked: bookmark !== undefined }, tab.id), "open_tab");
  };

  const websiteFirst = preference === "website";
  const oneWord = tokens.length === 1;
  const noInline = preventInline || (oneWord && raw.length !== query.length && /\s$/.test(raw));
  const completes = !scope && oneWord && !noInline;
  const from = narrowing(pool, q, tokens);
  const pages = from ? from.pages : pool.list;
  const again = from !== null && from.q === q;
  const parsed = parseQuery(q, tokens);
  const matched              = again ? from.pages : [];
  const scores           = again ? from.scores : [];
  let found = 0;
  const top = new TopList(limit + 1);
  const tabTop = new TabList();
  const typedUrl = scope ? null : typedSettingsEngineUrl(query) ?? fixupUrl(query);
  const guessedUrl = scope || typedUrl ? null : spacedAddressGuess(query);
  const tabUrls = guessedUrl ? new Map(source.tabs.map((t) => [t.id, t.url])) : null;
  const tabUrl = (tabId                    ) => (tabUrls && tabId ? tabUrls.get(tabId) : undefined);
  const listedRow = (x        ) => !guessedUrl || !sameAddress(tabUrl(x.tabId) ?? x.c.url, guessedUrl);
  const onSite = scope ? new TopList(4) : null;
  const score = oneWord ? matchScoreWord : matchScore;
  const bound = Boolean(scope);
  let inline                = null;
  const hiddenByRename = renamed.size > 0 ? renamed : null;
  for (const list of [pages, extra]) {
    const inPages = list === pages;
    for (let at = 0; at < list.length; at++) {
      const c = list[at] ;
      const m = again && inPages ? scores[at]  : c.named ? Math.max(score(c.text, parsed), score(c.named, parsed)) : score(c.text, parsed);
      if (m <= 0) continue;
      if (inPages && !again) {
        matched[found] = c;
        scores[found++] = m;
      }
      const key = c.text.key;
      if (inPages && hiddenByRename !== null && hiddenByRename.has(key)) continue;
      const derank = currentKey !== null && key === currentKey ? 80 : 0;
      const lastVisit = c.fresh ? now : c.lastVisit;
      let age = 10;
      if (lastVisit) {
        const d = (now - lastVisit) / DAY;
        age = d < 0 ? 0 : d > 30 ? 30 : d;
      }
      const base = c.logVisits - age + (c.bookmarked ? 20 : 0);
      const upper = m + base - derank + 7;
      const belowTop = !bound && top.floor >= upper;
      let cannotLead                     ;
      if (belowTop && !tabTop.takes(m, upper)) {
        cannotLead = !completes || (inline !== null && inline.s >= upper) || c.visits <= 0 || !c.text.shownLower.startsWith(q);
        if (cannotLead) continue;
      }
      const tabId = c.tabId ?? (c.openIn === tabsNow.mark ? c.openTabId : undefined);
      if (belowTop && !tabId && (cannotLead ?? (!completes || (inline !== null && inline.s >= upper) || c.visits <= 0 || !c.text.shownLower.startsWith(q)))) continue;
      const s = m + (base + (tabId ? 6 : 0)) - derank;
      let r                    ;
      if (top.floor < s || top.items.length < limit + 1) {
        r = { c, tabId, m, s };
        top.offer(r);
      }
      if (tabId && !bound && (guessedUrl === null || listedRow({ c, tabId, m, s }))) tabTop.offer(r ?? { c, tabId, m, s });
      if (onSite) {
        const host = hostOfPage(c.text);
        if (host === scope .host || host.endsWith(`.${scope .host}`)) onSite.offer(r ?? { c, tabId, m, s });
      }
      if (completes && (!inline || s > inline.s) && c.visits > 0 && inlineMatch(c.text, q)) inline = r ?? { c, tabId, m, s };
    }
  }
  remember(pool, q, tokens, matched, scores);
  const ranked = top.items;

  const out = new Output(limit);
  const remoteRows = (url                          , name        ) =>
    dedupeSuggestions(remote, query)
      .slice(0, 4)
      .map((text)             => ({ kind: "search", query: text, url: url(text), engine: name, suggested: true }));

  if (scope) {
    const scopedUrl = (text        ) => scopedSearchUrl(scope, text, engine);
    out.push({ kind: "search", query, url: scopedUrl(query), engine: scope.name });
    out.push(...remoteRows(scopedUrl, scope.name));
    if (!options.remotePending) out.push(...onSite .items.map((x) => pageSuggestion(x.c, x.tabId)));
    return { items: out.items, completion: "" };
  }

  const search             = { kind: "search", query, url: searchUrl(engine, query), engine: engine.name };
  const calc = calculate(query);
  const creates = matchQuickCreate(raw.trimStart());
  const actionRows = query.length >= 4 ? 4 : 2;
  const actionMatches = matchActions(query, actions, actionRows).filter((m) => m.exact || m.score >= 50);
  const extensionMatches = extensionSuggestions(query, options.extensions ?? []);

  const best = ranked[0];
  const target = inline && inlineTarget(q, inline.c);
  const suffix = target ? target.text.slice(bare.length) : "";

  const tabsLead = options.switchToOpenTab && websiteFirst && !guessedUrl;
  const bestTab = tabsLead ? tabTop.items[0] : undefined;
  const tabLeads = bestTab !== undefined && bestTab.m >= 40 && (!noInline || typedIsPage(bestTab.c.text, q)) ? bestTab : undefined;
  const siteRoot = tabsLead && target && suffix ? target.url.toLowerCase() : null;
  const rootOf = (url        ) => `${/^https?:\/\/[^/?#]+/i.exec(url)?.[0] ?? ""}/`.toLowerCase();
  let siteTab                                          ;
  for (const t of siteRoot ? source.tabs : []) {
    if (siteTab || !t.url || t.id === options.currentTabId || rootOf(t.url) !== siteRoot) continue;
    const c = extra.find((x) => x.tabId === t.id) ?? pool.byKey.get(pageKey(t.url));
    if (c) siteTab = { id: c.tabId ?? t.id, c };
  }
  const tabOnSite = siteRoot ? (tabTop.items.find((x) => x.m >= 40 && rootOf(x.c.url) === siteRoot) ?? (siteTab ? { c: siteTab.c, tabId: siteTab.id, m: 0, s: 0 } : undefined)) : undefined;
  const leadingTab = (x        ) => tag(pageSuggestion(x.c, x.tabId), "matching_tab");

  const inlinePage                    = target && suffix
    ? openTabAt(target.url) ?? (tabOnSite ? leadingTab(tabOnSite) : tag(known(target.url) ?? { kind: "page", url: target.url, title: "", favicon: target.favicon }, !websiteFirst && "search_first_inline"))
    : null;
  let first            ;
  if (creates.length && /^\S+\s+\S/.test(query)) first = createRow(creates[0] );
  else if (inlinePage) first = inlinePage;
  else if (actionMatches[0]?.exact) first = actionRow(actionMatches[0].action);
  else if (typedUrl) first = openTabAt(typedUrl) ?? known(typedUrl) ?? { kind: "page", url: typedUrl, title: "", favicon: null };
  else if (extensionMatches.exact) first = extensionMatches.rows[0] ;
  else if (!guessedUrl && websiteFirst && best && best.m >= 40 && (!noInline || typedIsPage(best.c.text, q))) first = tabLeads && !best.tabId && tabLeads.m >= best.m ? leadingTab(tabLeads) : tag(pageSuggestion(best.c, best.tabId), best.c.renamed && "renamed_tab");
  else first = tabLeads ? leadingTab(tabLeads) : search;

  const savedGuess = guessedUrl ? ranked.find((x) => !x.tabId && sameAddress(x.c.url, guessedUrl)) : undefined;
  const guessTab = guessedUrl ? source.tabs.find((t) => t.id !== options.currentTabId && sameAddress(t.url, guessedUrl)) : undefined;
  const guessRow = !guessedUrl ? null : guessTab ? pageSuggestion({ url: guessTab.url, title: guessTab.customTitle || guessTab.title, favicon: guessTab.favicon, visits: 0, bookmarked: false }, guessTab.id) : (known(guessedUrl) ?? (savedGuess ? { ...pageSuggestion(savedGuess.c, null), url: guessedUrl } : { kind: "page", url: guessedUrl, title: "", favicon: null }));
  out.push(first);
  out.push(search);
  if (guessRow) out.push(guessRow);
  if (calc) out.push({ kind: "calc", expression: calc.expression, value: calc.display, url: searchUrl(engine, calc.expression) });
  out.push(...actionMatches.map((m) => actionRow(m.action)));
  out.push(...extensionMatches.rows);
  out.push(...creates.map(createRow));
  const rowOf = (x        , as                                    = x.c.renamed && "renamed_tab")             => {
    const url = tabUrl(x.tabId);
    return tag(pageSuggestion(url ? { ...x.c, url } : x.c, x.tabId), as);
  };
  const listed = guessedUrl ? ranked.filter(listedRow) : ranked;
  const lead = leadingRows(listed, tabTop.items);
  out.push(...lead.map((x, i) => rowOf(x, i < 3 ? undefined : "leading_tab")));
  const remoteSites = (options.remoteSites ?? []).slice(0, 2).filter((site) => !guessedUrl || !sameAddress(site.url, guessedUrl));
  out.push(...remoteSites.map((site)             => known(site.url) ?? tag({ kind: "page", url: site.url, title: site.title, favicon: null }, "engine_site")));
  const providerAt = out.items.length;
  out.push(...remoteRows((text) => searchUrl(engine, text), engine.name));
  const trailing = withoutLead(listed, lead);
  const providerRows = options.providers?.length ? globalProviderRows(options.providers, [...out.items, ...trailing.filter((x) => x.tabId).map((x) => rowOf(x))]) : [];
  const offered = providerRows.length ? new Set(providerRows.map((row) => pageKey(row.url))) : null;
  if (!options.remotePending) out.push(...(offered ? trailing.filter((x) => x.tabId || !offered.has(pageKey(x.c.url))) : trailing).map((x) => rowOf(x)));
  const items = providerRows.length ? [...out.items.slice(0, providerAt), ...providerRows, ...out.items.slice(providerAt)] : out.items;
  if (guessRow && out.items.includes(guessRow)) tag(guessRow, "spaced_address");
  const completion = items[0] === inlinePage ? suffix : "";
  const shownVia = via.size ? viaOf(items, via) : undefined;
  return shownVia ? { items, completion, via: shownVia } : { items, completion };
}

function typedSettingsEngineUrl(input        )                {
  const match = /^(view-source:)?chrome:\/\/settings(?=[/?#]|$)/i.exec(input);
  return match ? `${match[1] ?? ""}chrome://settings${input.slice(match[0].length)}` : null;
}

function providerScopeSuggestions(query        , scope             , sections                            , limit        )                   {
  const id = scope.providerId ?? "";
  const items                       = [];
  const typedUrl = scope.url && query ? providerUrl(searchUrlFor(scope.url, query)) : null;
  if (typedUrl) items.push({ kind: "provider", providerId: id, provider: scope.name, title: query, url: typedUrl, icon: null });
  const section = sections.find((x) => x.id === id);
  const seen = new Set(items.map((x) => x.url));
  if (section) for (const row of safeProviderRows({ id, title: scope.name }, section.rows, limit)) if (!seen.has(row.url) && items.length < limit) items.push(row);
  return { items, completion: "" };
}

function viaOf(items                       , via                                        )                                            {
  let shown                                           ;
  for (const item of items) {
    const as = via.get(item);
    if (as) (shown ??= {})[suggestionKey(item)] = as;
  }
  return shown;
}

function typedIsPage(t          , q        )          {
  return (!t.shownClipped && q === t.shownLower) || q === hostLowerOfPage(t);
}

function inlineMatch(t          , q        )          {
  if (hostLowerOfPage(t).startsWith(q) && originOfPage(t)) return true;
  return !t.shownClipped && q.includes("/") && !/[?#]/.test(t.shown) && t.shownLower.startsWith(q);
}

function inlineTarget(q        , c           )                                                        {
  const origin = originOfPage(c.text);
  const host = hostPart(c.text.shown);
  if (origin && host.toLowerCase().startsWith(q)) return { text: host, url: `${origin}/`, favicon: c.favicon };
  return { text: c.text.shown, url: c.text.url, favicon: c.favicon };
}

function bangSuggestions(match           , source                  , options                , limit        )                   {
  const { bang, query } = match;
  const out = new Output(limit);
  if (!query) {
    out.push({ kind: "page", url: bang.home, title: bang.name, favicon: null });
    return { items: out.items, completion: "" };
  }
  out.push({ kind: "search", query, url: match.url, engine: bang.name, bang: true });
  const scope              = { kind: "site", name: bang.name, host: hostOf(bang.home), url: bang.template };
  out.push(...buildSuggestions(query, source, { ...options, scope, remote: [], bangs: null }).items.slice(1));
  return { items: out.items, completion: "" };
}

});
__define("packages/core/src/candidatePool.ts", function (exports, __require) {
  __export(exports, "NO_BOOKMARKS", () => NO_BOOKMARKS);
  __export(exports, "poolFor", () => poolFor);
  __export(exports, "prepareSuggestions", () => prepareSuggestions);
  __export(exports, "savedVisit", () => savedVisit);
  __export(exports, "savedBookmark", () => savedBookmark);
  __export(exports, "tabsOver", () => tabsOver);
const { logVisits, pageText, pageTexts, tabPageText, withRootSlash } = __require("packages/core/src/pageText.ts");
                                                        

                                                      
                                                                      
                                               

                         
              
                
                     
                 
                         
                 
                    
                    
                      
                 
                  
                 
                   
                    
                     
                        
  

                                                                                     
                                                                                         

                                                                                                                                            
                
                     
                                 
                    
                                
                                     
                        
                         
                    
  

const bases = new WeakMap                                      ();
const builders = new WeakMap                                                                 ();
const NO_BOOKMARKS                         = [];
const historyCandidates = new WeakMap                       ();
const SLICE_CHECK = 64;

function baseFor(bookmarks                        )               {
  let base = bases.get(bookmarks);
  if (!base) bases.set(bookmarks, (base = { list: [], byKey: new Map(), byDocument: new Map(), cursor: 0, done: false }));
  return base;
}

function addTo(byKey                        , byDocument                        , c           ) {
  byKey.set(c.text.key, c);
  if (c.text.document !== undefined && !byDocument.has(c.text.document)) byDocument.set(c.text.document, c);
}

function advance(b         , bookmarks                        , deadline        )          {
  if (b.pool) return true;
  let n = 0;
  const late = () => ++n % SLICE_CHECK === 0 && Date.now() > deadline;
  const base = b.base;
  while (!base.done && base.cursor < bookmarks.length) {
    const row = bookmarks[base.cursor++] ;
    const text = pageText(row);
    if (!base.byKey.has(text.key)) {
      const c            = { url: row.url, title: row.title, favicon: row.favicon, visits: 0, lastVisit: 0, logVisits: 0, bookmarked: true, text };
      base.list.push(c);
      addTo(base.byKey, base.byDocument, c);
    }
    if (late()) return false;
  }
  base.done = true;
  while (b.historyCursor < b.history.length) {
    const h = b.history[b.historyCursor++] ;
    const text = pageText(h);
    if (!b.byKey.has(text.key)) {
      const mark = base.byKey.get(text.key);
      const named = mark?.title && mark.text.titleLower !== text.titleLower && withRootSlash(mark.url) === withRootSlash(h.url) ? mark.text : undefined;
      let c = historyCandidates.get(h);
      if (!c || c.bookmarked !== !!mark || c.named !== named) {
        c = { url: h.url, title: named ? mark .title : h.title, pageTitle: named ? h.title : undefined, favicon: h.favicon, visits: h.visits, lastVisit: h.lastVisit, logVisits: logVisits(h.visits), bookmarked: !!mark, text, named };
        historyCandidates.set(h, c);
      }
      b.list.push(c);
      addTo(b.byKey, b.byDocument, c);
    }
    if (late()) return false;
  }
  while (b.bookmarkCursor < base.list.length) {
    const c = base.list[b.bookmarkCursor++] ;
    if (!b.byKey.has(c.text.key)) b.list.push(c);
    if (late()) return false;
  }
  const history = b.byKey;
  const historyDocuments = b.byDocument;
  b.pool = {
    list: b.list,
    byKey: { get: (key) => history.get(key) ?? base.byKey.get(key), has: (key) => history.has(key) || base.byKey.has(key) },
    byDocument: { get: (document) => historyDocuments.get(document) ?? base.byDocument.get(document) },
  };
  return true;
}

function builderFor(history                       , bookmarks                        )          {
  let byBookmarks = builders.get(history);
  if (!byBookmarks) builders.set(history, (byBookmarks = new WeakMap()));
  let b = byBookmarks.get(bookmarks);
  if (!b) byBookmarks.set(bookmarks, (b = { base: baseFor(bookmarks), history, list: [], byKey: new Map(), byDocument: new Map(), historyCursor: 0, bookmarkCursor: 0, pool: null }));
  return b;
}

function poolFor(history                       , bookmarks                        )       {
  const b = builderFor(history, bookmarks);
  advance(b, bookmarks, Infinity);
  return b.pool ;
}

function prepareSuggestions(source                  , deadline        )          {
  const bookmarks = source.bookmarks ?? NO_BOOKMARKS;
  const b = builderFor(source.history, bookmarks);
  if (b.pool) return true;
  for (const rows of [source.history, bookmarks]) {
    let n = 0;
    for (const row of rows) {
      if (pageTexts.has(row)) continue;
      pageText(row);
      if (++n % SLICE_CHECK === 0 && Date.now() > deadline) return false;
    }
  }
  return advance(b, bookmarks, deadline);
}

const exactIndexes = new WeakMap                                                          ();

function exactRows                             (rows                )                   {
  let index = exactIndexes.get(rows)                                ;
  if (!index) {
    index = new Map();
    for (const row of rows) {
      const key = withRootSlash(row.url);
      if (!index.has(key)) index.set(key, row);
    }
    exactIndexes.set(rows, index);
  }
  return index;
}

const savedVisit = (history                       , url        )                         => exactRows(history).get(withRootSlash(url));
const savedBookmark = (bookmarks                        , url        )                          => exactRows(bookmarks).get(withRootSlash(url));

                                             
                                                                                                                                                                               
const tabsOverCache = new WeakMap                             ();
let lastMarked                  = null;

function marked(result          )           {
  if (lastMarked === result.mark) return result;
  for (const [key, tabId] of result.tabIds) {
    const c = result.pool.byKey.get(key);
    if (c) {
      c.openIn = result.mark;
      c.openTabId = tabId;
      c.openRenamed = false;
    }
  }
  lastMarked = result.mark;
  return result;
}

function tabsOver(pool      , tabs                   , currentTabId         )           {
  const cached = tabsOverCache.get(tabs);
  if (cached && cached.pool === pool && cached.currentTabId === currentTabId && cached.rows.length === tabs.length) {
    let same = true;
    for (let i = 0; same && i < tabs.length; i++) same = cached.rows[i] === tabs[i];
    if (same) return marked(cached);
  }
  const tabIds = new Map                ();
  const renamedTabKeys = new Set        ();
  const firstOfPage            = new Array(tabs.length);
  for (let i = 0; i < tabs.length; i++) {
    const t = tabs[i] ;
    if (!t.url || t.id === currentTabId) continue;
    const key = pageText(t).key;
    if (!t.customTitle) {
      if (!tabIds.has(key)) {
        tabIds.set(key, t.id);
        firstOfPage[i] = true;
      }
    } else if (!renamedTabKeys.has(key)) {
      renamedTabKeys.add(key);
      tabIds.set(key, t.id);
    }
  }
  const extra              = [];
  const renamed = new Set        ();
  const mark           = {};
  const result           = { pool, currentTabId, rows: tabs.slice(), tabIds, extra, renamed, mark };
  for (let i = 0; i < tabs.length; i++) {
    const t = tabs[i] ;
    if (!t.url || t.id === currentTabId) continue;
    const key = pageText(t).key;
    const listed = pool.byKey.get(key);
    if (listed && (listed.openIn !== mark || (t.customTitle && !listed.openRenamed))) {
      listed.openIn = mark;
      listed.openTabId = t.id;
      listed.openRenamed = !!t.customTitle;
    }
    if (!t.customTitle) {
      if (!listed && firstOfPage[i] && (renamedTabKeys.size === 0 || !renamedTabKeys.has(key))) extra.push({ url: t.url, title: t.title, pageTitle: t.title, favicon: t.favicon, visits: 0, lastVisit: 0, logVisits: 0, fresh: true, bookmarked: false, tabId: t.id, text: tabPageText(t) });
    } else if (!listed) {
      extra.push({ url: t.url, title: t.customTitle, pageTitle: t.title, renamed: true, favicon: t.favicon, visits: 0, lastVisit: 0, logVisits: 0, fresh: true, bookmarked: false, tabId: t.id, text: tabPageText(t) });
    } else {
      renamed.add(key);
      extra.push({ url: t.url, title: t.customTitle, renamed: true, favicon: t.favicon ?? listed.favicon, visits: listed.visits, lastVisit: listed.lastVisit, logVisits: listed.logVisits, bookmarked: listed.bookmarked, tabId: t.id, text: tabPageText(t, listed.text), named: listed.named });
    }
  }
  tabsOverCache.set(tabs, result);
  lastMarked = result.mark;
  return result;
}

});
__define("packages/core/src/suggestionRows.ts", function (exports, __require) {
  __export(exports, "pageSuggestion", () => pageSuggestion);
  __export(exports, "suggestionKey", () => suggestionKey);
  __export(exports, "listsRoutesApart", () => listsRoutesApart);
  __export(exports, "Output", () => Output);
  __export(exports, "createRow", () => createRow);
  __export(exports, "actionRow", () => actionRow);
  __export(exports, "dedupeSuggestions", () => dedupeSuggestions);
                                                    
const { documentKey, pageKey, routeOf, withRootSlash } = __require("packages/core/src/pageText.ts");
                                                                 

                                                                                                       

const pageSuggestion = (c         , tabId                            = c.tabId)             => ({
  kind: "page",
  url: c.url,
  title: c.title,
  favicon: c.favicon,
  ...(tabId ? { tabId } : {}),
  ...(c.bookmarked ? { bookmarked: true } : {}),
  ...(c.visits > 0 ? { visited: true } : {}),
});

function suggestionKey(s            )         {
  switch (s.kind) {
    case "page":
      return s.tabId ? `tab:${pageKey(s.url)}` : `page:${withRootSlash(s.url)}`;
    case "search":
      return `search:${s.url}`;
    case "calc":
      return `calc:${s.expression}`;
    case "action":
      return `action:${s.id}`;
    case "create":
      return `create:${s.id}`;
    case "extension":
      return `extension:${s.open}:${s.id}`;
    case "provider":
      return `provider:${s.providerId}:${pageKey(s.url)}`;
  }
}

function listsRoutesApart(items                       )          {
  const routes = new Map                ();
  for (const s of items) {
    if (s.kind !== "page") continue;
    const route = routeOf(s.url);
    if (!route) continue;
    const document = documentKey(s.url);
    const seen = routes.get(document);
    if (seen === undefined) routes.set(document, route);
    else if (seen !== route) return true;
  }
  return false;
}

class Output {
           items               = [];
                   seen = new Set        ();
                   limit        ;
  constructor(limit        ) {
    this.limit = limit;
  }
  push(...rows              ) {
    for (const row of rows) {
      const key = suggestionKey(row);
      if (this.items.length >= this.limit || this.seen.has(key)) continue;
      this.seen.add(key);
      this.items.push(row);
    }
  }
}

const createRow = (c                                                          )             => ({ kind: "create", id: c.id, title: c.title, url: c.url, site: c.site });

const actionRow = (a               )             => ({
  kind: "action",
  id: a.id,
  title: a.title,
  ...(a.icon ? { icon: a.icon } : {}),
  ...(a.hint ? { hint: a.hint } : {}),
});

function dedupeSuggestions(remote                   , query        )           {
  const seen = new Set([query.trim().toLowerCase()]);
  return remote.filter((s) => {
    const key = s.trim().toLowerCase();
    if (!key || seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

});
__define("packages/core/src/pageMatch.ts", function (exports, __require) {
  __export(exports, "parseQuery", () => parseQuery);
  __export(exports, "matchScore", () => matchScore);
  __export(exports, "matchScoreWord", () => matchScoreWord);
  __export(exports, "narrowing", () => narrowing);
  __export(exports, "remember", () => remember);
  __export(exports, "TopList", () => TopList);
  __export(exports, "TabList", () => TabList);
  __export(exports, "leadingRows", () => leadingRows);
                                                          
const { shownWordsOf } = __require("packages/core/src/pageText.ts");

              
            
                                         
                
                 
                                                            
                 
  

const WORD = /^[a-z0-9]+$/;

function parseQuery(q        , tokens                   )        {
  return {
    q,
    segmentStarts: /[./]/.test(q) ? null : [`.${q}`, `/${q}`],
    word: WORD.test(q),
    spaced: ` ${q}`,
    tokens: tokens.map((text) => ({ text, word: WORD.test(text), spaced: ` ${text}` })),
    needle: tokens.reduce((a, b) => (b.length > a.length ? b : a), ""),
  };
}

function matchScore(t          , query       )         {
  const shown = t.shownLower;
  const title = t.titleLower;
  const { q } = query;
  if (!shown.includes(query.needle) && !title.includes(query.needle)) return 0;
  let s = 0;
  if ((t.shownBlank ??= /\s/.test(shown))) {
    const seg = query.segmentStarts;
    if (shown.startsWith(q)) s = 100;
    else if (seg && (shown.includes(seg[0]) || shown.includes(seg[1]))) s = 60;
    else if (shown.includes(q)) s = 30;
  }
  const ti = title.indexOf(q);
  if (ti === 0) s += 40;
  else if (ti > 0) s += 20;
  if (s > 0) return s;
  for (const token of query.tokens) {
    if (token.word && t.titleWords.includes(token.spaced)) s += 15;
    else if (token.word && shownWordsOf(t).includes(token.spaced)) s += 10;
    else if (token.text.length >= 3 && (title.includes(token.text) || shown.includes(token.text))) s += 5;
    else return 0;
  }
  return s;
}

function matchScoreWord(t          , query       )         {
  const shown = t.shownLower;
  const title = t.titleLower;
  const q = query.q;
  const si = shown.indexOf(q);
  const ti = title.indexOf(q);
  if (si < 0 && ti < 0) return 0;
  let s = 0;
  if (si === 0) s = 100;
  else if (si > 0) {
    const seg = query.segmentStarts;
    if (seg && (shown.includes(seg[0]) || shown.includes(seg[1]))) s = 60;
    else if (q.length >= 2) s = 30;
  }
  if (ti === 0) s += 40;
  else if (q.length >= 2 ? ti > 0 : query.word && t.titleWords.includes(query.spaced)) s += 20;
  return s;
}

                                                                                     
const MATCHED_KEPT = 8;
let matchedChain                                  = { pool: null                   , list: [] };

function narrowing(pool      , q        , tokens                   )                 {
  const chain = matchedChain;
  if (chain.pool !== pool) return null;
  for (let k = chain.list.length - 1; k >= 0; k--) {
    const last = chain.list[k] ;
    if (!q.startsWith(last.q)) continue;
    const i = last.tokens.length - 1;
    const word = last.tokens[i] ;
    if (i === 0 || word === tokens[i] || word.length >= 3) return last;
  }
  return null;
}

function remember(pool      , q        , tokens          , pages             , scores          ) {
  let chain = matchedChain;
  if (chain.pool !== pool) matchedChain = chain = { pool, list: [] };
  const list = chain.list;
  while (list.length && !q.startsWith(list[list.length - 1] .q)) list.pop();
  if (q.length < 2) {
    list.length = 0;
    return;
  }
  if (list.length && list[list.length - 1] .q === q) list.pop();
  list.push({ q, tokens, pages, scores });
  if (list.length > MATCHED_KEPT) list.shift();
}

                                                                                       

class TopList {
           items           = [];
  floor = -Infinity;
                   size        ;
  constructor(size        ) {
    this.size = size;
  }
  offer(r        ) {
    const items = this.items;
    if (items.length === this.size && items[items.length - 1] .s >= r.s) return;
    const same = r.c.renamed ? sameKeyAt(items, r) : -1;
    if (same >= 0) {
      if (items[same] .s >= r.s) return;
      items.splice(same, 1);
    }
    let i = items.length;
    while (i > 0 && items[i - 1] .s < r.s) i--;
    items.splice(i, 0, r);
    if (items.length > this.size) items.pop();
    if (items.length === this.size) this.floor = items[items.length - 1] .s;
  }
}

const LEADING_PAGE_ROWS = 3;
const LEADING_ROWS = 5;

const matchesAhead = (a        , b        ) => a.m > b.m || (a.m === b.m && a.s > b.s);

function sameKeyAt(items                   , r        )         {
  for (let i = 0; i < items.length; i++) if (items[i] .c.text.key === r.c.text.key) return i;
  return -1;
}

class TabList {
           items           = [];
  takes(m        , s        )          {
    const last = this.items[LEADING_ROWS - 1];
    return !last || m > last.m || (m === last.m && s > last.s);
  }
  offer(r        ) {
    const items = this.items;
    const same = r.c.renamed ? sameKeyAt(items, r) : -1;
    if (same >= 0) {
      if (!matchesAhead(r, items[same] )) return;
      items.splice(same, 1);
    }
    if (items.length === LEADING_ROWS && !matchesAhead(r, items[items.length - 1] )) return;
    let i = items.length;
    while (i > 0 && matchesAhead(r, items[i - 1] )) i--;
    items.splice(i, 0, r);
    if (items.length > LEADING_ROWS) items.pop();
  }
}

function leadingRows(ranked                   , tabs                   )           {
  const lead           = [];
  for (const x of ranked) {
    if (lead.length >= LEADING_PAGE_ROWS) break;
    if (sameKeyAt(lead, x) < 0) lead.push(x);
  }
  const bar = lead.length === LEADING_PAGE_ROWS ? lead[LEADING_PAGE_ROWS - 1] .m : 0;
  for (const t of tabs) {
    if (lead.length >= LEADING_ROWS) break;
    if (t.m >= bar && sameKeyAt(lead, t) < 0) lead.push(t);
  }
  return lead;
}

});
__define("packages/core/src/suggestFetcher.ts", function (exports, __require) {
  __export(exports, "createSuggestStore", () => createSuggestStore);
  __export(exports, "createSuggestFetcher", () => createSuggestFetcher);
const { isSuggestReplyShape, parseRemoteSuggestions, suggestReplyJson, suggestRequestUrl } = __require("packages/core/src/engines.ts");

                                                                                                        
                                                                                                                      

                              
                
                   
                   
  

                            
                                        
                                       
                     
                          
  

const createSuggestStore = ()               => ({
  cache: new Map(),
  backoff: new Map(),
  lastSentAt: 0,
  backoffRevision: 0,
});

                              
                                                                                                                                            
                 
  

const DEFAULT_DELAY_MS = 150;
const DEFAULT_MIN_INTERVAL_MS = 250;
const DEFAULT_BACKOFF_BASE_MS = 30_000;
const DEFAULT_BACKOFF_MAX_MS = 300_000;

function createSuggestFetcher({
  fetch,
  delay = DEFAULT_DELAY_MS,
  minInterval = delay >= DEFAULT_DELAY_MS ? DEFAULT_MIN_INTERVAL_MS : 0,
  cacheSize = 64,
  backoffBaseMs = DEFAULT_BACKOFF_BASE_MS,
  backoffMaxMs = DEFAULT_BACKOFF_MAX_MS,
  now = Date.now,
  store = createSuggestStore(),
  onThrottled,
}   
                   
                 
                       
                     
                         
                        
                     
                       
                           
 )                 {
  const { cache, backoff } = store;
  let timer                                           ;
  let inFlight                             ;
  let generation = 0;

  const cancel = () => {
    generation++;
    clearTimeout(timer);
    timer = undefined;
    inFlight?.abort();
    inFlight = undefined;
  };

  const remember = (url        , suggestions                   ) => {
    cache.delete(url);
    cache.set(url, suggestions);
    if (cache.size > cacheSize) cache.delete(cache.keys().next().value );
  };

  const isBackedOff = (engineId        ) => {
    const state = backoff.get(engineId);
    if (!state) return false;
    const remaining = state.until - now();
    if (remaining > backoffMaxMs) {
      backoff.delete(engineId);
      return false;
    }
    return remaining > 0;
  };

  const noteBlocked = (engineId        , retryAfterMs         ) => {
    const t = now();
    const failures = (backoff.get(engineId)?.failures ?? 0) + 1;
    const base = backoffBaseMs * 2 ** Math.min(failures - 1, 4);
    const wait = Math.min(backoffMaxMs, Math.max(retryAfterMs ?? 0, base));
    const revision = ++store.backoffRevision;
    backoff.set(engineId, { failures, until: t + wait, revision });
  };

  const paceRemaining = () => {
    if (minInterval <= 0 || store.lastSentAt <= 0) return 0;
    const rawElapsed = now() - store.lastSentAt;
    return rawElapsed >= 0 ? Math.max(0, minInterval - rawElapsed) : 0;
  };

  return {
    cancel,
    request(engine, query, onResult, onFailed) {
      cancel();
      const url = suggestRequestUrl(engine, query);
      if (!url) return;
      const current = generation;
      const cached = cache.get(url);
      if (cached) {
        remember(url, cached);
        void Promise.resolve().then(() => current === generation && onResult(cached.queries, cached.sites));
        return;
      }
      if (isBackedOff(engine.id)) {
        onThrottled?.();
        void Promise.resolve().then(() => current === generation && onFailed?.());
        return;
      }
      const dispatch = () => {
        timer = undefined;
        if (current !== generation) return;
        if (isBackedOff(engine.id)) {
          onThrottled?.();
          onFailed?.();
          return;
        }
        const remaining = paceRemaining();
        if (remaining > 0) {
          timer = setTimeout(dispatch, remaining);
          return;
        }
        store.lastSentAt = now();
        const dispatchRevision = store.backoffRevision;
        const controller = new AbortController();
        inFlight = controller;
        fetch(url, { signal: controller.signal, engine })
          .then(async (res) => {
            if (controller.signal.aborted) return null;
            if (!res.ok) {
              if (res.blocked) noteBlocked(engine.id, res.retryAfterMs);
              return { ok: false          };
            }
            try {
              const parsed = suggestReplyJson(await res.text());
              if (!isSuggestReplyShape(parsed)) return { ok: false          };
              const state = backoff.get(engine.id);
              if (state && state.revision <= dispatchRevision) backoff.delete(engine.id);
              return { ok: true         , suggestions: parseRemoteSuggestions(parsed) };
            } catch {
              return { ok: false          };
            }
          })
          .then(
            (outcome) => {
              if (!outcome || controller.signal.aborted) return;
              if (!outcome.ok) {
                if (current === generation) {
                  inFlight = undefined;
                  onFailed?.();
                }
                return;
              }
              remember(url, outcome.suggestions);
              if (current === generation) {
                inFlight = undefined;
                onResult(outcome.suggestions.queries, outcome.suggestions.sites);
              }
            },
            () => {
              if (controller.signal.aborted || current !== generation) return;
              inFlight = undefined;
              onFailed?.();
            },
          );
      };
      timer = setTimeout(dispatch, Math.max(delay, paceRemaining()));
    },
  };
}

});
__define("packages/core/src/tabGroups.ts", function (exports, __require) {
  __export(exports, "TAB_GROUP_COLORS", () => TAB_GROUP_COLORS);
const TAB_GROUP_COLORS = ["grey", "blue", "red", "yellow", "green", "pink", "purple", "cyan", "orange"]         ;

                                                              

});
__define("packages/core/src/textFragment.ts", function (exports, __require) {
  __export(exports, "chooseTextFragment", () => chooseTextFragment);
  __export(exports, "withTextFragment", () => withTextFragment);

                                                                                      

                                
                   
                 
                
                   
  

const MAX_EXACT_WORDS = 10;
const RANGE_WORDS = 3;
const MAX_CONTEXT_WORDS = 5;

const normalize = (s        ) => s.replace(/\s+/g, " ").trim();
const wordsOf = (s        ) => normalize(s).split(" ").filter(Boolean);

function hasMultipleMatches(haystack        , needle        )          {
  if (!needle) return false;
  const firstMatch = haystack.indexOf(needle);
  return firstMatch !== -1 && haystack.includes(needle, firstMatch + 1);
}

const WORD_END = /[\p{L}\p{N}_]+$/u;
const WORD_START = /^[\p{L}\p{N}_]+/u;

function toWordBoundaries({ selected, before, after, pageText }                  )                   {
  const head = WORD_START.test(selected) ? (WORD_END.exec(before)?.[0] ?? "") : "";
  const tail = WORD_END.test(selected) ? (WORD_START.exec(after)?.[0] ?? "") : "";
  return {
    selected: head + selected + tail,
    before: before.slice(0, before.length - head.length),
    after: after.slice(tail.length),
    pageText,
  };
}

function chooseTextFragment(context                  )                      {
  const { selected, before, after, pageText } = toWordBoundaries(context);
  const blocks = selected.split(/\s*\n\s*/).map(normalize).filter(Boolean);
  if (!blocks.length) return null;
  const page = normalize(pageText).toLowerCase();
  const isRepeated = (text        ) => hasMultipleMatches(page, text.toLowerCase());
  const all = blocks.flatMap(wordsOf);
  const beforeWords = wordsOf(before);
  const afterWords = wordsOf(after);

  if (blocks.length === 1 && all.length <= MAX_EXACT_WORDS) {
    const start = all.join(" ");
    if (!isRepeated(start)) return { start };
    for (let n = 1; ; n++) {
      const prefix = beforeWords.slice(-n).join(" ");
      const suffix = afterWords.slice(0, n).join(" ");
      const exhausted = n >= MAX_CONTEXT_WORDS || n >= Math.max(beforeWords.length, afterWords.length);
      if (exhausted || !isRepeated([prefix, start, suffix].filter(Boolean).join(" ")))
        return { ...(prefix && { prefix }), start, ...(suffix && { suffix }) };
    }
  }
  const first = wordsOf(blocks[0] );
  const last = wordsOf(blocks[blocks.length - 1] );
  const most = blocks.length === 1 ? Math.floor(all.length / 2) : Math.min(first.length, last.length);
  let n = Math.min(RANGE_WORDS, most);
  while (n < most && isRepeated(first.slice(0, n).join(" "))) n++;
  const start = first.slice(0, n).join(" ");
  const end = last.slice(-n).join(" ");
  if (!isRepeated(start) || !beforeWords.length) return { start, end };
  return { prefix: beforeWords.slice(-RANGE_WORDS).join(" "), start, end };
}

const encodeTerm = (s        ) => encodeURIComponent(s).replace(/-/g, "%2D");

function textDirective({ prefix, start, end, suffix }              )         {
  const parts = [prefix && `${encodeTerm(prefix)}-`, encodeTerm(start), end && encodeTerm(end), suffix && `-${encodeTerm(suffix)}`];
  return `text=${parts.filter(Boolean).join(",")}`;
}

function withTextFragment(url        , fragment              )         {
  const hash = url.indexOf("#");
  const base = hash === -1 ? url : url.slice(0, hash);
  let ref = hash === -1 ? "" : url.slice(hash + 1);
  const directive = ref.indexOf(":~:");
  if (directive !== -1) ref = ref.slice(0, directive);
  return `${base}#${ref}:~:${textDirective(fragment)}`;
}

});
__define("packages/core/src/theme.ts", function (exports, __require) {
  __export(exports, "THEME_TEXTURES", () => THEME_TEXTURES);
  __export(exports, "MAX_THEME_STOPS", () => MAX_THEME_STOPS);
  __export(exports, "PAD_LIGHTNESS", () => PAD_LIGHTNESS);
  __export(exports, "DEFAULT_THEME_ANGLE", () => DEFAULT_THEME_ANGLE);
  __export(exports, "DARKENED_LOOK_KEEP", () => DARKENED_LOOK_KEEP);
  __export(exports, "STARTING_NOISE", () => STARTING_NOISE);
  __export(exports, "TEXTURE_STRENGTH", () => TEXTURE_STRENGTH);
  __export(exports, "padColor", () => padColor);
  __export(exports, "padPosition", () => padPosition);
  __export(exports, "oklab", () => oklab);
  __export(exports, "fromOklab", () => fromOklab);
  __export(exports, "colorHex", () => colorHex);
  __export(exports, "hexColor", () => hexColor);
  __export(exports, "mixOklab", () => mixOklab);
  __export(exports, "lookAngle", () => lookAngle);
  __export(exports, "themeArea", () => themeArea);
  __export(exports, "themeDark", () => themeDark);
  __export(exports, "resolveTheme", () => resolveTheme);
  __export(exports, "darkenedLook", () => darkenedLook);
  __export(exports, "requestedDarkFor", () => requestedDarkFor);
  __export(exports, "shownLook", () => shownLook);
  __export(exports, "arcLayerAlpha", () => arcLayerAlpha);
  __export(exports, "themeLayerAlpha", () => themeLayerAlpha);
  __export(exports, "themeUnderlayAlpha", () => themeUnderlayAlpha);
  __export(exports, "themeGrainAlpha", () => themeGrainAlpha);
  __export(exports, "flatColors", () => flatColors);
  __export(exports, "themeAccent", () => themeAccent);
  __export(exports, "themePalette", () => themePalette);
  __export(exports, "backdropUnderColor", () => backdropUnderColor);
  __export(exports, "themeUnderColor", () => themeUnderColor);
  __export(exports, "opaqueThemeTint", () => opaqueThemeTint);
  __export(exports, "themeLuminance", () => themeLuminance);
  __export(exports, "readableDark", () => readableDark);
  __export(exports, "stopLightness", () => stopLightness);
  __export(exports, "withStopAt", () => withStopAt);
  __export(exports, "withStopLightness", () => withStopLightness);
  __export(exports, "withAngle", () => withAngle);
  __export(exports, "withAddedStop", () => withAddedStop);
  __export(exports, "withoutStop", () => withoutStop);
  __export(exports, "withTexture", () => withTexture);
  __export(exports, "startingTheme", () => startingTheme);
  __export(exports, "sanitizeTheme", () => sanitizeTheme);
const THEME_TEXTURES = ["grain", "sand", "denim", "tweed"]         ;

                                                           

                                                  

                                  
                        
                       
                         
                     
                             
                             
                     
  

                                                                        

                                                                    

                         
                     
                    
                
                        
                       
                 
  

                                        
                  
                   
  

                                                        

                                                                                      

const MAX_THEME_STOPS = 3;
const PAD_LIGHTNESS = 0.6;
const DEFAULT_THEME_ANGLE = 135;
const DARKENED_LOOK_KEEP = 0.4;
const STARTING_NOISE = 0.5;
const TEXTURE_STRENGTH                                         = { grain: 0.8, sand: 0.15, denim: 0.6, tweed: 0.4 };

const BASE_REACH = 0.75;
const MAX_SANITIZED_STOPS = 16;
const SAMPLE_POINTS = [0, 0.5, 1];
const MIN_BLACK_TEXT_CONTRAST = 3;
const MIN_WHITE_TEXT_CONTRAST = 2;

                                    

const clamp01 = (v        ) => Math.min(1, Math.max(0, v));
const finite = (v         )              => typeof v === "number" && Number.isFinite(v);
const numberOr = (v         , fallback        ) => (finite(v) ? v : fallback);

function hslToRgb(h        , s        , l        )                           {
  if (s === 0) return [l, l, l];
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  const channel = (t        ) => {
    t = t < 0 ? t + 1 : t > 1 ? t - 1 : t;
    return t < 1 / 6 ? p + (q - p) * 6 * t : t < 1 / 2 ? q : t < 2 / 3 ? p + (q - p) * (2 / 3 - t) * 6 : p;
  };
  return [channel(h + 1 / 3), channel(h), channel(h - 1 / 3)];
}

function rgbToHsl(r        , g        , b        )                           {
  const max = Math.max(r, g, b), min = Math.min(r, g, b), l = (max + min) / 2, d = max - min;
  if (d === 0) return [0, 0, l];
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  const h = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return [h / 6, s, l];
}

const unitHex = (c                   ) =>
  `#${c.map((v) => Math.round(Math.min(255, Math.max(0, clamp01(v) * 255))).toString(16).padStart(2, "0")).join("").toUpperCase()}`;

function padColor(x        , y        , lightness = PAD_LIGHTNESS)             {
  const dx = clamp01(x) - 0.5, dy = clamp01(y) - 0.5;
  let hue = Math.atan2(dy, dx) / (2 * Math.PI);
  if (hue < 0) hue += 1;
  const sat = Math.min(1, Math.hypot(dx, dy) / 0.5);
  const [r, g, b] = hslToRgb(hue, sat, clamp01(lightness));
  return { r, g, b, a: 1 };
}

function padPosition(color            )                           {
  const [h, s] = rgbToHsl(clamp01(color.r), clamp01(color.g), clamp01(color.b));
  const angle = h * 2 * Math.PI;
  return { x: 0.5 + 0.5 * s * Math.cos(angle), y: 0.5 + 0.5 * s * Math.sin(angle) };
}

const decode = (v        ) => Math.sign(v) * (Math.abs(v) <= 0.04045 ? Math.abs(v) / 12.92 : ((Math.abs(v) + 0.055) / 1.055) ** 2.4);
const encode = (v        ) => Math.sign(v) * (Math.abs(v) <= 0.0031308 ? Math.abs(v) * 12.92 : 1.055 * Math.abs(v) ** (1 / 2.4) - 0.055);

function oklab(c            )      {
  const [r, g, b] = [c.r, c.g, c.b].map(decode)       ;
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

function fromOklab([L, A, B]     )                           {
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
  return [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ].map(encode)                            ;
}

function colorHex(color            )         {
  return unitHex([color.r, color.g, color.b]);
}

function hexColor(hex        )             {
  const short = hex.trim().replace("#", "");
  const h = short.length === 3 || short.length === 4 ? Array.from(short, (c) => c + c).join("") : short;
  const ch = (i        ) => parseInt(h.slice(2 * i, 2 * i + 2), 16) / 255;
  return { r: ch(0), g: ch(1), b: ch(2), a: 1 };
}

function mixOklab(a            , b            , t        )                           {
  const [la, lb] = [oklab(a), oklab(b)];
  return fromOklab(la.map((v, i) => v + (lb[i]  - v) * t)       );
}

function lookAngle(theme                          )         {
  return theme.angle ?? DEFAULT_THEME_ANGLE;
}

const direction = (degrees        ) => {
  const r = (degrees * Math.PI) / 180;
  return { dx: Math.sin(r), dy: -Math.cos(r) };
};

const baseHalf = (width        , height        , dx        , dy        ) =>
  (Math.hypot(width * dx, height * dy) * Math.hypot(width, height)) / (2 * Math.max(width, height));

const overlayHalf = (width        , height        , dx        , dy        ) => (width * Math.abs(dx) + height * Math.abs(dy)) / 2;

function along(degrees        , x        , y        , width        , height        , half                 )         {
  const { dx, dy } = direction(degrees);
  return ((x - width / 2) * dx + (y - height / 2) * dy) / (2 * half(width, height, dx, dy)) + 0.5;
}

function themeArea(theme           , x        , y        , width        , height        )                           {
  const [c0, c1 = c0, c2] = theme.stops.map((s) => s.color)                                          ;
  const angle = lookAngle(theme);
  const t = clamp01(along(angle, x, y, width, height, baseHalf) / BASE_REACH);
  const base = mixOklab(c0, c1, t);
  if (!c2) return base;
  const a = clamp01(along(angle + 45, x, y, width, height, overlayHalf)) * c2.a;
  return base.map((v, i) => v + ((i === 0 ? c2.r : i === 1 ? c2.g : c2.b) - v) * a)                            ;
}

function themeDark(theme              , appDark         )          {
  return theme.mode === "auto" ? appDark : theme.mode === "dark";
}

function resolveTheme(theme              , dark         )               {
  const { dark: darkLook, ...base } = theme;
  if (!dark || !darkLook) return base;
  const { angle: _lightAngle, ...light } = base;
  return { ...light, ...darkLook };
}

function darkenedLook(theme              , keep = DARKENED_LOOK_KEEP)               {
  return { ...theme, stops: theme.stops.map((s) => ({ ...s, color: { ...s.color, r: s.color.r * keep, g: s.color.g * keep, b: s.color.b * keep } })) };
}

function requestedDarkFor(theme              , appDark         , source                 )          {
  return source === "own" ? themeDark(theme, appDark) : appDark;
}

function shownLook(theme              , appDark         , source                 )            {
  const requestedDark = requestedDarkFor(theme, appDark, source);
  const resolved = resolveTheme(theme, requestedDark);
  const lightOnly = theme.mode !== "dark" && !theme.dark;
  const look = source !== "own" && requestedDark && lightOnly && !readableDark(resolved, true) ? darkenedLook(resolved) : resolved;
  const dark = source === "utility" ? requestedDark : readableDark(look, requestedDark);
  return { look, requestedDark, dark };
}

function arcLayerAlpha(intensity        )         {
  return 0.2 + 0.55 * clamp01(intensity);
}

function themeLayerAlpha(theme           )         {
  return 1 - clamp01(theme.translucency) * (1 - arcLayerAlpha(theme.intensity));
}

function themeUnderlayAlpha(theme           , dark         )         {
  const arc = Math.min(arcLayerAlpha(theme.intensity), 0.5);
  return clamp01(theme.translucency) * (dark ? 0.35 * arc : arc);
}

function themeGrainAlpha(theme           )         {
  return clamp01(theme.grain) * TEXTURE_STRENGTH[theme.texture];
}

function flatColors(theme           )           {
  return theme.stops.slice(0, MAX_THEME_STOPS).flatMap((s) => [s.color.r, s.color.g, s.color.b, s.color.a]);
}

function themeAccent(theme           )         {
  return unitHex(themeArea(theme, 0.5, 0.5, 1, 1));
}

function themePalette(theme           )           {
  return theme.stops.map((s) => colorHex(s.color));
}

function backdropUnderGrey(underlayAlpha        , dark         )         {
  const u = clamp01(underlayAlpha);
  const blur = dark ? 0.16 : 0.92;
  return (dark ? 0 : 1) * u + blur * (1 - u);
}

function underGrey(theme           , dark         )         {
  return backdropUnderGrey(themeUnderlayAlpha(theme, dark), dark);
}

function backdropUnderColor(underlayAlpha        , dark         )         {
  const grey = backdropUnderGrey(underlayAlpha, dark);
  return unitHex([grey, grey, grey]);
}

function themeUnderColor(theme           , dark         )         {
  return backdropUnderColor(themeUnderlayAlpha(theme, dark), dark);
}

function composite(theme           , dark         , x        , y        )           {
  const a = themeLayerAlpha(theme);
  const under = underGrey(theme, dark);
  return themeArea(theme, x, y, 1, 1).map((v) => a * clamp01(v) + (1 - a) * under);
}

function opaqueThemeTint(theme           , dark         )                   {
  return [unitHex(composite(theme, dark, 0, 0)), unitHex(composite(theme, dark, 1, 1))];
}

const relativeLuminance = (c          ) => {
  const [r, g, b] = c.map((v) => decode(clamp01(v)))                            ;
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};

function themeLuminance(theme           , dark         )         {
  let sum = 0;
  for (const x of SAMPLE_POINTS) for (const y of SAMPLE_POINTS) sum += relativeLuminance(composite(theme, dark, x, y));
  return sum / SAMPLE_POINTS.length ** 2;
}

function readableDark(theme           , dark         )          {
  const y = themeLuminance(theme, dark);
  const blackText = (y + 0.05) / 0.05, whiteText = 1.05 / (y + 0.05);
  if (dark) return !(whiteText < MIN_WHITE_TEXT_CONTRAST && blackText > whiteText);
  return blackText < MIN_BLACK_TEXT_CONTRAST && whiteText > blackText;
}

function stopLightness(stop           )         {
  return rgbToHsl(clamp01(stop.color.r), clamp01(stop.color.g), clamp01(stop.color.b))[2];
}

function withStopAt                     (theme   , index        , x        , y        )    {
  const stops = theme.stops.map((s, i) => (i === index ? { x, y, color: { ...padColor(x, y, stopLightness(s)), a: s.color.a } } : s));
  return { ...theme, stops };
}

function withStopLightness                     (theme   , index        , lightness        )    {
  const stops = theme.stops.map((s, i) => (i === index ? { ...s, color: { ...padColor(s.x, s.y, lightness), a: s.color.a } } : s));
  return { ...theme, stops };
}

function withAngle                     (theme   , degrees        )    {
  return { ...theme, angle: ((Math.round(degrees) % 360) + 360) % 360 };
}

function withAddedStop                     (theme   )    {
  if (theme.stops.length >= MAX_THEME_STOPS) return theme;
  const last = theme.stops[theme.stops.length - 1] ?? { x: 0.8, y: 0.5 };
  const angle = Math.atan2(last.y - 0.5, last.x - 0.5) + (2 * Math.PI) / 5;
  const radius = Math.max(0.3, Math.hypot(last.x - 0.5, last.y - 0.5));
  const x = 0.5 + radius * Math.cos(angle), y = 0.5 + radius * Math.sin(angle);
  return { ...theme, stops: [...theme.stops, { x, y, color: padColor(x, y) }] };
}

function withoutStop                     (theme   , index        )    {
  if (theme.stops.length <= 1) return theme;
  return { ...theme, stops: theme.stops.filter((_, i) => i !== index) };
}

function withTexture                     (theme   , texture              )    {
  return { ...theme, texture, grain: theme.grain || STARTING_NOISE };
}

function startingTheme(swatch        )               {
  const base = padPosition(hexColor(swatch));
  const angle = Math.atan2(base.y - 0.5, base.x - 0.5);
  const radius = Math.max(0.3, Math.hypot(base.x - 0.5, base.y - 0.5));
  const stop = (offset        )            => {
    const x = 0.5 + radius * Math.cos(angle + offset), y = 0.5 + radius * Math.sin(angle + offset);
    return { x, y, color: padColor(x, y) };
  };
  return { stops: [stop(-0.45), stop(0.45)], intensity: 0.6, mode: "auto", grain: 0, texture: "grain", translucency: 1 };
}

function sanitizeColor(v         )                    {
  if (!v || typeof v !== "object") return null;
  const c = v                           ;
  const parts = [c.r, c.g, c.b];
  if (!parts.every((n) => finite(n) && Math.abs(n) < 4)) return null;
  return { r: c.r          , g: c.g          , b: c.b          , a: clamp01(numberOr(c.a, 1)) };
}

function sanitizeLook(v         )                   {
  if (!v || typeof v !== "object") return null;
  const t = v                           ;
  if (!Array.isArray(t.stops)) return null;
  const stops              = [];
  for (const raw of t.stops.slice(0, MAX_SANITIZED_STOPS)) {
    if (stops.length >= MAX_THEME_STOPS) break;
    const s = raw                                  ;
    const color = sanitizeColor(s?.color);
    if (color) stops.push({ color, x: clamp01(numberOr(s .x, 0.5)), y: clamp01(numberOr(s .y, 0.5)) });
  }
  if (!stops.length) return null;
  return {
    stops,
    intensity: clamp01(numberOr(t.intensity, 0.6)),
    grain: clamp01(numberOr(t.grain, 0)),
    texture: THEME_TEXTURES.includes(t.texture                ) ? (t.texture                ) : "grain",
    translucency: clamp01(numberOr(t.translucency, 1)),
    ...(finite(t.angle) ? { angle: ((t.angle % 360) + 360) % 360 } : {}),
  };
}

function sanitizeTheme(v         )                      {
  const look = sanitizeLook(v);
  if (!look) return null;
  const t = v                           ;
  const dark = sanitizeLook(t.dark);
  return { ...look, mode: t.mode === "light" || t.mode === "dark" ? t.mode : "auto", ...(dark ? { dark } : {}) };
}

});
__define("packages/core/src/webStore.ts", function (exports, __require) {
  __export(exports, "isExtensionId", () => isExtensionId);
  __export(exports, "webStoreExtensionId", () => webStoreExtensionId);
  __export(exports, "permissionWarnings", () => permissionWarnings);
                                                                                 

const isExtensionId = (s        ) => /^[a-p]{32}$/.test(s);

function webStoreExtensionId(urlOrId        )                {
  const s = urlOrId.trim();
  if (isExtensionId(s)) return s;
  try {
    const url = new URL(s);
    const store =
      url.hostname === "chromewebstore.google.com" ||
      (url.hostname === "chrome.google.com" && url.pathname.startsWith("/webstore/"));
    if (!store) return null;
    const id = url.pathname.split("/").find(isExtensionId);
    return id ?? null;
  } catch {
    return null;
  }
}

function permissionWarnings(pkg                      )           {
  const warnings           = [];
  const perms = new Set(pkg.permissions);
  const hosts = pkg.hostPermissions.filter((h) => !/^(chrome|chrome-extension|about|data):/.test(h));
  const allHosts = hosts.some((h) => h === "<all_urls>" || /^(\*|https?|wss?):\/\/\*\//.test(h)) || perms.has("debugger");
  if (allHosts || perms.has("proxy") || perms.has("pageCapture") || perms.has("debugger")) {
    warnings.push("Read and change all your data on all websites");
  } else if (hosts.length) {
    const names = [...new Set(hosts.map(hostLabel).filter(Boolean))]            ;
    if (names.length === 1) warnings.push(`Read and change your data on ${names[0]}`);
    else if (names.length === 2) warnings.push(`Read and change your data on ${names[0]} and ${names[1]}`);
    else if (names.length === 3) warnings.push(`Read and change your data on ${names[0]}, ${names[1]}, and ${names[2]}`);
    else if (names.length > 3) warnings.push(`Read and change your data on a number of websites`);
  }
  const clipboard = perms.has("clipboardRead") && perms.has("clipboardWrite");
  if (clipboard) warnings.push("Read and modify data you copy and paste");
  for (const [permission, message] of PERMISSION_WARNINGS) {
    if (clipboard && permission.startsWith("clipboard")) continue;
    if (perms.has(permission)) warnings.push(message);
  }
  if (perms.has("declarativeNetRequest") && !allHosts && !perms.has("declarativeNetRequestWithHostAccess"))
    warnings.push("Block content on any page");
  const browsing = perms.has("history") ? "Read and change your browsing history on all your signed-in devices" : null;
  if (!browsing && (perms.has("tabs") || perms.has("webNavigation")) && !allHosts) warnings.push("Read your browsing history");
  if (browsing) warnings.push(browsing);
  return [...new Set(warnings)];
}

function hostLabel(pattern        )                {
  const m = /^[^:]+:\/\/(\*\.)?([^/]+)/.exec(pattern);
  if (!m) return null;
  return m[1] ? `all ${m[2]} sites` : m[2] ;
}

const PERMISSION_WARNINGS                     = [
  ["bookmarks", "Read and change your bookmarks"],
  ["clipboardRead", "Read data you copy and paste"],
  ["clipboardWrite", "Modify data you copy and paste"],
  ["contentSettings", "Change your settings that control websites' access to features such as cookies, JavaScript, plugins, geolocation, microphone, camera etc."],
  ["desktopCapture", "Capture content of your screen"],
  ["downloads", "Manage your downloads"],
  ["downloads.open", "Open downloaded files"],
  ["geolocation", "Detect your physical location"],
  ["management", "Manage your apps, extensions, and themes"],
  ["nativeMessaging", "Communicate with cooperating native applications"],
  ["notifications", "Display notifications"],
  ["privacy", "Change your privacy-related settings"],
  ["readingList", "Read and change entries in the reading list"],
  ["sessions", "Read your browsing history on all your signed-in devices"],
  ["system.storage", "Identify and eject storage devices"],
  ["tabCapture", "Capture content of your screen"],
  ["tabGroups", "View and manage your tab groups"],
  ["topSites", "Read a list of your most frequently visited websites"],
  ["ttsEngine", "Read all text spoken using synthesized speech"],
  ["webAuthenticationProxy", "Read and change all your data on all websites"],
];

});
__define("packages/core/src/bangList.ts", function (exports, __require) {
  __export(exports, "BANG_LIST_ETAG", () => BANG_LIST_ETAG);
  __export(exports, "BANG_LIST_GENERATED_AT", () => BANG_LIST_GENERATED_AT);
  __export(exports, "BANG_LIST", () => BANG_LIST);
  __export(exports, "BANG_LIST_UNICODE", () => BANG_LIST_UNICODE);
const { default: bangs } = __require("packages/core/src/bangList.json");

const BANG_LIST_ETAG = bangs.etag;
const BANG_LIST_GENERATED_AT = bangs.generatedAt;
const BANG_LIST = bangs.ascii;
const BANG_LIST_UNICODE = bangs.unicode;

});
__define("packages/core/src/bangList.json", function (exports, __require) {
  __export(exports, "default", () => __json);
const __json = {"etag":"\"6ad9e8e9-512a8\"","generatedAt":"2026-10-14T11:11:02.825Z","ascii":"5\tFiverr\tfiverr.com/gigs/search?query={s}\na az amz aus buy amus price amazon\tAmazon.com\twww.amazon.com/s?k={s}\nb bing\tBing\tbing.com/search?q={s}\nd def tfd define idioms dictionary thefreedictionary\tThe Free Dictionary\twww.thefreedictionary.com/{s}\ne eb ebay\teBay\twww.ebay.com/sch/items/?_nkw={s}\nf flickr\tFlickr\twww.flickr.com/search/?q={s}\nh ho hgl hgle hoogle\tHoogle\thoogle.haskell.org/?hoogle={s}&scope=set:stackage\nk kagi\tKagi\tkagi.com/search?q={s}\no\tOneLook.com\tonelook.com/?w={s}&ls=a\nr reddit\tReddit\twww.reddit.com/search?q={s}\ns sp\tStartPage\tstartpage.com/do/metasearch.pl?query={s}\nt syn like thes tref synonym synonyms thesaurus\tThesaurus.com\tthesaurus.com/browse/{s}\nu ud urban urbandictionary\tUrban Dictionary\twww.urbandictionary.com/define.php?term={s}\nw wi wk wiki wikipedia encyclopedia\tWikipedia\twikipedia.org/w/index.php?search={s}\nx twid twit tweet twitter\tX\tx.com/search?q={s}\ny yahoo\tYahoo!\tsearch.yahoo.com/search?p={s}\n./ /. slashdot\tSlashdot\tslashdot.org/index2.pl?fhfilter={s}\n'f frax\tFranskt Lexikon\twww.fransktlexikon.se/{s}\n14\t14-tage-wettervorhersage.de\t14-tage-wettervorhersage.de/suche/?q={s}&lg=de\n1c\t1cak\t1cak.com/search-0-{s}\n3t\tTriTrans (Engelsk)\twww.tritrans.net/cgibin/translate.cgi?spraak=Engelsk&Fra={s}&button=Translate!\n42\t42 Intra\tprofile.intra.42.fr/searches/search?query={s}\n47\t47 News\twww.47news.jp/search?phrase={s}\n4g\t4chan - /g/ - Technology\t4chan.org/g/{s}\n52\tFood52\tfood52.com/recipes/search?q={s}\n5a\tQuintoAndar\twww.quintoandar.com.br/alugar/imovel/{s}/\n5e\tD&D 5e Wiki\tengl393-dnd5th.wikia.com/wiki/Special:Search?query={s}\n8a\t8a.nu\twww.8a.nu/scorecard/Search.aspx?Mode=SIMPLE&AscentType=0&CragName={s}\n91\t91 mobiles\twww.91mobiles.com/topic/{s}/all\n93\tThe Hermetic Library\thermetic.com/index?do=search&id={s}\n9g 9gag\t9gag\t9gag.com/search?query={s}\na2 alt ato alto altto alternative alternativeto\tAlternativeTo.net\talternativeto.net/browse/search/?q={s}\na5\tAngular.io v5\tv5.angular.io/api?query={s}\na6\tAngular.io v6\tv6.angular.io/api?query={s}\na7\tAngular.io v7\tv7.angular.io/api?query={s}\naa\tAmazon Automotive\twww.amazon.com/s/&url=search-alias=automotive&field-keywords={s}\nad askd applese\tApple StackExchange\tapple.stackexchange.com/search?q={s}\nae ali aliexp aliexpress\tAliExpress\twww.aliexpress.com/wholesale?SearchText={s}\naf acr\tAcronym Finder\twww.acronymfinder.com/{s}.html\nag\tAndroid Geeks\twww.android.gs/?s=&q={s}\nah appie alberthein\tAlbert Heijn\twww.ah.nl/zoeken?rq={s}\nak accountkiller\tAccount Killer\twww.accountkiller.com/en/delete-{s}-account\nal an\tAniList\tanilist.co/search/anime?search={s}\nam amaps applemaps\tApple Maps\tmaps.apple.com/?q={s}\nao amazonorders\tAmazon.com order history\twww.amazon.com/your-orders/search?opt=ab&search={s}\nap apnews\tAP News\tapnews.com/search?q={s}\nav avclub\tA.V. Club\twww.avclub.com/search?q={s}\naw archwiki archlinuxit\tArch Linux Wiki\twiki.archlinux.org/index.php?title=Special:Search&search={s}\nax\tandroidxref\tandroidxref.com/5.1.0_r1/search?q={s}\nay\tAboutYou\twww.aboutyou.de/suche?term={s}\nb5\tThe Babylon Project\tbabylon5.wikia.com/wiki/Special:Search?search={s}\nba beer\tBeer Advocate\tbeeradvocate.com/search?q={s}&qt=beer\nbb bitbucket\tBitbucket\tbitbucket.org/repo/all/?name={s}\nbc\tBlockchain\tblockchain.info/search/{s}\nbd\tbaidu\twww.baidu.com/s?wd={s}\nbf buzzfeed\tBuzzFeed\twww.buzzfeed.com/search?q={s}\nbg bgw bible biblegateway\tBibleGateway\twww.biblegateway.com/passage/?search={s}\nbh bhphotovideo\tB&H Photo Video\twww.bhphotovideo.com/c/search?Ntt={s}\nbi bim bimages bingimages\tBing Images\twww.bing.com/images/search?q={s}&go=\nbl bluk\tThe British Library Catalogue\texplore.bl.uk/primo_library/libweb/action/search.do?fn=search&vl(freeText0)={s}\nbm bmaps bingmaps\tBing Maps\twww.bing.com/maps/?q={s}&obox=1\nbn b&n barnesandnoble\tBarnes & Noble\twww.barnesandnoble.com/search?q={s}\nbo\tBoerse Online\twww.boerse-online.de/suchergebnisse?_search={s}\nbp\tBeautiful Pixels\tbeautifulpixels.com/?s={s}\nbq\tBloombergQuint\twww.bloombergquint.com/search?q={s}\nbs\tBing Shopping\twww.bing.com/shop?q={s}\nbt\tMicrosoft/Bing Translator\twww.bing.com/translator?text={s}\nbu bpa bulba bpedia bulbapedia\tBulbapedia\tbulbapedia.bulbagarden.net/w/index.php?title=Special:Search&search={s}\nbv bvideo bvideos bingvideos\tBing Videos\twww.bing.com/videos?q={s}\nbw\tBing Weather\twww.bing.com/weather/forecast?q={s}\nc2\tWiki Wiki Web\tc2.com/cgi/fullSearch?search={s}\nc4 channel4\tChannel 4\twww.channel4.com/search/?q={s}\ncb crunchbase\tCrunchBase\twww.crunchbase.com/textsearch?q={s}\ncc\tOpenverse Creative Commons Search\topenverse.org/search/?q={s}\ncd collins\tCollins Dictionary\twww.collinsdictionary.com/dictionary/english/{s}?showCookiePolicy=true\nce\tCheat Engine Forums\tforum.cheatengine.org/search.php?q={s}\ncg\tCultureGraph\thub.culturegraph.org/search?query={s}\nci\tCodeIgniter\twww.codeigniter.com/user_guide/search.html?q={s}\ncj\tConjour\tconjour.world/?s={s}\nck chef\tChefkoch\twww.chefkoch.de/rs/s0/{s}/Rezepte.html\ncl craigslist\tCraigslist\twww.craigslist.org/search/sss?query={s}\nco cobalt\tcobalt\tcobalt.tools/#{s}\ncp\tCoinPaprika\tcoinpaprika.com/?sort={s}\ncq\tQRZCQ Database\tqrzcq.com/call/{s}\ncr\tcodereview.stackexchange.com\tcodereview.stackexchange.com/search?q={s}\ncs\tCheapShark\twww.cheapshark.com/search?q={s}\nct canadiantire\tCanadian Tire\twww.canadiantire.ca/en/search-results.html?q={s}\ncu ciu cius caniuse\tCan I use...\tcaniuse.com/?search={s}\ncv crossvalidated\tCross Validated (Stats StackExchange)\tstats.stackexchange.com/search?q={s}\ncw\tCodeWars\twww.codewars.com/kata/search/?q={s}\nd2 light lightgg\tLight.gg\twww.light.gg/db/search/?q={s}\nda deviantart\tDeviantArt\twww.deviantart.com/browse/all/?section=&global=1&q={s}\ndb douban\tDouban\tm.douban.com/search/?query={s}\ndc\tDuckDuckGo Community\tduck.co/forum/search?q={s}\ndd dev devdocs\tDevDocs\tdevdocs.io/#q={s}\ndg\tDesiring God\twww.desiringgod.org/search/results?q={s}\ndh dhub docker dockerhub\tDocker Hub\thub.docker.com/search?q={s}\ndi cdi codi\tcollinsdictionary\twww.collinsdictionary.com/dictionary/english/{s}\ndj django\tDjango Docs\tdocs.djangoproject.com/search/?q={s}\ndl\tDesdeLinux\tblog.desdelinux.net/?s={s}\ndm dailymotion\tDailymotion\twww.dailymotion.com/search/{s}\ndn\tDagens Nyheter\twww.dn.se/sok/?q={s}&page=1&sort=relevance\ndo\tDigitalOcean\twww.digitalocean.com/community/search?q={s}\ndq\tDragon Quest Wiki\tdragon-quest.org/w/index.php?search={s}\ndr dribble dribbble\tDribbble\tdribbble.com/search?q={s}\nds standaard\tDe Standaard\twww.standaard.be/zoeken?keyword={s}\ndt dtwiki dthority\tDeskthority Wiki\tdeskthority.net/wiki/index.php?search={s}\ndv\tDictionnaire visuel\twww.ikonet.com/fr/ledictionnairevisuel/static/qc/searchresults?ie=UTF-8&q={s}\ndw\tDramaWiki\twiki.d-addicts.com/index.php?search={s}\ndz deezer\tDeezer\twww.deezer.com/search/{s}\ne2\tEverything 2\teverything2.com/title/{s}?searchy=search\nec eco ecosia\tEcosia\twww.ecosia.org/search?q={s}\neh\tEnglish Heritage\twww.english-heritage.org.uk/search?searchTerm={s}\nei ecim\tEcosia Image Search\twww.ecosia.org/images?q={s}\nej\tTanoshii Japanese English > Japanese\twww.tanoshiijapanese.com/dictionary/index.cfm?j=&e={s}&search=Search+>\nek\tElektronik-Kompendium\twww.elektronik-kompendium.de/service/suchen/suchen.php?q={s}\nem\teBay Motors\tmotors.shop.ebay.com/eBay-Motors-/6000/i.html?_nkw={s}&_trksid=p2050885.m570.l1313&_rdc=1\nen enstex seenglish\tEnglish StackExchange\tenglish.stackexchange.com/search?q={s}\neo ety etym etymo etymology etymonline\tOnline Etymology Dictionary\twww.etymonline.com/search?q={s}\nep ever everi everipedia\tEveripedia\teveripedia.org/wiki/{s}\ner erowid\tErowid\twww.erowid.org/search.php?q={s}\net\tEl Tiempo\twww.eltiempo.es/buscar?q={s}\neu\tEuropean Union\teuropa.eu/search/?QueryText={s}\nev\tElectrek\tcse.google.com/cse?cx=008464549922976904202:3wy4ipwvlno&q={s}\nex examine\tExamine\texamine.com/search/?q={s}\nf1\tF1Zone\twww.f1zone.net/news/index.php?s={s}\nf3\tFrance 3\twww.france3.fr/recherche?s={s}\nf6 fordsix\tThe FordSix Performance Forum\tfordsix.com/search.php?keywords={s}\nfa faff\tFilm Affinity\twww.filmaffinity.com/es/search.php?stext={s}&stype=all\nfb fbk facebook\tFacebook\twww.facebook.com/s.php?q={s}\nfd freedict freedictionary\tFree Dictionary\tfreedictionary.org/?Query={s}&button=Search\nff\tfanfiction.net\twww.fanfiction.net/search.php?type=story&keywords={s}&match=title&sort=0&genreid=0&subgenreid=0&characterid=0&subcharacterid=0&words=0&ready=1&categoryid=0\nfg fangraphs\tFangraphs\twww.fangraphs.com/search?q={s}\nfh file filehippo\tFileHippo\tfilehippo.com/search?q={s}\nfj\tFunnyjunk\tfunnyjunk.com/search/?q={s}\nfk flip flipkart\tFlipkart\twww.flipkart.com/search?q={s}\nfm\tFilmaster\tfilmaster.com/search/?q={s}\nfn\tfoodnetwork.com\twww.foodnetwork.com/search/{s}-\nfo\tFile.org\tfile.org/extension/{s}\nfp fanpop\tFanpop\twww.fanpop.com/search?query={s}\nfs\tFactual News Search\tfactualsearch.news/#/&gsc.q={s}\nft\tFinancial Times\twww.ft.com/search?q={s}\nfv fvz\tFinviz\tfinviz.com/quote.ashx?t={s}\nfw\tForgotten Weapons\twww.forgottenweapons.com/?s={s}\nga googleoz\tGoogle Australia\twww.google.com.au/search?q={s}\nge\tGoogle Encrypted\tgoogle.com/#q={s}\ngf stock gfinance\tGoogle Finance\tfinance.google.com/?q={s}&sa=N&tab=fe\ngh git github\tGitHub\tgithub.com/search?q={s}\ngi gim gimg gimages googleimg googleimages\tGoogle Images\tgoogle.com/search?tbm=isch&q={s}&tbs=imgo:1\ngj googlejp\tGoogle Japan\twww.google.co.jp/search?q={s}\ngk gamekult\tGamekult\twww.gamekult.com/rechercher-jeu.html?q={s}\ngl\tOpenGL\twww.opengl.org/search/?q={s}\ngn gnus gnews\tGoogle News\tnews.google.com/search?q={s}\ngo gma gmailh\tGmail\tmail.google.com/mail/u/0/#search/{s}\ngq\tGQ\twww.gq.com/search?qt=dismax&sort=score+desc&query={s}\ngr\tGoodreads\twww.goodreads.com/search?q={s}\ngs shopping gshopping\tGoogle Shopping\twww.google.com/search?q={s}&udm=28\ngw gwiki gentoo gentoowiki installgentoo\tGentoo Wiki\twiki.gentoo.org/index.php?search={s}\ngy gyear\tGoogle (Past Year)\twww.google.com/search?q={s}&tbs=qdr:y\ngz\tGeekZone\twww.geekzone.fr/?s={s}\nhb humble\tHumblebundle\twww.humblebundle.com/store/search?search={s}\nhc\tHolidayCheck\twww.holidaycheck.de/schnellsuche.php?q={s}\nhd\tHUDOC\thudoc.echr.coe.int/eng#{\"fulltext\":[\"{s}\"],\"documentcollectionid2\":[\"GRANDCHAMBER\",\"CHAMBER\"]}\nhg\tMecurial\twww.mercurial-scm.org/wiki/Mercurial?action=fullsearch&context=180&value={s}&titlesearch=Title\nhh\tHome Hardware\twww.homehardware.ca/search?query={s}\nhj\tHonest John\twww.honestjohn.co.uk/search/?q={s}\nhk\tHackTips\thacktips.it/?s={s}\nhl\tHugelol\thugelol.com/search?q={s}\nhm\tHERE maps\twego.here.com/search/{s}?\nhn newsyc hnsearch searchyc hackernews\tHacker News\thn.algolia.com/?q={s}\nhp\tHP\tsearch.hp.com/query.html?lang=en&submit.x=0&submit.y=0&qt={s}&la=en&cc=us\nhs\tHonyaku Star\thonyakustar.com/en/{s}\nht yu hkt htb hook htube hooktube\tHooktube\thooktube.com/results?search_query={s}\nhv\tHinnavaatlus\twww.hinnavaatlus.ee/search/?Type=products&Query={s}\nhw\tHaloWeb\thalo.umbc.edu/cgi-bin/haloweb/nrc1.pl?display=json&operation=search&keyword={s}\nhx hexpm\tHex.pm\thex.pm/packages?search={s}&sort=downloads\nhy\tHypothes.is Via\tvia.hypothes.is/{s}\ni3\ti3-Technologies\twww.i3-technologies.com/en/resources/knowledge-base/?q={s}\nia wbm wayback archived archiveweb webarchive waybackmachine\tWayback Machine\tweb.archive.org/web/*/{s}\nib\tIndiebound.org\twww.indiebound.org/search/book?keys={s}\nic imperial\tImperial College London\twww.imperial.ac.uk/search/?q={s}\nig igu insta instagram\tInstagram\twww.instagram.com/explore/tags/{s}/\nip\tWhatIsMyIPAddress.com\twhatismyipaddress.com/ip/{s}\nis\tIlmainen Sanakirja\tilmainensanakirja.fi/sanakirja/{s}?\niv itverb\tItalian Verbs\twww.italian-verbs.com/italian-verbs/conjugation.php?verbo={s}\niw\tinstantwatcher\tinstantwatcher.com/search?content_type=1+2&source=1+2+3&q={s}\nja jeopardy\tJ! Archive\twww.j-archive.com/search.php?search={s}\njb\tjupiter broadcasting\twww.jupiterbroadcasting.com/?s={s}\nje\tTanoshii Japanese\twww.tanoshiijapanese.com/dictionary/index.cfm?j={s}&e=&search=Search+>\nji jisho\tJisho.org\tjisho.org/search/{s}\njj\tJinja\tjinja.pocoo.org/docs/2.10/search/?q={s}\njl johnlewis\tJohn Lewis\twww.johnlewis.com/search?search-term={s}\njm joe joemonster\tJoe Monster\tjoemonster.org/search.php?q={s}\njo\tJotrin Electronics\twww.jotrin.com/product/list?keyword={s}\njq jquery\tjQuery Docs\tapi.jquery.com/?ns0=1&s={s}\njr\tJoyReactor\tjoyreactor.cc/search?q={s}\njs mdnjs\tMozilla Developer Network (JS)\tdeveloper.mozilla.org/en-US/search?topic=api&topic=js&q={s}\njv jvd jeux jvcom\tJeuxVideo\twww.jeuxvideo.com/recherche.php?q={s}\njw\tJehovah's Witnesses\twww.jw.org/en/search/?q={s}\nka khan khanacademy\tKhan Academy\twww.khanacademy.org/search?page_search_query={s}\nkd\tKanji Damage\tkanjidamage.com/kanji/search?utf8=%E2%9C%93&q={s}\nkf\tKagi Feedback\tkagifeedback.org/?q={s}\nkh\tKubeapps Hub\thub.kubeapps.com/charts?q={s}\nkj\tKing James Bible Study\twww.biblestudytools.com/search/?q={s}&s=Bibles&t=kjv\nkk\tKubeKings\tkubekings.com/buscar?controller=search&orderby=position&orderway=desc&search_query={s}&submit_search=\nkl\tKabarLinux\tkabarlinux.id/?s={s}\nkm\tKaraoke Mugen\tkara.moe/base/karas?filter={s}\nkn\tKnoema\tknoema.com/search?query={s}\nkp\tKupujemprodajem\twww.kupujemprodajem.com/pretraga?keywords={s}\nks kst kickstarter\tKickstarter\twww.kickstarter.com/projects/search?utf8=%E2%9C%93&term={s}\nkt tr ktr kagit\tKagi Translate\ttranslate.kagi.com/?from=auto&to=en&text={s}\nl1\tLevel 1\tlevel-1.fr/?s={s}\nla\tLangenscheidt (de2en)\tde.langenscheidt.com/deutsch-englisch/search?term={s}\nlb lbx ltr letterboxd\tLetterboxd\tletterboxd.com/search/{s}\nlc laracasts\tLaracasts\tlaracasts.com/search?q={s}\nld\tLongman Dictionary of Contemporary English\twww.ldoceonline.com/search/?q={s}\nle\tUniversity of Leicester\tle.ac.uk/search?q={s}\nlf frontalux\tLesFrontaliers\twww.lesfrontaliers.lu/search?text={s}\nlh lifehack lifehacker\tLifehacker\tlifehacker.com/search?q={s}\nli linkedin\tLinkedIn\twww.linkedin.com/search/results/all/?keywords={s}\nlk lolking\tLolKing\twww.lolking.net/search?name={s}\nll liveleak\tLiveLeak\twww.liveleak.com/browse?q={s}\nlm\tLiveMixtapes\twww.livemixtapes.com/main.php?artist={s}\nln\tLe Newbie\tlenewbie.com/?s={s}\nlp launchpad\tLaunchpad\tlaunchpad.net/+search?field.text={s}\nlq\tLinux Quimper\tforum.linuxquimper.org/search?q={s}\nls\tLittleSis\tlittlesis.org/search?q={s}\nlt libthing librarything\tLibraryThing\twww.librarything.com/search.php?searchtype=work&search={s}\nlu\tLiberty University\twww.liberty.edu/search/?q={s}\nlv\tLivermore library\twww.livermore.lib.ca.us/search/a?searchtype=X&SORT=D&searchscope=7&searcharg={s}\nlw\tLessWrong\tlesswrong.com/search/results?q={s}\nlx\tLexico (Powered by Oxford)\twww.lexico.com/definition/{s}\nm1\tMotor1\twww.motor1.com/search/?q={s}\nma mema malpha startrek memoryalpha\tMemory Alpha\tmemory-alpha.org/index.php?search={s}\nmb musicbrainz\tMusicBrainz (artist)\tmusicbrainz.org/search/textsearch.html?type=artist&query={s}&handlearguments=1\nmc metacritic\tMetacritic\twww.metacritic.com/search/{s}/\nmd msd posh dotnet msdocs\tMicrosoft Docs\tlearn.microsoft.com/en-us/search/?terms={s}\nme\tMass Effect Wiki\tmasseffect.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nmf\tMorguefile\tmorguefile.com/search/morguefile/1/{s}/pop\nmh mhwiki\tThe Monster Hunter Wiki\tmonsterhunter.wikia.com/wiki/index.php?search={s}\nmi myinstants\tmyinstants\twww.myinstants.com/search/?name={s}\nmk\tMechanical Keyboards\tmechanicalkeyboards.com/search.php?switch_id=ALL&size=ALL&keyword={s}\nml\tGoogle Maps Lite\tgoogle.com/maps/search/{s}?force=canvas\nmm macbrit\tMacmillan Dictionary (British)\twww.macmillandictionary.com/dictionary/british/{s}\nmn\tmedicinanet\twww.medicinanet.com.br/pesquisas/{s}.htm\nmo mathoverflow\tMathOverflow\tmathoverflow.net/search?q={s}\nmp mpny menupages\tMenuPages\twww.menupages.com/restaurants/text/{s}/all-areas/all-neighborhoods/all-cuisines/\nmq mapquest\tMapQuest\twww.mapquest.com/?q={s}\nmr\tMac Rumors\twww.macrumors.com/search?s={s}\nms microsoft\tMicrosoft\tsearch.microsoft.com/results.aspx?mkt=en-US&form=MSHOME&setlang=en-US&q={s}\nmt multitran\tMultitran\twww.multitran.com/m.exe?s={s}\nmu macupdate\tMacUpdate\twww.macupdate.com/find/mac/context={s}\nmv\tMyvideo\twww.myvideo.de/Videos_A-Z?searchWord={s}\nmw dic dmw mwd mweb merriamwebster\tMerriam-Webster\twww.merriam-webster.com/dictionary/{s}\nmx\tMxToolbox\tmxtoolbox.com/SuperTool.aspx?action=mx:{s}&run=networktools\nmz\tMittelbayerische Zeitung\twww.mittelbayerische.de/suche/?scope=20000&type=articles,galleries,videos&interval=month&searchterm={s}\nnb\tNasjonalbiblioteket\twww.nb.no/search?q={s}\nnc namecheap\tNamecheap\twww.namecheap.com/domains/registration/results.aspx?domain={s}\nnd\tNotre Dame Library OneSearch\tonesearch.library.nd.edu/primo-explore/search?query=any,contains,{s}&tab=onesearch&search_scope=malc_blended&vid=NDU&lang=en_US&offset=0\nne newegg\tNewegg\twww.newegg.com/Product/ProductList.aspx?Submit=ENE&DEPA=0&Description={s}\nnf net netflix\tNetflix\twww.netflix.com/search?q={s}\nng ng4 angular\tAngular.io\tangular.io/api?query={s}\nnh nhw nethack\tNetHack Wiki\tnethackwiki.com/mediawiki/index.php?search={s}\nni\tNational Instruments\tsearch.ni.com/nisearch/app/main/p/bot/no/ap/global/lang/en/pg/1/q/{s}/\nnk\tNorgesKart\tnorgeskart.no/#!?project=seeiendom&layers=1002,1015&zoom=4&lat=7197864.00&lon=396722.00&sok={s}\nnm\tNexus Mods\twww.nexusmods.com/search?keyword={s}\nnn\tNatural News\twww.naturalnews.com/SearchResults.asp?query={s}&pr=NN\nnp tnp noun thenoun nounproject thenounproject\tThe Noun Project\tthenounproject.com/search/?q={s}\nnr\tNixpkgs Repository\tgithub.com/NixOS/nixpkgs/search?q={s}\nns\tDuckDuckGo (safeoff)\tduckduckgo.com/?q=!safeoff+{s}\nnt\tNewstral\tnewstral.com/search/articles?&q={s}\nnu\tnu.nl\twww.nu.nl/zoeken?q={s}\nnw ninja\tNinjawords\tninjawords.com/{s}\no2\tO2 uk\twww.o2.co.uk/shop/{s}\nob\tOpenBuilds\topenbuilds.com/search/49203883/?q={s}\noc occ\tOpenClassroom Cours\topenclassrooms.com/courses?q={s}\nod\tOxford English Dictionary\twww.oed.com/search/dictionary/?q={s}\noh\tOpen Hub\twww.openhub.net/p?q={s}\nol\tOregonLive\tsearch.oregonlive.com/{s}\non\tGovernment of Ontario\twww.ontario.ca/search/search-results?query={s}\noo ottooffice\tOTTO Office DE\twww.otto-office.com/de/app/search/index?query[query]={s}\nop\tOpenPlaques\topenplaques.org/search?utf8=%E2%9C%93&phrase={s}\nos susepkg opensusesoftware\tOpenSUSE Software Search\tsoftware.opensuse.org/search?q={s}\not\tMicrosoft Office Templates\ttemplates.office.com/en-US/Search/results?query={s}\nou\tThe University of Oklahoma\twww.ou.edu/content/web/search.html?q={s}\nov so sof stack stackoverflow\tStackOverflow\tstackoverflow.com/search?q={s}\now\tOpen Whyd\topenwhyd.org/search?q={s}\nox\tOxford Dictionary\twww.lexico.com/search?utf8=%E2%9C%93&filter=noad&dictionary=en&query={s}\noz\tOZ.by\toz.by/search/?q={s}\np5\tp5.js Reference\tp5js.org/reference/#/p5/{s}\npb pinf pinboard\tPinboard\tpinboard.in/search/?query={s}&mine=Search+Mine\npc\tPresident's Choice\twww.presidentschoice.ca/en_CA/search-page.query@{s}.html\npd\tThe People's Dictionary\tfolkets-lexikon.csc.kth.se/folkets/folkets.en.html#lookup&{s}&0\npf pdfy\tPrintFriendly & PDF\twww.printfriendly.com/print/?source=site&url={s}\npg gutenberg projectgutenberg\tProject Gutenberg\twww.gutenberg.org/ebooks/search/?query={s}\nph producthunt\tProduct Hunt\twww.producthunt.com/search?q={s}\npi\tThe Philadelphia Inquirer\twww.philly.com/philly/search/?search=y&adv=y&searchKeywords={s}&minscore=50&pagesize=20&sites=philly&fields=full&sections=5&queryType=all\npj pris prisjakt\tPrisjakt\twww.prisjakt.nu/search?query={s}\npk peek\tPeekier\tpeekier.com/#!{s}\npm pmd pub pmid pubmed publabs\tPubmed\tpubmed.ncbi.nlm.nih.gov/?term={s}\npn anow\tAmazon Prime Now\tprimenow.amazon.com/search?k={s}\npo\tPrensa Obrera\tprensaobrera.com/buscar?q={s}\npp passapalavra\tPassa Palavra\tpassapalavra.info/?s={s}\npr\tPR Vademecum Argentina\tar.prvademecum.com/?s={s}\nps playstation\tPlaystation\twww.playstation.com/search-results/?q={s}\npu\tPulseUniform - Nursing Uniforms, Medical Scrubs, Lab Coats and Accessories\twww.pulseuniform.com/search.asp?q={s}\npv\tPrime Video\twww.primevideo.com/region/eu/search?phrase={s}&ie=UTF8\npx pxb pixabay\tPixabay\tpixabay.com/en/photos/?q={s}\npy py3 py3k python python3\tPython 3 Docs\tdocs.python.org/3/search.html?q={s}\nqb\tQuimbee\twww.quimbee.com/search?q={s}\nqm qwm\tQwant music search\twww.qwant.com/music/search?q={s}\nqp\tQuip\twww.quip.com/search?q={s}\nqr\tQR Code Search\tapi.qrserver.com/v1/create-qr-code/?qzone=1&data={s}\nqs\tQlik Sense Help\thelp.qlik.com/en-US/search/?q={s}\nqu quora\tQuora\twww.quora.com/search?q={s}\nqw qwt qwant\tQwant\twww.qwant.com/?q={s}\nqz quartz\tQuartz\tqz.com/search/{s}\nr7\tRapid7\twww.rapid7.com/?q={s}\nra retroachievements\tRetroAchievements\tretroachievements.org/search?query={s}\nrb ruby\tCurrent ruby docs\tdocs.ruby-lang.org/en/master/?q={s}\nrc\tReader's Cave\twww.readerscave.com/?s={s}\nrf\tReasonable Faith\twww.reasonablefaith.org/search/results?q={s}\nrg gen rap genius\tGenius\tgenius.com/search?q={s}\nrh\tRobin Hood\trobinhood.com/stocks/{s}\nrj radiojavan\tRadioJavan\twww.radiojavan.com/search?query={s}\nrk\trobokart\twww.robokart.com/index.php?route=product/search&search={s}\nrn\trecruit.net\tindia.recruit.net/search.html?query={s}&location=delhi\nro\tadmin.ch\twww.admin.ch/opc/search/?text={s}&lang=fr&language[]=fr&product[]=ClassifiedCompilation\nrp rpi raspberrypi\tRaspberry Pi\twww.raspberrypi.org/search/{s}\nrr reprap\tRepRap Wiki\treprap.org/mediawiki/index.php?search={s}\nrt rottentomato rottentomatoes\tRotten Tomatoes\twww.rottentomatoes.com/search/?search={s}\nru\tRedUSERS\twww.redusers.com/noticias/?s={s}\nrw rationalwiki\tRationalWiki\trationalwiki.org/w/index.php?search={s}\nrz rhyme\tRhymeZone\twww.rhymezone.com/r/rhyme.cgi?Word={s}&typeofrhyme=perfect&org1=syl&org2=l&org3=y\ns2 smsc ssch semantic\tSemantic Scholar\twww.semanticscholar.org/search?q={s}\ns6 s6all\tSociety6 (all content)\tsociety6.com/search/?q={s}\ns9\tSanctum Nine\tsanctum9.wordpress.com/?s={s}\nsa\tScientific American\twww.scientificamerican.com/search/?q={s}&x=-783&y=-180\nsb\tSwagBucks\twww.swagbucks.com/?t=w&p=1&b=0&f=0&sef=1&q={s}\nsc sound scloud sndcld soundcloud\tSoundCloud\tsoundcloud.com/search?q={s}\nsd slickdeals\tSlickDeals\tslickdeals.net/newsearch.php?q={s}&searcharea=deals&searchin=first\nsf serverfault\tServerFault\tserverfault.com/search?q={s}\nsg sourcegraph\tSourcegraph\tsourcegraph.com/search?q={s}\nsh shodan\tshodan\twww.shodan.io/search?query={s}\nsj\tsitejabber\twww.sitejabber.com/search?q={s}\nsk songkick\tSongkick\twww.songkick.com/search?query={s}\nsl setlist\tSetlist.fm\twww.setlist.fm/search?query={s}\nsm smashingmagazine\tSmashing Magazine\twww.smashingmagazine.com/search-results/?q={s}\nsn\tSoylentNews\tsoylentnews.org/search.pl?query={s}\nsr rds sbr rsub subr reddits sreddit subreddit\tReddit subreddit\twww.reddit.com/r/{s}\nss\tSurreySearch\tsurrey.primo.exlibrisgroup.com/discovery/search?vid=44SUR_INST:44SUR_VU1&tab=Everything&query=any,contains,{s}\nst\tstocktwits\tstocktwits.com/search?q={s}\nsu superuser\tSuperUser\tsuperuser.com/search?q={s}\nsw wsimple simplewiki wikisimple\tSimple English Wikipedia\tsimple.wikipedia.org/w/index.php?search={s}\nsx stex stackexchange\tStack Exchange\tstackexchange.com/search?q={s}\nsy wsyn bighuge\tBig Huge Thesaurus\twords.bighugelabs.com/{s}\nt+\tTermium+\twww.btb.termiumplus.gc.ca/tpv2alpha/alpha-fra.html?lang=fra&i=&index=alt&__index=alt&srchtxt={s}&comencsrch.x=0&comencsrch.y=0\nt3\tT3 Chat\twww.t3.chat/new?q={s}\nta\ttripadvisor\twww.tripadvisor.com/Search?q={s}\ntb tokobagus\tOLX.co.id (Tokobagus)\twww.olx.co.id/halaman/mencari/{s}/search\ntc techcrunch\tTechcrunch\ttechcrunch.com/search/{s}\ntd\tTimeAndDate\twww.timeanddate.com/search/results.html?query={s}\nte tenc\tTreccani Enciclopedia\twww.treccani.it/enciclopedia/tag/{s}/\ntf teflo tflow tensorflow\tTensorFlow\twww.tensorflow.org/s/results/?q={s}\nti tunein\tTuneIn Radio\ttunein.com/search/?query={s}\ntj tacojohns\tTaco John's\twww.tacojohns.com/?s={s}\ntl teamliquid\tTeamliquid\twww.teamliquid.net/forum/search.php?q={s}\ntm trademe\tTrade Me\twww.trademe.co.nz/Browse/SearchResults.aspx?searchString={s}\ntn\tTimes Now\twww.timesnownews.com/latest-news?search={s}\ntp\tThesaurus Plus\tthesaurus.plus/search?q={s}\nts\tTurboSquid\twww.turbosquid.com/Search/Index.cfm?keyword={s}\ntt\tTexas Tribune\twww.texastribune.org/search/?q={s}\ntu\tTU Dresden\ttu-dresden.de/@@search?SearchableText={s}\ntv imbd\tIMBD\twww.imdb.com/find?q={s}&s=all\ntx\tTV Tokyo\twww.tv-tokyo.co.jp/search/?q={s}\ntz\ttimeanddate\twww.timeanddate.com/worldclock/results.html?query={s}\nuc uchi\tUniversity of Chicago Library Catalog\tcatalog.lib.uchicago.edu/vufind/Search/Results?lookfor={s}&type=AllFields\nug tabs gtabs chords ultimateguitar ultimate-guitar\tUltimate Guitar\twww.ultimate-guitar.com/search.php?search_type=title&value={s}\nuh\tuHasselt\twww.uhasselt.be/google-search?q={s}\nul\tUlule\twww.ulule.com/discover/?q={s}\nun\tUnited Nations\tsearch.un.org/search?ie=utf8&site=un_org&output=xml_no_dtd&client=UN_Website_en&num=10&lr=lang_en&proxystylesheet=UN_Website_en&oe=utf8&q={s}&Submit=Go\nup upackages ubuntupack\tUbuntu Packages\tpackages.ubuntu.com/search?keywords={s}\nuq\tUltronomicon\twiki.uqm.stack.nl/script/index.php?search={s}&go=Go&title=Special:Search\nut\tutexas.edu\twww.utexas.edu/search/results?query={s}\nuw uwo\tSSJOY Uncharted waters Korean wiki\twww.ssjoy.org/dho/?vid=&mid=home&act=IS&is_target=all&is_keyword={s}\nux\tUX stackexchange\tux.stackexchange.com/search?q={s}\nv0\tv0\tv0.dev/chat?q={s}\nva vimaw vimawesome\tVim Awesome\tvimawesome.com/?q={s}\nvb\tVedaBase\tvedabase.com/en/search/site/{s}\nvc\tVoucherCodes\twww.vouchercodes.co.uk/search/?q={s}\nve\tVideoETA\tvideoeta.com/search?utf8=%E2%9C%93&keywords={s}\nvf verben\tVerbFormen\twww.verbformen.de/konjugation/?i={s}\nvg\tGoogle (verbatim)\tgoogle.com/search?hl=en&q={s}&tbs=li:1\nvh\tVantagehunt\twww.vantagehunt.com/jobs?search={s}\nvo weo eowiki wikieo vikipedio\tEsperanto Wikipedia\teo.wikipedia.org/w/index.php?search={s}\nvp\tPrice Charting\twww.pricecharting.com/search-products?type=prices&q={s}&go=Go\nvs\tVivid Seats\twww.vividseats.com/Search.action?searchTerm={s}\nvt virustotal\tVirusTotal\twww.virustotal.com/gui/search?query={s}\nvw\tVoid Linux Wiki\twiki.voidlinux.org/index.php?search={s}&title=Special:Search&go=Go\nvy\tVajeh Yab\twww.vajehyab.com/?q={s}\nw0\tWikizero\twww.wikizero.com/search.php?s={s}&lang=en\nw2\tWIKI2\ten.wiki2.org/w/index.php?search={s}\nwa\tWolfram Alpha\twolframalpha.com/input?i={s}\nwb wikibooks\tWikibooks\ten.wikibooks.org/wiki/Special:Search?search={s}\nwc weatherchannel\tThe Weather Channel\twww.weather.com/search/enhancedlocalsearch?where={s}&loctypes=1/5/9/11/13/19/\nwd wdt wikidata\tWikidata\twww.wikidata.org/w/index.php?search={s}\nwe wen w.en enwiki wikien\tWikipedia (English)\ten.wikipedia.org/w/index.php?search={s}\nwf\tfr.wikipedia.org\tfr.wikipedia.org/wiki/Special:Search?search={s}\nwg wu wunderground\tWeather Underground\twww.wunderground.com/cgi-bin/findweather/getForecast?query={s}\nwh whw whow wikihow\twikiHow\twww.wikihow.com/wikiHowTo?search={s}\nwj\tWikipedia in Japanese\tja.wikipedia.org/wiki/{s}\nwl wikileaks\tWikiLeaks\tsearch.wikileaks.org/?q={s}\nwm\tWikipedia mobile\ten.m.wikipedia.org/wiki?search={s}\nwn wikinews\tWikinews\ten.wikinews.org/wiki/Special:Search?search={s}\nwo wetteronline\tWetter Online\twww.wetteronline.de/wetter/{s}\nwp wordpress\tWordPress.org\twordpress.org/search/{s}\nwq quotes\tWikiQuote\ten.wikiquote.org/wiki/Special:Search?search={s}\nwr wrn wren\tWordReference (EN)\twww.wordreference.com/definition/{s}\nws wikisource\tWikisource\ten.wikisource.org/w/index.php?search={s}&title=Special:Search&go=Go\nwt wdic wkten wtionary wictionary\tWiktionary\ten.wiktionary.org/w/index.php?search={s}&title=Special:Search&go=Go\nwv wikivoyage\tWikivoyage\ten.wikivoyage.org/w/index.php?search={s}\nww wwen wikiwand\tWikiWand\twww.wikiwand.com/en/{s}\nwy wkp wykop\tWykop.pl\twww.wykop.pl/szukaj/{s}/?\nwz\tWarpzone e.V.\twww.warpzone.ms/?s={s}\nxf xojo\tXojo Forums\tforum.xojo.com/conversations/all?search={s}\nxl\t!Xtend-Life\twww.xtend-life.com/search-results?q={s}\nxu\tXavier University\twww.xavier.edu/search/?q={s}\ny8\tY8\twww.y8.com/search?utf8=%E2%9C%93&kind=game&q={s}\nyc\tHacker News Search\thn.algolia.com/?query={s}\nyd\tYourDictionary\twww.yourdictionary.com/search/?ydQ={s}\nyf yfinance\tYahoo Finance\tfinance.yahoo.com/quote/{s}\nyg sgd yeast\tSaccharomyces Genome Database\twww.yeastgenome.org/search?q={s}&is_quick=true\nyh\tYandex Haritalar\tyandex.com.tr/harita/?text={s}\nyi\tYahoo Image Search\timages.search.yahoo.com/search/images?p={s}\nyj yjp\tYahoo Japan\tsearch.yahoo.co.jp/search?p={s}\nyn yubnub\tYubnub\tyubnub.org/parser/parse?command={s}\nyo\tYoChicago\tyochicago.com/?s={s}\nyp\tYellowPages\twww.yellowpages.com/search?search_terms={s}\nyv\tYahoo Video Search\tvideo.search.yahoo.com/search/video?p={s}\nyz\tyouzeek\tyouzeek.com/?lng=RU#xPAGE_V3-Artist_?lng=RU&Artist={s}&page=General\nzd\tZelda Dungeon\twww.zeldadungeon.net/?s={s}\nzh\tZero Hedge\twww.zerohedge.com/search-content?search_api_fulltext={s}\nzu zeldauniverse\tZelda Universe\twww.zeldauniverse.net/?s={s}\nzw zeldawiki zeldapedia\tZelda Wiki\tzeldawiki.wiki/w/index.php?search={s}\nzz\tZeroZero\twww.zerozero.pt/search.php?op=all&inputString={s}\n@fb\tFacebook User Page\tfacebook.com/{s}\n/.j\tSlashdot Japan\tslashdot.jp/index2.pl?fhfilter={s}\n0bo bom mojo\tBox Office Mojo\tboxofficemojo.com/search/?q={s}\n101\t101 Domain\twww.101domain.com/domain-availability-search.htm?q={s}&sa.x=0&sa.y=0\n118\tTDC 118\t118.dk/search/go?what={s}\n140\t140journos\t140journos.com/search?q={s}\n144\tb144\tb144.co.il/PrivateResults.aspx?&p_name={s}\n17t\t17TRACK\twww.17track.net/en/track?nums={s}\n180\t180.no\twww.180.no/Search/All?w={s}\n1mg\t1mg\twww.1mg.com/search/all?name={s}\n1p5\tOnePeterFive\tonepeterfive.com/?s={s}\n20m\t20 Minutes\twww.20minutes.fr/search?q={s}\n2hu\tTouhouDB\ttouhoudb.com/Search?filter={s}\n2nn\t2NN\twww.2nn.jp/word/{s}\n2pl\t2player.com\t2player.com/search/?search={s}\n3bm\t3Bmeteo\twww.3bmeteo.com/meteo/{s}\n3da\t3dagogo\t3dagogo.com/search?q={s}\n3dj\t3DJuegos\twww.3djuegos.com/?q={s}&zona=resultados-buscador&ni=1\n4_b 4chrandom\t4chan /b/\tboards.4chan.org/b/catalog#s={s}\n4cc\tImplyingrigged\timplyingrigged.info/w/index.php?search={s}\n4ch\t4chan Board\t4chan.org/{s}\n4ga\t4chan /g/ archive\tarchive.rebeccablacktech.com/g/search/text/{s}/\n4pl 4players\t4players\twww.4players.de/4players.php/suchergebnis/Allgemein/4players/?s={s}\n4sq foursquare\tFoursquare\tfoursquare.com/explore?q={s}\n500 500px\t500px\t500px.com/search?q={s}\n538\tfivethirtyeight.com\tfivethirtyeight.com/?s={s}\n5ch 2channel 5channel\t5channel\tfind.5ch.net/search?q={s}\n5ew\tD&D 5e Wikidot\tdnd5e.wikidot.com/search:site/a/p/q/{s}\n6pm\t6pm.com\twww.6pm.com/search?term={s}\n7tv\t7TV\t7tv.app/emotes?q={s}\n800\t800notes.com\t800notes.com/Phone.aspx/{s}\n80k\t80,000 hours\t80000hours.org/search/?q={s}\n911\t911tabs\twww.911tabs.com/search.php?search={s}&type=band\n95g\t9to5google\tcse.google.com/cse?cx=008464549922976904202:uxmexxzm3k4&q={s}\n990\t990 Search (Foundation Center)\t990finder.foundationcenter.org/990results.aspx?990_type=&fn={s}&st=&zp=&ei=&fy=&action=Search\n999\t999.md\t999.md/ru/search?query={s}\na.t\tArcade Tokyo\tarcade.tokyo/?s={s}\naaa\tAAA\tcareers-calstate.aaa.com/search-results?keywords={s}\naaj\tAll About Jazz\twww.allaboutjazz.com/php/article_center.php?in_artist={s}&in_album=&in_label=&in_author=&in_type=0&orderby=dt_pub\naam\tAAM\tcareers.aam.com/us/en/search-results?keywords={s}\naau amau amazonau\tAmazon Australia\twww.amazon.com.au/s?k={s}\naaw\tAce Attorney Wiki\taceattorney.wikia.com/wiki/{s}\nabb\tABB\tnew.abb.com/search/results#query={s}\nabc\tabcnotation\tabcnotation.com/searchTunes?q={s}\nabe amazonbe\tAmazon Belgium\twww.amazon.com.be/s?k={s}\nabn\tABN Lookup\tabr.business.gov.au/Search.aspx?SearchText={s}\nabr\tAmazon Brazil\twww.amazon.com.br/s?k={s}\nabs\tAllBookstores\twww.allbookstores.com/search?q={s}\naca amca azca am.ca amazonca\tAmazon.ca\twww.amazon.ca/s?k={s}\nace\tAce Hardware\twww.acehardware.com/search?query={s}\nach archch archchine\tArch Chinese\twww.archchinese.com/chinese_english_dictionary.html?find={s}\nacl\tACL Anthology\twww.aclweb.org/anthology/search/?q={s}\nacm\tACM Guide\tdl.acm.org/results.cfm?dlr=GUIDE&query={s}\nacn amcn amazoncn\tAmazon.cn\twww.amazon.cn/s?k={s}\nacs\tACS Publications\tpubs.acs.org/action/doSearch?AllField={s}\nacw\tAnimal Crossing Wikia\tanimalcrossing.wikia.com/wiki/Special:Search?query={s}\nadb\tArquivo da Bola\tarquivodabola.com.br/busca.html?termo={s}\nadc cocoa appledev devapple\tApple Developer Center\tdeveloper.apple.com/search/index.php?q={s}\nade age ama azd a.at a.de ager amde amznde amazonde amazon_de\tAmazon Germany / Austria\twww.amazon.de/s?k={s}\nadf\tApple dev form\tdeveloper.apple.com/forums/search?q={s}\nadi\tADI\twww.adiglobaldistribution.us/search?criteria={s}\nadn\tAnimeDigitalNetwork\tanimedigitalnetwork.fr/video#search={s}\nadr\tAdrenaline\twww.adrenaline.com.br/?s={s}\nads adsbeta\tADS bumblebee\tui.adsabs.harvard.edu/#search/q={s}\nadz\tAudeze\twww.audeze.com/search?q={s}*\naeo\tAmerican Eagle Outfitters\twww.ae.com/search/{s}\naeq\tAE7Q Amateur Extra Query Tools\tae7q.com/query/data/CallHistory.php?CALL={s}\naes aze a.es ames amazones\tAmazon ES\twww.amazon.es/s?k={s}\nafc\tArsenal\twww.arsenal.com/search?search={s}\nafh\tAndroid File Host\tandroidfilehost.com/?w=search&s={s}\nafl\tAdafruit Learn\tlearn.adafruit.com/search?q={s}\nafp afpf\tAFP\twww.afpforum.com/AFPForum/Search/Results.aspx?pn=1&smd=8&fst={s}&fto=7&mui=3&t=2\nafr azf amfr amazonfr\tAmazon.fr\twww.amazon.fr/s?k={s}\naft fruit adafruit\tAdafruit\twww.adafruit.com/search?q={s}\nags\tAdventure Gamers\tadventuregamers.com/games/search?keywords={s}\nagw applegaming applegamingwiki\tApple Gaming Wiki\twww.applegamingwiki.com/w/index.php?search={s}\nahd\tamerican heritage dictionary\tahdictionary.com/word/search.html?q={s}&submit.x=0&submit.y=0\nahk\tAutoHotkey\twww.autohotkey.com/search/search.php?site=4&refine=0&template_demo=phpdig.html&result_page=search.php&search=Go+...&limite=100&option=start&path=docs/&query_string={s}\naie\tAmazon Ireland\twww.amazon.ie/s?k={s}\nain azi a.in amin amznin amazonin amazon.in\tAmazon India\twww.amazon.in/s?k={s}\naip\taip.org\tscitation.aip.org/search?value1={s}&option1=fulltext\nais archiveis\tarchive.is\tarchive.is/search/?q={s}\nait a.it amit amazonit amazon.it\tAmazon.it\twww.amazon.it/s?k={s}\naja\tAl Jazeera America\tamerica.aljazeera.com/search.html?q={s}\najb\tAcha Jogo Barato\twww.achajogobarato.com.br/search.html?query={s}\naje aljazeera intaljazeera\tAl Jazeera\twww.aljazeera.com/search/{s}\nakc\tAmerican Kennel Club\twww.akc.org/?s={s}\naks\tAllKeyShop\twww.allkeyshop.com/blog/catalogue/search-{s}/\nala\talaMaula\twww.alamaula.com/q/{s}/S0\nalb\talibaba\twww.alibaba.com/trade/search?fsb=y&IndexArea=product_en&CatId=&SearchText={s}\nalc eijirou\tAlc Japanese English Dictionary\teow.alc.co.jp/search?q={s}\nalf\tALF Insight\twww.alfinsight.com/app/SearchResults?quickSearch={s}\nalg\tAlgomation\twww.algomation.com/search?q={s}\nall\tAll in One\tall-io.net/?q={s}\nalp pkg pacman\tArch Linux Packages\twww.archlinux.org/packages/?sort=&q={s}\nalw\talpine linux wiki\twiki.alpinelinux.org/w/index.php?search={s}\namd\tAMD\twww.amd.com/en/search/site-search.html#q={s}\namf\tAsk Metafilter\task.metafilter.com/search.mefi?q={s}\namg allmus allmusic\tAll Music\twww.allmusic.com/search/all/{s}\namo fad ffa firefox mozaddon firefoxaddon firefoxaddons\tFirefox Add-ons\taddons.mozilla.org/search/?q={s}\namu applemusic\tApple Music\tmusic.apple.com/us/search?term={s}\nanf\tAbercrombie & Fitch\twww.abercrombie.com/webapp/wcs/stores/servlet/Search?storeId=10051&catalogId=10901&langId=-1&departmentCategoryId=10000&search-field={s}\nani anilist\tAnilist\tanilist.co/search/anime?sort=SEARCH_MATCH&search={s}\nanj\tAction News Jax\twww.actionnewsjax.com/?q={s}\nann animenewsnetwork\tAnime News Network\twww.animenewsnetwork.com/search?q={s}\nanu\tThe Australian National University\tfind.anu.edu.au/search?filter=0&client=anu_frontend&proxystylesheet=anu_frontend&site=default_collection&btnG=Search&q={s}&search1=Go\nanw\tAlgemeen Nederlands Woordenboek\tanw.inl.nl/search?type=simple&q={s}\nao3\tArchive of our Own\tarchiveofourown.org/works/search?utf8=%E2%9C%93&work_search[query]={s}\naoe\tAge of Empires Wiki\tageofempires.wikia.com/wiki/Special:Search?search={s}\naol\tAOL\tsearch.aol.com/aol/search?enabled_terms=&s_it=comsearch&q={s}\naom\tArt of Manliness\twww.artofmanliness.com/?s={s}\napa\tAPA Style\tapastyle.org/search.aspx?query={s}\napc\tAustralia Post Postcode Lookup\tauspost.com.au/search?q={s}\naph\tArcade PreHacks\tArcadePrehacks.com/{s}\napk\tAPK Downloader\tapps.evozi.com/apk-downloader/?id={s}\napl\tApplied Physics Letters\tscitation.aip.org/search?value1={s}&option1=all\napm atompackages\tAtom Packages\tatom.io/packages/search?q={s}\napo\tPale Moon Add-ons\taddons.palemoon.org/search/?terms={s}\napp\tAmazon Prime Pantry\twww.amazon.com/s/search-alias=pantry&field-keywords={s}\naps prl\tAPS Journals\tjournals.aps.org/search?q={s}\napt puc\tUbuntu Packages Search\tpackages.ubuntu.com/search?keywords={s}&searchon=all&suite=all&section=all\nara\tDiari Ara\twww.ara.cat/cercador/?text={s}\narb awerb\tAwesome Ruby (LibHun)\truby.libhunt.com/search?query={s}\nard\tARD Mediathek\twww.ardmediathek.de/ard/search/{s}\nark\tIntel Processor Specification\twww.intel.com/content/www/us/en/search.html#cf-tabfilter=Products&q={s}\narl\tThe Ayn Rand Lexicon\taynrandlexicon.com/searchresults/index.html?q={s}\narr gearr\tGamerEscape\tffxiv.gamerescape.com/wiki/Special:Search?search={s}\nars arstechnica\tArs Technica\tarstechnica.com/search/?q={s}\narx arxiv\tarXiv.org\tarxiv.org/search?query={s}&searchtype=all\nasa\tAwesome SysAdmin (LibHunt)\tsysadmin.libhunt.com/search?query={s}\nasb\tastrobites\tastrobites.org/?s={s}\nash\tAwesome Selfhosted\tselfhosted.libhunt.com/search?query={s}\nask sask\tAsk.com\twww.ask.com/web?q={s}\nasx\tAustralian Securities Exchange\twww.asx.com.au/content/asx/search.html?q={s}\natd\tallthingsd\tallthingsd.com/?s={s}:\nath\tAthletic.net\twww.athletic.net/Search.aspx#?q={s}\nati\tAccess to Insight\twww.accesstoinsight.org/search_results.html?q={s}\natk\tAmerica's Test Kitchen\twww.americastestkitchen.com/search?q={s}\natl\tATL Wiki\tatlwiki.net/Special:Search/{s}\natp\tATP World Tour\twww.atpworldtour.com/Search/Site.aspx?q={s}\nats\tAbove Top Secret\twww.abovetopsecret.com/search.php?q={s}\natt\tAdvanced Tau Tactica\twww.advancedtautactica.com/search.php?keywords={s}\natx\tAtomix.vg\tatomix.vg/?s={s}\nau3\tAutoIt Forums\twww.autoitscript.com/forum/search/?q={s}\naub\tAalborg Universitetsbibliotek\tkbdk-aub.primo.exlibrisgroup.com/discovery/search?query=any,contains,{s}&tab=Everything&search_scope=MyInst_and_CI&vid=45KBDK_AUB:AUB&lang=daprimo_library~2Flibweb~2Faction~2Fsearch.do&offset=0\nauk a.uk amuk azuk amazonuk\tAmazon.co.uk\twww.amazon.co.uk/s?k={s}\naur\tArch User Repository\taur.archlinux.org/packages/?K={s}\navc\tThe A.V. Club\twww.avclub.com/search/?q={s}\navg\tAVG Secure Search\tsearch.avg.com/search?q={s}\navi\tAvicultura\tavicultura.com/?s={s}\navw\tAnevandos Wiki\tanevandos.wikia.com/wiki/Special:Search?query={s}\nawc\tAviation Weather Center\taviationweather.gov/data/metar/?id={s}&hours=0&include_taf=ye\nawd\tAmazon Warehouse Deals\twww.amazon.com/s/url=search-alias=warehouse-deals&field-keywords={s}\naws\tAmazon Web Services\tdocs.aws.amazon.com/search/doc-search.html?searchPath=documentation&searchQuery={s}\nazl azlyrics\tAz Lyrics\tsearch.azlyrics.com/search.php?q={s}\nazm azom\tAZoM\twww.azom.com/search.aspx?q={s}&site=all&fsb=1\nazs\tAZspot\tazspot.net/search/{s}\nb4x\tB4X\twww.b4x.com/android/forum/pages/results/?query={s}\nbab\tBab.la FR\twww.babla.fr/anglais-francais/{s}\nbac\tBuenosAiresConnect\tbuenosairesconnect.com/?s={s}\nbam\tBooks-A-Million\twww.booksamillion.com/search2?query={s}\nbav bavarikon\tbavarikon\tbavarikon.de/search?terms={s}\nbax\tBax-shop\twww.bax-shop.nl/assortiment?keyword={s}&avz=true\nbbb\tBetter Business Bureau\twww.bbb.org/us/Find-Business-Reviews/name/{s}\nbbc\tBBC.co.uk\twww.bbc.co.uk/search/?q={s}\nbbr bkr\tBasketball-Reference\twww.basketball-reference.com/player_search.cgi?search={s}\nbbt\tBB&T Bank\twww.bbt.com/search-results.html?query={s}\nbby bestbuy\tBestbuy\twww.bestbuy.com/site/olspage.jsp?id=pcat17071&type=page&st={s}&sc=Global&cp=1&nrp=15&sp=&qp=&list=n&iht=y&usc=All+Categories&ks=960\nbcc\tBCC\twww.bcc.nl/search?fh_location=//catalog01/nl_NL/channel>{m2ebcc2enl}&search={s}\nbce bdi\tBing dict\tcn.bing.com/dict/search?q={s}\nbcl\tboston.craigslist.org\tboston.craigslist.org/search/sss?query={s}\nbcm\tBrawl Custom Music\twww.brawlcustommusic.com/index.php?song={s}&submit=Search\nbco\tBoard Crucial dot Org\tboardcrewcial.org/search/thread/{s}/\nbcp\tBest Current Practices\ttools.ietf.org/html/bcp{s}\nbct\tBiblioteche civiche torinesi\tbct.comperio.it/opac/search/lst?q={s}\nbcw\tBox Critters Wiki\tboxcritters.wiki/?search={s}\nbdb\tBad Dog Books\tbaddogbooks.com/?s={s}&post_type=product\nbde ding dict-de beolingus\tBEOLINGUS\tdict.tu-chemnitz.de/dings.cgi?query={s}\nbdh\tLe blog du hacker\twww.leblogduhacker.fr/?s={s}\nbel\tBob Enyart Live\tkgov.com/search?query={s}\nbeo\tBeolingus De-en\tdict.tu-chemnitz.de/dings.cgi?service=deen&query={s}\nbeu\tBertholdsson.eu\tbertholdsson.eu/?s={s}\nbfi\tBritish Film Institute\twww.bfi.org.uk/search/search-bfi/{s}\nbfx\tBergfex\twww.bergfex.at/suchen/?q={s}\nbgc\tBankgirot - Search Bankgiro number by Company Name\twww.bankgirot.se/en/sok-bg-nr/?company={s}\nbgg boardgame\tBoard Game Geek\tboardgamegeek.com/geeksearch.php?action=search&objecttype=boardgame&q={s}&B1=Go\nbgl\tBaby Gear Lab\twww.babygearlab.com/search?ftr={s}\nbgn\tBankgirot - Search Bankgiro number\twww.bankgirot.se/en/sok-bg-nr/?bgnr={s}\nbgo\tBankgirot - Search Bankgiro number by Organization Number\twww.bankgirot.se/en/sok-bg-nr/?orgnr={s}\nbgp\tHurricane Electrics Internet Services\tbgp.he.net/search?search[search]={s}&commit=Search\nbgs\tBoard Game Search (Australia)\twww.boardgamesearch.com.au/#!/search/{s}\nbhb bibhub biblehub\tBibleHub\tbiblehub.net/search.php?q={s}\nbho\tBritish History Online\twww.british-history.ac.uk/search?query={s}\nbil billiger\tBilliger.de\twww.billiger.de/search?searchstring={s}\nbio biography\tBiography\twww.biography.com/search?query={s}\nbir bri\tBing Reverse Image Search\twww.bing.com/images/search?q=imgurl:{s}&view=detailv2&iss=sbi\nbiz\tIncFact\tincfact.com/company/search/?q={s}\nbjj\tBJJ Heroes\twww.bjjheroes.com/?s={s}\nbjp\tBJP\twww.bjp.org/search/content?keys={s}\nbkt bli bkit blink blinkit\tBlinkit\tblinkit.com/s/?q={s}\nblb blueletterbible\tBlue Letter Bible\twww.blueletterbible.org/search/search.cfm?Criteria={s}&t=KJV#s=s_primary_0_1\nbld\tBlacks Law Dictionary\tthelawdictionary.org/search2/?q={s}}\nble\tBluetooth LE Wiki\tbluetoothle.wiki/start?do=search&id=start&q={s}\nblf\tBudgetLightForum.com\tbudgetlightforum.com/search?q_as={s}\nblg blenderguru\tBlender Guru\twww.blenderguru.com/?s={s}&submit.x=0&submit.y=0\nblm\tBlogmotion\tblogmotion.fr/?s={s}\nbln\tBlender Nation\twww.blendernation.com/?s={s}\nblx\tBlox.pl\twww.blox.pl/html?page=blogPublicSearch&container_search={s}\nbmj\tThe BMJ\twww.bmj.com/search/advanced/{s}\nbmk\tblendermarket.com\tblendermarket.com/search?q={s}\nbmo mbug bugzilla\tMozilla Bugzilla\tbugzilla.mozilla.org/buglist.cgi?quicksearch={s}\nbmp\tBook My Parts\tbookmyparts.com/?s={s}&post_type=product\nbmr\tBlue Moon Rising\tbluemoonrising.com/?s={s}\nbms bookmyshow\tBookMY Show\tin.bookmyshow.com/search/results/?_s=0.2&search={s}\nbnf\tCatalogue BNF\tcatalogue.bnf.fr/rechercher.do?motRecherche={s}\nbnl\tBing Netherlands\twww.bing.com/search?q={s}&cc=nl\nbnr\tBNR Metal Pages\twww.bnrmetal.com/v5/search/search/{s}\nboi isaac rebirth\tBinding of Isaac: Rebirth Wiki\tbindingofisaacrebirth.wiki.gg/index.php?search={s}\nbol\tbol.com\twww.bol.com/nl/s/?searchtext={s}\nboo susebug\topenSUSE Bugzilla\tbugzilla.opensuse.org/buglist.cgi?quicksearch={s}\nbpi\tBiodegradable Products Institute\tproducts.bpiworld.org/companies?title=&field_industry_category_tid=&field_member_id_value={s}\nbpl\tBackpacking Light\twww.backpackinglight.com/cgi-bin/backpackinglight/search.html?q={s}\nbpm\tSong Bpm\tsongbpm.com/{s}\nbpo bpoi pybug\tPython Bug Tracker\tbugs.python.org/issue?search_text={s}\nbpt\tBrown Paper Tickets\twww.brownpapertickets.com/browse.html?keywords={s}\nbrd\tBoardreader\tboardreader.com/s/{s}.html\nbrk\tBruun Rasmussen Auctioneers\twww.bruun-rasmussen.dk/search.do?q={s}\nbro\tBroPages\tbropages.org/{s}\nbrt brit ebrit britannica\tBritannica.com\twww.britannica.com/search?query={s}\nbs4\tBeautifulsoup\twww.crummy.com/software/BeautifulSoup/bs4/doc/search.html?q={s}\nbsa\tBible Society Australia\twww.biblesociety.org.au/?s={s}&x=0&y=0\nbsb\tBayerische Staatsbibliothek\topacplus.bsb-muenchen.de/discovery/search?query=any,contains,{s}&tab=Everything&search_scope=MyInst_and_CI&vid=49BVB_BSB:VU1&offset=0\nbsc bscan blockscan\tBlockscan\tblockscan.com/home/searchaddress?searchAddress={s}\nbsi\tBusiness Insider\twww.businessinsider.com/s?q={s}\nbsl\tSignBSL\twww.signbsl.com/sign/{s}\nbsp\tblendswap.com\twww.blendswap.com/blends/search?keywords={s}\nbsr\tBlueSkyRotor\twww.blueskyrotor.com/performance/search/index.php?keyword={s}\nbst\tBarbershop Tags\twww.barbershoptags.com/dbpage.php?pg=tags&go=Go&_searchq={s}\nbsw\tBlade and Soul Wiki\tbladeandsoul.gamepedia.com/index.php?search={s}\nbtc\tBlockchain.com\twww.blockchain.com/search?search={s}\nbts dbts dbugs debbug\tDebian Bug Tracking System\tbugs.debian.org/cgi-bin/bugreport.cgi?bug={s}\nbub\tBookBub\twww.bookbub.com/search?search={s}\nbum bakaupdatesmanga\tBaka-Updates Manga\twww.mangaupdates.com/search.html?search={s}\nbuz\twww.buzer.de\twww.buzer.de/s1.htm?a=&g={s}\nbvg\tBVG\tfahrinfo.bvg.de/Fahrinfo/bin/query.bin/?from={s}\nbwc\tBelfry Web Comics\tbelfrycomics.net/pg/?searchtype=Titles&searchpat={s}\nbws\tBWS\tbws.com.au/search?searchTerm={s}\nbxr\tBSD Cross Reference\tbxr.su/search?refs={s}\nbyu\tBrigham Young University\twww.byu.edu/search-all?q={s}\nc++ cxx stl rcpp cplusplus\tcplusplus.com\twww.cplusplus.com/search.do?q={s}\nc21\tChannel21\twww.channel21.de/catalogsearch/result/?q={s}\nc24\tChrono24\twww.chrono24.com/search/index.htm?watchTypes=&query={s}&dosearch=true&searchexplain=1&accessoryTypes=\nc2c\tCamptocamp\twww.camptocamp.org/summits/list/snam/{s}\nc2e\tGoogle Translate (Czech to English)\ttranslate.google.com/#cs/en/{s}\nc74\tCycling '74\tcycling74.com/search?q={s}\ncaa\tCanadian Automobile Association\twww.caa.ca/?s={s}&submit=Search&lang=en\ncad\tCADdetails\twww.caddetails.com/search?q={s}\ncah calvinandhobbes\tCalvin and Hobbes\tmichaelyingling.com/random/calvin_and_hobbes/search.php?phrase={s}\ncam\tUniversity of Cambridge\tsearch.cam.ac.uk/web?query={s}\ncan canada\tCanada.ca\twww.canada.ca/fr/sr/srb.html?q={s}&wb-srch-sub=#wb-land\ncap ccm cmc ccap coin cmcap coinmc coinmarketcap\tCoinMarketCap\tcoinmarketcap.com/search/?q={s}\ncas\tCommon Chemistry (CAS Registry Number)\twww.commonchemistry.org/ChemicalDetail.aspx?ref={s}\ncat iec diec\tInstitut d'Estudis Catalans\tdlc.iec.cat/results.asp?txtEntrada={s}\ncbc\tCBC News\twww.cbc.ca/search?q={s}\ncbd\tChristianbook.com\twww.christianbook.com/Christian/Books/easy_find?Ntt={s}&N=0&Ntk=keywords&action=Search&Ne=0\ncbk\tCarminbook\tcarminbook.com/?s={s}\ncbn\tChristian Broadcasting Network\twww1.cbn.com/cbn-search?search_term={s}&site=default_collection\ncbr\tComic Book Roundup\tcomicbookroundup.com/search_results.php?f_search={s}\ncbs\tArtikelen van het CBS\twww.cbs.nl/nl-nl/zoeken/?query={s}\ncbx choual choualbox\tChoualbox\tchoualbox.com/recherche?q={s}\nccb\tClimbbybike.com\twww.climbbybike.com/climbs_selection.asp?Mountainname={s}\nccc camel\tCamelCamelCamel\tcamelcamelcamel.com/search?sq={s}\nccd\tFoxHollow CCD\thamster.foxhollow.ca/ccd/index.php?keywords={s}\ncck\tcinemaclock\tcinemaclock.com/search?r=bri&m=Vancouver&key={s}\nccl\tCCL\twww.cclonline.com/search/?q={s}\nccp\tCanadian Couch Potato\tcanadiancouchpotato.com/?s={s}&submit=Search\nccu\tCoinCheckup\tcoincheckup.com/coins/{s}\ncda\tCDA\tcda.chronomania.net/search.php?search={s}\ncdc\tCDC\twww.cdc.gov/search.do?queryText={s}\ncdd\tCheapDigitalDownload\tcheapdigitaldownload.com/catalog/search-{s}\ncde\tComputer Desktop Encyclopedia\tlookup.computerlanguage.com/host_app/search?cid=C999999&term={s}&lookup.x=0&lookup.y=0\ncdj\tCDJapan\twww.cdjapan.co.jp/products?q={s}\ncdl\tCollins Dictionaries (English for Learners)\twww.collinsdictionary.com/dictionary/english-cobuild-learners/{s}\ncdm\tCafe del Montenegro\twww.cdm.me/pretraga/{s}\ncdn\tCdn js\twww.cdnjs.com/#/search/{s}\ncdp\tCDP (Carbon Disclosure Project)\twww.cdp.net/en/responses?utf8=%E2%9C%93&queries[name]={s}\ncds\tCDS Portal\tcdsportal.u-strasbg.fr/#{s}\ncdt cth\tCollins English Thesaurus\twww.collinsdictionary.com/dictionary/english-thesaurus/{s}\ncdu\tCDUniverse\twww.cduniverse.com/sresult.asp?HT_Search_Info={s}\ncdw\tCDW\twww.cdw.com/shop/search/result.aspx?key={s}\nceb\teBay: completed listings\twww.ebay.com/csc/items/?_nkw={s}+&LH_Complete=1\ncep\tConsultar CEP\twww.consultarcep.com.br/resultados.html?q={s}\ncev\tBibleGateway: Contemporary English Version\twww.biblegateway.com/quicksearch/?quicksearch={s}&qs_version=CEV\ncex\tCeX\tuk.webuy.com/search/index.php?stext={s}\ncfa\tCFA Institute\twww.cfainstitute.org/en/search#q={s}\ncfb\tChannel Fireball\tstore.channelfireball.com/products/search?query={s}\ncfd\tCold Fusion Docs\tcfdocs.org/{s}\ncfe\tCoding For Entrepreneurs\twww.codingforentrepreneurs.com/search/?q={s}\ncfn cloudformation\tAWS CloudFormation Documentation\tdocs.aws.amazon.com/search/doc-search.html?searchQuery={s}&this_doc_product=AWS+CloudFormation\ncfp\tWikiCFP\twikicfp.com/cfp/servlet/tool.search?q={s}&year=f\ncfr\teCFR\twww.ecfr.gov/cgi-bin/searchECFR?q1={s}\ncge cgerrit\tChromium Review\tchromium-review.googlesource.com/q/{s}\ncgl\tcraigslist\tpittsburgh.craigslist.org/search/sss?query={s}\ncgp\tCatalog of Government Publications\tcatalog.gpo.gov/F?func=find-b&find_code=WRD&request={s}\ncgt\tcgtrader\twww.cgtrader.com/3d-models?keywords={s}\ncgw\tChinese Grammar Wiki\tresources.allsetlearning.com/gramwiki/?search={s}\nchd\tCampHikeDrive\tcamphikedrive.blogspot.com.au/search?q={s}&m=1\nche gws\tChrome Web Store Extensions\tchrome.google.com/webstore/search/{s}?_category=extensions\nchl\tChurch History Library\tcatalog.churchofjesuschrist.org/search/_simple/{s}?lang=eng\nchp computerhope\tComputer Hope\twww.computerhope.com/search2.htm?q={s}\nchs\tSoChain\tchain.so/address/{s}\ncia\tCIA World Factbook\twww.cia.gov/search?q={s}&site=WORLD_FACTBOOK&btnG=Search&x=0&y=0&output=xml_no_dtd&client=CIA&myAction=/search&proxystylesheet=CIA&submitMethod=get&sort=date:D:L:d1&oe=UTF-8&ie=UTF-8&ud=1&exclude_apps=1\ncib\tClassification Internationale des Brevets (2016)\tpatentscope.wipo.int/search/en/result.jsf?query={s}&sortBy=-score\ncie\tPaper.sc\tpaper.sc/search/?as=page&query={s}\ncif\tCinema In Focus\twww.cinemainfocus.com/search?q={s}\ncio\tCompany.info\tcompany.info/organisations/search?q={s}\nciv civilization\tCivilization Wikia\tcivilization.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nck2 ckiiwiki\tCK2Wiki\tck2.paradoxwikis.com/index.php?search={s}\nckt\tCreation Kit\twww.creationkit.com/index.php?search={s}\nclc\tCLC Nederland\tclcnederland.com/producten/zoeken?sq={s}\ncld\tCloudinary\tsupport.cloudinary.com/hc/en-us/search?utf8=%E2%9C%93&query={s}\nclf\tCommand Line Fu\twww.commandlinefu.com/commands/matching/{s}/bys=/sort-by-votes\nclj\tClojureDocs\tclojuredocs.org/search?q={s}\nclr\tClear Linux* Project\tclearlinux.org/search?search={s}\nclu\tCatalogue Leiden University\tcatalogue.leidenuniv.nl/primo-explore/search?query=any,contains,{s}&tab=all_content&search_scope=All_Content&vid=UBL_V1&lang=en_US&offset=0\ncme\tChicago Music Exchange\twww.chicagomusicexchange.com/search?query={s}\ncmi\tCMI Library\tlibrary.cmi.ac.in/cgi-bin/koha/opac-search.pl?q={s}\ncml\tColumbus Metropolitan Library\tcatalog.clcohio.org/polaris/search/searchresults.aspx?term={s}\ncms\tChicago Manual of Style\twww.chicagomanualofstyle.org/search.epl?q={s}\ncnh\tConservative Home\twww.conservativehome.com/?s={s}\ncnm\tCentral New Mexico Community College\twww.cnm.edu/@@gcse-searchresults?q={s}\ncnn\tCNN\twww.cnn.com/search/?q={s}\ncnt\tCasino News Today\tcasinonews.today/?s={s}\ncnz ccnz\tCheapies NZ\twww.cheapies.nz/search/node/{s}\ncog\tCloud of Goods\twww.cloudofgoods.com/s/products?query={s}\ncol\tColourbox\twww.colourbox.com/search/find?q={s}\ncom\tComputernewb Wiki\tcomputernewb.com/w/index.php?search={s}\ncoq\tCoq\tcoq.inria.fr/distrib/current/refman/search.html?q={s}\ncor\tCornish-English Dictionary\twww.cornishdictionary.org.uk/home?locale=en#{s}\ncos\tConsequence of Sound\tconsequenceofsound.net/?s={s}\ncow cbwiki\tCombine OverWiki\tcombineoverwiki.net/index.php?search={s}&title=Special:Search&go=Go\ncpb\tCpu Benchmarks\twww.passmark.com/search/zoomsearch.php?zoom_query={s}\ncpc\tCPC\tcpc.farnell.com/search?st={s}\ncpg cygwin\tCygwin Package Grep\tcygwin.com/cgi-bin2/package-grep.cgi?grep={s}\ncpl\tChicago Public Library\tchipublib.bibliocommons.com/search?&t=title&search_category=title&q={s}\ncpt\tCPT Codes\tcoder.aapc.com/cpt-codes/{s}\ncrc\tChain Reaction Cycles\twww.chainreactioncycles.com/searchresults?descriptionfilter={s}\ncri\tThe Criterion Collection\twww.criterion.com/search#stq={s}\ncrr\tChemistry Reference Resolver\tchemsearch.kovsky.net/index.php?q={s}\ncrs\tCrunchyroll\twww.crunchyroll.com/search?from=&q={s}\ncrt\tcrt.sh\tcrt.sh/?q={s}\ncrw\tClash Royale Wiki\tclashroyale.fandom.com/wiki/Special:Search?query={s}\ncrx cws chrome cstore cwebstore chromestore chromewebstore\tChrome Web Store\tchromewebstore.google.com/search/{s}\ncsa androidcs android-code\tAndroid Code Search\tcs.android.com/search?q={s}\ncsc\tChicken Scheme Chickadee\tapi.call-cc.org/cdoc?q={s}&query-regex=Regexp\ncsi coolstuffinc\tCoolStuffInc\twww.coolstuffinc.com/main_search.php?pa=searchOnName&page=1&resultsPerPage=25&q={s}\ncsm commonsensemedia\tCommon Sense Media\twww.commonsensemedia.org/search/{s}\ncss mdncss\tMozilla Developer Network CSS\tdeveloper.mozilla.org/en-US/search?q={s}&topic=css\ncsu\tCheckShortURL\tcheckshorturl.com/expand.php?u={s}\ncsv\tComputer Service & Vertrieb\twww.csv.de/artsearchresult.php?STICHWORT={s}\ncsw\tChicken Scheme Wiki\twiki.call-cc.org/search?text={s}&ident=\nctd\tCheaper Than Dirt\twww.cheaperthandirt.com/SolrSearchResults.aspx?site=All+Products&num=15&q={s}\nctt\tCTT\twww.ctt.pt/feapl_2/app/open/objectSearch/objectSearch.jspx?objects={s}\nctv\tCTV\twww.ctv.ca/searchResult.aspx?q={s}\ncul\tCornell University Library\tnewcatalog.library.cornell.edu/search?q={s}\ncup\tCambridge University Press\twww.cambridge.org/gb/search?query={s}\ncve\tCommon Vulnerabilities and Exposures (CVE)\twww.cve.org/CVERecord/SearchResults?query={s}\ncvm\tCV Market\twww.cvmarket.lt/joboffers.php?op=search&search[keyword]={s}\ncvo cvofire\tCVO\twww.cvo.co.uk/?s={s}\ncvr\tDanish Central Business Register\tdatacvr.virk.dk/data/visninger?soeg={s}\ncvs\tCVS\twww.cvs.com/search/_/N-0?searchTerm={s}&pt=global\ncwe\tCommon Weakness Enumeration\tcse.google.com/cse?oe=utf8&ie=utf8&source=uds&q={s}&start=0&cx=012899561505164599335:tb0er0xsk_o\ncwj\tCWJobs\twww.cwjobs.co.uk/jobs/{s}\ncwt\tCrossword Tracker\tcrosswordtracker.com/answer/{s}/\ncyb\tCyberlearn\tcyberlearn.hes-so.ch/course/search.php?search={s}\ncye\tChooseyourevent.co.uk\twww.chooseyourevent.co.uk/keywordsearch.asp?searchterms={s}\nczc\tCZC.cz\twww.czc.cz/search?q-fulltext={s}\nd&d dnd dndbeyond\tD&D Beyond\twww.dndbeyond.com/search?q={s}\nd&r\td&r\twww.dr.com.tr/search?q={s}\nd20 srd d20srd\tThe Hypertext d20 SRD\twww.d20srd.org/search.htm?q={s}\nd2w\tDiablo II Wiki\tdiablo2.diablowiki.net/index.php?title=Special:Search&redirs=1&search={s}&fulltext=Search&ns0=1&ns14=1\nd4u\tDatasheet4u\tdatasheet4u.com/share_search.php?sWord={s}\nd66\tD66\td66.nl/?s={s}\ndax ddg duckduckgo\tDuckDuckGo\tduckduckgo.com/?q={s}\ndbd\tDead by Daylight Wiki\tdeadbydaylight.wiki.gg/index.php?search={s}\ndbk\tDatabaze knih\twww.databazeknih.cz/search?q={s}\ndbl\tDiscord Bot List\tdiscordbots.org/search?q={s}\ndbm doubanmovie\tDouban Movie\tmovie.douban.com/subject_search?search_text={s}\ndbo bukdev\tBukkitDev\tdev.bukkit.org/search?search={s}\ndbp\tDropbox Paper\tpaper.dropbox.com/?q={s}\ndbr danbooru\tDanbooru\tdanbooru.donmai.us/posts?tags={s}+rating:safe\ndbv\tDragonbolt Vanguard Wiki\tdragonbolt-vanguard.wikia.com/search?query={s}\ndcc deen dende dictcc dict.cc\tdict.cc\twww.dict.cc/?s={s}\ndcn dicn\tDict.cn Chinese<>English Dictionary\tdict.cn/{s}\ndcp\tDynacase documentation\tdocs.anakeen.com/dynacase/stable/#{s}\ndcr\tdcrainmaker.com\twww.dcrainmaker.com/?s={s}\ndcw\tDCinside wiki\twiki.dcinside.com/wiki/{s}\nddb\tDeutsche Digitale Bibliothek\twww.deutsche-digitale-bibliothek.de/searchresults?query={s}\ndde ddgde\tDuckduckgo Germany\tduckduckgo.com/?kl=de-de&q={s}\nddi dgi dim ddgi dggi ddg-i ddg-img ddg-imgs ddg-pics ddg-image ddg-images ddg-pictures\tDuckDuckGo Images\tduckduckgo.com/?q={s}&iax=images&ia=images\nddn\tDayton Daily News\twww.daytondailynews.com/google-search/?q={s}\nddo dkord ordnet\tDen Danske Ordbog\tordnet.dk/ddo/ordbog?query={s}\ndeb dtr dpkg dpts dpackages debianpack debpackages\tDebian Packages\tpackages.debian.org/search?keywords={s}\ndei\tDeichmann (Deutschland)\twww.deichmann.com/DE/de/shop/search.html?q={s}\ndes\tThe free dictionary ES\tes.thefreedictionary.com/{s}\ndew\tde.wikipedia.org\tde.wikipedia.org/wiki/{s}\ndex\tIndex\tindex.hu/24ora/?word=1&pepe=1&tol=1999-01-01&ig=2016-01-18&s={s}\ndfa\tDog Food Advisor\twww.dogfoodadvisor.com/?s={s}\ndfw dorf dwarf dfwiki\tDwarfFortress Wiki\tdwarffortresswiki.org/index.php?title=Special:Search&search={s}\ndgg\tGG - dejure.org\tdejure.org/gesetze/GG/{s}.html\ndgs\tDe gule sider\twww.degulesider.dk/person/resultat/{s}\ndhc\tHigh Court of Delhi\tdelhihighcourt.nic.in/SiteSearch.asp?zoom_query={s}\ndhg\tDHgate\twww.dhgate.com/wholesale/search.do?act=search&sus=&searchkey={s}\ndhl\tDHL\tmydhl.express.dhl/us/en/tracking.html#/results?id={s}\ndia\tInstant Answers\tduck.co/ia?q={s}\ndie lpm\tLinux.die.net man pages\twww.die.net/search/?q={s}\ndig host\tdig Lookup\tnetworking.ringofsaturn.com/Tools/dig.php?domain=ANY+{s}\ndio invd invid invidio invidious\tInvidious\tinvidio.us/search?q={s}\ndir route groute\tGoogle.de Maps\twww.google.de/maps/dir/{s}\ndis discogs\tDiscogs\twww.discogs.com/search?q={s}&type=all\ndit demauro\tDizionario Internazionale De Mauro\tdizionario.internazionale.it/parola/{s}\ndiy\tDIY Network\twww.diynetwork.com/search/{s}\ndji\tDJI\tstore.dji.com/product-search?q={s}\ndjs\tDiscord.JS Docs\tdiscord.js.org/#/docs/main/stable/search?q={s}\ndkc\tDigikey.ca\twww.digikey.ca/product-search/en?x=-1308&y=-74&lang=en&site=ca&KeyWords={s}\ndkp\tDiksiyonaryo\tdiksiyonaryo.ph/search/{s}\ndky dgky\tDigikey\twww.digikey.com/products/en?keywords={s}\ndlc\tDLCompare\twww.dlcompare.com/search?q={s}\ndlf\tdlf\twww.deutschlandfunk.de/suchergebnisse.448.de.html?search[submit]=1&search[withNews][]=WithNews&search[word]={s}\ndll\tDLL-files.com\twww.dll-files.com/search.php?q={s}\ndlo\tdict.leo.org (german-english)\tdict.leo.org/german-english/{s}\ndmg appsmac macapps appstoremac\tApp Store (Mac)\tapps.apple.com/mac/search?term={s}\ndmi dmiby\tDMI Byvejr\twww.dmi.dk/byindex?by={s}\ndnb\tDeutsche Nationalbibliothek\tportal.dnb.de/opac/simpleSearch?query={s}\ndnf\tDNF Documentation\tdnf.readthedocs.io/en/latest/search.html?q={s}\ndnp\tDer Neue Pauly\treferenceworks.brillonline.com/search?s.q={s}&s.f.s2_parent=s.f.book.der-neue-pauly\ndns\tMXToolbox (dns)\tmxtoolbox.com/SuperTool.aspx?action=a:{s}&run=toolpage\ndnt\tNorwegian Trekking Association\twww.dnt.no/sok/?q={s}\ndnw danawa\tDanawa\tsearch.danawa.com/dsearch.php?query={s}\ndoc\tDoctorOfCredit\twww.doctorofcredit.com/?s={s}\ndog\tCanIGiveMyDog\tcanigivemydog.com/?s={s}\ndoi\tDigital Object Identifier\tdoi.org/{s}\ndom\tMozilla Developer Network (API)\tdeveloper.mozilla.org/en-US/search?topic=api&q={s}\ndot\tDigital Ocean Tutorials\twww.digitalocean.com/community/tutorials?q={s}\ndox\tAmdocs\twww.amdocs.com/search?search={s}\ndpb derpi derpibooru derpibooruorg\tDerpibooru\tderpibooru.org/search?q={s}\ndpc\tDVDpasCher\tdvdpascher.net/recherche/?q={s}\ndpg\tDPG Verhandlungen\twww.dpg-verhandlungen.de/year/2019/conference/regensburg/search?query={s}&submit=Search\ndpi\tDogpile Images\twww.dogpile.com/search/images?q={s}\ndpl deepl\tDeepL Translator\twww.deepl.com/translator#xx/en/{s}\ndpm\tDPM LOL\tdpm.lol/{s}\ndpn\tDogpile News\twww.dogpile.com/search/news?q={s}\ndpr dpreview\tDigital Photgrapy Review\twww.dpreview.com/search/?query={s}\ndpt dicio\tDicio\twww.dicio.com.br/pesquisa.php?q={s}\ndpv\tDogpile Video\twww.dogpile.com/search/video?q={s}\ndpw\tDogpile Web\twww.dogpile.com/search/web?q={s}\ndrf\tDjango REST Framework\twww.django-rest-framework.org/?q={s}\ndro\tRetskrivningsordbogen (dansk)\tdsn.dk/?retskriv={s}\ndrs rs-docs\tDocs.rs - Documentation for Rust packages\tdocs.rs/{s}\nds1 dsw\tDark Souls Wiki\tdarksouls.wiki.fextralife.com/{s}\ndsa\tWiki Aventurica\twiki-aventurica.de/wiki/index.php?title=Spezial:Suche&search={s}\ndsc\tDebian Screenshots\tscreenshots.debian.net/packages?utf8=%E2%9C%93&search={s}\ndsd\tDen Store Danske\twww.denstoredanske.dk/Special:Opslag?q={s}\ndsr\tDota 2 subreddit\twww.reddit.com/r/DotA2/search?q={s}&restrict_sr=on&sort=relevance&t=all\ndst\tDebian Security Tracker\tsecurity-tracker.debian.org/tracker/{s}\ndtc\tDansTonChat\tdanstonchat.com/search.html?search={s}\ndtg\tdata.gouv.fr\twww.data.gouv.fr/search/?q={s}\ndtn\tDiscover the Networks\twww.discoverthenetworks.org/search/?q={s}\ndub\tDub Package Registry\tcode.dlang.org/search?q={s}\nduc\tDuke University Catalog\tfind.library.duke.edu/?search_field=all_fields&q={s}\nduk r-uk\tDuckDuckGo UK\tduckduckgo.com/?q={s}&kah=uk-en&kl=uk-en&ia=web\ndul\tDuke University Libraries\tlibrary.duke.edu/find/all?Ntt={s}\ndvb\tDVB\tm.dvb.de/de/verbindungsauskunft/verbindungen.do?vaform[startname]={s}\ndvp dvlp developpez\tDeveloppez.com\twww.developpez.com/recherche/?q={s}\ndvr\tXbox DVR\txboxdvr.com/gamer/{s}\ndwd\tDeutscher Wetterdienst (WarnWetter)\twww.dwd.de/DE/wetter/warnungen/warnWetter_node.html?ort={s}\ndww tardis\tThe Doctor Who Wiki\ttardis.wiki/wiki/Special:Search?search={s}\ndxn dcom d.com\tDictionary.com\twww.dictionary.com/browse/{s}?s=ts\ndxo\tdxomark.com\twww.dxomark.com/?s={s}\ndxr mozdxr\tMozilla DXR Code Search\tdxr.mozilla.org/mozilla-central/search?q={s}\ndyn\tDynasty Reader\tdynasty-scans.com/search?q={s}\ne-c\te-chords\twww.e-chords.com/search-all/{s}\ne2c\tGoogle Translate (English to Czech)\ttranslate.google.com/#en/cs/{s}\ne5p\tEverything 5 Pounds\twww.everything5pounds.com/en/search/?q=:bestSeller&text={s}\nean\tEAN Search\twww.ean-search.org/perl/ean-search.pl?q={s}\neat ebayat\tebay.at\twww.ebay.at/sch/items/?_nkw={s}\neau ebau ebayau\tebay.com.au\twww.ebay.com.au/sch/items/?_nkw={s}\nebc\tebay (Canada)\twww.ebay.ca/sch/{s}\nebd eatbydate\tEat By Date\teatbydate.com/search/?q={s}\nebe ebbe ebaybe\tebay.be\twww.befr.ebay.be/sch/items/?_nkw={s}\nebg\tEB Games\tebgames.com.au/any/any?q={s}\nebi\tEuropean Bioinformatics Institute\twww.ebi.ac.uk/ebisearch/search.ebi?db=allebi&query={s}\neca ebca ebayca\tebay.ca\twww.ebay.ca/sch/items/?_nkw={s}\nech ebch ebaych\tebay.ch\twww.ebay.ch/sch/items/?_nkw={s}\neci\tEl Corte Ingles\twww.elcorteingles.es/multi-search/?s={s}\necs\tSoton Electronics and Computer Science\tsecure.ecs.soton.ac.uk/kb/search/?q={s}&s=1\nedb\tExploits Database by Offensive Security (exploit-db.com)\twww.exploit-db.com/search/?action=search&description={s}\nedc\tEveryday Carry\teverydaycarry.com/search{s}\nede ebde ebayde\tebay.de\twww.ebay.de/sch/items/?_nkw={s}\nedf\tElite Dangerous Forum\tforums.frontier.co.uk/search.php?do=process&query={s}\nedh\tEl Diario de Hoy\twww.elsalvador.com/search?s={s}\nedm\tedmofy.com\tedmofy.com/?s={s}\nedw\tElite: Dangerous Wiki\telite-dangerous.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nedx\tEdx\twww.edx.org/course?search_query={s}\nees ebes ebayes\tebay (ES)\twww.ebay.es/sch/items/?_nkw={s}\neff\tElectronic Frontier Foundation\twww.eff.org/search/site/{s}\nefr ebfr ebayfr\tebay.fr\twww.ebay.fr/sch/items/?_nkw={s}\neft\tEscape From Tarkov Gamepedia\tescapefromtarkov.gamepedia.com/{s}\nego\tGnome Extensions\textensions.gnome.org/#search={s}\negs\tEpic Games Store\twww.epicgames.com/store/en-US/store-search?q={s}\negt engadget\tEngadget\twww.engadget.com/search/?q={s}\nehk ebhk ebayhk\tebay.com.hk\tshop.ebay.com.hk/?_nkw={s}&_sacat=See-All-Categories\nehu\tEvony Hookups\twww.evonyhookups.info/?s={s}\neic\tEducation in Chemistry\teic.rsc.org/searchresults?qkeyword={s}\neie ebie ebayie\tebay.ie\twww.ebay.ie/sch/items/?_nkw={s}\nein ebin ebayin\tebay.in\tshop.ebay.in/?_nkw={s}&_sacat=See-All-Categories\neit ebit ebayit\tebay.it\twww.ebay.it/sch/items/?_nkw={s}\nejw\tEcon Journal Watch\teconjwatch.org/search/?m=all&q={s}\neka ebaykleinanzeigen\tEbay Kleinanzeigen\twww.ebay-kleinanzeigen.de/s-{s}/k0\nekb\teBay Kleinanzeigen Berlin\tkleinanzeigen.ebay.de/anzeigen/s-berlin/{s}/k0l3331\nekh\teBay Kleinanzeigen Hamburg\twww.ebay-kleinanzeigen.de/s-hamburg/{s}/k0l9409\nekl\teBay Kleinanzeigen Leipzig\twww.ebay-kleinanzeigen.de/s-leipzig/{s}/k0l4233\nelb\tBibleserver (ELB)\twww.bibleserver.com/text/ELB/{s}\nele\tElectron\telectronjs.org/search?q={s}\nelf\tElfetex\twww.elfetex.cz/catalogsearch/result/?q={s}\nell\tEnglish Language Learners\tell.stackexchange.com/search?q={s}\nelm\tElm Search\tklaftertief.github.io/elm-search/?q={s}\nelw wel elwiki wikiel\tGreek Wikipedia\tel.wikipedia.org/w/index.php?search={s}\nelx\tEve Lexicon\tevelexicon.com/term/{s}\nema\tEuropean Medicines Agency\twww.ema.europa.eu/ema/index.jsp?curl=pages/includes/medicines/medicines_landing_page.jsp&searchkwByEnter=true&quickSearch={s}\nemc\tElectronic Medicines Compendium\twww.medicines.org.uk/emc/search?q={s}\nemo\tEmotiyou\twww.emotiyou.com/search/{s}\nemp\tEMP\twww.emp.de/search/{s}/\nemu\tEmulation General Wiki\temulation.gametechwiki.com/index.php?search={s}\nemy ebmy ebaymy\tebay.com.my\tshop.ebay.com.my/?_nkw={s}&_sacat=See-All-Categories\nenc encyclo\tEncyclo\twww.encyclo.nl/begrip/{s}\nenl ebnl ebaynl\tebay.nl\twww.ebay.nl/sch/items/?_nkw={s}\nens ensembl\tEnsembl\twww.ensembl.org/Multi/Search/Results?q={s};site=ensembl\neol\tEncyclopedia of Life\teol.org/search?q={s}&search=Go\neom encyclopediaofmath\tEncyclopedia of Mathematics\twww.encyclopediaofmath.org/index.php?title=Special:Search&search={s}\neop\teune.OP.GG\teune.op.gg/summoner/userName={s}\neor\tEorzea Database\teu.finalfantasyxiv.com/lodestone/playguide/db/search/?q={s}\neos\tEosdigitaal.nl\twww.eosdigitaal.nl/forum/search.php?keywords={s}&terms=all&author=&sc=1&sf=all&sk=t&sd=d&sr=posts&st=0&ch=300&t=0&submit=Zoeken\nepa\tUS Environmental Protection Agency\tsearch.epa.gov/epasearch/?querytext={s}&areaname=&areacontacts=&areasearchurl=&typeofsearch=epa&result_template=#/\nepd\tEpisoDate\twww.episodate.com/search?q={s}\neph ebph ebayph\tebay.ph\tshop.ebay.ph/?_nkw={s}&_sacat=See-All-Categories\nepl ebpl ebaypl\tebay.pl\tshop.ebay.pl/?_nkw={s}&_sacat=See-All-Categories\nepw\tEpisode World\twww.episodeworld.com/search/?searchitem={s}\neq2\tEQ2i\teq2.wikia.com/wiki/Special:Search?query={s}\neqd\tEquestria Daily\twww.google.com/cse?cx=partner-pub-6285692791338183:7732117278&ie=UTF-8&q={s}\neqr\tEQ Resource\teqresource.com/search.php?q={s}\nerf\tERF\twww.erf.de/?node=1097&page=1&NAV_CatSelect=0&NAV_MetaSuchtext={s}\nerl\tErlang Docs\terlang.org/doc/search/?q={s}\nes1\tEthnic Smart Wholesale\twww.ethnicsmart.com/catalogsearch/result/?q={s}\nesg ebsg ebaysg\tebay.com.sg\tshop.ebay.com.sg/?_nkw={s}&_sacat=See-All-Categories\nesh xsh eshell explainshell\texplainshell\texplainshell.com/explain?cmd={s}\neso\tEsolangs\tesolangs.org/w/index.php?search={s}&title=Special:Search\nest\tEmacs Stack Exchange\temacs.stackexchange.com/search?q={s}\nesv\tESV Bible\twww.esv.org/search/?q={s}\netc\tElectronic Theatre Controls\twww.etcconnect.com/Search.aspx?q={s}\netg\tEnter the Gungeon Wiki\tenterthegungeon.wiki.gg/index.php?search={s}\neth etherscan\tEtherScan\tetherscan.io/search?q={s}\netw\tEat The Weeds\twww.eattheweeds.com/?s={s}\neu3\tEuropa Universalis III Wiki\twww.eu3wiki.com/index.php?title=Special:Search&search={s}\neu4 eu4wiki\tEU4 Wiki\teu4.paradoxwikis.com/index.php?search={s}\neuk ebuk ebayuk\tebay.co.uk\twww.ebay.co.uk/sch/items/?_nkw={s}\neut\tEssen und Trinken\twww.essen-und-trinken.de/suche#site=eut&category=Rezept&query={s}&page=1&sorting=relevance\neve\tEve University\twiki.eveuniversity.org/index.php?search={s}\nevo\tEauxvives\twww.eauxvives.org/forum/search.php?keywords={s}\nevs\tEesti-vene\teki.ee/dict/evs/index.cgi?Q={s}\newc\tEternal Warcry: Cards\teternalwarcry.com/cards?query={s}\nexa\tExaSoft\twww.exasoft.cz/default.asp?cls=stoitems&stifulltext_search=and&fulltext={s}\nexp\tIrfanTOOR Exploits\tirfantoor.com/exploits?s={s}\next filext\tFILExt\tfilext.com/file-extension/{s}\neyb\tEat Your Books\twww.eatyourbooks.com/bookshelf?q={s}\nezt\tEasytrieve Document\ttechdocs.broadcom.com/us/en/ca-mainframe-software/devops/ca-easytrieve-report-generator/11-6/search.html?q={s}&page=1\nf64\tF64.ro\twww.f64.ro/{s}\nfab\tFab\tfab.com/search/?q={s}\nfaf\tFilmaffinity\twww.filmaffinity.com/es/advsearch2.php?q={s}:\nfas fonta faicon fontawesome\tFont Awesome\tfontawesome.com/search?q={s}\nfaw flightaware\tFlightAware\tflightaware.com/live/flight/{s}\nfaz\tFrankfurter Allgemeine\twww.faz.net/suche/?query={s}\nfbm\tFacebook Messages\twww.facebook.com/messages/search?action=search-snippet&mquery={s}\nfbp\tFacebook Pages\twww.facebook.com/search/top/?q={s}&type=pages\nfbr\tPro Football Reference\twww.pro-football-reference.com/player_search.fcgi?search={s}\nfbs\tFBSchedules\twww.fbschedules.com/search.php?q={s}\nfcc\tForoCoches\twww.forocoches.com/foro/search.php?do=process&titleonly=1&query={s}\nfda\tFDA\tsearch.usa.gov/search?utf8=%E2%9C%93&affiliate=fda&query={s}&commit=Search\nfdf\tFreshdesk forums\tsupport.freshdesk.com/support/search/topics?term={s}\nfdl feedly\tFeedly\tfeedly.com/i/search/{s}\nfdo\tfreedesktop.org\twww.google.com/search?sitesearch=http://www.freedesktop.org/wiki/&q={s}&gws_rd=ssl\nfds\tFreshdesk solutions\tsupport.freshdesk.com/support/search/solutions?term={s}\nfe7\tFire Emblem Fandom Wiki\tfireemblem.fandom.com/search?query={s}\nfee\tFoundation for Economic Education (FEE)\tfee.org/search/?q={s}\nfeh fehw\tFire Emblem Heroes Wiki\tfeheroes.gamepedia.com/index.php?search={s}\nfer\tUniversity of Zagreb Faculty of Electrical Engineering and Computing\twww.fer.unizg.hr/search?sq={s}&s_skip=0\nfew fewiki\tFire Emblem Wiki\tfireemblemwiki.org/w/index.php?title=Special:Search&search={s}\nfex\tFireside Xpressions\twww.firesidexpressions.com/index.php?route=product/search&search={s}\nffc\tFound Footage Critic\tfoundfootagecritic.com/?s={s}\nffi\tFinder.fi\twww.finder.fi/search?what={s}\nffm\tFast Food Music\tfastfoodmusic.com/?s={s}\nffn\tFanFiction\twww.fanfiction.net/search/?keywords={s}&ready=1&type=story\nffs\tfreefallsupport.com\twww.freefallsupport.com/?s={s}\nffw\tFanfiction.net Writers\twww.fanfiction.net/search.php?type=writer&keywords={s}&match=title&sort=0&genreid=0&subgenreid=0&characterid=0&subcharacterid=0&words=0&ready=1&categoryid=0#\nffz\tFrankerFaceZ\twww.frankerfacez.com/emoticons/?q={s}\nfgf\tFlightgear Forums\twww.flightgear.org/forums/search.php?keywords={s}\nfhq\tFidgetHQ\tfidgethq.com/search?q={s}\nfid\tFile.net\twww.file.net/process/{s}.html\nfim fimfic fimfiction\tFimFiction.net\twww.fimfiction.net/stories?q={s}\nfin\tfinviz.com\tfinviz.com/search.ashx?p={s}\nfip\tFip Radio\twww.fip.fr/player/{s}\nfiu\tFonts in Use\tfontsinuse.com/search?terms={s}\nfkb\tBiblioteket Frederiksberg\tfkb.dk/search/ting/{s}\nfkk\tfkk-freunde\tfkk-freunde.info/search.php?keywords={s}\nfkt felleskatalogen\tFelleskatalogen\tfelleskatalogen.no/medisin/sok?sokord={s}\nfld\tFront Line Defenders\twww.frontlinedefenders.org/en/search/{s}\nfle\tDocCheck Flexikon\tflexikon.doccheck.com/de/Spezial:Suche?q={s}\nflr\tFluidLang subreddit\twww.reddit.com/r/FluidLang/search?q={s}&restrict_sr=on\nflt flutter\tFlutter\tflutter.io/search/?q={s}\nfly\tFlyBase\tflybase.org/search/{s}\nfm4\tRadio FM4\tfm4.orf.at/elasticsearch?query={s}&sort=date\nfma\tFree Music Archive\tfreemusicarchive.org/search/?quicksearch={s}&sort=track_interest\nfmd fashionmodeldirectory\tThe Fashion Model Directory\twww.fashionmodeldirectory.com/search/?q={s}\nfmi\tIlmatieteen Laitos\tilmatieteenlaitos.fi/saa/{s}\nfms\tForomedios\twww.foromedios.com/index.php?app=core&module=search&do=search&andor_type=&sid=&search_app_filters[forums][sortKey]=date&search_app_filters[forums][sortKey]=date&search_app_filters[forums][searchInKey]=&search_term={s}&search_app=forums\nfmx\tFightmatrix\twww.fightmatrix.com/fighter-search/?fName={s}\nfnb\tFanburst\twww.fanburst.com/search?q={s}\nfnd\tfnd\tfnd.io/#/us/search?mediaType=all&term={s}\nfok\tFOK!\tzoeken.fok.nl/zoek/?searchmode=simple&tab=fok&startdate=&enddate=&startdatelast=&enddatelast=&bycreator=&byuser=&orderby=relevance&s_fields[]=titel&s_fields[]=bericht&s_fields[]=reacties&status[]=open&status[]=gesloten&status[]=sticky&status[]=openstick&status[]=centraal&q={s}\nfot\tFotMob\twww.fotmob.com/search?q={s}\nfow\tForce Of Will English Card Database\twww.fowtcg.com/cards?w={s}\nfox\tFox News\twww.foxnews.com/search-results/search?q={s}&submit=Search\nfpo\tfreepatentsonline\twww.freepatentsonline.com/result.html?sort=relevance&srch=top&query_txt={s}&submit=&patents=on\nfps fedpack fedorapkg\tFedora Package Search\tpackages.fedoraproject.org/search?query={s}\nfqm\tFrequent Miler\tfrequentmiler.com/?s={s}\nfrc fgcs frcs fcaesar\tFrag Caesar\twww.frag-caesar.de/lateinwoerterbuch/{s}-uebersetzung.html\nfrg\tFast Replacement Glass\twww.fastreplacementglass.com/index.php?route=product/search&search={s}\nfri\tFrance Inter\twww.franceinter.fr/recherche?q={s}\nfrs freesound\tFreesound\twww.freesound.org/search/?q={s}\nfrw\tFreewave\twww.freewave.at/?s={s}\nfsc\tFutura Sciences\twww.futura-sciences.com/magazines/sciences/recherche/?q={s}\nfsd fsfd\tFree Software Directory\tdirectory.fsf.org/wiki?title=Special:Search&search={s}&fulltext=Search\nfsf\tFree Software Foundation\twww.fsf.org/search?SearchableText={s}\nfsh\tfoodsharing.de\twiki.foodsharing.de/index.php?search={s}\nfsk\tFreeSteamKeys\twww.freesteamkeys.com/search_gcse/?q={s}\nfsm\tFuturism\tfuturism.com/?s={s}\nftb\tOfficial Feed The Beast Wiki\tftb.gamepedia.com/index.php?search={s}\nftk\tFarmacotherapeutisch Kompas\twww.farmacotherapeutischkompas.nl/snelzoeken?zoekterm={s}&domein=geneesmiddelen\nftl\tFtl: Faster Than Light Wiki\tftl.wikia.com/wiki/Special:Search?query={s}\nftn\tFortuneo\twww.fortuneo.fr/recherche?term={s}\nfts\tFinTech Studios\tapollo.fintechstudios.com/search?searchQuery={s}\nftu\tFreeTutorials.Us\twww.freetutorials.us/?s={s}\nftw factorio\tFactorio wiki\twiki.factorio.com/index.php?search={s}&title=Special:Search&go=Go\nfup\tFilmUP.com\tfilmup.com/cgi-bin/search.cgi?ps=10&fmt=long&sy=0&q={s}\nfwb filmweb\tFilmweb\twww.filmweb.pl/search?q={s}\nfwy\tFayerwayer\twww.fayerwayer.com/?q={s}\nfxp\tFXP\twww.fxp.co.il/google.php?q={s}\nfxr\tFreeBSD Cross Reference\tfxr.watson.org/fxr/ident?i={s}\nfye\tFYE\twww.fye.com/search?q={s}\nfyt\tFiyatlab\twww.fiyatlab.com/?s={s}\ng24 gday\tGoogle (Past 24h)\twww.google.com/search?q={s}&tbs=qdr:d\ng2a\tG2A\twww.g2a.com/search?query={s}\ng2p g2play\tg2play\twww.g2play.net/catalogsearch/result/index/?q={s}\ng4y\tgames4you.rs\tgames4you.rs/search-glavni?search_api_views_fulltext={s}\ngab\tGab\tgab.ai/search/{s}\ngae\tGoogle AE\twww.google.ae/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngag\tGirlsAskGuys\twww.girlsaskguys.com/search?q={s}\ngah gethuman\tGetHuman\tgethuman.com/phone-number/search/{s}\ngap\tAnime+\tgraph.anime.plus/{s}\ngar\tGoogle AR\twww.google.com.ar/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngas\tGoogle American Samoa\twww.google.as/search?q={s}\ngat\tGoogle AT\twww.google.at/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngau\tGoogle AU\twww.google.com.au/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngba\tGmail by account\tmail.google.com/mail/u/{s}\ngbc\tGreat British Chefs\twww.greatbritishchefs.com/search2#?pi=1&ps=48&st={s}&orderby=\ngbe\tGoogle BE\twww.google.be/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngbf\tGranblue Fantasy Wiki\tgbf.wiki/index.php?search={s}\ngbk gbm\tGoogle Bookmarks\twww.google.com/bookmarks/l#!q={s}\ngbn\tGAMEBANANA\tgamebanana.com/search?query={s}\ngbo\tGerman-Bash.org\tgerman-bash.org/?searchtext={s}&search_in=both&action=search_\ngbr\tGoogle BR\twww.google.com.br/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngbs\tGigablast Encrypted\tgigablast.org/search?c=main&index=search&q={s}\ngca\tGoogle CA\twww.google.ca/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngcc\tGoogle Images (Commercial Reuse)\twww.google.com/search?tbm=isch&tbs=sur:fmc&as_q={s}\ngch\tGoogle CH\twww.google.ch/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngci gck\tGoogle Cook Islands\twww.google.co.ck/search?q={s}\ngcl\tGoogle CL\twww.google.cl/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngcm gcmap\tGreat Circle Mapper\twww.gcmap.com/mapui?P={s}\ngcn\tGoogle CN\twww.google.cn/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngco\tGoogle CO\twww.google.com.co/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngcp\tGoogle Cloud Platform\tcloud.google.com/s/results/?q={s}\ngcs\tGoogle Cloud Search\tcloudsearch.google.com/cloudsearch/search?q={s}\ngcu\tGoogle Cuba\twww.google.com/search?q={s}&tbs=ctr:countryCU&cr=countryCU\ngcw\tDeutsches Creepypasta Wikia\tde.creepypasta.wikia.com/wiki/Spezial:Suche?query={s}\ngcy\tGoogle Cyprus\twww.google.com.cy/search?q={s}\ngcz\tGoogle CZ\twww.google.cz/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngdd godot\tGodot Docs\tdocs.godotengine.org/en/stable/search.html?q={s}&check_keywords=yes&area=default\ngde\tGoogle DE\twww.google.de/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngdk\tGoogle DK\twww.google.dk/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngds goodsearch\tGoodsearch\twww.goodsearch.com/search-web?keywords={s}\ngdt\tGrand Dictionnaire Terminologique\tgdt.oqlf.gouv.qc.ca/resultat.aspx?terme={s}\ngdv gview gviewer\tGoogle Docs viewer\tdocs.google.com/viewer?url={s}\ngec gecuador\tGoogle Ecuador\twww.google.com.ec/search?safe=active&q={s}\ngee\tGoogle EE\twww.google.ee/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngem gems rubygems\tRubyGems\trubygems.org/search?query={s}\ngeo\tNCBI Gene Expression Omnibus\twww.ncbi.nlm.nih.gov/geo/query/acc.cgi?acc={s}\nges\tGoogle Spain\twww.google.es/search?q={s}\ngex\tgexsi\tsearch.gexsi.com/en/search/?q={s}\ngfa\tPersian Google\twww.google.com/search?hl=fa&q={s}\ngfc\tgreatfirewallofchina.org\tgreatfirewallofchina.org/index.php?siteurl={s}\ngfg geeks\tgeeksforgeeks\twww.geeksforgeeks.org/search/?gq={s}\ngfi\tGoogle finland\twww.google.fi/search?q={s}\ngfk grafikart\tgrafikart\twww.grafikart.fr/search?q={s}\ngfl gflights\tGoogle Flights\twww.google.com/travel/flights/search?q={s}\ngfr\tGoogle FR\twww.google.fr/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\nggb\tGeogebra\twww.geogebra.org/search/{s}\nggd\tGoogle Guadeloupe\twww.google.gp/?gws_rd=ssl#q={s}\nggj\tGlobal Game Jam\tglobalgamejam.org/?q={s}\nghc ghcode\tGitHub Code\tgithub.com/search?q={s}&type=Code\nghd githubdocs\tGitHub Docs\tdocs.github.com/search?query={s}\nghh ghs githubhelp githubsupport\tGitHub Help\tsupport.github.com/?q={s}\nghk\tGoogle HK\twww.google.com.hk/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\nghl\tGroene Hart Lyceum\twww.groenehartscholen.nl/lyceum/?s={s}\nghn\tGitHub Notifications\tgithub.com/notifications?query={s}\nghp\tGitHub Private Search\tgithub.com/search?q=is:private+{s}\nghr ghrepo\tGitHub Repo\tgithub.com/{s}\nght\tGitHub Trending\tgithub.com/trending/{s}\nghu\tGoogle HU\twww.google.hu/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngia\tGIA\twww.gia.edu/cs/Satellite?pagename=GST/Dispatcher&childpagename=GIA/Page/ReportCheck&c=Page&cid=1355954554547&reportno={s}\ngib\tGibiru\tgibiru.com/results.html?q={s}\ngid\tGoogle ID\twww.google.co.id/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngie\tGoogle IE\twww.google.ie/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngii\tGesetze im Internet\twww.gesetze-im-internet.de/cgi-bin/htsearch?config=Gesamt_bmjhome2005&method=and&words={s}\ngik\tGoogle IL\twww.google.co.il/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngin googlein\tGoogle India\twww.google.co.in/search?q={s}\ngip\tGlosbe (itpl)\tglosbe.com/it/pl/{s}\ngir\tDear Computer Google Image Ripper SFW\tdearcomputer.nl/gir/?q={s}&s=8&imgtype=any\ngis\tGoogle Image Search\twww.google.com/search?site=imghp&tbm=isch&q={s}\ngjp\tGoogle JP\twww.google.co.jp/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngkr\tGoogle KR\twww.google.co.kr/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngld glassdoor\tGlassdoor\twww.glassdoor.com/Search/results.htm?keyword={s}\nglk\tGoogle LK\twww.google.lk/search?q={s}\ngln gtin\tGEPIR Suche\twww.gepir.de/?search={s}\nglt\tGoogle LT\twww.google.lt/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\nglu\tGoogle Luxembourg\twww.google.lu/search?q={s}\nglv\tGoogle LV\twww.google.lv/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngmc\tGoogle Maps Classic\twww.google.com/maps?q={s}&output=classic\ngmd mapsr\tGoogle Maps Directions With Two Addresses\twww.google.com/maps/dir/{s}\ngme\tGM electronic\twww.gme.cz/vysledky-vyhledavani?search_keyword={s}\ngmg gmgf\tgreenmangaming.com\twww.greenmangaming.com/search/{s}\ngml\tGML Bokhandel\twww.gml.se/bocker/sok?q={s}\ngmr\tGumraod\tgumroad.com/discover?query={s}\ngmx\tGoogle (mx)\twww.google.com.mx/#q={s}\ngmy\tGoogle MY\twww.google.com.my/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngnb\tBibleserver Gute Nachricht Bibel\twww.bibleserver.com/search/GNB/{s}/1\ngnl\tGoogle NL\twww.google.nl/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngnm\tGoogle News (mobile)\twww.google.com/m/search?site=news&q={s}\ngno\tGoogle NO\twww.google.no/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngns gnes\tGoogle News Spain\twww.google.com/search?q={s}&hl=es&prmd=niv&source=lnms&tbm=nws&sa=\ngnt\tGeneration Nouvelles Technologies\twww.generation-nt.com/s/{s}/\ngnu bash\tGNU Bash Homepage\twww.gnu.org/cgi-bin/estseek.cgi?phrase={s}\ngnz\tGoogle New Zealand\twww.google.co.nz/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngod\tGuts of Darkness\twww.gutsofdarkness.com/god/recherche.php?r1={s}\ngog\tGOG.com\twww.gog.com/games?query={s}\ngol\tGamingOnLinux\twww.gamingonlinux.com/index.php?module=search&q={s}\ngos\tGuru Of Sales\tguruofsales.com/?s={s}\ngot\tGathering of Tweakers\tgathering.tweakers.net/forum/find?keyword={s}\ngov\tUS Government Search\tsearch.usa.gov/search?affiliate=usagov&query={s}\ngpa\tGoogle Play Apps\tplay.google.com/store/search?q={s}&c=apps\ngpb\tGoogle Play Books\tplay.google.com/store/search?c=books&q={s}\ngpe\tGoogle PE\twww.google.com.pe/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngpg\tOpenPGP Key Search\tkeys.openpgp.org/search?q={s}\ngph\tGoogle Philippines\twww.google.com.ph/search?hl=en&q={s}&tbs=ctr:countryPH&cr=countryPH\ngpi\tGlosbe (plit)\tglosbe.com/pl/it/{s}\ngpk gopkg golang\tGo Package Reference\tpkg.go.dev/search?q={s}\ngpl\tGoogle PL\twww.google.pl/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngpo ebuild emerge genpkg ebuilds gentoopkg gpackages\tGentoo Packages\tpackages.gentoo.org/packages/search?q={s}\ngps\tGoogle Product Search\twww.google.com/search?hl=en&tbm=shop&q={s}\ngpt\tGoogle PT\twww.google.pt/search?q={s}\ngq+ gotquestions\tGotQuestions\twww.gotquestions.org/search.php?zoom_query={s}\ngrf\tgoblinrefuge.com\tgoblinrefuge.com/mediagoblin/search/?query={s}\ngri rgi\tGoogle Reverse Image Search\tlens.google.com/uploadbyurl?url={s}\ngro\tGoogle RO\twww.google.ro/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngrp\tGrails Plugins\tplugins.grails.org/?query={s}&submit=Search\ngrs\tGoogle RS\twww.google.rs/search?q={s}\ngru\tGoogle RU\tgoogle.ru/search?hl=ru&q={s}\ngsa\tGSA Advantage\twww.gsaadvantage.gov/advantage/s/search.do?q=0:0{s}&db=0&searchType=1\ngsc gsch gschol papers scholar gscholar googlescholar\tGoogle Scholar\tscholar.google.com/scholar?&q={s}\ngse\tGoogle SE\twww.google.se/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngsg\tGoogle SG\twww.google.com.sg/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngsi\tGoogle SI\twww.google.si/search?q={s}\ngsk\tGoogle SK\twww.google.sk/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngsl\tGoogle SL\twww.google.com.sl/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngsm gsma gsmarena\tGSM Arena\twww.gsmarena.com/results.php3?sName={s}\ngso\tGoogle over StackOverflow\twww.google.com/search?q=+[inurl:http://stackoverflow.com]+{s}\ngsp\tGegenStandpunkt Verlage\tde.gegenstandpunkt.com/artikel/suche?modus=AND&volltextsuche={s}\ngsv\tGoogle Swedish\tgoogle.com/search?hl=sv&q={s}\ngsw\tGreaseSpot Wiki\twiki.greasespot.net/index.php?title=Special:Search&fulltext=Search&search={s}\ngsx\tGoogle Shopping Express\twww.google.com/shopping/express/#SearchResultsPlace:s=0&c=24&q={s}\ngtf\tGlockTalk Forums\twww.glocktalk.com/search/10717176/?q={s}&o=date\ngth\tGoogle TH\twww.google.co.th/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngtm\tGta5-mods\tfr.gta5-mods.com/search/{s}\ngtn\tGoogle Tunisia\twww.google.tn/search?q={s}\ngtr\tGoogle TR\twww.google.com.tr/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngtw\tGoogle TW\twww.google.com.tw/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngua\tGoogle UA\twww.google.com.ua/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\nguk g.uk googleuk\tGoogle UK\twww.google.co.uk/search?q={s}\ngus\tGoogle US\twww.google.com/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngvb\tGoogle Verbatim\tgoogle.com/search?&tbs=li:1&q={s}\ngve\tGoogle VE\twww.google.co.ve/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngvk\tGemeinsamer Verbundkatalog\tgso.gbv.de/DB=2.1/CMD?MATCFILTER=N&MATCSET=N&ACT0=&IKT0=&TRM0=&ACT3=*&IKT3=8183&ACT=SRCHA&IKT=1016&SRT=YOP&TRM={s}\ngvn\tGoogle VN\twww.google.com.vn/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngw2 gw2wiki\tGuild Wars 2 Wiki\twiki.guildwars2.com/index.php?search={s}\ngwi\tGowatchit\tgowatchit.com/search?terms={s}\ngwm\tGirls with muscle\twww.girlswithmuscle.com/images/?name={s}\ngwr\tGuinness World Records\twww.guinnessworldrecords.com/search?term={s}\ngwu\tThe George Washington University\twww.gwu.edu/search/site?search_query={s}\ngww\tGuild Wars Wiki\twiki.guildwars.com/index.php?search={s}\ngza\tGoogle ZA\twww.google.co.za/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngzc\tGoogle Simplified Chinese\twww.google.com/search?q={s}&lr=lang_zh-CN\ngzh giez geizhals giezhals\tGeizhals\twww.geizhals.at/eu/?such={s}\nh2m\tHard2mano\tduckduckgo.com/?q={s}&sites=hard2mano.com\nhac\tHome Assistant Community\tcommunity.home-assistant.io/search?q={s}\nhad hackaday\tHackADay\thackaday.com/?s={s}\nhak\tThe Hydrogenaudio Knowledgebase\twiki.hydrogenaudio.org/index.php?title=Special:Search&search={s}&go=Go\nhal\tHAL\thal.archives-ouvertes.fr/search/index/?q={s}\nhaq\tHakkani\thakkani.org/?term={s}\nhbl\tHufvudstadsbladet\twww.hbl.fi/?s={s}\nhbm\tHeart Bows & Makeup\twww.heartbowsmakeup.com/?s={s}\nhbt\tHome Brew Talk\twww.homebrewtalk.com/search/?keyword={s}\nhbz\tHochschulbibliothekszentrum des Landes Nordrhein-Westfalen\tokeanos-www.hbz-nrw.de/F/?func=find-c&ccl_term=WRD=\"{s}\"\nhcr helium\tHelium Code\tgithub.com/search?type=code&q=repo:imputnet/helium+{s}\nhdb\tHockeydb.com\twww.hockeydb.com/ihdb/stats/find_player.php?full_name={s}\nhdc homedepotca\tHome Depot Canada\twww.homedepot.ca/en/home/search.html?q={s}\nhdl\tHeise Download\twww.heise.de/download/search?terms={s}\nhds\tAll Datasheet Catalog\tsearch.datasheetcatalog.net/key/{s}\nhdt\tHDtracks.com\twww.hdtracks.com/catalogsearch/result/?q={s}\nhdu\tHangzhou Dianzi University Online Judge\tacm.hdu.edu.cn/search.php?field=problem&key={s}\nhdx hode homedepot\tHome Depot\twww.homedepot.com/s/{s}\nheb\tHEB Grocery Company\twww.heb.com/search/?q={s}\nhex color\tColorHexa\twww.colorhexa.com/{s}\nhfd\tHugging Face Datasets\thuggingface.co/datasets?search={s}\nhfm\tHugging Face Models\thuggingface.co/models?search={s}\nhfs\tHifishark\twww.hifishark.com/search?q={s}\nhft\tHarbor Freight Tools\twww.harborfreight.com/search?q={s}\nhfu\tHochschule Furtwangen\twww.hs-furtwangen.de/suche/?L=0&id=207&tx_solr[q]={s}\nhga\tHolbein Gymnasium Augsburg\tholbein-gymnasium.de/index.php/component/search/?searchword={s}\nhgs\tHerold - Gelbe Seiten\twww.herold.at/gelbe-seiten/was_{s}/\nhhc\tHexagon Hot Chocolate\thexagonhotchocolate.wordpress.com/?s={s}\nhi5\tHi5\thi5.com/friend/processHeaderNameSearch.do?searchText={s}\nhio\tHackaday.io\thackaday.io/search?term={s}\nhip\thip pressure cooking\twww.hippressurecooking.com/?s={s}\nhjs howjsay\tHowJSay\thowjsay.com/search?word={s}\nhkg hckg hackage\tHackage\thackage.haskell.org/packages/search?terms={s}\nhkw hkwiki\tHollow Knight Wiki\thollowknight.wiki/mw/index.php?search={s}\nhlb hltb howlongtobeat\tHowLongToBeat\thowlongtobeat.com/?q={s}\nhlj\tHobbyLink Japan\thlj.com/search/go?w={s}\nhln\tHet Laatste Nieuws\twww.hln.be/zoeken?query={s}\nhmo\tHome Manager - Option Search\thome-manager-options.extranix.com/?query={s}&release=master\nhnd\tHacker News (sort by date)\thn.algolia.com/?query={s}&sort=byDate\nhno\thackernoon\thackernoon.com/search?q={s}\nhnu\tHochschule Neu-Ulm\twww.hs-neu-ulm.de/nc/suchergebnisse/?id=1289&L=0&q={s}\nhoh\tHeaven of Horror\twww.heavenofhorror.com/?s={s}\nhol\tKlingon Assault Group\thol.kag.org/a/{s}\nhon\thonto\thonto.jp/netstore/search_10{s}.html?srchf=1&tbty=0\nhou\tHoudini Documentation\tcse.google.com/cse?cx=001106583893786776783:u81vudxhm7a&ie=UTF-8&q={s}&sa=Search&siteurl=www.sidefx.com/docs/houdini/&ref=www.sidefx.com/docs/&ss=504j116288j4\nhpb\tHalf Price Books\twww.hpb.com/products?utf8=%E2%9C%93&keywords={s}\nhpc housepets\tHousepets!\twww.housepetscomic.com/?s={s}\nhpf hpcf\tHousepets! Forums\twww.housepetscomic.com/forums/search.php?keywords={s}\nhpp hpluspedia\tH+Pedia\thpluspedia.org/index.php?search={s}\nhpv\tHeise.de Preisvergleich\twww.heise.de/preisvergleich/?fs={s}\nhro\tHogeschool Rotterdam\twww.hogeschoolrotterdam.nl/zoek/?q={s}\nhrv\tHotelRestoVisio\twww.restovisio.com/search?sq={s}\nhsb\tsoblexx\tsoblexx.de/?cmd=search_soblex&p_w={s}\nhsl\tHelsingin Seudun Liikenne\twww.hsl.fi/search/solr?keywords={s}\nhsw\tHowStuffWorks\tcomputer.howstuffworks.com/search.php?terms={s}\nhtf howtoforge\tHowtoForge\twww.howtoforge.com/trip_search?keys={s}\nhtg howtogeek\tHow-To Geek\twww.howtogeek.com/search/?q={s}\nhtw\tHTW Dresden\twww.htw-dresden.de/suche.html?tx_kesearch_pi1[sword]={s}\nhud\tUniversity of Huddersfield Library\thud.summon.serialssolutions.com/search?ho=t&l=en&fvf=ContentType,Book+Review,t&q={s}&limit=everything\nhum humblebest\tHumble Bundle (Bestselling)\twww.humblebundle.com/store/search?sort=bestselling&search={s}\nhun\tHealthUnlocked\thealthunlocked.com/search/{s}\nhvg\tHVG.hu\thvg.hu/kereses?term={s}&x=0&y=0\nhvv\tHVV\tgeofox.hvv.de/jsf/home.seam?destination={s}\nhwd thr\tThe Hollywood Reporter\twww.hollywoodreporter.com/search/{s}\nhws\tHacking With Swift\twww.hackingwithswift.com/search/{s}\nhwz\tHardware Zone Forums\twww.hardwarezone.com.sg/search/forum/?{s}\nhxh\tHunterpedia\thunterxhunter.wikia.com/wiki/Special:Search?query={s}\nhyp hyperninjas\tHyperNinjas\thyperninjas.com/search?q={s}\nhyt\tHytiva\twww.hytiva.com/search?searchString={s}\niav\tIAV Automotive Engineering\twww.iav.com/search/site/{s}\niaw\tInfinity WIki\tinfinitythewiki.com/en/{s}\nibc\tMTB-News\twww.mtb-news.de/forum/search/12469693/?q={s}&o=relevance\nibd\tInvestor's business daily\tresearch.investors.com/stock-quotes/nasdaq-apple-inc-{s}.htm?fromsearch=1\nibm\tIBM\twww.ibm.com/Search/?q={s}&v=16&en=utf&lang=en&cc=us&Search=Search\nibs\tInternet Bookshop Italia\twww.ibs.it/search/?ts=as&query={s}\nica\tgoogle canada\twww.google.ca/imghp?{s}\nicd\tCode Suche\twww.icd-code.de/suche/icd/recherche.html?sp=0&sp=S{s}\nici\tRadio-Canada\tici.radio-canada.ca/recherche?q={s}\nicm icheckmovies\tiCheckMovies\twww.icheckmovies.com/search/movies/?query={s}\nico\tICObench\ticobench.com/icos?s={s}\nidd\tImpossibile da dimenticare\twww.google.it/cse?cx=partner-pub-5110806989181281:4419033070&q={s}\nide idealo idealode\tIdealo\twww.idealo.de/preisvergleich/MainSearchProductCategory.html?q={s}\nidg\tDoomworld/idgames\twww.doomworld.com/idgames//index.php?search=1&field=title&sort=time&order=desc&word={s}\nidi\tI Do Imaging\tidoimaging.com/programs/fulltext?utf8=%E2%9C%93&Program[fulltext]={s}\nidl\tInteractive Data Language Documentation\twww.nv5geospatialsoftware.com/docs/SearchResults.aspx?q={s}\nids\tInstant Domain Search\tinstantdomainsearch.com/#search={s}\niel\tInspired eLearning Support\tsupport.inspiredelearning.com/help/search/?phrase={s}\niep\tInternet Encyclopedia of Philosophy\twww.iep.utm.edu/{s}\nies\tInglise-eesti\twww.eki.ee/dict/ies/index.cgi?Q={s}\niet\tIET Digital Library\tdigital-library.theiet.org/search?value1={s}&option1=all&option2=contentType&pageSize=20&value2=\niex\tIEX\twww.iex.nl/Zoeken/Default.aspx?q={s}\niga\tIGA Grocery Store\twww.iga.net/en/search?k={s}\nigg indiegogo\tIndiegogo\twww.indiegogo.com/explore?q={s}\nign\tIGN\twww.ign.com/search?q={s}\niid iidrn\tIs It Down Right Now?\twww.isitdownrightnow.com/{s}.html\nilm\tilmeteo.it\twww.ilmeteo.it/meteo/{s}\nimb\timbiomed\twww.imbiomed.com.mx/1/1/articulos.php?method=searchKeyword&keywords={s}\nimd\tIMDb\twww.imdb.com/find?q={s}+&s=all\nimh\tInMotion Hosting Support Center\twww.inmotionhosting.com/support/search?searchword={s}\nims\tInstituto Moreira Salles\tims.com.br/?s={s}\nind\tIndia.com\twww.india.com/searchresult/?q={s}\ning\tING DiBa\twww.ing.de/suche/?query={s}\ninl\tInstituut voor de Nederlandse taal\tivdnt.org/zoeken-in-woordenboeken?w={s}\ninn\tIsrael National News - Arutz Sheva 7\twww.israelnationalnews.com/Search.aspx?string={s}\nino\tInoreader\twww.inoreader.com/search/{s}\ninp\tDDG images excluding Pinterest\tduckduckgo.com/?q=-site:pinterest.com+{s}&iar=images&iax=images&ia=images\nins instructables\tInstructables\twww.instructables.com/howto/{s}\ninv\tinventaire.io\tinventaire.io/search?q={s}\nio9 gizmodo\tGizmodo\tgizmodo.com/search?q={s}\niol\tIOL\twww.iol.co.za/search?q={s}\niop\tInstitute of Physics Science\tiopscience.iop.org/nsearch?terms={s}&searchType=yourSearch\nios\tiOS Developer Library\tdeveloper.apple.com/library/ios/search/?q={s}\niot\tRoomAlert.ro\twww.roomalert.ro/search?q={s}\nipa iapp iosapps appstore iphoneapps\tApp Store (iPhone)\tapps.apple.com/iphone/search?term={s}\nipl\tIPL\twww.iplt20.com/search?term={s}\nips\tInterpersonal Skills\tinterpersonal.stackexchange.com/search?q={s}\nirc\tirc.netsplit.de\tirc.netsplit.de/channels/?chat={s}\nirs\tIRS\tsearch.irs.gov/search?q={s}&proxystylesheet=irs_portals_frontend\nisb\tisbns.net\twww.isbns.net/search/?query={s}\nisc storm\tInternet Storm Center\tisc.sans.edu/ipinfo.html?ip={s}\niso distro distrowatch\tDistroWatch\tdistrowatch.com/table.php?distribution={s}\niss issuu\tIssuu\tissuu.com/search?q={s}\nisw\tInstant Street View\twww.instantstreetview.com/s/{s}\nits\tItsumo Navi\twww.its-mo.com/search/freeword/{s}\nitv\tITV\twww.itv.com/itvplayer/search/term/{s}\nixl\tIXL\tca.ixl.com/search?q={s}\niya ymg\tYandex Images (en)\tyandex.com/images/search?text={s}\njab\tJabong.com\twww.jabong.com/find/{s}\njal\tJAL\twww.jal.co.jp/cgi-bin/jal/insite_search/index.cgi?keyword={s}&collection=jalcojp&charset=shift_jis\njam jamendo\tJamendo\twww.jamendo.com/search?q={s}\njap\tsupport.justaddpower.com\tsupport.justaddpower.com/kb/search/?q={s}\njar\tFindJar.com\twww.findjar.com/index.x?query={s}\njax\tJAX Docs\tjax.readthedocs.io/en/latest/search.html?q={s}\njay\tJaycar\twww.jaycar.com.au/search?text={s}\njbo\tThe Logical Language Group Online Dictionary\tjbovlaste.lojban.org/lookup?Form=lookup.pl1&Strategy=*&Query={s}\njcp\tJava Community Process\tjcp.org/en/jsr/summary?id={s}\njdf\tJournal des femmes\twww.journaldesfemmes.com/s/{s}\njdg\tLe Journal du Geek\twww.journaldugeek.com/?s={s}\njdk java9\tJava Oracle documentation\tdocs.oracle.com/apps/search/search.jsp?category=java&q={s}\njdl\tJD Lighting\twww.jdlighting.com.au/catalogsearch/result/?q={s}\njdn\tJournalDuNet\twww.journaldunet.com/s/{s}\njdw\tJ D Weatherpoon\twww.jdwetherspoon.co.uk/home/pubs/find/{s}\njed\tJoomla Extensions\textensions.joomla.org/extensions/extension/?searchall={s}&filter[tags][]=&filter[core_catid]=&filter[includes]=&filter[versions]=&filter[type]=&filter[hasdemo]=&filter[newupdated]=&filter[score]=&dir=DESC&limitstart=&controller=filter&view=extension&layout=list&Itemid=145&clearorders=0&clearfilters=1\njep\tThe Journal of Economic Perspectives\twww.aeaweb.org/journals/jep/search-results?within[title]=on&within[abstract]=on&within[author]=on&journal=3&q={s}\njfl\tJerry Falwell Library\twww.liberty.edu/library/search-results/?type=all&q={s}\njfm\tJournal of Fluid Mechanics\twww.cambridge.org/core/journals/journal-of-fluid-mechanics/listing?q={s}\njgf\tThe Jazz Guitar Forum\twww.jazzguitar.be/forum/search.php?searchid={s}\njhg\tWebsite des JHG-Traunreut\tjhg-traunreut.de/index.php?q={s}&option=com_finder&view=search\njid jellyneo\tJellyNeo\titems.jellyneo.net/search/?name={s}\njig\tJayIsGames\tjayisgames.com/search/?q={s}\njik\tJisho (kanji search)\tjisho.org/search/{s}%20%23kanji\njit\tJobintree\twww.jobintree.com/emploi?keywords={s}\njiv\tJouwICTvacature\twww.jouwictvacature.nl/vacatures?s={s}\njme\tjMonkeyEngine Forum\thub.jmonkeyengine.org/search?q={s}\njmp\tJemepropose.com\twww.jemepropose.com/annonces?keywords={s}\njnn jovemnerd\tJoven Nerd\tjovemnerd.com.br/?s={s}\njob\tJob.am\tjob.am/hy/jobs?q={s}\njpc\tJPC\twww.jpc.de/s/{s}\njpd\tJapan Dict\twww.japandict.com/?s={s}\njpj\tWe Sell Car Plate Number Online, Malaysia\twww.buycarplate.com/?m=scr&searchval={s}\njpl\tNASA Jet Propulsion Laboratory\twww.jpl.nasa.gov/search.php?q={s}\njqd\tjquery\tapi.jquery.com/{s}/\njqm\tjquerymobile.com\tjquerymobile.com/?s={s}\njqu\tjQuery UI\tjqueryui.com/?s={s}\njra\tJRA\twww.jra.go.jp/search/top/index.html?q={s}\njrs\tJesuit Refugee Service Belgium\tjrsbelgium.org/spip.php?page=recherche&recherche={s}\njsd\tjsDelivr\twww.jsdelivr.com/?query={s}\njso\tJava questions on Stack Overflow\tstackoverflow.com/search?q=[java]+{s}\njsr\tJSR\tjsr.io/packages?search={s}\njtw\tJust The Word\twww.just-the-word.com/api/combinations?word={s}\njvc\tJapanese Verb Conjugator\tjapaneseverbconjugator.com/VerbDetails.asp?txtVerb={s}\njvj\tJapaneseVehicles.com\twww.japanesevehicles.com/stocklist.php?qsearch_kbn=1&lang=en&opt=0&qsearch={s}\njwh justwatch\tJustWatch\twww.justwatch.com/us/search?q={s}\njwi\tJustWatch India\twww.justwatch.com/in/search?q={s}\njwp jwpepper\tJ.W. Pepper Sheet Music\twww.jwpepper.com/sheet-music/search.jsp?keywords={s}\nk8s kubernetes\tKubernetes\tkubernetes.io/search/?q={s}\nkaa kag kai kga kassistant\tKagi Assistant\tkagi.com/assistant?q={s}\nkam\twww.kamusiturki.com\tkamusiturki.com/{s}\nkas kaskus w3kaskus\tKaskus\twww.kaskus.co.id/search?q={s}\nkbb\tKelly Blue Book\twww.kbb.com/search/?source=homepage&query={s}\nkbe\tKagi Bang Explorer\tkbe.smaertness.net/search?q={s}\nkbn\tKorben\tkorben.info/?s={s}\nkbt\tKabutan\tkabutan.jp/stock/?code={s}\nkcl\tKing's College London\twww.kcl.ac.uk/search/search.aspx#/all?term={s}\nkcp\tKaOS\tgithub.com/KaOS-Community-Packages?query={s}\nkdb kxref codekx techmonk\tcode.kx\tcode.kx.com/q/search?query={s}\nkeh\tKEH Camera\twww.keh.com/shop/catalogsearch/result/?q={s}\nker\tThe Linux Kernel Archives\tgit.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/log/?h=v5.0.1&qt=grep&q={s}\nkey\tKeybase\tkeybase.io/{s}\nkfd\tKagi Feedback (Discussions)\tkagifeedback.org/?q={s}\nkfs\tKeyforsteam\twww.keyforsteam.de/catalogue/search-{s}/\nkfz\tKfz-Kennzeichen\twww.kfz-info.net/{s}-kfz-kennzeichen/\nkhi vgm\tKHInsider Video Game Music\tdownloads.khinsider.com/search?search={s}\nkid\tKiddle\twww.kiddle.co/s.php?q={s}\nkim\tKids In Mind\tkids-in-mind.com/?s={s}\nkit\tKIT-Bibliothek\tprimo.bibliothek.kit.edu/primo_library/libweb/action/search.do?mode=Basic&vid=KIT&vl(freeText0)={s}&vl(freeText0)=test&fn=search&tab=kit&srt=date\nkjv\tKing James Bible Online\twww.kingjamesbibleonline.org/search.php?q={s}\nkkc\tKingkiller Wiki\tkingkiller.wiki/w/index.php?search={s}\nkln\tMicKey's Land\tklnavarro.free.fr/spip/spip.php?page=recherche&recherche={s}\nkmc\tKaltura\tknowledge.kaltura.com/search?search_api_views_fulltext={s}\nkmf\tforum.keyboardmaestro.com\tforum.keyboardmaestro.com/search?q={s}\nknf\tKomisja Nadzoru Finansowego PL\twww.knf.gov.pl/wyniki_wyszukiwania?searchText={s}&publicationId=18&sortType=accuracy\nkol kolw\tThe KoLwiki\tkol.coldfront.net/thekolwiki/index.php/Special:Search?search={s}&go=Go\nkon\tKonsolentreff.de\twww.konsolentreff.de/search/1/?q={s}\nkos\tKingOfSat\ten.kingofsat.net/find.php?question={s}&Submit=Zap\nkpe\tKalliope Verbundkatalog\tkalliope.staatsbibliothek-berlin.de/de/search.html?q={s}\nkrl\tKitsap Regional Library\tcatalog.krl.org/polaris/search/searchresults.aspx?ctx=1.1033.0.0.9&type=Keyword&term={s}&by=KW&sort=RELEVANCE&limit=TOM=*&query=&page=0&searchid=1\nkro kroger\tKroger\twww.kroger.com/search?query={s}\nksl\tKSL Classifieds\tclassifieds.ksl.com/search?keyword={s}\nksp kspwiki\tKerbal Space Program Wiki\twiki.kerbalspaceprogram.com/index.php?search={s}\nksu kitsu animes\tKitsu Anime\tkitsu.io/anime?text={s}\nktb ktechbase\tKDE TechBase\ttechbase.kde.org/Special:Search?search={s}&fulltext=Search\nkth\tKTH\twww.kth.se/search/search?q={s}\nktk kotaku\tKotaku\tkotaku.com/search?q={s}\nkts kotus\tKielitoimiston sanakirja\twww.kielitoimistonsanakirja.fi/#/{s}?searchMode=all\nkur\tkurpirkt.lv\twww.kurpirkt.lv/cena.php?q={s}\nkvk\tKamer van Koophandel\twww.kvk.nl/orderstraat/bedrijf-kiezen/?q={s}\nkvr kvraudio\tKVR\twww.kvraudio.com/q.php?search=1&q={s}\nkym meme knowyourmeme\tKnow Your Meme\tknowyourmeme.com/search?utf8=%E2%9C%93&q={s}\nkzs\tKidzSearch\twww.kidzsearch.com/kzsearch.php?q={s}\nl-d\tLegends-Decks\twww.legends-decks.com/search.php?q={s}\nl2d love2d\tLove2D Wiki\twww.love2d.org/w/index.php?search={s}\nl4c\tLeft4Craft\twww.left4craft.org/search.php?keywords={s}\nlac\tLibrary and Archives Canada Collection Search\twww.bac-lac.gc.ca/eng/collectionsearch/Pages/collectionsearch.aspx?q={s}\nlad\tGlosbe\tglosbe.com/la/en/{s}\nlaf feltrinelli\tLaFeltrinelli\twww.lafeltrinelli.it/fcom/it/home/pages/catalogo/searchresults.html?prkw={s}\nlam\tLambdaTest\twww.lambdatest.com/blog/?s={s}\nlar dict-fr larousse\tLarousse French Dictionary\twww.larousse.fr/dictionnaires/francais/{s}\nlas\tLatin Word Study Tool\twww.perseus.tufts.edu/hopper/morph?&la=la&l={s}&la=la\nlat whitl\tWhitaker's Latin\twww.archives.nd.edu/cgi-bin/wordz.pl?keyword={s}\nlau\tLebanese American University\twww.lau.edu.lb/search/index.php?q={s}\nlaw lii\tLegal Information Institute\twww.law.cornell.edu/search/site/{s}\nlaz lzd lzdph lazadaph\tLazada Philippines\twww.lazada.com.ph/catalog/?q={s}\nlbc leboncoin\tLe Bon Coin\twww.leboncoin.fr/recherche/?text={s}\nlbf\tLa bonne formation\tlabonneformation.pole-emploi.fr/toutes-les-formations?motscles={s}\nlbs\tLogos Bible Software\twww.logos.com/products/search?q={s}\nlda\tLangenscheid Deutsch-Arabisch\tde.langenscheidt.com/deutsch-arabisch/search?term={s}\nlde langen\tLangenscheidt\ten.langenscheidt.com/german-english/{s}\nlds\tLDS.org\twww.lds.org/search?lang=eng&query={s}\nleb\tLowEndBox\tlowendbox.com/?s={s}\nlef\tLinguee EN FR\twww.linguee.com/english-french/search?source=french&query={s}\nlen\tMothereff.in Byte Counter\tmothereff.in/byte-counter#{s}\nleo\tdict.leo.org\tdict.leo.org/englisch-deutsch/{s}\nles lies ltrans linesin lingues\tLinguee (es2en)\twww.linguee.es/espanol-ingles/search?source=auto&query={s}\nlet\tLowEndTalk\twww.lowendtalk.com/search?Search={s}\nlfc\tLiverpoolFC sub (old style)\told.reddit.com/r/LiverpoolFC/search?q={s}&restrict_sr=on\nlfm lastfmmusic\tlast.fm music\twww.last.fm/music/{s}/\nlgw\tlibregamewiki\tlibregamewiki.org/index.php?search={s}\nlhv\tLe Hollandais Volant\tlehollandaisvolant.net/?q={s}\nlic\tlinkedin.com/company\twww.linkedin.com/search/results/companies/?keywords={s}\nlim\tLimundo\twww.limundo.com/pretragaLimundo.php?bSearchBox=1&txtPretraga={s}&Submit=\nlin linef\tLinguee (en2fr)\twww.linguee.com/english-french/search?source=auto&query={s}\nlio osl libraries\tlibraries.io\tlibraries.io/search?q={s}\nlit\tluvit.io\tluvit.io/lit.html#{s}\nlkn\tLoKan.jp\tlokan.jp/?s={s}\nlmr latemodelresto latemodelrestoration\tLate Model Restoration\twww.latemodelrestoration.com/Product/Search?q={s}\nlms\tLemma Soft Forums\tlemmasoft.renai.us/forums/search.php?keywords={s}\nlmw\tlostmediawiki\tlostmediawiki.com/index.php?search={s}\nlnp\tLogbuch:Netzpolitik\tlogbuch-netzpolitik.de/?s={s}\nlns listennotes\tListen Notes\twww.listennotes.com/search/?q={s}\nloc\tLibrary of Congress Catalog (loc.gov)\twww.loc.gov/search/?q={s}\nlof\tLearn OmniFocus\tlearnomnifocus.com/?s={s}\nlog logeion\tLogeion\tlogeion.uchicago.edu/{s}\nloh\tLibreOffice Help\thelp.libreoffice.org/index.php?title=Special:Search&profile=default&search={s}&fulltext=Search\nlol\tLocksOnline.co.uk\twww.locksonline.co.uk/index.php?route=product/search&search={s}\nlph\tleifiphysik.de\twww.leifiphysik.de/suche/{s}\nlps\tLaptopSpirit\twww.laptopspirit.fr/search/{s}\nlqw\tLinux Questions Wiki\twiki.linuxquestions.org/index.php?search={s}\nlrb\tThe London Review of Books\twww.lrb.co.uk/search?q={s}\nlse\tLinux Security Expert\tlinuxsecurity.expert/search/?q={s}\nlsg lzdsg\tLazada Singapore\twww.lazada.sg/catalog/?q={s}\nlsi\tLet's sing it\tsearch.letssingit.com/cgi-exe/am.cgi?a=search&l=archive&typeid=2&s={s}\nlsr lilypond\tLilyPond Snippet Repository\tlsr.di.unimi.it/LSR/Search?q={s}\nlta\tLTA\twww.lta.org.uk/search-results/?q={s}\nltb\tLetras BR\twww.letras.mus.br/?q={s}\nltc\tLitecoin Holy Transaction\tlitecoin.holytransaction.com/address/{s}\nlts\tLaToileScoute\twww.latoilescoute.net/spip.php?page=recherche&recherche={s}\nltt\tLinusTechTips Forum\tlinustechtips.com/main/search/?&q={s}\nltu\tLambda the Ultimate\tlambda-the-ultimate.org/search/node/{s}\nlut\tBibleServer Lutherbibel 2017\twww.bibleserver.com/text/LUT/{s}\nlux\tLux Leuphana Bibliothek\tlux.leuphana.de/vufind/Search/Results?lookfor={s}&submit=Suchen\nlvl\tLa vache libre\tla-vache-libre.org/?s={s}\nlwg ludwig\tLudwig\tludwig.guru/s/{s}\nlwn\tLWN.net\tlwn.net/Search/DoSearch?words={s}\nlxr\tLinux Cross Reference\telixir.bootlin.com/linux/latest/ident/{s}\nm4l\tmaxforlive.com\tmaxforlive.com/library/index.php?by=any&q={s}\nmaa\tMathematical Association of America\twww.maa.org/search/node?keys={s}\nmab\tEncyclopaedia metallum\twww.metal-archives.com/search?type=band_name&searchString={s}\nmac macvendor\tMAC address lookup\twww.macvendorlookup.com/search/{s}\nmal malist myanimelist\tMyAnimeList\tmyanimelist.net/anime.php?q={s}\nman archman manpage\tArch manual pages\tman.archlinux.org/search?q={s}&go=Go\nmar\tmarktplaats.nl\tmarktplaats.nl/z.html?query={s}\nmbc\tmybeercellar\twww.mybeercellar.com/?search={s}\nmbe mbevent\tMusicBrainz events\tmusicbrainz.org/search?query={s}&type=event&method=indexed\nmbl\tMusicBrainz labels\tmusicbrainz.org/search?query={s}&type=label&method=indexed\nmbp\tMusicBrainz places\tmusicbrainz.org/search?query={s}&type=place&method=indexed\nmbr mbrelease\tMusicBrainz Releases\tmusicbrainz.org/search?query={s}&type=release\nmbs mdbs\tMapa Interactivo de Buenos Aires\tmapa.buenosaires.gov.ar/buscador/?dir={s}\nmbw\tMusicBrainz work\tmusicbrainz.org/search?query={s}&type=work&method=indexed\nmcb\tMyCallBot\tmycallbot.com/numbers/{s}\nmcc\tMCC\twww.monroecc.edu/search/#gsc.q={s}\nmcf mineforum\tMinecraft Forum\twww.minecraftforum.net/search?search={s}\nmch\tKarten der Schweiz\tmap.geo.admin.ch/?swisssearch={s}\nmck\tMcKesson\tmms.mckesson.com/catalog?query={s}\nmcm mkm mtgcm magiccardmarket\tMagic Card Market\twww.cardmarket.com/en/Magic/Products/Search?searchString={s}\nmcr\tMeta Crawler\twww.metacrawler.com/search/web?fcoid=417&fcop=topnav&fpid=2&om_nextpage=True&q={s}\nmcs\tMovie-Censorship.com\twww.movie-censorship.com/list.php?s={s}\nmcu\tMarvel Cinematic Universe wiki\tmarvelcinematicuniverse.wikia.com/wiki/Special:Search?query={s}\nmcv\tMovieCovers\tmoviecovers.com/multicrit.html?titre={s}\nmcw mcwiki minecraft minecraftwiki\tOfficial Minecraft Wiki\tminecraft.wiki/?search={s}\nmcz mapy\tMapy.cz\tmapy.cz/?q={s}\nmd5\tMD5 reverse lookup\tmd5.gromweb.com/?md5={s}\nmda\tMark's Daily Apple\twww.marksdailyapple.com/search-results/?q={s}\nmdb\tMoriDB\tmoridb.com/items/search?q={s}\nmdc mdn javascript\tMDN Web Docs\tdeveloper.mozilla.org/search?q={s}\nmdj\tMixing.DJ\tmixing.dj/?s={s}\nmdl mydrama\tMyDramaList\tmydramalist.com/search?q={s}\nmdp\tMediaPart\twww.mediapart.fr/search?search_word={s}&op=ok\nmdr mdrde\tMitteldeutscher Rundfunk\twww.mdr.de/nachrichten/index.html?q={s}\nmdx mangadex\tMangaDex\tmangadex.org/search?q={s}\nmec\tMountain Equipment Co-op\twww.mec.ca/en/search?text={s}\nmed medium\tMedium\tmedium.com/search?q={s}\nmes\tMessicks\twww.messicks.com/search?q={s}\nmet\tMeteox\tmeteox.de/search.aspx?s={s}\nmfc\tMyFigureCollection\tmyfigurecollection.net/browse.v4.php?keywords={s}\nmfg\tMobafire\twww.mobafire.com/league-of-legends/{s}-guide\nmfm\tMount Fight Mountain Wikia\tmfm.wikia.com/wiki/Special:Search?query={s}\nmfp\tMy Fitness Pal\twww.myfitnesspal.com/food/search?search={s}\nmgh\tMonumenta Germaniae Historica\twww.dmgh.de/de/fs1/search/query.html?fulltext={s}\nmgw\tMetal Gear Wiki\tmetalgear.wikia.com/wiki/Special:Search?search={s}\nmhr\tMonster Hunter Subreddit\twww.reddit.com/r/MonsterHunter/search?q={s}&restrict_sr=on\nmib\tMibbit\tsearch.mibbit.com/search/{s}\nmik\tMikrotik Wiki\twiki.mikrotik.com/index.php?search={s}&title=Special:Search&go=Go\nmit\tMIT Subject Listing & Schedule\tstudent.mit.edu/catalog/search.cgi?search={s}\nmix\tCogimix\twww.cogimix.com/?q={s}\nmjs\tMining Job Search\twww.miningjobsearch.com/Mining-Jobs/Search/{s}\nmkg\tMKG Sammlung Online\tsammlungonline.mkg-hamburg.de/de/search?s={s}\nmkw makerworld\tMakerworld\tmakerworld.com/search/models?keyword={s}\nmlb\tMLB.com\tmlb.mlb.com/searchGlobalSearchServlet?club=mlb&search_mode=1&searchtypeid=-1&page_number=1&query_text1={s}\nmld mwl mwld learnersdictionary\tLearner's Dictionary\twww.learnersdictionary.com/definition/{s}\nmlf\tManjaro Linux Forums\tforum.manjaro.org/search?q={s}\nmlg\tMy Laptop Guide\tmylaptopguide.com/?s={s}\nmll\tManitoba Liquor Marts\twww.liquormarts.ca/search-products/all?search_api_fulltext={s}\nmln mmls\tMinuteman Library Network\tfind.minlib.net/iii/encore/search?formids=target&lang=eng&suite=def&reservedids=lang,suite&submitmode=&submitname=&target={s}\nmlo\tMageia linux Online\twww.mageialinux-online.org/search/search.php#results?q={s}&search_submit=Recherche\nmlp\tEquestripedia\tequestripedia.org/w/index.php?search={s}&title=Special%3ASearch\nmls\tMLS Soccer\twww.mlssoccer.com/search/{s}\nmmc mcmaster\tMcMaster-Carr\twww.mcmaster.com/#{s}\nmme\tMetroMatinee\tmetromatinee.com/search/{s}\nmmf\tMy Mini Factory\twww.myminifactory.com/search/?query={s}&searchType=1\nmmi mymovies\tMy Movies Italia\twww.mymovies.it/database/ricercalibera/default.asp?q={s}\nmmk\tMiniatur Market\twww.miniaturemarket.com/searchresults?q={s}\nmml manga\tMyAnimeList Manga\tmyanimelist.net/manga.php?q={s}\nmmm mrmoney\tMr. Money Mustache\twww.mrmoneymustache.com/?s={s}\nmmr\tWhat is My MMR\tna.whatismymmr.com/{s}\nmmz\tCardmarket Manamaze\twww.cardmarket.com/en/Magic/MainPage/browseUserProducts?idCategory=1&idUser=25674&resultsPage=0&cardName={s}\nmna\tM&A Critique\tmnacritique.mergersindia.com/?s={s}\nmnb\tMinimalist Baker\tminimalistbaker.com/?s={s}\nmnf\tMake New Friends Podcast\twww.makenewfriendspodcast.com/?s={s}\nmnm\tMorrowind NexusMods\twww.nexusmods.com/morrowind/search/?gsearch={s}&gsearchtype=mods\nmnp\tmanpages.org\tmanpages.org/{s}\nmnt\tMedical News Today\twww.medicalnewstoday.com/search?q={s}\nmod modarchive\tThe Mod Archive\tmodarchive.org/index.php?request=search&query={s}&submit=Find&search_type=filename_or_songtitle\nmoj\tMade of Jeans\twww.madeofjeans.com/search/?q={s}\nmol\tTE-palvelut\tpaikat.te-palvelut.fi/tpt/?searchPhrase={s}\nmoo\tMOO\twww.moo.com/search?query={s}\nmoz\tMozilla\twww.google.com/cse?cx=002443141534113389537:ysdmevkkknw&q={s}\nmpg mpgde\tMax Planck Gesellschaft\twww.mpg.de/en/search?utf8=%E2%9C%93&searchfield={s}\nmpl matplotlib\tmatplotlib\tmatplotlib.org/search.html?q={s}\nmre\tReddit Mobile\tm.reddit.com/search?q={s}\nmrg\tMail.ru\tgo.mail.ru/msearch?q={s}\nms2\tMaplestory 2 Forums\tforums.maplestory2.nexon.net/search?Search={s}\nmsa\tMicrosoft Academic\tacademic.microsoft.com/search?q={s}\nmsc\tAMS MathScinet\twww.ams.org/mathscinet/search/publications.html?pg4=ALLF&s4={s}\nmse magsx\tMagento Stack Exchange\tmagento.stackexchange.com/search?q={s}\nmsg\tmessenger.com\twww.messenger.com/t/{s}\nmsh mashable\tMashable\tmashable.com/follow/search?q={s}\nmsi\tMSI USA\tus.msi.com/search/{s}\nmso metaso\tMeta Stack Overflow\tmeta.stackoverflow.com/search?q={s}\nmss mstore winstore microsoftstore\tMicrosoft Store\tapps.microsoft.com/search?query={s}\nmst bturl\tMicrosoft/Bing Translator URL\twww.microsofttranslator.com/bv.aspx?a={s}\nmsy\tMSY (SA)\twww.msy.com.au/saonline/search?controller=search&orderby=position&orderway=desc&search_query={s}&submit_search=Go\nmtb\tmtbproject\twww.mtbproject.com/search?q={s}\nmtf\tMoestuinforum\twww.moestuinforum.nl/search/gsearch_body.html?q={s}\nmtg sfa sfl scry mc.info scryfall magiccard magiccards\tScryfall\tscryfall.com/search?q={s}\nmtk\tmturk.com\twww.mturk.com/mturk/searchbar?selectedSearchType=hitgroups&searchWords={s}\nmtn mproj\tMountain Project\twww.mountainproject.com/search?q={s}\nmtr\tHong Kong MTR\tmwsgsa01.mtr.com.hk/search?site=default_collection&output=xml_no_dtd&client=mtr_eng&proxystylesheet=mtr_eng&proxyreload=1&ie=big5&oe=UTF-8&q={s}\nmts\tMod the Sims\twww.modthesims.info/browse.php?tag={s}\nmtt\tMultitracks\twww.multitracks.com/search/?q={s}\nmtu\tMichigan Technological University\twww.mtu.edu/search/?q={s}\nmtv\tMTV\twww.mtv.com/search/?searchterm={s}\nmtw\tMinetest Wiki\twiki.minetest.net/index.php?search={s}\nmua\tMakeup Alley\tmakeupalley.com/search.asp?q={s}\nmui\tMaterial UI\tmaterial-ui.com/api/{s}\nmuk muke\tGoogle Maps UK (English)\twww.google.co.uk/maps/?hl=en&q={s}\nmuo makeuseof\tMakeUseOf\twww.makeuseof.com/search/?q={s}\nmvn mvnrep\tThe Maven Repository\tmvnrepository.com/search?q={s}\nmwb\tMijnwoordenboek\twww.mijnwoordenboek.nl/vertaal/NL/EN/{s}\nmwm\tWikimedia Meta\tmeta.wikimedia.org/w/index.php?&title=Special:Search&go=Go&search={s}\nmwt\tThesaurus by Merriam-Webster\twww.merriam-webster.com/thesaurus/{s}\nmwu\tMobile Weather Underground\tmobile.wunderground.com/q/{s}\nmxc\tMIxcloud\twww.mixcloud.com/{s}\nmxm mmatch musicxm musixmatch\tMusixmatch\twww.musixmatch.com/search/{s}\nmxr\tMixer\twww.mixer.com/{s}\nmxs\tMX Simulator\tforum.mxsimulator.com/search.php?keywords={s}\nmyc\tmycomicshop\twww.mycomicshop.com/search?q={s}\nmyk\tMyKnobs.com\twww.myknobs.com/page/search?Ntt={s}\nmym\tMYmovies\twww.mymovies.it/database/ricerca/?q={s}\nmyn myntra\tMyntra\twww.myntra.com/{s}\nmyp\tMy protein\tpt.myprotein.com/elysium.search?search={s}\nn11\tn11.com\twww.n11.com/arama?q={s}\nn24 news24\tNews24\twww.news24.com/search?q={s}\nnab\tnotabug.org (free code hosting)\tnotabug.org/explore/repos?q={s}\nnav\tNavigium\twww.navigium.de/latein-woerterbuch.php?form={s}&wb=gross&phr=true&mh=true\nnba\tNBA.com\twww.nba.com/search#/{s}\nnbc\tNotebookCheck\twww.notebookcheck.net/Google-Search.36690.0.html?q={s}\nnbn\tURN:NBN Resolver for Germany & Switzerland\tnbn-resolving.org/{s}\nnce\tNciku English\tnciku.com/search/en/{s}\nnck\tNciku\tnciku.com/search/all/{s}\nncl\tNC Live\twww.nclive.org/search-everything?search={s}\nncr\tNational Catholic Register\twww.ncregister.com/search/results?q={s}\nncz zhen\tNciku Chinese\tnciku.com/search/zh/{s}\nndb\tDeutsche Biographie (NDB/ADB)\twww.deutsche-biographie.de/search?name={s}&kat=ndbadb&beruf=&orte=&geburtsjahr=&todesjahr=&gnd=&st=erw&facets=&cf=10&number=0&ot=&sl=[]&sort=\nnde newsde\tDuckDuckGo News DE\tduckduckgo.com/?q={s}&iar=news&ia=news&kl=de-de\nndl\tNational Diet Library Online\tndlonline.ndl.go.jp/#!/search?keyword={s}\nndr ndrde\tNorddeutscher Rundfunk\twww.ndr.de/suche10.html?query={s}\nnds\tNachdenkseiten\twww.nachdenkseiten.de/?s={s}\nneb\tNew England BioLabs\twww.neb.com/search?q={s}\nned\tNASA Extragalactic Database\tned.ipac.caltech.edu/cgi-bin/objsearch?objname={s}\nneo\tNeocities\tneocities.org/browse?tag={s}\nnes nese\tNationalencyklopedin\twww.ne.se/sok?q={s}\nnfb\tNational Film Board of Canada\twww.nfb.ca/search/#?queryString={s}&index=0&language=en\nnfr newsfr\tDuckDuckGo News France\tduckduckgo.com/?q={s}&iar=news&ia=news&kl=fr-fr\nng2\tAngular.io v2\tv2.angular.io/api?search={s}\nng8\tAngular.io v8\tv8.angular.io/api?search={s}\nngg\tNewgrounds Games\twww.newgrounds.com/portal/search/games/{s}\nngr\tGoogle ngrams\tbooks.google.com/ngrams/graph?content={s}&year_start=1850&year_end=2009&corpus=15&smoothing=0\nnhk\tNHK News Web\tcgi2.nhk.or.jp/news/nsearch/query.cgi?col=news&st=1&rf=1&charset=utf-8&qt={s}&search.x=-318&search.y=-183\nnhl\tNHL.com\twww.nhl.com/ice/search.htm?tab=news&q={s}&x=0&y=0\nnhs\tNHS Choices\twww.nhs.uk/Search/?q={s}\nnih\tNIH\tsearch.nih.gov/search?utf8=%E2%9C%93&affiliate=nih&query={s}&commit=Search&btnG.x=0&btnG.y=0&btnG=search\nnin\tNine Inch Nails Wiki\twww.ninwiki.com/index.php?title=Special:Search&redirs=0&search={s}&fulltext=Search\nnis\tNotes in Spanish\twww.notesinspanish.com/?s={s}\nnit ntr nitter\tNitter (alternative Twitter front-end)\tnitter.net/search?f=tweets&q={s}\nniv\tBibleStudyTools.com\twww.biblestudytools.com/search/?q={s}&s=Bibles&t=niv\nnix nixos nixoswiki\tNixOS Wiki\twiki.nixos.org/w/index.php?search={s}\nnjt\tnpm jump to\tnjt.vercel.app/jump?to={s}\nnkj\tBible Gateway: New King James Version (NKJV)\twww.biblegateway.com/quicksearch/?quicksearch={s}&qs_version=NKJV\nnkr krdic kodict\tNaver Korean Dictionary\tko.dict.naver.com/#/search?query={s}\nnla\tNational Library of Australia Catalogue\tcatalogue.nla.gov.au/Search/Home?lookfor={s}\nnlb\tBibleserver (NLB)\twww.bibleserver.com/text/NLB/{s}\nnlr\tNew Left Review\tnewleftreview.org/search/hybrid?query={s}\nnmc mcname namemc\tNameMC\tnamemc.com/search?q={s}\nnms\tNo Man's Sky Wiki\tnomanssky.gamepedia.com/index.php?title=Special:Search&search={s}\nnmt\tNutrimatic\tnutrimatic.org/?q={s}\nnnd\tNorwegian Nynorsk dictionary\tordbokene.no/nob/nn/{s}\nnng\tcowlevel\tcowlevel.net/search?q={s}\nnnl nicolive\tNico Nico Live\tlive.nicovideo.jp/search?keyword={s}\nnns\tNico Nico Seiga\tseiga.nicovideo.jp/search/{s}\nnos\tNOS\tnos.nl/zoeken/?q={s}\nnpm npmjs\tnpm\twww.npmjs.com/search?q={s}\nnpo uzg\tNPO\twww.npo.nl/zoeken?term={s}\nnpr\tNPR.org\twww.npr.org/search/index.php?query={s}\nnps\tNational Park Service (USA)\twww.nps.gov/search/?affiliate=nps&query={s}\nnrc\tNRC\twww.nrc.nl/php/zoeken.php?q={s}#449\nnrk\tNRK\twww.nrk.no/sok/?q={s}\nnrl\tNational Rugby League\twww.nrl.com/search/?keyword={s}&sort=Relevance\nnse\tNational Stock Exchange of India\twww.nseindia.com/gsa/search.jsp?q={s}\nnsf safeweb nortonsafe nortonsafeweb\tNorton Safe Web\tsafeweb.norton.com/report/show?url={s}\nnsn\tNationStats (nation)\tnationstates.net/nation={s}\nnsr\tNationStates\tnationstates.net/region={s}\nnts\tNTS\twww.nts.live/find?q={s}&type=all\nntv\tNippon TV\twww.ntv.co.jp/search/?q={s}\nntx\tNutritionix\twww.nutritionix.com/search?q={s}\nnvd nvds\tNIST Vulnerability Database\tnvd.nist.gov/vuln/search/results?form_type=Basic&results_type=overview&query={s}&search_type=all\nnvi\tNaver Images\tsearch.naver.com/search.naver?sm=tab_hty.top&where=image&query={s}\nnvu novelupdates\tNovel updates\twww.novelupdates.com/?s={s}&post_type=seriesplans\nnwb\tNIST Chemistry Webbook\twebbook.nist.gov/cgi/cbook.cgi?Name={s}&Units=SI\nnwn\tNeverwinter Nights Wiki\tnwn.wikia.com/wiki/Special:Search?query={s}\nnws noaa wgov\tNOAA\tforecast.weather.gov/zipcity.php?inputstring={s}\nnxi\tNext INpact\twww.nextinpact.com/recherche?_search={s}\nnyt nytimes\tThe New York Times\twww.nytimes.com/search?query={s}\nnzf\tNew Zealand Formulary\tnzf.org.nz/Search/Results?term={s}\noab\tOpen Access Button\topenaccessbutton.org/?url={s}\noad\tOxford Dictionaries (American English)\twww.oxforddictionaries.com/definition/american_english/{s}\noba\tOnline Books (Authors)\tonlinebooks.library.upenn.edu/webbin/book/search?author={s}&amode=words\nobb\toremus Bible Browser\tbible.oremus.org/?passage={s}\nobd\tEngine Codes\tengine-codes.com/search_codes.php?q={s}\nobi\tOBI\twww.obi.de/decom/search/{s}\nobs\topenSUSE Build Service\tbuild.opensuse.org/search?search_text={s}\noca ocal\tOpen Clip Art Library\twww.openclipart.org/search/?query={s}\noco ocamloscope\tOCamlOScope\tcamlspotter.github.io/ocamloscope.html?q={s}\nocs opendesktop\topenDesktop.org\twww.opendesktop.org/search?projectSearchText={s}\nocw mitocw\tMIT OpenCourseWare\tsearch.mit.edu/search?site=ocw&client=mit&output=xml_no_dtd&proxystylesheet=http://ocw.mit.edu/search/google-ocw.xsl&proxyreload=1&q={s}\noda\tOda\toda.com/no/search/products/?q={s}\nodb\tOur Daily Bread\todb.org/search?q={s}\nodd\tOdd1sOut\ttheodd1sout.com/search?q={s}\nods\tOpen Data Soft\tpublic.opendatasoft.com/explore/dataset/european-train-stations/?q={s}\noec\tOpen Education Consortium\twww.oeconsortium.org/courses/search/?search={s}\noed\tOED - Oxford English Dictionary\twww.oed.com/search?searchType=dictionary&q={s}&_searchBtn=Search\noel\tOEL Fastrac\taffygility.com/oel/search.html?addsearch={s}\noem\toemstrade\twww.oemstrade.com/search/{s}\noer\tOER Commons\twww.oercommons.org/search?f.search={s}\noff\tOpenFoodFacts World\tworld.openfoodfacts.org/cgi/search.pl?search_terms={s}\nofl openfont\tOpen Font Library\topenfontlibrary.org/en/search?query={s}\noga openga\tOpenGameArt.org\topengameart.org/art-search?keys={s}\nogl\tOutdoorGearLab\twww.outdoorgearlab.com/search.php?ftr={s}\nogs\tOnline Go Server\tforums.online-go.com/search?q={s}\nohm\tOrbit Hangar Mods\torbithangar.com/advsearch.php?text={s}\nohr\tOHRRPGCE Wiki\trpg.hamsterrepublic.com/ohrrpgce/index.php?title=Special:Search&search={s}&go=Go\noid\tSearch OID registry\toid-base.com/cgi-bin/display?oid={s}&submit=Display&action=display\nokc\tOKCupid\tokcupid.com/profile/{s}\nolx\tOLX Poland\twww.olx.pl/oferty/q-{s}/\nomg omgu omgubuntu\tOMG! Ubuntu!\twww.omgubuntu.co.uk/?s={s}\noms\tOn MSFT\twww.onmsft.com/?s={s}\nomt\tOne More Thing\twww.onemorething.nl/zoeken/{s}/\nomx\tOMX\ttheomx.com/companies?keyword]={s}\noni\tOxygen Not Included Wiki\toxygennotincluded.wiki.gg/index.php?search={s}\nonm\tOblivion NexusMods\twww.nexusmods.com/oblivion/search/?gsearch={s}&gsearchtype=mods\nonr ohnorobot\tOh No Robot\twww.ohnorobot.com/index.php?s={s}&Search=Search&comic=\nons\tOffice for National Statistics\twww.ons.gov.uk/search?q={s}\nooc\tOut of Cards\toutof.cards/search/?query={s}\nopc\tOpenClassrooms\tfr.openclassrooms.com/recherche/?search={s}\nopg\tOpgg Champion\twww.op.gg/champion/{s}\nopq\tOpquast Checklists\tchecklists.opquast.com/fr/opquastv2?q={s}\nopr openrouter\tOpenRouter\topenrouter.ai/models?q={s}\nore\tPackage Repository for Minecraft\tore.spongepowered.org/?q={s}\norf\tOrion Feedback\torionfeedback.org/?q={s}\nors sro srold\tSubreddit (Old Style)\told.reddit.com/r/{s}/\nosa\tOSA Publishing\twww.osapublishing.org/search.cfm?q={s}\nosc\tOscobo Search\toscobo.co.uk/search.php?q={s}\nosf\tOpen Science Framework\tosf.io/search/?q={s}\nosi\tOpen Source Initiative\topensource.org/search/node/{s}\nosm ost omap openmaps openstreet openstreetmap\tOpenStreetMap\twww.openstreetmap.org/search?query={s}\nosr\tOld Reddit (subreddit)\told.reddit.com/r/{s}\noss\tOSStatus\twww.osstatus.com/search/results?platform=all&framework=all&search={s}\nosu\tosu!\tosu.ppy.sh/home/search?query={s}\nosw opensuse\topenSUSE Wiki\ten.opensuse.org/index.php?title=Special:Search&profile=default&search={s}&fulltext=Search\not4\toptochip\toptochip.org/search/?q={s}\notn\tOracle Technology Network\tcommunity.oracle.com/search.jspa?q={s}\nott\tottawa.ca\tottawa.ca/en/search?searchfield={s}\notw\tOverpass Turbo Wizard\toverpass-turbo.eu/?w={s}&R\noup\tofferup\tofferup.com/search/?q={s}\novd overdrive\tOverDrive\twww.overdrive.com/search?q={s}\nowc macsales\tOther World Computing (MacSales)\teshop.macsales.com/search/?q={s}\nowd\tWebster's Dictionary 1828 - Online Edition\twebstersdictionary1828.com/Dictionary/{s}\nowm\tOpen Weather Map\topenweathermap.org/find?q={s}\nows\tOpera Add-ons XT WebStore\taddons.opera.com/ru/search/?query={s}&type=extensions\noxl\tOxford Advanced Learners' dictionary\twww.oxfordlearnersdictionaries.com/definition/english/{s}_1?isEntryInOtherDict=false\noxs oxt\tOxford Dictionary Thesaurus\ten.oxforddictionaries.com/thesaurus/{s}\noyz oyez\tOyez\twww.oyez.org/search/{s}\nozb ozbargain\tOzBargain\twww.ozbargain.com.au/search/node/{s}\np4k pitchfork\tPitchfork Media\tpitchfork.com/search/?query={s}\npac apkg archpkg\tArch Package Search\twww.archlinux.org/packages/?sort=&q={s}&maintainer=&flagged=\npad\tPuzzle & Dragons Wiki\tpad.wikia.com/wiki/Special:Search?search={s}&fulltext=Search&ns0=1&ns14=1\npai\tPaginasAmarelas.pt\twww.pai.pt/q/business/advanced/what/{s}/?contentErrorLinkEnabled=true\npan\tPanlexicon\tpanlexicon.com/?q={s}\npat\tpauker.at Dictionary (German-English)\twww.pauker.at/pauker/DE_DE/EN/wb?modus=&suche={s}&page=1#\npbc probuilds\tProbuilds Champion\twww.probuilds.net/champions/details/{s}\npbf\tPerry Bible Fellowship Comics\tpbfcomics.com/?s={s}\npbl\tpages blanches\twww.pagesjaunes.fr/pagesblanches/recherche?quoiqui={s}&proximite=0\npbs\tPBS\twww.pbs.org/search/?q={s}\npcc\tPC Connection\twww.pcconnection.com/IPA/Shop/Product/Search.htm?SearchType=1&term={s}\npcd\tPCDiga\twww.pcdiga.com/catalogsearch/result/?q={s}\npcg\tPC Gamer\twww.pcgamer.com/search/?searchTerm={s}\npch\tPublishers Clearing House\tpch.com/?={s}\npci\tPC INpact\twww.pcinpact.com/recherche?_search={s}\npcs\tPro Cycling Stats\twww.procyclingstats.com/search.php?term={s}\npdb\tProtein Data Bank\twww.rcsb.org/pdb/search/navbarsearch.do?f=&q={s}\npdl\tPlace des Libraires\twww.placedeslibraires.fr/listeliv.php?mots_recherche={s}&base=allbooks\npef\twww.pole-emploi.fr\tcandidat.pole-emploi.fr/offres/recherche?motsCles={s}\npep\tPython PEP\twww.python.org/dev/peps/pep-{s}/\nper\tPersonality Database\tpersonality-database.com/search?q={s}\npfi\tPoinformowani\tpoinformowani.pl/szukaj?q={s}\npfl\tPortage File List\twww.portagefilelist.de/site/query/file/?file={s}&unique_packages=yes&do\npfr\tpro-football-reference.com\twww.pro-football-reference.com/search/search.fcgi?search={s}&pid=\npfs\td20PFSRD\tcse.google.com/cse?cx=006680642033474972217:6zo0hx_wle8&q={s}\npfw pfwc portablefreeware\tThe Portable Freeware Collection\twww.portablefreeware.com/index.php?q={s}\npfx\tBrooksBaseball\twww.brooksbaseball.net/search.php?name={s}\npgn\tPlusGirot - Search PlusGiro number\tkontoutdrag.plusgirot.se/ku/sokko002?SO_KTO={s}\npgp\tMIT PGP public key server lookup\tpgp.mit.edu/pks/lookup?search={s}\npgr\tPerseus word study tool\twww.perseus.tufts.edu/hopper/morph?l={s}&la=greek\nphe\tPhenom People\tcareers.phenompeople.com/us/en/search-results?keywords={s}\nphi plt\tPHI Latin Texts\tlatin.packhum.org/search?q={s}\npho photics\tPhotics.com\tphotics.com/?s={s}\nphp phpnet\tPHP.net\twww.php.net/manual-lookup.php?pattern={s}\nphw\tPharmawiki\twww.pharmawiki.ch/wiki/index.php?wiki={s}\nphy\tPhysics Classroom\twww.physicsclassroom.com/?q={s}\npic\tpicsearch\twww.picsearch.com/index.cgi?q={s}\npin\tPinterest\tpinterest.com/search/pins/?q={s}\npio\tPlatformIO Libraries\tplatformio.org/lib/search?query={s}\npip pypa pypi\tPyPI\tpypi.org/search/?q={s}\npiv vortaro\tPlena Ilustrita Vortaro\tvortaro.net/#{s}\npjm\tPJ Media\tpjmedia.com/search/?s={s}\npla latin\tLatin Word Study tool\twww.perseus.tufts.edu/hopper/morph?l={s}&la=la\nplm\tPDXpert\twww.buyplm.com/general-info/pdxpert-plm-software-search.aspx?query={s}\nplp\tPlaypilot\twww.playpilot.com/se/en/search/?q={s}\npls\tpluralsight\twww.pluralsight.com/search?q={s}\nplw wpl plwiki wikipl\tPolish Wikipedia\tpl.wikipedia.org/w/index.php?search={s}\nplz\tGerman Postal Codes\twww.postdirekt.de/plzserver/PlzSearchServlet?finda=miniapp&city={s}\npmc planetmc\tPlanetMinecraft\twww.planetminecraft.com/resources/?keywords={s}\npmf palemoon\tPale Moon forum\tforum.palemoon.org/search.php?keywords={s}\npmi\tProject Management Institute\twww.pmi.org/search#q={s}&sort=relevancy\npmk\tPimp My Keyboard\tpimpmykeyboard.com/search.php?Search=&search_query={s}\npms postimees\tPostimees\twww.postimees.ee/search?query={s}\npnp\tPick n Pay\twww.pnp.co.za/search/{s}\npnw psy pwiki psychonautwiki\tPsychonautWiki\tpsychonautwiki.org/w/index.php?search={s}\npod cocoapods\tCocoapods\tcocoapods.org/?q={s}\npoe\tPath of Exile Wiki\twww.poewiki.net/index.php?search={s}\npok\tPeter's of Kensington\twww.petersofkensington.com.au/Public/Catalog/searchresults.aspx?search={s}&issearch=true\nppa\tPersonal Package Archives for Ubuntu\tlaunchpad.net/ubuntu/+ppas?name_filter={s}\nppc\tPocketPC.ch\twww.pocketpc.ch/google.php?q={s}\nppg nvenkr\tNaver Papago\tpapago.naver.com/?st={s}\nppl\tPlymouth (Indiana) Public Library\tplymouthpubliclibrary.bibliocommons.com/search?utf8=%E2%9C%93&t=smart&search_category=keyword&q={s}\nppx pplx perplexity\tPerplexity AI\tperplexity.ai/?q={s}\npr0\tPr0gramm\tpr0gramm.com/top/{s}\nprc\tProgressiveRC\twww.progressiverc.com/catalogsearch/result/?q={s}\nprd pathsrd\tPathfinder Reference Document\tpaizo.com/search?q={s}&what=prd\npro prog\tprogrammers.stackexchange.com\tprogrammers.stackexchange.com/search?q={s}\npsa\tPalmetto State Armory\tpalmettostatearmory.com/catalogsearch/result/?q={s}\npse esse physe physse\tEarth Science Stack Exchange\tphysics.stackexchange.com/search?q={s}\npsg\tPowerShell Gallery\twww.powershellgallery.com/packages?q={s}\npsi\tPSI Phonebook\twww.psi.ch/search/telefonbuch-und-e-mail?q={s}\npsn\tPlaystation Store\tstore.playstation.com/#!/en-us/search/q={s}\npso\tPsoriasis-Netz\twww.psoriasis-netz.de/?s={s}\npss\tPlayStation Store\tstore.playstation.com/en-us/search/{s}\npsu\tThe Pennsylvania State University\twww.psu.edu/search/gss?query={s}\nptg\tThe Great Blog\tthe-ptg.blogspot.in/search?q={s}\npth\tPlant Therapy\twww.planttherapy.com/search?Store_Code=PT&q={s}\nptn prdb proton protondb\tProtonDB\twww.protondb.com/search?q={s}\nptr\tPro Tool Reviews\twww.protoolreviews.com/?s={s}\nptt\tPTT\twww.ptt.cc/bbs/{s}\nptv\tPTV Victoria\twww.ptv.vic.gov.au/search/getForm?Search={s}&action_getSearchResults=Go\npvz\tPlants vs. Zombies Wiki\tplantsvszombies.wiki.gg/wiki/Special:Search?search={s}\npwp wfa fawiki wikifa\tPersian Wikipedia\tfa.wikipedia.org/w/index.php?search={s}\npwv\tProgramador Web Valencia\tprogramadorwebvalencia.com/blog/?search={s}\npxc\tPhoenix Contact\twww.phoenixcontact.com/online/portal/us?q={s}&uri=pxc-search:website&library=usen\npxv\tPixabay Vector Graphics\tpixabay.com/en/photos/?q={s}&image_type=vector&cat=&min_width=&min_height=\npy2 py27\tPython 2.7.10 Documentation\tdocs.python.org/2.7/search.html?q={s}\npya\tPrimiciasYA.com\twww.primiciasya.com/search.html?q={s}\npzw\tProject Zomboid Wiki\tpzwiki.net/w/index.php?search={s}\nqat\tQuinapalus\tquinapalus.com/cgi-bin/qat?pat={s}\nqaz\tUnicode Text Converter\tqaz.wtf/u/convert.cgi?text={s}\nqdb\tBash.org\twww.bash.org/?search={s}\nqme\tquickmeme\tm.quickmeme.com/search/?q={s}\nqoq\tQuest-O-Quora\tquestso.blogspot.com/search?q={s}\nqrz\tQRZ.com\twww.qrz.com/db/?callsign={s}&cmd=Search\nqso\tStack Overflow Quantitative Finance\tquant.stackexchange.com/search?q={s}\nqsr\tQuick Service Restaurant Magazine\twww.qsrmagazine.com/search/site/{s}\nqt3\tQuarter To Three Forums\tforum.quartertothree.com/search?expanded=true&q={s}\nqum\tQumran\twww.qumran2.net/indice.php?parole={s}\nqur quran\tThe Noble Qur'an\tquran.com/search?q={s}\nqvc\tQVC\twww.qvc.com/catalog/search.html?langId=-1&storeId=10251&catalogId=10151&keyword={s}\nqwe\tQwant Junior Education\twww.qwantjunior.com/?q={s}&t=education\nqwi\tQwant Images\twww.qwant.com/?q={s}&t=images\nqwl\tQwant lite\tlite.qwant.com/?q={s}\nqwn\tQwant News\twww.qwant.com/?q={s}&t=news\nqws\tQwant Social\twww.qwant.com/?q={s}&t=social\nqwv\tQwant Videos\twww.qwant.com/?q={s}&t=videos\nqww\tQwant web\twww.qwant.com/?q={s}&t=web\nr10 rakuten\tRakuten Ichiba\tsearch.rakuten.co.jp/search/mall/{s}/\nr2r\tRome2rio\twww.rome2rio.com/map/{s}\nrad radio radiopaedia\tRadiopaedia.org\tradiopaedia.org/search?utf8=%E2%9C%93&q={s}&scope=all\nraf\tRichard's Animorphs Forum\tanimorphsforum.com/index.php?action=search;advanced;search={s}\nrag\tReal Academia Galega\tacademia.gal/dicionario/-/termo/busca/{s}\nrah\tAcheivement hunter\troosterteeth.com/channel/achievement-hunter#search?term={s}\nrai\tRaiPlay\twww.raiplay.it/ricerca?q={s}\nral\trgb to\trgb.to/ral/{s}\nray\tRay Wenderlich\twww.raywenderlich.com/?s={s}\nrbb rbb24 rbbde\tRundfunk Berlin-Brandenburg\twww.rbb24.de/suche/#searchform_q__{s}\nrbc\tRBC Royal Bank\twww.rbcroyalbank.com/search-public/index.html?question={s}\nrbl\tRBL Lookup\twww.dnswatch.info/dns/rbl-lookup?host={s}&submit=RBL+Lookup\nrbn\trbnorway\trbnorway.org/?s={s}\nrbt\tRebeccaBlackTech\trbt.asia/_/search/text/{s}\nrce\tRust Compiler Error Index\tdoc.rust-lang.org/error-index.html#E{s}\nrcl\tCraigslist - Raleigh, NC\traleigh.craigslist.org/search/?query={s}\nrcp\tRealClear Politics\twww.realclearpolitics.com/search/?q={s}\nrcw\tWashington State Legislature: Revised Code of Washington\tapps.leg.wa.gov/RCW/default.aspx?cite={s}\nrdc\tRue du commerce\twww.rueducommerce.fr/recherche/{s}\nrdo rdocs rdocu rstats\tRDocumentation\twww.rdocumentation.org/search?q={s}\nre3\tRegistry of Research Data Repositories\twww.re3data.org/search?query={s}\nref\tReference.com\twww.reference.com/web?q={s}\nrei\tREI\twww.rei.com/search?q={s}\nren reen\tReverso English - Definition\tdictionary.reverso.net/english-definition/{s}\nrep\tReplacements.com\twww.replacements.com/search/?query={s}\nreu\tReddit User\twww.reddit.com/user/{s}\nrfc\tIETF RFC\ttools.ietf.org/html/rfc{s}\nrfd\tRefind\trefind.com/?q={s}\nrfr\tReverso French Definition\tdictionnaire.reverso.net/francais-definition/{s}\nrfs\tRadio Free Satan\twww.radiofreesatan.com/?s={s}&submit=Submit\nrgo csgo\treddit.com/r/GlobalOffensive\twww.reddit.com/r/GlobalOffensive/search/?q={s}&restrict_sr=1\nrhq\tRuneHQ\twww.runehq.com/search.php?q={s}\nrht\tRed Hat Customer Portal\taccess.redhat.com/search/#/?q={s}&p=1&srch=any&language=en&documentKind=Documentation\nrim\tRimlexikon.com\trimlexikon.com/index.php?rim={s}\nrip\tDomaintools Reverse IP Lookup\treverseip.domaintools.com/search/?q={s}\nris\tRIS\twww.ris.bka.gv.at/Ergebnis.wxe?Suchworte={s}&x=0&y=0&Abfrage=Gesamtabfrage\nrkt racket\tRacket\tdocs.racket-lang.org/search/index.html?q={s}\nrlp\tRugby League Project\twww.rugbyleagueproject.org/search/?q={s}\nrlr srrl\tRocket League Reddit\twww.reddit.com/r/RocketLeague/search?q={s}&restrict_sr=on\nrlw\tRocket League Wiki\trocketleague.fandom.com/wiki/Special:Search?query={s}\nrmk\tReddit's Mechanical Keyboards Subreddit\twww.reddit.com/r/MechanicalKeyboards/search?q={s}&sort=relevance&t=all\nrmn\tRetailMeNot\twww.retailmenot.com/s/{s}\nrmp rate ratemyprofessor\tRate My Professor\twww.ratemyprofessors.com/search.jsp?query={s}\nrmw rimwiki\tRimworld Wiki\trimworldwiki.com/index.php?search={s}\nrnl r-nl ddgnl\tDuckDuckGo (NL)\tduckduckgo.com/?q={s}&kl=nl-nl\nrnz\tRadio New Zealand\twww.radionz.co.nz/search/results?utf8=%E2%9C%93&q={s}&commit=Search\nros\tRobotOS Package Index\tindex.ros.org/search/?term={s}\nrpf\tReddit PublicFreakout\twww.reddit.com/r/PublicFreakout/search/?q={s}&restrict_sr=1\nrpg rpgsx\tStackExchange RPG\trpg.stackexchange.com/search?q={s}\nrpm rpmfind\tRPMfind.net\trpmfind.net/linux/rpm2html/search.php?query={s}&submit=Search+...\nrps rockpapershotgun\tRock Paper Shotgun\twww.rockpapershotgun.com/?s={s}\nrpy\tReal Python\trealpython.com/search?q={s}\nrrc\tRainbow Resource Catalog\twww.rainbowresource.com/searchspring.php?q={s}\nrrw\tRick Riordan Wiki\triordan.fandom.com/wiki/Special:Search?query={s}\nrs4\trs.4chan.org\trs.4chan.org/?s={s}&from=ALL\nrsc\tRS Components\tuk.rs-online.com/web/c/?searchTerm={s}\nrsg\tRockstar Games\twww.rockstargames.com/search/?q={s}\nrsk refseek\tRefSeek\twww.refseek.com/search?q={s}\nrsn\tReddit (subreddit new)\twww.reddit.com/r/{s}/new/\nrso sor\tR questions on Stack Overflow\tstackoverflow.com/search?q=[r]+{s}\nrsu runsignup\tRunSignUp\trunsignup.com/Races?name={s}\nrsw rscape rswiki\tRuneScape Wiki\trunescape.wiki/?search={s}\nrtd readthedocs\tRead The Docs\treadthedocs.org/search/?q={s}\nrth\tRooster Teeth\troosterteeth.com/#search?term={s}\nrtm\tRemember the Milk\twww.rememberthemilk.com/app/#search/{s}\nrtt\tReal Time Trains\twww.realtimetrains.co.uk/search/handler?type=basic&qsearch={s}\nrug\tUniversity of Groningen\twww.rug.nl/search/?searchtext={s}\nruk\truk.ca\truk.ca/search/site/{s}\nrvb\tRed vs. Blue Wiki\trvb.wikia.com/wiki/Special:Search?query={s}\nrvm\tReviewMeta\treviewmeta.com/search?q={s}\nryg rateyourgenre\tRate Your Music (genre)\trateyourmusic.com/genre/{s}\nrym rateyourmusic\tRate Your Music\trateyourmusic.com/search?searchterm={s}\nrzr razer\tRazer\twww.razer.com/search?text={s}\nsal\tSalidzini.lv\twww.salidzini.lv/search.php?q={s}\nsam\tSamsung\twww.samsung.com/au/search/?q={s}\nsao\tSword Art Online Wiki\tswordartonline.wikia.com/wiki/Special:Search?go&query={s}\nsap\tSAP Launchpad\tlaunchpad.support.sap.com/#/solutions/notesv2/?q={s}\nsas\tSAS\tsupport.sas.com/en/search.html?q={s}&fq=siteArea:\"Documentation\"\nsay\tMerriam-Webster Pronunciation\twww.merriam-webster.com/dictionary/{s}?pronunciation\nsb2 scratch discussscratch\tScratch\tscratch.mit.edu/search/projects?q={s}\nsba\tSBA\twww.sba.gov/search/?q={s}\nsbb\tSBB\twww.sbb.ch/de/kaufen/pages/fahrplan/fahrplan.xhtml?nach={s}&suche=false\nsbn\tOPAC SBN\topac.sbn.it/opacsbn/opac/iccu/free.jsp={s}\nsbo sbopkg slackbuild slackbuilds\tSlackBuilds.org\tslackbuilds.org/result/?search={s}\nsbs\tSBS On Demand\twww.sbs.com.au/ondemand/search/{s}\nsbt\tSocialblade twitter\tsocialblade.com/twitter/user/{s}\nsbw\tStopBadware\twww.stopbadware.org/clearinghouse/search/?url={s}\nsca\tReddit Skincare Addiction\twww.reddit.com/r/skincareaddiction/search?q={s}&restrict_sr=on\nscd sciencedaily\tScience Daily\twww.sciencedaily.com/search/?keyword={s}\nscf\tSyncFile\tsyncfile.co/{s}\nscg\tStarCityGames\tsales.starcitygames.com/search.php?substring={s}\nsch\tStartpage (Switzerland)\tstartpage.com/do/search?cmd=process_search&query={s}&language=deutsch&with_region=countryCH\nsck\tsck.pm\tapi.sck.pm/shorten?{s}\nscm\tSmash Custom Music\twww.smashcustommusic.com/index.php?song={s}\nscn\tSAP Community Network\tsearch.sap.com/ui/scn#query={s}\nsco slant\tSlant.co\twww.slant.co/search?query={s}\nscq scri scritique senscritique\tSensCritique\twww.senscritique.com/recherche?query={s}\nsdb\tsyntaxdb.com\tsyntaxdb.com/reference/search?utf8=%E2%9C%93&search={s}\nsde\tStartpage (deutsch)\tstartpage.com/do/search?cmd=process_search&query={s}&language=deutsch\nsdl\tWiki LibSDL2\twiki.libsdl.org/CategoryAPI?action=fullsearch&context=180&value={s}&titlesearch=Titles\nsdv svw stardew stardewvalley\tStardew Valley Wiki\tstardewvalleywiki.com/mediawiki/index.php?search={s}\nsea scode\tSearchcode\tsearchcode.com/?q={s}\nseb\tSebsauvage\tsebsauvage.net/rhaa/index.php?q={s}\nsec\tSEC.gov\tsecsearch.sec.gov/search?utf8=?&affiliate=secsearch&query={s}\nseg segdl\tSEG Digital Library\tlibrary.seg.org/action/doSearch?AllField={s}\nsen\tSony Entertainment Network\tstore.sonyentertainmentnetwork.com/#!/en-us/search/q={s}\nsep plato\tStanford Encyclopedia of Philosophy\tplato.stanford.edu/search/searcher.py?query={s}\nseq\tThe Online Encyclopedia Of Integer Sequences\toeis.org/search?q={s}\nses\tsuomienglantisanakirja.fi\twww.suomienglantisanakirja.fi/{s}\nsf2 symfony\tSymfony Framework\tsymfony.com/search?q={s}\nsfe\tSparkfun Electronics\twww.sparkfun.com/search/results?term={s}&what=products\nsfi\tSci-Fi Interfaces\tscifiinterfaces.com/?s={s}&submit=Search\nsfs\tstopforumspam.com\twww.stopforumspam.com/search?q={s}\nsfx\tSFX Translations @ The JADED Network\tthejadednetwork.com/sfx/search/?keyword={s}&submitSearch=\nsgr seriesgraph\tSeriesGraph\tseriesgraph.com/show/search/{s}\nshm shiki shikimori\tShikimori\tshikimori.io/animes?search={s}\nshs\tSecondHandSongs\tsecondhandsongs.com/search?search_text={s}\nshz\tShazam\twww.shazam.com/de/search/{s}\nsit\tschoolido.lu\tschoolido.lu/cards/?search={s}&name=&rarity=&attribute=&is_promo=&is_special=&is_event=&skill=&translated_collection=&collection=&main_unit=&sub_unit=&idol_school=&idol_year=&release_after=&release_before=&view=cards&albumbuilder_account=15585&account=&ordering=id&reverse_order=on\nsiw\tWikisimpsons\tsimpsonswiki.com/w/index.php?title=Special:Search&search={s}\nsjr\tScimago Journal & Country Rank\twww.scimagojr.com/journalsearch.php?q={s}\nsk8\tsk8park.de\tsk8park.de/?s={s}\nskk\tShabdkosh Kannada\tshabdkosh.com/kn/translate/{s}/\nsku\tskUnity\tdocs.skunity.com/syntax/search/{s}\nsky\tSkysports\twww.skysports.com/search?q={s}\nslk slock\tSearchLock\twww.searchlock.com/search?q={s}\nslo\tSearch Lotto\twww.searchlotto.co.uk/yhs_search.php?q={s}\nslq slqa\tSololearn Discuss\twww.sololearn.com/Discuss?ordering=Trending&query={s}\nsmd sheetmusicdirect\tsheetmusicdirect.com\twww.sheetmusicdirect.com/Search.aspx?query={s}\nsmh\tThe Sydney Morning Herald\twww.smh.com.au/search?text={s}\nsmn sms songmeanings\tsongmeanings\tsongmeanings.com/query/?query={s}\nsmv\tSMV des OHG in KA\twww.ohg-ka.de/smv/?s={s}\nsmw mario mariowiki\tSuper Mario Wiki\twww.mariowiki.com/index.php?title=Special:Search&search={s}&go=Go\nsnc\tServiceNow\tdeveloper.servicenow.com/app.do#!/search?category=API&q={s}\nsnd\tSnapDeal\twww.snapdeal.com/search?noOfResults=20&keyword={s}\nsnf\tSwiss National Science Foundation\twww.snf.ch/en/Search/Pages/default.aspx?k={s}\nsnk\tcommunity.servicenow.com\tcommunity.servicenow.com/community?id=community_search&q={s}\nsnl\tStore Norske Leksikon\tsnl.no/.search?e=snl&query={s}\nsnm\tSkyrim NexusMods\twww.nexusmods.com/skyrim/search/?gsearch={s}&gsearchtype=mods\nsnn\tSonic News Network\tsonic.wikia.com/wiki/Special:Search?search={s}\nsno\tStartPage.com (Norwegian)\twww.startpage.com/do/search?cmd=process_search&query={s}&with_region=countryNO\nsnp snopes\tSnopes\twww.snopes.com/?s={s}\nsns\tseaborn\tseaborn.pydata.org/search.html?q={s}&check_keywords=yes&area=default\nsoc\tStack Overflow Careers\tcareers.stackoverflow.com/jobs?searchTerm={s}\nsog\tStack Overflow via Google\twww.google.com/search?q=site:stackoverflow.com+{s}\nsom\tSpirit of Metal\twww.spirit-of-metal.com/find.php?nom={s}\nsos\tSoftware OpenSuse\tsoftware.opensuse.org/search?q={s}&search_devel=false&search_unsupported=false\nspb\tSpeiderbasen\tspeiderbasen.no/?searchWord={s}\nspd\tSpeeDee Delivery\tpackages.speedeedelivery.com/packageDetail.php?barcode={s}\nspe spes\tStartPage (ES)\tstartpage.com/do/dsearch?query={s}&cat=web&pl=opensearch&language=espanol\nspf\tMXToolbox\tmxtoolbox.com/SuperTool.aspx?action=spf:{s}&run=toolpage\nspg\tSpeed Guide\twww.speedguide.net/search_rez.php?seek={s}&words=yes\nspi startpageimages\tStartpage Images\tstartpage.com/do/search?cat=pics&cmd=process_search&query={s}\nspl\tThe Seattle Public Library\tseattle.bibliocommons.com/search?utf8=%E2%9C%93&t=smart&search_category=keyword&commit=Search&q={s}\nspm\tStartpage Mobile\tstartpage.com/do/m/mobilesearch?&q={s}\nspp\tStartPage safeoff eng\tstartpage.com/do/search?prf=2cc506ab255c98e10570b7d50ef6b1c8&cat=web&query={s}\nspr\tSitePoint Reference\tsearch.sitepoint.com/?q={s}&refinements[reference]=1\nspt spy spotify spotifysearch\tSpotify\topen.spotify.com/search/{s}\nspv\tStartpage Videos\twww.startpage.com/do/search?cat=video&cmd=process_search&query={s}\nspx\tSurplex\twww.surplex.com/de/maschinen.html?tx_surplex_pi1[sword]={s}\nsqa\tSQA Past papers\twww.sqa.org.uk/pastpapers/findpastpaper.htm?subject={s}\nsqf\tBohemia Interactive Community Wiki\tcommunity.bistudio.com/wiki?search={s}\nsra\tSRA\twww.ncbi.nlm.nih.gov/sra/?term={s}\nsrf\tSchweizer Radio und Fernsehen\twww.srf.ch/suche?q={s}\nsri\tSteamRep (by ID)\tsteamrep.com/id/{s}\nsrs subredditsearch\tReddit (subreddit)\twww.reddit.com/search?q=subreddit:{s}\nsrv\tStuk Rood Vlees\tstukroodvlees.nl/?s={s}\nssb\tSmashWiki\twww.ssbwiki.com/index.php?title=Special:Search&search={s}&go=Go\nsse isec\tInformation Security Stack Exchange\tsecurity.stackexchange.com/search?q={s}\nssg\tSensagent\tdictionnaire.sensagent.com/{s}/fr-fr/\nssl\tSSL Labs\twww.ssllabs.com/ssltest/analyze.html?d={s}&latest=true\nssp\tSilverstripe\twww.silverstripe.org/search/?q={s}\nsss\tSimilarSiteSearch\twww.similarsitesearch.com/alternatives-to/{s}\nsst\tSteam Stash\tcsgostash.com/google-search?q={s}\nssv\tShutterstock Vector\twww.shutterstock.com/search?searchterm={s}&image_type=vector\nste steam steme\tSteam\tstore.steampowered.com/search/?term={s}\nstf\tSupremo Tribunal Federal\tportal.stf.jus.br/processos/listarProcessos.asp?classe=&numeroProcesso={s}\nstm\tSTM-Blog\tstmblog.com/?s={s}\nstp\tSierra Trading Post\twww.sierratradingpost.com/s~{s}\nsts\tst-takla.org\tst-takla.org/Coptic-Search-St-Takla.org/site_search.php?q={s}&op=and\nstw\tSingletrack World Forum\tsingletrackworld.com/forum/?wpfs={s}\nstz\tStuttgarter Zeitung\twww.stuttgarter-zeitung.de/suche?_charset_=UTF-8&searchText={s}\nsun\tSunrise Sunset\tsunrise-sunset.org/search?location={s}\nsus\topenSUSE\tsoftware.opensuse.org/search?utf8=%E2%9C%93&q={s}&search_devel=false&search_unsupported=false&baseproject=openSUSE:13.1\nsvb\tSilicon Valley Bank\twww.svb.com/searchresults.aspx?term={s}\nsvd\tSvenska Dagbladet\twww.svd.se/search.do?q={s}\nsvg\tMozilla Developer Network\tdeveloper.mozilla.org/en-US/search?q={s}&topic=svg\nsvr\tSveriges Radio\tsverigesradio.se/sida/sok.aspx?q={s}\nsvs synonymer\tSynonymer\twww.synonymer.se/sv-syn/{s}\nsvt svtp\tSVT Play\twww.svtplay.se/sok?q={s}\nswh\tThe Software Heritage Archive\tarchive.softwareheritage.org/browse/search/?q={s}\nswi swipl\tSWI-Prolog\twww.swi-prolog.org/search?for={s}\nsyw shopyourway\tShop Your Way\twww.shopyourway.com/search/products?q={s}\nszn seznam\tSeznam\tsearch.seznam.cz/?q={s}\nt-p\tTelemark Pyrenees\twww.telemark-pyrenees.com/en/search.php?keywords={s}\nt2g\tTime2Game\twww.time2game.be/index.php?main_page=advanced_search_result&search_in_description=1&keyword={s}\nt3n\tt3n\tt3n.de/search?q={s}\ntab\t911 Tabs\twww.911tabs.com/search.php?search={s}\ntal anarchistlib\tThe Anarchist Library\ttheanarchistlibrary.org/search?query={s}\ntam\tThe Australian Markets\tmarkets.theaustralian.com.au/shares/{s}\ntan australian theaustralian\tThe Australian\twww.theaustralian.com.au/search-results?q={s}\ntap\tTappedout.net\ttappedout.net/search/?q={s}\ntar taringa\tTaringa!\twww.taringa.net/buscar/?q={s}\ntas\tTASVideos\ttasvideos.org/Search.html?key={s}\ntaw\tTackle Warehouse\twww.tacklewarehouse.com/searchresults.html#search=products&searchtext={s}\ntaz\ttaz.die tageszeitung\twww.taz.de/!s={s}/\ntba\tThe Blue Alliance\twww.thebluealliance.com/search?q={s}\ntbc tibia\tTibia\twww.tibia.com/community/?subtopic=characters&name={s}\ntbd bookdepository\tThe Book Depository\twww.bookdepository.com/search?searchTerm={s}&search=Find+book\ntbn\tTrinity Broadcasting Network\twww.tbn.org/search?s={s}\ntce\tThe Canadian Encyclopedia\twww.thecanadianencyclopedia.ca/en/search?search={s}\ntch\tTeaching Channel\twww.teachingchannel.com/?ss360Query={s}\ntcl\tTCLers Wiki\twiki.tcl.tk/_/search?S={s}&_charset_=UTF-8\ntcp\tThe Conservative Papers\tconservativepapers.com/?s={s}\ntcs\tTexas Constitution and Statutes\twww.statutes.legis.state.tx.us/SearchResults.aspx?CP=1&Code=ZZ&Phrase={s}\ntcu\tthecubicle.us\tthecubicle.us/advanced_search_result.php?search_in_description=0&keywords={s}\ntcv conv\tThe Conversation\ttheconversation.com/search?q={s}\ntdb thdb\tThronesDB\tthronesdb.com/find?q={s}\ntdt\tTarot de Tiziana\ttarotdetiziana.com/?s={s}\nted\tTED\twww.ted.com/search?q={s}\ntei\tTEI\twww.tei-c.org/?s={s}\ntek\tTektronix\twww.tek.com/search?keywords={s}\nten trans\tGoogle Translate (en)\ttranslate.google.com/?hl=en&tab=TT#auto/en/{s}\nteo\tTeonanacatl\tteonanacatl.org/search/1/?q={s}\nter\tTYPO3 Extension repository\textensions.typo3.org/?L=0&id=1&tx_solr[q]={s}\ntes\tGoogle Translate to Spanish\ttranslate.google.com/?hl=es&tab=TT#auto/es/{s}\nteu\tTEU\teur-lex.europa.eu/search.html?wh0=DN=12012M*&lbStatus=ALL&qid=1459001887262&DTS_DOM=EU_LAW&ARTICLE_NUM={s}&treatyStatus=ARTICLE_NUMBER&type=advanced&lang=en&SUBDOM_INIT=TREATIES&legalCelex=TEU_2012&DTS_SUBDOM=TREATIES\ntex texse\ttex.stackexchange\ttex.stackexchange.com/search?q={s}\ntf2 tf2wiki\tTF2 Wiki\twiki.teamfortress.com/w/index.php?title=Special:Search&search={s}&go=Go\ntfe\tTickeForEvent\tticketforevent.com/events/?q={s}\ntfl\tTransport for London\twww.tfl.gov.uk/tfl/search/?keywords={s}\ntfs\tThermo Fisher Scientific\twww.thermofisher.com/search/results?query={s}\ntft fthes freethesaurus\tThe Free Dictionary (Thesaurus)\twww.freethesaurus.com/{s}\ntga\tTheraputic Goods Administration\twww.tga.gov.au/resources/artg?keywords={s}\ntgc\tThe Great Courses\twww.thegreatcourses.com/search/result/?q={s}\ntgr\tTangorin Japanese Dictionary\ttangorin.com/general/{s}\ntgs\t/tg/station 13 Wiki\ttgstation13.org/wiki//index.php?search={s}&title=Special:Search\ntgt target\tTarget\twww.target.com/s?searchTerm={s}\nthg thing thingy thingiverse\tThingiverse\twww.thingiverse.com/search?q={s}&sa=\nthj\tThULB Jena\tsuche.thulb.uni-jena.de/Search/Results?lookfor={s}\nthm thomann\tthomann.de\twww.thomann.de/de/search_dir.html?sw={s}\nthp\tThe Huffington Post\twww.huffingtonpost.com/search.php/?q={s}\nthw thwiki\tTouhouwiki (English)\ten.touhouwiki.net/index.php?title=Special:Search&search={s}\ntia\tTech in Asia\twww.techinasia.com/search?query={s}\ntig tigsource\tTIGSource\twww.tigsource.com/?s={s}\ntip\ttipeee\twww.tipeee.com/creators?search={s}\ntis timeis\tTime.is\ttime.is/{s}\ntit\tTradooIT\twww.tradooit.com/info.php?q={s}&btn-recherche.x=0&btn-recherche.y=0&langFrom=en&langTo=fr\ntjp\tTower Records Online\ttower.jp/search/item/{s}\ntki\tTrakt IMDb\ttrakt.tv/search/imdb?query={s}\ntkk\tTradukka Google Translate (to English)\ttradukka.com/translate/en/{s}\ntkm\tTrakt Movies\ttrakt.tv/search/movies?q={s}\ntks\tTrakt Shows\ttrakt.tv/search/shows?q={s}\ntkw\tThomas-Krenn-Wiki\twww.thomas-krenn.com/de/wiki/Spezial:Suchergebnisseite?type=mediawiki_page&q={s}\ntld dota2 ldota\tTeamliquid Wiki\twiki.teamliquid.net/dota2/index.php?search={s}\ntlf\tThe Ladies Finger\ttheladiesfinger.com/?s={s}\ntlh\tThe Last Hunt\tthelasthunt.com/search?type=product&q={s}\ntli\tThe Logical Indian\tthelogicalindian.com/?s={s}\ntlk\ttlk.io\ttlk.io/{s}\ntls thorlabs\tThorlabs\twww.thorlabs.com/search/thorsearch.cfm?search={s}\ntlw\tTeam Liquid Wiki\twiki.teamliquid.net/starcraft2/index.php?title=Special:Search&search={s}\ntme\tTransfer Multisort Elektronik\twww.tme.eu/pl/katalog/?search={s}\ntmg\tTerraform Module Registry\tregistry.terraform.io/search?q={s}\ntmn\tTravelMath\twww.travelmath.com/nearest-airport/{s}\ntmr\trezeptwelt.de\twww.rezeptwelt.de/search/?rec_all=0&search={s}\ntmt\tTiny Mix Tapes\twww.tinymixtapes.com/?search={s}\ntmw\tTechman's World\twww.techmansworld.com/search?q={s}\ntmz\tTMZ\twww.tmz.com/search/articles/{s}/1/\ntna\tThe National Archives Discovery\tdiscovery.nationalarchives.gov.uk/results/r?_q={s}\ntns\tThe Nerdy Student\tthenerdystudent.com/?s={s}\ntnt\tTNT\twebtracker.tnt.com/webtracker/tracking.do?requestType=GEN&searchType=CON&respLang=en&respCountry=US&sourceID=1&sourceCountry=ww&cons={s}\ntnw\tThe Next Web\tthenextweb.com/?q={s}\ntoa\tThe Orange Alliance\ttheorangealliance.org/teams/{s}\ntof\tTree Of Life Web Project\twww.tolweb.org/tree/{s}\ntoi\tThe Times of India\ttimesofindia.indiatimes.com/topic/{s}\ntok\tTome of Knowledge\ttomeofknowledge.info/?q={s}\ntol\tTree of Life Web Project\ttolweb.org/tree/home.pages/search.html?q={s}&sa=Search\ntom\tThe Tom Woods Show\ttomwoods.com/search/{s}/\nton tonton\tTonton Roger\ttontonroger.org/?q={s}\ntop\tTechopedia\twww.techopedia.com/search?q={s}&section=all\ntoy\tProTinkerToys.com\tprotinkertoys.com/search?type=product&q={s}\ntpc\tThe People's Cube\tthepeoplescube.com/searchGoogle.php?q={s}\ntph\tThe Painted Heirloom\tpaintedheirloom.com/search?q={s}\ntpl\tToronto Public Library\ttpl.bibliocommons.com/v2/search?query={s}&searchType=smart\ntpo\tThePostOnline\ttpo.nl/?s={s}\ntpt\tTeachers Pay Teachers\twww.teacherspayteachers.com/Browse/Search:{s}\ntpw twpw pricewatch\tTweakers Pricewatch\ttweakers.net/pricewatch/zoeken/?keyword={s}\ntrf\tRolex Forums\twww.rolexforums.com/tags.php?tag={s}\ntrl\tThe Ring Lord\ttheringlord.com/cart/shopdisplayproducts.asp?Search=Yes&Keyword={s}\ntrn\tThe Real News\ttherealnews.com/?s={s}\ntrw\tTraveller RPG\twiki.travellerrpg.com/index.php?title=Special:Search&search={s}\ntsa\tTechSupportAlert.com\twww.techsupportalert.com/search/google?query={s}\ntsc\tThe Shopping Channel\twww.theshoppingchannel.com/search/{s}\ntsg storygraph\tStorygraph\tapp.thestorygraph.com/browse?search_term={s}\ntsj\tThe Singles Jukebox\twww.thesinglesjukebox.com/?s={s}\ntsr\tThe Student Room\twww.thestudentroom.co.uk/search/?tsr-search-query={s}\ntsx\tTSX\tweb.tmxmoney.com/company.php?qm_symbol={s}&locale=en\ntti\tTutti ticino\twww.tutti.ch/ticino?q={s}\nttr\tToontown Rewritten\ttoontownrewritten.wiki/index.php?search={s}\ntts\tTrieste Trasporti\twww.triestetrasporti.it//?s={s}&lang=it\nttt\tThe Tech Terms\ttechterms.com/search?query={s}\nttv\tTwitch\twww.twitch.tv/search?term={s}\ntty\tDuckDuckGo TTY\tduckduckgo.com/tty/#q={s}\ntub\tTUHH Library\tkatalog.tub.tuhh.de/Search/Results?lookfor={s}&type=AllFields&limit=20&sort=relevance\ntud\tDelft University of Technology\twww.tudelft.nl/en/search/?q={s}\ntug\tGraz University of Technology\tsearch.tugraz.at/search?q={s}&site=Alle&btnG=Suchen&client=tug_portal&output=xml_no_dtd&proxystylesheet=tug_portal&sitesearch=www.tugraz.at\ntuj\tTuja Vortaro\twww.tujavortaro.net/?vorto={s}\ntum\tTechnical University of Munich\twww.tum.de/en/spezialseiten/search/?q={s}&sites=all\ntux\tLinuxinthebox\tlinuxinthebox.company/?product_cat=&post_type=product&s={s}\ntv2\tTV2\tsearch.tv2.dk/?query={s}&sort=relevance&page=1\ntv3\tTV3alacarta\twww.ccma.cat/tv3/alacarta/cercador/?items_pagina=15&perfil=rellevancia&profile=videos&text={s}\ntv5\tTV5 Monde\twww.tv5monde.com/?q={s}\ntva\tTweakers Vraag & Aanbod\ttweakers.net/aanbod/zoeken/?keyword={s}\ntvd\tThe Vampire Diaries Wiki\tvampirediaries.wikia.com/wiki/Special:Search?query={s}\ntvi\ttvi24\twww.tvi24.iol.pt/pesquisa/{s}\ntvl\tTV LANGUEDOC\ttvlanguedoc.com/search_gcse/?q={s}\ntvp\tTVP\twww.tvp.pl/szukaj?query={s}\ntvt trope tvtropes\tTV Tropes\ttvtropes.org/pmwiki/search_result.php?q={s}\ntwc\tWirecutter (A New York Times Company)\tthewirecutter.com/?s={s}\ntwg twitchg\tTwitch game search\twww.twitch.tv/directory/game/{s}\ntwl\tTwitter Latest\tx.com/search?f=tweets&vertical=news&q={s}\ntwn wnetwork\tThe Weather Network\twww.theweathernetwork.com/search?q={s}\ntwp wpost washingtonpost\tThe Washington Post\twww.washingtonpost.com/newssearch/search.html?st={s}\ntww\tThe Witcher Wiki\twitcher.gamepedia.com/index.php?search={s}\ntxi\tTexas Instruments\twww.ti.com/sitesearch/docs/universalsearch.tsp?searchTerm={s}\ntyd tyda\tTyda.se\ttyda.se/search/{s}\nu24\tUrgente24\twww.urgente24.com/search/node/{s}\nubh\tYouBeHero\twww.youbehero.com/gr/search/causes?loose_type=1&term={s}\nucd\tUC Davis\twww.ucdavis.edu/search/google/{s}\nucf\tUnicode Character Finder\twww.mclean.net.nz/ucf/?q={s}\nuci\tUnion Cycliste Internationale\twww.uci.org/search?q={s}\nucl\tUCL\tsearch2.ucl.ac.uk/s/search.html?query={s}&collection=website-meta&profile=_website&tab=websites&submit=Go\nuct\tunicode-table.com\tunicode-table.com/search/?q={s}\nucv\tVancouver Unitarians\tvancouverunitarians.ca/?s={s}\nuea\tUnreal Engine 4 Answerhub\tanswers.unrealengine.com/search.html?q={s}\nufc\tUltimate Fighting Championship\tufc.com/search?search={s}&sort_by=created\nugg u.gg\tU.GG\tu.gg/opensearch/?query={s}\nugr\tUniversidad de Granada\twww.ugr.es/pages/search?query={s}\nuif\tUltralingua\twww.ultralingua.com/onlinedictionary/dictionary#src_lang=Italian&dest_lang=French&query={s}\nuit uitm\tUitmuntend\twww.uitmuntend.de/search.html?search={s}\nukn\tUniversity of Konstanz\twww.uni-konstanz.de/suche/?q={s}\nukp ukparl\tUK Parliament (Official Site)\twww.parliament.uk/search/results/?q={s}\nuku\tUkutabs\tukutabs.com/?s={s}\numa\tUmamusume Wiki\tumamusu.wiki/w/index.php?search={s}\numb\tUMass Boston\twww.umb.edu/search?q={s}\numd\tUniversity of Maryland\twww.searchum.umd.edu/search?site=UMCP&client=UMCP&proxystylesheet=UMCP&output=xml_no_dtd&q={s}\numk\tBiblioteka UMK\topac.bu.umk.pl/webpac-bin/B_horizonPL/wgbroker.exe?new+-access+top+search+open+CI+{s}\numl\tUniversity of Manitoba Library\tprimo-pmtna01.hosted.exlibrisgroup.com/primo-explore/search?institution=UMB&vid=UMB&tab=default_tab&search_scope=UManitoba&mode=basic&displayMode=full&bulkSize=10&highlight=true&dum=true&query=any,contains,{s}&displayField=all&pcAvailabiltyMode=true&sortby=rank&lang=en_US\numn\tUniversity of Minnesota\tsearch.umn.edu/tc/index.php?q={s}\numo\tUmart Online\twww.umart.com.au/newsite/search.php?type=0&keywords={s}\nune\tUniversity of New England (Australia)\twww.une.edu.au/search?collection=une-meta&query={s}\nuni\tSearch for character(s) in Unicode\tunicode-search.net/unicode-namesearch.pl?term={s}\nunm\tUniversity of New Mexico\tsearch.unm.edu/search?q={s}\nunp\tUNP\twww.unp.me/search/1/?q={s}\nuns splash unspls\tUnsplash\tunsplash.com/search/photos/{s}\nuoa\tUniversity of Auckland\tsearch.auckland.ac.nz/search?site=All_university_websites&client=uoa_frontend&proxystylesheet=uoa_frontend&proxyreload=0&output=xml_no_dtd&q={s}\nuod\tUniversity of Dallas\tudallas.edu/searchresults.html?q={s}\nuok\tUniversity of Kent\twww.kent.ac.uk/search/?q={s}\nuom\tUniversity of Manchester\twww.manchester.ac.uk/search/?q={s}\nuon\tUniversity of Nottingham\twww.nottingham.ac.uk/search.aspx?q={s}:\nuos\tUniversity of Surrey\twww.surrey.ac.uk/search?query={s}\nups\tUPS Tracking\twwwapps.ups.com/WebTracking/processInputRequest?tracknum={s}&\nuql\tUniversity of Queensland Library\tsearch.library.uq.edu.au/primo-explore/search?query=any,contains,{s}&tab=61uq_all&search_scope=61UQ_All&sortby=rank&vid=61UQ&offset=0\nuqm\tUltranomicon\twiki.uqm.stack.nl/index.php?search={s}\nusa\tUSA.gov\tsearch.usa.gov/search?utf8=%E2%9C%93&affiliate=usagov&query={s}\nusc uapps\tUbuntu Apps Directory\tapps.ubuntu.com/cat/search/?q={s}\nuse\tUnix & Linux (StackExchange)\tunix.stackexchange.com/search?q={s}\nusq\tUniversity of Southern Queensland\tusq.summon.serialssolutions.com/search?s.q={s}\nusr unitysr unityapi\tUnity3D Scripting API\tdocs.unity3d.com/ScriptReference/30_search.html?q={s}\nust stylish ustyles\tStylish\tuserstyles.org/styles/browse?search_terms={s}\nuta\tUniversity of Texas at Arlington\twww.uta.edu/search/?q={s}\nutk\tUTK Library OneSearch\tutk-almaprimo.hosted.exlibrisgroup.com/primo-explore/search?vid=01UTK&institution=01UTK&facet=rtype,exclude,reviews&facet=rtype,exclude,reference_entrys&search_scope=OneSearch&tab=default_tab&onCampus=false&group=GUEST&query=any,contains,{s}&lang=en_US\nutl uoft\tUniversity of Toronto Library Onesearch\tonesearch.library.utoronto.ca/onesearch/{s}\nuva\tUniversity of Virginia\twww.virginia.edu/search/site/{s}\nuwd\tThe Daily of the University of Washington\twww.dailyuw.com/search/?t=article&nsa=eedition&q=&x=17&y=23{s}:\nuym\tUnwrapYourMind\twww.unwrapyourmind.com/?s={s}&submit=Search\nuzh\tUniversity of Zurich\twww.uzh.ch/de/search.html?q={s}\nvag aowow\tAoWoW VanillaGaming\tdb.vanillagaming.org/?search={s}\nvan\tVandal\tvandal.elespanol.com/busqueda/{s}\nvcm\tVision Christian Media\tvision.org.au/site-search/?phrase={s}&cbi=1\nvdb\tVanden Borre\twww.vandenborre.be/zoekresultaat?query={s}&v2\nvdc\tValve Developer Community\tdeveloper.valvesoftware.com/w/index.php?search={s}\nvem\tVem ringde\tvemringde.se/?q={s}\nvex\tVexillology Wiki\tvexillology.fandom.com/wiki/{s}\nvft ar-15\tVeriforce Tactical\tveriforcetactical.com/?s={s}\nvgd\tv.gd\tv.gd/create.php?url={s}\nvgg\tviagogo\twww.viagogo.com/searchResults.aspx?SearchText={s}\nvik\tViki.com\twww.viki.com/search?q={s}\nvim\tVim.org\twww.google.com/cse?cx=partner-pub-3005259998294962:bvyni59kjr1&q={s}\nvin\tDecode This!\twww.decodethis.com/VINdecoder/65/vin/{s}\nvir\tVirgilio\tricerca.virgilio.it/ricerca?qs={s}\nvis\tvisuwords.com\tvisuwords.com/?q={s}\nvla vlasisku\tVlasisku\tvlasisku.lojban.org/vlasisku/{s}\nvlh\tVereinigte Lohnsteuerhilfe\twww.vlh.de/suche.html?q={s}\nvml\tViaMichelin\twww.viamichelin.com/web/Maps?address={s}\nvol\tViva o Linux\twww.vivaolinux.com.br/busca/?q={s}\nvox\tVox.com\twww.vox.com/search?q={s}\nvpl\tVancouver Public Library\tvpl.bibliocommons.com/search?q={s}&t=smart&search_category=keyword\nvpn\tVPNCompare\twww.vpncompare.co.uk/?s={s}\nvrv\tVRV\tvrv.co/?q={s}\nvsb\tVancouver School District\twww.vsb.bc.ca/search/node/{s}\nvsc\tVirgilio - Sinonimi e Contrari\tsapere.virgilio.it/parole/sinonimi-e-contrari/{s}\nvse\tVintage Synth Explorer\twww.vintagesynth.com/google_results.php?q={s}\nvsg\tValue Stock Guide\tvaluestockguide.com/?s={s}\nvtf\tVTFC - vatefaireconjuguer.com\twww.vatefaireconjuguer.com/conjugaison/verbe/{s}\nvub\tBibliotheek van de Vrije Univesiteit Brussel\tbiblio.vub.ac.be/iguana/www.main.cls?sUrl=search&t=1729011946717&rtisearch=1&searchProfile=vubsearch#searchTerm={s}&searchFilter=\nvue\tVue Docs\tvuejs.org/v2/search/?q={s}\nvuo\tVuo\tvuo.org/search/site/{s}\nvuw\tVictoria University of Wellington\twww.victoria.ac.nz/search?q={s}\nvwe\tVWE\twww.vwe.nl/zoeken_resultaten.aspx?q={s}\nvwr\tVWR International\tus.vwr.com/store/product?keyword={s}\nw3d\tWeLoveDevs\twelovedevs.com/app/companies/search?query={s}&type=company\nw3v validate\tW3C Validator\tvalidator.w3.org/check?uri={s}&charset=(detect+automatically)&doctype=Inline&group=0\nw3w\twhat3words\tmap.what3words.com/{s}\nwad\tWad Archive\twww.wad-archive.com/search?o=d&q={s}\nwaf afwiki wikiaf\tAfrikaans Wikipedia\taf.wikipedia.org/w/index.php?search={s}\nwai\tW3C Web Accessibility Initiative\twww.w3.org/WAI/search/?q={s}\nwam\tWolframAlpha Mobile\tm.wolframalpha.com/input/?i={s}\nwan anwiki wikian\tAragonese Wikipedia\tan.wikipedia.org/w/index.php?search={s}\nwap\tWashington Apple Pi\twww.wap.org/search?q={s}\nwar arwiki wikiar\tArabic Wikipedia\tar.wikipedia.org/w/index.php?search={s}\nwas aswiki wikias\tAssamese Wikipedia\tas.wikipedia.org/w/index.php?search={s}\nwaz azwiki wikiaz\tAzerbaijani Wikipedia\taz.wikipedia.org/w/index.php?search={s}\nwb3\tweb3data\twb3.io/{s}\nwba bawiki wikiba\tBashkir Wikipedia\tba.wikipedia.org/w/index.php?search={s}\nwbd\tr/worldbuilding\twww.reddit.com/r/worldbuilding/?q={s}&restrict_sr=on&include_over_18=on&sort=relevance&t=all\nwbe bewiki wikibe\tBelarusian Wikipedia\tbe.wikipedia.org/w/index.php?search={s}\nwbg bgwiki wikibg\tBulgarian Wikipedia\tbg.wikipedia.org/w/index.php?search={s}\nwbh bhwiki wikibh\tBhojpuri Wikipedia\tbh.wikipedia.org/w/index.php?search={s}\nwbi\tWestside Boiler Invasion\tboilerinvasion.org/search?search={s}\nwbn bnwiki wikibn\tBengali Wikipedia\tbn.wikipedia.org/w/index.php?search={s}\nwbr brwiki wikibr\tBreton Wikipedia\tbr.wikipedia.org/w/index.php?search={s}\nwbs save saveback\tWayback Machine (save)\tweb.archive.org/save/{s}\nwca wcat cawiki wikica viquipedia\tCatalan Wikipedia\tca.wikipedia.org/w/index.php?search={s}\nwce cewiki wikice\tChechen Wikipedia\tce.wikipedia.org/w/index.php?search={s}\nwci\tWorld Cat Identities\twww.worldcat.org/identities/find?fullName={s}\nwcl\tWarcraftlogs\twww.warcraftlogs.com/search/?term={s}\nwcm\tWhoCallsMe\twhocallsme.com/nb/search.aspx?q={s}\nwco cowiki wikico\tCorsican Wikipedia\tco.wikipedia.org/w/index.php?search={s}\nwcs wcz cswiki wikics\tCzech Wikipedia\tcs.wikipedia.org/w/index.php?search={s}\nwcu\tWho Called Us\twhocalled.us/lookup/{s}\nwcv cvwiki wikicv\tChuvash Wikipedia\tcv.wikipedia.org/w/index.php?search={s}\nwcy cywiki wikicy\tWelsh Wikipedia\tcy.wikipedia.org/w/index.php?search={s}\nwda wdk wikida\tDanish Wikipedia\tda.wikipedia.org/w/index.php?search={s}\nwde wge w.de dewiki wikide wiki.de wikipediade\tGerman Wikipedia\tde.wikipedia.org/w/index.php?search={s}\nwdg\tWikipedia Band Discography\ten.wikipedia.org/w/index.php?title=Special:Search&search={s}+discography\nwdr wrs wrensp wordreference\tWordreference (es)\twww.wordreference.com/es/translation.asp?tranword={s}\nwdx wkdx\tWikidex\twww.wikidex.net/index.php?title=Especial:Buscar&search={s}\nweb webo\tWebopedia\twww.webopedia.com/sgsearch/results?q={s}\nwer\twerstreamt.es\twww.werstreamt.es/filme-serien?q={s}&action_results=suchen\nwes eswiki wikies\tSpanish Wikipedia\tes.wikipedia.org/w/index.php?search={s}\nwet viki etwiki wikiet\tEstonian Wikipedia\tet.wikipedia.org/w/index.php?search={s}\nweu euwiki wikieu\tBasque Wikipedia\teu.wikipedia.org/w/index.php?search={s}\nwfi wi-fi fiwiki wikifi\tFinnish Wikipedia\tfi.wikipedia.org/w/index.php?search={s}\nwfm\tWhole Foods Recipes\twww.wholefoodsmarket.com/site_search/{s}\nwfo wikifo\tFaroese Wikipedia\tfo.wikipedia.org/w/index.php?search={s}\nwfr wikifr\tFrench Wikipedia\tfr.wikipedia.org/w/index.php?search={s}\nwft\twarframe.market\twarframe.market/items/{s}\nwfw wfen wframe wfwiki warframe\tWarframe\twiki.warframe.com/?search={s}\nwfy fywiki wikify\tWest Frisian Wikipedia\tfy.wikipedia.org/w/index.php?search={s}\nwga gawiki wikiga\tIrish Wikipedia\tga.wikipedia.org/w/index.php?search={s}\nwgl wgal wikigl\tGalician Wikipedia\tgl.wikipedia.org/w/index.php?search={s}\nwgn gnwiki wikign\tGuarani Wikipedia\tgn.wikipedia.org/w/index.php?search={s}\nwgr\tWikipedia (GR)\tel.wikipedia.org/wiki/Special:Search?search={s}\nwgs\tWalgreens\twww.walgreens.com/search/results.jsp?Ntt={s}&x=0&y=0\nwgu guwiki wikigu\tGujarati Wikipedia\tgu.wikipedia.org/w/index.php?search={s}\nwgw wotwiki\tWargaming.net Wiki\twiki.wargaming.net/en/index.php?search={s}\nwha hawiki wikiha\tHausa Wikipedia\tha.wikipedia.org/w/index.php?search={s}\nwhc cwow wowhc wowclassic\tWowhead Classic\tclassic.wowhead.com/search?q={s}\nwhh\tWeb Hosting Hub\twww.webhostinghub.com/help/search?searchword={s}\nwhi hwiki hiwiki wikihi\tHindi Wikipedia\thi.wikipedia.org/w/index.php?search={s}\nwho\twho.is\twww.who.is/whois/{s}\nwhr wikihr\tCroatian Wikipedia\thr.wikipedia.org/w/index.php?search={s}\nwht\tWho Hosts This\twww.who-hosts-this.com/?s={s}\nwhu huwiki wikihu\tHungarian Wikipedia\thu.wikipedia.org/w/index.php?search={s}\nwhy w-hy hywiki wikihy\tArmenian Wikipedia\thy.wikipedia.org/w/index.php?search={s}\nwia\tWikiAventurica (de)\twww.wiki-aventurica.de/index.php?title=Spezial:Suche&search={s}\nwid idwiki wikiid\tIndonesian Wikipedia\tid.wikipedia.org/w/index.php?search={s}\nwie\twie-sagt-man-noch.de\twww.wie-sagt-man-noch.de/synonyme/{s}.html\nwig igwiki wikiig\tIgbo Wikipedia\tig.wikipedia.org/w/index.php?search={s}\nwim wmc wikic commons\tWikimedia Commons\tcommons.wikimedia.org/w/index.php?search={s}\nwin\tMicrosoft Windows\twindows.microsoft.com/en-US/windows/search#q={s}\nwio iowiki wikiio\tIdo Wikipedia\tio.wikipedia.org/w/index.php?search={s}\nwis iswiki wikiis\tIcelandic Wikipedia\tis.wikipedia.org/w/index.php?search={s}\nwit itwiki wikiit wikipediait\tItalian Wikipedia\tit.wikipedia.org/w/index.php?search={s}\nwja jawp jawiki wikija\tJapanese Wikipedia\tja.wikipedia.org/w/index.php?search={s}\nwjv jvwiki wikijv\tJavanese Wikipedia\tjv.wikipedia.org/w/index.php?search={s}\nwka kawiki wikika\tGeorgian Wikipedia\tka.wikipedia.org/w/index.php?search={s}\nwkb\tWebKit Bugzilla\tbugs.webkit.org/buglist.cgi?quicksearch={s}\nwkk kkwiki wikikk\tKazakh Wikipedia\tkk.wikipedia.org/w/index.php?search={s}\nwkl wikiloc\tWikiloc\twww.wikiloc.com/wikiloc/find.do?q={s}\nwkm kmwiki wikikm\tKhmer Wikipedia\tkm.wikipedia.org/w/index.php?search={s}\nwkn knwiki wikikn\tKannada Wikipedia\tkn.wikipedia.org/w/index.php?search={s}\nwko kowiki wikiko\tKorean Wikipedia\tko.wikipedia.org/w/index.php?search={s}\nwks wksp wspec wikispecies\tWikispecies\tspecies.wikimedia.org/w/index.php?search={s}\nwku wvers wikiversity\tWikiversity\ten.wikiversity.org/w/index.php?search={s}\nwky kywiki wikiky\tKyrgyz Wikipedia\tky.wikipedia.org/w/index.php?search={s}\nwla vici lawiki wikila\tLatin Wikipedia\tla.wikipedia.org/w/index.php?search={s}\nwlb lbwiki wikilb\tLuxembourgish Wikipedia\tlb.wikipedia.org/w/index.php?search={s}\nwln\tWestlawNext\ta.next.westlaw.com/Search/Results.html?query={s}&jurisdiction=ALLCASES\nwlo lowiki wikilo\tLao Wikipedia\tlo.wikipedia.org/w/index.php?search={s}\nwlr mathematica\tMathematica\treference.wolfram.com/search/?q={s}\nwlt ltwiki wikilt\tLithuanian Wikipedia\tlt.wikipedia.org/w/index.php?search={s}\nwlv lvwiki wikilv\tLatvian Wikipedia\tlv.wikipedia.org/w/index.php?search={s}\nwlw\tWer liefert was\twww.wlw.de/search?suchbegriff={s}\nwme\tWolne Media\twolnemedia.net/?s={s}\nwmg mgwiki wikimg\tMalagasy Wikipedia\tmg.wikipedia.org/w/index.php?search={s}\nwmk mkwiki wikimk\tMacedonian Wikipedia\tmk.wikipedia.org/w/index.php?search={s}\nwml mlwiki wikiml\tMalayalam Wikipedia\tml.wikipedia.org/w/index.php?search={s}\nwmn mnwiki wikimn\tMongolian Wikipedia\tmn.wikipedia.org/w/index.php?search={s}\nwmo\tWorld Meteorological Organisation\tpublic.wmo.int/en/search?search_api_views_fulltext={s}\nwmr mrwiki wikimr\tMarathi Wikipedia\tmr.wikipedia.org/w/index.php?search={s}\nwms mswiki wikims\tMalay Wikipedia\tms.wikipedia.org/w/index.php?search={s}\nwmt mtwiki wikimt\tMaltese Wikipedia\tmt.wikipedia.org/w/index.php?search={s}\nwmv\tmeteovista\twww.meteovista.com/Go/Search/SearchResults?searchCriteria={s}&pageIndex=0&searchAction=WeatherInformation\nwmy mywiki wikimy\tBurmese Wikipedia\tmy.wikipedia.org/w/index.php?search={s}\nwnd\twandaloo\twww.wandaloo.com/search-result.php?pg=1&q={s}&w=news&m=pertinence\nwne newiki wikine\tNepali Wikipedia\tne.wikipedia.org/w/index.php?search={s}\nwng\tWorld News Group\tworld.wng.org/search/site/{s}\nwnk wordnik\tWordnik\twww.wordnik.com/words/?myWord={s}\nwnl nlwi nlwiki wikinl\tDutch Wikipedia\tnl.wikipedia.org/w/index.php?search={s}\nwnn nnwiki wikinn\tNorwegian (Nynorsk) Wikipedia\tnn.wikipedia.org/w/index.php?search={s}\nwno nowiki wikino\tNorwegian Wikipedia\tno.wikipedia.org/w/index.php?search={s}\nwnp\tWNP.pl\twww.wnp.pl/wyszukiwanie.html?szukaj={s}\nwnv\tWaging Nonviolence\twagingnonviolence.org/?s={s}\nwoc ocwiki wikioc\tOccitan Wikipedia\toc.wikipedia.org/w/index.php?search={s}\nwol watchtower\tWatchtower Online Library\twol.jw.org/en/wol/qt/r1/lp-e?q={s}\nwor orwiki wikior\tOdia Wikipedia\tor.wikipedia.org/w/index.php?search={s}\nwos worldofspectrum\tWorld of Spectrum\twww.worldofspectrum.org/infoseek.cgi?regexp={s}&model=any&loadpics=3&fast=on\nwot mywot weboftrust\tWeb of Trust\twww.mywot.com/en/scorecard/{s}\nwow\tWorld of Warcraft\tworldofwarcraft.com/search?q={s}\nwox\tWoxicon\twww.woxikon.com/?q={s}\nwpa pawiki wikipa\tPunjabi Wikipedia\tpa.wikipedia.org/w/index.php?search={s}\nwpd\tWP Plugin Directory\twpplugindirectory.org/?s={s}\nwpp wpplugs\twordpress.org\twordpress.org/plugins/search/{s}/\nwps pswiki wikips\tPashto Wikipedia\tps.wikipedia.org/w/index.php?search={s}\nwpt ptwiki wikipt\tPortuguese Wikipedia\tpt.wikipedia.org/w/index.php?search={s}\nwqu quwiki wikiqu\tQuechua Wikipedia\tqu.wikipedia.org/w/index.php?search={s}\nwra wolf alpha walpha wolfram wolframalpha\tWolfram|Alpha\twww.wolframalpha.com/input/?i={s}\nwrc wrcfr\tWord Reference French Conjugate\twww.wordreference.com/conj/FrVerbs.aspx?v={s}\nwrd\tWire Grind\twww.wiregrind.com/rhyming-dictionary/?word={s}\nwre wres esdef wrdes\tWord Reference Definicion\twww.wordreference.com/definicion/{s}\nwrh\tWhat Really Happened\twhatreallyhappened.com/search/node/{s}\nwro wikiro\tRomanian Wikipedia\tro.wikipedia.org/w/index.php?search={s}\nwrw rwwiki wikirw\tKinyarwanda Wikipedia\trw.wikipedia.org/w/index.php?search={s}\nwsa sawiki wikisa\tSanskrit Wikipedia\tsa.wikipedia.org/w/index.php?search={s}\nwsc scwiki wikisc\tSardinian Wikipedia\tsc.wikipedia.org/w/index.php?search={s}\nwsg\tWinning Strategy Games\twinningstrategy.games/search/{s}\nwsh\tWikiShia\ten.wikishia.net/view/?search={s}\nwsi siwiki wikisi\tSinhala Wikipedia\tsi.wikipedia.org/w/index.php?search={s}\nwsj\tThe Wall Street Journal\twww.wsj.com/search/term.html?KEYWORDS={s}&isAdvanced=true&daysback=90d&andor=AND&sort=date-desc&source=wsjarticle,wsjblogs,wsjvideo,interactivemedia,sitesearch,wsjpro\nwsk skwiki wikisk\tSlovak Wikipedia\tsk.wikipedia.org/w/index.php?search={s}\nwsl wikisl\tSlovene Wikipedia\tsl.wikipedia.org/w/index.php?search={s}\nwso\tWall Street Oasis Forums\twww.wallstreetoasis.com/search/apachesolr_search/{s}\nwsq sqwiki wikisq\tAlbanian Wikipedia\tsq.wikipedia.org/w/index.php?search={s}\nwsr srwiki wikisr\tSerbian Wikipedia\tsr.wikipedia.org/w/index.php?search={s}\nwsu wayne\tWayne State University\twayne.edu/search/?type=all&q={s}\nwsv svwiki wikisv\tSwedish Wikipedia\tsv.wikipedia.org/w/index.php?search={s}\nwsw wikisw\tSwahili Wikipedia\tsw.wikipedia.org/w/index.php?search={s}\nwta\tWTA Tennis\twww.wtatennis.com/search/query/{s}\nwte tewiki wikite\tTelugu Wikipedia\tte.wikipedia.org/w/index.php?search={s}\nwtf\tMirBSD Acronyms Database\twww.mirbsd.org/wtf.cgi?q={s}\nwth\tWiktionary (Hindi)\thi.wiktionary.org/w/index.php?search={s}\nwtk tkwiki wikitk\tTurkmen Wikipedia\ttk.wikipedia.org/w/index.php?search={s}\nwtl\tWhat the fuck should I listen to right now\twhatthefuckshouldilistentorightnow.com/artist.php?artist={s}\nwtm\tWiktionary Mobile\ten.m.wiktionary.org/wiki/{s}\nwtn tnwiki wikitn\tTswana Wikipedia\ttn.wikipedia.org/w/index.php?search={s}\nwtr trwiki wikitr\tTurkish Wikipedia\ttr.wikipedia.org/w/index.php?search={s}\nwtt ttwiki wikitt\tTatar Wikipedia\ttt.wikipedia.org/w/index.php?search={s}\nwtw\tWar Thunder Wiki\twiki.warthunder.com/index.php?search={s}\nwuk ukwiki wikiuk\tUkrainian Wikipedia\tuk.wikipedia.org/w/index.php?search={s}\nwul wortschatz\tWortschatz\tcorpora.uni-leipzig.de/de/res?corpusId=deu_newscrawl_2011&word={s}\nwur urwiki wikiur\tUrdu Wikipedia\tur.wikipedia.org/w/index.php?search={s}\nwus\tWalmart US\twww.walmart.com/search/?query={s}&country=US\nwuz uzwiki wikiuz\tUzbek Wikipedia\tuz.wikipedia.org/w/index.php?search={s}\nwvd wvdsh wavedash\tWavedash\twavedash.com/browse?q={s}\nwvi viwiki vnwiki wikivi wiki-vn\tVietnamese Wikipedia\tvi.wikipedia.org/w/index.php?search={s}\nwvl\tWorldVectorLogo\tworldvectorlogo.com/search/{s}\nwvo\tWikipedia (VO)\tvo.wikipedia.org/w/index.php?search={s}\nwwe\tWWE\twww.wwe.com/search/all/relevance/{s}\nwwf\tWWF\twww.worldwildlife.org/search?cx=003443374396369277624:v3nraqhmeyk&ie=UTF-8&x={s}&sa=\nwww\tPublicWWW\tpublicwww.com/websites/{s}/\nwxd woxikon\tWoxikon\tsynonyme.woxikon.de/synonyme/{s}.php\nwxf\tWuxiaWorld Forums\tforum.wuxiaworld.com/search?Search={s}\nwxw\twxWidgets Documentation\tdocs.wxwidgets.org/trunk/search.php?query={s}\nwyi wikiyi yiwiki\tYiddish Wikipedia\tyi.wikipedia.org/w/index.php?search={s}\nwyo wikiyo yowiki\tYoruba Wikipedia\tyo.wikipedia.org/w/index.php?search={s}\nwzh wizh wikizh zhwiki\tChinese Wikipedia\tzh.wikipedia.org/w/index.php?search={s}\nwzl\tWeasyl\twww.weasyl.com/search?q={s}\nwzu wikizu zuwiki\tZulu Wikipedia\tzu.wikipedia.org/w/index.php?search={s}\nwzw\tWarpzone Wiki\twiki.warpzone.ms/start?do=search&id={s}\nx86\tx86 Opcode & Instruction Reference\tref.x86asm.net/geek.html#{s}\nxda xdaf xdadev\tXDA Developers\tforum.xda-developers.com/search/?query={s}\nxen\tXenharmonic Wiki\ten.xen.wiki/index.php?search={s}\nxep\tXMPP Extensions\txmpp.org/extensions/xep-{s}.html\nxfe\tIBM X-Force Exchange\texchange.xforce.ibmcloud.com/search/{s}\nxgn\tXGN\twww.xgn.nl/zoeken/{s}\nxiv xivdb\tXIVDB\txivdb.com/?search={s}\nxlm\tStellarExpert\tstellar.expert/explorer/public/account/{s}\nxvr\tarxiv vanity\twww.arxiv-vanity.com/convert/?query={s}\nxxl\tXXL.no\txxl.no/search?q={s}\nyam\tYammer\twww.yammer.com/search?search={s}\nyan yaen yandexen\tYandex (en)\tyandex.com/search?text={s}\nyat ytren\tYandex Translate (en)\ttranslate.yandex.com/?text={s}\nyay\tYAY.BG\twww.yay.bg/index.php?route=product/search&search={s}\nydd youdaod\tYoudao Dict\tdict.youdao.com/search?q={s}\nyde\tYahoo German\tde.yahoo.com/?q={s}\nyep\tYep\tyep.com/web?q={s}\nyfc\tYahoo Finance Charts\tfinance.yahoo.com/chart/{s}\nyfd\tYufid\tyufid.com/result/?search={s}\nyfp\tYahoo Finance (Company Profile)\tfinance.yahoo.com/quote/{s}/profile\nygo yugioh\tYu-Gi-Oh! Wikia\tyugioh.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nyii\tYii Framework\twww.yiiframework.com/search/?q={s}\nyim yimages\tYahoo! Images\timages.search.yahoo.com/search/images?p={s}&fr=alltheweb&ei=utf-8&n=30&x=wrt&y=Search\nyjm\tyahoo japan map\tmap.yahoo.co.jp/mapsearch/search?p={s}\nyjr yrtjp\tYahoo! Japan Realtime\tsearch.yahoo.co.jp/realtime/search?p={s}\nyle\tYle\thaku.yle.fi/?query={s}\nypp\tPuzzle Pirates YPPedia\typpedia.puzzlepirates.com/Special:Search?search={s}\nypw\tYocto Project Wiki\twiki.yoctoproject.org/wiki/index.php?search={s}\nypy yippy\tYippy\twww.yippy.com/search/?v:project=clusty-new&query={s}\nyri\tYandex Reverse Image Search\tyandex.com/images/search?url={s}&rpt=imageview\nytc\tYouTube Channel\twww.youtube.com/results?search_query={s}&sp=EgIQAg%253D%253D\nytd ytvideo\tYouTube Video\twww.youtube.com/watch?v={s}\nytg ytgaming\tYouTube Gaming\tgaming.youtube.com/results?search_query={s}\nyth\tYouTube History\twww.youtube.com/feed/history?query={s}\nyti\tYouTube India\twww.youtube.in/results?search_query={s}\nytj\tYahoo! Travel Japan\ttravel.yahoo.co.jp/dhotel/search/?qry={s}\nytl\tYouTube - long\twww.youtube.com/results?search_type=videos&search_query={s}&search_duration=long&uni=3\nytp\tYouTube Playlists\twww.youtube.com/results?q={s}&sp=EgIQAw==\nytv yourtv\tyourTV.com.au\twww.yourtv.com.au/guide/search.aspx?q={s}\nytw\tYahoo! Taiwan\ttw.search.yahoo.com/search?p={s}\nyum yummly\tYummly\twww.yummly.com/recipes?q={s}\nyvr\tVancouver Airport\twww.yvr.ca/en/search#q={s}\nyyh\tYu Yu Hakusho Wiki\tyuyuhakusho.wikia.com/wiki/Special:Search?search={s}\nz3s\tZaufana Trzecia Strona\tzaufanatrzeciastrona.pl/?s={s}\nzal\tZalando\twww.zalando.de/katalog/?q={s}&qf=1\nzap\tZap\twww.zap.co.il/search.aspx?keyword={s}\nzdf\tZDF\twww.zdf.de/suche?q={s}\nzds\tZesteDeSavoir\tzestedesavoir.com/rechercher/?q={s}\nzdw\tZelda Dungeon Wiki\twww.zeldadungeon.net/wiki/Special:Search/{s}\nzed\tZed Docs\tzed.dev/docs/?search={s}\nzff\tZurb Foundation Forum\tfoundation.zurb.com/forum/posts?utf8=%E2%9C%93&search={s}&button=\nzic\tZeroInCondotta\twww.zic.it/?s={s}\nzig\tZiglang std docs\tziglang.org/documentation/master/std/#?{s}\nzip\tZip-Codes.com\twww.zip-codes.com/search.asp?srch-type=fuzzy&q={s}\nzkb zkill zkillboard\tzKillboard\tzkillboard.com/search/{s}/\nzpl\tzakonyprolidi.cz\twww.zakonyprolidi.cz/hledani?text={s}\nzum\tzum\tsearch.zum.com/search.zum?query={s}\nzxr\tZephyr Cross Reference\telixir.bootlin.com/zephyr/latest/ident/{s}\n.net\tDotNet Docs\twww.searchdotnet.com/results.aspx?q={s}\n1122\t1122\t1122.com.uy/buscar/{s}/todo-el-pais\n1881\t1881.no\twww.1881.no/?query={s}\n24au\t24au.ru\tkrsk.au.ru/nextauction/?search={s}\n2b2t\t2b2t wiki\t2b2t.miraheze.org/w/index.php?search={s}&title=Special:Search&go=Go\n2eme\t2ememain\twww.2ememain.be/marche/2/{s}/\n35c3\t35C3 Wiki\tevents.ccc.de/congress/2018/wiki/index.php?search={s}\n3gpp\t3GPP Technical Specification\twww.3gpp.org/DynaReport/{s}.htm\n4cha\t4chan /a/ board\tboards.4chan.org/a/catalog#s={s}\n4chc\t4chan Catalog\tboards.4chan.org/{s}/catalog\n4chg\t4chan technology board\tboards.4chan.org/g/catalog#s={s}\n4chv\t4chan video games board\tboards.4chan.org/v/catalog#s={s}\n4cvg\t4chan, /vg/\tboards.4chan.org/vg/catalog#s={s}\n4pda\t4pda\t4pda.to/forum/index.php?act=search&source=all&forums[]=all&query={s}&x=0&y=0\n750g\t750g\twww.750g.com/recherche.htm?search={s}\n8020\t80/20\t8020.net/freetextsearch/search/result/?keyword={s}\n89.9\t89.9 TheLight\tthelight.com.au/?s={s}\n911s\t911 Tabs (Songs)\twww.911tabs.com/search.php?search={s}&type=song\na.ae amazonae amazon_ae amazon.ae\tAmazon UAE\twww.amazon.ae/s?k={s}\naadl\tAnn Arbor District Library\twww.aadl.org/catalog/search/keyword/{s}\naakb\tAarhus Bibliotekerne\twww.aakb.dk/search/ting/{s}?\naapt\tAptoide\twww.aptoide.com/search/view?search_top={s}&x=0&y=0\naard\tAardWiki\twww.aardwolf.com/wiki/index.php/Site/Search?q={s}\naare\tEstonian - English - Estonian Dictionary\taare.edu.ee/dictionary.html?query={s}&lang=ee\nabbr standsfor\tAbbreviations.com\twww.abbreviations.com/{s}\nabnb\tAirbnb\twww.airbnb.com/s/{s}/all\naccc\tAustralian Competition and Consumer Commission\twww.accc.gov.au/search?query={s}\nacer\tAcer\tus.acer.com/ac/en/US/search?q={s}\naclu\tAmerican Civil Liberties Union\twww.aclu.org/search/{s}?show_aff=1\nacne\tAcne.org\twww.acne.org/search.php?i=&q={s}\nacnl\tApple Coach\tapplecoach.nl/?s={s}\nacro acronym acronyms\tAcronyms\twww.acronymfinder.com/~/search/af.aspx?string=exact&Acronym={s}\nadev swift\tApple Developer\tdeveloper.apple.com/search/?q={s}\nadoc ansible\tAnsible Docs\tdocs.ansible.com/ansible/latest/search.html?q={s}\nadom\tADOM Wiki\tancardia.wikia.com/wiki/Special:Search?search={s}\nador\tAdorama\twww.adorama.com/l/?searchinfo={s}\nadsb\tADS-B Exchange\twww.adsbexchange.com/?icao={s}\nadsk\tAutodesk Community\tforums.autodesk.com/t5/forums/searchpage/tab/message?q={s}\nadsr\tADSR Sounds\twww.adsrsounds.com/?src={s}\nahdb\tArkhamDB\tarkhamdb.com/find?q={s}\nahkd\tAutoHotkey v2 Docs\twww.autohotkey.com/docs/v2/search.htm?q={s}\naion\tAion Wiki\taion.wikia.com/wiki/index.php?search={s}&fulltext=0\nair1\tAir1\twww.air1.com/search.aspx?searchterm={s}\nairn airnav\tAirNav\tairnav.com/airport/{s}\naish\tAish\twww.aish.com/search/?keywords={s}\nalgo\tAlgorithmia\talgorithmia.com/search?q={s}\nalib\tAuckland Libraries\tdiscover.aucklandlibraries.govt.nz/search?query={s}\nalim\tAliExpress Mobile\tm.aliexpress.com/search.htm?keywords={s}\nalko\tAlko\twww.alko.fi/INTERSHOP/web/WFS/Alko-OnlineShop-Site/fi_FI/-/EUR/ViewParametricSearchBySearchIndex-SimpleGenericSearch?SearchTerm={s}\nalza\tAlza.cz\twww.alza.cz/search.htm?exps={s}\namkt\tAtlassian Marketplace\tmarketplace.atlassian.com/search?q={s}\nammo\tAmmo Depot\twww.ammodepottx.com/#sthash.Bx8Cvh8l.dpbs={s}:\namp3 amazonmp3\tAmazon MP3 Store\twww.amazon.com/s?k={s}&i=digital-music\nanag\tInternet Anagram Server\tnew.wordsmith.org/anagram/anagram.cgi?anagram={s}&t=500&a=n\nanau\tAndroid Authority\twww.androidauthority.com/?q={s}\nanki\tAnkiweb\tankiweb.net/shared/decks/{s}\nanne\tAnimeNewsNetwork Encyclopedia\twww.animenewsnetwork.com/encyclopedia/search/name?only=anime&q={s}\nansa\tAnsa\twww.ansa.it/ricerca/ansait/search.shtml?any={s}\naops\tArt of Problem Solving [Wiki]\tartofproblemsolving.com/wiki/index.php?title=Special:Search&fulltext=Search&search={s}\naoty\tAlbum of The Year\twww.albumoftheyear.org/search?q={s}\napck apackages\tArchLinux Packages\twww.archlinux.org/packages/?sort=&q={s}&maintainer=&last_update=&flagged=&limit=50\napin\tAcademic Progress India\tacademicprogress.in/library/search/?q={s}\napiv\tAmazon Prime Instant Video\twww.amazon.com/s?k={s}&i=prime-instant-video\napkd apkpure\tApkPure\tapkpure.net/search?q={s}\napkm apkmirror\tAPKMirror\twww.apkmirror.com/?s={s}\napln animeplanet anime-planet\tAnime Planet\twww.anime-planet.com/anime/all?name={s}\napod\tNASA - Astronomy Picture of the Day\tapod.nasa.gov/cgi-bin/apod/apod_search?tquery={s}\napro\taprohirdetesingyen.hu\taprohirdetesingyen.hu/osszes-hirdetes/kereses--{s}\narch\tArchLinux Wiki\twiki.archlinux.org/index.php?title=Special:Search&search={s}&go=Go\narcw arcwiki\tARC Raiders Wiki\tarcraiders.wiki/w/index.php?search={s}\narda\tThe Encyclopedia of ARDA\twww.glyphweb.com/arda/search.asp?search={s}\naria\tAria\twww.aria.co.uk/Products?search={s}\narin\tARIN Whois\twhois.arin.net/ui/?q={s}\narms\tARMS Institute\tarmswiki.org/wiki/index.php?search={s}&title=Special:Search&go=Go\nartd artdiscount\tArtDiscount\twww.artdiscount.co.uk/catalogsearch/result/?cat=0&q={s}\narte artefr\tArte (FR)\twww.arte.tv/fr/search/?q={s}&page=1\nascl\tASCL.net - Astrophysics Source Code Library\tascl.net/code/search/{s}\nasda\tAsda Groceries\tgroceries.asda.com/asda-webstore/landing/home.shtml#/search/{s}\nasee\tPapers on Engineering Education Repository (ASEE PEER)\tpeer.asee.org/?q={s}\nasha\tAshadidi\tashadidi.com/search/{s}\nasin\tAmazon (ASIN)\twww.amazon.com/dp/{s}\nasku askubnt aubuntu askubuntu\tAsk Ubuntu\taskubuntu.com/search?q={s}\nasos\tAsos.com\twww.asos.com/search/?q={s}\nastk astock\tAdobe Stock\tstock.adobe.com/search?k={s}\nasus\tAsus\twww.asus.com/us/Search/?SearchKey={s}\nat40\tAmerican Top 40\twww.at40.com/?q={s}\natjs atmospherejs\tAtmosphere\tatmospherejs.com/?q={s}\natom movies\tAtom Tickets\twww.atomtickets.com/search?query={s}\naudf\tAudacity Forum\tforum.audacityteam.org/search.php?keywords={s}\naudi\tAudi\twww.audi.de/de/brand/de/tools/search.html#search={s}\naurp\tArch User Repository Package\taur.archlinux.org/packages/{s}\navis\tapplevis.com\twww.applevis.com/search?search_api_views_fulltext={s}\navvo\tavvo.com\twww.avvo.com/search?query={s}&commit=Search\nawad\tA.Word.A.Day\twordsmith.org/awad/search.html?q={s}\naway\tGet Away Gear\twww.getawaywear.com/search?q={s}\nawde archde\twiki.archlinux.de\twiki.archlinux.de/index.php?search={s}\nazol\tAugsburger Allgemeine\tazol.de/suche/?q={s}\nb3ta\tB3TA\tb3ta.com/search/posts?q={s}\nbaba alibaba\tAlibaba\twww.alibaba.com/trade/search?SearchText={s}\nbabp\tBab.la Polish\ten.bab.la/dictionary/polish-english/{s}\nbadi\tBadi\tbadi.com/us/s/{s}\nbahn\tDeutsche Bahn Reiseauskunft\treiseauskunft.bahn.de/bin/query.exe/dn?S=&Z={s}\nbang bangs heliumbangs\tHelium Bangs\thelium.computer/bangs#{s}\nbase\tBase Search\twww.base-search.net/Search/Results?lookfor={s}&type=all&oaboost=1&ling=1&name=&newsearch=1&refid=dcbasen\nbato batoto\tBatoto\tbato.to/search?name={s}&name_cond=c\nbbci iplayer\tBBC iPlayer\twww.bbc.co.uk/iplayer/search?q={s}\nbbcm\tBBC Mundo\twww.bbc.co.uk/mundo/search/?q={s}\nbbcr\tBBC Resources\twww.bbc.co.uk/search?q={s}\nbbcs\tBitbucket Code Search\tbitbucket.org/search?q={s}\nbbcw\tBBC Weather\twww.bbc.co.uk/weather/search?s={s}\nbbfc\tBritish Board of Film Classification\twww.bbfc.co.uk/search?q={s}\nbbjs\tBabylon.js documentation\tdoc.babylonjs.com/search/?bjsq={s}\nbbus\tBitbucket User\tbitbucket.org/{s}/\nbbuy\tBest Buy\twww.bestbuy.com/site/Brands/Apple/pcmcat128500050005.c?id=pcmcat128500050005&pageType=REDIRECT&issolr=1&searchterm={s}\nbbyc bestbuyca\tBestbuy.ca\twww.bestbuy.ca/en-ca/search?search={s}\nbcdb\tThe Big Cartoon Database\twww.bcdb.com/bcdb/search.cgi?query={s}&amp;bool=and&amp;substring=1\nbday\tBing (past day)\twww.bing.com/search?q={s}&filters=ex1:\"\"ez1\"\"\nbdbk\tBaiduBaike\twapbaike.baidu.com/search/word?word={s}\nbdgc\tBitDegree Online Courses\twww.bitdegree.org/search?q={s}&src=ukw\nbdgl\tBitDegree Learn\twww.bitdegree.org/learn/search?query={s}\nbdlp dblp\tBDLP\tdblp.uni-trier.de/search?q={s}\nbeam\tBeamMachine.net\twww.beammachine.net/de/qsearch.php?q={s}&strict=1\nbeck\tbeck-online\tbeck-online.beck.de/Search?words={s}\nbeet\tBeets Documentation\tbeets.readthedocs.io/en/latest/search.html?q={s}\nbell\tBell\twww.bell.ca/Search?q={s}\nbgea billygraham\tBilly Graham\tbillygraham.org/?s={s}\nbgkj bgkjv\tBibleGateway: King James Version\twww.biblegateway.com/quicksearch/?quicksearch={s}&qs_version=KJV\nbgpt bgptools\tbgp.tools\tbgp.tools/search?q={s}\nbich\tBitInfoCharts\tbitinfocharts.com/comparison/marketcap-{s}.html#log\nbifr\tBioinfo-fr\tbioinfo-fr.net/?s={s}\nbigw\tBig W\twww.bigw.com.au/search/?text={s}&category=\nbili blbl bilibili\tbilibili\tsearch.bilibili.com/all?keyword={s}\nbioc\tBioconductor\tbioconductor.org/help/search/index.html?q={s}\nbird birds\tAll About Birds\twww.allaboutbirds.org/news/search/?q={s}\nbisa\tBisafans.de\twww.bisafans.de/suchbisa.php?q={s}\nbisp\tBisp-Surf\twww.bisp-surf.de/Search/Results?type=AllFields&lookfor={s}&submit=Suchen&limit=20&sort=relevance\nbitc bitch bitchute\tBitChute\twww.bitchute.com/search/?q={s}&sort=date_created+desc\nblcy\tBlockCypher\tlive.blockcypher.com/btc/address/{s}\nblex\t_ Blender Stack Exchange\tblender.stackexchange.com/search?q={s}\nblmb bloom\tBloomberg\twww.bloomberg.com/search?query={s}\nblms\tBritish Library Explore Archives and Manuscripts\tsearcharchives.bl.uk/primo_library/libweb/action/search.do?fn=search&vl(freeText0)={s}\nbmde\tBrickMerge\twww.brickmerge.de/?find={s}\nbndc bcamp bandcamp\tBandcamp\tbandcamp.com/search?q={s}\nbnha\tBoku no Hero Academia Wiki\tbokunoheroacademia.wikia.com/wiki/Special:Search?go&query={s}\nbnil\tBailey Nurseries\twww.baileynurseries.com/imagelibrary/gallery/search/?name={s}&brand=All&plant_type=All&height_lo=&height=f&spread_lo=&spread=f&exposure=All&zone=All&foliage=&dosearch=Do+Search\nbodo\tbodo Verkehrsverbund\twww.bodo.de/suche.html?tx_kesearch_pi1[sword]={s}\nbola parawiki parabolaw\tParabola GNU/Linux Wiki\twiki.parabola.nu/index.php?title=Special:Search&search={s}&go=Go\nbona\tBona\twww.bona.co.za/?s={s}\nbook booking\tBooking.com\twww.booking.com/searchresults.html?ss={s}&si=ai\nboot\tBootstrap\tgetbootstrap.com/docs/4.0/components/{s}/\nbotc\tBlood on the Clocktower Wiki\twiki.bloodontheclocktower.com/index.php?search={s}\nbpop brainpop\tBrainPOP\twww.brainpop.com/search/search.weml?keyword={s}\nbppn\tBppn\tkatalog.bppn.waw.pl/F?func=find-b&request={s}&find_code=WRD&adjacent=N&local_base=PRA01&x=0&y=0&filter_code_1=WLN&filter_request_1=&filter_code_2=WYR&filter_request_2=&filter_code_3=WYR&filter_request_3=&filter_code_4=WFM&filter_request_4=&filter_code_5=WSL&filter_request_5=\nbpro\tBaseball Prospectus\tlegacy.baseballprospectus.com/player_search.php?search_name={s}\nbrde\tBayerischer Rundfunk\twww.br.de/service/suche/index.html?query={s}\nbrim\tBricks in Motion\twww.bricksinmotion.com/forums/search/?action=search&keywords={s}&search=Submit+search&show_as=topics\nbrly\tBrainly\tbrainly.com/app/ask?entry=hero&q={s}\nbrst\tBrawl Stars Wiki\tbrawlstars.fandom.com/wiki/Special:Search?query={s}\nbrtm umods\tUrgence Mods\turgencesmods.fr/mods/?s={s}\nbsky bluesky\tBluesky\tbsky.app/search?q={s}\nbtcm\tBitcoinity Markets\tbitcoinity.org/markets/{s}/USD\nbttv\tBetterTTV\tbetterttv.com/emotes/shared/search?query={s}\nbuej\tBU Alumni Medical Library- E-Journals\tbuprimo.hosted.exlibrisgroup.com/primo-explore/search?query=any,contains,{s}&tab=default_tab&search_scope=default_scope&vid=BU&lang=en_US&offset=0\nbugs\tBugs!\tmusic.bugs.co.kr/search/integrated?q={s}\nbunq\tbunq Together\ttogether.bunq.com/?q={s}\nbusa\tBasket USA\twww.basketusa.com/?s={s}\nbuzz\tPlaybuzz\twww.playbuzz.com/search?query={s}\nbyte\tBytePost\twww.byte-post.com/?s={s}\nbyui\tBrigham Young University - Idaho\twww.byui.edu/search/result?q={s}\nc3tv mccc mediaccc\tC3TV\tmedia.ccc.de/search/?q={s}\ncabq\tCity of Albuquerque\twww.cabq.gov/searchresults?q={s}\ncact\tCactus2000 - Conjugation Table (German)\tconjd.cactus2000.de/index.php?q={s}\ncafr\tCarrefour\twww.carrefour.fr/?q={s}\ncaho\tCardhoarder\twww.cardhoarder.com/cards?data[search]={s}\ncake\tCakePHP API\tapi.cakephp.org/search/{s}\ncald cdic cambridge\tCambridge Dictionary\tdictionary.cambridge.org/search/british/?q={s}\ncall\tQRZCQ\tqrzcq.com/?q={s}&action=search&page=search\ncals\tCalorie Count\twww.caloriecount.com/search/foods?searchpro={s}\ncamd\tCambridge Dictionary (American English)\tdictionary.cambridge.org/search/american-english/direct/?q={s}\ncamg\tCambridge Dictionary (British Grammar)\tdictionary.cambridge.org/us/grammar/british-grammar/{s}\ncapp\tCAPP/USA\twww.cappusa.com/catalogsearch/result/?q={s}\ncath\tCATH database\twww.cathdb.info/search?q={s}\ncbbr\tCollege Basketball Reference\twww.sports-reference.com/cbb/search/search.fcgi?hint=&search={s}&pid=&idx=\nccel\tChristian Classics Ethereal Library\twww.ccel.org/search/fulltext/{s}\nccly\tColor Coded Lyrics\tcolorcodedlyrics.com/?s={s}\nccst csstricks\tCSS Tricks\tcss-tricks.com/search-results/?q={s}\ncctv\tCCTV\tso.cntv.cn/language/english/?qtext={s}\ncdda cddaw\tCataclysm: Dark Days Ahead wiki\tcddawiki.chezzo.com/cdda_wiki/index.php?search={s}\ncdev\tCloudflare Developer Documentation\tdevelopers.cloudflare.com//?q={s}\ncdmn cdomain\tCloudflare Domains\twww.cloudflare.com/domains/search?q={s}\ncdon cdonse\tCDON\tcdon.se/search?q={s}\ncerl\tCERL Thesaurus\tthesaurus.cerl.org/cgi-bin/search.pl?type=l&type=i&type=p&type=c&query={s}\ncern\tCERN Phonebook\tphonebook.cern.ch/phonebook/#search/?query={s}\ncfbr\tCollege Football Reference\twww.sports-reference.com/cfb/search/search.fcgi?search={s}\ncgpt chatgpt\tChatGPT\tchatgpt.com/?prompt={s}\nchar\tcharcod.es\tcharcodes.netlify.app/#{s}\nchip\tCHIP Online\tsuche.chip.de/?q={s}&it=1&submit.x=0&submit.y=0\nchoc\tChocolate Covered Katie\tchocolatecoveredkatie.com/?s={s}\nchow\tChowhound\twww.chow.com/search?type=Topic&from_date=1+year+ago&query={s}\nchuk\tCompanies House\tbeta.companieshouse.gov.uk/search?q={s}\nciao\tCiao.de\twww.ciao.de/sr/q-{s}\ncine\tCinemassacre\tcinemassacre.com/?s={s}&search.x=0&search.y=0\nciti\tCitizendium\tcitizendium.org/wiki?search={s}&title=Special:Search&go=Go+To+Page\ncjeu\tCuria (eu)\tcuria.europa.eu/juris/liste.jsf?language=en&num={s}\nck12\tcK-12.org\twww.ck12.org/search/?q={s}&referrer=top_nav&autoComplete=false\ncktl\t1001cocktails\twww.1001cocktails.com/cocktails/rechercheCocktailsNom.php?mot={s}\nclas\tClas Ohlson\twww.clasohlson.com/se/view/content/search?searchKey=All&search_prefix={s}\nclfp charlotteslaw\tCharlotte's Law & Fine Prints\twww.charlotteslaw.nl/?s={s}\nclhs\tCommonLisp HyperSpec\twww.lispworks.com/cgi-bin/search.cgi?q={s}&cmd=Search!&t=-D--HB-\nclio\tCLIO: Columbia University Library Catalog\tclio.columbia.edu/catalog?q={s}\nclwb\tclwb\tclwb.net/?post_type=event&s={s}\ncmmm cmmmgr\tCMM-Manager Forum\tsupport.qxcmm.com/portal/en/community/search/{s}\ncnba\tColegio Nacional de Buenos Aires\tcnba.uba.ar/search/node/{s}\ncnbc\tCNBC\tsearch.cnbc.com/main.do?target=all&keywords={s}\ncnet\tCNET\twww.cnet.com/search/?searchQuery={s}\ncodw\tCall of Duty Wiki\tcallofduty.wikia.com/wiki/Special:Search?search={s}\ncoho\tCoho Books\tbookmanager.com/760081x/index.php?q=h.tviewer&using_sb=status&qsb=keyword&so=oh&searchtype=keyword&qs={s}&x=0&y=0&qs_file=\ncomc\tCOMC\twww.comc.com/Cards,={s}\ncoms\tCOMS (conference-service.com)\twww.conference-service.com/conferences/conference-search.html?searchwords={s}\nconj\tLe conjugueur\tleconjugueur.lefigaro.fr/conjugaison/verbe/{s}\ncook cooks\tCooks.com\twww.cooks.com/?/q={s}\ncool\tCoolJugator Lithuanian\tcooljugator.com/lt/{s}\ncoop\tCoop\twww.coop.se/handla-online/sok/?q={s}\ncopr\tFedora Copr\tcopr.fedoraproject.org/coprs/fulltext/?fulltext={s}\ncore\tCORE\tcore.ac.uk/search?q={s}\ncorp\topencorporates\topencorporates.com/companies?q={s}\ncoub\tCoub\tcoub.com/search?q={s}\ncpan cpan1 cpanm mcpan metacpan\tMetaCPAN\tmetacpan.org/search?q={s}\ncpap\tCPAP.com\twww.cpap.com/productSearch.php?q=1&query={s}\ncpdl\tChoral Public Domain Library\twww1.cpdl.org/wiki/index.php/Special:Search?search={s}&fulltext=Keyword+search\ncpen codepen\tCodepen\tcodepen.io/search?q={s}&limit=all&depth=everything&show_forks=false\ncppr cppreference\tCppreference\tcppreference.com/w/?search={s}\ncqrq\tCQ Roll Call\twww.rollcall.com/page/search?keyword={s}&advanced=false&sort=relevance\ncram\tCram\twww.cram.com/search?query={s}&submit=Search\ncran\tcran.r-project.org\tfinzi.psych.upenn.edu/cgi-bin/namazu.cgi?query={s}&max=100&result=normal&sort=score&idxname=functions&idxname=vignettes&idxname=views\ncrdb\tCockroachDB Docs\twww.cockroachlabs.com/docs/search.html?q={s}\ncrep creps consumer\tConsumer Reports\twww.consumerreports.org/search/?query={s}\ncric\tCriterion Channel\twww.criterionchannel.com/search?q={s}\ncrol\tCroL\twww.crol.hr/index.php/search?searchword={s}&searchphrase=all\ncron\tCrontab.guru\tcrontab.guru/#{s}\ncrsh shards\tCrystal Shards\tshards.info/search?query={s}\ncrux\tCRUX\tcrux.nu/portdb/?a=search&q={s}\ncsdb\tThe C64 Scene Database\tnoname.c64.org/csdb/search/?seinsel=all&search={s}\ncslq lcsgo\tLiquipedia Counter-Strike Wiki\twiki.teamliquid.net/counterstrike/index.php?title=Special:Search&search={s}&go=Go\ncsse\tComputer Science - Stack Exchange\tcs.stackexchange.com/search?q={s}\ncsst\tCSS-Tricks\tcss-tricks.com/?s={s}\nctan\tCTAN.org\tctan.org/search/?phrase={s}&x=1&PORTAL=on&PKG=on&AUTHORS=on&TOPICS=on&max=16\nctx7 context7\tContext7\tcontext7.com/?q={s}\ncudl\tCambridge Digital Library\tcudl.lib.cam.ac.uk/search?keyword={s}\nculy\tCuly\twww.culy.nl/?s={s}\ncved cvedtls\tCVE Details\tcvedetails.com/cve-details.php?t=1&cve_id={s}\ncwde\tWikipedia - Zitierhilfe\tde.wikipedia.org/w/index.php?title=Spezial:Zitierhilfe&page={s}\ncyen\tGoogle Translate - Welsh to English\ttranslate.google.com/#cy/en/{s}\ndaen\tGoogle Translate da-en\ttranslate.google.com/#da/en/{s}\ndanm\tDragon Age NexusMods\twww.nexusmods.com/dragonage/search/?gsearch={s}&gsearchtype=mods\ndapi drupalapi\tDrupal API\tapi.drupal.org/api/drupal/latest/search/{s}\ndarc\tThe Digital Archive\twww.d-archive.org/?s={s}\ndark\tDuckDuckGo Dark Theme\tduckduckgo.com/?q={s}&kae=d\ndart\tdartlang\twww.dartlang.org/search.html?q={s}\ndaru\tdic.academic.ru\tdic.academic.ru/searchall.php?SWord={s}&from=xx&to=ru&did=&stype=0\ndash\tDigital Access to Scholarship at Harvard\tdash.harvard.edu/search?scope=/&query={s}&rpp=10&sort_by=0&order=DESC\ndata datasearch\tGoogle Dataset Search\ttoolbox.google.com/datasetsearch/search?query={s}\ndaum\tDaum\tsearch.daum.net/search?w=tot&q={s}\ndb2z\tIBM DB2 for z/OS doc search\twww.ibm.com/support/knowledgecenter/search/{s}?scope=SSEPEK_11.0.0\ndbgb\tBGB - dejure.org\tdejure.org/gesetze/BGB/{s}.html\ndbnf\tData Bnf\tdata.bnf.fr/search?term={s}\ndbnl\tDigitale Bibliotheek voor de Nederlandse Letteren\tdbnl.nl/zoeken/zoekeninteksten/index.php?zoek={s}\ndcnr\tPennsylvania Department of Conservation and Natural Resources\twww.dcnr.pa.gov/pages/search.aspx?q={s}\ndcss\tCrawl Wiki\tcrawl.chaosforge.org/index.php?title=Special:Search&profile=default&search={s}&fulltext=Search\ndcul\tDublin City University Library Catalogue\tcapitadiscovery.co.uk/dcu/items?query={s}\nddev\tDebian Developer's pkgs overview\tqa.debian.org/developer.php?login={s}\nddgc ddg-calc ddg-calculator\tDuckDuckGo Calculator\tduckduckgo.com/?q={s}&ia=calculator\nddgd\tDuckDuckGo dictionary definitions\tduckduckgo.com/?q={s}&ia=definition\nddgf\tDuckDuckgo France\tduckduckgo.com/?kl=fr-fr&q={s}\nddgm\tDuckDuckGo Maps\tduckduckgo.com/?q={s}&iaxm=maps\nddgn ddg-n ddg-news\tDuckDuckGo news\tduckduckgo.com/?q={s}&iar=news&ia=news\nddgv\tDuckDuckGo Video Search\tduckduckgo.com/?q={s}&iar=videos&iax=videos&ia=videos\nddjt\tDigital DJ Tips\twww.digitaldjtips.com/?s={s}\ndeal\tDealBook\tdealbook.nytimes.com/?s={s}\ndebg\tGoogle Translate de-bg\ttranslate.google.com/#view=home&op=translate&sl=de&tl=bg&text={s}\ndeeo\tdict.cc: Esperanto-Deutsch\tdeeo.dict.cc/?s={s}\ndees\tDict.cc Deutsch-Spanisch\tdees.dict.cc/?s={s}\ndehr\tdict.cc DE <> HR\tdehr.dict.cc/?s={s}\ndehu\tGoogle Translate de-hu\ttranslate.google.com/#de/hu/{s}\ndeic\tDeichmanske Biblotek\tdeichman.no/sok/{s}\ndeit\tDict CC DE <> IT\tdeit.dict.cc/?s={s}\ndell\tDell\twww.dell.com/en-us/search/{s}\ndeno\tdict.cc (deno)\tdeno.dict.cc/?s={s}\ndenv\tDragen en Voeden Forum\tforum.dragen-en-voeden.nl/search.php?keywords={s}&terms=all&author=&sc=1&sf=all&sr=posts&sk=t&sd=d&st=0&ch=300&t=0&submit=Zoek\ndepl\tgoogle translate de-pl\ttranslate.google.com/#de/pl/{s}\nderu\tGoogle Translate (deru)\ttranslate.google.com/#view=home&op=translate&sl=de&tl=ru&text={s}\ndesc\tDescriptionari\tdescriptionari.com/q/{s}\ndesi desiclik\tDesiClik\twww.desiclik.com/_search.php?page=1&q={s}\ndesv\tdict.cc (desv)\tdesv.dict.cc/?s={s}\ndevo\tDev.Opera\tdev.opera.com/search?q={s}\ndhlf\tDHL Freight\tactivetracing.dhl.com/DatPublic/datSelection.do?search=consignmentId&at=cons_ordercode&valueShipmentOrderField={s}&focus=search2&searchConsignmentId=track\ndibe\tDifference Between\twww.differencebetween.net/search/?q={s}\ndibs\t1st Dibs\twww.1stdibs.com/search/?q={s}\ndico\tDico des Ados\tdicoado.org/wiki/index.php?search={s}\ndict\tDict.org\twww.dict.org/bin/Dict?Form=Dict2&Database=*&Query={s}\ndifm\tDigitally Imported\twww.di.fm/search?q={s}\ndigg\tDigg\tdigg.com/search?q={s}\ndigi\tDigi\twww.digi.no/sok?query={s}\ndiki\tdiki.pl\twww.diki.pl/slownik-angielskiego/?q={s}\ndist\tDistrelec\twww.distrelec.de/search?q={s}\ndiva\tDiVA - Digitala Vetenskapliga Arkivet\twww.diva-portal.org/smash/resultList.jsf?dswid=8805&language=en&searchType=SIMPLE&query={s}&af=[]&aq=[[]]&aq2=[[]]&aqe=[]&noOfRows=50&sortOrder=author_sort_asc&sortOrder2=title_sort_asc&onlyFullText=false&sf=all\ndivi\tDivi\twww.elegantthemes.com/documentation/?s={s}&submit.x=0&submit.y=0\ndjay\tDeejay.de\twww.deejay.de/{s}\ndjtt\tDJTechTools\twww.djtechtools.com/?s={s}\ndkes\tDigikey ES\twww.digikey.es/products/es?keywords={s}\ndkfr\tDigiKey.fr\twww.digikey.fr/product-search/fr?keywords={s}\ndkit\tDigikey Italy\twww.digikey.it/products/it?keywords={s}\ndkwk\tDokuWiki\twww.dokuwiki.org/start?do=search&id={s}\ndles\tDeepL\twww.deepl.com/translator#au/es/{s}\ndlmf\tNIST Digital Library of Mathematical Functions\tdlmf.nist.gov/search/search?q={s}\ndlpo priberam\tPriberam\twww.priberam.pt/dlpo/{s}\ndman debman\tDebian Manpages\tdyn.manpages.debian.org/jump?q={s}\ndmap kmap kamap\tKakao Map\tmap.kakao.com/?q={s}\ndmde\tDM.DE\twww.dm.de/search?query={s}\ndnab netapi dotnetapi\t.NET API Browser\tlearn.microsoft.com/en-us/dotnet/api/?term={s}\ndnde\tDict-Na'vi.com\tdict-navi.com/de/dictionary/list/?type=search&search_term={s}\ndoaj\tDirectory of Open Access Journals\twww.doaj.org/search?source={\"query\":{\"query_string\":{\"query\":\"{s}\",\"default_operator\":\"AND\"}},\"from\":0,\"size\":10}\ndocc doccde\tDocCheck\tflexikon.doccheck.com/de/index.php?title=Spezial:Suche&q={s}\ndoco\tDonationCoder\twww.donationcoder.com/forum/index.php?action=search2&search={s}\ndocs scribd\tScribd.com\twww.scribd.com/search?query={s}\ndohp\tD.O.H.P.\tdohp.com/search?q={s}\ndoit\tDoItYourself.com\twww.doityourself.com/search?dsp=how-to&psearch={s}\ndomu\tdomu\twww.domu.com/chicago/apartment-search2?domu_search={s}\ndomw\tDominion Strategy Wiki\twiki.dominionstrategy.com/index.php?search={s}&go=Go&title=Special:Search\ndoom\tDoom Wiki\tdoomwiki.org/wiki/Special:Search?search={s}\ndota\tDota 2 Wiki\tliquipedia.net/dota2/index.php?search={s}\ndown isup dfeojm updown down4me downfor isitdown downforme\tDown For Everyone Or Just Me\tdownforeveryoneorjustme.com/{s}\ndpdt\tDPD Online Tracking\ttracking.dpd.de/cgi-bin/delistrack?typ=1&pknr={s}\ndpla\tDigital Public Library of America\tdp.la/search?utf8=%E2%9C%93&q={s}\ndplb\tDPLB\twww.dblp.org/search/index.php#query={s}\ndpmt\tDebian Python Modules Team git repo\tanonscm.debian.org/git/python-modules/packages/{s}.git\ndpub\tDartlang Packages\tpub.dartlang.org/search?q={s}\ndrag\tDicionario da Real Academia Galega\tacademia.gal/dicionario_rag/searchNoun.do?nounTitle={s}\ndrdb dynamicrange\tDynamic Range Database\tdr.loudness-war.info/album/list?artist={s}\ndrdk\tDanmark Radio\twww.dr.dk/search/Result?query={s}\ndref pronounce dictionaryr\tDictionary (reference)\tdictionary.reference.com/browse/{s}\ndreg\tDiario Registrado\twww.diarioregistrado.com/search?text={s}\ndrly\tDirectlyrics\twww.directlyrics.com/search/?q=direct+lyrics&ie=utf-8&q={s}\ndrop\tMailDrop\twww.maildrop.cc/inbox/{s}\ndrtv\tDR Tv\twww.dr.dk/tv/soeg/{s}\nds2w\tDark Souls 2 Wiki\tdarksouls2.wikidot.com/search:site/q/{s}\nds3w\tDark Souls 3 Wiki\tdarksouls3.wikidot.com/search:site/a/p/q/{s}\ndsrt\tDisroot Search\tsearch.disroot.org/?q={s}\ndste\tD-Seite\twww.d-seite.de/vis/vis.php?lemma={s}\ndstr\tDon't Sweat The Recipe\tdontsweattherecipe.com/?s={s}\ndtag\tDebTags\tdebtags.debian.net/search/?q={s}\nducx\tFabasoft app.ducx Help\thelp.appducx.com/index.php?topic=doc/Search-Result/index_en.htm&q={s}\nduet\tDuet3D Documentation\tduet3d.dozuki.com/Search?query={s}\nduff dbuff dotabuff\tDotabuff\twww.dotabuff.com/search?q={s}\nduss\tDussmann das Kulturkaufhaus\tkulturkaufhaus.buchhandlung.de/shop/quickSearch?searchString={s}\ndwdl\tDWDL\twww.dwdl.de/features/suche/?suche={s}\ndwds\tDWDS\twww.dwds.de/?qu={s}\ndwru\tDark-World.ru\tdark-world.ru/search/?q={s}\ne.at ebat\tEbay Austria\twww.ebay.at/sch/i.html?_nkw={s}\ne.au\tEbay Australia\twww.ebay.com.au/sch/?_nkw={s}&_sacat=0\ne.de\tEbay Germany\twww.ebay.de/sch/i.html?_nkw={s}\ne.uk\tEbay UK\twww.ebay.co.uk/sch/i.html?_nkw={s}\ne926\te926\te926.net/posts?tags={s}\nebth\tEverything But the House\twww.ebth.com/search?q={s}\necia\tECIA Authorized\twww.eciaauthorized.com/search?pn={s}\necli\tCuria\tcuria.europa.eu/juris/liste.jsf?critereEcli={s}\necob\tecobookstore.de/\twww.ecobookstore.de/shop/quickSearch?searchString={s}\necom\teSpirit Community\tcommunity.e-spirit.com/search.jspa?peopleEnabled=true&userID=&containerType=&container=&spotlight=true&q={s}\nedbc\texploit-db.com\twww.exploit-db.com/search/?action=search&text={s}\nedut\tEdutin\tedutin.com/cursos/buscar/{s}\negdl\tEurographics Digital Library\tdiglib.eg.org/discover?query={s}&submit=Go\nehow\teHow\twww.ehow.com/search.html?s={s}\nehri\tEuropean Holocaust Research Infrastructure\tportal.ehri-project.eu/search?q={s}\neips\tEIPs GitHub Issues\tgithub.com/ethereum/EIPs/issues?q={s}\nejoy\tEjoy\tejoy-english.com/go/wordhunt?word={s}\nekac\tebay Kleinanzeigen Aachen\twww.ebay-kleinanzeigen.de/s-aachen/{s}/k0l1921\nekhr\tKleinanzeigen Hannover\twww.ebay-kleinanzeigen.de/s-hannover/{s}/k0l3155\nekwb\tEK Water Blocks\twww.ekwb.com/shop/catalogsearch/result/?q={s}\nel19\tEl 19 Digital\twww.el19digital.com/busqueda/articulos?q={s}\nelen\tGoogle translate el-en\ttranslate.google.com/#el/en/{s}\neley\twww.eleymcqueen.blogspot.in\teleymcqueen.blogspot.in/search?q={s}\nelfa\tElfa Distrelec\twww.elfa.se/elfa3~se_sv/elfa/init.do?sq={s}\neli5\tReddit ELI5\twww.reddit.com/r/explainlikeimfive/search?q={s}&restrict_sr=on&sort=relevance&t=all\nelix\tElix Dictionnaire LSF\twww.elix-lsf.fr/spip.php?page=recherche_definitions&recherche={s}&lang=fr\nemag\temag.ro\twww.emag.ro/search/{s}\nenar\tGoogle Translate Englsih to Arabic\ttranslate.google.com/#view=home&op=translate&sl=en&tl=ar&text={s}\nenbn\tEnglish to Bangali Dictionary\twww.english-bangla.com/dictionary/{s}\nenbr enpt\tGoogle Translator\ttranslate.google.com/#en/pt/{s}\nency\tGoogle Translate - English to Welsh\ttranslate.google.com/#en/cy/{s}\nenda en2da\tTranslate English to Danish\ttranslate.google.com/#en/da/{s}\nende\tGoogle Translate (en2de)\ttranslate.google.com/#en/de/{s}\nenel\tGoogle translate en-el\ttranslate.google.com/#en/el/{s}\nenes gtsp\tGoogle translate en-es\ttranslate.google.com/#en/es/{s}\nenfi\tGoogle Translate to Finnish\ttranslate.google.com/#en/fi/{s}\nenfr en2fr gtenfr\tGoogle Traduction\ttranslate.google.com/#en/fr/{s}\nengr engrxiv\tEngineering Archive\tengrxiv.org/search/search?query={s}\nenhe\tGoogle Translate (en2iw)\ttranslate.google.com/#en/iw/{s}\nenhu\tGoogle Translate en-hu\ttranslate.google.com/#en/hu/{s}\nenid\tGoogle Translate (en2id)\ttranslate.google.com/translate#en/id/{s}\nenig enigma\tEnigma: Unpuzzling difficult Latin readings in medieval manuscripts\tenigma.huma-num.fr/index.php?q=1&w={s}\nenit gtenit\tGoogle translate en-it\ttranslate.google.com/#en/it/{s}\nenkr\tGoogle Translate English-Korean\ttranslate.google.com/#en/ko/{s}\nenlt\tGoogle Translate English to Lithuanian\ttranslate.google.com/#en/lt/{s}\nenmu\tEastern New Mexico University\twww.enmu.edu/search?q={s}\nennl en2nl\tGoogle Translate en-nl\ttranslate.google.com/#en/nl/{s}\nenno\tGoogle Translate en-no\ttranslate.google.com/#view=home&op=translate&sl=en&tl=no&text={s}\nenoj\tThe Ojibwe People's Dictionary (English)\tojibwe.lib.umn.edu/search?utf8=%E2%9C%93&q={s}&commit=Search&type=english\nenpl\tGoogle Translate (English to Polish)\ttranslate.google.com/#en/pl/{s}\nenru en2ru\tGoogle Translate (en2ru)\ttranslate.google.com/#en/ru/{s}\nensl\tGoogle Translate en-sl\ttranslate.google.com/#en/sl/{s}\nensv\tGoogle Translator (English -> Swedish)\ttranslate.google.com/#en/sv/{s}\nenth trenth\tGoogle Translate (EN-TH)\ttranslate.google.com/#en/th/{s}\nentr\tGoogle Translate (en2tr)\ttranslate.google.com/#en/tr/{s}\nenum\tenumquery.com\tenumquery.com/lookup?e164={s}\nenwn\tEnglish WIkinews\ten.wikinews.org/w/index.php?search={s}\neoen\tGoogle Translate (eo2en)\ttranslate.google.com/#eo/en/{s}\nepfl\tEPFL\tsearch.epfl.ch/web.action?q={s}\nepic\tEpic Games\twww.epicgames.com/bing-search?keyword={s}\nepmc europepmc\tEuropean Pubmed Central\teuropepmc.org/search?query={s}\neppl\tEl Paso Public Library\telpasopl.ent.sirsi.net/client/en_US/default/search/results?ln=en_US&q={s}\nepsg\tSpatial Reference\tspatialreference.org/ref/?search=epsg:{s}\neric\tEducation Resources Information Center\teric.ed.gov/?q={s}\nerlm\tErlang Module Documentation\terlang.org/doc/man/{s}.html\nesde\tGoogle Translate es - de\ttranslate.google.de/#view=home&op=translate&sl=es&tl=de&text={s}\nesea\tESEA\tplay.esea.net/index.php?s=search&query={s}\nesen\tGoogle translate es-en\ttranslate.google.com/#es/en/{s}\neset\tESET Knownledge Base\tsupport.eset.com/search/?search={s}\nesfr\tGoogle translate es-fr\ttranslate.google.com/#es/fr/{s}\neshu\tGoogle Translate es-hu\ttranslate.google.hu/#es/hu/{s}\nesit\tGoogle translate es-it\ttranslate.google.com/#es/it/{s}\nesk8\tElectric Skateboard Builders Forum\twww.electric-skateboard.builders/search?q={s}\nespn\tESPN.com\twww.espn.com/search/results?q={s}\nespt\tGoogle Translate Spanish-Portuguese\ttranslate.google.com/#es/pt/{s}\nesrb\tEntertainment Software Rating Board\twww.esrb.org/search/?searchKeyword={s}\netde\tExcel Translator [DE]\tde.excel-translator.de/{s}/\neten\tExcel Translator [EN]\ten.excel-translator.de/{s}/\nethl\tETH Library\tsearch.library.ethz.ch/primo-explore/search?query=any,contains,{s}&tab=default_tab&search_scope=default_scope&vid=DADS&lang=en_US&offset=0\nethz\tSeminar for statistics\twww.ethz.ch/en/utils/search.html?search={s}\netsy\tEtsy\twww.etsy.com/search?q={s}\neuvd\tEuropean Vulnerability Database\teuvd.enisa.europa.eu/search?text={s}\neveu\tEVE University Wiki\twiki.eveuniversity.org/w/index.php?title=Special:Search&search={s}\neviq\teviQ\twww.eviq.org.au/search?searchtext={s}\nexex\tExperts Exchange\twww.experts-exchange.com/searchResults.jsp?searchTerms={s}&searchType=10\nexpo\tExpo Documentation\tdocs.expo.io/versions/latest/sdk/{s}\nf3nm\tFallout 3 NexusMods\twww.nexusmods.com/fallout3/search/?gsearch={s}&gsearchtype=mods\nfair\tFairness and Accuracy in Reporting\tfair.org/?s={s}\nfake fakespot\tFakespot\twww.fakespot.com/analyze?url={s}\nfark\tFark.com\twww.fark.com/hlsearch?&qq={s}\nfarr\twww.farrvintners.com\twww.farrvintners.com/winelist.php?keywords={s}\nfatv fanart\tFanart.tv\tfanart.tv/?sect=all&s={s}\nfbee frmb framabee\tFramaBee\tframabee.org/?q={s}\nfccf\tfreeCodeCamp Forum\twww.freecodecamp.org/forum/search?q={s}\nfcit\tFlorida Center for Instructional Technology\tfcit.usf.edu/search/index.php?searchWords={s}\nfddb\tfddb.info\tfddb.info/db/de/suche/?udd=0&cat=site-de&search={s}\nfdic\tfinedictionary\tfinedictionary.com/{s}.html\nfeet wfeet wikifeet\twikiFeet\twww.wikifeet.com/search/{s}\nfefe\tFefes Blog\tblog.fefe.de/?q={s}\nfelo\tFelo\tfelo.ai/search?q={s}\nfgow\tFate/Grand Order Wikia\tfategrandorder.wikia.com/wiki/Special:Search?query={s}\nfhem\tFHEM\twiki.fhem.de/w/index.php?search={s}\nfhsu\tFort Hays State University\tfhsu.edu/searchresults.aspx?query={s}\nfhub fosshub\tFossHub\twww.fosshub.com/search/{s}\nfide\tFide - World Chess Federation\tratings.fide.com/search.phtml?search={s}\nfido\tFido\twww.fido.ca/consumer/search?q={s}\nfien\tGoogle Translate (fi2en)\ttranslate.google.com/#fi/en/{s}\nfifa\tFIFA\twww.fifa.com/search/?q={s}\nfigs\tFigura Documentation\tapplejuiceyy.github.io/figs/latest/search/?q={s}\nfilm\tfilmaffinity\twww.filmaffinity.com/es/search.php?stext={s}\nfink\tFink Project\tpdb.finkproject.org/pdb/browse.php?summary={s}\nfinn\tFinn.no\twww.finn.no/globalsearchlander?q={s}\nfino\tFinoFilipino\tfinofilipino.org/?s={s}\nfish\tfishshell.com\tfishshell.com/docs/current/commands.html#{s}\nflat fthub flathub\tFlathub\tflathub.org/apps/search?q={s}\nflax\tFLAX Docs\tflax.readthedocs.io/en/latest/search.html?q={s}\nflis\tMilitary Part Lookup\twww.webflis.us//webflis.aspx?All={s}\nflix\tFlixster\twww.flixster.com/search/?search={s}\nfman bsdman freebsdman\tFreeBSD Man Pages\twww.freebsd.org/cgi/man.cgi?query={s}\nfmod factoriomods\tFactorio Mods\tmods.factorio.com/search?query={s}\nfnac\tfnac\trecherche.fnac.com/SearchResult/ResultList.aspx?Search={s}\nfnaf\tFNAF Wiki\tfreddy-fazbears-pizza.fandom.com/search?query={s}\nfnet finanzennet\tfinanzen.net\twww.finanzen.net/suchergebnis.asp?_search={s}\nfonq\tfonq\twww.fonq.be/nl_BE/search/?search_term={s}#s=2\nfont\tIdentifont\twww.identifont.com/find?similar={s}\nfood\tFood.com\twww.food.com/recipe-finder/all/{s}\nfool\tFool.com\twww.fool.com/search/index.aspx?go=1&site=USMF&q={s}&source=ifltnvsnq0000001&mbbid=BoardID&mbmid=MessageID\nfort\tFortnite Wiki\tfortnite.gamepedia.com/index.php?search={s}\nfotf\tFocus on the Family\twww.focusonthefamily.com/search-results#q={s}&t=FocusOnTheFamilyOnly&sort=relevancy\nfowg\tForce of Will German Database\twww.fowsystem.com/de/Kartendatenbank?page=&CERCA=cerca&cardname={s}&block=ALL&edition=ALL&REGATT=or&cardnumber=&ABILITYTEXT=&ATKMIN=0&ATKMAX=2500&DEFMIN=0&DEFMAX=2500\nfpop\tIncendar funko pop search\tincendar.com/funko_pop_search.php?search={s}\nfr24 fr24f flightradar\tFlightradar24\twww.flightradar24.com/data/flights/{s}\nfrad\tFriday Ad\twww.friday-ad.co.uk/uk/search/?keywords={s}\nfred\tFRED Economic Data\tresearch.stlouisfed.org/fred2/search?st={s}\nfren fr2en\tGoogle Translate fr-en\ttranslate.google.com/#fr/en/{s}\nfres\tGoogle translate fr-es\ttranslate.google.com/#fr/es/{s}\nfrge refrge\tReverso (frge)\tdictionnaire.reverso.net/francais-allemand/{s}\nfrit\tGoogle Translate French to Italian\ttranslate.google.com/#fr/it/{s}\nfrjp\tReverse (frjp)\tdictionnaire.reverso.net/francais-japonais/{s}\nfrpl\tReverso (frpl)\tdictionnaire.reverso.net/francais-polonais/{s}\nfrru\tGoogle Translate FR-RU\ttranslate.google.com/#fr/ru/{s}\nfsde\tfernsehserien.de\twww.fernsehserien.de/suche/{s}\nfsfe\tFree Software Foundation Europe\tfsfe.org/cgi-bin/search.cgi?l=en&x=0&y=0&q={s}\nftln\tfuturelearn\twww.futurelearn.com/search?q={s}\nftlr\tDicE Magazine\twww.dicemagazine.com/search?q={s}\nftnl\tfilmtotaal.nl\twww.filmtotaal.nl/zoeken/?q={s}\nfuji\tFuji TV\twww.fujitv.co.jp/search/index.html?keyword={s}\nfuni\tFunimation\twww.funimation.com/search/?q={s}\nfwcj\tFoowWishes\tfoodwishes.blogspot.com/search?q={s}\nfwtv\tFWTV\twww.fwtv.tv/buscar/{s}\nfyyd\tfyyd\tfyyd.de/search?search={s}\ng.at\tGoogle Austria\twww.google.at/#q={s}\ng.de\tGoogle Germany\twww.google.de/#q={s}\ngadv\tG Adventures\twww.gadventures.com/search/?q={s}\ngaen\tGoogle Translate (ga2en)\ttranslate.google.com/#ga/en/{s}\ngaia\tVila Nova de Gaia\twww.vn-gaia.com/search?SearchForm[keyword]={s}&SearchForm[limitSpaceGuids]=\ngame\tGame\twww.game.co.uk/webapp/wcs/stores/servlet/AjaxCatalogSearch?storeId=10151&catalogId=10201&langId=44&pageSize=&beginIndex=0&sType=SimpleSearch&resultCatEntryType=2&showResultsPage=true&pageView=image&predictiveSearchURL=&searchTerm={s}&searchBtn=z\ngawi\tGabler Wirtschaftslexikon\twirtschaftslexikon.gabler.de/search/content?keys={s}\ngban gamebanana\tGameBanana\tgamebanana.com/skins/search?search={s}\ngbat\tGBAtemp\tgbatemp.net/search/87708019/?q={s}\ngbeo\tGlosbe (eneo)\ten.glosbe.com/en/eo/{s}\ngbip\tGlobal books in print\twww.booksinprint.com/Search/Results?q=quicksearch-all:{s}&op=1&qs=1\ngbks googlebooks\tGoogle Books\tbooks.google.com/books?q={s}&btnG=Search+Books\ngcat\tGoogle Catalan\twww.google.cat/#q={s}\ngcba\tGobierno de la Ciudad de Buenos Aires\twww.buenosaires.gob.ar/bweb/search?keys={s}\ngcro\tGoogle Croatia\twww.google.hr/#q={s}&*\ngdef\tGoogle define\twww.google.com/search?hl=en&q=define+{s}\ngdev\tGamedev Stackexchange\tgamedev.stackexchange.com/search?q={s}\ngdgt\tgdgt\tgdgt.com/search/{s}\ngdlc\tGran diccionari de la llengua catalana\twww.diccionari.cat/cgi-bin/AppDLC3.exe?APP=CERCADLC&GECART={s}&x=0&y=0\ngdns\tGoogle Public DNS\tdns.google.com/query?name={s}&type=A&dnssec=true\nge-t getracker\tGE-Trakcer\twww.ge-tracker.com/names/{s}\ngear\tGbase.com\twww.gbase.com/gear?q={s}\ngeek\tGeek's Curiosity\twww.geeks-curiosity.net/?s={s}\ngeen\tGoogle Translate German to English\ttranslate.google.com/#ge/en/{s}\ngefr regefr\tReverso (gefr)\tdictionnaire.reverso.net/allemand-francais/{s}\ngeiz\tGeizhals (eu)\tgeizhals.eu/?fs={s}\ngene\tNCBI Gene\twww.ncbi.nlm.nih.gov/gene/?term={s}\ngfaq\tGameFAQs\twww.gamefaqs.com/search/index.html?game={s}\ngfbf\tGeriafurch (brfr)\tgeriafurch.bzh/fr?q={s}&d=brfr\ngffb\tGeriafurch\tgeriafurch.bzh/fr?q={s}&d=frbr\nggca\tGabGagnon.ca\tgabgagnon.ca/?s={s}\nghat geizhalsat\tGeizhals (at)\tgeizhals.at/?in=&fs={s}\nghde\tGeizhals (de)\tgeizhals.de/?fs={s}\nghjs\tGitHub JavaScript Code\tgithub.com/search?l=JavaScript&o=desc&q={s}&s=indexed&type=Code\nghpr ghpull\tGitHub Pull Requests\tgithub.com/search?q={s}&type=pullrequests\nghus\tGitHub User\tgithub.com/{s}/\ngiau\tGoogle Images Australia\twww.google.com.au/search?tbm=isch&q={s}&tbs=imgo:1\ngica\tGoogle.ca Image Search\twww.google.ca/search?q={s}&tbm=isch\ngiff\tGif Finder\tgif-finder.com/?s={s}\ngifl\tGoogle: I'm Feeling Lucky\tgoogle.com/search?btnI=1&q={s}\ngiga gigablast\tGIGABLAST\twww.gigablast.org/search?q={s}\ngist\tGitHub Gists\tgist.github.com/search?q={s}\ngit2\tlibgit2 documentation\tlibgit2.github.io/libgit2/#HEAD/search/{s}\ngiti\tGoogle Maps (French)\twww.google.fr/maps/dir/{s}\ngitl\tGoogle IT\twww.google.it/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\ngiuk\tGoogle Images UK\twww.google.co.uk/search?tbm=isch&q={s}&tbs=imgo:1\ngive\tGivero\twww.givero.com/search?q={s}\nglab gitlab\tGitLab\tgitlab.com/search?utf8=%E2%9C%93&search={s}\nglse\tGerman Language Stack Exchange\tgerman.stackexchange.com/search?q={s}\ngman gsupport\tGoogle Support\tsupport.google.com/search?q={s}\ngmat\tGoogle Maps Austria\twww.google.at/maps/search/{s}\ngmau\tGoogle Maps Australia\twww.google.com.au/maps/search/{s}\ngmca\tGoogle Maps Canada\twww.google.ca/maps/?q={s}\ngmcl\tGoogle Maps Chile\twww.google.cl/maps/place/{s}\ngmde gmnl mapsde\tGoogle Maps DE\twww.google.de/maps/place/{s}\ngmfr\tmaps.google.com\twww.google.fr/maps/search/{s}\ngmil\tGoogle Maps Israel\twww.google.co.il/maps/search/{s}/?hl=iw\ngmit\tGoogle Maps (it)\twww.google.it/maps?q={s}\ngmjp\tGoogle Maps JP\twww.google.co.jp/maps/place/{s}\ngmob\tGoogle (mobile site viewer)\twww.google.com/gwt/x?u={s}\ngmod\tGMod wiki\twiki.garrysmod.com/page/Special:Search?search={s}&fulltext=Search\ngmps\tGeekMPS\tgeekmps.fr/component/search/?searchword={s}\ngmsi\tGoogle Maps SI\twww.google.si/maps/search/{s}/\ngmtw\tGoogle map (Taiwan)\twww.google.com.tw/maps?hl=zh-TW&q={s}\ngmuk\tGoogle Maps (uk)\twww.google.co.uk/maps?q={s}\ngnat\tGoogle News Austria\twww.google.at/#q={s}&tbm=nws\ngnau\tGoogle News Australia\tnews.google.com/search?q={s}&hl=en-AU&gl=AU&ceid=AU:en\ngnca\tGoogle News (Canada)\tnews.google.com/search?hl=en-CA&q={s}&gl=CA&ceid=CA:en\ngncr\tGoogle No Country Redirect\twww.google.com/search?gws_rd=cr&gl=us&hl=en&num=20&q={s}\ngnda\tGoogle (In Depth Articles)\twww.google.com/?gws_rd=ssl#q={s}&tbs=ida:1&gl=us\ngnde\tGoogle News Germany\tnews.google.com/news/search/section/q/{s}?hl=de&ned=de\ngnfr\tGoogle News French\twww.google.fr/search?aq=f&hl=fr&gl=fr&tbm=nws&btnmeta_news_search=1&q={s}\ngnit\tGoogle News Italian\twww.google.it/search?q={s}&hl=it&tbm=nws\ngnlm\tThe Global New Light of Myanmar\tglobalnewlightofmyanmar.com/?s={s}\ngnnl\tGoogle News Nederland\twww.google.com/search?hl=nl&gl=nl&tbm=nws&q={s}\ngnse\tGoogle News Sweden\tnews.google.com/search?q={s}&hl=sv&gl=SE&ceid=SE:sv\ngnuk\tGoogle News UK\twww.google.co.uk/search?hl=en&gl=uk&tbm=nws&authuser=0&q={s}\ngoat\tGoatbots\twww.goatbots.com/search/{s}\ngogo goodg\tGoodGopher\twww.goodgopher.com/SearchResults.asp?query={s}&pr=GG\ngoiw\tGuns of Icarus Wiki\tgunsoficarusonline.fandom.com/wiki/Special:Search?query={s}\ngold\tIUPAC Gold Book\tgoldbook.iupac.org/terms/search/{s}\ngood\tBanggood\tm.banggood.com/search/{s}.html\ngooj\tGoo Jisho\tdictionary.goo.ne.jp/srch/all/{s}/m0u/\ngosv googlesv\tGoogle El Salvador\twww.google.com.sv/#q={s}\ngoto\tGoto Google link shortener\tgoto.google.com/{s}\ngpat patent\tGoogle Patents\tpatents.google.com/?oq={s}\ngpau\tGreenpeace Australia\twww.greenpeace.org/australia/en/System-templates/Site-Settings-Pages/Search/?all={s}\ngpdp\tGarante Privacy\twww.gpdp.it/home/ricerca/-/search/key/{s}\ngpdr\tgpodder.net\tgpodder.net/search/?q={s}\ngpea\tGreenpeace East Asia\twww.greenpeace.org/eastasia/system-templates/search-results/?all={s}\ngpeu\tGreenpeace EU Unit\twww.greenpeace.org/eu-unit/en/System-templates/such-resultate/?all={s}\ngpnz\tGreenpeace New Zealand\twww.greenpeace.org/new-zealand/en/System-templates/Search-results/?all={s}\ngpuk\tGreenpeace UK\twww.greenpeace.org.uk/search/node/{s}\ngrav\tlearn.getgrav.org\tlearn.getgrav.org/search?q={s}\ngrcp\tGRC Port Authority\twww.grc.com/port_{s}.htm\ngrep\tgrep.app\tgrep.app/search?q={s}\ngrok\tGrok\tgrok.com/?q={s}\ngrub\tGrubhub\twww.grubhub.com/search/?cuisine={s}\ngsau\tGoogle Shopping Australia\twww.google.com.au/search?tbm=shop&q={s}\ngsbr\tGoogle Shopping (BR)\twww.google.com.br/search?q={s}&hl=pt-BR&safe=off&prmd=imvns&tbm=shop&tbo=u\ngsit\tGoogle Shopping IT\twww.google.it/search?hl=it&tbm=shop&q={s}\ngsuk\tGoogle Shopping UK\twww.google.co.uk/search?q={s}&tbm=shop\ngsus\tGoogle Shopping US\twww.google.com/search?tbm=shop&q={s}&gws_rd=cr\ngtaf gtafrikaans gt-afrikaans\tGoogle Translate (to Afrikaans)\ttranslate.google.com/#auto/af/{s}\ngtar gtarabic gt-arabic\tGoogle Translate (to Arabic)\ttranslate.google.com/#auto/ar/{s}\ngtau gumau gumtreeau\tGumtree Australia\twww.gumtree.com.au/s-{s}/k0\ngtaz gtazerbaijani gt-azerbaijani\tGoogle Translate (to Azerbaijani)\ttranslate.google.com/#auto/az/{s}\ngtbe gtbelarusian gt-belarusian\tGoogle Translate (to Belarusian)\ttranslate.google.com/#auto/be/{s}\ngtbg gtbulgarian gt-bulgarian\tGoogle Translate (to Bulgarian)\ttranslate.google.com/#auto/bg/{s}\ngtbn gtbengali gt-bengali\tGoogle Translate (to Bengali)\ttranslate.google.com/#auto/bn/{s}\ngtbs gtbosnian gt-bosnian\tGoogle Translate (to Bosnian)\ttranslate.google.com/#auto/bs/{s}\ngtca gtcatalan gt-catalan\tGoogle Translate (to Catalan)\ttranslate.google.com/#auto/ca/{s}\ngtcs gtcz gtczech gt-czech\tGoogle Translate (to Czech)\ttranslate.google.com/#auto/cs/{s}\ngtcy gtwelsh gt-welsh\tGoogle Translate (to Welsh)\ttranslate.google.com/#auto/cy/{s}\ngtda gtdanish gt-danish\tGoogle Translate (to Danish)\ttranslate.google.com/#auto/da/{s}\ngtdb\tGrimtools\twww.grimtools.com/db/search?query={s}\ngtde gtgerman gt-german translatede\tGoogle Translate (to German)\ttranslate.google.com/#auto/de/{s}\ngtel gtgr gtgreek gt-greek\tGoogle Translate (greek)\ttranslate.google.com/#auto/el/{s}\ngteo gtesperanto gt-esperanto\tGoogle Translate (to Esperanto)\ttranslate.google.com/#auto/eo/{s}\ngtes gtspanish gt-spanish\tGoogle Translate (to Spanish)\ttranslate.google.com/#auto/es/{s}\ngtet gtestonian gt-estonian\tGoogle Translate (to Estonian)\ttranslate.google.com/#auto/et/{s}\ngteu gtbasque gt-basque\tGoogle Translate (to Basque)\ttranslate.google.com/#auto/eu/{s}\ngtfa gtpersian gt-persian\tGoogle Translate (to Persian)\ttranslate.google.com/#auto/fa/{s}\ngtfi gtfinnish gt-finnish\tGoogle Translate (to Finnish)\ttranslate.google.com/#auto/fi/{s}\ngtfr gtrad gtfrench gt-french\tGoogle Translate (to French)\ttranslate.google.com/#auto/fr/{s}\ngtga gtirish gt-irish\tGoogle Translate (to Irish)\ttranslate.google.com/#auto/ga/{s}\ngtgl gtgalician gt-galician\tGoogle Translate (to Galician)\ttranslate.google.com/#auto/gl/{s}\ngtgu gtgujarati gt-gujarati\tGoogle Translate (to Gujarati)\ttranslate.google.com/#auto/gu/{s}\ngtha gthausa gt-hausa\tGoogle Translate (to Hausa)\ttranslate.google.com/#auto/ha/{s}\ngthi gthindi gt-hindi\tGoogle Translate (to Hindi)\ttranslate.google.com/#auto/hi/{s}\ngthr gtcroatian gt-croatian\tGoogle Translate (to Croatian)\ttranslate.google.com/#auto/hr/{s}\ngtht gthaitiancreole\tGoogle Translate (to Haitian Creole)\ttranslate.google.com/#auto/ht/{s}\ngthu gthungarian gt-hungarian\tGoogle Translate (to Hungarian)\ttranslate.google.com/#auto/hu/{s}\ngthy gtarmenian gt-armenian\tGoogle Translate (to Armenian)\ttranslate.google.com/#auto/hy/{s}\ngtid gtindonesian gt-indonesian\tGoogle Translate (to Indonesian)\ttranslate.google.com/#auto/id/{s}\ngtig gtigbo gt-igbo\tGoogle Translate (to Igbo)\ttranslate.google.com/#auto/ig/{s}\ngtis gticelandic gt-icelandic\tGoogle Translate (to Icelandic)\ttranslate.google.com/#auto/is/{s}\ngtit gtitalian gt-italian\tGoogle Translate (to Italian)\ttranslate.google.com/#auto/it/{s}\ngtiw gthebrew gt-hebrew\tGoogle Translate (to Hebrew)\ttranslate.google.com/#auto/iw/{s}\ngtja gtjp gtjapanese gt-japanese\tGoogle Translate (to Japanese)\ttranslate.google.com/#auto/ja/{s}\ngtjw gtjavanese gt-javanese\tGoogle Translate (to Javanese)\ttranslate.google.com/#auto/jw/{s}\ngtk4\tGTK 4 Documentation\tdocs.gtk.org/gtk4/index.html?q={s}\ngtka gtgeorgian gt-georgian\tGoogle Translate (to Georgian)\ttranslate.google.com/#auto/ka/{s}\ngtkk gtkazakh gt-kazakh\tGoogle Translate (to Kazakh)\ttranslate.google.com/#auto/kk/{s}\ngtkm gtkhmer gt-khmer\tGoogle Translate (to Khmer)\ttranslate.google.com/#auto/km/{s}\ngtkn gtkannada gt-kannada\tGoogle Translate (to Kannada)\ttranslate.google.com/#auto/kn/{s}\ngtko gtkr gtkorean gt-korean\tGoogle Translate (to Korean)\ttranslate.google.com/#auto/ko/{s}\ngtla gtlatin gt-latin\tGoogle Translate (to Latin)\ttranslate.google.com/#auto/la/{s}\ngtlt gtlithuanian gt-lithuanian\tGoogle Translate (to Lithuanian)\ttranslate.google.com/#auto/lt/{s}\ngtlv gtlatvian gt-latvian\tGoogle Translate (to Latvian)\ttranslate.google.com/#auto/lv/{s}\ngtmg gtmalagasy gt-malagasy\tGoogle Translate (to Malagasy)\ttranslate.google.com/#auto/mg/{s}\ngtmi gtmaori gt-maori\tGoogle Translate (to Maori)\ttranslate.google.com/#auto/mi/{s}\ngtmk gtmacedonian gt-macedonian\tGoogle Translate (to Macedonian)\ttranslate.google.com/#auto/mk/{s}\ngtml gtmalayalam gt-malayalam\tGoogle Translate (to Malayalam)\ttranslate.google.com/#auto/ml/{s}\ngtmn gtmongolian gt-mongolian\tGoogle Translate (to Mongolian)\ttranslate.google.com/#auto/mn/{s}\ngtmr gtmarathi gt-marathi\tGoogle Translate (to Marathi)\ttranslate.google.com/#auto/mr/{s}\ngtms gtmalay gt-malay\tGoogle Translate (to Malay)\ttranslate.google.com/#auto/ms/{s}\ngtmt gtmaltese gt-maltese\tGoogle Translate (to Maltese)\ttranslate.google.com/#auto/mt/{s}\ngtmy gtmyanmar gt-myanmar\tGoogle Translate (to Myanmar (Burmese))\ttranslate.google.com/#auto/my/{s}\ngtmz\tGeekTimes\tgeektimes.ru/search/?q={s}\ngtne gtnepali gt-nepali\tGoogle Translate (to Nepali)\ttranslate.google.com/#auto/ne/{s}\ngtnl trnl gtdutch transnl gt-dutch translatenl\tGoogle Translate (to Dutch)\ttranslate.google.com/#auto/nl/{s}\ngtno gtnorwegian gt-norwegian\tGoogle Translate (to Norwegian)\ttranslate.google.com/#auto/no/{s}\ngtny gtchichewa gt-chichewa\tGoogle Translate (to Chichewa)\ttranslate.google.com/#auto/ny/{s}\ngtpa gtpunjabi gt-punjabi\tGoogle Translate (to Punjabi)\ttranslate.google.com/#auto/pa/{s}\ngtpl gtpolish gt-polish\tGoogle Translate (to Polish)\ttranslate.google.com/#auto/pl/{s}\ngtpt gtportuguese gt-portuguese\tGoogle Translate (to Portuguese)\ttranslate.google.com/#auto/pt/{s}\ngtro gtromanian gt-romanian\tGoogle Translate (to Romanian)\ttranslate.google.com/#auto/ro/{s}\ngtru gtrussian gt-russian\tGoogle Translate (to Russian)\ttranslate.google.com/#auto/ru/{s}\ngtsi gtsinhala gt-sinhala\tGoogle Translate (to Sinhala)\ttranslate.google.com/#auto/si/{s}\ngtsk gtslovak gt-slovak\tGoogle Translate (to Slovak)\ttranslate.google.com/#auto/sk/{s}\ngtsl gtslovenian gt-slovenian\tGoogle Translate (to Slovenian)\ttranslate.google.com/#auto/sl/{s}\ngtso gtsomali gt-somali\tGoogle Translate (to Somali)\ttranslate.google.com/#auto/so/{s}\ngtsq gtalbanian gt-albanian\tGoogle Translate (to Albanian)\ttranslate.google.com/#auto/sq/{s}\ngtsr gtserbian gt-serbian\tGoogle Translate (to Serbian)\ttranslate.google.com/#auto/sr/{s}\ngtst gtsesotho gt-sesotho\tGoogle Translate (to Sesotho)\ttranslate.google.com/#auto/st/{s}\ngtsu gtsundanese gt-sundanese\tGoogle Translate (to Sundanese)\ttranslate.google.com/#auto/su/{s}\ngtsv gtswedish gt-swedish\tGoogle Translate (to Swedish)\ttranslate.google.com/#auto/sv/{s}\ngtsw gtswahili gt-swahili\tGoogle Translate (to Swahili)\ttranslate.google.com/#auto/sw/{s}\ngtta gttamil gt-tamil\tGoogle Translate (to Tamil)\ttranslate.google.com/#auto/ta/{s}\ngtte gttelugu gt-telugu\tGoogle Translate (to Telugu)\ttranslate.google.com/#auto/te/{s}\ngttg gttajik gt-tajik\tGoogle Translate (to Tajik)\ttranslate.google.com/#auto/tg/{s}\ngtth gtthai gt-thai\tGoogle Translate (to Thai)\ttranslate.google.com/#auto/th/{s}\ngttl gtfilipino gt-filipino\tGoogle Translate (to Filipino)\ttranslate.google.com/#auto/tl/{s}\ngttr gtturkish gt-turkish\tGoogle Translate (to Turkish)\ttranslate.google.com/#auto/tr/{s}\ngttw\tGoogle translate (Taiwan)\ttranslate.google.com.tw/#auto/zh-TW/{s}\ngtuk gtukrainian gt-ukrainian\tGoogle Translate (to Ukrainian)\ttranslate.google.com/#auto/uk/{s}\ngtur gturdu gt-urdu\tGoogle Translate (to Urdu)\ttranslate.google.com/#auto/ur/{s}\ngtuz gtuzbek gt-uzbek\tGoogle Translate (to Uzbek)\ttranslate.google.com/#auto/uz/{s}\ngtvi gtvietnamese gt-vietnamese\tGoogle Translate (to Vietnamese)\ttranslate.google.com/#auto/vi/{s}\ngtyi gtyiddish gt-yiddish\tGoogle Translate (to Yiddish)\ttranslate.google.com/#auto/yi/{s}\ngtyo gtyoruba gt-yoruba\tGoogle Translate (to Yoruba)\ttranslate.google.com/#auto/yo/{s}\ngtzu gtzulu gt-zulu\tGoogle Translate (to Zulu)\ttranslate.google.com/#auto/zu/{s}\ngubf\tGoethe Uni Bib FRA\thds.hebis.de/ubffm/Search/Results?lookfor={s}&type=allfields&submit=Suchen\ngvau\tGoogle Videos Australia\twww.google.com.au/search?tbm=vid&q={s}\ngvrl\tGale Virtual Reference Library\tgo.galegroup.com/ps/headerQuickSearch.do?quickSearchTerm={s}&inputFieldNames[0]=OQE&searchType=BasicSearchForm&userGroupName=mlin_m_newtnsh&nwf=y&prodId=GVRL&stw.option=&ebook=&quicksearchIndex=OQE&spellCheck=true&hasCoProduct=false\ngw2e\tGw2 Efficiency\tgw2efficiency.com/account/overview?filter.name={s}\ngwct\tGame & Wildlife Conservation Trust\twww.gwct.org.uk/search?keywords={s}\ngwen\tGlyphWiki English\ten.glyphwiki.org/wiki/Special:Search?search={s}\nh2g2\th2g2\twww.h2g2.com/search?search_type=article_quick_search&searchstring={s}&approved_entries_only_chk=1\nhack\tROMhacking\twww.romhacking.net/?page=hacks&genre=&platform=&game=&category=&perpage=30&order=Date&dir=1&title={s}&author=&hacksearch=Go\nhadd handmadeadd\tHandmade Add\thandmade-add.com/index.php?route=product/search&search={s}\nhak5\tHak5\thak5.org/?s={s}\nhaze\tHaze Guitars\thazeguitars.com/search?q={s}\nhbat\tHornbach.at\twww.hornbach.at/shop/suche/sortiment/{s}\nhblb hubermanlab\tHuberman Lab\twww.hubermanlab.com/search-results?q={s}\nhcrl heliumlinux\tHelium Linux Code\tgithub.com/search?type=code&q=repo:imputnet/helium-linux+{s}\nhcrm heliummac\tHelium macOS Code\tgithub.com/search?type=code&q=repo:imputnet/helium-macos+{s}\nhcrw heliumwindows\tHelium Windows Code\tgithub.com/search?type=code&q=repo:imputnet/helium-windows+{s}\nhcum historicum\thistoricum\thistoricum.net/historicumsearch/Blender/Results?lookfor={s}\nhdyc\tHow did you contribute to OpenStreetMap?\thdyc.neis-one.org/?{s}\nhelm\tHelm\twww.helm.nu/Pages/Search.aspx?search={s}\nhema\tHEMA\twww.hema.nl/search?q={s}&lang=nl_NL\nhere\tHere WeGo\twego.here.com/search/{s}\nhgnc\tHUGO Gene Nomenclature Committee (HGNC)\twww.genenames.org/cgi-bin/quick_search.pl?submit=Submit&search={s}\nhgpu\thgpu.org\thgpu.org/?s={s}\nhibp pwned amipwned\tHave I Been Pwned?\thaveibeenpwned.com/account/{s}\nhikr\tHikr.org\twww.hikr.org/cse.php?q={s}\nhive\tHive\twww.hive.co.uk/Search/Keyword?keyword={s}\nhkfp\tHong Kong Free Press\twww.hongkongfp.com/?s={s}\nhltv\tHLTV.org\twww.hltv.org/search?query={s}\nhndk\tHarald Nyborg (Denmark/Danmark)\twww.harald-nyborg.dk/search?q={s}\nhnse\tHarald Nyborg (Sweden/Sverige)\twww.harald-nyborg.se/search?q={s}\nhoi3\tHearts of Iron 3 Wiki\twww.hoi3wiki.com/index.php?search={s}\nhoi4\tHearts of Iron IV wiki\thoi4.paradoxwikis.com/index.php?search={s}\nhome\tHome Advisor\twww.homeadvisor.com/sitesearch/searchQuery?action=SEARCH&searchType=SiteTaskSearch&useExtSearch=false&initialSearch=true&query={s}\nhood\tHood.de - Auktionen und Online Shopping\twww.hood.de/suchergebnisse.htm?q={s}\nhort\tHortipedia\ten.hortipedia.com/index.php?search={s}&title=Special:Search&go=Go\nhosm\tOpenStreetMap Help\thelp.openstreetmap.org/search/?q={s}\nhotn\tHotnews.ro\twww.hotnews.ro/cauta/{s}/1\nhott\tHomotopy Type Theory\thomotopytypetheory.org/?s={s}\nhrde\tHessischer Rundfunk\twww.hr.de/suche/index.nc.html?query={s}\nhsdb\tADL Hate Symbols Database\twww.adl.org/education-and-resources/resource-knowledge-base/hate-symbols?keys={s}\nhsts\tHSTS preload list\thstspreload.org/?domain={s}\nhsun heraldsun\tHerald Sun\twww.heraldsun.com.au/?s={s}\nhtel\tHerold - Telefon\twww.herold.at/telefonbuch/telefon_{s}/\nhttp\tHTTP Status Codes\thttpstatuses.com/{s}\nhtwb\tHTW Berlin\twww.htw-berlin.de/suche/?domain=www.htw-berlin.de&query={s}\nhuco\tEuropean Court of human right\thudoc.echr.coe.int/sites/eng/Pages/search.aspx#{\"fulltext\":[\"{s}\"],\"documentcollectionid2\":[\"GRANDCHAMBER\",\"CHAMBER\"]}\nhude\tGoogle Translate hu-de\ttranslate.google.com/#hu/de/{s}\nhuen\tGoogle Translate hu-en\ttranslate.google.com/#hu/en/{s}\nhues\tGoogle Translate hu-es\ttranslate.google.hu/#hu/es/{s}\nhuge\tHuge Thinking\thugethinking.com/?s={s}\nhugo\tCode with Hugo\tcodewithhugo.com/search/?q={s}\nhuit\tGoogle Translate hu-it\ttranslate.google.com/#hu/it/{s}\nhukd hotukdeals\tHotukdeals\twww.hotukdeals.com/search?action=search&keywords={s}\nhulu\tHulu\twww.hulu.com/search?query={s}\nhusr\tGoogle Translate: Hungarian to Serbian\ttranslate.google.com/#hu/sr/{s}\nhymn hymnse\tHYMN\thymn.se/?s={s}\nhysb\tHypixel Skyblock Wiki\thypixelskyblock.minecraft.wiki/?search={s}&title=Special:Search\nhyts\tHytive : Strains\twww.hytiva.com/strains?searchString={s}\niacr\tIACR\twww.iacr.org/search/?q={s}\niata\tIATA Airport Code\tairportcodes.aero/{s}\nibdb\tInternet Broadway Database\twww.ibdb.com/search.asp?SearchFor={s}&SearchBy=All\nibge\tIBGE\twww.ibge.gov.br/busca.html?searchword={s}&searchphrase=all\nicd9\tICD9Data.com\twww.icd9data.com/Search/?q={s}\nices\tInternational Council for the Exploration of the Sea\twww.ices.dk/Searchcenter/Pages/default.aspx?k={s}\nicon icons iconfinder\tIconFinder\twww.iconfinder.com/search/?q={s}\nicpl\tIowa City Public Library\tsearch.icpl.org/Search/Results?lookfor={s}\nidee\tIdee Shop\twww.idee-shop.com/search?sSearch={s}\nides idealoes\tIdealo.es\twww.idealo.es/resultados.html?q={s}\nidfr\tIdealo France\twww.idealo.fr/prechcat.html?q={s}\nidos\tIdos\tjizdnirady.idnes.cz/vlakyautobusymhdvse/spojeni/?f={s}\nieee\tIEEE Xplore\tieeexplore.ieee.org/search/searchresult.jsp?newsearch=true&queryText={s}\nielw\tIndustriaEnLaWeb\tindustriaenlaweb.com.ar/buscador?name={s}\niens\tIENS\twww.iens.nl/restaurant?q={s}\nietf\tThe IETF\tdatatracker.ietf.org/doc/search/?name={s}&activeDrafts=on&rfcs=on\nifab\tThe IFAB\ttheifab.com/search/{s}\nifdb\tInteractive Fiction Database\tifdb.tads.org/search?searchbar={s}\nifht\tInstitue For High-Voltage Technology\twww.ifht.rwth-aachen.de/ca/be/ovbs/?lidx=&search={s}\nifun\tifun\twww.ifun.de/suche/{s}\nigdb\tIGDB - Internet Game Database\twww.igdb.com/search?q={s}\nigem\tparts.igem.org\tparts.igem.org/Special:Search?search={s}\nigra\tigra-apple\tigra-apple.ru/?s={s}\nihep inspire\tInspireHEP\tinspirehep.net/search?p={s}\niiba\tIIBA\twww.iiba.org/search/?q={s}\nikea\tIkea\twww.ikea.com/us/en/search/?query={s}\nimag\tIndieMag\twww.indiemag.fr/search/node/{s}\nimas imaswiki idolmawiki\tProject iM@S Wiki\tproject-imas.wiki/index.php?search={s}&title=Special%3ASearch\nimdb\tIMDB\twww.imdb.com/find?s=all&q={s}\ninab\tINeedaBargain.com\twww.ineedabargain.com/deals/search?q={s}\ninat\tiNaturalist\twww.inaturalist.org/search?q={s}\ninci\tincisozluk\tinci.sozlukspot.com/w/{s}\ninet\tInet\twww.inet.se/hitta?q={s}\ninha\tINHA\tinha-fr.primo.exlibrisgroup.com/discovery/search?query=any,contains,{s}&tab=Livres_et_revues&search_scope=Livres_et_revues&vid=33INHA_INST:33INHA_INST&offset=0\ninkb\tInkBunny\tinkbunny.net/submissionsviewall.php?rid=&mode=search&page=1&orderby=create_datetime&text={s}&stringtype=and&keywords=yes&title=yes&description=no&artist=&favsby=&type=&sale=&days=&keyword_id=&user_id=&random=&md5=\ninrs\tINRS\twww.inrs.fr/header/recherche.html?queryStr={s}\nintl internazionale\tInternazionale\twww.internazionale.it/search/?q={s}\ninwx\tInterNetworX\twww.inwx.com/en/domain/check#search={s}#region=DEFAULT\niops imgops\tImgOps\timgops.com/{s}\nipdb\tInternet Pinball Database\twww.ipdb.org/search.pl?any={s}&sortby=name&search=Search+Database&searchtype=quick\nipfs\tInterPlanetary File System\tipfs.io/ipfs/{s}\nipns\tInterPlanetary Naming System\tipfs.io/ipns/{s}\nipro\tiProfesional.com\twww.iprofesional.com/index.php?p=buscadorProfesional&texto={s}\nipv6\tchair6.net\tready.chair6.net/?url={s}\niqdb\tiqdb\tiqdb.org/?url={s}\nires\timaging-resource.com\twww.imaging-resource.com/search.html?q={s}\niris\tIris Documentation\tscitools-iris.readthedocs.io/en/latest/search.html?q={s}\nisbn\tISBNdb\tisbndb.com/search/books/{s}\nisgd\tis.gd\tis.gd/create.php?url={s}\nishr\tishr.ch\twww.ishr.ch/advanced-search?term={s}\nismu\tInformation system of Masaryk University\tis.muni.cz/auth/vyhledavani/?search={s}\nisni\tInternational Standard Name Identifier\tisni.oclc.org/xslt/CMD?ACT=SRCH&IKT=8006&TRM={s}\nitad isthereanydeal\tIsThereAnyDeal\tisthereanydeal.com/search/?q={s}\nitch\titch.io\titch.io/search?q={s}\niten gtiten\tGoogle Translate it->en\ttranslate.google.com/#it/en/{s}\nites\tGoogle translate it-es\ttranslate.google.com/#it/es/{s}\nitfr\tReverso it-fr\tcontext.reverso.net/traduction/italien-francais/{s}\nithu\tGoogle Translate it-hu\ttranslate.google.com/#it/hu/{s}\nithy\tIthy\tithy.com/?query={s}\niukb\tIndiana University Knowledge Base\tkb.iu.edu/search?q={s}\nivst invest investopedia\tInvestopedia\twww.investopedia.com/search?q={s}\niwmn iwantmyname\tiwantmyname\tiwantmyname.com/?domain={s}\njade\tBarNet Jade\tjade.io/search/{s}\njadi\tjadi.net\tjadi.net/?s={s}\njamf\tJamf Nation\twww.jamf.com/jamf-nation/search?query={s}\njava\tOracle Java Docs\tdocs.oracle.com/apps/search/search.jsp?q={s}&category=java\njawb\tJapanese Wikibooks\tja.wikibooks.org/w/index.php?search={s}\njawq\tJapanese Wikiquote\tja.wikiquote.org/w/index.php?search={s}\njaws\tJapanese Wikisource\tja.wikisource.org/w/index.php?search={s}\njawt\tJapanese Wiktionary\tja.wiktionary.org/w/index.php?search={s}\njawv\tJapanese Wikiversity\tja.wikiversity.org/w/index.php?search={s}\njdca\tJustDial Canada\tca.justdial.com/allus/{s}\njdin\tJustDial India\twww.justdial.com/National-Search/{s}\njedi\tJedipedia.net\twww.jedipedia.net/w/index.php?search={s}\njegs\tJegs\twww.jegs.com/webapp/wcs/stores/servlet/SearchResultsPageCmd?Ntt={s}\njion\tJioNews\tjionews.com/search?query={s}\njlse\tJapanese Language Stack Exchange\tjapanese.stackexchange.com/search?q={s}\njobs indeed\tIndeed\twww.indeed.com/jobs?q={s}\njocb\tJust One Cookbook\twww.justonecookbook.com/?s={s}\njoco\tJoCopedia\twww.jonathancoulton.com/mediawiki/index.php?search={s}\njojo\tJoJo's Bizarre Encyclopedia\tjojowiki.com/index.php?search={s}\njoom\tJoom\twww.joom.com/en/search/q.{s}\njove\tJove\twww.jove.com/search?q={s}\njpdb\tjpdb japanese dictionary\tjpdb.io/search?q={s}\njqui\tJQuery UI\tapi.jqueryui.com/?s={s}\njsbf bundle bundlephobia\tBundlePhobia\tbundlephobia.com/result?p={s}\njtut\tJava Tutorial (Oracle)\tsearch.oracle.com/search/search?search_p_main_operator=all&group=Documentation&q={s}+url:/javase/tutorial\njuju\tJuju Charm Store\tjujucharms.com/q/{s}\njula\tJula\twww.jula.se/search/?query={s}\njuno\tjuno.co.uk\twww.juno.co.uk/search/?q[all][]={s}\njwit\tJustWatch Italy\twww.justwatch.com/it/cerca?q={s}\njwse\tJustWatch Sweden\twww.justwatch.com/se/search?q={s}\nk-on\tK-ON! Wiki\tk-on.wikia.com/wiki/Special:Search?query={s}\nkali\tkali linux\twww.kali.org/?s={s}\nkaos\tKaOS website search\tforum.kaosx.us/?q={s}\nkapi\tKDE API Reference\tapi.kde.org/mapsearcher.php?class={s}&module=ALL&version=ALL&go=Go\nkart\tFINN kart\tkart.finn.no/?q={s}\nkbbi\tKamus Besar Bahasa Indonesia\tkbbi.kemendikdasmen.go.id/entri/{s}\nkcls\tKing County Library System\tkcls.bibliocommons.com/search?t=smart&search_category=keyword&q={s}&commit=Search\nkcmm\tKittyCorp: MeowMix\tkc-mm.com/?s={s}\nkcpl\tKenton County Public Library\tcatalog.kentonlibrary.org/eg/opac/results?query={s}\nkika\tKiKa von ARD und ZDF\twww.kika.de/suche/suche104.html?q={s}\nkivy kivyapi\tKivy API docs\tkivy.org/docs/search.html?check_keywords=yes&area=default&q={s}\nkkbb kissbb\tKissKissBankBank\twww.kisskissbankbank.com/search?q={s}\nkmjy\tKaomojiya\tkaomojiya.jp/keyword/{s}/?search_flg=1\nknmi\tKoninklijk Nederlands Meterologisch Instituut\tknmi.nl/zoeken?q={s}\nkobo\tKobo\twww.kobo.com/us/en/search?Query={s}\nkobv\tKOBV.de\tportal.kobv.de/simpleSearch.do?query={s}\nkodi\tKodi Wiki\tkodi.wiki/index.php?search={s}&title=Special:Search\nkoei\tKoei Tecmo Wiki\tkoeitecmo.wiki/w/index.php?search={s}\nkoha\tKoha Bugzilla\tbugs.koha-community.org/bugzilla3/buglist.cgi?quicksearch={s}\nkong kongregate\tKongregate\twww.kongregate.com/search?q={s}\nkonj\tReverso Konjugator\tde.bab.la/konjugieren/deutsch/{s}\nkped\tKpedia\twww.kpedia.jp/w/{s}\nkpop\tallkpop\twww.allkpop.com/search/articles/{s}\nkrak\tKrak\twww.krak.dk/search?searchQuery={s}\nkslc\tksl.com Classifieds\twww.ksl.com/classifieds/search/?keyword={s}\nkspf\tKsp forums\tforum.kerbalspaceprogram.com/search.php?s={s}\nktcz\tKaraokeTexty.cz\twww.karaoketexty.cz/search?q={s}\nkthb\tKTH Library\tkth-primo.hosted.exlibrisgroup.com/primo-explore/search?query=any,contains,{s}&vid=46KTH_VU1_L&search_scope=default_scope&sortby=rank&tab=default_tab&lang=en_US&mode=simple&fromRedirectFilter=true\nkunu kununu\tkununu.com\twww.kununu.com/de/search#/?q={s}&country=COUNTRY_DE\nl1sp\tLisp Docs\tl1sp.org/search?q={s}\nl365\tLive365\twww.live365.com/cgi-bin/directory.cgi?searchdesc={s}\nlaby\tLaby\tlaby.net/@{s}\nlang\tLanguageTool\tLanguageTool.org/?text={s}\nlapa\tlapatilla\tlapatilla.com/?s={s}\nlapl\tLos Angeles Public Library\tls2pac.lapl.org/?section=search&term={s}\nlaut\tlaut.de\twww.laut.de/Suche?q={s}\nlaws\tGlobal-Regulation.com\twww.global-regulation.com/search.php?year&country&province&d=1&start&q={s}&advanced=false\nlc++ lcpp\tlegacy cplusplus.com\tlegacy.cplusplus.com/search.do?q={s}\nlcbs\tLuftfahrt Club Braunschweig\twww.luftfahrtclubbraunschweig.de/suchen.php?such={s}\nlccn\tLibrary of Congress LCCN search\tlccn.loc.gov/{s}\nlcid\tLibrary of Congress Linked Data\tid.loc.gov/search/?q={s}&q=\nlcsc\tLCSC\tlcsc.com/search?q={s}\nlddb\tLaserDisc Database\twww.lddb.com/search.php?search={s}\nldlc\tLDLC\twww.ldlc.com/navigation/{s}/\nldss\tLDS Scriptures\twww.lds.org/scriptures/search?lang=eng&query={s}\nleel\tclsfyd - The Free Classifieds\twww.clsfyd.com/search-results/?ad_title={s}\nlego\tLEGO.com\twww.lego.com/en-us/search?q={s}\nleka\tVarusteleka\twww.varusteleka.com/fi/search?q={s}\nlemo\tLebendiges Museum Online\tdhm.de/lemo/search?q={s}\nleoc\tLEO Dictionary Chinese\tdict.leo.org/chde?lp=chde&search={s}\nleoe\tLEO Dictionary English\tdict.leo.org/ende?lp=ende&search={s}\nleoi\tLEO Dictionary Italian\tdict.leo.org/itde?lp=itde&search={s}\nleop\tLeo\tdict.leo.org/ptde/?lp=ende&lang=de&searchLoc=0&cmpType=relaxed&sectHdr=on&spellToler=&search={s}\nleos\tLEO Dictionary Spanish\tdict.leo.org/esde?lp=esde&search={s}\nleto\tLetonika.lv\tletonika.lv/default.aspx?q={s}\nlevi\tLevi D. Smith Games\tlevidsmith.com/?s={s}\nlexp\tlexparency.org\tlexparency.org/eu/EN/search?deep=True&search_words={s}\nlext dictgr eldict\tPortal for The Greek Language\twww.greek-language.gr/greekLang/modern_greek/tools/lexica/triantafyllides/search.html?lq={s}\nlfpl\tLouisville Free Public Library\tpac.lfpl.org/polaris/search/searchresults.aspx?&type=Default&by=KW&sort=RELEVANCE&term={s}\nlhvl\tLe Hollandais Volant : au fil du web\tlehollandaisvolant.net/?mode=links&q={s}\nlibg genesis\tLibrary Genesis (Non-Fiction)\tlibgen.is/search.php?req={s}\nlide linguee\tLinguee (Deutsch/Englisch)\twww.linguee.de/deutsch-englisch/search?source=auto&query={s}\nlidi\tLinguee De-Ita\twww.linguee.de/deutsch-italienisch/search?query={s}\nlied\tlinguee.com German - English\twww.linguee.de/deutsch-englisch/search?source=englisch&query={s}\nlife\tLifeSite\twww.lifesitenews.com/archives/search/?q={s}\nlifo\tLifo\twww.lifo.gr/search?q={s}\nlihu\tLinguee (Hungarian - English)\twww.linguee.com/english-hungarian/search?source=auto&query={s}\nlilo\tLilo\tsearch.lilo.org/searchweb.php?q={s}\nling\tLing.pl Angielsko-Polski\tling.pl/slownik/angielsko-polski/{s}\nlite\tDuckDuckGo Lite\tduckduckgo.com/lite?q={s}\nlluk\tLiverpool Libraries catalogue\tcapitadiscovery.co.uk/liverpool/items?query={s}\nlmec\tLeventhal Map & Education Center Digital Collections\tcollections.leventhalmap.org/search?&q={s}\nlmms\tlmms wiki\tlmms.io/wiki/index.php?title=Special:Search&profile=default&search={s}&fulltext=Search\nlndb\tThe Light Novel Database\tlndb.info/search?text={s}\nlogh\tGineipaedia\tgineipaedia.com/w/index.php?title=Special:Search&search={s}&go=Go\nlogo\tlogopond\tlogopond.com/search/?search={s}\nlolw\tLeague of Legends Wiki\twiki.leagueoflegends.com/en-us/?search={s}\nloop frontiers\tFrontiers\twww.frontiersin.org/SearchData.aspx?sq={s}\nloot\tLoot.co.za\twww.loot.co.za/search?cat=b&terms={s}\nlost\tLostpedia\tlostpedia.wikia.com/wiki/Special:Search?search={s}\nlotr tgate tolkien tolkiengateway\tTolkien Gateway\ttolkiengateway.net/wiki/Special:Search?search={s}&go=Go\nlqdn\tLa Quadrature du Net\twww.laquadrature.net/fr/search/apachesolr_search/{s}\nltfr\tLarousse\twww.larousse.fr/dictionnaires/italien-francais/{s}\nluch\tLush\tde.lush.com/search/site/{s}\nludo ludopedia\tLudopedia\tludopedia.com.br/search?search={s}\nlulu\tLulu\twww.lulu.com/shop/search.ep?keyWords={s}\nlumo protonlumo\tLumo\tlumo.proton.me/?q={s}\nlvdl\tlavocedellelotte.it\twww.lavocedellelotte.it/it/?s={s}\nlxle\tLXLE Linux\tlxle.net/forum/#/search?Search={s}\nlxml\tMARC Linux Kernel\tmarc.info/?l=linux-kernel&w=2&r=1&s={s}&q=b\nmacg\tMacGeneration\twww.macg.co/search/site/{s}\nmacq\tMacquarie Dictionary\twww.macquariedictionary.com.au/features/word/search/?word={s}&search_word_type=Dictionary\nmade\tMade.com\twww.made.com/catalogsearch/result/?q={s}\nmail\tGoogle Mail\tmail.google.com/mail/u/0/#inbox{s}:\nmake makezine\tMake\tmakezine.com/?s={s}\nmaku\tMaku.fi\twww.maku.fi/haku/recipe?q={s}\nmall\tMall.cz\twww.mall.cz/hledej?s={s}\nman1\tLinux Die.net Manual Page 1\tlinux.die.net/man/1/{s}\nmapp\tACME Mapper 2.0\tmapper.acme.com/?q={s}\nmari\tSupreme Court of Indonesia\tputusan3.mahkamahagung.go.id/search.html?q={s}\nmash\tmashable\tmashable.com/follow/search/?q={s}\nmath mathworld\tWolfram MathWorld\tmathworld.wolfram.com/search/?query={s}&x=0&y=0\nmatl matw matweb\tMatWeb\twww.matweb.com/search/QuickText.aspx?SearchText={s}\nmayo\tMayo Clinic\twww.mayoclinic.org/search/search-results?q={s}\nmbfc mediabias\tMedia Bias/Fact Check\tmediabiasfactcheck.com/?s={s}\nmbph\tManila Bulletin\tmb.com.ph/?s={s}\nmbrc mbrecording\tMusicBrainz Recordings\tmusicbrainz.org/search?query={s}&type=recording\nmbrg\tMusicBrainz Release Group\tmusicbrainz.org/search?query={s}&type=release_group&method=indexed\nmcat monstercat\tMonstercat\twww.monstercat.com/search?term={s}\nmcde\tMinecraft Wiki (deutsch)\tde.minecraft.wiki/?search={s}\nmcfr\tMinecraft.fr\tminecraft.fr/?s={s}\nmcpc\tMinecraft PC Wiki\tminecraft-computer.wikia.com/wiki/Special:Search?search={s}\nmcpl\tMiddle Country Public Library\tmcpac.mcpl.lib.ny.us/search/t?{s}\nmcwm\tMinecraft World Map\twww.minecraftworldmap.com/search?ss={s}\nmdbg\tMDBG Dictionary\twww.mdbg.net/chinese/dictionary?page=worddict&wdrst=0&wdqb={s}\nmdcc\tDict.cc\tm.dict.cc/?s={s}\nmdmz\tMadmoizelle\twww.madmoizelle.com/?s={s}\nmdtz\tMediatize\twww.mediatize.info/search?q={s}\nmeco\tMetaloChimice Online\twww.metalochimice.ro/?s={s}&post_type=product\nmedb\tMedbullets\twww.medbullets.com/search?q={s}\nmefi metafilter\tMetaFilter\twww.metafilter.com/contribute/search.mefi?site=mefi&q={s}\nmemx memoryexpress\tMemory Express\twww.memoryexpress.com/Search/Products?Search={s}\nmeny\tMeny\tmeny.no/sok/?query={s}\nmesh\tMedical Subject Headings\twww.ncbi.nlm.nih.gov/mesh/?term={s}\nmewe\tMewe\tmewe.com/profile/{s}\nmfac mfde mindf mindfactory\tMindfactory\twww.mindfactory.de/search_result.php?select_search=0&search_query={s}\nmgdb macgaming macgamingdb\tMacGamingDB\tmacgamingdb.app/?q={s}\nmhlo\tMental Health Law Online\twww.mentalhealthlaw.co.uk/index.php?search={s}\nmidi\tfreemidi.org\tfreemidi.org/search?q={s}\nmill\tMillion Short\tmillionshort.com/search?keywords={s}&remove=1000000\nmime\tMime Types Database\tmimeapplication.net/search?q={s}\nmint\tLinuxMint\tlinuxmint.com/search.php?query={s}&search=1\nmkrw\tMario Kart Racing Wiki\tmariokart.wikia.com/wiki/Special:Search?search={s}\nmktw wsjmw\tMarketWatch\twww.marketwatch.com/search?q={s}\nmlar mercadolibre mercadolibrear\tMercadoLibre\tmercadolibre.com/?q={s}\nmlat\tCorpus Corporum: repositorium operum latinorum apud universitatem Turicensem\twww.mlat.uzh.ch/MLS/advsuchergebnis.php?suchbegriff={s}&mode=SPH_MATCH_EXTENDED2&corpus=all\nmlbp\tMLB Player Search\tespn.go.com/mlb/players?=1&search={s}\nmlbr mlivre mercadolivre\tMercado Livre\tlista.mercadolivre.com.br/{s}\nmlcl mercadolibrecl\tMercadolibre.cl\tlistado.mercadolibre.cl/{s}\nmlco mlibreco\tMercado Libre Colombia\tlistado.mercadolibre.com.co/{s}\nmlcr\tMercado Libre Costa Rica\tlistado.mercadolibre.co.cr/{s}\nmldb\tThe Music Lyrics Database\twww.mldb.org/search?mq={s}\nmldo\tMercado Libre Dominicana\tlistado.mercadolibre.com.do/{s}\nmlec\tMercado Libre Ecuador\tlistado.mercadolibre.com.ec/{s}\nmlgb\tMedieval Libraries of Great Britain\tmlgb3.bodleian.ox.ac.uk/mlgb/?search_term={s}\nmlpa\tMercado Libre Panama\tlistado.mercadolibre.com.pa/{s}\nmlpe\tMercado Libre Peru\tlistado.mercadolibre.com.pe/{s}\nmlpf\tMy Little Pony Forums\tmlpforums.com/search/?q={s}\nmluy\tMercado Libre\tlistado.mercadolibre.com.uy/{s}\nmlve\tMercado Libre Venezuela\tlistado.mercadolibre.com.ve/{s}\nmmnl moviemeter\tMovieMeter\twww.moviemeter.nl/site/search?q={s}\nmmol\tMedieval Manuscripts in Oxford Libraries\tmedieval.bodleian.ox.ac.uk/?q={s}\nmmoz musicmoz\tMusicMoz\tmusicmoz.org/search/search.cgi?search={s}\nmoby\tMobyGames\twww.mobygames.com/search/quick?q={s}\nmodx\tMODX\tdocs.modx.org/current/en/search?q={s}\nmoex\tMoscow Exchange\twww.moex.com/en/issue.aspx?code={s}\nmolw\tWebQC.org\twww.webqc.org/mmcalc.php?compound={s}\nmoly\tMoly.hu\tmoly.hu/kereses?q={s}\nmooc cctrl moocs\tClass Central\twww.class-central.com/search?q={s}\nmopi moviepilot\tmoviepilot\twww.moviepilot.de/suche?utf8=%E2%9C%93&q={s}\nmovl\tMovieLens\tmovielens.org/explore?q={s}\nmpbo\tMenuPages (Boston)\tboston.menupages.com/restaurants/text/{s}/all-areas/all-neighborhoods/all-cuisines/\nmpch\tMenuPages (Chicago)\tchicago.menupages.com/restaurants/text/{s}/all-areas/all-neighborhoods/all-cuisines/\nmpdc\tMenuPages (Washington DC)\twashingtondc.menupages.com/restaurants/text/{s}/all-areas/all-neighborhoods/all-cuisines/\nmpfl\tMenuPages (South Florida)\tsouthflorida.menupages.com/restaurants/text/{s}/all-areas/all-neighborhoods/all-cuisines/\nmpla\tMenuPages (Los Angeles)\tlosangeles.menupages.com/restaurants/text/{s}/all-areas/all-neighborhoods/all-cuisines/\nmpph\tMenuPages (Philadelphia)\tphiladelphia.menupages.com/restaurants/text/{s}/all-areas/all-neighborhoods/all-cuisines/\nmpsf\tMenuPages (San Francisco)\tsanfrancisco.menupages.com/restaurants/text/{s}/all-areas/all-neighborhoods/all-cuisines/\nmref\tams mathscinet mref\tmathscinet.ams.org/mathscinet-mref?ref={s}\nmrqe\tthe Movie Review Query Engine\twww.mrqe.com/search?utf8=%E2%9C%93&q={s}\nmsac msacademic\tMicrosoft Research Search\twww.microsoft.com/en-us/research/search/?q={s}\nmsdn\tMSDN\tlearn.microsoft.com/en-us/search?terms={s}\nmsds\tScienceLab MSDS Database\twww.sciencelab.com/search.php?q={s}\nmskb\tMicrosoft Knowledge Base\tsupport.microsoft.com/en-us/search?query={s}\nmspa mspawiki\tMS Paint Adventures Wiki\tmspaintadventures.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nmspu\tMS Power User\tmspoweruser.com/?s={s}\nmsrd\tMusicRadar\twww.musicradar.com/search?searchTerm={s}:\nmsui\tMeteo Suisse / Schweiz\twww.meteoswiss.admin.ch/search.html#query={s}\nmtcn\tMandarin Tools Chinese-English Dictionary (Chinese/Pinyin)\twww.mandarintools.com/cgi-bin/wordlook.pl?word={s}&where=whole\nmten\tMandarin Tools Chinese-English Dictionary (English)\twww.mandarintools.com/cgi-bin/wordlook.pl?word={s}&searchtype=english&where=whole\nmtgg magic gatherer\tGatherer\tgatherer.wizards.com/Pages/Search/Default.aspx?name=+[{s}]\nmtgh\tMTG-Hunter\tmtg-hunter.com/?q={s}\nmtgs\tMTG Salvation Wiki\tmtgsalvation.gamepedia.com/?search={s}\nmtgw mtgwtf\tMTG WTF\tmtg.wtf/card?q={s}\nmtrl\tMaterial.io\tmaterial.io/search.html?q={s}\nmubi\tMubi\tmubi.com/search/results?q={s}\nmuff\tMuff Wiggler Forum\twww.muffwiggler.com/forum/search.php?search_keywords={s}&search_terms=extended&search_author=&search_forum=-1&search_time=0&search_fields=all&sort_by=0&sort_dir=desc&show_results=topics&return_chars=200\nmurl\tmurlengine\tmurlengine.com/api/en/search.php?q={s}\nmvdb\tmvdbase\twww.mvdbase.com/index.php?term={s}&field=vid&page=results\nmybb\tMyBroadband\tmybroadband.co.za/news/?s={s}\nmyer\tMyer\twww.myer.com.au/search?query={s}\nmyfl\tMyFlorida.com\twww.myflorida.com/search_results.html?q={s}#gsc.tab=0&gsc.q=dmv&gsc.page=1\nnaeb\tNative American Ethnobotany\tnaeb.brit.org/uses/search/?string={s}\nname\tName.com\twww.name.com/name?&domain={s}\nnamu\tnamuwiki\tnamu.wiki/Go?q={s}\nnano\tTimini\twww.timini.no/search/q/{s}\nnasa\tNASA\tnasasearch.nasa.gov/search?query={s}&affiliate=nasa&utf8=%E2%9C%93\nnasb\tNew American Standard Bible\twww.biblegateway.com/quicksearch/?quicksearch={s}&qs_version=NASB\nnasp\tNaver Shopping\tsearch.shopping.naver.com/search/all.nhn?query={s}&cat_id=&frm=NVSHATC\nnava\tNaval Action Wiki\twww.navalactionwiki.com/index.php?title=Special:Search&search={s}&go=Go\nnavm nmap\tNaver Map\tmap.naver.com/?query={s}\nnbam\tNba Maniacs\twww.nbamaniacs.com/?s={s}\nncbc\tNoCoastBestCoast\twww.nocoastbestcoast.com/search.php?search={s}\nncbi\tNCBI\twww.ncbi.nlm.nih.gov/gquery/?term={s}\nncsc\tNationaal Cyber Security Centrum\twww.ncsc.nl/zoeken?trefwoord={s}\nncvi\tNicovideo jp\twww.nicovideo.jp/search/{s}?track=nicouni_search_keyword\nndic\tNaver English Dictionary\tendic.naver.com/search.nhn?query={s}\nndla\tNDLA\tndla.no/search?query={s}\nndpr\tNotre Dame Philosophical Reviews\tndpr.nd.edu/search/?search_keyword=&as_sitesearch=ndpr.nd.edu&q={s}\nndtv\tNDTV\tndtv.com/topic/{s}\nneca neweggca\tNewegg Canada\twww.newegg.ca/Product/ProductList.aspx?Submit=ENE&DEPA=0&Order=BESTMATCH&Description={s}&N=-1&isNodeId=1\nnecy\tNecyklopedie CZ\tnecyklopedie.wikia.com/wiki/{s}\nnejm\tNew England Journal Of Medicine\twww.nejm.org/search?q={s}&asug=\nneos\tNeos.io\twww.neos.io/download-and-extend/packages.html?search={s}\nnepu\tHyperdimension Neptunia Wiki\tneptunia.wikia.com/wiki/Special:Search?search={s}\nneti\tNETI\twww.neti.ee/cgi-bin/otsing?src=web&query={s}\nnexo\tNexo Jornal\twww.nexojornal.com.br/utility/search/?q={s}\nnext\tNext-Episode.net\tnext-episode.net/site-search-{s}.html\nnfib\tNational Federation of Independent Business\twww.nfib.com/search/?query={s}\nnfsw\tNeed for Speed Wiki\tnfs.wikia.com/wiki/Special:Search?search={s}\nnice\tNICE - National Institute for Health and Care Excellence\twww.nice.org.uk/search?q={s}\nnico niconico\tNico Nico Douga\twww.nicovideo.jp/search/{s}\nnifs\tNI Ferry Site\twww.niferry.co.uk/?s={s}\nniif\tNIIF Institute\twww.niif.hu/search/node/{s}\nnina\tNarodowy Instytut Audiowizualny (nina.gov.pl)\twww.nina.gov.pl/searchresult?query={s}\nnivl\tNASA Image and Video Library\timages.nasa.gov/search-results?searchInput={s}\nnlab ncatlab\tnLab\tncatlab.org/nlab/search?query={s}\nnlde\tGoogle Translate (nl2de)\ttranslate.google.com/#view=home&op=translate&sl=nl&tl=de&text={s}\nnlen ja2en\tGoogle Translate (ja2en)\ttranslate.google.com/#ja/en/{s}\nnltk\tNatural Language ToolKit\twww.nltk.org/search.html?q={s}\nnlwc\tLlyfrgell Genedlaethol Cymru = The National Library of Wales\tdiscover.library.wales/discovery/search?query=any,contains,{s}&tab=In_The_Library&search_scope=In_The_Library&vid=44WHELF_NLW:44WHELF_NLW_NUI&offset=0\nnmsu\tNew Mexico State University\twww.nmsu.edu/search_results.html?q={s}\nnndb\tNNDB\tsearch.nndb.com/search/nndb.cgi?nndb=1&omenu=unspecified&query={s}\nnode\tnode.js docs\tnodejs.org/api/{s}.html\nnoel\tNoel Leeming\twww.noelleeming.co.nz/search.html?q={s}\nnoen\tGoogle Translate no-en\ttranslate.google.com/#no/en/{s}\nnohu\tGoogle Translate no-hu\ttranslate.google.hu/#view=home&op=translate&sl=no&tl=hu&text={s}\nnolo\tNolo.com\twww.nolo.com/search2?type=all&query={s}&location=\nnook\tNookipedia\tnookipedia.com/w/index.php?title=Special:Search&search={s}\nnote\tnote\tnote.mu/search?context=note&mode=search&q={s}\nnpat\tNationalparks Austria Datenzentrum\twww.parcs.at/npa/mmd_data_by.php?q={s}&btnG=Suche+starten&searchval=30000\nnpmd\tNPM Direct\tnpmjs.com/package/{s}\nnpms\tnpms.io\tnpms.io/search?q={s}\nnpmx\tNPMX\tnpmx.dev/search?q={s}\nnpoz\tNacionalni portal odprte znanosti\topenscience.si/NaprednoIskanje.aspx?t=s&q=1:0:{s};\nnrdb netrunner\tNetrunnerDB\tnetrunnerdb.com/find/?q={s}\nnrkr\tNRK Radio\tradio.nrk.no/sok?q={s}\nnrtq nasdaq\tNASDAQ\twww.nasdaq.com/symbol/{s}/real-time\nnsfw\tDuckDuckGo Safe Off\tduckduckgo.com/?q={s}&kp=-2&ia=web\nntel\tnumeroinconnu\twww.numeroinconnu.fr/numero/{s}\nnthp\tNew Theatre History Project\thistory.newtheatre.org.uk/search/?q={s}\nntnu\tNorwegian University of Science and Technology\twww.ntnu.edu/sok?query={s}\nnvde\tNaver german-korean dictionary\tdict.naver.com/dekodict/#/search?query={s}\nnxim\tNext Inpact Mobile\tm.nextinpact.com/rechercher?term={s}\nnypl\tNew York Public Library\tbrowse.nypl.org/iii/encore/search/C__S{s}__Orightresult__U?lang=eng\nnyrb\tNew York Review of Books\twww.nybooks.com/search/?s={s}&option_match=&year_after=1963&year_before=2017&type=all&orderby=relevance\nnyse\tNew York Stock Exchange\twww.nyse.com/quote/XNYS:{s}\nnytc cooking\tNYT Cooking\tcooking.nytimes.com/search?q={s}\nnzqa\tNew Zealand Qualifications Authority\tsearch.nzqa.govt.nz/apps/search/?q={s}\noaad olad\tOxford Advanced American Dictionary\twww.oxfordlearnersdictionaries.com/definition/american_english/{s}\noald\tOxford Advanced Learner's Dictionary\twww.oxfordlearnersdictionaries.com/search/english/?q={s}\noapi\tOverAPI Cheatsheet\toverapi.com/{s}\nocat\to.v.e.r.clockers.at\twww.overclockers.at/search.php?action=simplesearch&query={s}\noclc\tOCLC Worldcat\twww.worldcat.org/search?q={s}\nocna\tOpencaching NA\twww.opencaching.us/search.php?searchto=searchbyname&showresult=1&expert=0&output=HTML&sort=bydistance&f_inactive=0&f_ignored=0&f_userfound=0&f_userowner=0&f_watched=0&f_geokret=0&cachename=https://www.opencaching.us/search.php?searchto=searchbyname&showresult=1&expert=0&output=HTML&sort=bydistance&f_inactive=0&f_ignored=0&f_userfound=0&f_userowner=0&f_watched=0&f_geokret=0&cachename={s}&submit=Search&submit=Search\nocto octopart\tOctopart\toctopart.com/search?q={s}\nocuk\tOverclockersUK\toverclockers.co.uk/search_results.php?keywords={s}\nodeu\tEuropean Open Data Portal\tdata.europa.eu/euodp/en/data/dataset?q={s}\nodic oxed oxforddictionaries\tOxford Dictionaries\ten.oxforddictionaries.com/search?utf8=%E2%9C%93&filter=dictionary&query={s}\nodnb\tOxford Dictionary of National Biography\twww.oxforddnb.com/search?q={s}\nodoo\tOdoo Apps\twww.odoo.com/apps?search={s}\noeis\tThe On-Line Encyclopedia of Integer Sequences\toeis.org/search?q={s}&language=english&go=Search\nofdb\tOnline Film Datenbank\twww.ofdb.de/view.php?SText={s}&Kat=All&page=suchergebnis\nogdb\tOnline Games-Datenbank\togdb.eu/index.php?section=simplesearchresults&searchstring={s}\nogjs oilandgas\tOil and Gas Job Search\twww.oilandgasjobsearch.com/Oil-and-Gas-Jobs/Search/{s}\nogol\tOGol\twww.ogol.com.br/search.php?inputString={s}\nojad\tOJAD - Online Japanese Accent Dictionary\twww.gavo.t.u-tokyo.ac.jp/ojad/search/index/word:{s}\nojen\tThe Ojibwe People's Dictionary\tojibwe.lib.umn.edu/search?utf8=%E2%9C%93&q={s}&commit=Search&type=ojibwe\nolam\tOlam\tolam.in/Dictionary/en_ml/{s}\noldv oldversion\tOldVersion\twww.oldversion.com/search?query={s}\nolib openlibrary\tOpen Library\topenlibrary.org/search?q={s}\nolth revd onelookth\tOnelook Reverse Dictionary\twww.onelook.com/reverse-dictionary.shtml?s={s}\nomdb\tOpen Media Database\twww.omdb.org/search?search[text]={s}\nomgc omgchrome\tOMG! Chrome!\twww.omgchrome.com/?s={s}\nomgh\tOMG Hackers\tomghackers.com/?s={s}\nomgv omgvoice\tOMGvoice\tomgvoice.com/search?term={s}\nomim\tOMIM Search\tomim.org/search?index=entry&sort=score+desc,+prefix_sort+desc&start=1&limit=10&search={s}\nomni\tOmni\tomni.se/sok?q={s}\nootl\tr/OutOfTheLoop\twww.reddit.com/r/OutOfTheLoop/search?q={s}&restrict_sr=on\nootv\tL5R: Oracle of the Void\twww.imperialassembly.com/oracle/?quicksearch=1&search_13={s}\nopbr\tOP.GG Brazil - League of Legends Summoners statistics and MMR\tbr.op.gg/summoner/userName={s}\nopen\tYelp Open Search\twww.yelp.com/search?find_desc={s}&ns=1#start=0&open_now=2510\nopgg op.gg\tOP.GG\twww.op.gg/summoner/userName={s}\nopna na.op naopgg opggna\topgg\tna.op.gg/summoner/userName={s}\nopru\tOP.GG Russia - League of Legends Summoners statistics and MMR\tru.op.gg/summoner/userName={s}\noptr\tOP.GG Turkey - League of Legends Summoners statistics and MMR\ttr.op.gg/summoner/userName={s}\nored\told reddit\told.reddit.com/search?q={s}&sort=relevance&t=all\norfd\tOrion Feedback (Discussions)\torionfeedback.org/?q={s}\norfo orfoqrafiya\tOrfoqrafiya\twww.orfoqrafiya.az/aze/{s}\norly oreilly\tO'Reilly\twww.oreilly.com/search/?q={s}&rows=100\norms\tOrms Direct\twww.ormsdirect.co.za/catalogsearch/result/index/?q={s}\nosdn\tOSDN\tosdn.net/search/?iq={s}\noslo\tOslo kommune\twww.oslo.kommune.no/sokeresultater/?q={s}\nosmc\tOSMC\tdiscourse.osmc.tv/search?q={s}\nosmw wosm osmwiki openstreetmapwiki\tOpenStreetMap Wiki\twiki.openstreetmap.org/w/index.php?title=Special:Search&search={s}\nosrm\tOpen Source Routing Machine\tmap.project-osrm.org/?dest={s}\nosrs rs07 wosrs\tOld School RuneScape Wiki\toldschool.runescape.wiki/?search={s}&title=Special:Search\nosta\tosta.ee\twww.osta.ee/index.php?q[q]={s}&fuseaction=search.search&q[show_items]=1&q[show_shop]=1&q[cat]=1000&search=OTSI\nosuf\tOsu! Forums\tosu.ppy.sh/forum/search.php?keywords={s}&terms=all&author=&sc=1&sd=d&sr=posts&ch=300&t=0&submit=Search\nosus\tosu!search\tosusearch.com/search/?title={s}\nosuu\tosu.ppy.sh\tosu.ppy.sh/u/{s}\notrd\tOneLook Thesaurus\tonelook.com/thesaurus/?s={s}\notto\tOTTO\twww.otto.de/suche/{s}/\nowid\tOnline-Wortschatz-Informationssystem Deutsch\twww.owid.de/suche/wort?wort={s}\nowrt\tOpenWrt\topenwrt.org/doku.php?do=search&id=start&q={s}\nowsr\tOverwatch subreddit\twww.reddit.com/r/Overwatch/search?q={s}&restrict_sr=on\nozer\tOutdoorzer\toutdoorzer.com/s={s}\npabn\tProthom Alo (Bangla)\twww.prothomalo.com/search/?q={s}\npack packagist\tPackagist\tpackagist.org/search/?q={s}\npaco\tPaco Games\twww.pacogames.com/search?q={s}\npao1\tPseudomonas Genome Database\twww.pseudomonas.com/searchAnnotation.do?strain_ids=107&field1=commonNameFields&input1={s}\npass\tpasswird.com\twww.passwird.com/search?query={s}\npatg\tpatents.google.com\tpatents.google.com/?q={s}\npatm\tpauker.at Dictionary (Mobile)\twww.pauker.at/app.php/DE_DE/?s={s}#suche\npc24\tPChome 24h\tecshweb.pchome.com.tw/search/?q={s}\npcat\tPrinceton University Library Catalog\tcatalog.princeton.edu/catalog?utf8=%E2%9C%93&search_field=all_fields&q={s}\npccg\tPCCaseGear\twww.pccasegear.com/search?query={s}\npcco pcomp pccomponentes\tPcComponentes\twww.pccomponentes.com/buscar/?query={s}\npcgn\tPCGamesN\twww.pcgamesn.com/search/{s}\npcgw pcgamingwiki\tPCGamingWiki\tpcgamingwiki.com/w/index.php?search={s}\npcio pctrl\tPackage Control Sublime Text Package Manager\tpackagecontrol.io/search/{s}\npcks\tPeacocks UK\twww.peacocks.co.uk/catalogsearch/result/?q={s}\npclo parcello\tParcello Sendungsverfolgung - Parcel Tracking\twww.parcello.org/tracking?tid={s}\npcmr\tReddit PC Master Race\twww.reddit.com/r/pcmasterrace/search?q={s}&restrict_sr=on&sort=relevance&t=all\npcpp pcpartpicker\tPCPartPicker\tpcpartpicker.com/search/?q={s}\npdbe\tPDB Europe\twww.ebi.ac.uk/pdbe/entry/search/index/?searchParams={\"\"text\"\":[{\"\"value\"\":\"\"{s}\"\",\"\"condition1\"\":\"\"AND\"\",\"\"condition2\"\":\"\"Contains\"\"}]}\npear\tPEAR - PHP Extension and Application Repository\tpear.php.net/search.php?in=packages&x=0&y=0&q={s}\npecl\tPECL :: The PHP Extension Community Library\tpecl.php.net/package-search.php?pkg_name={s}\npegi\tPEGI\tpegi.info/search-pegi?q={s}\nperi\tPeriscope\twww.periscope.tv/search?q={s}\nperl perlmod\tp3rl.org\tp3rl.org/{s}\npfss\tpfSense Doc\twww.netgate.com/docs/pfsense/search.html?q={s}&check_keywords=yes&area=default\npgde\tProjekt Gutenberg-DE\tgutenberg.spiegel.de/suche?q={s}\npgfr\tProjet Gutenberg Fr\twww.gutenberg.org/ebooks/search/?query=l.fr+{s}\npgkb pharmgkb\tPharmGKB\twww.pharmgkb.org/search?query={s}\npgno\tPrisguiden.no\tprisguiden.no/sok?q={s}\npgri\tpgri\twww.pgri.or.id/?s={s}\nphet\tphet\tphet.colorado.edu/en/search?q={s}\nphun\tPHUN Forum\tphun.freeforums.org/search.php?keywords={s}\npigu\tPigu\tpigu.lt/search?q={s}\npils\tUK Patient Information Leaflets\tpatient.info/Search.asp?searchTerm={s}&collections=Condition_Leaflets\npimo pimoroni\tPimoroni\tshop.pimoroni.com/search?q={s}\npina\tpinboard.in\tpinboard.in/search/?query={s}&all=Search+All\nping\tDomainTools.com\tdns-tools.domaintools.com/?method=ping&query={s}\npink\tPinkNews\twww.pinknews.co.uk/?s={s}\npipl\tPipl\tpipl.com/search/?q={s}&l=&sloc=&in=5\npito\tPisa Today\twww.pisatoday.it/search/query/{s}\npjdk prisjagt\tPrisjagt\twww.prisjagt.dk/search?query={s}\npjno\tPrisjakt (Norway)\twww.prisjakt.no/search?query={s}\npkgs\tLinux Packages Search\tpkgs.org/search/?q={s}\nplab\tPublic Lab\tpubliclab.org/search/{s}\nplde\tgoogle translate pl-de\ttranslate.google.com/#view=home&op=translate&sl=pl&tl=de&text={s}\nplen\tGoogle Translate: pl-en\ttranslate.google.com/#pl/en/{s}\nplex\tPlex\tapp.plex.tv/desktop/#!/search?pivot=top&query={s}\nplfr\tReverse (plfr)\tdictionnaire.reverso.net/polonais-francais/{s}\nplos\tPLOS\tjournals.plos.org/plosone/search?unformattedQuery=everything:\"{s}\"\nplug\tpluggedin\twww.pluggedin.com/search?q={s}\nplus\tPlus.codes\tplus.codes/map/{s}\npmcb\tPlanet Minecraft - banners\twww.planetminecraft.com/banners/?keywords={s}\npmcc\tPlanet Minecraft - collections\twww.planetminecraft.com/collections/?keywords={s}\npmcd\tPlanet Minecraft - data packs\twww.planetminecraft.com/resources/mods/data-pack/?keywords={s}\npmck\tPlanet Minecraft - skins\twww.planetminecraft.com/resources/skins/?keywords={s}\npmcm\tPlanet Minecraft - mods\twww.planetminecraft.com/resources/mods/?keywords={s}\npmcp\tPlanet Minecraft - projects\twww.planetminecraft.com/resources/projects/?keywords={s}\npmcr\tPlanet Minecraft - resource packs\twww.planetminecraft.com/resources/texture_packs/?keywords={s}\npmcs\tPlanet Minecraft - servers\twww.planetminecraft.com/resources/servers/?keywords={s}\npmmm\tPuella Magi Madoka Magica Wiki\twiki.puella-magi.net/index.php?title=Special:Search&search={s}\npmon\tPixelmon Wiki\tpixelmon.wikia.com/wiki/Special:Search?search={s}&fulltext=Search&ns0=1&ns14=1\npnas\tProceedings of the National Academy of Sciences\twww.pnas.org/action/doSearch?AllField={s}\npnde\tAmazon PrimeNow DE\tprimenow.amazon.de/search?k={s}\npndr pandora\tPandora\twww.pandora.com/search/{s}\npnuk\tAmazon Prime Now UK\tprimenow.amazon.co.uk/search?k={s}\npoal\tPoal\tpoal.co/search/{s}\npoem\tPoemHunter\twww.poemhunter.com/search/?q={s}\npoer\tPath of Exile Subreddit\twww.reddit.com/r/pathofexile/search?q={s}&restrict_sr=on\npolk\tPolk Audio\twww.polkaudio.com/search/products?q={s}\npoly\tPoly\tpoly.google.com/search/{s}\npoma postmates\tPostmates\tpostmates.com/search?q={s}\npons\tpons.eu\ten.pons.com/translate?q={s}\npony\tPony Standard Library\tstdlib.ponylang.org/search.html?q={s}\nport service\tIANA Service Name and Transport Protocol Port Number Registry\twww.iana.org/assignments/service-names-port-numbers/service-names-port-numbers.xhtml?search={s}\npowt\tPower Thesaurus\twww.powerthesaurus.org/{s}/synonyms\nppcg\tProgramming Puzzles & Code Golf Stack Exchange\tcodegolf.stackexchange.com/search?q={s}\nppin pinpin\tPin Pin Chinese Dictionary\tdictionary.pinpinchinese.com/search/t/{s}\nprab\tprabhasakshi\twww.prabhasakshi.com/topics/{s}\nprdl\tThe Post-Reformation Digital Library\twww.prdl.org/search.php?q={s}\npred\tPredecessor Official Wiki\tpredecessor.wiki.gg/index.php?search={s}&title=Special:Search&go=Go\nprel\tInternet Archive - Prelinger Archives\tarchive.org/details/prelinger?and[]={s}\nprfc\tPretty-RFC\tpretty-rfc.herokuapp.com/search?q={s}\npro7\tProSieben\twww.prosieben.de/suche?q={s}\nprom\tProm\tprom.ua/search?search_term={s}\nproz\tProz.com Forums\twww.proz.com/search/?term={s}\nprpl\tPoudre River Public Library\tdiscover.poudrelibraries.org/iii/encore/search/C__S{s}__Orightresult__U?lang=eng\nprpm kamus\tPusat Rujukan Persuratan Melayu\tprpm.dbp.gov.my/Search.aspx?k={s}\npsci\tPodcast Science\twww.podcastscience.fm/?s={s}\npsmb\tPowerShell Module Browser\tdocs.microsoft.com/en-us/powershell/module/?term={s}\npsnz pricespy\tpricespy.co.nz\tpricespy.co.nz/search?query={s}\npsql postgres\tPostgres\twww.postgresql.org/search/?q={s}&a=1&submit=Search\npsuk\tpricespyuk\tpricespy.co.uk/search?query={s}\nptax\tPentax Cameras\tjp.search.app.ricoh/en_imaging/search.x?q={s}\nptcg\tPkmnCards\tpkmncards.com/?s={s}&display=card&sort=date\npten\tGoogle Translate - pt-en\ttranslate.google.com/#pt/en/{s}\nptes\tGoogle Translate Portuguese-Spanish\ttranslate.google.com/#pt/es/{s}\npubs\tPubs Galore\twww.pubsgalore.co.uk/search.php?search={s}\npuid\tPRONOM technical registry (The National Archives)\tnationalarchives.gov.uk/PRONOM/{s}\npurs pursuit\tPursuit\tpursuit.purescript.org/search?q={s}\npxvg\tPixabay vector graphics\tpixabay.com/en/photos/?image_type=vector&cat=&min_width=&min_height=&q={s}&order=latest\npy34\tPython Documentation\tdocs.python.org/3.4/search.html?q={s}\npy35\tPython 3.5 Documentation\tdocs.python.org/3.5/search.html?q={s}\npylm\tPyLint Messages\tpylint-messages.wikidot.com/messages:{s}\npyqt\tPyQt\tpyqt.sourceforge.net/Docs/PyQt5/search.html?q={s}\nqpon\tQpongo\tqpongo.com/ddgsearch.aspx?q={s}\nqssl\tQualys SSL Labs\twww.ssllabs.com/ssldb/analyze.html?d={s}&hideResults=on\nqstu\tQS Top Universities\twww.topuniversities.com/search/site/{s}\nqual\tQualtrics Support\twww.qualtrics.com/support/search/?q={s}\nquay\tQuay\tquay.io/search?q={s}\nr-es\tduckduckgo spain\tduckduckgo.com/?q={s}&kl=es-es\nr-us\tDuckDuckGo US\tduckduckgo.com/?q={s}&kl=us-en\nracv\tRACV\twww.racv.com.au/search-results.html?q={s}\nrain raindrop\tRaindrop\tapp.raindrop.io/my/0/{s}\nrapm nbarapm\tnbarapm.com\tnbarapm.com/player/{s}\nratp\tRATP\twww.ratp.fr/itineraires?start={s}&lieu_depart=station&\nrawg\tRAWG\trawg.io/search?query={s}\nrbbg\tRete Bibliotecaria Bergamasca\twww.rbbg.it/opac/search/lst?q={s}\nrbde radiobremen\tRadiobremen\twww.radiobremen.de/service/suche/suche-112.html?term={s}\nrblx\tRoblox Marketplace\twww.roblox.com/catalog?Keyword={s}\nrbtb\tThe Ruby Toolbox\twww.ruby-toolbox.com/?q={s}\nrbtc\tConvert BRL to BTC\twww.metric-conversions.org/pt/moeda/bitcoin-em-real.htm?val={s}\nrbtg\trbt.asia - /g/\trbt.asia/g/search/text/{s}\nrcdb\tRoller Coaster Database\trcdb.com/qs.htm?qs={s}\nrcef\tReverso Context English to French\tcontext.reverso.net/translation/english-french/{s}\nrcfe\tReverso Context French-English\tcontext.reverso.net/translation/french-english/{s}\nrcfr\tRicardo Cuisine\twww.ricardocuisine.com/recherche/mot-cle/{s}\nrcsb\tRCSB\trcsb.org/pdb/explore/explore.do?structureId={s}\nrcss superstore\tReal Canadian Superstore\twww.realcanadiansuperstore.ca/search/?search-bar={s}\nrdap\tRDAP\tclient.rdap.org/?object={s}\nrdkj romajidesukanji\tRomajidesu Kanji\twww.romajidesu.com/kanji/{s}\nrdns\tMXToolbox (dns ptr)\tmxtoolbox.com/SuperTool.aspx?action=ptr:{s}&run=toolpage\nrdoc\tRubyDoc.info\twww.rubydoc.info/find/gems?q={s}\nrdrr\trdrr.io\trdrr.io/search?q={s}\nreed\treed.co.uk\twww.reed.co.uk/job/searchresults.aspx?k={s}\nrees\tReverso Spanish - Definition\tdictionary.reverso.net/spanish-definition/{s}\nrefr\tReverso French - Definition\tdictionary.reverso.net/french-definition/{s}\nrege\tReverso German - Definition\tdictionary.reverso.net/german-definition/{s}\nremy remywiki\tRemyWiki\tremywiki.com/index.php?title=Special:Search&search={s}\nrepl\trepl.it\trepl.it/languages/{s}\nrepm\tRepresent\trepresent.com/search?q={s}\nresi\tCekresi\tcekresi.com/?noresi={s}\nresp\tRespaper\twww.respaper.com/s?q={s}\nreuq reuters\tReuters\twww.reuters.com/site-search/?query={s}\nrevo reta-vortaro\tReta Vortaro\twww.reta-vortaro.de/cgi-bin/sercxu.pl?sercxata={s}&kadroj=1\nrewe\tREWE Lieferservice\twww.rewe.de/suche/?search={s}\nrfck\tIETF RFC Keyword Search\twww.rfc-editor.org/search/rfc_search_detail.php?title={s}\nrfcr\tOnline RFC Reader\twww.rfcreader.com/#rfc{s}\nrhbz rbugs\tRedhat Bugzilla\tbugzilla.redhat.com/buglist.cgi?quicksearch={s}\nrhsa\tRed Hat Security Advisory\trhn.redhat.com/errata/RHSA-{s}.html\nrhtt sotd\tState of the DApps\twww.stateofthedapps.com/dapps?text={s}\nridi\tRidibooks\tridibooks.com/search/?q={s}\nrima\tCerca Rime\twww.cercarime.it/?rima={s}\nrime\tRimessolides.com\twww.rimessolides.com/rime.aspx?m={s}\nrinf\tRINF Alternative news\twww.rinf.com/?q={s}\nripe ripestat\tRIPEstat\tstat.ripe.net/{s}\nrmit\tRMIT University\twww.rmit.edu.au/search?q={s}\nrn24\tRocketNews24\ten.rocketnews24.com/?s={s}\nrock luarocks\tLuaRocks\tluarocks.org/search?q={s}\nrodo\tGDPR PL\tgdpr.pl/?s={s}\nrofi\tDictionar roman-finlandez-roman\twww.dictionar-finlandez.net/online/?word={s}\nrold oldred oldreddit redditold\tOld Reddit\told.reddit.com/search?q={s}\nroot\tROOT\troot.cern.ch/drupal/search/node/{s}\nror2\tRisk of Rain 2 Wiki\triskofrain2.wiki.gg/index.php?search={s}\nrosw\tROS Wiki\twiki.ros.org/{s}\nroto\tRotoworld\twww.rotoworld.com/search#query={s}\nrpad\triseUp networks Etherpad\tpad.riseup.net/p/{s}\nrpms\tFedora Package Sources\tsrc.fedoraproject.org/rpms/{s}\nrsar\tRolling Stone Argentina\twww.rollingstone.com.ar/buscador-r30-{s}\nrsca\tRoyal Society Collections Catalogues, archives\tcatalogues.royalsociety.org/CalmView/Overview.aspx?src=CalmView.Catalog&r=((((text)='{s}')))\nrscf\tRoyal Society Collections Catalogues, past Fellows by surname\tcatalogues.royalsociety.org/CalmView/Overview.aspx?src=CalmView.Persons&r=(((Surname='{s}')))\nrsci\tReddit Ask Science\twww.reddit.com/r/askscience/search?q={s}&restrict_sr=1\nrscp\tRoyal Society Collections Catalogues, printed works\tcatalogues.royalsociety.org/CalmView/Overview.aspx?src=CalmView.CatalogL&r=((((text)='{s}')))\nrsde\tRS Components (DE)\tde.rs-online.com/web/c/?searchTerm={s}\nrses\tRS Component (ES)\tes.rs-online.com/web/c/?sra=oss&r=t&searchTerm={s}\nrsfr\tRS Component (FR)\tradiospares-fr.rs-online.com/web/c/?searchTerm={s}\nrsge\tThe RuneScape Grand Exchange\tservices.runescape.com/m=itemdb_rs/results?query={s}\nrsit\tRS Components Italy\tit.rs-online.com/web/c/?searchTerm={s}\nrsnl\tRS Components (NL)\tnl.rs-online.com/web/c/?searchTerm={s}\nrsnz\tRS Components NZ\tnz.rs-online.com/web/c/?sra=oss&r=t&searchTerm={s}\nrspb\tRSPB\twww.rspb.org.uk/search/?q={s}\nrsph\tRS Components Philippines\tph.rs-online.com/web/c/?searchTerm={s}\nrspt roblox robloxg\tRoblox Games\twww.roblox.com/discover/?Keyword={s}\nrstc rosettacode\tRosettaCode.org\trosettacode.org/w/index.php?search={s}&title=Special:Search&wprov=acrw1\nrsuk\tRadioSpare UK\tuk.rs-online.com/web/c/?sra=oss&r=t&searchTerm={s}\nrsza\tRS Components South Africa\tza.rs-online.com/web/c/?sra=oss&r=t&searchTerm={s}\nrtbf\tRTBF Info\twww.rtbf.be/info/recherche?q={s}\nrtfr\tRakuten France\tfr.shopping.rakuten.com/s/{s}\nrusr\tReddit Users\twww.reddit.com/user/{s}/\nrust rustd rustdoc ruststd\tRustDocs\tdoc.rust-lang.org/std/?search={s}\nruth\tRuth's Attic\twww.billygrahambookstore.org/catalogsearch/result/?q={s}\nrvcc\tRaritan Valley Community College\traritanval.edu/rvcc/search.aspx?searchtext={s}\nrwth\tRWTH Aachen University\twww.rwth-aachen.de/ca/be/hx/?lidx=&institution=RWTH+Aachen+University&search={s}\nrymf rymfilms rateyourfilms\tRate Your Music (films)\trateyourmusic.com/search?searchtype=F&searchterm={s}\nrymr\tRate Your Music (All releases)\trateyourmusic.com/search?searchtype=l&searchterm={s}\nrztk\tRozetka.com.ua\trozetka.com.ua/ua/search/?text={s}\ns-on sson\tDuckDuckGo Safe Search: On\tduckduckgo.com/?q={s}&kp=1\nsacl\tSA Country Life\twww.countrylife.co.za/?s={s}\nsaki\tSuomi Sanakirja\twww.suomisanakirja.fi/{s}\nsalt\tSaltStack\tcse.google.com/cse?cx=011515552685726825874:ht0p8miksrm&q={s}\nsana sanakirja\tSanakirja.org\twww.sanakirja.org/search.php?q={s}\nsaol svao\tSvenska akademieons ordlista\tsvenska.se/tre/?sok={s}\nsapo\tSAPO\tpesquisa.sapo.pt/?barra=&q={s}\nsaxo\tSAXO.com\twww.saxo.com/dk/products/search?query={s}\nsbbb\tSBB StationBoard\tdev.eoils.de/contents/b/index.php?station={s}\nsbit\tSpend a Bit\tspendabit.co/go?q={s}\nsbyt\tSocialblade YouTube\tsocialblade.com/youtube/user/{s}\nscan\tScan\twww.scan.co.uk/search.aspx?q={s}\nsccl\tSana Clara County Library District\tsccl.bibliocommons.com/search/?t=smart&searchOpt=catalogue&q={s}&search_category=keyword\nschp\tScholarpedia\tscholarpedia.org/w/index.php?search={s}\nscid scidir sdirect scdirect scidirect sciencedirect\tScienceDirect\twww.sciencedirect.com/search?qs={s}\nscin\tScinapse\tscinapse.io/search?query={s}\nscmp\tSouth China Morning Post\twww.scmp.com/content/search/{s}\nsdcl ensdcl\tSan Diego County Library (EN)\tsdcl.bibliocommons.com/v2/search?query={s}\nsdl2\tSDL2 Wiki\twiki.libsdl.org/FrontPage?action=fullsearch&context=180&value={s}&titlesearch=Titles\nsdnf\tStudent Doctor Network forums\tforums.studentdoctor.net/search/86811885/?q={s}\nse.w\tSimple English Wikipedia (short bang)\tsimple.wikipedia.org/wiki/{s}\nse80\tSAP Development Objects\twww.se80.co.uk/action/search_results.htm?q={s}\nsech\tSearch.ch\twww.search.ch/?q={s}\nseda\tSnapEDA\twww.snapeda.com/search/?q={s}&search-type=parts\nsedo\tSedo\tsedo.com/search/?keyword={s}\nseek\tSeek\twww.seek.com.au/JobSearch?SearchFrom=quick&Keywords={s}\nseen\tSeenThis\tseenthis.net/spip.php?page=recherche&recherche={s}\nsega\tSegaRetro\tsegaretro.org/index.php?search={s}\nsenc encrypt\tSearch Encrypt\twww.searchencrypt.com/search?eq={s}\nseur\tSeur\twww.seur.com/seguimiento-online.do?segOnlineIdentificador={s}\nsfcl\tCraigslist - SF bay area\tsfbay.craigslist.org/search/sss?query={s}\nsfpl\tSan Francisco Public Library\tsfpl.bibliocommons.com/v2/search?searchType=smart&query={s}\nsfse\tSalesforce Stack Exchange\tsalesforce.stackexchange.com/search?q={s}\nsgdb\tSteamGridDB\twww.steamgriddb.com/search/grids?term={s}\nshaw\tShaw\twww.shaw.ca/store/search/search.jsp?q={s}\nshbd\tShabdkosh\twww.shabdkosh.com/translate/{s}/\nshbf\tSHBF:s bryggarforum\tshbf.se/bryggaren/search.php?keywords={s}&sid=7fb2bed909445b5497565d97ea00eb62\nshmf\tSHM Forum\tforum.shmakerspace.org/search?q={s}\nshop\tYahoo! Shopping\tshopping.yahoo.com/search?p={s}\nshsh\tTSS Saver\tstor.tsssaver.1conan.com/shsh/{s}/\nshtm\tShoptimate\twww.shoptimate.com/search?q={s}\nshub\tScribbleHub\twww.scribblehub.com/?s={s}\nsice\tstaticICE\twww.staticice.com.au/cgi-bin/search.cgi?q={s}\nsiri\tShould I remove It?\twww.shouldiremoveit.com/programs.aspx?q={s}\nsk24\tsportkopf24\twww.sportkopf24.de/?ActionCall=WebActionArticleSearch&Params[SearchParam]={s}\nsktr\tsketchappsources\twww.sketchappsources.com/search_{s}.html\nslaw\tSlaw\twww.slaw.ca/?s={s}\nslcl\tSt. Louis County Library\twww.slcl.org/bento/search/{s}\nslds\tSalesforce Lightning Design System\twww.lightningdesignsystem.com/components/{s}\nslnl strategischlui\tStrategisch Lui\tstrategischlui.nl/?s={s}\nslub\tSLUB Katalog\tkatalogbeta.slub-dresden.de/?tx_find_find[q][default]={s}\nsmag\tsciencemag\tscience.sciencemag.org/search/{s}\nsmap\tStreetmap\tstreetmap.co.uk/postcode/{s}\nsmdb\tSvensk Mediedatabas\tsmdb.kb.se/catalog/search?q={s}\nsmhi\tSMHI - Swedish Meteorological and Hydrological Institute\twww.smhi.se/sok?query={s}\nsmog\tSmogon University\twww.smogon.com/search/?q={s}\nsmpl\tSanta Monica Public Library\tsmpl.bibliocommons.com/search?t=smart&search_category=keyword&q={s}\nsmre\tswissmilk - Rezepte\twww.swissmilk.ch/de/alle-rezepte/suche/?qt={s}&cat=Rezept+Suche&qd=1\nsnap\tSnapzu.com\tsnapzu.com/find/{s}\nsncr snaps snappy snapcraft\tSnapcraft\tsnapcraft.io/search?q={s}\nsnih\tStartPage Web Search(Japanese)\twww.startpage.com/do/search?q={s}&l=nihongo\nsnit\tSinonimi - Contrari\twww.sinonimi-contrari.it/{s}/\nsnrt\tsnort.org\twww.snort.org/search?query={s}&submit_search=\nsocp\tStack Overflow Careers (Company Pages)\tcareers.stackoverflow.com/companies?searchTerm={s}\nsoff\tDuckDuckGo SafeOff\tduckduckgo.com/?kp=-2&q={s}\nsojs\tStack Overflow JavaScript\tstackoverflow.com/search?q=[javascript]+{s}\nsolo\tSOLO: Search Oxford Libraries Online\tsolo.bodleian.ox.ac.uk/primo-explore/search?query=any,contains,{s}&tab=local&search_scope=LSCOP_ALL&vid=SOLO&lang=en_US&offset=0\nsome\tsomeecards\twww.someecards.com/search?q={s}\nsoop\tSOOP\twww.sooplive.com/search?szKeyword={s}\nsoph\tSophos\twww.sophos.com/en-us/search-results.aspx?search={s}\nsopy\tStack Overflow Python\tstackoverflow.com/search?q=[python]+{s}\nsoso\tSoso\twww.soso.com/q?pid=s.idx&w={s}\nsouq\tSouq\tuae.souq.com/ae-en/{s}/s/?as=1\nsoxl\tStack Overflow MS Excel Search\tstackoverflow.com/search?q=[excel]+{s}\nspen\tStartPage (EN)\tstartpage.com/do/dsearch?query={s}&cat=web&pl=opensearch&language=english\nspin\tSpin.de\twww.spin.de/search?q={s}\nspit\tStartpage (IT)\tstartpage.com/do/search?cat=web&cmd=process_search&language=italiano&engine0=v1all&query={s}&abp=-1&prf=ab8a0a99ccae7d38fd1f9b31e845ce7e&SuggestOn=1\nsplc\tThe Southern Poverty Law Center\twww.splcenter.org/resources?keyword={s}\nspnl\tStartpage NL\tstartpage.com/do/search?l=nederlands&q={s}\nspon spiegel\twww.spiegel.de\twww.spiegel.de/suche/index.html?suchbegriff={s}\nsppl\tStartpage (PL)\twww.startpage.com/do/dsearch?query={s}&cat=web&pl=opensearch&language=polski\nsprd spreadshirt\tSpreadshirt\twww.spreadshirt.com/{s}\nsptv\tSamaritan Purse TV\tvideo.samaritanspurse.org/?s={s}\nsrch\tadmin.ch - Systematische Rechtssammlung\twww.admin.ch/opc/search/?lang=de&language[]=de&product[]=fg&product[]=oc&product[]=cc&product[]=ba&product[]=jcd&date_range_min=&date_range_max=&d_compilation=both&d_is_in_force=yes&text={s}\nsrd5\tHypertext D20 SRD (5th Edition)\t5e.d20srd.org/search.htm?q={s}\nsrec\tSoftware Recommendations\tsoftwarerecs.stackexchange.com/search?q={s}\nsrfi\tScheme Request for Implementation\tsrfi.schemers.org/?q={s}\nsrhu\tGoogle Translate (srhu)\ttranslate.google.com/#sr/hu/{s}\nsskj\tBos.zrs-sazu.si\tbos.zrc-sazu.si/cgi/a03.exe?name=sskj_testa&expression={s}&hs=1\nstan\tStan\tplay.stan.com.au/programs{s}\nstax\tStax Trade Centers\twww.staxtradecentres.co.uk/search/?keys={s}\nstcm steamsc steamcommunity\tSteam Community\tsteamcommunity.com/actions/Search?K={s}\nstib\tSTIB MIVB\twww.stib-mivb.be/horaires-dienstregeling2.html?l=en&linecode={s}\nstlf\tSTLFinder\twww.stlfinder.com/?search={s}\nstrm\tThe Stream\tstream.org/?s={s}\nstsw\tSlay the Spire Wiki\tslaythespire.wiki.gg/wiki/Special:Search?search={s}\nstws\tSuper Teacher Worksheets\twww.superteacherworksheets.com/search-results.html?srch_words={s}\nsumc\tShared-Use Mobility Center (SUMC) Mobility on Demand Learning Center\tlearn.sharedusemobilitycenter.org/search/?keyword={s}\nsusi\tSusi\tsusi.at/suche/{s}/\nsusy\tSusy\tsusydocs.oddbird.net/en/latest/?q={s}\nsvde\tGoogle Translate\ttranslate.google.com/#sv/de/{s}\nsven\tGoogle Translate (Swedish to English)\ttranslate.google.com/#sv/en/{s}\nsvgl\tsvgl\tsvgl.app/?search={s}\nsvpt\tGoogle Translate - Swedish to Portoguese\ttranslate.google.se/#sv/pt/{s}\nsvtn\tSvt Nyheter\twww.svt.se/search/?q={s}\nswag\tShopware Forum\tforum.shopware.com/search?Search={s}\nswap swappa\tSwappa\tswappa.com/search?q={s}\nswdb\tThe Spaghetti Western Database\twww.spaghetti-western.net/index.php?title=Special:Search&search={s}&go=Go\nswtl\tSwitch Technology\tswtl.pt/web/index.php?route=product/isearch&search={s}\nswtr sweetwater\tSweetwater\twww.sweetwater.com/store/search.php?s={s}\nsxsw\tSXSW Schedule\tschedule.sxsw.com/2019/search?q={s}\nsyfr\tSynonymes.com\twww.synonymes.com/resultats.php?mot={s}\nsymb symolab symbolab\tSymbolab\twww.symbolab.com/solver/step-by-step/{s}\nsynf crisco synonyme\tCRISCO Dictionnaire Electronique des Synonymes\twww.crisco.unicaen.fr/des/synonymes/{s}\nsyno\tSynonymo.fr\twww.synonymo.fr/syno/{s}\nsysk\tStuff You Should Know\twww.stuffyoushouldknow.com/search.php?terms={s}\nszns\tslovnik.seznam.cz\tslovnik.seznam.cz/?q={s}\ntaal taaladvies\tTaaladvies.net\ttaaladvies.net/taal/advies/zoek.php?q={s}\ntagi\ttagesanzeiger\twww.tagesanzeiger.ch/service/suche/suche.html?date=alle&order=date&key={s}\ntaid\tTherapist Aid\twww.therapistaid.com/search?query={s}\ntain\tTripadvisor.in\twww.tripadvisor.in/Search?q={s}\ntait\tTripadvisor.it\twww.tripadvisor.it/Search?q={s}\ntako takoboto\tTAKOBOTO\ttakoboto.jp/?q={s}\ntalg\tTiger Algebra\ttiger-algebra.com/drill/{s}/\ntato tatoeba tatoebla\tTatoeba\ttatoeba.org/sentences/search?query={s}\ntauk\tTripAdvisor (UK)\twww.tripadvisor.co.uk/Search?q={s}\ntawk tawiki wikita\tTamil Wikipedia\tta.wikipedia.org/w/index.php?search={s}\ntaxi\tTaxi.it\twww.taxi.it/?s={s}\ntbde\tTesberichte.de\twww.testberichte.de/d/search.php?searchstr={s}\ntbio\tTreccani Biografie\twww.treccani.it/biografie/?q={s}\ntcdb\tThe Trading Card Database\twww.tradingcarddb.com/Search.cfm?q={s}\ntcgp tcgplayer\tTCGPlayer\tshop.tcgplayer.com/productcatalog/product/show?newSearch=false&ProductType=All&IsProductNameExact=false&ProductName={s}\ntchi\tTchibo\twww.tchibo.de/search?query={s}\ntcol\ttodocoleccion\twww.todocoleccion.net/buscador?bu={s}\ntcrf\tThe Cutting Room Floor\ttcrf.net/index.php?search={s}\ntemu\tTemu\twww.temu.com/search_result.html?search_key={s}\ntena\tTennis abstract\twww.tennisabstract.com/cgi-bin/player.cgi?p={s}\ntera\tTera Wiki\ttera.wikia.com/wiki/Special:Search?query={s}\nterp\tBrettTerpstra.com\tbrettterpstra.com/search/?q={s}\ntf2r\tTeam Fortress 2 subreddit\twww.reddit.com/r/tf2/search?q={s}&restrict_sr=on\ntf3d\tFree3d\tfree3d.com/3d-models/{s}\ntfes\tThe Flat Earth Society forum\tforum.tfes.org/index.php?action=search2;search={s}\ntftv\tTeamFortress.tv\twww.teamfortress.tv/search?q={s}\ntgdb\tTheGamesDB\tthegamesdb.net/search/?string={s}&function=Search\nthai\tthai-language.com\twww.thai-language.com/default.aspx?search={s}\nthen\tGoogle Translate (TH-EN)\ttranslate.google.com/#th/en/{s}\nthgw\tTony Hawk Games Wiki\ttonyhawkgames.wikia.com/wiki/Special:Search?search={s}\ntiho\tTiHo-OPAC\topac.tib.uni-hannover.de/DB=5/LNG=DU/SID=40343eab-1/CMD?ACT=SRCHA&IKT=1016&SRT=YOP&TRM={s}\ntiki\tTiki\ttiki.vn/search?q={s}\ntime timestamp\tUnix Timestamp\tunixtimestamp.com/?unixTimestampInput={s}\ntine\tTine\twww.tine.no/sok?q={s}\ntink\tTinkercad\twww.tinkercad.com/search?q={s}\ntiss\ttiss.tuwien.ac.at\ttiss.tuwien.ac.at/adressbuch/adressbuch/suche?suchtext={s}\ntivi\tTivi\twww.tivi.fi/haku/?q={s}\ntkpd toped tokopedia\tTokopedia\twww.tokopedia.com/search?q={s}\ntldp\tThe Linux Documentation Project\twww.google.com/cse?cx=017644269519104757279:gm62gtzaoky&q={s}\ntldr\tTldr\ttldr.inbrowser.app/search?query={s}\ntlfi cnrtl cntrl cnrtld\tCentre national de ressources textuelles et lexicales\twww.cnrtl.fr/definition/{s}\ntlib toolslib\tToolsLib\ttoolslib.net/search/projects/?q={s}\ntlld\tTrainline Live Departures\twww.thetrainline.com/live/departures/{s}\ntlni\tTranslink NI\twww.translink.co.uk/timetables?Name={s}\ntman\tTrello help\thelp.trello.com/search?query={s}\ntmbw\tThis MIght Be a Wiki\ttmbw.net/wiki/Special:Search?search={s}&x=0&y=0\ntmdb themoviedb\tTheMovieDB.org\twww.themoviedb.org/search?query={s}\ntmen\tTransfermarkt.com\twww.transfermarkt.com/schnellsuche/ergebnis/schnellsuche?query={s}\ntmuk trfuk\tTransfermarkt\twww.transfermarkt.co.uk/schnellsuche/ergebnis/schnellsuche?query={s}&x=0&y=0\ntome\tTales of Maj'Eyal\tte4.org/w/index.php?search={s}\ntopl babpl\tBab.la\tpl.bab.la/slownik/angielski-polski/{s}\ntori\tTori\twww.tori.fi/recommerce/forsale/search?q={s}\ntost\tToster\ttoster.ru/search?q={s}\ntrad refreb\tReverso French - English\tdictionary.reverso.net/french-english/{s}\ntrap trapper trapping\tTrapper's Report\twww.trappersreport.com/?q={s}\ntrep timerep timerepublik\tTimerepublik\ttimerepublik.com/?q={s}\ntrip\tTrip Database\twww.tripdatabase.com/search?criteria={s}\ntrpl\tTranslatica\ttranslatica.pl/szukaj/{s}\ntrue\tTruecaller India\twww.truecaller.com/search/in/{s}\nts21\tteeshirt21\tteeshirt21.com/shop/{s}\ntsbb ttbi sinonim tesaurus\tTesaurus Tematis Badan Bahasa Indonesia\ttesaurus.kemendikdasmen.go.id/tematis/lema/{s}\ntsco\tTractor Supply Co\twww.tractorsupply.com/tsc/search/{s}\ntsin\tTreccani Sinonimi e Contrari\twww.treccani.it/sinonimi/?q={s}\ntube\tBitTube\tbit.tube/results?term={s}\ntuda\tTU Darmstadt\twww.tu-darmstadt.de/suche.de.jsp?q={s}\ntuhh\ttuhh.de\twww.tuhh.de/tuhh/suche/suchergebnis.html?cx=013498366615220259019:ljc1ircsxvi&ie=utf8&hl=de&q={s}\ntuts\tTuts+\thub.tutsplus.com/search?utf8=%E2%9C%93&view=grid&search[keywords]={s}\ntvdb\tTheTVDB.com\twww.thetvdb.com/search?query={s}&l=en\ntvnz\tTVNZ OnDemand\twww.tvnz.co.nz/search?q={s}\ntvoc\tTreccani Vocabolario\twww.treccani.it/vocabolario/tag/{s}/\ntvst\tTVShow Time\twww.tvshowtime.com/en/search?q={s}\ntwfy theyworkforyou\tTheyWorkForYou\twww.theyworkforyou.com/search/?q={s}\ntwig\tTwig\ttwig.symfony.com/{s}\ntwlb\tTweak Library\ttweaklibrary.com/?s={s}\ntwrv\tThe Wandering RV\twww.thewanderingrv.com/search/{s}\nuaar\tUAAR\twww.uaar.it/news/?s={s}\nucfl\tUniversity of Central Florida\tsearch.ucf.edu/#?q={s}\nucsc\tUCSC Genome Browser (GRCH38)\tgenome.ucsc.edu/cgi-bin/hgTracks?db=hg38&position={s}\nudev\tUbuntu Developer\tdeveloper.ubuntu.com/en/search/?q={s}\nuesp teswiki elderwiki\tThe Unofficial Elder Scrolls Pages\ten.uesp.net/w/index.php?title=Special%3ASearch&search={s}\nufrj\tUniversidade Federal do Rio de Janeiro\twww.ufrj.br/buscagoogle2.php?q={s}\nuiba\tUiba\tuiba.co/?s={s}\nukgr\tUK Grid Reference\tgridreferencefinder.com/bing.php?gr={s}\nulbh ulbda\tULB TU Darmstadt\thds.hebis.de/ulbda/Search/Results?lookfor={s}&service=catalog\nulta\tUlta\twww.ulta.com/ulta/a/_/Ntt-{s}/Nty-1?Dy=1&ciSelector=searchResults\numan\tUbuntu Manpage\tmanpages.ubuntu.com/cgi-bin/search.py?q={s}\nuncg\tUniversity of North Caroline at Greensboro\tsearch.uncg.edu/search?q={s}&site=default_collection&client=default_frontend&output=xml_no_dtd&proxystylesheet=default_frontend\nunic unicodetable\tUnicode Table\tunicode-table.com/en/search/?q={s}\nunix\tThe Unix Tree\tminnie.tuhs.org/cgi-bin/utree.pl?filesearch={s}&submit=Go\nuoal\tUniversity of Alberta Library\tsearch.library.ualberta.ca/symphony?q={s}\nuoel\tUniversity of Edinburgh Libraries DiscoverEd Catalogue\tdiscovered.ed.ac.uk/discovery/search?query=any,contains,{s}&tab=Everything&search_scope=UoE&vid=44UOE_INST:44UOE_VU2&offset=0\nupkg\tUbuntu Launchpad Package Page\tlaunchpad.net/ubuntu/+source/{s}\nupng\tUniversity of Papua New Guinea\twww.upng.ac.pg/site/component/search/?searchword={s}&searchphrase=all&Itemid=101\nusal\tusal\twww.usal.es/webusal/usal_buscador?query={s}\nused\tMachineseeker.com - Used machinery search engine\twww.machineseeker.com/fy/inserat/inseratliste/index?stichwort={s}&submit=\nusps\tUSPS\ttools.usps.com/go/TrackConfirmAction?qtc_tLabels1={s}\nusyd\tThe University of Sydney\tsydney.edu.au/s/search.html?collection=Usyd&query={s}\nutf8 unicode\tUnicode Character Search\twww.fileformat.info/info/unicode/char/search.htm?q={s}&preview=entity\nutno\tUT.no - Outdoors for all\tut.no/finn?search={s}\nutos\tOpenStore\topen-store.io/?sort=relevance&search={s}\nuvac uvalib\tUniversity of Virginia Library Catalog\tsearch.lib.virginia.edu/search?q=keyword:+{{s}}&pool=uva_library&sort=SortRelevance_desc\nuvic\tThe University of Victoria\twww.uvic.ca/search/q/web.php?q={s}&t=4&p=1&g=true\nuwmc\tUnlimitedworld\tunlimitedworld.de/search/1786851/?q={s}\nvagw\tVagonweb\twww.vagonweb.cz/razeni/razeni.php?jmeno={s}&najit=Suchen\nvani\tVanilla WoW DB\tvanillawowdb.com/?search={s}\nvans\tVans\twww.vans.com/webapp/wcs/stores/servlet/VFSearchDisplay?storeId=10153&catalogId=10703&langId=-1&beginIndex=0&searchSource=Q&sType=SimpleSearch&searchTerm={s}\nvape\twww.vapeoildirect.co.uk\twww.vapeoildirect.co.uk/?s={s}\nvcru\tvc.ru\tvc.ru/search/{s}\nvdnf\tVandale\twww.vandale.nl/opzoeken?pattern={s}&lang=nf\nvemo\tVemo.it forniture alberghiere\twww.vemo.it/cerca.php?prodotto={s}\nverb conjen verbomatic\tconjugator.reverso.net\tconjugator.reverso.net/conjugation-english-verb-{s}.html\nverk verkkis verkkokauppa\tVerkkokauppa.com\twww.verkkokauppa.com/fi/search/?query={s}\nvevo\tVevo\twww.youtube.com/user/VEVO/search?query={s}\nvgpc\tVideo Game Price Charts\twww.pricecharting.com/search-products?type=prices&q={s}&sort=popularity&broad-category=video-games&console-uid=&exclude-variants=false&region-name=all&show-images=true\nvhck\tvictorhckinthefreeworld\tvictorhckinthefreeworld.wordpress.com/?s={s}\nviaf\tVIAF (Virtual Internet Authority File)\tviaf.org/en/viaf/search?field=local%2Cnames&index=VIAF&searchTerms={s}\nvibe\tVibe\tvibe.naver.com/search?query={s}\nvic2\tVictoria 2 Wiki\tvic2.paradoxwikis.com/index.php?search={s}\nvice\tVice\twww.vice.com/en_us/search?q={s}\nvimw\tVim Tips wiki\tvim.wikia.com/wiki/Special:Search?query={s}\nving\tVing\twww.ving.no/websearchresult?q={s}\nviso\tVi @ stackExchange\tvi.stackexchange.com/search?q={s}\nviul\tVancouver Island University Library\tviu.summon.serialssolutions.com/search?s.q={s}\nvivo\tVikia Vortaro\twww.kono.be/cgi-bin/vivo/ViVo.cgi?lingvo=eo&esprimo={s}\nvmkb\tVMware Knowledge Base\tkb.vmware.com/s/global-search/@uri#q={s}\nvndb\tVNDB\tvndb.org/v/all?sq={s}\nvoan\tVoice of America News\twww.voanews.com/s?k={s}&tab=all&pi=1&r=any&pp=10\nvoda\tVodafone.it\twww.vodafone.it/area-utente/appmanager/fai-da-te/Common?_nfpb=true&_pageLabel=P5000626721379247340997&categoryId=&pageNumber=&slideNumber=&defaultView=true&searchQuery={s}\nvoid voidwiki\tVoid GNU/Linux\twiki.voidlinux.org/index.php?search={s}\nvote\tVote\tvote.us.org/search/?q={s}\nvsun\tvancouversun.com\twww.vancouversun.com/search/search.html?q={s}\nvtfc\tVa te faire conjuguer\twww.vatefaireconjuguer.com/search?verb={s}\nvtip\tVirusTotal IP\twww.virustotal.com/gui/ip-address/{s}\nvtmb\tVampire: The Masquerade - Blooslines wiki\tvtmb.wikia.com/wiki/Special:Search?query={s}\nvudu\tVudu\twww.vudu.com/content/movies/search?searchString={s}\nw.br\tWikipedia (BR)\tpt.wikipedia.org/wiki/{s}\nw2fr\tWIKI2 Fr\tfr.wiki2.org/w/index.php?search={s}\nwals alswiki wikials\tAlemannic Wikipedia\tals.wikipedia.org/w/index.php?search={s}\nwang angwiki wikiang\tOld English Wikipedia\tang.wikipedia.org/w/index.php?search={s}\nwapf\tWeston A Price Foundation\twww.westonaprice.org/?s={s}\nwapp\tWhatsApp\tapi.whatsapp.com/send?phone={s}&text=\nwary arywiki wikiary\tMoroccan Arabic Wikipedia\tary.wikipedia.org/w/index.php?search={s}\nwarz arzwiki wikiarz\tEgyptian Arabic Wikipedia\tarz.wikipedia.org/w/index.php?search={s}\nwast astwiki wikiast\tAsturian Wikipedia\tast.wikipedia.org/w/index.php?search={s}\nwave\tWAVE\twave.webaim.org/report#/{s}\nwazb azbwiki wikiazb\tSouth Azerbaijani Wikipedia\tazb.wikipedia.org/w/index.php?search={s}\nwban banwiki wikiban\tBalinese Wikipedia\tban.wikipedia.org/w/index.php?search={s}\nwbar barwiki wikibar\tBavarian Wikipedia\tbar.wikipedia.org/w/index.php?search={s}\nwbcl bclwiki wikibcl\tCentral Bikol Wikipedia\tbcl.wikipedia.org/w/index.php?search={s}\nwbde\tWikibooks De\tde.wikibooks.org/w/index.php?search={s}\nwbgw\tWooledge - Greg's Wiki\tmywiki.wooledge.org/EnglishFrontPage?action=fullsearch&context=180&value={s}&titlesearch=Titles\nwbml\tWikibooks Malayalam\tml.wikibooks.org/wiki/special:search/{s}\nwbmp\tWebmasterparadies.de\twebmasterparadies.de/?s={s}\nwbur\tWBUR\twww.wbur.org/search?q={s}\nwceb cebwiki wikiceb\tCebuano Wikipedia\tceb.wikipedia.org/w/index.php?search={s}\nwckb ckbwiki wikickb\tSorani Kurdish Wikipedia\tckb.wikipedia.org/w/index.php?search={s}\nwcme pyspark\tPySpark documentation\tspark.apache.org/docs/latest/api/python/search.html?q={s}\nwcrh crhwiki wikicrh\tCrimean Tatar Wikipedia\tcrh.wikipedia.org/w/index.php?search={s}\nwdag dagwiki wikidag\tDagbani Wikipedia\tdag.wikipedia.org/w/index.php?search={s}\nwdex\tPokemon Wiki\tes.pokemon.wikia.com/wiki/Especial:Buscar?query={s}\nwdtk\tWhat Do They Know\twww.whatdotheyknow.com/search/{s}/all\nwes1 weslib\tWesleyan Library OneSearch\twesleyan.summon.serialssolutions.com/search?utf8=%E2%9C%93&s.q={s}\nwesu\tWesleyan University\twww.wesleyan.edu/search/search-results.html?q={s}\nweus\tWikipedia Euskaraz (in Basque)\teu.wikipedia.org/wiki/Special:Search?search={s}\nwfde\tWarframe Wiki (DE)\tde.warframe.wikia.com/wiki/Spezial:Suche?search={s}\nwgbh\tWGBH News\twgbhnews.org/search/google/{s}\nwguc gucwiki wikiguc\tWayuu Wikipedia\tguc.wikipedia.org/w/index.php?search={s}\nwhde\tWikihow DE\tde.wikihow.com/wikiHowTo?search={s}:\nwhfr\twikiHow France\tfr.wikihow.com/wikiHowTo?search={s}\nwhif hifwiki wikihif\tFiji Hindi Wikipedia\thif.wikipedia.org/w/index.php?search={s}\nwhip wordhippo\tWordhippo\twww.wordhippo.com/what-is/another-word-for/{s}.html\nwhlp whirlpool\tWhirlpool Forums\tforums.whirlpool.net.au/forum/?action=search&q={s}\nwhnl\twikiHow Dutch\tnl.wikihow.com/wikiHowTo?search={s}\nwiby\tWiby\twiby.me/?q={s}\nwiht hosting whohosts\tWhoIsHostingThis\twww.whoishostingthis.com/?q={s}\nwikt wten wtla wikten wiktionary\tWiktionary Search\ten.wiktionary.org/wiki/Special:Search?search={s}&go=Define\nwimp\twimp.com\twww.wimp.com/search/{s}\nwinc\tWikimedia Incubator\tincubator.wikimedia.org/w/index.php?title=Special:Search&search={s}\nwind\tWind\twww.wind.gr/search?_dyncharset=utf-8&Dy=1&Ntt={s}\nwine\tWine AppDB\twinehq.org/search?q={s}\nwion\tWION\twww.wionews.com/search?q={s}\nwire\tThe Wire\twww.thewire.co.uk/search/?q={s}\nwish\tWish\twww.wish.com/search/{s}\nwjec\tWJEC\twww.wjec.co.uk/search/pf_search.php?q={s}\nwkaa kaawiki wikikaa\tKarakalpak Wikipedia\tkaa.wikipedia.org/w/index.php?search={s}\nwkan\tWikisage nl\tnl.wikisage.org/w/index.php?search={s}&title=Speciaal:Zoeken&go=OK\nwkit\tWiktionary (Italian)\tit.wiktionary.org/w/index.php?search={s}\nwlde\tTV Wunschliste\twww.wunschliste.de/suche/{s}\nwlfr\tWikiloc French\tfr.wikiloc.com/wikiloc/find.do?q={s}\nwlhb willhaben\tWillhaben\twww.willhaben.at/iad/kaufen-und-verkaufen/marktplatz?keyword={s}&x=0&y=0\nwlmo lmowiki wikilmo\tLombard Wikipedia\tlmo.wikipedia.org/w/index.php?search={s}\nwmai maiwiki wikimai\tMaithili Wikipedia\tmai.wikipedia.org/w/index.php?search={s}\nwmcc\tWikimedia Commons Category\tcommons.wikimedia.org/w/index.php?search={s}&ns14=1\nwmde\tWikipedia Deutsch Mobile\tde.m.wikipedia.org/w/index.php?search={s}\nwmfr\tWikipedia French mobile\tfr.m.wikipedia.org/w/index.php?search={s}\nwmid\tWebMoney Transfer\tpassport.webmoney.ru/asp/CertView.asp?wmid={s}\nwmin minwiki wikimin\tMinangkabau Wikipedia\tmin.wikipedia.org/w/index.php?search={s}\nwmse\tMathematica Stack Exchange\tmathematica.stackexchange.com/search?q={s}\nwmsr\tWikipedia Mobile (Serbia)\tsr.m.wikipedia.org/wiki/{s}\nwmwl mwlwiki wikimwl\tMirandese Wikipedia\tmwl.wikipedia.org/w/index.php?search={s}\nwmzn mznwiki wikimzn\tMazanderani Wikipedia\tmzn.wikipedia.org/w/index.php?search={s}\nwnds ndswiki wikinds\tLow German Wikipedia\tnds.wikipedia.org/w/index.php?search={s}\nwnyc\tWNYC\twww.wnyc.org/search/?q={s}\nwobs arcanum\tWords of Brandon (WoBs)\twob.coppermind.net/adv_search/?query={s}\nwolw\tWest of Loathing Wiki\twestofloathing.gamepedia.com/index.php?search={s}\nwood\tThe Wood Database\twww.wood-database.com/?s={s}\nwook\tWook\twww.wook.pt/pesquisa/{s}\nworm\tWormbase\twww.wormbase.org/species/c_elegans/gene/{s}\nwort\tWort suchen\twww.wort-suchen.de/kreuzwortraetsel-hilfe/loesungen/{s}/\nwosc\tWeb of Science\tgateway.webofknowledge.com/gateway/Gateway.cgi?GWVersion=2&SrcApp=WEB&SrcAuth=ProQuest&DestApp=UA&DestLinkType=GeneralSearchSummary&topic={s}\nwowh wowhead\tWowHead\twww.wowhead.com/search?q={s}\nwpfr\tWikipedia (FR)\tfr.wikipedia.org/wiki/{s}\nwpms pmswiki wikipms\tPiedmontese Wikipedia\tpms.wikipedia.org/w/index.php?search={s}\nwpnb pnbwiki wikipnb\tWestern Punjabi Wikipedia\tpnb.wikipedia.org/w/index.php?search={s}\nwppl\tWirtualn Polska\tszukaj.wp.pl/szukaj.html?q={s}\nwpse\tWordPress StackExchange\twordpress.stackexchange.com/search?q={s}\nwptf wpts wptfyi\twpt.fyi\twpt.fyi/results/?q={s}\nwqde\tWikiquote German\tde.wikiquote.org/w/index.php?search={s}&title=Spezial:Suche\nwqit\tWikiQuote Italian\tit.wikiquote.org/?q={s}:\nwref wenfr wrenfr\tWordreference (en-fr)\twww.wordreference.com/enfr/{s}\nwrei wrenit\tWord Reference EN-IT\twww.wordreference.com/enit/{s}\nwrep wrpten\tWord Reference English to Portuguese\twww.wordreference.com/pten/{s}\nwrfe wfren wrfren\tWordreference (fren)\twww.wordreference.com/fren/{s}\nwrie writen writes\tWord Reference IT-EN\twww.wordreference.com/iten/{s}\nwrit\tWordReference (IT definition)\twww.wordreference.com/definizione/{s}\nwrpe wrenpt\tWordReference (enpt)\twww.wordreference.com/enpt/{s}\nwrro\tWhite Rose Research Online\teprints.whiterose.ac.uk/cgi/search/simple?full={s}&_action_search=Search&_order=bytitle&basic_srchtype=ALL&_satisfyall=ALL\nwrse\tWordreference (en-es)\twww.wordreference.com/enes/{s}\nwrsf wresfr\tWordReference (esfr)\twww.wordreference.com/esfr/{s}\nwrss essin wressin sinonimo\tWord Reference Sinonimos\twww.wordreference.com/sinonimos/{s}\nwrue ruewiki wikirue\tRusyn Wikipedia\true.wikipedia.org/w/index.php?search={s}\nwrze\tWordReference (zh-en)\twww.wordreference.com/zhen/{s}\nwsah sahwiki wikisah\tYakut Wikipedia\tsah.wikipedia.org/w/index.php?search={s}\nwsat satwiki wikisat\tSantali Wikipedia\tsat.wikipedia.org/w/index.php?search={s}\nwscn scnwiki wikiscn\tSicilian Wikipedia\tscn.wikipedia.org/w/index.php?search={s}\nwsco scowiki wikisco\tScots Wikipedia\tsco.wikipedia.org/w/index.php?search={s}\nwsde\tWikisource Deutsch\tde.wikisource.org/w/index.php?search={s}\nwsem\tWesley Theological Seminary\twww.wesleyseminary.edu/?s={s}\nwsgf\tWidescreen Gaming Forum\twww.wsgf.org/mgl?title_op=contains&game_name={s}\nwsws\tWord Socialist Web Site\twww.wsws.org/en/search.html?sectionId=&maxResults=100&phrase={s}&submit=Search\nwszh\tWikisource (ZH)\tzh.wikisource.org/wiki/Special:Search?search={s}\nwszl szlwiki wikiszl\tSilesian Wikipedia\tszl.wikipedia.org/w/index.php?search={s}\nwtbr\tWiktkionary e brezhoneg\tbr.wiktionary.org/wiki/{s}\nwtca\tWiktionary Catalan\tca.wiktionary.org/wiki/{s}\nwtcz\tWiktionary (Czech)\tcs.wiktionary.org/wiki/{s}\nwtde wktde\tWiktionary German\tde.wiktionary.org/w/index.php?search={s}\nwtel\tWiktionary (Greek)\tel.wiktionary.org/wiki/{s}\nwteo wikteo\tVikivortaro\teo.wiktionary.org/w/index.php?search={s}\nwtes wiktes\tWikcionario\tes.wiktionary.org/w/index.php?search={s}\nwtfi\tWiktionary (Finnish)\tfi.wiktionary.org/w/index.php?search={s}&title=Toiminnot:Haku\nwtit wiktit\tWikizionario\tit.wiktionary.org/w/index.php?search={s}&title=Speciale:Ricerca\nwtja wiktja\tWiktionary (Japan)\tja.wiktionary.org/wiki/{s}\nwtnl\tWikiWoordenboek\tnl.wiktionary.org/w/index.php?search={s}\nwtno\tWiktionary (Norwegian)\tno.wiktionary.org/wiki/index.php?title=Special:Search&search={s}\nwtpl\tWiktionary (PL)\tpl.wiktionary.org/w/index.php?search={s}\nwtro\tWiktionary (RO)\tro.wiktionary.org/wiki/{s}\nwtru\tru.wiktionary.org\tru.wiktionary.org/wiki/Special:Search?search={s}&go=Go\nwttr wttr.in\twttr.in\twttr.in/{s}\nwtzh\tWiktionary (Chinese)\tzh.wiktionary.org/w/index.php?search={s}\nwurm\tWurmpedia\twurmpedia.com/index.php?search={s}&fulltext=Search&title=Special:Search\nwvde\tWikivoyage Deutsch\tde.wikivoyage.org/w/index.php?search={s}\nwvec vecwiki wikivec\tVenetian Wikipedia\tvec.wikipedia.org/w/index.php?search={s}\nwven wikivoyageen\tWikivoyage (English)\ten.wikivoyage.org/w/index.php?search={s}&title=Special:Search&go=Go\nwvit\tWikivoyage Italiano\tit.wikivoyage.org/w/index.php?search={s}\nwvnl\tWikivoyage Nederlands\tnl.wikivoyage.org/w/index.php?search={s}\nwvru\tWikivoyage Russian\tru.wikivoyage.org/w/index.php?search={s}\nwvsv\tWikivoyage Svenska\tsv.wikivoyage.org/w/index.php?search={s}\nwwar warwiki wikiwar\tWaray Wikipedia\twar.wikipedia.org/w/index.php?search={s}\nwwbw\tWoodwindsBrasswinds\twww.wwbw.com/Search/Default.aspx?src={s}\nwwdc\tASCIIwwdc\tasciiwwdc.com/search?q={s}\nwwde\tWikiwand in Deutsch\twww.wikiwand.com/de/{s}\nwwfr\tWikiwand\twww.wikiwand.com/fr/{s}\nwwnl\tWikiWand in Dutch\twww.wikiwand.com/nl/{s}\nwwuu wikiwuu wuuwiki\tWu Wikipedia\twuu.wikipedia.org/w/index.php?search={s}\nwwzh\tWikiWand in Chinese\twww.wikiwand.com/zh/{s}\nwxmp\tsearch wechat miniprogram documents\tdevelopers.weixin.qq.com/doc/search.html?query={s}\nwynn\tWynncraft Wiki\twynncraft.wiki.gg/index.php?search={s}\nwzgh wikizgh zghwiki\tMoroccan Amazigh Wikipedia\tzgh.wikipedia.org/w/index.php?search={s}\nxbox\tXbox\twww.xbox.com/en-GB/Search?q={s}#All\nxbps\tVoid Packages\tgithub.com/void-linux/void-packages/search?q[]=filename:template+path:/srcpkgs&q[]={s}&s=indexed\nxgau\tRobert Christgau\twww.robertchristgau.com/get_artist.php?name={s}\nxing\tXing.de\twww.xing.com/app/search?op=combined;keywords={s}\nxiny lxiny learnxiny\tLearn X in Y minutes\tlearnxinyminutes.com/docs/{s}/\nxkom\tx-kom.pl\twww.x-kom.pl/szukaj?q={s}\nxorp\tXorp Blog\tblog.xorp.hu/?s={s}\nxref crossref\tcrossref\tsearch.crossref.org/?q={s}\nyad2\tYad2- Search Second hand items (Hebrew)\twww.yad2.co.il/products/all?info={s}\nyajp\tYahoo! Auctions Japan\tauctions.search.yahoo.co.jp/search?p={s}\nyarn yarnpkg\tYarn\tyarnpkg.com/en/packages?q={s}\nyatr\tYandex Turkey\twww.yandex.com.tr/search/?text={s}\nyatu\tYouTube Belgium\twww.youtube.be/results?search_query={s}\nyelp\tYelp\twww.yelp.com/search?find_desc={s}&ns=1&rpp=10&find_loc=\nyjtv\tYahoo! Japan TV\ttv.yahoo.co.jp/search/?q={s}\nymgn\tYoumagine\twww.youmagine.com/search/designs?search={s}\nynfr\tYahoo news france\tfr.news.search.yahoo.com/search?p={s}\nyopi\tYopi Tests und Preise\twww.yopi.de/search?search_str={s}\nyout\tyout.com\tyout.com/search?terms={s}\nyt24 ytday\tYouTube (past day)\twww.youtube.com/results?search_query={s}&sp=EgIIAg==\nytcc\tYouTube (Creative Commons)\twww.youtube.com/results?search_query={s}&sp=EgIwAQ==\nytch\tYouTube CH\twww.youtube.ch/results?search_query={s}\nytcv\tYouTube Channel Videos\twww.youtube.com/user/{s}/videos\nytde\tYouTube (DE)\twww.youtube.com/results?search_query={s}&gl=DE&hl=de\nytes\tYouTube Spain\twww.youtube.es/results?search_query={s}\nytfr\tYouTube France\twww.youtube.fr/results?search_query={s}\nytmx\tYouTube Mexico\twww.youtube.mx/results?search_query={s}\nytus\tYouTube United States\twww.youtube.com/results?search_query={s}&gl=US\nz100\tZ100\twww.z100.com/main.html/?q={s}\nzara\tZara\twww.zara.com/webapp/wcs/stores/servlet/ItxSolrSearchingDataCmd?storeId=10701&langId=-5&searchTerm={s}\nzeit\tZeit Online\twww.zeit.de/suche/index?q={s}\nzeno\tzeno.org\twww.zeno.org/Zeno/0/Suche?q={s}&k=Bibliothek\nzero\tZero\twww.zero.eu/?s={s}\nzmp3\tZING MP3\tmp3.zing.vn/tim-kiem/bai-hat.html?q={s}\nzoho\tZoho\tsearch.zoho.com/searchresult?query={s}&search_type=all&index_key=-1&embed=false\nzoom zoombr\tZoom\twww.zoom.com.br/search?q={s}\nzumi\tMapy Zumi\twww.zumi.pl/{s},namapie.html\nzvab\tZVAB\twww.zvab.com/basicSearch.do?anyWords={s}\nzvon\tZVON.org\tzvon.org/comp/m/{s}.html\n01net\t01net\twww.01net.com/recherche/recherche.php?searchstring={s}&chaine=home\n02faq\tBMW 2002 FAQ\twww.bmw2002faq.com/search/?q={s}\n15min\t15min naujienos\twww.15min.lt/paieska?q={s}\n1und1\t1und1\twww.1und1.de/suche?query={s}\n4chfa\t4chan fashion board\tboards.4chan.org/fa/catalog#s={s}\n4chmu\t4chan music board\tboards.4chan.org/mu/catalog#s={s}\n5mods\tGTA 5 Mods\twww.gta5-mods.com/search/{s}\n95mac\t9to5Mac\t9to5mac.com/?s={s}\nab-er\tAbbyy Dictionary En-Ru\twww.lingvolive.com/en/translate/en-ru/{s}\nabbuc\tAbbuc e.V.\twww.abbuc.de/component/search/?searchword={s}\nabcam\tAbcam\twww.abcam.com/products?keywords={s}\nabcau\tABC Australia\tsearch.abc.net.au/s/search.html?query={s}&collection=abcall_meta&form=simple\nabcya\tabcya\twww.abcya.com/search/?term={s}&type=all\nabeuk\tabebooks uk\twww.abebooks.co.uk/servlet/SearchResults?kn={s}\nabyss\tWallpaper Abyss\twall.alphacoders.com/search.php?search={s}\nacfun\tAcFun\twww.acfun.cn/search/?#query={s}\nackuc\tAmar Chitra Katha Complete Collection\twww.amarchitrakatha.com/us/catalogsearch/result/?cat=0&q={s}\nacmdl\tACM Digital Library\tdl.acm.org/results.cfm?query={s}\nadobe\tAdobe\twww.adobe.com/cfusion/search/index.cfm?loc=en_us&term={s}\nadvfn\tADVFN UK\tuk.advfn.com/p.php?pid=qkquote&symbol={s}\naeiou\tAustria Forum\taustria-forum.org/Search.jsp?category=Austria-Forum&sname=name,suchbegriff&query={s}+&searchType=default&useShortcuts=y&useSynonyms=n&doFuzzy=y&minResults=15\naemet\tAEMET\twww.aemet.es/es/buscador?modo=and&orden=n&tipo=sta&str={s}\nafpls\tAtlanta-Fulton Public Library System\tafpl.ent.sirsi.net/client/default/search/results?qu={s}&te=ILS\nagame\tAgame\twww.agame.com/search?searchTerm={s}\nagoga arturogoga\tarturogoga\tblog.arturogoga.com/?s={s}\nahmia\tAhmia.fi\tahmia.fi/search/?q={s}\naiden\tAiden Promotions\taidenpromotions.com/blog/?s=phones{s}\naifit\tArlington Industries\twww.aifittings.com/searchResults?q={s}\naihit\taihit\twww.aihitdata.com/search/companies?i={s}\nairmo\tAir Mozilla\tair.mozilla.org/search/?q={s}\nalaus\tAtlas of Living Australia\tbie.ala.org.au/search?q={s}\nalbum albums\tAllMusic Albums\twww.allmusic.com/search/albums/{s}\nalert\tBiznesAlert\tbiznesalert.pl/?s={s}\nalexa\tAlexa\talexa.com/search?q={s}\nalobg\talo.bg\twww.alo.bg/searchq/?q={s}\naltex\tAltex\taltex.ro/cauta/?q={s}\naltro\tAltroconsumo\twww.altroconsumo.it/Serp/ShowResults?keyword={s}\namanz\tAmanz\tamanz.my/?s={s}\namegy\tAmegy Bank Careers\tcareers.amegybank.com/search-results?keywords={s}\namguy angry\tAngry Metal Guy\twww.angrymetalguy.com/?s={s}\namvid\tAmazon Instant Video\twww.amazon.com/s/url=search-alias=instant-video&field-keywords={s}\namway\tAmway.com\twww.amway.com/Shop/Search/SearchResults.aspx?searchkeyword={s}\nan101\tAnarchy101\tanarchy101.org/search?q={s}\nandar\tAndroid Arsenal\tandroid-arsenal.com/search?q={s}\nandce\tAndroid Central\twww.androidcentral.com/search/{s}\nandev android\tAndroid Developers\tdeveloper.android.com/s/results/?q={s}\nanidb anime\tAniDB\tanidb.net/perl-bin/animedb.pl?show=animelist&adb.search={s}\nanlaf\tApertium (Dutch to Afrikaans)\twww.apertium.org/index.eng.html?dir=nld-afr&q={s}\nannie\tApp Annie\twww.appannie.com/search/?q={s}\naoe2r\tAOE 2 Reddit Page\twww.reddit.com/r/aoe2/search?q={s}&restrict_sr=1\napinc\tActivision Careers\tcareers.activision.com/search-results?keywords={s}\naplib\tAustin Public Library\taustin.bibliocommons.com/v2/search?query={s}&searchType=smart\napmex\tAPMEX\twww.apmex.com/search?q={s}\napnic\tAPNIC Whois\twq.apnic.net/static/search.html?query={s}\nappdb winehq\tWineHQ AppDB\twww.winehq.org/search?q={s}\nappex\tSalesforce.com AppExchange\tappexchange.salesforce.com/results?keywords={s}\napple\tApple\twww.apple.com/search/{s}\nappnr\tappnr\tappnr.com/search/{s}\napril\tApril\twww.april.org/search/node/{s}\napvde amvidde\tAmazon.de Instant Video\twww.amazon.de/s?k={s}&i=instant-video\naqicn\tReal-time Air Quality Index (AQI)\taqicn.org/city/{s}\nar-ar almaanyar\talmaany\twww.almaany.com/ar/dict/ar-ar/{s}\nar-en\tAlmaany English-Arabic\twww.almaany.com/ar/dict/ar-en/{s}\nar2en\tGoogle Translate (Arabic to English)\ttranslate.google.com/#ar/en/{s}\narena\tAre.na\twww.are.na/search/{s}\nargos\tArgos UK\twww.argos.co.uk/search/{s}\nargot sslang spanslang\tSpeaking Latino\twww.speakinglatino.com/?s={s}&advanced=0&search_type=&posts_country=&posts_category=&words_country=&words_category=&words_letter=CHOOSE+A+STARTING+LETTER&all_country=&all_letter=CHOOSE+A+STARTING+LETTER\narrow\tArrow Electronics\twww.arrow.com/en/products/search?q={s}\narsuk arstechnicauk\tArs Technica UK\tarstechnica.co.uk/search/?query={s}\naruba\tAruba Airheads Community\tcommunity.arubanetworks.com/t5/forums/searchpage/tab/message?q={s}\nasana\tAsana\tapp.asana.com/0/search/{s}\nasics\tasics\twww.asics.com/us/en-us/search?text={s}\naskf5\tAskF5 (my.f5.com)\tmy.f5.com/manage/s/global-search/@uri#q={s}&aq=@f5_archived\naskvg\tAskVG\twww.askvg.com/?s={s}\natlas toratlas\tAtlas\tatlas.torproject.org/#search/{s}\naukro\tAukro\taukro.cz/listing.php/search?string={s}\nauone\tau one Web Portal\tsearch.auone.jp/?q={s}\nautos\tAutocosmos\twww.autocosmos.com.mx/search?q={s}\navgkb\tAVG Knowledge Base\tkb.avg.com/pkb_Home?q={s}\naware\tflightaware\tflightaware.com/live/airport/{s}\nawiki\tAugsburgwiki\twww.augsburgwiki.de/index.php/AugsburgWiki/Suchergebnisse?q={s}\nawimg\tYahoo Images\timages.search.yahoo.com/search/images;_ylt=A0PDoS1.milPyVkAh7OJzbkF?p={s}&fr=alltheweb&ei=utf-8&n=30&x=wrt&y=Search\nazure\tAzure Documentation\tazure.microsoft.com/en-us/search/?q={s}\nbabcs\tbab.la English-Czech dictionary\ten.bab.la/dictionary/english-czech/{s}\nbabel\tBab.la NL\tnl.bab.la/woordenboek/nederlands-engels/{s}\nbabsv\tbab.la\tsv.bab.la/lexikon/engelsk-svensk/{s}\nbacon\tOracle of Bacon\toracleofbacon.org/cgi-bin/movielinks?a=Kevin+Bacon&b={s}\nbaidu\tBaidu\twww.baidu.com/s?wd={s}&cl=3\nbandq\tB&Q\twww.diy.com/search?Ntt={s}\nbazar\tCafeBazaar\tcafebazaar.ir/search/?l=&q={s}\nbazel\tbazel documentation\tdocs.bazel.build/search.html?q={s}\nbbart breitbart\tBreitbart\twww.breitbart.com/search/?s={s}\nbbcgf\tBBC Good Food\twww.bbcgoodfood.com/search/recipes?q={s}\nbbdev\tBlackBerry Developer\tdeveloper.blackberry.com/native/search/?search={s}&searchaction=Search\nbbqpb\tBBQ Pit Boys\tbbqpitboys.com/?s={s}&post_type=post\nbbref baseball\tBaseball Reference\twww.baseball-reference.com/search/search.fcgi?hint=&search={s}\nbbsfr\tBBS Consultant\twww.bbs-consultant.net/search/node/{s}\nbcmoe because\tbecause.moe\tbecause.moe/?q={s}\nbctag\tBandcamp tags\tbandcamp.com/discover/{s}\nbdica\tBoa Dica\twww.boadica.com.br/busca-resultado?q={s}\nbecho\tBournemouth Echo\twww.bournemouthecho.co.uk/search/?search={s}\nben10\tBen 10 Wiki\tben10.wikia.com/wiki/Special:Search?query={s}\nbeoes\tBeolingus De-es\tdict.tu-chemnitz.de/dings.cgi?service=dees&query={s}\nbeopt\tBeolingus De-pt\tdict.tu-chemnitz.de/dings.cgi?service=dept&query={s}\nbesch\tBescherelle\tconjugueur.bescherelle.com/ConjugueurWeb/index.jsf?term={s}\nbever\tBever\twww.bever.nl/lister.html?q={s}\nbevmo\tBevMo\tbevmo.com/search?q={s}\nbevvy\tBevvy\tbevvy.co/search?q={s}\nbgggm\tna\tboardgamegeek.com/geekmarket/search?q={s}\nbgpuk boardgameprices\tBoardGamePrices\tboardgameprices.co.uk/item/search?search={s}\nbhive\tbeehive.org\twww.beehive.org/?s={s}\nbiben\tBibleStudyTools Encyclopedias\twww.biblestudytools.com/search/?s=references&q={s}&rc=ENC&rc2=\nbisbn\tBookPrice\tbookprice.co/isbn/{s}\nbitly\tBitly\tbitly.com/?url={s}\nbivol\tbivol.bg\tbivol.bg/?s={s}\nbkref bballref basketballreference\tBasketball Reference\twww.basketball-reference.com/search/search.fcgi?search={s}\nbland\tBland.is\tbland.is/classified/default.aspx?q={s}\nblaze\tThe Blaze\twww.theblaze.com/?s={s}\nbleep\tBleep\tbleep.com/search/query?q={s}\nbmjbp\tBMJ Best Practice\tbestpractice.bmj.com/search?q={s}\nbnews\tBing News\twww.bing.com/news/search?q={s}\nbogle\tBogleheads Wiki\twww.bogleheads.org/w/index.php?search={s}\nbokus\tBokus\twww.bokus.com/cgi-bin/product_search.cgi?ac_used=no&search_word={s}\nbolha\tBolha\twww.bolha.com/iskanje?q={s}\nbolor\tbolor-toli\twww.bolor-toli.com/dictionary/word?search={s}\nbooko\tBooko\tbooko.com.au/books/search?q={s}\nbooks amzbks\tAmazon Books\twww.amazon.com/s?k={s}&i=stripbooks\nboto3\tBoto 3 Docs\tboto3.readthedocs.io/en/latest/search.html?q={s}&check_keywords=yes&area=default\nbower\tbower\tlibraries.io/search?q={s}&platforms=Bower&sort=rank&sort=rank\nbpost\tBPost\ttrack.bpost.be/btr/web/#/search?itemCode={s}\nbrack\tBrack\twww.brack.ch/search?active_search=true&query={s}\nbrave\tBrave Search\tsearch.brave.com/search?q={s}\nbrewc\tHomebrew Cask\tformulae.brew.sh/cask/{s}\nbrewf\tHomebrew Formula\tformulae.brew.sh/formula/{s}\nbrook\tBrookings Institution\twww.brookings.edu/search/?s={s}\nbrown brownlib\tBrown University Library\tbruknow.library.brown.edu/discovery/search?query=any,contains,{s}&tab=Everything&search_scope=MyInst_and_CI&vid=01BU_INST:BROWN&offset=0\nbstar\tBiostars\twww.biostars.org/local/search/page/?q={s}\nbtabs\tUltimateGuitar.com\twww.ultimate-guitar.com/search.php?s={s}&w=songs\nbtrfs\tBtrfs wiki\tbtrfs.wiki.kernel.org/index.php?title=Special:Search&search={s}\nbuch7\tBuch7\twww.buch7.de/store/simple_search_results?utf8=%E2%9C%93&navkat=&search={s}&commit.x=0&commit.y=0\nbuffy\tBuffyverse Wiki\tbuffy.wikia.com/wiki/Special:Search?search={s}&go=Go\nbuien\tBuienalarm\twww.buienalarm.nl/location/{s}\nbuild\tBuild.com\twww.build.com/index.cfm?page=search:browse&term={s}\nbuilt builtwith\tBuiltWith\tbuiltwith.com/?{s}\nburst\tShopify Photos\twww.shopify.com/stock-photos/photos/search?q={s}\nbuyee\tbuyee\tbuyee.jp/item/search?query={s}\nbyond\tByond\twww.byond.com/games/?text={s}\nbztch\tyadda.icm.edu\tyadda.icm.edu.pl/baztech/search/page.action?q=sc.general*c_0all_0eq.{s}*l_0&qt=SEARCH\nc1024\tDem Commander1024 sein Blog\twww.commander1024.de/wordpress/?s={s}\ncairn\tCairn\twww.cairn.info/resultats_recherche.php?searchTerm={s}\ncake2 cake2book\tCakephp 2 Book\tbook.cakephp.org/2.0/en/search.html?q={s}\ncampl\tCambridge PL\tdictionary.cambridge.org/dictionary/english-polish/{s}\ncamtw\tCambridge Traditional Chinese\tdictionary.cambridge.org/dictionary/english-chinese-traditional/{s}\ncanon\tCanon USA\twww.usa.canon.com/internet/portal/us/home/searchresults?query={s}&searchTab=products\ncanoo\tcanoonet\twww.canoonet.eu/services/Controller?input={s}\ncanto\tCC-Canto - A Cantonese Dictionary\tcantonese.org/search.php?q={s}\ncargo crates\tCargo\tcrates.io/search?q={s}\ncbase\tComputerBase\twww.computerbase.de/suche/?q={s}\ncblue coolblue coolbluenl\tCoolblue\twww.coolblue.nl/zoeken?query={s}\ncccca\tCamelCamelCamel (Canada)\tca.camelcamelcamel.com/search?sq={s}\ncccde camelde\tCamelCamelCamel (German)\tde.camelcamelcamel.com/search?sq={s}\ncccuk\tCamelcamelcamel\tuk.camelcamelcamel.com/search?sq={s}\nccook\tCyberCook\twww.cybercook.com.br/receitas/{s}\ncdeen\tCollins Dictionary (English German)\twww.collinsdictionary.com/spellcheck/english-german?q={s}\ncdict\tChinese-English Dictionary/Calculator\tcdict.net/?q={s}\ncdnjs\tcdnjs\tcdnjs.com/#q={s}\ncdown\tCurrently Down\tcurrentlydown.com/{s}\ncdwca\tCDW.ca\twww.cdw.ca/shop/search/result.aspx?key={s}}&wclsscat=&b=&p=&ctlgfilter=&searchscope=all&sr=1\nceneo\tCeneo\twww.ceneo.pl/;szukaj-{s}\ncenes\tCollins Dictionary (English - Spanish)\twww.collinsdictionary.com/dictionary/english-spanish/{s}\ncenfr\tCollins French Dictionary (to French)\twww.collinsdictionary.com/dictionary/english-french/{s}\ncfren\tCollins French Dictionary (to English)\twww.collinsdictionary.com/dictionary/french-english/{s}\nchapo\tr/ChapoTrapHouse\twww.reddit.com/r/ChapoTrapHouse/search?q={s}&restrict_sr=1\nchart helmh\tHelm Charts\thub.helm.sh/charts?q={s}\ncheat devhints\tDevhints\tdevhints.io/?q={s}\nchegg\tChegg\twww.chegg.com/search/{s}\nchess\tChess.com\twww.chess.com/topic/{s}\nchewy\tchewy.com\twww.chewy.com/s?dept=all&query={s}\nchief\tChief Delphi\twww.chiefdelphi.com/search?expanded=true&q={s}\nchlib\tChalmers Library\tchalmers.summon.serialssolutions.com/en/search?ho=t&q={s}\nchmod\tChmod Calculator\tchmodcommand.com/chmod-{s}/\nchoco cinst chocolatey\tChocolatey\tchocolatey.org/packages?q={s}\nchtsh\tcheat.sh\tcheat.sh/{s}\nchuck\tChuck Wiki\tchuck-nbc.wikia.com/wiki/Special:Search?search={s}\nchzzk\tCHZZK\tchzzk.naver.com/search?query={s}\ncinta\tLirikcinta.com\twww.lirikcinta.com/result/?q={s}\ncisco\tCisco\tsearch.cisco.com/search?query={s}\nclark\tClark Howard\tclark.com/search/?q={s}\nclien\tClien\twww.clien.net/service/search?q={s}\ncliki\tCliki\tcliki.net/site/search?query={s}\nclker\tClker\twww.clker.com/search/{s}\ncmake\tCMake documentation\tcmake.org/cmake/help/latest/search.html?q={s}&check_keywords=yes&area=default\ncmpeu\tcompare.eu\tcompare.eu/?fs={s}\ncmssw\tCMSSW Software Cross-Reference\tcmssdt.cern.ch/lxr/search?_filestring=&_string={s}\ncndic\tNaver Chinese Dictionary\tcndic.naver.com/search/all?q={s}\ncnplx\tCineplex\twww.cineplex.com/search-2015?search-query={s}\ncntrp\tCounterpunch\twww.counterpunch.org/search-results/?q={s}\ncodat\tCoda Template\tcoda.io/templates/productivity?search={s}\ncodex\tWordPress Codex\tcodex.wordpress.org/?search={s}\ncoins\tLondon Coins\twww.londoncoins.co.uk/?page=Pastresults&searchterm={s}&searchtype=1\ncoles\tColes\tshop.coles.com.au/a/a-national/everything/search/{s}?pageNumber=1\ncomfy\tComfy\tcomfy.ua/catalogsearch/result?q={s}\ncomix\tComixology\twww.comixology.com/search?search={s}\nconda anaconda\tAnaconda Cloud\tanaconda.org/search?q={s}\nconfi\tEl Confidencial\twww.elconfidencial.com/buscar/2-6-1-3/0/1/10/desc/{s}/\ncopac libraryhub\tLibrary Hub Discover\tdiscover.libraryhub.jisc.ac.uk/search?q={s}\ncoptr\tCommunity Owned digital Preservation Tool Registry (COPTR)\tcoptr.digipres.org/index.php?search={s}\ncouch\tCouchsurfing\twww.couchsurfing.org/?q={s}\ncoveo\tCoveo\twww.coveo.com/en/search#q={s}\ncovot\tCovot Dictionary\twww.covot.net/dictionary?search={s}\ncpost\tCzech post\twww.postaonline.cz/trackandtrace/-/zasilka/cislo?parcelNumbers={s}\ncppde\tcppreference\tde.cppreference.com/mwiki/index.php?title=Spezial:Suche&search={s}\ncproj\tCode Project\twww.codeproject.com/search.aspx?q={s}\ncptdb\tCanadian Public Transit Discussion Board\tcptdb.ca/search/?q={s}&quick=1\ncpten\tCollins Dictionary (Portuguese - English)\twww.collinsdictionary.com/dictionary/portuguese-english/{s}\ncrate\tcrate.io\tcrate.io/docs/stable/search.html?check_keywords=yes&area=default&q={s}\ncrawl\tCrawlWiki\tcrawl.chaosforge.org/index.php?title=Special:Search&search={s}&go=Go\ncrbug crissue\tChromium Issues\tissues.chromium.org/issues?q={s}\ncrcom\tCloudRetails\twww.cloudretails.com/search?q={s}\ncrdoc\tCrystal Language\tcrystal-lang.org/docs/?q={s}\ncrush\tcrushwineco.com\twww.crushwineco.com/catalogsearch/result/?q={s}\ncsbno\tConsorzio Sistema Bibliotecario Nord Ovest\twebopac.csbno.net/opac/search/lst?q={s}\ncspan\tC-SPAN\twww.c-span.org/search/basic/?query={s}\ncspen\tCollins Dictionary (Spanish English)\twww.collinsdictionary.com/dictionary/spanish-english/{s}\ncsurf\tCouchsurfing.org\twww.couchsurfing.com/?q={s}\nctgov\tClinicalTrials.gov\tclinicaltrials.gov/ct2/results?term={s}\nculib\tCornell Library Catalog\tnewcatalog.library.cornell.edu/catalog?q={s}\ncuria\tInfoCuria\tcuria.europa.eu/juris/liste.jsf?&num={s}\ncurse\tWoW Curseforge\twww.curseforge.com/wow/addons/search?search={s}\ncyber\tCyberscoop\twww.cyberscoop.com/?s={s}\ncyg64\tCygwin Package Search\tcygwin.com/cgi-bin2/package-grep.cgi?grep={s}&arch=x86_64\nd1pkg\tDevuan Package information\tpkginfo.devuan.org/cgi-bin/d1pkgweb-query?search={s}&release=any\ndagen\tDagen\twww.dagen.se/search-7.157994?sortby=date&q={s}\ndalla\tDiccionariu de l'Academia de la Llingua Asturiana\twww.diccionariu.alladixital.org/index.php?pallabra={s}\ndanas\tDanas.rs\twww.danas.rs/?s={s}\ndaria\tDaria Wiki\twww.dariawiki.org/wiki/index.php?search={s}&title=Special:Search&go=Go\ndarty\tDarty\twww.darty.com/nav/recherche?text={s}\ndatev\tDATEV\twww.datev.de/web/de/suche/?query={s}\ndbasx\tDBA StackExchange\tdba.stackexchange.com/search?q={s}\ndbgap\tdbGaP\twww.ncbi.nlm.nih.gov/gap/?term={s}\ndbots\tDiscord Bots\tdiscord.bots.gg/search?q={s}\ndbsnp\tNCBI dbSNP\twww.ncbi.nlm.nih.gov/snp?term={s}\ndbuch\tdiebuchsuche.de\tdiebuchsuche.de/r.php?q={s}\ndbyte\tDarkbyte\tint.darkbyte.ru/{s}\nddg-v ddg-vids ddg-video\tDuckDuckGo video search\tduckduckgo.com/?q={s}&ia=videos&iax=videos\nddgar\tDuckDuckGo Argentina con Pale Moon\tduckduckgo.com/?t=palemoon&kl=ar-es&ko=1&k1=1&q={s}\nddgbr\tDuckDuckGo Brazilian Portuguese Search\tduckduckgo.com/?q={s}&kp=-1&kl=br-pt\nddgee\tDuckDuckGo Estonia\tduckduckgo.com/?kl=ee-et&q={s}\nddghu\tDuckDuckGo Hungary\tduckduckgo.com/?kl=hu-hu&q={s}\nddgja\tDuckDuckGo in Japan\tduckduckgo.com/?q={s}&kl=jp-jp&kp=-1\nddgno\tDuckDuckGo Norway\tduckduckgo.com/?kl=no-no&q={s}\nddgpd\tDuckDuckGo Past Day\tduckduckgo.com/?df=d&q={s}\nddnet\tDDrace Network\tddnet.tw/players/{s}\nddwrt\tDD-WRT Wiki\twww.dd-wrt.com/wiki/index.php/Special:Search?search={s}\nde2fr\tGoogle Translate (de2fr)\ttranslate.google.com/#de/fr/{s}\ndeals\tr/deals\twww.reddit.com/r/deals/search/?q={s}&restrict_sr=1\ndebml\tDebian Mailing Lists\tlists.debian.org/cgi-bin/search?query={s}&DEFAULTOP=and&author=&sort=relevance&HITSPERPAGE=10&language=en\ndebpc\tDebian Popularity Contest Statistics\tqa.debian.org/popcon.php?package={s}\ndecde\tDecathlon Deutschland\twww.decathlon.de/search?Ntt={s}\ndecks\tDecks Vinyl Shop\twww.decks.de/decks/workfloor/search_db.php?such={s}\ndelfi delflt\tDelfi\twww.delfi.lt/paieska/?q={s}\ndelib\tDelaware Library Search\tdlc.lib.de.us/client/default/search/results?qu={s}&te=\ndenru\tDeepl English to Russian\twww.deepl.com/translator#en/ru/{s}\ndepop\tDepop\twww.depop.com/search/?q={s}\ndetfd\tThe Free Dictionary Deutsch (German)\tde.tfd.com/{s}\ndetik\tDetik\twww.detik.com/search/searchall?query={s}\ndevto dev.to\tdev.to\tdev.to/search?q={s}\ndex6g\tPokdex Pokebip\twww.pokebip.com/pokedex/index.php?phppage=recherche&req={s}\ndfman\tDragonFly BSD manual pages\tleaf.dragonflybsd.org/cgi/web-man?command={s}&section=ANY\ndfren\tdict.cc Dictionary French-English\tenfr.dict.cc/?s={s}\ndhlde\tDHL German\tnolp.dhl.de/nextt-online-public/set_identcodes.do?lang=de&idc={s}&rfn=&extendedSearch=true\ndhlgm\tDHL Global Mail Tracking\twebtrack.dhlglobalmail.com/?trackingnumber={s}\ndicoz\tDicoz\twww.dicoz.fr/?s={s}\ndictn\tDict-Na'vi (English)\tdict-navi.com/en/dictionary/list/?type=search&search_term={s}\ndigra\tUdruga Igranje\tigranje.hr/?s={s}\ndiigo\tDiigo\twww.diigo.com/search/my?q={s}\ndiigt\tDiigo (tags)\twww.diigo.com/tag/{s}?year=2\ndiplo\tLe Monde Diplomatique\twww.monde-diplomatique.fr/recherche?s={s}\ndirae\tDirae\tdirae.es/palabras/?q={s}\ndirpy\tDirpy\twww.dirpy.com/studio?url={s}\ndisco\tDiscovery Wiki\tdiscoverygc.com/wiki/index.php?title=Special:Search&search={s}&go=Go\ndiscu\tDiscu.eu\tdiscu.eu/?q={s}\ndivii\tDivii\twww.divii.org/search?q={s}\ndjent\tDjentMag\twww.djentmag.com/?s={s}\ndjlts djangodoc\tDjango Documentation\tdocs.djangoproject.com/en/2.2/search/?q={s}\ndlcat\tDiccionari de la llengua catalana\tmdlc.iec.cat/results.asp?txtEntrada={s}&operEntrada=0\ndlive\tdlive\tdlive.tv/s/search/{s}\ndlock dlwiki deadlock\tDeadlock Wiki\tdeadlock.wiki/index.php?search={s}\ndlpoc\tPriberam - Conjugar\twww.priberam.pt/dlpo/Conjugar/{s}\ndmarc\tMXToolbox DMARC\tmxtoolbox.com/SuperTool.aspx?action=dmarc:{s}&run=networktools\ndofus\tDofus Wiki\tdofuswiki.wikia.com/wiki/Special:Search?query={s}\ndogob\tDOGO books\twww.dogobooks.com/search/{s}\ndogom\tDOGO movies\twww.dogomovies.com/search/{s}\ndouga\tniconico douga bypass\ten.niconico.sarashi.com/?{s}\ndover\tDover Publications\tsearch.doverpublications.com/search?keywords={s}\ndownd\tDowndetector\tdowndetector.com/status/{s}\ndptbr dic-ptbr\tMichaelis Online\tmichaelis.uol.com.br/moderno-portugues/busca/portugues-brasileiro/{s}\ndraxe\tDr. Axe\tdraxe.com/?s={s}\ndrdba dynamicrangea\tDynamic Range Database (album)\tdr.loudness-war.info/album/list?album={s}\ndream\tDreamMoods\tdreammoods.com/cgibin/dreamdictionarysearch.pl?method=exact&header=dreamsymbol&search={s}\ndreye\tDreye\tyun.dreye.com/dict_new/dict.php?w={s}\ndrill\tDrill Source\twww.drillsource.com/?s={s}\ndrugs\tDrugs\twww.drugs.com/search.php?&searchterm={s}\ndrupp\tdrupal\tdrupal.org/project/{s}\ndsarw\tDSA Regel Wiki\twww.ulisses-regelwiki.de/index.php/suche.html?keywords={s}\ndsbin debsnap\tsnapshot.debian.org (binary)\tsnapshot.debian.org/binary/{s}/\ndsgvo\tDatenschutz-Wiki.de (DSGVO)\twww.datenschutz-wiki.de/index.php?search={s}&ns3000=1\ndsmcz\tDSM Components\tdsmcz.com/prestashop/en/search?controller=search&orderby=position&orderway=desc&search_query={s}&submit_search=\ndspse\tStackExchange Signal Processing\tdsp.stackexchange.com/search?q={s}\ndssrc\tsnapshot.debian.org\tsnapshot.debian.org/package/?src={s}\ndstgb\tStGB - dejure.org\tdejure.org/gesetze/StGB/{s}.html\ndtrpg\tDriveThruRPG\twww.drivethrurpg.com/browse.php?keywords={s}\ndtube\tDTube\td.tube/#!/s/{s}\ndualb\tDual Universe Forums\tboard.dualthegame.com/index.php?/search/&q={s}\nduden\tDuden\twww.duden.de/suchen/dudenonline/{s}\ndummi dummies\tdummies\twww.dummies.com/search?pq={s}\ndurhg dejure\tDejure\tdejure.org/cgi-bin/suche?Suchenach={s}\ndv247\tDV247\twww.dv247.com/search/0/0/Relevance/Descending/{s}/1/\ndvdfr\tDVDFr\twww.dvdfr.com/search/search.php?produit=all&title={s}\ndwell\tDwell\twww.dwell.com/query/{s}\ndwiki daviswiki\tDavisWiki\tdaviswiki.org/_rsearch/?q={s}\nebert rogerebert\tRoger Ebert\twww.rogerebert.com/search?utf8=%E2%9C%93&q={s}\neccpd\tEncyclopedie\twww.encyclo.nl/zoek.php?woord={s}\necolo\tECOLO\twww.ecolo.be/spip.php?recherche={s}&page=recherche\nedgar\tEDGAR\twww.sec.gov/cgi-bin/browse-edgar?company={s}&CIK=&filenum=&State=&SIC=&owner=include&action=getcompany\nedweb\tEl Destape Web\twww.eldestapeweb.com/{s}-s\neecms\tExpressionEngine User Guide\tdocs.expressionengine.com/search/latest/?q={s}\neeggs\tEaster Eggs\twww.eeggs.com/php/search.php?q={s}\negear\te-Gear\te-gear.se/catalogsearch/result/?q={s}\negged\tEgged\tmslworld.egged.co.il/?state=3&language=he&freelang={s}&width=1280#/search\nelite elitepr\tEliteProspects\twww.eliteprospects.com/search/player?q={s}\nellos\tEllos\twww.ellos.se/search?SearchTerm={s}\nelobs\tEl Observador\twww.elobservador.com.uy/{s}-s\nelreg register theregister\tThe Register\tsearch.theregister.co.uk/?q={s}\neluta\tEluta\twww.eluta.ca/search?q={s}\nemacu\tE-Maculation\temaculation.com/doku.php/mac_emulation?do=search&id=mac_emulation&q={s}\nemich\tEastern Michigan University\twww.emich.edu/search/?q={s}\nemoji\temojipedia\temojipedia.org/search/?q={s}\nempik\tEmpik\twww.empik.com/szukaj/produkt?q={s}\nen2ar\tGoogle Translate (en2ar)\ttranslate.google.com/#en/ar/{s}\nen2de\tGoogle Translate - En to De\ttranslate.google.com/#view=home&op=translate&sl=en&tl=de&text={s}\nen2el\tGoogle Translate (en2el)\ttranslate.google.gr/#en/el/{s}\nen2fa\tGoogle translate En to Fa\ttranslate.google.com/#en/fa/{s}\nen2hi\tGoogle Translate English to Hindi\ttranslate.google.com/#view=home&op=translate&sl=en&tl=hi&text={s}\nen2tl\tGoogle Translate English to Tagalog\ttranslate.google.com/#view=home&op=translate&sl=en&tl=tl&text={s}\nen2ua\ttranslate.google.com\ttranslate.google.com/?source=osdd#view=home&op=translate&sl=auto&tl=uk&text={s}\nen2zh\tGoogle Translate (en2zh)\ttranslate.google.com/#en/zh-CN/{s}\nencom\tEncyclopedia.com\twww.encyclopedia.com/searchresults.aspx?q={s}\nencyc\tencyc\tencyc.org/wiki/{s}\nendic\tendic.naver.com\tendic.naver.com/search.nhn?sLn=en&isOnlyViewEE=N&query={s}\nenews\tEternity News\twww.eternitynews.com.au/?s={s}\nengtb\tEngineering Toolbox\tcse.google.com/cse?cx=partner-pub-3176996020956223:6582549258&q={s}&og=_l=partner-generic.3...19628.24-generic..0.0.0.\neniro gulasidorna\tEniro\twww.eniro.se/query?what=all&search_word={s}\nenlat\tLatdict (English)\tlatin-dictionary.net/search/english/{s}\neorde\tEorzea-Datenbank\tde.finalfantasyxiv.com/lodestone/playguide/db/search/?q={s}\nepflp\tEPFL Plan\tplan.epfl.ch/?room={s}\nepicg\tEpic UserWeb\tgalaxy.epic.com/?#Search/version=8200&searchWord={s}&lastUpdate=\nepwin\tEconomic Political Weekly\twww.epw.in/search/site/{s}\nerste\tDas Erste\twww.daserste.de/search/index.jsp?searchText={s}\nesdoc\tESDoc\tdoc.esdoc.org/-/search.html?keyword={s}\netf2l\tETF2L\tetf2l.org/search/{s}/\netimo\tDizionario Etimologico\tetimo.it/?term={s}\netynl\tEtymologiebank\tetymologiebank.nl/trefwoord/{s}\nevans\tEvans Cycles\twww.evanscycles.com/search?query={s}&x=0&y=0\nevawk\tevageeks wiki\twiki.evageeks.org/Special:Search?search={s}\nevirt\tEstante Virtual (all)\twww.estantevirtual.com.br/qt/{s}\nexite\tExcite\tmsxml.excite.com/search/web?q={s}\nexkcd expxkcd\tExplain xkcd\twww.explainxkcd.com/wiki/index.php?search={s}&title=Special:Search\nextra\tExtra Saudi Arabia\twww.extrastores.com/en-sa/search?q={s}\neyeem\tEyeEm\twww.eyeem.com/search?q={s}&sort=relevance\nfa2en\tGoogle translate Fa to En\ttranslate.google.com/#fa/en/{s}\nfanch\tQuick Troll Hosted\twww.qth.fr/?s={s}\nfancy\tTheFancy\twww.thefancy.com/search?q={s}\nfarnl\tFarnell (NL)\tnl.farnell.com/webapp/wcs/stores/servlet/Search?&st={s}\nfbugs\tFreeBSD Bugs\tbugs.freebsd.org/bugzilla/buglist.cgi?quicksearch={s}\nfcbar\tFC Bayern Munich (ar)\twww.fcbayern.de/ar/search#search={s}&chronology=chrono\nfcben\tFC Bayern Munich (en)\twww.fcbayern.de/en/search#search={s}&chronology=chrono\nfcbes\tFC Bayern Munich (es)\twww.fcbayern.de/es/search#search={s}&chronology=chrono\nfcbjp\tFC Bayern Munich (jp)\twww.fcbayern.de/jp/search#search={s}&chronology=chrono\nfcbru\tFC Bayern Munich (ru)\twww.fcbayern.de/ru/search#search={s}&chronology=chrono\nfcbus\tFC Bayern Munich\twww.fcbayernmunich.com/us/search#search={s}&chronology=chrono\nfcode\tfreeCodeCamp\tsearch.freecodecamp.org/?q={s}\nfconj wrfrconj\tWordReference (fr-conj)\twww.wordreference.com/conj/FRverbs.aspx?v={s}\nfdbpl\tfdb.pl\tfdb.pl/szukaj?utf8=%E2%9C%93&query={s}\nfedex\tFedEx\twww.fedex.com/fedextrack/?trknbr={s}\nfeser\tEdward Feser\tedwardfeser.blogspot.com/search?q={s}\nffxiv\tFinal Fantasy XIV A Realm Reborn Wiki\tffxiv.consolegameswiki.com/mediawiki/index.php?search={s}\nficly\tficly\tficly.com/search?query={s}\nfinfo\tFrance Info\twww.francetvinfo.fr/recherche/?request={s}\nfinna\tFinna.fi\tfinna.fi/Search/Results?lookfor={s}\nfirmy\tFirmy.cz\twww.firmy.cz/?q={s}\nfixyt\tFixYT\tfixyt.com/search?q={s}\nflask\tFlask WebFramework\tflask.pocoo.org/search/?q={s}\nflyer\tFlyer Hunters\tflyerhunters.com/?s={s}\nfmekb\tSafe.com knowledge center\tknowledge.safe.com/search.html?f=&type=question+OR+idea+OR+kbentry&c=&redirect=search/search&sort=relevance&q={s}:\nfnite\tReddit Fortnite BR\twww.reddit.com/r/FortNiteBR/search/?q={s}&restrict_sr=1\nfnova\tFashion Nova\twww.fashionnova.com/pages/search-results?q={s}\nfnvnm\tFallout New Vegas NexusMods\twww.nexusmods.com/newvegas/search/?gsearch={s}&gsearchtype=mods\nfolha\tFolha de S. Paulo\tsearch.folha.com.br/search?q={s}\nfonts fontsq\tFont Squirrel\twww.fontsquirrel.com/fonts/list/find_fonts?q[term]={s}&q[search_check]=Y\nfooby\tFooby\tfooby.ch/de/suche.html?query={s}&treffertyp=rezepte\nfoody\tfoody.vn\twww.foody.vn/ho-chi-minh/dia-diem?q={s}&ss=header_search_form\nforvo\tForvo\tforvo.com/search/{s}/\nfossd fossdroid\tFossdroid\tfossdroid.com/s.html?q={s}\nfound\tFoundland\tfoundland.shop/search?query={s}\nfr2de\tGoogle Translate (fr2de)\ttranslate.google.com/#view=home&op=translate&sl=fr&tl=de&text={s}\nfrack\tFrack.nl Hackerspace\tfrack.nl/w/index.php?title=Special:Search&search={s}\nfreeg freegroup\tfreeGROUP\tfree.com.tw/?s={s}\nfreep\tFreerepublic\twww.freerepublic.com/tag/{s}/index?tab=articles\nfresh\tAmazon Fresh\twww.amazon.com/s?url=search-alias=amazonfresh&field-keywords={s}\nfrida\tFrida fooddata.dk\tfrida.fooddata.dk/food/search?lang=en&q={s}\nfrink\tFrink Web Interface\twww.futureboy.us/fsp/frink.fsp?fromVal={s}\nfriss\tfressnapf.de\twww.fressnapf.de/s/search?text={s}\nfrith\tFrancis Frith\twww.francisfrith.com/search?q={s}\nft-db\tFischertechnik Datenbank\tft-datenbank.de/tickets?fulltext={s}\nfubib\tKatalogsuche UB FU Hagen\tfub-hagen.digibib.net/search/katalog/list?q-al={s}\nfunda\tFunda\twww.funda.nl/koop/{s}\nfunky\tFunkytime.tv\tfunkytime.tv/search?q={s}\nfuret\tFuret du Nord\twww.furet.com/catalogsearch/result/?q={s}\nfwiki\tFortran Wiki\tfortranwiki.org/fortran/search?query={s}\nfwpkg\tFrugalware packages\tfrugalware.org/packages?op=pkg&arch=all&ver=current&srch={s}\ngaana\tGaana\tgaana.com/search/{s}\ngames\tGames\twww.crazygames.com/search?q={s}\ngamma\tGamma\twww.gamma.nl/assortiment/zoeken?text={s}\ngandi\tGandi.net\twww.gandi.net/domain/suggest?domain_list={s}\ngaren\tGlosbe (Arabic-English)\tglosbe.com/ar/en/{s}\ngaroa\tGaroa Hacker Clube\tgaroa.net.br/w/index.php?search={s}\ngbugs\tGentoo's Bugzilla\tbugs.gentoo.org/buglist.cgi?quicksearch={s}\ngcide\tGCIDE\tgcide.gnu.org.ua/?q={s}&define=Define&strategy=.\ngcode\tGoogle Code\tcode.google.com/hosting/search?q={s}\ngdeen\tGoogle Translate de->en\ttranslate.google.com/#de/en/{s}\ngdevs\tGoogle Developers\tdevelopers.google.com/s/results/?q={s}\ngdiag\tGoogle Safe Browsing Diagnostic Page\tgoogle.com/safebrowsing/diagnostic?site={s}\ngdoms gdomains\tGoogle Domains\tdomains.google.com/registrar?s={s}\ngecko coingecko\tCoinGecko\twww.coingecko.com/en/search/bang?query={s}\ngeecr\tGEECR\tgeecr.com/search/{s}\ngeeku\tGeekUnivers\twww.geekunivers.com/?s={s}\ngemug\tGeMUG\twww.gemug.ge/?s={s}\ngenea\tGenealogie Online\twww.genealogieonline.nl/en/zoeken/?q={s}\ngenhu\tGlosbe (enhu)\ten.glosbe.com/en/hu/{s}\ngenie\tGenie\twww.genie.co.kr/search/searchMain?query={s}\ngeoip\tInfoSniper\twww.infosniper.net/index.php?ip_address={s}\ngetfi\tglosbe (estonian - finnish)\tglosbe.com/et/fi/{s}\ngetty gettyimages\tGetty Images\twww.gettyimages.com/photos/{s}\ngfaqs gamefaqs\tGameFAQs.com\twww.gamefaqs.com/search/index.html?game={s}&platform=0\ngfiet\tglosbe (finnish - estonian)\tglosbe.com/fi/et/{s}\ngfont gfonts googlefonts\tGoogle Fonts\tfonts.google.com/?query={s}\ngfork greasyfork\tGreasy Fork\tgreasyfork.org/en/scripts?q={s}\nggnet\tGameGator\tgamegator.net/search.php?q={s}\nghour\tGoogle Past Hour Search\twww.google.com/search?q={s}&tbs=qdr:h\nghuen\tGlosbe (huen)\ten.glosbe.com/hu/en/{s}\ngiant\tGiant\twww.giant-bicycles.com/global/search?keyword={s}\ngiphy\tGiphy\tgiphy.com/search/{s}\ngisse gisstackexchange\tGIS Stack Exchange\tgis.stackexchange.com/search?q={s}\nglink\tGoogle (link)\twww.google.com/search?as_lq={s}&hl=en&btnG=Search\nglyde\tGlyde\tglyde.com/stores/glyde#!display_as=2&s_query={s}\ngmail\tGMail.com\tmail.google.com/mail/#search/{s}\ngmdir\tGoogle Maps Directions\twww.google.com/maps/dir//{s}\ngnavi\tGurunavi\tr.gnavi.co.jp/area/jp/rs/?fwr={s}\ngnome\tGNOME Live\tlive.gnome.org/Home?action=fullsearch&context=180&value={s}&titlesearch=Titles\ngodoc\tGoDoc\tgodoc.org/?q={s}\ngogdb\tGOG Database\twww.gogdb.org/products?search={s}\ngolem\tGolem.de\tsuche.golem.de/search.php?l=10&q={s}\ngoood\tThe Goood Shop\tthegooodshop.com/?s={s}&post_type=product\ngoosh\tGoosh\tgoosh.org/#{s}\ngovuk gov.uk\tGOV.UK\twww.gov.uk/search?q={s}\ngpcan\tGreenpeace Canada\twww.greenpeace.org/canada/en/System-templates/Site-Settings-Pages/Search/?all={s}\ngpens\tThe Goulet Pen Company\twww.gouletpens.com/pages/search-results?q={s}\ngquil\ten Guayaquil\tenguayaquil.com/?s={s}\ngrave\tFind A Grave\twww.findagrave.com/php/famous.php?globalSearchCriteria={s}\ngreco\tGreco olivetti\twww.grecoantico.com/dizionario-greco-antico.php?parola={s}\ngreek\tGreek Word Studies\twww.perseus.tufts.edu/hopper/morph?l={s}&la=greek#lexicon\ngreen\tGreen Technology News\twww.greentech-news.org/?s={s}\ngrimd\tGrimdawn Wikia\tgrimdawn.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\ngs.es\tGoogle Shopping ES\twww.google.es/search?tbm=shop&q={s}\ngsafe\tGoogle (all&safe)\twww.google.com/search?hl=all&safe=on&pws=0&q={s}\ngtceb gtcebuano gt-cebuano\tGoogle Translate (to Cebuano)\ttranslate.google.com/#auto/ceb/{s}\ngthmn gthmong gt-hmong\tGoogle Translate (to Hmong)\ttranslate.google.com/#auto/hmn/{s}\ngtlao gt-lao\tGoogle Translate (to Lao)\ttranslate.google.com/#auto/lo/{s}\ngtlib\tGeorgia Tech Library\tgatech-primo.hosted.exlibrisgroup.com/primo-explore/search?vid=01GALI_GIT&search_scope=Everything&query=any,contains,{s}\ngturl\tGoogle Translate URL\ttranslate.google.com/translate?sl=auto&tl=en&u={s}\ngucci\tGucci\twww.gucci.com/fr/fr/st/newsearchpage?searchString={s}\ngv100\tGoogle Search Verbatim 100 Results\twww.google.com/search?q={s}&tbo=1&num=100&tbs=li:1\ngw2de\tGuild Wars 2 Wiki Deutsch\twiki-de.guildwars2.com/index.php?search={s}&go=Seite\ngw2tp\tGW2TP\twww.gw2tp.com/search?name={s}\ngweek\tGoogle (Past Week)\twww.google.com/search?q={s}&tbs=qdr:w\ngwlib\tGeorge Washington University Libraries\tlibrary.gwu.edu/search-all?query={s}\ngwpde\tGoogle de.Wikipedia\twww.google.de/search?ie=UTF-8&gfns=1&q=site:de.wikipedia.org+{s}\ngyazo\tGyazo\tgyazo.com/search/{s}\ngzric giallozafferano\tGiallo Zafferano\twww.giallozafferano.it/ricerca-ricette/{s}\nhabra\thabrahabr.ru\thabrahabr.ru/search/?q={s}\nhak5f\tHak5 Forums\tforums.hak5.org/index.php?app=core&module=search&do=search&fromMainBar=1&search_term={s}\nhanja\tNaver Hanja Dictionary\thanja.naver.com/search?query={s}\nhanze\tHanze Hogeschool\twww.hanze.nl/nld/zoeken?k={s}\nhappi\twww.happi.com\twww.happi.com/contents/searchcontent/all/{s}/\nhathi\tHathiTrust\tbabel.hathitrust.org/cgi/ls?field1=ocr;q1={s};a=srchls\nhaven\tHaven\thavenmaine.wikia.com/wiki/Special:Search?search={s}\nhclib\tHennepin County Library\thclib.bibliocommons.com/v2/search?query={s}&searchType=smart\nhcpcs\tFindACode.com\twww.findacode.com/code.php?set=HCPCS&c={s}\nhdict\tHyperdictionary\thyperdictionary.com/search.aspx?define={s}\nheeza\tHEEZA - L'Univers du Cartoon\twww.heeza.fr/fr/recherche?orderby=position&orderway=desc&search_query={s}&submit_search=Rechercher\nheise\theise online\twww.heise.de/suche/?q={s}&rm=search\nhelka\tHelka\thelka.finna.fi/Search/Results?lookfor={s}\nhenna\tHenna Boy\twww.henna-boy.co.uk/index.php?route=product/search&search={s}\nhenry henrysphoto\tHenrys\twww.henrys.com/search?q={s}\nheute\tZDF heute\twww.zdf.de/suche?q={s}&synth=true&sender=heute.de&from=&to=&attrs=\nhg101\tHardcoreGaming101\twww.hardcoregaming101.net/?s={s}\nhi2en\tGoogle translate English to Hindi\ttranslate.google.com/#view=home&op=translate&sl=hi&tl=en&text={s}\nhindu thehindu\tThe Hindu\twww.thehindu.com/search/?q={s}\nhinta\tHintaseuranta\thintaseuranta.fi/haku/{s}\nhklii\tHKLII\twww.hklii.hk/cgi-bin/sinosrch.cgi?query={s}&results=50&submit=Search&mask_world=&mask_path=&callback=on&method=auto&meta=/hklii\nhkref hockeyref\tHockey Reference\twww.hockey-reference.com/search/search.fcgi?hint=&search={s}\nhmcpl\tHuntsville-Madison County Public Library\tcatalog.hmcpl.org/cgi-bin/koha/opac-search.pl?q={s}\nhooph\tHoops Hype\thoopshype.com/?s={s}\nhopac\thessen.OPAC\topac.hebib.de/search?scope=R1&q={s}\nhotel hotels\tHotels\thotels.com/search.do?q-destination={s}\nhotud\tHome of the Underdogs\twww.homeoftheunderdogs.net/search.php?search_game={s}\nhouzz\tHouzz\twww.houzz.com/photos/query/{s}\nhover\tHover\twww.hover.com/domains/results?q={s}\nhplus\tHpluspedia\thpluspedia.org/index.php?title=Special:Search&search={s}\nhtcat httpcat\tHTTP Cats\thttp.cat/{s}\nhubpg\tHubpages\thubpages.com/search/?s={s}\nhuuto\tHuuto\twww.huuto.net/hakutulos?words={s}\nhymns\thymnal.net\twww.hymnal.net/en/search/all/all/{s}\nhypem\tThe Hype Machine\thypem.com/#!/search/{s}/1/\nhyper\thyperbola.info\twww.hyperbola.info/packages/?q={s}\nhyvee\tHy-Vee\twww.hy-vee.com/grocery/search?search={s}\nhyves\tHyves\twww.hyves.nl/search/hyver/?searchterms={s}\niacac\tAirport Chapels and Chaplaincies\tiacac.aero/?s={s}\nialoc\tialoc bucuresti\tialoc.ro/restaurante-bucuresti?search={s}\niaven\tIAV Automotive Engineering (en)\twww.iav.com/en/search/site/{s}\nibmkc\tIBM Knowledge Center\twww.ibm.com/support/knowledgecenter/en/search/{s}\nicann\tICANN\twww.icann.org/search/#!/?searchText={s}\nicd10\tICD10Data.com\twww.icd10data.com/Search.aspx?search={s}\nicomp\ti-Comparateur\twww.i-comparateur.com/search.aspx?q={s}\nideal\tIdealWorld.tv\twww.idealworld.tv/navigation/?q={s}\nideas\tRePEc IDEAS\tideas.repec.org/cgi-bin/htsearch?q={s}&cmd=Search!\nidiom tfdidioms\tIdioms The Free Dictionary\tidioms.thefreedictionary.com/{s}\nidris\tIdris Dcoumentation\tdocs.idris-lang.org/en/latest/search.html?q={s}&check_keywords=yes&area=default\nidrop\tiDropNEWS\twww.idropnews.com/?s={s}\nieees\tIEEE spectrum\tspectrum.ieee.org/searchContent?q={s}\nifttt\tIFTTT\tifttt.com/search/query/{s}\niherb\tiHerb\tiherb.com/search?kw={s}\nikman\tIkman\tikman.lk/en/ads?query={s}\nilstu\tIllinois State University\tsearch.illinoisstate.edu/?q={s}\nimdba\tIMDb (Internet Movie Database)\twww.imdb.com/find?q={s}&s=nm\nimdbk\tIMDb Keywords\twww.imdb.com/find?s=kw&q={s}\nimdbm\tIMDb Mobile\tm.imdb.com/find?q={s}\nimdbn\tIMDB name\twww.imdb.com/find?s=nm&q={s}\nimdbp\tIMDB pro\tpro-labs.imdb.com/find?q={s}\nimdbs\tIMDB Showtimes\timdb.com/showtimes/US/{s}\nimfdb\tInternet Movie Firearms Database\twww.imfdb.org/w/index.php?title=Special:Search&search={s}&go=Go\nimgur\tImgur\timgur.com/search?q={s}\nimore\tiMore\twww.imore.com/search?searchTerm={s}\nimpdb\tInternet Movie Plane Database\timpdb.org/index.php?search={s}\nimslp\tIMSLP\timslp.org/index.php?title=Special:Search&search={s}\nin2p3\tAnnuaire in2p3 - CNRS\tannuaire.in2p3.fr/search/{s}\nindol\tIndolio | Informasi Terbaru | Informasi Hari ini | Kabar Online\twww.indolio.com/search?q={s}\ninfog\tinfogalactic.com\tinfogalactic.com/info/{s}\ninfoq\tInfoQ\twww.infoq.com/search.action?queryString={s}\ninsas\tINSA de Strasbourg\twww.insa-strasbourg.fr/fr/?s={s}\nintel\tIntel\twww.intel.com/content/www/us/en/search.html?keyword={s}\ninter\tInterencheres\twww.interencheres.com/recherche/lots?search={s}&area=france\ninvak\tINVAK.INFO\tinvak.info/?s={s}\nipapi\tIP-API.com\tip-api.com/#{s}\niploc iplocation\tIP Location\twww.iplocation.net/?query={s}\nisaca\tISACA.org\twww.isaca.org/Search/Pages/DefaultResults.aspx?k=Test&s={s}\niserv\tiservfr\twww.iserv.fr/?s={s}\nitrig\tITrig\twww.itrig.de/index.php?serendipity[action]=search&serendipity[fullentry]=1&serendipity[searchTerm]={s}\niupac\tInternational Union of Pure and Applied Chemistry\tiupac.org/?s={s}\nivoox\tivoox\twww.ivoox.com/{s}_sb.html\niwant\tiWantMyName\tiwantmyname.com/search?domain={s}\niwiki\tThe iPhone Wiki\twww.theiphonewiki.com/w/index.php?search={s}&title=Special:Search&go=Go\niwoot\tI Want One Of Those\twww.iwoot.com/elysium.search?search={s}\nixigo\tixigo\tixigo.com/q/{s}\nizneo\tizneo\twww.izneo.com/search.html?pattern={s}\njalop jalopnik\tJalopnik\tjalopnik.com/search?q={s}\njamie\tJamie Oliver\twww.jamieoliver.com/search/?s={s}\njanus\tCambridge ArchiveSearch\tarchivesearch.lib.cam.ac.uk/search?utf8=%E2%9C%93&op[]=&q[]={s}\njava4\tJava4 Docs\tsearch.oracle.com/search/search?tzoffset=420&default=true&q={s}+url:/javase/1.4.2/docs&start=1&nodeid=&fid=&showSimilarDoc=true&group=Documentation&keyword=&x=0&y=0\njava5\tJava5 Docs\tsearch.oracle.com/search/search?tzoffset=420&default=true&q={s}+url:/javase/1.5.0/docs&start=1&nodeid=&fid=&showSimilarDoc=true&group=Documentation&keyword=&x=0&y=0\njava6\tJava6 Docs\tsearch.oracle.com/search/search?tzoffset=420&default=true&q={s}+url:/javase/6/docs&start=1&nodeid=&fid=&showSimilarDoc=true&group=Documentation&keyword=&x=0&y=0\njava7\tOracle Help Center\tdocs.oracle.com/apps/search/search.jsp?q={s}&category=java&product=e17409-01\njedis\thttps://www.jedisjeux.net/\twww.jedisjeux.net/search_results.php?search={s}&button_search=Ok\njimms\tJimm's\twww.jimms.fi/fi/Product/Search?q={s}\njoann\tJoann\twww.joann.com/search?q={s}\njoker\tJoker\twww.joker.be/nl/groepsreizen/{s}\njolla\tJolla Questions\ttogether.jolla.com/questions/scope:all/sort:activity-desc/page:1/query:{s}/\njpdic\tNaver Japanese Dictionary\tjpdic.naver.com/search.nhn?query={s}\njpost\tJapan Post Tracking\ttrackings.post.japanpost.jp/services/srv/search/direct?searchKind=S004&locale=en&reqCodeNo1={s}\njstor\tJSTOR\twww.jstor.org/action/doBasicSearch?Query={s}\njuick\tjuick.com\tjuick.com/?search={s}\njulia\tJulia language documentation\tdocs.julialang.org/en/latest/search?q={s}\njumps\tJumping Spectacles\twww.jumps.nl/index.php/component/finder/search?q={s}&Itemid=106\njunat\tJunat.net\twww.junat.net/en/{s}\njusbr jusbrasil\tJusBrasil\twww.jusbrasil.com.br/busca?q={s}\nkabum\tKaBuM\twww.kabum.com.br/cgi-local/site/listagem/listagem.cgi?string={s}&btnG=\nkafto\tKafto\twww.kafto.gr/?s={s}\nkahta\tKahta Haber\twww.kahtahaber.com/search?q={s}\nkanji\tKanji Alive\tapp.kanjialive.com/search/{s}\nkayak\tKAYAK\twww.kayak.com/sherlock/opensearch/search?q={s}\nkbugs kdebugs\tKDE Bugtracking System\tbugs.kde.org/buglist.cgi?quicksearch={s}\nkeepa\tKeepa\tkeepa.com/#search/x-{s}\nkeras\tKeras Documentation\tkeras.io/search.html?q={s}\nkirby\tKirby\tgetkirby.com/search?q={s}\nkjell\tKjell & Company\twww.kjell.com/Sok?query={s}\nkkbox\tKKBOX\twww.kkbox.com/search.php?search=mix&word={s}\nkktix\tKKTIX\tkktix.com/events?search={s}\nklein\teBay Kleinanzeigen\twww.ebay-kleinanzeigen.de/{s}/k0\nklipy\tKLIPY\tklipy.com/search/{s}\nkmart\tKmart\twww.kmart.com/shc/s/search_10151_10104?keyword={s}\nkogan\tKogan.com\twww.kogan.com/au/shop/?q={s}\nkohls\tKohl's\twww.kohls.com/search.jsp?search={s}\nkolli\tPosten AB\twww.postnord.se/sv/verktyg/sok/Sidor/spara-brev-paket-och-pall.aspx?view=item&itemid={s}\nkonga\tKonga\twww.konga.com/catalogsearch/result/?cat=0&q={s}\nkrebs\tKrebs On Security\tkrebsonsecurity.com/?s={s}\nkrita\tKrita Docs\tdocs.krita.org/index.php?search={s}\nksppc\tKSP\tksp.co.il/index.php?txt_search={s}\nkulib\tUniversity of Kansas Library Catalog\tcatalog.lib.ku.edu/cgi-bin/Pwebrecon.cgi?Search_Arg={s}&SL=None&Search_Code=FT*&PID=vT8gNN42qqUs0JjgNd8tssHev&SEQ=20180430021422&CNT=25&HIST=1&kujSubmitButtonName=Search\nkuran\tKuran Ara\tkuranara.com/ara?q={s}\nkvkde\tKarlsruher Virtueller Katalog (DE, Titel)\tkvk.bibliothek.kit.edu/hylib-bin/kvk/nph-kvk2.cgi?maske=kvk-redesign&lang=de&title=KIT-Bibliothek:+Karlsruher+Virtueller+Katalog+KVK+:+Ergebnisanzeige&head=//kvk.bibliothek.kit.edu/asset/html/head.html&header=//kvk.bibliothek.kit.edu/asset/html/header.html&spacer=//kvk.bibliothek.kit.edu/asset/html/spacer.html&footer=//kvk.bibliothek.kit.edu/asset/html/footer.html&css=none&input-charset=utf-8&ALL=&TI={s}&AU=&CI=&ST=&PY=&SB=&SS=&PU=&kataloge=SWB&kataloge=BVB&kataloge=NRW&kataloge=HEBIS&kataloge=HEBIS_RETRO&kataloge=KOBV_SOLR&kataloge=GBV&kataloge=DDB&kataloge=STABI_BERLIN&kataloge=TIB&kataloge=OEVK_GBV&kataloge=VD16&kataloge=VD17&kataloge=VD18&kataloge=VOE&kataloge=ZDB&ref=direct&client-js=yes\nkyobo\tKyobo Book Centre\tsearch.kyobobook.co.kr/web/search?vPstrKeyWord={s}\nlamps\tLamps.com\twww.lamps.com/catalogsearch/result?q={s}\nlaser lasership\tLaserShip\tlasership.com/track/{s}\nlawtw\tLaws & Regulations Database of The Republic of China\tlaw.moj.gov.tw/Law/LawSearchResult.aspx?ty=ONEBAR&kw={s}\nlazth lzdth\tLazada Thailand\twww.lazada.co.th/catalog/?q={s}\nlbcra\tLe Bon Coin Rhone-Alpes\twww.leboncoin.fr/recherche/?text={s}&regions=22\nlconj\tLarousse Conjugaison\twww.larousse.fr/conjugaison/francais/{s}\nldsdk\tLav-det-selv.dk\twww.lav-det-selv.dk/find?q={s}\nlearn\tLearningapps\tlearningapps.org/index.php?s={s}\nlegal\tGoogle Scholar - Legal Opinion Section\tscholar.google.com/scholar?hl=en&q={s}&btnG=Search&as_sdt=2,5&as_ylo=&as_vis=0\nleifi\tLeifi Physik\twww.leifiphysik.de/suche?search_api_fulltext={s}\nlenfr linfe\tLinguee (fr2en)\twww.linguee.fr/francais-anglais/search?query={s}\nleons\tLeon's Furniture\twww.leons.ca/pages/search-results?limit=48&q={s}\nleopl\tLeo (Polski-Deutsch)\tdict.leo.org/plde/?search={s}\nleopt\tLEO Dictionary Portuguese\tdict.leo.org/portugiesisch-deutsch/{s}\nlesfr\tlinguee Es-Fr\twww.linguee.fr/francais-espagnol/search?source=espagnol&query={s}\nletra\tLetras.top\tletras.top/results/?q={s}\nlexin\tLexin (Norsk Ordbok)\tlexin.udir.no/?search={s}&dict=nbo-maxi&ui-lang=NBO&startingfrom=&count=10&checked-languages=E&checked-languages=N\nlexml\tLexML Brasil\twww.lexml.gov.br/busca/search?keyword={s}&f1-tipoDocumento=\nlibby\tLibby, By Overdrive\tlibbyapp.com/library/reads/search/query-{s}/page-1\nlibro\tLibro.fm\tlibro.fm/search?utf8=%E2%9C%93&q={s}\nlibrs\tlib.rs\tlib.rs/search?q={s}\nlibth\tMunicipal Library of Thessaloniki\tlib.thessaloniki.gr/ipac20/ipac.jsp?session=14048C549F1N5.44906&menu=search&aspect=subtab37&npp=10&ipp=20&spp=20&profile=central--1&ri=&term={s}&index=.GW&x=0&y=0&aspect=subtab37\nlibuv\tLibuv API Docs\tdocs.libuv.org/en/latest/search.html?q={s}&check_keywords=yes&area=default\nlihkg\tLihkg\tlihkg.com/search?q={s}\nlinbr\tLinguee (pt2en)\twww.linguee.com.br/portugues-ingles/search?source=auto&query={s}\nlindp lingp\tLinguee (de2pt)\twww.linguee.de/deutsch-portugiesisch/search?source=auto&query={s}\nlineg liende tlenge\tLinguee (en2de)\twww.linguee.com/english-german/search?source=auto&query={s}\nlinei\tLinguee (it2en)\twww.linguee.it/italiano-inglese/search?query={s}\nlinen\tLinguee English - Dutch\twww.linguee.com/english-dutch/search?source=auto&query={s}\nlinep linpe\tLinguee (en2pt)\twww.linguee.com/english-portuguese/?query={s}\nlines\tLinguee (en2es)\twww.linguee.com/english-spanish/?query={s}\nlinge\tlinguee\twww.linguee.com/deutsch-englisch/search?source=auto&query={s}\nlingo netlingo\tNetLingo\twww.netlingo.com/search.php?searchtxt={s}\nlinkl\tLinkLocker\tlinklocker.co/search?query={s}\nlinse\tLinguee Swedish\twww.linguee.com/english-swedish/search?query={s}\nlinsv\tLinguee English-Swedish\twww.linguee.com/english-swedish/search?source=auto&query={s}\nlinux\tExplicativo Linux\texplicativolinux.wordpress.com/?s={s}\nlipad\tLinked Parliamentary Data: Canadian Hansard Dataset\twww.lipad.ca/search/?q={s}\nlirik\tLirik\tlirik.web.id/results/?q={s}\nlitfl\tLITFL\tlitfl.com/?s={s}\nlivec\tLiveChart.me\twww.livechart.me/search?q={s}\nloask\tAsk LibreOffice\task.libreoffice.org/en/questions/scope:all/sort:activity-desc/page:1/query:={s}/\nlocal glocal\tGoogle Local\tlocal.google.com/maps?f=q&source=s_q&geocode=&q={s}\nlocfr\tLocal.ch\ttel.local.ch/fr/q?what={s}\nlogos instantlogo\tInstant Logo Search\tinstantlogosearch.com/?q={s}\nlowes\tLowes\twww.lowes.com/SearchCatalogDisplay?Ntt={s}#!\nlpbug\tLaunchpad Bugs\tbugs.launchpad.net/bugs/+bugs?field.searchtext={s}\nlqpcs\tLiquipedia\tliquipedia.net/counterstrike/index.php?search={s}\nls.sv\tLangenscheid dictionary Swedish-German\tde.langenscheidt.com/schwedisch-deutsch/search?term={s}&q_cat=/schwedisch-deutsch/\nlukol\tLukol\twww.lukol.com/s.php?q={s}\nlumas\tLumas\twww.lumas.de/search/?q={s}\nlumen\tLumenDatabase\tlumendatabase.org/notices/search?utf8=%E2%9C%93&term={s}\nluzme\tLuzme\tluzme.com/search_all?keyword={s}\nlvmag\tLinux Voice\twww.linuxvoice.com/?s={s}\nlycos\tLycos\tsearch.lycos.com/web?q={s}\nlynda\tLynda.com\twww.lynda.com/search?q={s}\nlzdmy\tLazada Malaysia\twww.lazada.com.my/catalog/?q={s}\nmaany almaanyen\tAlmaany\twww.almaany.com/ar/dict/ar-en/{s}/\nmacid everymac\tEveryMac.com\twww.everymac.com/ultimate-mac-lookup/?search_keywords={s}\nmacys\tMacy's\twww.macys.com/shop/featured/{s}\nmafia mafiasi\tMafiasi Wiki\twww2.informatik.uni-hamburg.de/fachschaft/wiki/index.php?search={s}\nmagma\tMagma\tmagma.maths.usyd.edu.au/magma/handbook/search?query={s}&intrinsics=1\nmagpi\tMagPi\twww.raspberrypi.org/magpi/?s={s}\nmakro\tMakro.cz\twww.makro.cz/vyhledavani?q={s}\nmamma\tMamma\twww.mamma.com/result.php?q={s}&type=web\nman-k\tman-k.org\tman-k.org/search?q={s}&dist=NetBSD-current\nmands\tMarks & Spencer\twww.marksandspencer.com/gp/search?field-keywords={s}\nmanjf\tManjaro Forum\tforum.manjaro.org/search?expanded=true&q={s}\nmanjw manjaro\tManjaro Wiki\twiki.manjaro.org/index.php?search={s}&title=Special:Search\nmanta\tManta\twww.manta.com/mb?search={s}\nmappy\tMappy FR\tfr.mappy.com/#/TSearch/S{s}\nmarca\tMarca\tcgi.marca.com/buscador/archivo_marca.html?q={s}\nmarch metal maband metallum metalarch\tMetal Archives\twww.metal-archives.com/search?searchString={s}&type=band_name\nmarkt\tMarkt.de\twww.markt.de/muenchen/keywords,{s}/suche.htm\nmatpl\tForum Matematyka.pl\twww.matematyka.pl/search.php?keywords={s}\nmaven\tMaven Central Repository\tcentral.sonatype.com/search?q={s}&smo=true\nmavin\tMavin Price Guide\tmavin.io/search?q={s}\nmbdoc\tMusicBrainz documentation\tmusicbrainz.org/search?query={s}&type=doc\nmblue meteoblue\tmeteoblue\twww.meteoblue.com/?q={s}\nmbrec\tMusicBrainz\tmusicbrainz.org/search?query={s}&type=recording&method=indexed\nmbtag\tMusicBrainz tags\tmusicbrainz.org/search?query={s}&type=tag\nmdash\tThe M Dash\tmmlafleur.com/mdash/search/{s}\nmdbgt\tMDBG\twww.mdbg.net/chindict/chindict.php?page=worddict&wdrst=1&wdqb={s}\nmdnio\tmdn.io\tmdn.io/{s}\nmdona\tMercadona\ttienda.mercadona.es/search-results?query={s}\nmelon\tMelon\twww.melon.com/search/total/index.htm?q={s}\nmelpa\tMELPA\tmelpa.org/#/?q={s}\nmerit meritbadge\tMeritBadgeDotOrg\tmeritbadge.org/wiki/index.php/Special:Search?search={s}\nmetar\tAV-WX (Aviation Weather)\tav-wx.com/?search={s}&mode=metar\nmetro\tMetro Grocery Store\twww.metro.ca/en/search?free-text={s}\nmgtbk\tManagementboek.nl\twww.managementboek.nl/zoeken?c=&q={s}\nmilog\tMilog\tmilog.co.il/{s}\nminds\tMinds.com\twww.minds.com/search;q={s}\nmises\tMises Institute\tmises.org/search/site/{s}\nmlpes\tMedline plus in spanish\tvsearch.nlm.nih.gov/vivisimo/cgi-bin/query-meta?v:project=medlineplus-spanish&v:sources=medlineplus-spanish-bundle&query={s}\nmlpit\tMultiplayer.it\tmultiplayer.it/ricerca/?q={s}\nmmoga\tMMOGA\twww.mmoga.de/advanced_search.php?keywords={s}\nmobce\tMobile Centre\tmobilecentre.am/search/?searchData={s}\nmoddb\tModDB\tmoddb.com/search?q={s}\nmonde lemonde\tLe Monde\twww.lemonde.fr/recherche/?search_keywords={s}\nmoney\tMoney Badger by StockTwits\tmoneybadger.stocktwits.com/?s={s}\nmongo mongodb\tMongoDB\tdocs.mongodb.org/search/?q={s}\nmooji\tMooji TV\tmooji.tv/freemedia/?_fm_s={s}\nmorbo morbotron\tMorbotron\tmorbotron.com/?q={s}\nmozpb\tMozilla Phonebook\tphonebook.mozilla.org/?search/{s}\nmozsf\tMozilla Searchfox\tsearchfox.org/mozilla-central/search?q={s}\nmpora\tMPORA\tmpora.com/search/videos?q={s}\nmscpp\tMicrosoft Docs C++\tdocs.microsoft.com/en-us/search/index?search={s}&scope=C++\nmsnbc\tMSNBC\twww.msnbc.com/search/{s}\nmssql\tMicrosoft TechNet SQL Server\tsocial.technet.microsoft.com/Search/en-US/sqlserver?query={s}&Refinement=30&ac=4\nmtggf\tmtgGoldfish\twww.mtggoldfish.com/q?query_string={s}\nmtmod\tMinetest ContentDB\tcontent.minetest.net/packages/?q={s}\nmudah\tMudah.my\tm.mudah.my/list?q={s}&ca=9_3_s&sa=&cg=&catname=All+Categories&o=1&f=p&srch=1&so=1\nmuzli\tMuzli Search\tsearch.muz.li/search/{s}\nmwave\tMWAVE\twww.mwave.com.au/searchresult?w={s}\nmycom\tMyCom\tmycom.nl/search/{s}\nmydns\tMy Privat DNS\tmypdns.org/trac/search?q={s}\nmyrec\tMyRecipes\twww.myrecipes.com/search?q={s}\nmysku\tMysku.ru\tmysku.ru/search/topics/?q={s}\nnabre\tBibleGateway NABRE\twww.biblegateway.com/passage/?search={s}&version=NABRE\nnajdi\tNajdi.si\twww.najdi.si/search.jsp?q={s}\nnbang\tKagi Bangs repo\tgithub.com/search?q=repo:kagisearch/bangs+{s}&type=code\nnbcde\tNotebookcheck(DE)\twww.notebookcheck.com/Notebook-Suche.1095.0.html?&manufacturer=&model={s}\nnciku\tNciku.com\twww.nciku.com/search/all/{s}\nneo4j\tNeo4j\tneo4j.com/?s={s}\nnewsh\tNewsHub\tus.newshub.org/search/{s}/us/all/p1\nnflps\tNFL Player Search\twww.nfl.com/players/search?category=name&filter={s}\nnginx\tNginx Docs\tdocs.nginx.com/search.html#q={s}&sort=relevancy\nngram ngrams\tGoogle Ngram Viewer\tbooks.google.com/ngrams/graph?content={s}&year_start=1800&year_end=2000&corpus=15&smoothing=3\nniche\tNiche\twww.niche.com/search/?q={s}\nniice\tniice.co\tniice.co/?search={s}\nnikon\tNikon USA\twww.nikonusa.com/en/about-nikon/search.page?searchCollection=SEARCH_ALL&q={s}\nnitrc\tNITRC\twww.nitrc.org/search/?type_of_search=group&term[]={s}\nnlife ninlife nintendolife\tNintendo Life\twww.nintendolife.com/search?q={s}&submit=Go\nnofap\tNoFap\twww.reddit.com/r/NoFap/search/?q={s}&restrict_sr=1\nnoita\tNoita Wiki\tnoita.wiki.gg/index.php?search={s}\nnomad\tNomad List\tnomadlist.com/?q={s}\nnorid\tNorid\twww.norid.no/?s={s}\nnrktv\tNRK TV\ttv.nrk.no/sok?q={s}\nnsuns\tDr Workout\twww.drworkout.fitness/?s={s}\nnuget\tnuget gallery\tnuget.org/packages?q={s}&sortOrder=package-download-count\nnumpy\tnumpy\tdocs.scipy.org/doc/numpy/search.html?q={s}&check_keywords=yes&area=default\nnzqas\tNZQA Standards\twww.nzqa.govt.nz/ncea/assessment/view-detailed.do?standardNumber={s}\nobiat\tObi Austria\twww.obi.at/searchresult/?isi=true&searchTerm={s}\nobspy\tObspy documentation\tdocs.obspy.org/search.html?q={s}\nocado\tOcado\twww.ocado.com/webshop/getSearchProducts.do?entry={s}\nocaml\tOCaml Lib Ref\tcaml.inria.fr/pub/docs/manual-ocaml/libref/{s}.html\nocdoc\tOfficial documentation of OpenComputers\tocdoc.cil.li/doku.php?id=start&do=search&q={s}\nodota opendota\tOpenDota\twww.opendota.com/search?q={s}\nolxbg\tOLX Bulgaria\twww.olx.bg/ads/?q={s}\nolxbr\tOLX.com.br\twww.olx.com.br/brasil?q={s}\nolxin\tOlx India\twww.olx.in/items/q-{s}?isSearchCall=true\nolxpl olxpoland\tOLX.pl\tolx.pl/oferty/q-{s}/\nolxpt\tOLX Portugal\twww.olx.pt/ads/q-{s}\nolxro\tOLX Romania\twww.olx.ro/ads/?q={s}\nolxua\tOLX Ukraine\tolx.ua/uk/list/q-{s}/\nomaps\tWorld of O\tomaps.worldofo.com/index.php?st={s}\nomeka\tOmeka Forums\tforum.omeka.org/search?q={s}\nonbit\tOnbit\twww.onbit.pt/catalogsearch/result/?q={s}\nonion theonion\tThe Onion\twww.theonion.com/search/?q={s}\nopera\tOpera Extension\taddons.opera.com/addons/extensions/?query={s}\nopeuw euw.op opggeuw\top.gg\teuw.op.gg/summoner/userName={s}\noplas\tOP.GG LAS - League of Legends Summoners statistics and MMR\tlas.op.gg/summoner/userName={s}\nopoce\tOP.GG Oceania - League of Legends Summoners statistics and MMR\toce.op.gg/summoner/userName={s}\nopood\toomipood\twww.oomipood.ee/product/search?q={s}\noptus\tOptus\twww.optus.com.au/customercentre/search?query={s}\norcid\tORCID\torcid.org/orcid-search/quick-search?searchQuery={s}\nordfr\tOrd.se FR\twww.ord.se/oversattning/franska/?s={s}&l=FRASVE\nordsv\tOrd.se SV\twww.ord.se/oversattning/Svenska/?s={s}&l=SVESVE\noring\tThe O-Ring Store LLC\twww.theoringstore.com/index.php?main_page=advanced_search_result&search_in_description=1&keyword={s}\nosalt\tOpen Source Alternative\tosalt.com/search?q={s}\nosdev\tOSDev Wiki\twiki.osdev.org/index.php?title=Special:Search&search={s}&fulltext=Search\noslri\tOcean State (Rhode Island) Libraries\tcatalog.oslri.net/Union/Search?view=list&lookfor={s}&searchIndex=Keyword&searchSource=local\nosmfr\tOpenStreetMap-fr\ttile.openstreetmap.fr/?q={s}\nosrsw osrswiki\tOld School Runescape Wiki\toldschool.runescape.wiki/?search={s}\nothde othesa thesaurusde deopenthesaurus\tOpenThesaurus-de\twww.openthesaurus.de/synonyme/{s}\nowasp\tOWASP\twww.owasp.org/index.php?search={s}\nowler\tOwler\twww.owler.com/iaApp/browsecompanyprofiles.htm?searchTerm={s}\noxbib\tOxford Bibliographies\twww.oxfordbibliographies.com/search?q={s}\nozdic\tOZDIC\tozdic.com/collocation/{s}\np6mod perlmod6\tPerl 6 Modules Directory\tmodules.perl6.org/search/?q={s}\npackt\tPackt\twww.packtpub.com/all/?search={s}\npaleo\tPaleo Hacks\twww.paleohacks.com/searches?utf8=%E2%9C%93&query={s}&commit=Search\npalio\tArchivio del Palio di Siena\twww.ilpalio.siena.it/5/cerca.aspx?q={s}\npanda\tPandalook\tpandalook.com/search?controller=search&search_query={s}\npaper\tPaperity - first open science aggregator\tpaperity.org/search/?q={s}\npapps portableapps\tPortableApps.com\tportableapps.com/search/node/{s}\nparts\tParts.io\tparts.io/search/term-{s}\npathe\tPathe\twww.pathe.nl/Zoek?q={s}\npauly\tDer Neue Pauly (Brill)\treferenceworks.brillonline.com/search?s.q={s}&s.f.s2_parent=s.f.book.der-neue-pauly&search-go=Search\npaytm\tPayTM\tpaytm.com/shop/search/?q={s}\npbolo\tPBolo\tpbolo.com/?s={s}\npbone\tRPM.pbone.net\trpm.pbone.net/index.php3?stat=3&search={s}&Search.x=0&Search.y=0&simple=1&srodzaj=1\npbtag\tPinboard.in (Tag)\tpinboard.in/t:{s}\npcmag\tPCMag\twww.pcmag.com/search_redirect/?qry={s}&searchSection=0&site=3\npcper\tPC Perspective\twww.pcper.com/search/node/{s}\npcsx2\tPCSX2\twiki.pcsx2.net/index.php?search={s}\npdsls\tPDSls\tpds.ls/?q={s}\npeixe\tPeixeurbano\twww.peixeurbano.com.br/#q={s}\nperch\tPerch Forum\tforum.grabaperch.com/forum/search?query={s}\npetco\tPetco\twww.petco.com/shop/en/petcostore/search?query={s}\nphind\tPhind\twww.phind.com/search?q={s}\nphish\tPhish.Net\tphish.net/song/?s={s}\nphone rphone\tWhitepages\twww.whitepages.com/phone/{s}\nphset\tphish.net\tphi.sh/{s}\npier1\tPier1 Imports\twww.pier1.com/on/demandware.store/Sites-pier1_us-Site/default/Search-ShowContent?q={s}\npirsa\tPerimeter Institute Recorded Seminar Archive\tpirsa.org/index.php?p=speaker&name={s}\npixel\tOfficial Pixelmon Wiki\tpixelmonmod.com/wiki/index.php?title={s}\npixiv\tPixiv\twww.pixiv.net/search.php?word={s}\npkgrd\tPackageRadar\tpackageradar.com/form?tracking_form[tracking_number]={s}\npkgtr\tPackage Trackr\twww.packagetrackr.com/track/{s}\nplane\tplanespotters.net\twww.planespotters.net/search.php?q={s}\nplase\tPlase.Net\tplase.net/?s={s}&post_type=product\nplone\tPlone\tplone.org/@@search?SearchableText={s}\nplurk\tPlurk\twww.plurk.com/search?q={s}\npmuse\tProject Muse\tmuse.jhu.edu/search?action=search&query=content:{s}:and&min=1&max=10&t=header\npodio\tPodio\tpodio.com/search#/query/{s}\npoedb\tPath of Exile Database\tpoedb.tw/us/search.php?Search={s}\npoems poetry\tThe Poetry Foundation\twww.poetryfoundation.org/search?query={s}\npoets\tAcademy of American Poets\twww.poets.org/search/node/{s}\npolet vinmonopolet\tVinmonopolet\twww.vinmonopolet.no/search?q={s}\npond5\tPond5\twww.pond5.com/stock-video-footage/1/{s}.html\npoppy\tPoppypedia\tpoppy.fandom.com/wiki/Special:Search?query={s}\nports\tSpeedguide.net Port Lookup\twww.speedguide.net/port.php?port={s}\nposer\tEvilInnocence\twww.evilinnocence.com/shop/catalogsearch/result/?q={s}\nposix\tThe Open Group Base Specifications\tpubs.opengroup.org/cgi/kman5.cgi?value={s}\nposte\tPoste Italiane\twww.poste.it/cerca/index.html#/risultati-spedizioni/{s}\npotco\tPirates Online Wiki\tpiratesonline.fandom.com/wiki/Special:Search?query={s}\npouet\tPouet\tpouet.net/search.php?what={s}&type=prod\npoycp\tPut on Your Cake Pants\tputonyourcakepants.com/?s={s}\nppdev\tPayPal Developer\tdeveloper.paypal.com/search/?q={s}\npress\tPR Wire Pro\tprwirepro.com/?s={s}\nprezi\tPrezi\tprezi.com/explore/search/?search={s}\nprimo\tBibliothekskatalog Primo der FU Berlin\tfu-berlin.hosted.exlibrisgroup.com/primo-explore/search?query=any,contains,{s}&tab=fub&search_scope=FUB_ALL&vid=FUB&lang=de_DE&offset=0\nproll\tPrecision Roller\twww.precisionroller.com/search.php?q={s}\nproof\tProof Wiki\tproofwiki.org/w/index.php?search={s}\npsgca\tPlayStation Store Games Canada\tstore.playstation.com/en-ca/grid/search-game/1?query={s}\npsnde\tPlayStation Store Deutschland\tstore.playstation.com/de-de/search/{s}\npsnjp\tPlaystation Store JP\tstore.playstation.com/ja-jp/search/{s}\npsnnz\tPlaystation Store NZ\tstore.playstation.com/en-nz/grid/search-game/1?query={s}\npsnuk\tPlaystation Store UK\tstore.playstation.com/#!/en-gb/search/q={s}\npsudc dailycollegian\tThe Daily Collegian\twww.collegian.psu.edu/search/?f=html&q={s}\npsych\tAmerican Psychiatric Association\tpsychiatry.org/home/search-results?k={s}\nptube\tPeerTube\tpeer.tube/search?search={s}\npublc\tPUBLC\tpublc.com/{s}\npy3fr\tPython3 Documentation (French)\tdocs.python.org/fr/3/search.html?q={s}\npymel\tMaya PyMEL documentation\thelp.autodesk.com/cloudhelp/2018/ENU/Maya-Tech-Docs/PyMel/search.html?q={s}&check_keywords=yes\npyqt5\tPyQt5\twww.riverbankcomputing.com/static/Docs/PyQt5/search.html?q={s}&check_keywords=yes&area=default\nqiita\tQiita\tqiita.com/search?q={s}\nqmaps\tQwant Maps\twww.qwant.com/maps/?q={s}\nqobuz\tQobuz\twww.qobuz.com/recherche?q={s}\nr/leb\tr/leb\twww.reddit.com/r/lebanon/search?q={s}\nradhd\tr/ADHD\twww.reddit.com/r/ADHD/search/?q={s}&restrict_sr=1\nrails\tRails API\tapi.rubyonrails.org/?q={s}\nrakde\tRakuten.de\twww.rakuten.de/suchen/{s}?category=0\nralit\tRockwell Automation Literature\tsearch.rockwellautomation.com/search?q={s}&client=literature&filter=0&ie=UTF-8&oe=UTF-8&output=xml_no_dtd&proxystylesheet=literature&site=literature&getfields=*&lang=en&hl=en&num=20&requiredfields=xlanguage:MU|xlanguage:EN\nramda\tRamda Javascript library\tramdajs.com/docs/#{s}\nrandt roadandtrack\tRoad & Track\twww.roadandtrack.com/search/?q={s}\nratko\tRatkojat\twww.ratkojat.fi/hae?s={s}\nrblxg robloxu\tRoblox Users\twww.roblox.com/search/users?keyword={s}\nrbndx\tReverse Beacon Network - DX station\twww.reversebeacon.net/dxsd1/dxsd1.php?f=0&c={s}&t=dx\nrbtag\tradio-browser.info\twww.radio-browser.info/gui/#!/bytag/{s}\nrbtmu\trbtmu\trbt.asia/mu/search/text/{s}/\nrdvcb romajidesuvcb\tRomajidesu Vocabulary\twww.romajidesu.com/?m=dictionary&a=lookup&w={s}\nrealo\tRealo\trealo.com/search?q={s}\nrebel\tREBEL.pl\twww.rebel.pl/e4u.php/1,ModProducts/Search?search[submit]=1&search[phrase]={s}\nrebuy\treBuy.de Kaufen\twww.rebuy.de/kaufen/suchen?q={s}\nrecon\tWatch Recon\twww.watchrecon.com/?query={s}\nredis\tRedis Command Reference\tredis.io/commands/{s}\nregex\tRegular Expression Library\twww.regexlib.com/Search.aspx?k={s}\nrepum\tRepositorium University of Minho\trepositorium.sdum.uminho.pt/simple-search?query={s}\nresow resowiki resonitewiki\tResonite Wiki\twiki.resonite.com/index.php?search={s}\nretro\tRetroPie\tretropie.org.uk/forum/search?term={s}&in=titlesposts&matchWords=all&sortBy=relevance&sortDirection=desc&showAs=posts\nretty\tRetty\tretty.me/restaurant-search/search-result/?free_word_category={s}\nrevau\tReverse Australia\twww.reverseaustralia.com/search.php?search={s}\nrevef reenfr reversoenfr reversofren\tReverso English - French\tdictionary.reverso.net/english-french/{s}\nrevgf\tReverso (German-French)\tdictionary.reverso.net/german-french/{s}\nrexel\tRexel\twww.rexel.de/search/?text={s}\nrgate researchgate\tResearchGate\twww.researchgate.net/search/publications?q={s}\nrhino\tFood4Rhino\twww.food4rhino.com/browse?searchText={s}\nrhydo\trhydoLABZ\twww.rhydolabz.com/advanced_search_result.html?keyword={s}\nright\trightrelevance\twww.rightrelevance.com/search/articles?query={s}\nriten reviten\tReverso Context (iten)\tcontext.reverso.net/translation/italian-english/{s}\nritru\tReverso Context\tcontext.reverso.net/translation/italian-russian/{s}\nrmail\tRoyal mail tracking ID\twww.royalmail.com/track-your-item#/tracking-results/{s}\nrmelb\tr/Melbourne\twww.reddit.com/r/melbourne/search?q={s}&restrict_sr=on&sort=relevance&t=all\nroget\tRoget's Hyperlinked Thesaurus\twww.roget.org/scripts/qq.php?seekword={s}\nrostr\tDisney Rostr\trostr.disney.com/search_results?query={s}\nrot13\tDecode\tdecode.org/?q={s}\nrozet\tRozet Haber\trozethaber.com/search/{s}\nrpcs3\tRPCS3 Wiki\twiki.rpcs3.net/index.php?title=Special%3ASearch&search={s}\nrseek\tRSeek\twww.rseek.org/?q={s}\nrsssh\tRSSsearchhub\twww.rsssearchhub.com/feeds/?search={s}\nrsvce\tBibleGateway: Revised Standard Version Catholic Edition\twww.biblegateway.com/passage/?search={s}&version=RSVCE\nrtboi\tBinding of Isaac subreddit\twww.reddit.com/r/bindingofisaac/search?q={s}&restrict_sr=on\nrtikb\tRTI Knowledge Base\tcommunity.rti.com/search/kb/{s}\nrusta\tRusta\twww.rusta.com/se/Sok/{s}/\nrustn\tRust Nightly Standard Library Documentation\tdoc.rust-lang.org/nightly/std/?search={s}\nruten\truten\tfind.ruten.com.tw/search/s000.php?enc=u&searchfrom=searchf&k={s}&t=0\nrwiki\tThe Reader Wiki\tthereaderwiki.com/en/{s}\nryans\tRyans Computers\tryanscomputers.com/catalogsearch/result/?q={s}\nryear\tReddit (past year (and more))\twww.reddit.com/search?q={s}&t=year\nryfma\tRyfma\tryfma.com/search/{s}\ns-off ssoff\tDuckDuckGo Safe Search Off\tduckduckgo.com/?q={s}&kp=-2\nsaavn\tSaavn\twww.jiosaavn.com/search/{s}\nsalam\tSalam\tsalamtm.blogspot.com/search/?term={s}\nsalix\tSalixOS\twww.salixos.org/wiki/index.php/Special:Search?search={s}\nsalon\tSalon.com\twww.salon.com/search/{s}\nsalsa\tDebian Salsa\tsalsa.debian.org/search?search={s}\nsamba\tSamba Wiki\twiki.samba.org/index.php?title=Special:Search&search={s}&go=Go\nsapdl\tSAP Downloads\tlaunchpad.support.sap.com/#/softwarecenter/search/{s}\nsapna\tSapnaOnline\tsapnaonline.com/general-search?searchkey={s}\nsarna\tSarna\twww.sarna.net/wiki/index.php?search={s}\nscala scaladoc scalalang\tScala doc\twww.scala-lang.org/api/current/?search={s}\nschuh\tSchuh\twww.schuh.co.uk/results.aspx#st={s}\nscifi wwend\tWorlds Without End\twww.worldswithoutend.com/searchwwe.asp?st={s}\nscipy\tSciPy\tdocs.scipy.org/doc/scipy/search.html?q={s}&check_keywords=yes&area=default\nsconj conjes\tSpanishDict - Conjugate\twww.spanishdict.com/conjugate/{s}\nscoop\tScoop\tscoop.sh/#/apps?q={s}\nscore\tIMSLP (Petrucci Music Library)\timslp.org/index.php?search={s}\nscots\tscots dictionary\twww.dsl.ac.uk/results/{s}\nscout\tscout.com\twww.scout.com/news?query={s}\nscuba\tScuba.com\twww.scuba.com/resources/search1.aspx?Action=Search&Search={s}\nsdict spanish spandict spanishd spanishdict\tSpanishDict\twww.spanishdict.com/translate/{s}\nsears\tSears\twww.sears.com/shc/s/search_10153_12605?keyword={s}\nsenta sentireascoltare\tSentire Ascoltare\tsentireascoltare.com/?s={s}\nsfbok\tScience Fiction Bokhandeln\twww.sfbok.se/search?keys={s}\nshout\tShoutMeLoud\twww.shoutmeloud.com/?s={s}\nshura\tSheffield Hallam University Research Archive (SHURA)\tshura.shu.ac.uk/cgi/facet/simple2?q={s}\nsiabr\tDevo Atender?\tbr.shouldianswer.net/numero-de-telefone/?q={s}\nsigma\tSigma Aldritch Catalog\twww.sigmaaldrich.com/catalog/search?interface=All&term={s}\nsimpl\tSimply Recipes\twww.simplyrecipes.com/?s={s}\nsinga\tSinga\tsinga.com/search/results/{s}\nsisku sutysisku\tla sutysisku\tla-lojban.github.io/sutysisku/en/#sisku/{s}\nsitag\tSITAG - swiss style at work\twww.sitag.ch/suchen/?tx_indexedsearch[sword]={s}\nsjcpl\tSt. Joeseph Co. Public Library\tstjos.sjcpl.lib.in.us/search/?searchtype=X&SORT=D&searcharg={s}\nsk98q\tsk98q\twiki.sk89q.com/w/index.php?title=Special:Search&profile=default&search={s}&fulltext=Search\nskill skillshare\tSkillshare\twww.skillshare.com/search?query={s}\nslang\tThe Online Slang Dictionary\tonlineslangdictionary.com/definition+of/{s}\nslate\tSlate\twww.slate.com/search.html#search={s}\nslcpl\tSalt Lake City Public Library\tcatalog.slcpl.org/search/searchresults.aspx?term={s}\nslink springer springerfree springerlink\tSpringer Link\tlink.springer.com/search?query={s}\nsmart\tSmarticular\twww.smarticular.net/?s={s}\nsmgsm smogon\tSmogon Dex Sun and Moon\twww.smogon.com/dex/sm/pokemon/{s}\nsmime\tPosteo S/MIME Certificate Search\tapi.posteo.de/v1/public-keys/{s}?type=smime\nsmite\tSmite Wiki\tsmite.gamepedia.com/index.php?search={s}&title=Special:Search&go=Go\nsniff\tWebsniffer\twebsniffer.cc/?url={s}\nsnort\tSnort\twww.snort.org/search?query={s}\nsnotr\tSnotr\twww.snotr.com/search/?search={s}\nsocvi\tstackoverflow.com\tstackoverflow.com/search?q=[labwindows]+{s}\nsojob\tStackOverflow Jobs\tstackoverflow.com/jobs?q={s}\nsoloj\tSOLO journals\tsolo.bodleian.ox.ac.uk/primo-explore/search?query=any,contains,{s}&tab=local&search_scope=LSCOP_ALL&vid=SOLO&facet=rtype,include,journals&lang=en_US&offset=0\nsonet\tSo-net\twww.so-net.ne.jp/search/web/?query={s}\nspare\tSpareRoom\twww.spareroom.co.uk/flatshare/flatshare_detail.pl?flatshare_id={s}\nspele\tspele.nl\tspele.nl/zoeken/?q={s}\nspeur\tSpeurders\twww.speurders.nl/overzicht/?query={s}\nspice\tSpiceworks Community\tcommunity.spiceworks.com/search?query={s}\nspics\tSite Pictures\tsite.pictures/search/images/?q={s}\nsppit\tStartpage safeoff ita\tstartpage.com/do/search?prf=77fe802d54508e9ee48b88624be6da56&cat=web&query={s}\nsprkr\tSpreaker\twww.spreaker.com/search?query={s}\nsqlsh\tSQL.sh\tsql.sh/?s={s}&submit=Rechercher\nsrtop\tSubreddit sorted top/ all time\twww.reddit.com/r/{s}/top/?sort=top&t=all\nssaft\tStrange Stuff And Funky Things\tssaft.com/Blog/dotclear/?q={s}\nssbno\tStatistisk Sentralby - Statistics Norway\twww.ssb.no/sok?sok={s}\nssnap\tSoundsnap\twww.soundsnap.com/search/audio/{s}/score\nssoar\tSSOAR\twww.ssoar.info/ssoar/discover?query={s}\nssptv\tSSPTV\twww.ssptv.com/?s={s}\nssses\tSimilarSiteSearch (es)\twww.similarsitesearch.com/es/sitio/{s}\nstabs songsterr\tSongsterr\twww.songsterr.com/a/wa/search?pattern={s}\nstart\tstartpage.com\twww.startpage.com/do/dsearch?query={s}\nstats\tStatistics By Jim\tstatisticsbyjim.com/?s={s}\nstdoc\tStata 14 help\twww.stata.com/help.cgi?{s}\nsteal\tStealEngine\twww.stealengine.com/?q={s}\nstern\tStern\twww.stern.de/action/3000116/search?query={s}\nstreg steamkey\tSteam Key Redemption\tstore.steampowered.com/account/registerkey?key={s}\nstrib\tStar Tribune\twww.startribune.com/search/?q={s}\nstsde\tSpreadthesign\twww.spreadthesign.com/de.de/search/?q={s}\nstupi\tStupidedia\twww.stupidedia.org/stupi?title=Spezial:Suche&search={s}\nsu.me\tSerial Updates\twww.serialupdates.me/?s={s}\nsudoc\tSudoc\twww.sudoc.abes.fr//DB=2.1/TTL=1/CMD?ACT=SRCHA&IKT=1016&SRT=RLV&TRM={s}\nsuper coobook\tChef Supermarket\tsupermarket.chef.io/cookbooks?utf8=%E2%9C%93&q={s}\nswars\tSummonerswar\tsummonerswar.wikia.com/wiki/Special:Search?query={s}\nswoop swoopge\tSwoop.ge discounts in Georgia\twww.swoop.ge/search?query={s}\nsyear\tStartpage (this year)\tstartpage.com/do/metasearch.pl?query={s}&with_date=y\nsympy\tSymPy Gamma\twww.sympygamma.com/input/?i={s}\nsynde\tSynonyme.de\tsynonyme.de/{s}/\nsynpl\tSynonimy.pl\twww.synonimy.pl/synonim/{s}\nsysef\tSystranet English-French\twww.systranet.com/fr/fr/dictionary/english-french/{s}?\nsysfe\tSystranet French-English\twww.systranet.com/fr/fr/dictionary/french-english/{s}?\ntab4u\ttab4u\twww.tab4u.com/resultsSimple?tab=songs&type=song&q={s}\ntabsb\tUltimate Guitar (band)\twww.ultimate-guitar.com/search.php?search_type=band&value={s}\ntails\tTails - The Amnesic Incognito Live System\ttails.boum.org/ikiwiki.cgi?P={s}\ntalky\tTalky.io\ttalky.io/{s}\ntanks\tTank Encyclopedia\twww.tanks-encyclopedia.com/?s={s}\ntanum\tTanum\twww.tanum.no/tanum/search/search.action?query={s}\ntapas\tTapas\ttapas.io/search?q={s}\ntaste\tTaste.com.au\twww.taste.com.au/search-recipes/?q={s}\ntayda\tTayda Electronics\twww.taydaelectronics.com/catalogsearch/result/?q={s}\ntbuff\tTechnoBuffalo\twww.technobuffalo.com/search-results/?q={s}\ntcnet\tTedCurran.net\ttedcurran.net/?s={s}\ntcode\tTCodeSearch\twww.tcodesearch.com/tcodes/search?q={s}\ntdegr\tTDE Game Reference\twww.ulisses-regelwiki.de/index.php/search.html?keywords={s}\nteded\tTedEd\ted.ted.com/search?utf8=%E2%9C%93&qs={s}\ntekno\tTeknosains\tteknosains.com/search?q={s}:\ntelch\tSearch.ch Phonebook (Switzerland)\ttel.search.ch/?q={s}\ntelsu\tTelsu.fi\twww.telsu.fi/{s}\ntenor\ttenor\ttenor.com/search/{s}\nterat\tteratail\tteratail.com/questions/search?q={s}&conditions=and\ntesco\tTesco UK\twww.tesco.com/groceries/product/search/default.aspx?searchBox={s}\ntf2bp backpack\tBackPack.tf\tbackpack.tf/id/{s}\ntfdde\tThe Free Dictionary DE\tde.thefreedictionary.com/{s}\ntfopr\tTerraform Openstack Resource Docs\twww.terraform.io/docs/providers/openstack/r/{s}.html\ntgtau targetau\tTarget Australia\twww.target.com.au/search?text={s}\nthree\tThree\twww.three.co.uk/Search/?q={s}\ntibub\tTIBUB OPAC Hannover\topac.tib.uni-hannover.de/DB=1/SET=1/TTL=1/CMD?ACT=SRCHA&IKT=1016&SRT=YOP&TRM={s}\ntidal\tTidal\ttidal.com/search/?q={s}\ntilde\tLleva Tilde\tllevatilde.es/palabra/{s}\ntlgrm\tTelegram\tweb.telegram.org/#/im?p={s}\ntmark\tJustia.com trademarks\ttrademarks.justia.com/search.php?q={s}\ntorob\tTorob\ttorob.com/search/?query={s}\ntosdr\tTerms of Service; Didn't Read\ttosdr.org/search/{s}\ntouts\tTouts\twww.touts.com.br/arts?search={s}\ntoxif\tToxIf, Instagram Online Web Viewer\twww.toxif.com/tags/{s}\ntrail\tTrail And Mountain\twww.trailandmountain.co.uk/search?q={s}\ntrakt\tTrakt\tapp.trakt.tv/search?m=media&q={s}\ntranz\tWebsite Tranzizzle\tgizoogle.net/tranzizzle.php?search={s}&se=Go+Git+Dis+Shiznit\ntrash\tTrashmail\twww.trashmail.de/?search={s}\ntrfde transfermarkt\ttransfermarkt.de\twww.transfermarkt.de/schnellsuche/ergebnis/schnellsuche?query={s}&x=0&y=0\ntroll\tTroll And Toad\twww.trollandtoad.com/products/search.php?searchmode=basic&search_words={s}\ntrome\tTrome\ttrome.pe/buscar/?query={s}\ntrove\tTrove - National Library of Australia\ttrove.nla.gov.au/result?q={s}\ntunef tunefind\tTunefind\twww.tunefind.com/search/site?q={s}\nturbo\tThe Turbo Forums\twww.theturboforums.com/search/153518/?q={s}\ntutti\twww.tutti.ch\twww.tutti.ch/de/li/ganze-schweiz?q={s}\ntuxdb\tTuxDB\ttuxdb.com/section/db&page=0&search={s}\ntvart\tiTunes TV Artwork Finder\tbendodson.com/projects/itunes-artwork-finder/index.html?entity=tvSeason&country=us&query={s}\ntview tradingview\tTradingView\twww.tradingview.com/chart/?symbol={s}\ntweak\tTweakers\ttweakers.net/zoeken/?keyword={s}\ntwich\tTwitch TV\twww.twitch.tv/search?query={s}\ntwiki\tTrove Wikia\ttrove.wikia.com/wiki/Special:Search?query={s}\ntwmet\tTwitchmetrics\twww.twitchmetrics.net/search?q={s}\ntypo3\ttypo3.org\ttypo3.org/search/?tx_solr[q]={s}\ntyurl\tTinyUrl\ttinyurl.com/create.php?source=indexpage&url={s}&submit=Make+TinyURL!&alias=\nucern\tuCern\tsearch.ucern.com/search?cp=connect&q={s}\nucpjp uncyc unwiki uncyclopedia\tUncyclopedia\ten.uncyclopedia.co/w/index.php?search={s}\nudemy\tUdemy\twww.udemy.com/courses/search/?q={s}\nuembb\tBlackboard UEM\tuem.blackboard.com/{s}\nukeys\tUbuntu keyserver\tkeyserver.ubuntu.com/pks/lookup?search={s}&fingerprint=on&hash=on&op=vindex\nukiki\tUkikipedia\tukikipedia.net/mediawiki/index.php?search={s}\nuklaw\tUK Legislation (Official Archive)\twww.legislation.gov.uk/all?title={s}\nukppp\tuk.pcpartpicker.com\tuk.pcpartpicker.com/search/?cc=uk&q={s}\nuline\tUline\twww.uline.com/Product/AdvSearchResult?keywords={s}\num3bd\tUm3bd\tum3bd.free.fr/?s={s}\numass\tUMass Amherst\twww.umass.edu/search/#stq={s}&stp=1\numelb\tUniversity of Melbourne\tsearch.unimelb.edu.au/?q={s}\numich\tUniversity of Michigan\tumich.edu/search/keywords/{s}/\nunfpa\tunfpa.org\twww.unfpa.org/search/node/{s}\nunima\tUni Mannheim\twww.uni-mannheim.de/suche/?tx_solr[q]={s}\nunity\tUnity\tunity3d.com/search?gq={s}\nunogs\tuNoGS\tunogs.com/search/?q={s}\nunpkg\tunpkg\tunpkg.com/{s}\nunspl unsplash\tunsplash.com\tunsplash.com/search?utf8=%E2%9C%93&keyword={s}\nupses\tUPS Spain\twww.ups.com/track?loc=es_ES&tracknum={s}\nureka\tUreka: Earth Heart Communityure\twww.ureka.org/search?loader=1&q={s}\nusite\tUsite.hu\tusite.hu/{s}\nusydl\tUsyd Library\tusyd.summon.serialssolutions.com/search?q={s}\nutdol uptodate\tUpToDate\twww.uptodate.com/contents/search?search={s}\nutleg\tUtah State Legislature\tle.utah.gov/solrsearch.jsp?request={s}\nutlib uoftlib\tUniversity of Toronto Libraries\tonesearch.library.utoronto.ca/onesearch/{s}//\nuwiki\tUbuntu Wiki\twiki.ubuntu.com/Home?action=fullsearch&context=180&value={s}\nuwlib\tUniversity of Wisconsin Libraries\tsearch.library.wisc.edu/search/catalog?q={s}\nvagas\tVAGAS.com.br\twww.vagas.com.br/vagas-de-{s}?\nvajeh\tVajehyab\tvajehyab.com/?q={s}\nvajje\tVajje\twww.vajje.com/vajje/search/index?query={s}\nvalve\tValve Developer Wiki\tdeveloper.valvesoftware.com/w/index.php?title=Special:Search&search={s}\nvaski\tVaski-kirjastot\tvaski.finna.fi/Search/Results?lookfor={s}\nvat19\tVat19\twww.vat19.com/products/search?q={s}\nvault falloutlore\tThe Vault Fallout Wiki\tfallout.gamepedia.com/index.php?search={s}\nvbox7\tVbox7\twww.vbox7.com/search/?q={s}\nveloz\tDiario Veloz\twww.diarioveloz.com/contenidos/resultado.html?text={s}\nverbs verbcat\tVerbs.cat\twww.verbs.cat/ca/conjugacio.html?infinitive={s}\nverge theverge\tThe Verge\twww.theverge.com/search?q={s}\nverse biblecom youversion\tBible YouVersion\twww.bible.com/search/bible?q={s}\nvggde\tviagogo.de\twww.viagogo.de/searchResults.aspx?SearchText={s}\nvgguk\tviagogo.co.uk\twww.viagogo.co.uk/searchResults.aspx?SearchText={s}\nvgmdb\tVgmdb\tvgmdb.net/search?q={s}\nvhunt visualh\tvisualhunt.com\tvisualhunt.com/search/instant/?q={s}\nvibed\tvibe.d Documentation\tvibed.org/api/search?q={s}\nvidal\tVIDAL\twww.vidal.fr/recherche.html?query={s}/\nvidea\tSeznam Videa\tvidea.seznam.cz/?q={s}\nviden\tVidenskab.dk\tvidenskab.dk/search/+{s}\nvimeo\tVimeo\tvimeo.com/search?q={s}\nvipon\tVipon\twww.vipon.com/promotion/index?search={s}\nvlive\tV LIVE\twww.vlive.tv/search/all?query={s}\nvocab whats vocabulary\tVocabulary\twww.vocabulary.com/dictionary/{s}\nvoced\tVOCED\twww.voced.edu.au/search/apachesolr_search/{s}\nvogue\tVogue.com\twww.vogue.com/?s={s}\nvoice gvoice\tGoogle Voice\twww.google.com/voice#search/{s}\nvoicy\tVoicy Network\twww.voicy.network/clips/search?search={s}\nvrtnu\tVRT NU\twww.vrt.be/vrtnu/zoeken/#query={s}\nvtech\tVirginia Tech\tsearch.vt.edu/search/pages.html;sa=Search&q={s}\nvtkcd\tVisualization Toolkit (VTK) class documentation (devel)\twww.vtk.org/doc/nightly/html/class{s}.html\nwalky\tWalkypedia\twalkypedia.wikia.com/wiki/Special:Search?query={s}\nwalla wallh wallbase wallhaven wallheaven\tWallhaven Alpha\twallhaven.cc/search?q={s}\nwbafc\tWest Bromwich Albion F.C.\twww.wba.co.uk/search/?q={s}\nwcach\tWorld Cube Association Championships\twww.worldcubeassociation.org/competitions?utf8=%E2%9C%93&region={s}&search=&state=present&year=all+years&display=list\nwccls\tWashington County Cooperative Library Services\tcatalog.wccls.org/polaris/search/searchresults.aspx?term={s}\nwdrde\tWestdeutscher Rundfunk\twww1.wdr.de/suche/index.jsp?q={s}\nwebmd\tWebMD\twww.webmd.com/search/search_results/default.aspx?query={s}\nwebst\tWebstaurantStore\twww.webstaurantstore.com/search/{s}.html\nweibo\tSina Weibo\ts.weibo.com/weibo/{s}?frm=opensearch\nwfdep\tweltfussball.de (trainer)\twww.weltfussball.de/suche/?q={s}&kind=1\nwfdet\tweltfussball.de\twww.weltfussball.de/suche/?q={s}&kind=2\nwhale\tWhale browser Store\tstore.whale.naver.com/search/{s}\nwhich\tWhich\twww.which.co.uk/search?asug=&mainresult=mainresult:yes&intcmp=GNH-Search&w={s}\nwhois\tDomaintools Whois\twhois.domaintools.com/{s}\nwikia\tWikia\tcommunity-search.fandom.com/wiki/Special:Search?search={s}\nwikit wikitravel\tWikitravel\twikitravel.org/en/Special:Search?search={s}&go=Go\nwiley\tWiley Online Library\twww.onlinelibrary.wiley.com/action/doSearch?AllField={s}\nwilko\twilko\twww.wilko.com/search?q={s}\nwillh\tThe Will Will Web\tblog.miniasp.com/search.aspx?q={s}\nwinfu\tWinFuture\twinfuture.de/suche/?q={s}\nwired\tWired\twww.wired.com/search/?q={s}&page=1&sort=score\nwitpl\twiktionary pl\tpl.wiktionary.org/wiki/{s}\nwmdns\tWhat's My DNS\twww.whatsmydns.net/#A/{s}\nwmeta\tWikimedia Meta-Wiki\tmeta.wikimedia.org/w/index.php?title=Special:Search&search={s}\nwogch\tWorld of Games\twww.wog.ch/index.cfm/search/type/Games/term/{s}\nwolsv\tWatchtower Online Library (Swedish)\twol.jw.org/wol/finder?wtlocale=Z&q={s}\nwoord\tWoorden.org\twww.woorden.org/woord/{s}\nworms\tWorms Knowledge Base\tworms2d.info/?title=Special:Search&search={s}&go=Go\nwotif\tWotif\twww.wotif.com/search/TextSearch?searchTerms={s}\nwowch\tWorld of Whisky\twww.worldofwhisky.ch/suche?controller=search&orderby=position&orderway=desc&search_query={s}&submit_search=Search\nwowdb\tWord of Warcraft Database - WOWDB\twww.wowdb.com/search?search={s}\nwowfr wowheadfr\tWowhead\tfr.wowhead.com/search?q={s}\nwowhr\tWowhead Russian\tru.wowhead.com/search?q={s}\nwpacf\tAdvanced Custom Fields (WordPress)\tsupport.advancedcustomfields.com/forums/search?bbp_search={s}\nwpbeg\tWP Beginner\twww.wpbeginner.com/search/?q={s}\nwpdev\tWordPress Code Reference\tdeveloper.wordpress.org/?s={s}\nwpvip\tWordPress VIP\tvip.wordpress.com/?s={s}\nwpzen\tWPzen\twpzen.pl/?s={s}\nwrand\tWikipedia Random in Category\ten.wikipedia.org/wiki/Special:RandomInCategory/{s}\nwrden wrdeen\tWordReference (deen)\twww.wordreference.com/deen/{s}\nwshfa\tFarsi WikiShia\tfa.wikishia.net/index.php?search={s}\nwtest\tStiftung Warentest\twww.test.de/suche/?q={s}\nwtoon webtoon webtoons\tWEBTOON\twww.webtoons.com/search?keyword={s}\nwuage\twuage\ts.wuage.com/product/search?keywords={s}\nwwiki\tWegenwiki\twww.wegenwiki.nl/index.php?search={s}&title=Speciaal:Zoeken\nwwoof\tWwoof.net\twww.wwoof.net/?s={s}\nxende\tXenharmonie-Wiki\tde.xen.wiki/index.php?search={s}\nxiami\tXiami\twww.xiami.com/search?key={s}\nxkcdb\tXKCDB: The #xkcd quotes database\twww.xkcdb.com/?search={s}\nxkcdn\tXKCD Number\txkcd.com/{s}/\nxuser twitters twitteruser\tTwitter User\tx.com/{s}\nxwiki\tXWiki\twww.xwiki.org/xwiki/bin/view/Main/Search?text={s}\nyabla\tYabla Chinese\tchinese.yabla.com/chinese-english-pinyin-dictionary.php?define={s}\nyamgo\tYamgo TV\tyamgo.com/search?q={s}\nyeggi\tYeggi\twww.yeggi.com/q/{s}/\nyidio\tYidio\twww.yidio.com/{s}\nymail\tYahoo Mail\tmail.yahoo.com/d/search/keyword={s}\nynews\tYahoo! News\tnews.search.yahoo.com/news/search?ei=UTF-8&fr=news-us-ss&c=&p={s}\nyouai\tYou.com\tyou.com/search?q={s}\nyouku\tYouku\twww.soku.com/search_video/q_{s}\nyours\tyours.org\twww.yours.org/search?q={s}\nyoutv\tYouTV\twww.youtv.de/suche?search[q]={s}\nytmnd\tYTMND\tytmnd.com/search?q={s}\nzameq\tZAM - EQ\teverquest.allakhazam.com/search.html?q={s}\nzavvi\tZavvi\twww.zavvi.com/elysium.search?search={s}\nzdnet\tZDNet\twww.zdnet.com/search?q={s}\nzdoom\tZDoom Wiki\tzdoom.org/w/index.php?search={s}\nzedat\tZEDAT\twww.zedat.fu-berlin.de/FAQ?q={s}\nzehrs\tZehrs Markets\twww.zehrs.ca/search/?search-bar={s}\nzetax\tZetax.net\tzetax.net/search/?q={s}\nzurbf zurbfoundation\tZurb Foundation\tfoundation.zurb.com/docs//?q={s}:\n0to255\t0to255\t0to255.com/{s}\n1gabba\t1gabba\t1gabba.net/frontpage?title={s}\n3dbrew\t3DBrew\t3dbrew.org/wiki/Special:Search?search={s}&go=Go\n3druck\t3Druck.com\t3druck.com/?s={s}\n3dware\tSketchup 3D Warehouse\t3dwarehouse.sketchup.com/search.html?q={s}\n4chanb\t4chan Boards\t4chan.org/b/{s}\n4chint\t4chan international board\tboards.4chan.org/int/catalog#s={s}\n4chr9k\t4chan robot board\tboards.4chan.org/r9k/catalog#s={s}\n4plebs\t4plebs Archive\tarchive.4plebs.org/_/search/text/{s}/\n4sound\t4Sound\twww.4sound.dk/search/{s}\nabbott\tAbbott\twww.jobs.abbott/us/en/search-results?keywords={s}\nactuly\tactuly\twww.actuly.fr/?s={s}\nacwiki\tAssassin's Creed Wiki\tassassinscreed.fandom.com/wiki/Special:Search?query={s}\nadagio\tAdagio Teas\twww.adagio.com/search/index.html?query={s}\naddons\tPrestaShop Addons\taddons.prestashop.com/fr/recherche?search_query={s}\nadidas\tadidas\twww.adidas.fr/search?q={s}\nadsabs\tSAO/NASA Astrophysics Data System\tadsabs.harvard.edu//cgi-bin/basic_connect?qsearch={s}\nadsref\tNASA ADS Bibliographical reference search\tadsabs.harvard.edu/cgi-bin/nph-abs_connect?db_key=ALL&bibcode={s}\nadzuna\tAdzuna\twww.adzuna.co.uk/jobs/search?q={s}\nafcind\tAFC Industries\twww.afcindustries.com/products/search.aspx?search={s}\nafinna\taalto.finna.fi\taalto.finna.fi/Search/Results?lookfor={s}\nafpubs\tU.S. Air Force Forms and Publications\twww.e-publishing.af.mil/index.asp?txtSearchWord={s}&rdoFormPub=rdoPub\nagames\tAnaitGames\twww.anaitgames.com/buscador.php?search={s}\nahrefs\tahrefs\tahrefs.com/site-explorer/overview/v2/subdomains/recent?target={s}\naijobs\tai-jobs.net\tai-jobs.net/?search_keywords={s}\nairbnb\tairbnb\twww.airbnb.com/s/{s}\naladin\taladin\twww.aladin.co.kr/search/wsearchresult.aspx?SearchTarget=All&SearchWord={s}\nalfred\tAlfred\twww.alfredapp.com/search/?q={s}\nalight\tAlight\tcareers.alight.com/search-results?keywords={s}\nallbiz\tAllBiz\twww.all.biz/search/goods/?q={s}\nalpine\tAlpine packages\tpkgs.alpinelinux.org/packages?name={s}\naltium\tAltium\ttechdocs.altium.com/search/wikinode/{s}\nalugha\talugha\talugha.com/search?q={s}\nalzask\tAlza.sk\twww.alza.sk/search.htm?exps={s}\nameblo\tAmeblo\tsearch.ameba.jp/search.html?q={s}\namiami\tAmiami\twww.amiami.com/eng/search/list/?s_keywords={s}\naminet\tAminet\taminet.net/search?query={s}\namoeba\tAmeoba music\twww.amoeba.com/search/all/?s={s}\nampnet\tAuto-Medienportal.Net\twww.auto-medienportal.net/artikel/quicksearch/?searchterm={s}\namusic\tAmazon Music\tmusic.amazon.com/search/{s}\namwiki wikiam\tAmharic Wikipedia\tam.wikipedia.org/w/index.php?search={s}\nanaped anarchopedia\tAnarchopedia\tanarchopedia.org/Special:Search?search={s}\nandpol\tAndroid Police\twww.androidpolice.com/search/?q={s}\nanevry\tAnevry\twww.anevry.com/?s={s}\nanibin\tanibin\tanibin.blogspot.com/search?q={s}\nanifit\tDie Katzothek | Gesundes und artgerechtes Katzenfutter von Anifit\tkatzothek.provital.com/content/partners/katzothek/futtershop/de/article_search?article_name={s}\nanobii\tanobii\twww.anobii.com/search?s=1&keyword={s}\nanulib\tThe Australian National University Library\tanu.summon.serialssolutions.com/search?q={s}\naparat\tAparat\twww.aparat.com/result/{s}\nappcel\tAppcelerator API Docs\tdeveloper.appcelerator.com/apidoc/search/mobile/latest?q={s}\naprsfi\taprs.fi\taprs.fi/#!mt=roadmap&z=11&call=a/{s}&timerange=3600&tail=3600\naqasha\taqasha\taqasha.com/search?q={s}\narabic\tArabic dictionary\twww.perseus.tufts.edu/hopper/morph?l={s}&la=ar\naramex\tAramex Tracking\twww.aramex.com/track-results-multiple.aspx?ShipmentNumber={s}\narcdev\tArcgis Developers\tdevelopers.arcgis.com/search/?q={s}\narcdoc\tArcGIS Documentation\tdoc.arcgis.com/search/?q={s}\narcgis\tArcGIS Online\twww.arcgis.com/home/search.html?q={s}\narchjp\tArchWikiJP\twiki.archlinux.jp/index.php?search={s}\narchpl\tarchlinux wiki pl\twiki.archlinux.org/index.php/{s}_(Polski)\narea51\tArea51\tdiscuss.area51.stackexchange.com/search?q={s}\nareena\tYle Areena\tareena.yle.fi/hae?q={s}&service=tv\nartede\tArte (DE)\twww.arte.tv/de/search/?q={s}&page=1\nartist\tartcyclopedia.com (artists)\twww.artcyclopedia.com/scripts/tsearch.pl?type=1&t={s}\nascent\tAscent\twww.ascent.co.nz/search.aspx?query={s}&sortBy=products\naskmen\tAskMen\tca.askmen.com/search?q={s}\nasoiaf awoiaf\tA Wiki of Ice and Fire\tawoiaf.westeros.org/index.php?search={s}\nastray\tAstray Recipes\twww.astray.com/recipes/?search={s}\natcomp\tAT Computers\twww.atcmarket.cz/zbozi?hledani=true&zb={s}\natlaso\tAtlas Obscura\twww.atlasobscura.com/search?q={s}&kind=keyword\natlona\tAtlona\tatlona.com/?s={s}\natomio\tatom.io\tatom.io/packages/search?utf8=%E2%9C%93&q={s}\naurdel deltaco\taurdel\taurdel.com/se/en/catalogsearch/result/?q={s}\nausgov\taustralia.gov.au\taustralia.gov.au/search?collection=gov_all&coverage=all&num_ranks=3&extra_all_num_ranks=3&form=simple&query={s}\nausmed\tAusmed Education\twww.ausmed.com.au/sitesearch?q={s}\navanza\tAvanza\twww.avanza.se/sok.html?q={s}\navatar\tAvatar Wiki\tavatar.wikia.com/wiki/Special:Search?query={s}\navechi\tAvechi\tavechi.com/catalogsearch/result/?q={s}\nazlane\tAzur Lane Wiki\tazurlane.koumakan.jp/w/index.php?search={s}\nb4kids\tBiology4kids\twww.biology4kids.com/search.html?q={s}\nbailii\tBritish and Irish Legal Information Institute\twww.bailii.org/cgi-bin/sino_search_1.cgi?sort=rank&query={s}\nballot\tballotpedia.org\tballotpedia.org/wiki/index.php?search={s}\nbanned\tbanned.video\tbanned.video/?q={s}\nbatman\tBatman Wiki\tbatman.wikia.com/wiki/{s}\nbaygel\tBaygel\twww.baygel.de/baygel.php?query={s}\nbcbsla\tBlue Cross and Blue Shield of Louisiana\twww.bcbsla.com/searchresults?q={s}\nbchain\tblockchain.info\tblockchain.info/address/{s}\nbcsite\tBlueCoat Sitereview\tsitereview.bluecoat.com/sitereview.jsp#/?search={s}\nbcspca\tBC SPCA\twww.spca.bc.ca/search.html?q={s}\nbcwiki\tBitcoin Wiki\ten.bitcoin.it/w/index.php?title=Special:Search&search={s}\nbdeals\tBrad's Deals\twww.bradsdeals.com/search?query={s}\nbeebom\tBeebom\tbeebom.com/?s={s}\nbeezer\tBeezer\twww.beezer.com.au/search?type=product&q={s}\nbegeek\tBegeek\twww.begeek.fr/?s={s}\nbelkin\tBelkin\twww.belkin.com/us/search?text={s}\nbfm899\tBFM: The Business Radio Station\twww.bfm.my/podcast.html?qseaid={s}&pseaid=latest&iseaid=all&dsseaid=&deseaid=&tag=&prg=\nbiblio\tBiblio\tbiblio.com/search.php?keyisbn={s}\nbibnet\tBiblioNet\twww.biblionet.gr/main.asp?page=results&key={s}\nbijbel\tDe Bijbel\twww.debijbel.nl/zoeken/?q={s}&v=NBV&t=bible\nbike24\tBike24\twww.bike24.com/1.php?content=13&search={s}\nbinguk\tBing UK\tbing.co.uk/?q={s}\nbinnys\tBinny's Beverage Depot\twww.binnys.com/all/{s}\nbitaps\tBitaps\tbitaps.com/{s}\nbitref\tbitref\tbitref.com/{s}\nbiznar\tBiznar\twww.biznar.com/biznar/result-list/fullRecord:{s}\nbkadda\tBookAdda\twww.bookadda.com/general-search?searchkey={s}\nbleach\tBleach Wiki\tbleach.wikia.com/wiki/Special:Search?query={s}\nbluray\tBlu-ray.com\twww.blu-ray.com/search/?quicksearch=1&quicksearch_country=all&quicksearch_keyword={s}&section=bluraymovies\nbmonth\tBing (past month)\twww.bing.com/search?q={s}&filters=ex1:\"\"ez3\"\"\nboards\tBoards.ie\twww.boards.ie/search/submit/?query={s}\nbodeka\tbodeka.org\tbodeka.org/?s={s}\nbonnus\tBonnus\tbonnus.ulb.uni-bonn.de/Summon/Search?lookfor={s}&type=AllFields&submit=Suchen\nboulet\tbouletcorp\twww.bouletcorp.com/?s={s}\nbpanda\tBored Panda\twww.boredpanda.com/?s={s}\nbrands\tBrands of the world\twww.brandsoftheworld.com/search/logo?search_api_views_fulltext={s}\nbronco\tBronco Wine Company\tbroncowine.com/woocommerce-search/?cat_in=&rs={s}&search_in=product&search_other=product\nbsaber\tBeastSaber\tbsaber.com/?s={s}\nbstars bundles\tBundle Stars\twww.bundlestars.com/en/games?search={s}\nbswiki wikibs\tBosnian Wikipedia\tbs.wikipedia.org/w/index.php?search={s}\nbtname behindthename\tBehind the Name\twww.behindthename.com/names/search.php?terms={s}&type=\nbukkit\tBukkit Plugins Search\twww.curseforge.com/minecraft/bukkit-plugins/search?search={s}\nc64wde\tC64-Wiki (de)\twww.c64-wiki.de/index.php?title=Spezial:Suche&go=Seite&search={s}\ncamaro\tCamaro Forums @ Z28.com\twww.z28.com/search/search?keywords={s}&order=relevance\ncamlib\tUniversity of Cambridge Libraries iDiscover\tidiscover.lib.cam.ac.uk/primo-explore/search?query=any,contains,{s}&tab=cam_lib_coll&search_scope=SCOP_CAM_ALL&vid=44CAM_PROD&lang=en_US&offset=0\ncampus\tAccuCampus\taccucampus.net/search?q={s}\ncanlii\tCanLII\twww.canlii.ca/en/search/search.do?all={s}\ncapost\tCanada Post\twww.canadapost.ca//cpotools/apps/track/personal/findByTrackNumber?trackingNumber={s}\ncarjam\tCarJam\tcarjam.co.nz/car/?plate={s}\ncarmax\tCarMax\twww.carmax.com/search#FreeText={s}\ncarrot\tCarrot2 Clustering Engine\tsearch.carrot2.org/stable/search?source=web&view=folders&skin=fancy-compact&query={s}&results=100&algorithm=lingo\ncaschy\tCaschys Blog\tstadt-bremerhaven.de/?s={s}\ncbdoil\tCBD Oil Canada\tcbd-oil-canada.ca/?s=/{s}\nccheck\tCodecheck\twww.codecheck.info/product.search?q={s}&OK=Suchen\ncconst\tConseil Constitutionnel\trecherche.conseil-constitutionnel.fr/?q={s}\nccwiki\tComputerCraft Wiki\tcomputercraft.info/wiki/index.php?title=Special:Search&search={s}&go=Go\ncdende\tCambridge Dictionary English-German\tdictionary.cambridge.org/dictionary/english-german/{s}\ncdenes\tCambridge Dictionary English-Spanish\tdictionary.cambridge.org/dictionary/english-spanish/{s}\ncdgdic\tCambridge Dictionaries Online\tdictionary.cambridge.org/spellcheck/learner-english/?q={s}\ncdiver\tChronoDiver.com\tchronodivers.com/?s={s}\ncdkeys\tCDKeys\twww.cdkeys.com/catalogsearch/result/?q={s}\ncdondk\tCDON.com (Denmark/Danmark)\tcdon.dk/search?q={s}\ncdonfi\tCDON.com (Finland/Suomi)\tcdon.fi/search?q={s}\ncdonno\tCDON.com (Norway/Norge)\tcdon.no/search?q={s}\ncecmed\tCECMED\twww.cecmed.cu/search/node?keys={s}\nceekjp\tceek.jp\twww.ceek.jp/search.cgi?q={s}\nceneje\tCeneje.si\twww.ceneje.si/Iskanje/Izdelki?q={s}\ncensys\tCensys\twww.censys.io/ipv4?q={s}\nchabad\tChabad.org\twww.chabad.org/search/results.asp?searchWord={s}\nchange\tChange.org\twww.change.org/search?q={s}\ncharge\tInitial Charge\tinitialcharge.net/?s={s}\ncheese\tCheese\twww.cheese.com/?q={s}\nchefio chefdoc\tChef Docs\tdocs.chef.io/search.html#stq={s}&stp=1\nchemse\tChemistry StackExchange\tchemistry.stackexchange.com/search?q={s}\nchipdb\tmsarnoff.org ChipDB\twww.msarnoff.org/chipdb/{s}\nchoice\tChoice\twww.choice.com.au/search?q={s}\nchollo\tchollometro\twww.chollometro.com/search?q={s}\nchosun\tThe Chosun Ilbo\twww.chosun.com/nsearch/?query={s}\nciteul\tCikeULike\twww.citeulike.org/search/all?q={s}\nciupy3\tCan I Use Python 3?\tcaniusepython3.com/project/{s}\nclamps\tClamps\twww.encole.com/search/{s}\nclarks\tClarks\twww.clarks.co.uk/search/?text={s}\nclasfi\tClas Ohlson Finland\twww.clasohlson.com/se/search?text={s}\nclasno\tClas Ohlson Norge\twww.clasohlson.com/no/view/content/search?searchKey=All&search_prefix={s}\nclaude\tClaude\tclaude.ai/new?q={s}\ncljdoc\tcljdoc\tcljdoc.org/search?q={s}\nclubic\tClubic\twww.clubic.com/r/{s}\ncnrtla\tCNRTL\twww.cnrtl.fr/antonymie/{s}\ncnrtlc\tcnrtl concordance\twww.cnrtl.fr/concordance/{s}\ncnrtlm\tcnrtl morphologie\twww.cnrtl.fr/morphologie/{s}\ncnrtlp\tcnrtl proxemie\twww.cnrtl.fr/proxemie/{s}\ncnrtls\tcnrtl synonymie\twww.cnrtl.fr/synonymie/{s}\ncodata\tNIST Fundamental Physical Constants\tphysics.nist.gov/cgi-bin/cuu/Results?search_for={s}\ncode42\tCode42\tsupport.code42.com/Special:Search?search={s}\ncolloq\tColloq.io\tcolloq.io/search?query={s}\nconaff\tConsumer Affairs\twww.consumeraffairs.com/search.html?q={s}&cat=homepage\nconjfr\tconjugueur.reverso.net\tconjugueur.reverso.net/conjugaison-francais-verbe-{s}.html\nconrad\tConrad\twww.conrad.de/ce/de/Search.html?search={s}\ncooksc\tCook's Country\twww.cookscountry.com/search/?type=&q={s}\ncooksi\tCook's Illustrated\twww.cooksillustrated.com/search/results.asp?query={s}\ncorona\tCorona\tcoronalabs.com/?s={s}\ncosdna\tCosDNA (english)\twww.cosdna.com/eng/product.php?q={s}\ncostco\tCostco.com\twww.costco.com/CatalogSearch?storeId=10301&catalogId=10701&langId=-1&keyword={s}\ncrafty\tCrafty\tcrafty.gg/players?search={s}\ncrcode chromium\tChromium Code\tsource.chromium.org/search?q={s}&ss=chromium/chromium/src\ncrunch\tCrunchbase\twww.crunchbase.com/textsearch/?q={s}\ncrypto\tCrypto Stack Exchange\tcrypto.stackexchange.com/search?q={s}\ncsharp\tC# MSDN\tsocial.msdn.microsoft.com/Search/en-US?query={s}&Refinement=126&ac=8\ncsinfo\tCipher Suite Info\tciphersuite.info/search/?q={s}\ncsound\tcsounds\twww.csounds.com/manual/html/{s}.html\nctextd\tChinese Text Project Dictionary\tctext.org/dictionary.pl?if=en&char={s}\nctimes\tCollegiate Times\twww.collegiatetimes.com/search/?q={s}\ncuriac\tCuria (Case number)\tcuria.europa.eu/juris/liste.jsf?pro=&lgrec=en&nat=&oqp=&dates=&lg=&language=en&jur=C,T,F&cit=none,C,CJ,R,2008E,,,,,,,,,,true,false,false&num={s}&td=ALL&pcs=O&avg=&page=1&mat=or&jge=&for=&cid=114819\ncurian\tCuria (Name of the parties)\tcuria.europa.eu/juris/liste.jsf?pro=&nat=&oqp=&dates=&lg=&language=en&jur=C,T,F&cit=none,C,CJ,R,2008E,,,,,,,,,,true,false,false&td=ALL&pcs=O&avg=&page=1&mat=or&parties={s}&jge=&for=&cid=114819\ncursos\tGes Formacion\twww.gesformacion.es/buscar?controller=search&search_query={s}\ncvmcia\tConsulta de Documentos de Companhias Abertas (CVM)\tcvmweb.cvm.gov.br/SWB/Sistemas/SCW/CPublica/CiaAb/ResultBuscaParticCiaAb.aspx?CNPJNome={s}&TipoConsult=C\ncymath\tCymath\twww.cymath.com/answer.php?q={s}\ndaccaa\tDACCAA\tdaccaa.com/results/?q={s}\ndafont\tDaFont\twww.dafont.com/search.php?psize=m&q={s}\ndawiki\tDragon Age wiki\tdragonage.fandom.com/wiki/Special:Search?query={s}\ndbbook\tDouban (book)\tbook.douban.com/subject_search?search_text={s}&cat=1001\ndbread\tread.douban\tread.douban.com/search?q={s}\ndbwiki\tDEATH BATTLE Wiki\tdeathbattle.miraheze.org/w/index.php?title=Special:Search&search={s}\ndcwiki\tDC Wiki\tdc.wikia.com/wiki/Special:Search?search={s}\nddg-ai ddg-chat\tDuckDuckGo AI Chat\tduckduckgo.com/?q={s}&ia=chat&bang=true\nddg-es\tduckduckgo\tduckduckgo.com/?q={s}&kl=xl-es&kad=es_ES&ia=about\nddg-il\tDuckDuckGo Large Images\tduckduckgo.com/?q={s}&ia=images&iax=images&iaf=size:imagesize-large\nddg-it\tDuckDuckGo Italy\tduckduckgo.com/?q={s}&kl=it-it\nddgeue\tDuckDuckGo Estados Unidos\tduckduckgo.com/?kl=ue-es&q={s}\nddwiki\tOfficial Darkest Dungeon Wiki\tdarkestdungeon.wiki.gg/index.php?search={s}\ndeakin\tDeakin University Library\tlibrary.deakin.edu.au/search/?searchtype=X&SORT=D&searcharg={s}&searchscope=1\ndebian\tDebian\tsearch.debian.org/cgi-bin/omega?DB=en&P={s}\ndebmla\tDebian mailing list archives\tlists.debian.org/debian-{s}/\ndecode\tUrlDecode.org\turldecode.org/?text={s}&mode=decode\ndefkey\tdefkey\tdefkey.com/search?irq={s}\ndelcat\tDELCAT Discovery\tdelcat.worldcat.org/search?qt=wc_org_delcat&q={s}&scope=0&oldscope=0&wcsbtn2w=Search&fq=&dblist=1461,1542,638\ndelijn\tDe Lijn\twww.delijn.be/nl/zoekresultaten/index.html?searchtext={s}\ndellsp\tDell Support Search\twww.dell.com/support/search/us/en/19#q={s}&sort=relevancy\ndellst\tDell Support Service Tag\twww.dell.com/support/home/us/en/19/product-support/servicetag/{s}\ndelluk\tDell UK\twww.dell.com/en-uk/search/{s}\ndelphi\tDelphi Basics\twww.delphibasics.co.uk/RTL.asp?Name={s}\ndfiles\tDebian file search\tpackages.debian.org/search?section=all&arch=any&searchon=contents&keywords={s}\ndhdocs\tDockerhub docs\tdocs.docker.com/search/?q={s}\ndhgate\tDHGate\twww.dhgate.com/wholesale/search.do?act=search&supplierid=&isfactory=&sus=&searchkey={s}&catalog=#search\ndiablo\tDiablo Wiki\tdiablo.wikia.com/wiki/Special:Search?query={s}\ndictpl\tDict.pl\tdict.pl/dict?word={s}\ndictre\tdict.org\twww.dict.org/bin/Dict?Form=Dict1&Database=*&Strategy=re&Query=^{s}$\ndigi24\tDigi24\twww.digi24.ro/cautare?q={s}\ndikide\tdiki.pl/slownik-niemieckiego\twww.diki.pl/slownik-niemieckiego?q={s}\ndirble\tDirble\tdirble.com/search?q={s}\ndiscme\tDiscord Me\tdiscord.me/servers/1/{s}\ndisney\tDisney.com\tsearch.disney.go.com/?q={s}\ndistch\tDistrelec Schweiz\twww.distrelec.ch/search?q={s}\ndizint\tInternazionale.it\tdizionario.internazionale.it/cerca/{s}\ndjones\tDavid Jones\twww.davidjones.com/search?q={s}\ndlenes deeples deeplenes\tDeepl en-es\twww.deepl.com/translator#en/es/{s}\ndobber\tDobberHockey\tdobberhockey.com/?s={s}&orderby=post_date\ndocsrs docs.rs\tDocs.rs\tdocs.rs/releases/search?query={s}\ndocubu\tUbuntu Documentation\thelp.ubuntu.com/search.html?q={s}\ndomain ncheap\tNameCheap\twww.namecheap.com/domains/domain-name-search/results.aspx?domain={s}\ndomein\tDomeinwinkel\tdomeinwinkel.hosting/?domain={s}\ndorfor\tDorico forum\twww.steinberg.net/forums/search.php?keywords={s}&fid[0]=246\ndotlan\tDotlan EVE Maps\tevemaps.dotlan.net/search?q={s}\ndradio\tdradio.de\twww.deutschlandradio.de/text-und-audio-suche.287.de.html?search[submit]=1&search[word]={s}\ndremio\tdremio community\tcommunity.dremio.com/search?q={s}\ndrudge\tDrudge Report\twww.drudgereportarchives.com/dsp/search.htm?searchFor={s}\ndrupal\tDrupal\tdrupal.org/search/apachesolr_search/{s}\ndscsrv\tDiscord Servers\tdiscordservers.com/?term={s}\ndswiki\tDatenschutz-Wiki.de\twww.datenschutz-wiki.de/index.php?search={s}\nduckco duck.co\tduck.co\tduck.co/search/{s}\nduedil\tDuedil\twww.duedil.com/companies/search?query={s}&op=Companies\ndustin\tDustin.se\twww.dustin.se/search/{s}\ndvdupc\tDisc to Digital UPC\twww.dvdupc.com/find?find={s}\neasybi\tEasy-BI\teasy-bi.org/blog/?s={s}\nebates\tRakuten\twww.rakuten.com/search?term={s}&type=suggest\nebooki\tebooki.swiatczytnikow.pl\tebooki.swiatczytnikow.pl/szukaj/{s}\nebooko\tBooko (eBooks)\tbooko.com.au/products/search?product_type=3&q={s}\nebrary\tebrary\tsite.ebrary.com/lib/alltitles/search.action?p00={s}\nebsold\teBay Sold\tebay.com/sch/i.html?isRefine=true&_nkw={s}&LH_Sold=1\nebuyer\teBuyer\twww.ebuyer.com/search?q={s}\nebyrec\teBay Records\twww.ebay.com/sch/176985/i.html?_nkw={s}\neclair\tEclair.md\teclair.md/search?type=product&q={s}\necolab\tEcolab\twww.ecolab.com/search/#q={s}&sort=relevancy\necomes\tecomes.org\tecomes.org/?s={s}\nedgart\tEdgar\twww.sec.gov/cgi-bin/browse-edgar?company=&match=&CIK={s}&filenum=&State=&Country=&SIC=&owner=exclude&Find=Find+Companies&action=getcompany\nedhrec\tEDHREC\tedhrec.com/cards/{s}\neditus\teditus.lu\twww.editus.lu/ed/fr/recherche.html?q={s}\nedweek\tEducation Week\twww.edweek.org/search.html?q={s}\neguias\tElite Guias\twww.eliteguias.com/buscar.php?q={s}\nejumbo\tJumbo\twww.e-jumbo.gr/pages/searchProducts.aspx?lang=el&search-for={s}\nelbaul\tEl Baul del Programador\telbauldelprogramador.com/?s={s}\nelgoog\telgooG\telgoog.im/search/?q={s}\nelinux\teLinux\telinux.org/index.php?search={s}\nelixir\tElixir Documentation\thexdocs.pm/elixir/search.html?q={s}\nelpais\tEl Pais\telpais.com/buscador/?qt={s}\nemagbg\temag.bg\twww.emag.bg/search/{s}?ref=effective_search\nempire\tEmpire\twww.empireonline.com/search/default.asp?search={s}\nemploi\tJobillico\twww.jobillico.com/recherche-emploi?skwd={s}\nemusic\teMusic\twww.emusic.com/search/{s}\nencode\tENCODE\twww.encodeproject.org/search/?searchTerm={s}\nendole\tEndole\twww.endole.co.uk/search/?search={s}\nengfor\tEnglish Forums\twww.englishforward.com/questionlist?q={s}\nentrez\tEntrez\twww.ncbi.nlm.nih.gov/sites/gquery?term={s}\neporeg\tEuropean Patent Register\tregister.epo.org/smartSearch?searchMode=smart&query={s}\neroexp\tErowid Experience Reports\twww.erowid.org/experiences/exp.cgi?S1=0&S2=-1&C1=-1&Str={s}\nescape\tRSA Games\trsagames.com/?s={s}\neslint\tESLint\teslint.org/docs/rules/{s}\nessefn\tESSEF (nl)\twww.essef.be/ndl/cataloog/index.search.asp?zoek={s}\nethrev\tEthical Revolution\tethicalrevolution.co.uk/?s={s}\netools\teTools\twww.etools.ch/searchSubmit.do?query={s}\netrans\tTriTrans (Englesk)\twww.tritrans.net/cgibin/translate.cgi?spraak=Engelsk&Fra={s}\neurlex\tEUR-Lex\teur-lex.europa.eu/search.html?text={s}&scope=EURLEX&type=quick\neveuni\tEve University Wiki\twiki.eveuniversity.org/index.php?title=Special:Search&search={s}\nexport\tWeltexporte\twww.weltexporte.de/?s={s}\nezydvd\tEzyDVD\twww.ezydvd.com.au/search?q={s}&t=all\nfabric\tFabric.com\twww.fabric.com/SearchResults2.aspx?SearchText={s}\nfactly\tFactly\tfactly.in/?s={s}\nfactor\tFactor Number Calculator\twww.calculator.net/factor-calculator.html?cvar={s}&x=Calculate\nfandom\tFandom\twww.fandom.com/?s={s}\nfarnes\tFarnell ES\tes.farnell.com/search?st={s}\nfastai\tfast.ai forums\tforums.fast.ai/search?q={s}\nfaucet\tFaucet.com\twww.faucet.com/index.cfm?page=search:browse&term={s}\nfauser\tFurAffinity User\tfuraffinity.net/user/{s}\nfblite\tFacebook Lite\tmbasic.facebook.com/search/?refid=46&search=people&search_source=search_bar&query={s}\nfdblog\tFreshdesk blog\tblog.freshdesk.com/?s={s}\nfdrlst\twww.thefederalist.com\tthefederalist.com/?s={s}\nfdroid\tF-Droid search\tsearch.f-droid.org/?q={s}\nfedman\tFedora Manuals\tlinuxmanpages.net/search.py?q={s}\nfedora\tFedora wiki\tfedoraproject.org/wiki/Special:Search?search={s}\nfedreg\tFederal Register\twww.federalregister.gov/documents/search?conditions[term]={s}\nffwiki finalfantasy\tFinal Fantasy Wiki\tfinalfantasy.wikia.com/wiki/Special:Search?query={s}\nfigura\tFiguraMC Wiki\twiki.figuramc.org/index.php?search={s}\nfiguya\tFiguya\tfiguya.com/en/products?q[query]={s}\nfilmnl\tFilm.nl\twww.film.nl/?q={s}\nfilmon\tFilmOn\twww.filmon.tv/search/?term={s}\nfilmow\tFilmow\tfilmow.com/buscar/?q={s}\nfilmtv\tFilmTV.it\twww.filmtv.it/cerca/?q={s}\nfineli\tFineli\tfineli.fi/fineli/fi/elintarvikkeet?q={s}\nfinlex\tFinlex\tfinlex.fi/fi/laki/haku/?search[type]=pika&search[pika]={s}\nfiueds\tFIU Libraries EDS\tsearch.ebscohost.com.ezproxy.fiu.edu/login.aspx?direct=true&scope=site&type=0&site=eds-live&lang=en&bquery=[{s}]\nflattr\tFlattr\tflattr.com/q/{s}\nflicks\tFlicks.co.nz\twww.flicks.co.nz/search/?q={s}\nflight\tSpotterLead Flights\tspotterlead.net/flights/{s}\nflower\tWildflower Center\twww.wildflower.org/plants/search.php?search_field={s}&newsearch=true\nfmedoc\tSafe software FME documentation\twww.safe.com/search/?site-search={s}&site=docs.safe.com\nfnaces\tFnac.es\tbusqueda.fnac.es/Search/SearchResult.aspx?SCat=0!1&Search={s}&sft=1&submitbtn=OK\nfoldoc\tFOLDOC (Free On-line Dictionary of Computing)\tfoldoc.org/{s}\nfollow\tFollow That Page\twww.followthatpage.com/?url={s}\nfonqnl\tFonq\twww.fonq.nl/zoek/?fq={s}\nforbes\tForbes\twww.forbes.com/search/?q={s}\nfosdem\tFOSDEM\tfosdem.org/2026/search/?q={s}\nfossil\tFossil\twww.fossil.com/uk/en/search.{s}.html\nfowiki fallout-wikia\tFallout Wikia\tfallout.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nfoyles\tFoyles\twww.foyles.co.uk/qsearch/All/All?term={s}\nfports freebsd\tFreeBSD Ports\twww.freebsd.org/cgi/ports.cgi?query={s}&stype=all\nframal\tFramalibre\tframalibre.org/recherche-par-crit-res?keys={s}\nframat\tFramaTube\tframatube.org/search?search={s}\nfrench\tFrench Language and Usage\tfrench.stackexchange.com/search?q={s}\nfright\tFrightFind\tfrightfind.com/?s={s}\nfrisky\tFRISKY Radio\twww.friskyradio.com/search/?q={s}\nfrtech\tTechDico FR\tfr.techdico.com/traduction/francais-anglais/{s}\nfrutke\tFrutke\tfrutke.com/?s={s}\nfrwiki\tForgotten Realms Wiki\tforgottenrealms.fandom.com/wiki/Special:Search?query={s}\nfuntoo\tFuntoo\twww.funtoo.org/index.php?search={s}\nfutbin\tFutbin\twww.futbin.com/players?search={s}\nfyndiq\tFyndiq\tfyndiq.se/search/?q={s}\ng100en\tGoogle Search 100 English Results\twww.google.com/search?q={s}&tbo=1&num=100&lr=lang_en\ng2year\tGoogle ( Past 2 Years)\twww.google.com/search?tbs=qdr:y2&q={s}&safe=off&ie=utf-8&oe=utf-8\ngalaxy ansible-galaxy\tAnsible Galaxy\tgalaxy.ansible.com/ui/search/?keywords={s}\ngameza\tGame South Africa\twww.game.co.za/game-za/en/search/?text={s}\ngaming\tArqade\tgaming.stackexchange.com/search?q={s}\ngarden\tGarden-en.com\twww.garden-en.com/s/en/?type=sfd&query={s}\ngazeta\tGazeta do Povo\twww.gazetadopovo.com.br/busca/?q={s}\ngblast\tGigablast\tgigablast.org/search?q={s}\ngcubed\tgCubed\tcse.google.com/cse/publicurl?cx=007995818864770319293:3weihy1amkc&q={s}\ngeller\tBienenzuchtbedarf Geller\tbienenzuchtbedarf-geller.de/shop/search?sSearch={s}\ngender\tGender Wiki\tgender.wikia.com/search?query={s}\ngeouri\topenstreetmap.org\twww.openstreetmap.org/search?query={s}#map=7/0.000/-60.000\ngetchu\tGetchu.com\twww.getchu.com/php/nsearch.phtml?search_keyword={s}\ngfguru gfstock\tGurufocus\twww.gurufocus.com/guru/{s}/stock-picks\ngfwiki\tGirls' Frontline Wiki\tiopwiki.com/index.php?search={s}\nghacks\tGhacks\twww.ghacks.net/?s={s}\nghuser\tGitHub User Search\tgithub.com/search?type=Users&q={s}\ngibert\tGibert\twww.gibert.com/catalogsearch/result/?q={s}\ngigaom\tGigaOM\tgigaom.com/?s={s}\ngisoff gisafeoff\tGoogle Images (Safe Off)\twww.google.com/images?safe=off&q={s}\nglitch\tGlitch\tglitch.com/search?q={s}\nglmail globeandmail\tThe Globe and Mail\twww.theglobeandmail.com/search/?q={s}\nglobal\tGlobal Research\twww.globalresearch.ca/search?q={s}\nglotnl\tInterglot (NL->EN)\tinterglot.com/dictionary/nl/en/search?q={s}\nglwiki openglwiki\tOpenGL Wiki\twww.khronos.org/opengl/wiki_opengl/index.php?search={s}\ngmonth\tGoogle (Past Month)\twww.google.com/search?q={s}&tbs=qdr:m\ngocafe\tGolang Cafe\tgolang.cafe/Golang-{s}-Jobs\ngodotl\tGodot Engine Documentation\tdocs.godotengine.org/en/latest/search.html?q={s}&check_keywords=yes&area=default\ngokifu\tgokifu.com\tgokifu.com/index.php?q={s}\ngolden\tgolden.com\tgolden.com/search/{s}\ngopher\tFloodgap Gopher Proxy\tgopher.floodgap.com/gopher/gw?ss=gopher://gopher.floodgap.com:70/7/v2/vs&sq={s}\ngorafi\tLe Gorafi\twww.legorafi.fr/?s={s}\ngorila\tGorila\twww.gorila.sk/vyhladavanie?q={s}\ngossip\tNumber Gossip\twww.numbergossip.com/?number={s}\ngothic\tGothic-Almanach\talmanach.worldofgothic.de/index.php/Spezial:Suche?search={s}\ngoulet gouletpens\tGoulet Pen Company\twww.gouletpens.com/pages/search-results?limit=24&q={s}\ngowifi\tGo Wireless NZ\twww.gowifi.co.nz/product-search.html?keyword={s}\ngphelp\tGamepedia Help Wiki\thelp.gamepedia.com/index.php?search={s}\ngpsies\tGPSies.de\tgpsies.de/?q={s}\ngrabar\tClassical Armenian to Modern Armenian Dictionary\twww.nayiri.com/imagedDictionaryBrowser.jsp?dictionaryId=28&dt=HY_HY&query={s}\ngreads\tgoodreads\twww.goodreads.com/search?utf8=%E2%9C%93&query={s}\ngrillo\tBlog di Beppe Grillo\twww.beppegrillo.it/google_cse.html?q={s}&x=-1208&y=-9\ngrumps\tGame Grumps\twww.youtube.com/user/GameGrumps/search?query={s}\ngspace\tgspace\tglammingspace.blogspot.com/search?q={s}\ngsport\tG-Sport\twww.gsport.no/magento/sok?q={s}\ngstore\tGoogle Store\tstore.google.com/search?q={s}\ngtenga\tGoogle Translate en-ga\ttranslate.google.com/#en/ga/{s}\ngtlanl\tGoogle Translate (lanl)\ttranslate.google.com/#la/nl/{s}\ngtwiki\tGrowTopia Wikia\tgrowtopia.wikia.com/wiki/Special:Search?query={s}\ngufolm\tGuide for Lords Mobile\tguideforlm.com/search/?q={s}\nguitaa\tGuitaa.com\twww.guitaa.com/search?q={s}\ngundam\tGundam Wikia\tgundam.wikia.com/wiki/Special:Search?search={s}\ngunmag\tGun Magazine Warehouse\tgunmagwarehouse.com/catalogsearch/result/?q={s}\nhack42\tHack42\thack42.nl/mediawiki/index.php?search={s}\nhadoop\tSearch-Hadoop\tsearch-hadoop.com/?q={s}\nhahwul\tHAHWUL\twww.hahwul.com/search?max-results=7&q={s}\nharney\tHarney & Sons Fine Teas\twww.harney.com/pages/search-results?findify_q={s}\nhatebu\tHatena Bookmark\tb.hatena.ne.jp/search/text?q={s}\nhdblog\tHdblog\twww.hdblog.it/?sName={s}\nheadfi head-fi\tHead-Fi\twww.head-fi.org/search.php?search={s}\nhelmet\tHelMet\thaku.helmet.fi/iii/encore/search/C__S{s}\nhendon\tthehendonmob.com\twww.thehendonmob.com/search/?q={s}\nhepsib hepsiburada\tHepsi Burada\twww.hepsiburada.com/ara?q={s}\nhermes\tHermes Sendungsverfolgung\twww.myhermes.de/empfangen/sendungsverfolgung/sendungsinformation/#{s}\nheroku\tHeroku Devcenter\tdevcenter.heroku.com/articles?q={s}\nherold\tHerold\twww.herold.at/telefonbuch/{s}/\nhesari\tHelsingin Sanomat\ths.fi/haku/?search-term={s}\nhfqpdb\tHarbor Freight Tools Coupon Database\twww.hfqpdb.com/search/{s}\nhideme\tHide.me proxy\tnl.hideproxy.me/go.php?u={s}\nhillel\tHillel College Guide\twww.hillel.org/college-guide/search#keyword={s}&radius=10\nhkeleg\tHong Kong e-Legislation\twww.elegislation.gov.hk/results?SEARCH_OPTION=K&keyword.SEARCH_FIELD=E&keyword.SEARCH_KEYWORD={s}\nhollis\tHOLLIS\thollis.harvard.edu/primo-explore/search?query=any,contains,{s}&tab=everything&search_scope=everything&vid=HVD2&lang=en_US&offset=0\nhonkai\tHonkai: Star Rail Wiki\thonkai-star-rail.fandom.com/wiki/Special:Search?query={s}\nhotbot\tHotBot Web\twww.hotbot.com/search/web?q={s}\nhotsar hotstar\tHotstar\twww.hotstar.com/search?q={s}\nhoward\tHoward Piano Industries\twww.howardpianoindustries.com/search.php?search_query={s}\nhpecas\thpecas\thpecas.com/pesquisa?controller=search&orderby=position&orderway=desc&search_query={s}&submit_search=\nhpwiki\tHarry Potter Wikia\tharrypotter.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nhrwiki\tHomestar Runner Wiki\thrwiki.org/w/index.php?title=Special:Search&search={s}&go=Go\nhswiki hearthstone\tHearthstone Wiki\thearthstone.wiki.gg/index.php?search={s}\nhtml5d\tHTML5 Doctor\thtml5doctor.com/search/?q={s}\nhtwiki wikiht\tHaitian Creole Wikipedia\tht.wikipedia.org/w/index.php?search={s}\nhuawei\tHuawei\tconsumer.huawei.com/en/search/index.htm?keywords={s}\nhubski\tHubski\thubski.com/search?q={s}\nhybrid\tGoogle Map (Hybrid)\tmaps.google.com/maps?t=h&q={s}\nhyphen\thyphenation24\twww.hyphenation24.com/word/{s}/\niateen\tEuropean union terminology\tiate.europa.eu/search/byUrl?term={s}&sl=en\niawiki wikiia\tInterlingua Wikipedia\tia.wikipedia.org/w/index.php?search={s}\nibhejo\tiBhejo\twww.ibhejo.com/ssearch.php?simple_search=Y&mode=search&search_substring={s}&sort_by=high\nicons8\tIcons8\ticons8.com/web-app/for/all/{s}\nicultr\tiCulture\twww.iculture.nl/?s={s}\nidefix\tIdefix\twww.idefix.com/search/?Q={s}\nidroot\tidroot\tidroot.us/?s={s}\niewiki wikiie\tInterlingue Wikipedia\tie.wikipedia.org/w/index.php?search={s}\nifixit\tiFixit\twww.ifixit.com/search?x=0&y=0&query={s}\nifunny\tiFunny\tifunny.co/search/memes?q={s}\nijinus\tijinus.com\twww.ijinus.com/?s={s}&lang=en\nikaros\tIkaros\twww.ikaros.net/SearchDisplay?storeId=13152&sType=SimpleSearch&searchTerm={s}\nikeaat\tIKEA Austria\twww.ikea.com/at/de/search/products/?q={s}\nikeaau\tIKEA Australia\twww.ikea.com/au/en/search/?query={s}\nikeabe\tIkea Belgium\twww.ikea.com/be/nl/search/?query={s}\nikeaca\tIkea Canada\twww.ikea.com/ca/en/search/products/?q={s}\nikeach\tikea.ch\twww.ikea.com/ch/de/search/?query={s}\nikeacs\tIkea Czech Republic\twww.ikea.com/cz/cs/search/?query={s}\nikeade\tIkea Germany\twww.ikea.com/de/de/search/products/?q={s}\nikeaes\tIkea Spain\twww.ikea.com/es/es/search/products/?q={s}\nikeafr\tIkea FR\twww.ikea.com/fr/fr/search/?query={s}\nikeaie\tIkea Ireland\twww.ikea.com/ie/en/search/?query={s}\nikeait\tIkea (Italia)\twww.ikea.com/it/it/search/?query={s}\nikeanl\tIKEA Nederland\twww.ikea.com/nl/nl/search/?q={s}\nikeapl\tikea.pl\twww.ikea.com/pl/pl/search/?query={s}\nikeauk\tIKEA UK\twww.ikea.com/gb/en/search/products/?q={s}\nilpost\tIl Post\twww.ilpost.it/?s={s}\nimdbep\tIMDB TV Episodes\twww.imdb.com/find?&q={s}&s=ep\nimdbtv\tIMDb TV\twww.imdb.com/search/title?title={s}&title_type=tv_series\nimgrwm\tGoogle Image Search - Creative Commons\twww.google.com/search?q={s}&udm=2&source=lnt&tbs=sur:cl\nincomp\tINCOMPETECH\tincompetech.com/wordpress/?s={s}\nindigo\tIndigo Books\twww.chapters.indigo.ca/home/search/?keywords={s}\ninfloo\tinflooenz\tinflooenz.com/?artist={s}\ninhalt\tInhaltsangabe.de\twww.inhaltsangabe.de/?s={s}\ninkbun\tInkbunny\tinkbunny.net/submissionsviewall.php?mode=search&stringtype=and&keywords=yes&title=yes&description=yes&text={s}\ninnerf\tInnerFidelity\twww.innerfidelity.com/search/node/{s}\ninnooo\tInnooo\twww.innovativity.org/moteur-de-recherche-innooo.php?typerecherche=&item={s}\ninpost\tInPost\tinpost.pl/pl/pomoc/znajdz-przesylke?parcel={s}\ninteli\tIntel Intrinsics Guide\tsoftware.intel.com/sites/landingpage/IntrinsicsGuide/#!=undefined&text={s}\nintohu\tInto.hu\tinto.hu/kereses.php?kereses={s}&cikk=1&forum=1&letolt=1&fal=1&zene=1&kerdesek=1&page=1\nipinfo\tipinfo.io\tipinfo.io/{s}\nipvoid\tIpvoid\twww.ipvoid.com/scan/{s}\nisbndb\tISBNdb.com\tisbndb.com/search-all.html?kw={s}\nisbnnu\tisbn.nu\tisbn.nu/{s}\niscrap\tiScrapApp\tiscrapapp.com/?SearchTxt={s}\nistock istockphoto stockphotos\tiStockPhoto\twww.istockphoto.com/search/2/image?phrase={s}\nitaigi\tiTaigi\titaigi.tw/k/{s}\nitella\tItella Item Tracking\twww.itella.fi/itemtracking/itella/search_by_shipment_id?ShipmentId={s}\nitnewz\titnewz\titnewz.ro/?s={s}:\niyanmv\tIyanm\tiyanmv.com/?s={s}\nj2team\tJuno_okyo's Blog\tjunookyo.blogspot.com/search?q={s}\njaconj\tUltra Handy Japanese Verb Conjugator\tjapaneseverbconjugator.com/VerbDetails.asp?txtVerb={s}&Go=Conjugate\njavafx\tOracle JavaFX\tsearch.oracle.com/search/search?num=10&exttimeout=false&q={s}+url:/javase/8/javafx/api&group=Documentation\njaycar\tJaycar Electronics NZ\twww.jaycar.co.nz/search/?q={s}\njbhifi\tJB Hi Fi\twww.jbhifi.com.au/?q={s}\njdpune\tJustDial Pune\twww.justdial.com/Pune/{s}\njergas\tJergas de habla hispana\twww.jergasdehablahispana.org/?pais=&palabra={s}&submit=Buscar&tipobusqueda=0\njetlag\tThe Happy Jetlagger\tthehappyjetlagger.com/?s={s}\njhulib\tJohns Hopkins University Library\tcatalyst.library.jhu.edu/multi_search?utf8=%E2%9C%93&search_field=all_fields&q={s}\njobsbg\tjobs.bg\twww.jobs.bg/front_job_search.php?zone_id=0&distance=0&location_sid=0&all_categories=0&all_type=0&all_position_level=1&all_company_type=1&keyword={s}&last=0\njobsca\tIndeed Canada\twww.indeed.ca/jobs?q={s}\njobsde\tJobs in Germany\tenglishjobs.de/search?q={s}\njoinup\tJoinup\tjoinup.ec.europa.eu/search?keys={s}\njshint\tJSHint\twww.jshint.com/docs/options/#{s}\njsinfo\tJavascript Info\tjavascript.info/search/?query={s}\njuejin\tJuejin\tjuejin.im/search?query={s}&type=all\njunodl\tJuno Download\twww.junodownload.com/search/?q[all][0]={s}\njustia\tJustia\tlaw.justia.com/lawsearch?query={s}\njuwelo\tjuwelo.es\twww.juwelo.es/catalogsearch/result/?q={s}\nkaffee\tCitadella Online Kaffee Shop\twww.citadella.de/?s={s}\nkahoot\tKahoot\tcreate.kahoot.it/search?filter=1&query=science&tags={s}\nkakaku\tKakaku.com\tsearch.kakaku.com/{s}/\nkaleva\tKaleva.fi\twww.kaleva.fi/haku/?search={s}\nkanopy\tKanopy\twww.kanopy.com/s?query={s}\nkaprof\tKhan Academy (Profile Page)\twww.khanacademy.org/profile/{s}/\nkelkoo\tKelkoo UK\twww.kelkoo.co.uk/search?query={s}\nkemono\tJapari Library\tjapari-library.com/w/index.php?search={s}\nkhwiki\tKingdom Hearts Wiki\twww.khwiki.com/index.php?title=Special:Search&search={s}\nkicker\tkicker online\twww.kicker.de/home/suchergebnisse.html?suchbegriff={s}\nkijiji\tKijiji\twww.kijiji.ca/b-search.html?formSubmit=true&pageNumber=1&searchView=LIST&sortByName=dateDesc&urgentOnly=false&keywords={s}&SearchCategory=0\nkindle\tAmazon Kindle\twww.amazon.com/s?k={s}&i=digital-text\nkirkus\tKirkus Reviews\twww.kirkusreviews.com/search/?q={s}\nkkusta kuantokusta\tKuantoKusta\twww.kuantokusta.pt/search?q={s}\nklocks\tKlocksnack\tklocksnack.se/search/6404040/?q={s}&o=date\nkoboca\tKobo (Canada)\twww.kobo.com/ca/en/search?Query={s}\nkobonz\tKobo NZ\twww.kobo.com/nz/en/search?Query={s}\nkobouk\tKobo UK\twww.kobo.com/gb/en/search?Query={s}\nkompas\tKompas\tsearch.kompas.com/search/?q={s}&submit=Submit+Query\nkoohii\tKoohii\tkanji.koohii.com/study/kanji/{s}\nkoreus\tKoreus\twww.koreus.com/search.php?q={s}&sa=Rechercher\nkosmas\tKosmas\twww.kosmas.cz/hledani/?query={s}\nkotlin\tkotlinlang.org\tkotlinlang.org/?q={s}\nkreedo\tKreedo GbR\twww.kreedo.de/index.php?cl=search&searchparam={s}\nkuketz\tKuketz-Blog\twww.kuketz-blog.de/?s={s}\nkuwiki wikiku\tKurdish Wikipedia\tku.wikipedia.org/w/index.php?search={s}\nkvasir\tkvasir\twww.kvasir.no/alle?q={s}\nlaftel\tLaftel\tlaftel.net/search?keyword={s}\nlammps\tLAMMPS Documentation\tlammps.sandia.gov/doc/search.html?q={s}\nlanpor\tMicrosoft Language Portal\twww.microsoft.com/Language/en-US/Search.aspx?sString={s}&langID=pl-pl\nlapack\tNetlib\twww.netlib.org/lapack/complex16/{s}.f\nlastfm last.fm\tLast.fm\twww.last.fm/search?q={s}\nlatino\tDizionario Latino Olivetti\twww.dizionario-latino.com/dizionario-latino-italiano.php?parola={s}\nlawyer\tAvvo\twww.avvo.com/search?query={s}\nlbcidf\tLe Bon Coin IDF\twww.leboncoin.fr/recherche/?text={s}&regions=12\nlcauth\tLibrary of Congress Authorities\tauthorities.loc.gov/cgi-bin/Pwebrecon.cgi?Search_0Arg={s}&Search_Code=SHED_&PID=pyauyDhI6ZL9vR3exz9cx8t8BF&SEQ=20161101104025&CNT=100&HIST=1\nldlcbe\tLDLC Belgium\twww.ldlc.be/navigation/{s}/\nleafly\tLeafly\twww.leafly.com/search?q={s}\nlechat mistral\tLe Chat\tchat.mistral.ai/chat?q={s}\nlecker\tLecker\twww.lecker.de/suche-rezept/{s}\nledict\tLe Dictionnaire\twww.le-dictionnaire.com/resultats.php?mot={s}\nlegimi\tLegimi.pl\twww.legimi.pl/ebooki/?szukaj={s}\nlelong\tLelong\twww.lelong.com.my/catalog/all/list?TheKeyword={s}\nlenovo\tLenovo\tshop.lenovo.com/SEUILibrary/controller/e/web/LenovoPortal/en_US/site.workflow:SimpleSiteSearch?q={s}&v=15&lang=en&cc=us&en=utf&Search.x=0&Search.y=0&Search=Search\nletras letrasbr\tletras.mus.br\tletras.mus.br/?q={s}\nli-ion\tBattdepot Nederland\twww.battdepot.com/nl/Search.aspx?keywords={s}\nlibcom\tlibcom.org\tlibcom.org/search/node/{s}\nlibris\tLibris\tlibris.kb.se/hitlist?d=libris&q={s}&f=simp&spell=true\nlibuva\tUvA CataloguePlus\tlib.uva.nl/primo-explore/search?query=any,contains,{s}&tab=all&search_scope=uva_all&vid=UVA\nlienit\tLinguee (English <-> Italian)\twww.linguee.com/english-italian/search?source=auto&query={s}\nlignux\tLiGNUx\tlignux.com/?s={s}\nlindit\tLinguee Ger - It\twww.linguee.de/deutsch-italienisch/search?source=auto&query={s}\nlingfe lingfr\tLinguee (Fr-En)\twww.linguee.fr/francais-anglais/search?source=auto&query={s}\nlingfn\tLinguee (Fr-Nl)\twww.linguee.fr/francais-neerlandais/search?source=auto&query={s}\nlingfp lingpf\tLinguee (fr2pt)\twww.linguee.fr/francais-portugais/search?source=auto&query={s}\nlinkup\tLinkUp\twww.linkup.com/results.php#q={s}\nlinode\tLinode Library\tlibrary.linode.com/search?query={s}\nlinorg\tLinux.org\twww.linux.org/search/?q={s}\nlinuxq\tlinuxquestions\twww.linuxquestions.org/questions/{s}\nlipsum\tLorem Ipsum\twww.lipsum.com/feed/html?amount={s}\nlistal\tListal\twww.listal.com/search/{s}\nlistam\tList.am\twww.list.am/category?q={s}\nlitdev\tLiterary Devices and Terms\tliterarydevices.net/?s={s}\nlitefx\tLiteFX\twww.litefx.to/search?q={s}\nllbean\tL. L. Bean\twww.llbean.com/llb/search/?freeText={s}&init=1\nlmgtfy\tLMGTFY\twww.lmgtfy.com/?s=d&q={s}\nlmwiki\tLuigi's Mansion Wiki\tluigi-mansion.wikia.com/wiki/Special:Search?search={s}\nlobugs\tLibreOffice Bugs\tbugs.documentfoundation.org/buglist.cgi?quicksearch={s}\nlodash\tlodash documentation\tlodash.com/docs#{s}\nlojban\tLojban.org (the official website and wiki)\tmw.lojban.org/index.php?search={s}&title=Special:Search&go=Go\nlolcom\tLocksOnline.com\twww.locksonline.com/search/search.html?zoom_query={s}\nlolpro\tLoL Pro\twww.lolpro.com/search?search={s}\nlongdo\tLongDo Dict\tdict.longdo.com/search/{s}\nloomis\tLoomis Tracking\twww.loomisexpress.com/ca/wfTrackingStatus.aspx?PieceNumber={s}\nloseit\tloseit\twww.loseit.com/search/?term={s}\nloslog\tLineageOS Log\twww.lineageoslog.com/search?q={s}\nlotrow\tLOTRO-Wiki\tlotro-wiki.com/index.php?search={s}&button=&title=Special:Search\nlselib\tLSE Library\tlibrarysearch.lse.ac.uk/primo-explore/search?query=any,contains,{s}&tab=default_tab&search_scope=CSCOP_ALL&sortby=rank&vid=44LSE_VU1\nlspace\tL-Space\twww.lspace.org/cgi-imps/perlfect/search/search.pl?q={s}\nltulib\tLa Trobe University Library\tsearch.lib.latrobe.edu.au/primo_library/libweb/action/dlSearch.do?vid=LATROBE&institution=LATROBE&search_scope=All&query=any,contains,{s}\nluther\tluther.edu\twww.luther.edu/search/?q={s}\nlutris\tLutris - Open Gaming Platform\tlutris.net/games/?q={s}\nlyrics lyricwiki lyricswiki\tLyric Wiki\tlyrics.wikia.com/Special:Search?search={s}&fulltext=Search\nlyriki\tLyriki\tlyriki.com/index.php?title=Special:Search&search={s}&go=Go\nmacdic macmillan\tMacmillan Dictionary\twww.macmillandictionary.com/dictionary/american/{s}\nmacmag\tMacMagazine\tmacmagazine.uol.com.br/?s={s}\nmadonc\tMAD On Collections\tmadoncollections.com/collectables/?q={s}\nmadura\tMadura English-Sinhala Dictionary\tmaduraonline.com/?find={s}\nmagalu\tMagazine Luiza\twww.magazineluiza.com.br/busca/{s}\nmagpie\tMusicMagPie\tstore.musicmagpie.co.uk/category/?keyword={s}\nmalall\tMyAnimeList Search All\tmyanimelist.net/search/all?q={s}\nmangas\tKitsu Manga\tkitsu.io/manga?text={s}\nmanjbc\tManjaro Branch Compare\tmanjaristas.org/branch_compare?q={s}\nmanned\tManned\tmanned.org/browse/search?q={s}\nmapfan\tMapFan\tmapfan.com/map/words/{s}/spots\nmapion\tMapion\twww.mapion.co.jp/s/q={s}/t=spot/\nmapsfr\tGoogle Maps FR\tmaps.google.com/maps?hl=fr&q={s}\nmapsuk\tGoogle Maps UK\tmaps.google.co.uk/maps?q={s}\nmarine\tMarineTraffic\twww.marinetraffic.com/en/ais/index/search/all/keyword:{s}\nmarket\tAndroid Market\tmarket.android.com/search?q={s}&c=apps\nmarmit marmiton\tMarmiton\twww.marmiton.org/recettes/recherche.aspx?s={s}\nmarvel\tMarvel.com\twww.marvel.com/search/?query={s}\nmathem\tMathem\twww.mathem.se/sok?q={s}\nmathse mstack semath\tMathematics - Stack Exchange\tmath.stackexchange.com/search?q={s}\nmatlab\tMatlab\tuk.mathworks.com/help/search.html?qdoc={s}&submitsearch=Search\nmbarea\tMusicBrainz Areas\tmusicbrainz.org/search?query={s}&type=area\nmbeans\tMagic Beans\tmbeans.com/search.html?search={s}\nmbwiki\tMusicBrainz Wiki\twiki.musicbrainz.org/index.php?title=Special:Search&go=Go&search={s}\nmbwork\tMusicBrainz Works\tmusicbrainz.org/search?query={s}&type=work\nmcgill\tMcGill University\twww.mcgill.ca/search/?query={s}&find=Search\nmcmods\tCurseforge Minecraft Mods\twww.curseforge.com/minecraft/mc-mods/search?search={s}\nmcpedl\tmcpedl.com\tmcpedl.com/?s={s}\nmcplmd\tMontgomery County Public Libraries (Maryland)\tmcpl.aspendiscovery.org/Union/Search?lookfor={s}\nmcskin\tMinecraft Skin Search\twww.mcskinsearch.com/skin/{s}\nmdcomp\tMD Computers\tmdcomputers.in/index.php?route=product/search&search={s}&description=true\nmdmods mrmods\tModrinth (Mods)\tmodrinth.com/mods?q={s}\nmdnapi\tMDN API\tdeveloper.mozilla.org/en-US/search?q={s}&topic=api\nme_irl\t/r/me_irl\twww.reddit.com/r/me_irl/search?q={s}&restrict_sr=on\nmednar\tMednar\twww.mednar.com/mednar/result-list/fullRecord:{s}\nmedphd\tMedical Phd\tmedical-phd.blogspot.com/search?q={s}\nmeetup\tMeetup\twww.meetup.com/find/?keywords={s}\nmeijer\tMeijer\twww.meijer.com/shopping/search.html?text={s}\nmelvyl\tMelvyl Catalog (University of California Libraries)\tmelvyl.worldcat.org/search?q={s}\nmerlin\tMerlin.pl\tmerlin.pl/browse/search.html?offer=O&phrase={s}\nmetade\tde.Metapedia.org\tde.metapedia.org/m/index.php?search={s}&title=Spezial:Suche\nmetasx semeta\tMeta Stack Exchange\tmeta.stackexchange.com/search?q={s}\nmeteli\tMeteli\twww.meteli.net/tapahtumahaku?q={s}\nmetoff metoffice\tMet Office\twww.metoffice.gov.uk/public/weather/location-search/sitename?searchLocation={s}\nmidday\tMidday Somewhere\twww.middaysomewhere.com/prices/search?q={s}\nmindat\tMindat\twww.mindat.org/search.php?search={s}\nminsal\tMinistero della Salute\tcercaportale.salute.gov.it/search?q={s}&btnG=Cerca&skipob=true&ulang=it&proxystylesheet=defaultPORT_front-end&num=10&sort=date%3AD%3AL%3Ad1&wc=200&ud=1&entqr=3&wc_mc=1&oe=UTF-8&ie=UTF-8&client=default_frontend&entqrm=0&filter=p&site=default_collection\nmisumi\tMisumi USA\tus.misumi-ec.com/vona2/result/?Keyword={s}\nmitlib\tMIT Libraries\tlib.mit.edu/search/bento?q={s}\nmitvid\tMIT Video\tvideo.mit.edu/search/?q={s}\nmjtsai\tMichael Tsai - Blog\tduckduckgo.com/?q={s}&sites=mjtsai.com&ia=web\nmmanga muslimmanga\tMuslim Manga\tmuslimmanga.org/?lang=en&s={s}\nmnaver\tMobile Naver\tm.search.naver.com/search.naver?query={s}\nmobcup\tMobCup\tmobcup.net/search?q={s}\nmoglix\tMoglix\twww.moglix.com/search?controller=search&orderby=position&orderway=desc&search_query={s}&submit_search=Search\nmojeek\tmojeek\twww.mojeek.com/search?q={s}\nmollat\tMollat\twww.mollat.com/recherche?requete={s}\nmonash\tMonash University\twww.monash.edu/search?query={s}\nmoncul\tEt mon cul c'est du tofu ?\tmoncul.org/?s={s}\nmondou\tMondou Pet Store\twww.mondou.com/en-CA/Search?keywords={s}\nmormon\tmormon.org\twww.mormon.org/searchresults#?query={s}\nmouser\tMouser Electronics\twww.mouser.com/c/?q={s}\nms.net\tMicrosoft .Net API\tdocs.microsoft.com/en-us/dotnet/api/?view=netframework-4.7&term={s}\nmuppet\tMuppet Wiki\tmuppet.wikia.com/wiki/Special:Search?search={s}\nmurfie\tMurfie\twww.murfie.com/search?search={s}\nmusicr\tMusic Radar\twww.musicradar.com/search?searchTerm={s}\nmusikm\tMusik Meisinger Burghausen\twww.musik-meisinger.de/1/advanced_search_result.php?keywords={s}\nmxtool\tMxToolBox\tmxtoolbox.com/SuperTool.aspx?action={s}\nmypdns\tMy Private DNS\twww.mypdns.org/trac/search?q={s}\nnabava\tNabava.net\twww.nabava.net/search.php?q={s}\nnaruto\tNarutopedia\tnaruto.wikia.com/wiki/Special:Search?search={s}\nnatgeo nationalgeographic\tNational Geographic\twww.nationalgeographic.com/search/?q={s}\nnatpng\tThe National Newspaper Papua New Guinea\twww.thenational.com.pg/?s={s}\nnature\tNature\twww.nature.com/search/executeSearch?sp-q-1=&sp-q={s}\nnayiri\tNayiri Armenian dictionary\tnayiri.com/search?query={s}\nnbooks\tNotebooksBillger\twww.notebooksbilliger.de/produkte/{s}\nnebula\tNebula\tnebula.tv/search?q={s}\nnecrod\tCrypt of the NecroDancer Wikia\tcrypt-of-the-necrodancer.wikia.com/wiki/Special:Search?search={s}&fulltext=Search&ns0=1&ns1=1&ns2=1&ns3=1&ns4=1&ns5=1&ns6=1&ns7=1&ns8=1&ns9=1&ns10=1&ns11=1&ns12=1&ns13=1&ns14=1&ns15=1&ns110=1&ns111=1&ns828=1&ns829=1&ns1201=1#advanced\nnemlig\tNemlig\twww.nemlig.com/?search={s}\nneowin\tNeowin\twww.neowin.net/search/news?terms={s}\nnesdev\tNESDev Wiki\twiki.nesdev.com/w/index.php?title=Special:Search&search={s}&fulltext=1\nnestde\tNestoria Deutschland\twww.nestoria.de/{s}\nnestuk\tNestoria UK\twww.nestoria.co.uk/{s}\nnetbsd\tThe NetBSD Project\twww.google.com/cse?cx=006277936787196004968:mbdhrauy1wm&q=guide#gsc.tab=0&gsc.q={s}&gsc.page=1\nnetsrc\tDotNet Reference Sources\treferencesource.microsoft.com/#q={s}\nnewark\tNewark\twww.newark.com/jsp/search/browse.jsp;jsessionid=HLQ02PGLEB0YKCXDUZ1G4IQ?N=0&Ntk=gensearch_001&Ntt={s}&Ntx=mode+matchallpartial&suggestions=false&ref=globalsearch&_requestid=285160\nnewsmx\tDuckDuckGo News Mexico\tduckduckgo.com/?q={s}&iar=news&kl=mx-es&ia=news\nneyzen\tNeyzen.com\twww.neyzen.com/aramasonuc.html?q={s}\nnfowrs infowars\tInfowars\twww.infowars.com/?s={s}\nnixdoc\tNix Documentation\tnix.dev/search.html?q={s}\nnixhmo nixhopt nixhmopt\tNixOS Home Manager Options Search\tsearch.nixos.org/options?query={s}&source=home_manager\nnixman\tNix Reference Manual\tnix.dev/manual/nix/latest/introduction?search={s}\nnixopt\tNixOS Options Search\tsearch.nixos.org/options?query={s}\nnixpkg\tNixOS Packages\tnixos.org/nixos/packages.html?query={s}\nnjalla\tNjalla\tnjal.la/list/?search={s}\nnodejs\tNode.js Documentation\tduckduckgo.com/?q=!node+{s}\nnomnom\tNom Nom Paleo\tnomnompaleo.com/?s={s}\nnoodle\tNoodle Chinese\twww.noodlechinese.com/search?q={s}\nnoogle\tNoogle Nix Function Search\tnoogle.dev/q?term={s}\nnswgov\tNew South Wales Government\twww.nsw.gov.au/search-google/?Search={s}\nntrans\tTriTrans (Norsk)\twww.tritrans.net/cgibin/translate.cgi?spraak=Norsk&Fra={s}\nnukepy\tNuke Dev Guide\tlearn.foundry.com/nuke/developers/11.2/pythondevguide/search.html?q={s}&check_keywords=yes&area=default\nnumber\tNumbermatics, the number explorer\tnumbermatics.com/n/{s}/\nnuuvem\tNuuvem\twww.nuuvem.com/catalog/search/{s}\nnvkrjp\tNAVER Translate from Korean to Japanese\tpapago.naver.com/?sk=ko&tk=ja&st={s}\nnvwiki\tWelcome To Night Vale Wiki\tnightvale.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nnypost\tNYPost\tnypost.com/search/{s}/\nocamod\tOdoo Community Association modules\todoo-community.org/shop?search={s}\noculus\tOculus Rift Store\twww.oculus.com/experiences/go/search/?q={s}\noglobo\tO Globo\toglobo.globo.com/busca/?q={s}\nokazii\tOkazii\twww.okazii.ro/cautare/{s}.html?autoc=write\nomevan\tOmevan\twww.omevan.com/search?q={s}:\noneill\tO'Neill\tus.oneill.com/shop/search/?q={s}\nongoal\tOngoal\tongoal.se/search?type=article,page,product&q={s}*\nonorsk\tOld Norse dictionary\twww.perseus.tufts.edu/hopper/morph?l={s}&la=non\noolone\tOolone\twww.oolone.com/?search={s}\nopencv\tOpenCV\tdocs.opencv.org/3.0-last-rst/search.html?q={s}\noptoma\tOptoma\twww.optomaeurope.com/search?query={s}\noracle\tOracle\twww.oracle.com/search/results?Ntt={s}&Dy=1&Nty=1&Ntk=SI-ALL5\nordbog\tbeta.ordbogen.com\tbeta.ordbogen.com/da/search#/{s}\norigin\tOrigin\twww.origin.com/en-us/store/browse?q={s}\nosmcom osmforum osmcommunity\tOpenStreetMap Community Forum\tcommunity.openstreetmap.org/search?q={s}\nosmway\tOpenStreetMap Way\twww.openstreetmap.org/way/{s}\nosnews\tOSNews\twww.osnews.com/search?q={s}\nosrsge\tThe Old School Runescape Grand Exchange\tservices.runescape.com/m=itemdb_oldschool/results?query={s}\nosrshs\tOld School Runescape Hiscores\tservices.runescape.com/m=hiscore_oldschool/hiscorepersonal.ws?user1={s}\nostech\tOSTechNix\twww.ostechnix.com/?s={s}\nouicar\tOuiCar\twww.ouicar.fr/car/search?where={s}\noworks\tOfficeworks\twww.officeworks.com.au/shop/SearchDisplay?searchTerm={s}\noxenes\tOxford English to Spanish\tes.oxforddictionaries.com/translate/english-spanish/{s}\noxesen\tOxford Spanish to English\tes.oxforddictionaries.com/translate/spanish-english/{s}\noxford\tLexico\ten.oxforddictionaries.com/definition/{s}\noxfren\tOxford French to English dictionary\tpremium.oxforddictionaries.com/translate/french-english/{s}?q=insoumise&searchDictCode=english-french\noxlint\tOxlint (Rule)\toxc.rs/docs/guide/usage/linter/rules/{s}\npacket\tPacket Storm\tpacketstormsecurity.com/search/?q={s}\npagely\tPagely\tpagely.com/?s={s}\npagine\tPagine Gialle\twww.paginegialle.it/pgol/4-{s}\npandas\tPandas\tpandas.pydata.org/pandas-docs/stable/search.html?q={s}&check_keywords=yes&area=default\npantip\tPantip.com\tpantip.com/search?q={s}\npaokfc\tPaok FC\twww.paokfc.gr/en/?s={s}\nparker\twww.parker.com\twww.parker.com/portal/site/PARKER/menuitem.c9e5838e8a4c0934704b7b10237ad1ca/?selectCategory=all&vgnextfmt=EN&vgnextoid=941b13fc0fa14110VgnVCM10000032a71dacRCRD&newSearch=1&searchbox={s}\npat.fi\tPauker.at Dictionary (German-Finnish)\twww.pauker.at/pauker/DE_DE/FI/wb/?modus=&suche={s}&page=1#\npat.pt\tPauker.at\twww.pauker.at/pauker/DE_DE/PT/wb/?modus=&suche={s}&page=1#\npat.sv\tpauker.at Dictionary (German-Swedish)\twww.pauker.at/pauker/DE_DE/SE/wb?modus=&suche={s}&page=1#\npauker\tPauker\twww.pauker.at/pauker/DE_EN/EN/wb/?modus=&suche={s}&page=1#\npayday\tPayday Wiki\tpayday.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\npaypal\tPayPal\twww.paypal.com/us/selfhelp/search?q={s}&helpSearchButton=Search\npbkids\tPottery Barn Kids\twww.potterybarnkids.com/search/results.html?words={s}\npbswap\tPaperBackSwap\twww.paperbackswap.com/book/browser.php?k={s}\npbtech\tPB Tech\twww.pbtech.co.nz/search?sf={s}\npbteen\tPBteen\twww.pbteen.com/search/results.html?words={s}\npbwiki\tPolandball Wiki\tpolandball.wikia.com/wiki/Special:Search?search={s}\npcguia\tPCGuia\twww.pcguia.pt/?s={s}\npcidss\tPCI Security Standards\twww.pcisecuritystandards.org/search/?cludoquery={s}\npclick\tPicClick UK\tpicclick.co.uk/?q={s}\npcwelt\tPC-Welt\twww.pcwelt.de/suche?searchStr={s}\npeapod\tPeapod\twww.peapod.com/product-search/{s}\npediaa\tPediaa\tpediaa.com/?s={s}\npeeron\tPeeron\tpeeron.com/cgi-bin/invcgis/psearch?query={s}&limit=none\npeople\tZoho People\tpeople.zoho.com/people/#selfservice/directory/employees-searchstring={s}&searchType=0\nperfil\tPerfil\twww.perfil.com/buscador/?q={s}\nperlen\tPerlentaucher\twww.perlentaucher.de/nsuche?q={s}\npexels\tPexels\twww.pexels.com/search/{s}/\npfwiki\tPhineas and Ferb Wiki\tphineasandferb.wikia.com/wiki/Special:Search?search={s}\npgdocs\tPostgreSQL documentation\twww.postgresql.org/search/?u=/docs/&q={s}\npgpkey\tPosteo\tapi.posteo.de/v1/public-keys/{s}?type=openpgp\nphp2py\tPhp2Python\twww.php2python.com/wiki/search/?search_term={s}\npiapro\tPiapro Studio Wiki\tpiapro-studio.fandom.com/wiki/Special:Search?query={s}\npine64\tpine64.org\tforum.pine64.org/search.php?text={s}&sortby=&order=desc\npinout\tPinoutsGuide\tpinoutsguide.com/search.php?lang=eng&t={s}\npixelp\tPixelProspector\twww.pixelprospector.com/?s={s}\npkgsrc\tPkgsrc.se\tpkgsrc.se/search.php?so={s}\nplants\tPlants of the World Online\tpowo.science.kew.org/?q={s}\npmwiki\tPaper Mario Wiki\tpapermario.wikia.com/wiki/Special:Search?search={s}\npocket\tPocket\tapp.getpocket.com/search/{s}\npoczta\tPoczta Polska\temonitoring.poczta-polska.pl/?numer={s}\npoddex podindex podcastindex\tPodcast Index\tpodcastindex.org/search?q={s}&type=all\npolimi\tPolitecnico di Milano\twww.polimi.it/risultati-ricerca?q={s}&cerca=Cerca\npolito\tPolitecnico di Torino\twww.polito.it/search/?lang=it&q={s}\npollen\tNational Allergy Forecast\twww.pollen.com/forecast/current/pollen/{s}\npollin\tPollin Electronic\twww.pollin.de/shop/suchergebnis.html?S_TEXT={s}\nponsed ponsdeen\tPons (ende)\ten.pons.com/translate?q={s}&l=deen&in=&lf=en\nponspt\tPons.eu\ten.pons.com/translate?q={s}&l=enpt&in=&lf=en\npoppin\tPoppin\twww.poppin.com/search?q={s}\npopsci\tPopular Science\twww.popsci.com/find/{s}\nporthu\tPORT.hu\tport.hu/kereso?q={s}\npostat\tPost.at\twww.post.at/sendungsverfolgung.php/details?pnum1={s}\npostch swisspost\tSwiss Post\twww.post.ch/EasyTrack/submitParcelData.do?formattedParcelCodes={s}\npostdk\tPostnord DK\twww.postnord.dk/da/Sider/TrackTrace.aspx?search={s}\nposten\tPosten\tsporing.posten.no/sporing.html/{s}\npostnl\tPostNL\twww.postnl.nl/search?q={s}&searchEntry=searchfield&boosting_label=\npoupar\tPouparMelhor\twww.pouparmelhor.com/?s={s}\npowned\tPowned.it\twww.powned.it/?s={s}\npravda\tPravda\twww.pravda.sk/vyhladavanie/?q={s}\npresto\tPresto Classical\twww.prestoclassical.co.uk/search.php?searchString={s}\nprimfx\tPrimFX\twww.primfx.com/q/{s}/\npronto\tRevista Pronto\twww.pronto.com.ar/search/google?q={s}\npsiram\tPsiram\twww.psiram.com/de/index.php?title=Spezial:Suche&profile=default&search={s}&fulltext=Search\npsulib\tPenn State Library\tpsu.summon.serialssolutions.com/search/results?spellcheck=true&q={s}&x=0&y=0\npubdev\tpub.dev\tpub.dev/packages?q={s}\npublix\tPublix\twww.publix.com/search?query={s}\npuppet\tPuppet Forge\tforge.puppetlabs.com/modules?q={s}&commit=Go\npuzzse\tPuzzling\tpuzzling.stackexchange.com/search?q={s}\npxhere\tpxhere\tpxhere.com/en/photos?q={s}\npygame\tPygame\twww.pygame.org/docs/search.html?q={s}\npyside\tPySide\twww.pyside.org/docs/pyside/search.html?q={s}&check_keywords=yes&area=default\nqlcrew\tQL Crew\tqlcrew.com/?q={s}\nquandl\tQuandl\twww.quandl.com/search?query={s}\nquirky\tQuirky\twww.quirky.com/search?query={s}\nquotev\tQuotev\twww.quotev.com/search/{s}\nracing\tRACING.COM\twww.racing.com/search?q={s}\nrandom\tRANDOM.ORG\twww.random.org/search?q={s}\nrbxdev\tRoblox Developer Forum\tdevforum.roblox.com/search?q={s}\nrcenpl\tReverso Context English-Polish\tcontext.reverso.net/translation/english-polish/{s}\nrcenru\tReverso Context English-Russian\tcontext.reverso.net/translation/english-russian/{s}\nrcfrnl\tReverso Context French Dutch\tcontext.reverso.net/translation/french-dutch/{s}\nrcplen\tReverso Context Polish-English\tcontext.reverso.net/translation/polish-english/{s}\nreaddc\tDigital Comics - DC Entertainment\twww.readdc.com/search?search={s}&submit=SEARCH\nreason\tReason.com\treason.com/search?q={s}\nrebiun\tRed de Bibliotecas REBIUN\trebiun.baratz.es/rebiun/search?q={s}&start=0&rows=12&sort=score+desc&advanced_handler=advanced\nreborn\tReborn Wiki\treborn.wikia.com/wiki/Special:Search?search={s}\nrecipe recipes allrecipes\tAllrecipes\tallrecipes.com/search/results/?wt={s}\nrecode\tRecode\twww.recode.net/search?q={s}\nredbot\tREDbot\tredbot.org/?uri={s}\nredeen reverso\tReverso German - English\tdictionary.reverso.net/german-english/{s}\nredeye\tRed Eye Records\twww.redeye.com.au/answer.asp?reion=USA&atype=both&artist={s}\nredfin\tRedFin\twww.redfin.com/homes-for-sale#!search_location={s}\nreenes\tReverso English - Spanish\tdictionary.reverso.net/english-spanish/{s}\nreesen\tReverso Spanish - English\tdictionary.reverso.net/spanish-english/{s}\nreesfr\tReverso Spanish - French\tdictionary.reverso.net/spanish-french/{s}\nreesge\tReverso Spanish - German\twoerterbuch.reverso.net/spanisch-deutsch/{s}\nreespt\tReverso\tdictionary.reverso.net/spanish-portuguese/{s}\nrefres\tReverso French - Spanish\tdictionary.reverso.net/french-spanish/{s}\nregees\tReverso German - Spanish\twoerterbuch.reverso.net/deutsch-spanisch/{s}\nregrav\tRegravity\tregravity.com/?s={s}\nrelmbk bkradio bendixking\tbendixkingradios.com\tbendixkingradios.com/catalogsearch/result/?q={s}\nreverb\tReverb\treverb.com/marketplace?query={s}\nrfsana\tRedFox Sanakirja\tredfoxsanakirja.fi/sanakirja/-/s/fin/eng/{s}\nrhymer\tRhymer\twww.rhymer.com/RhymingDictionary/{s}.html\nriopac\tRegesta Imperii OPAC\topac.regesta-imperii.de/lang_en/suche.php?qs={s}\nripedb\tRIPE Database\tapps.db.ripe.net/search/query.html?searchtext={s}&search:doSearch=Search#resultsAnchor\nritlib\tRIT Library\trit.summon.serialssolutions.com/search?l=en&q={s}\nrobtex\tRobtex\twww.robtex.com/dns-lookup/{s}\nrocket\tRocket Industrial\twww.rocketindustrial.com/catalogsearch/result/?q={s}\nrockit\tRockit\twww.rockit.it/web/cerca.php?k={s}\nrockol\tRockol\twww.rockol.it/search.php?s={s}\nrogers\tRogers\twww.rogers.com/customer/search?searchTerm={s}\nrossde\tRossmann(DE)\twww.rossmann.de/verbraucherportal/toolbox/suche.html?query={s}\nrouter\tRouter24\twww.router24.info/uebersicht?s={s}\nrpi-so\tRaspberry pi Stackexchange\traspberrypi.stackexchange.com/search?q={s}\nrs-std\tstd library docs for rust\tdoc.rust-lang.org/std/index.html?search={s}\nrselec alliedelec\tRS (fka Allied Electronics)\tus.rs-online.com/catalogsearch/result/?q={s}\nrtings\tRtings.com\twww.rtings.com/search?q={s}\nrtnews\tRT\trt.com/search/?q={s}\nrtoday\tRT - Russial Today\twww.rt.com/search?q={s}\nrugame\tR. U. Game?\twww.retrovideogamestore.com/index.php?option=com_mijoshop&route=product/search&search={s}\nrumble\tRumble\trumble.com/all/q/{s}/?type=videos\nrzelda\t/r/zelda\twww.reddit.com/r/zelda/search/?q={s}\ns_user\tScratch User\tscratch.mit.edu/users/{s}\nsabhow\tSabhow\tsabhow.blogspot.com/search/?q={s}\nsafari\tSafari Books Online\twww.safaribooksonline.com/search/?query={s}\nsaidit\tSaidIt\tsaidit.net/search?q={s}\nsakuga\tSakugabooru\tsakugabooru.com/post?tags={s}\nsaturn\tSaturn\twww.saturn.de/de/search.html?query={s}&searchProfile=onlineshop&channel=sedede\nsaugus\tSaugus.net: Resources for Saugus, Massachusetts\twww.saugus.net/cgi-bin/htsearch?config=htdig&restrict=&exclude=&words={s}&method=and&format=long\nsavido\tSavido\twww.savido.cz/download.php?url={s}\nsbwiki\tSpongeBob SquarePants Wiki\tspongebob.wikia.com/wiki/Special:Search?search={s}\nscalai scaladex\tScala Center\tindex.scala-lang.org/search?q={s}\nscania\tScania Commercial Vehicles\twww.scania.com/global/en/home/misc/searchresult.html?q={s}\nsccode\tsccode.org\tsccode.org/search?q={s}\nschema\tschema.org\tschema.org/docs/search_results.html?q={s}\nscielo\tScientific Electronic Library Online\tsearch.scielo.org/?q={s}&where=ORG\nscilab\tScilab Documentation\thelp.scilab.org/docs/6.0.0/en_US/search/{s}\nscilit\tScilit\twww.scilit.net/articles/10/0?Search={s}\nsclang\tSuperCollider\tdoc.sccode.org/Search.html#{s}\nscotby\tScotby Cycles\twww.scotbycycles.co.uk/facetresults.aspx?Term={s}\nscouts\tScouts UK\tscouts.org.uk/cse-search/?query={s}\nscp-es\tscp\tlafundacionscp.wikidot.com/search:site/a/pf/q/{s}\nscrapy\tscrapy docs\tdoc.scrapy.org/en/latest/search.html?q={s}\nsechat\tStack Exchange Chat\tchat.stackexchange.com/rooms/{s}\nsenate\tPortal Senate\tsenat.me/en/?s={s}\nsensei senseis senseislibrary\tSensei's Library\tsenseis.xmp.net/?search={s}&searchtype=title\nsentry\tSentry\tdocs.sentry.io/search/?q={s}\nsfgate\tSFGate\twww.sfgate.com/search/?action=search&query={s}\nsfhelp\tSalesforce Help\thelp.salesforce.com/search#q={s}\nsfmoma\tSFMOMA\twww.sfmoma.org/search/?q={s}\nsforce\tSalesforce\tlogin.salesforce.com/_ui/search/ui/UnifiedSearchResults?str={s}\nsfulib\tSimon Fraser University Library\tsearch.lib.sfu.ca/?q={s}\nsha256\tCryptography.cc\tcryptography.cc/convert?text={s}&algorithm=sha256\nshmoop\tShmoop\twww.shmoop.com/search?q={s}\nshopto\tShopTo.net\twww.shopto.net/search/newSearchPage?Filter_department=&newsearch={s}\nshpock\tShpock\ten.shpock.com/q/{s}/\nshwiki wikish\tSerbo-Croatian Wikipedia\tsh.wikipedia.org/w/index.php?search={s}\nsicons\tSimple Icons\tsimpleicons.org/?q={s}\nsigfox\tSigfox Partner Network\tpartners.sigfox.com/search/products?q={s}\nsikuli\tSikuli\tdoc.sikuli.org/search.html?q={s}\nsilver\tprovidentmetals.com\twww.providentmetals.com/catalogsearch/result/?q={s}\nsimbad\tSIMBAD Astronomical Database\tsimbad.u-strasbg.fr/simbad/sim-basic?Ident={s}\nsimkla\tSimkl Anime\tsimkl.com/search/?type=anime&q={s}\nsimkll\tSimkl Lists\tsimkl.com/search/lists/?favorites=false&q={s}\nsimklm\tSimkl Movies\tsimkl.com/search/?type=movies&q={s}\nsimklt\tSimkl TV Shows\tsimkl.com/search/?type=tv&q={s}\nskenfi\tSanakirja.org en-fi\twww.sanakirja.org/search.php?l=3&l2=17&q={s}\nskills\tSkills.sh\tskills.sh/?q={s}\nskinny\tThe Skinny Confidential\twww.theskinnyconfidential.com/?s={s}\nslader\tSlader\twww.slader.com/search/?search_query={s}\nslocki\tSearchlock Images\twww.searchlock.com/search?tbm=isch&q={s}\nslwiki\tSecond Life Wiki\twiki.secondlife.com/w/index.php?search={s}\nsmarty\tSmarty\twww.smarty.net/search?q={s}&show=manual-en&x=0&y=0\nsmiths\tsmithsfoodanddrug\twww.smithsfoodanddrug.com/search?query={s}&searchType=natural\nsmogrs\tSmogon R_S\twww.smogon.com/dex/rs/pokemon/{s}/\nsndocs\tServiceNow Product Docs\tdocs.servicenow.com/search?q={s}\nsnuson\tSnusOn\twww.snuson.com/forum/shop/search/?q={s}&submit.x=0&submit.y=0\nsobash\tStack Overflow Bash Search\tstackoverflow.com/search?q=[bash]+{s}\nsobeys\tSobeys\twww.sobeys.com/en/search/?search={s}\nsofasc\tSofaScore\twww.sofascore.com/search?q={s}\nsofifa\tSOFIFA\tsofifa.com/players?keyword={s}\nsoft32\tSoft32\twww.soft32.com/search/?k={s}&submit=\nsole24 ilsole24ore\tIl Sole 24 Ore\twww.ricerca24.ilsole24ore.com/fc?keyWords={s}&submit=+&header-search=keyWords&cmd=static&moneyPath=https://finanza-mercati.ilsole24ore.com&chId=30&path=/search/search_engine.jsp&field=Titolo|Testo&orderBy=score+desc\nsoluce\tSuperSoluce\twww.supersoluce.com/search/supersoluce/{s}\nsoundy\tSoundy\twww.soundy.top/sounds?q={s}\nsowiki wikiso\tSomali Wikipedia\tso.wikipedia.org/w/index.php?search={s}\nspigot spigotmc\tSpigotMC\twww.spigotmc.org/search/14487199/?q={s}&o=relevance\nsplice\tSplice\tsplice.com/sounds/search?q={s}\nsplunk\tsplunk\twww.splunk.com/en_us/search.html?query={s}\nsponge spongebob\tEncyclopedia SpongeBobia\tspongebob.fandom.com/wiki/Special:Search?search={s}\nsport1\tSport1\twww.sport1.de/suche#{s}\nsporum\tThe Sporum\tforum.spore.com/jforum/jforum.page?module=search&action=search&search_keywords={s}\nsqlite\tSQLite\twww.sqlite.org/search?s=d&q={s}\nsretro\tSonic Retro\tinfo.sonicretro.org/index.php?search={s}\nsswiki speedsolvingwiki\tSpeedsolving wiki\twww.speedsolving.com/wiki/index.php?title=Special:Search&search={s}&go=Go\nstaten\tStatenvertaling\twww.statenvertaling.net/zoek.php?q={s}\nstaygb\tStay GB\tstaygb.com/search?q={s}\nstixoi\tstixoi.info\twww.stixoi.info/stixoi.php?info=SS&keywords={s}&act=ss\nstockx\tStockX\tstockx.com/search?s={s}\nstrain\twikileaf\twww.wikileaf.com/strains/?search={s}\nstrans\tTriTrans\twww.tritrans.net/cgibin/translate.cgi?spraak=Spansk&Fra={s}\nstrava\tStrava\twww.strava.com/athletes/search?utf8=%E2%9C%93&text={s}&gsf=1\nstreet\tStreetEasy\tstreeteasy.com/search?utf8=%E2%9C%93&search={s}\nsubeen\tSubeen.com\tsubeen.com/?s={s}\nsubito\tSubito.it\twww.subito.it/annunci-italia/vendita/usato/?q={s}\nsubnet\tSubnet Calculator - TunnelsUp\twww.tunnelsup.com/subnet-calculator?ip={s}\nsucuri\tSucuri\tsitecheck.sucuri.net/results/{s}\nsunnah\tSunnah.com\tsunnah.com/search/?q={s}\nsuperd superdownloads\tSuperDownloads\tbusca.superdownloads.com.br/busca/{s}.s1.html\nsurvey\tSurveyMonkey\twww.surveymonkey.com/dashboard/?term{s}\nsuttac\twww.suttacentral.net\tsuttacentral.net/search?query={s}\nsuwiki wikisu\tSundanese Wikipedia\tsu.wikipedia.org/w/index.php?search={s}\nsvhelp\tSiteVision Developer\thelp.sitevision.se/SiteVision_4_0/searchhelp.html?query={s}\nsworks\tStanford SearchWorks\tsearchworks.stanford.edu/?utf8=%E2%9C%93&search_field=search&q={s}\nswwiki\tWookieepedia\tstarwars.wikia.com/wiki/Special:Search?search={s}\nsyncme\tSync.me\tsync.me/search/?number={s}\ntacmed\tTactical Medicine Training and Equipment\ttactical-medicine.com/search?q={s}\ntaddlr\tTaddlr\ttaddlr.com/de/?s={s}\ntafesa\tTAFE SA\twww.tafesa.edu.au/search-results?indexCatalogue=all&searchQuery={s}\ntalkgr\tTalkGraphics\twww.talkgraphics.com/search.php?searchid={s}:\ntanuki\tTanuki.pl\ttanuki.pl/szukaj/{s}\ntanzil\tTanzil\ttanzil.net/#search/quran/{s}\ntaobao\tTaobao\ts.taobao.com/search?q={s}\ntargeo\tTargeo\tmapa.targeo.pl/{s}\ntarkov\tEscape From Tarkov Wiki\tescapefromtarkov.gamepedia.com/index.php?search={s}\ntbooks\tThriftbooks\twww.thriftbooks.com/browse/?b.search={s}#b.oos\ntdbank\tTD Bank\twww.tdbank.com/CustomerService/search-results.aspx?q={s}\ntearma\tTearma\twww.tearma.ie/Search.aspx?term={s}\ntek.no\ttek.no\twww.tek.no/sok?query={s}\ntekmag\tTeknikmagasinet\twww.teknikmagasinet.se/sokresultat?CMS_SearchString={s}\ntelkku\tTelkku.com\twww.telkku.com/search?searchText={s}\ntema18\tTema18 blog\ttema18.blogspot.com/search?q={s}\ntexdoc\tTexdoc\ttexdoc.net/pkg/{s}\ntfwiki\tTransformers Wiki\ttfwiki.net/wiki/Special:Search?search={s}&go=Go\ntgdict tangorin\tTangorin\ttangorin.com/words?search={s}\ntgwiki wikitg\tTajik Wikipedia\ttg.wikipedia.org/w/index.php?search={s}\nthalia\tThalia.de\twww.thalia.de/suche?sq={s}\ntheage\tThe Age\twww.theage.com.au/search?text={s}\ntheses\tTheses.fr\twww.theses.fr/?q={s}\nthonky\tThonky\twww.thonky.com/search.php?q={s}\nthorne\tThorne Research\twww.thorne.com/search?q={s}\nthread\tThread reader\tthreadreaderapp.com/search?q={s}\nthrive\tThrive Market\tthrivemarket.com/search/results?filter[search]={s}\nthwack\tThwack\tthwack.solarwinds.com/search.jspa?q={s}\ntiktok\tTikTok\twww.tiktok.com/search?q={s}\ntildes\tTildes\ttildes.net/search?q={s}\ntindie\ttindie\twww.tindie.com/search/?q={s}\ntineye\tTineye\twww.tineye.com/search?url={s}\ntippie\tTippie College of Business\ttippie.uiowa.edu/google-search?search={s}\ntiwimb\tThis is why I'm broke\twww.thisiswhyimbroke.com/{s}\ntkk2es\tTradukka Google Translate (to spanish)\ttradukka.com/translate/es/{s}\ntlwiki wikitl\tTagalog Wikipedia\ttl.wikipedia.org/w/index.php?search={s}\ntmblog\tTrend Micro Security Blog\tblog.trendmicro.com/?s={s}\ntnyims\tTny.im Shorten URL\ttny.im/yourls-api.php?action=shorturl&url={s}\ntoicon\tto [icon]\twww.toicon.com/icons?query={s}\ntomshw tomshardware\tTom's Hardware\twww.tomshardware.com/s/{s}\ntoramp\ttoramp.com\twww.toramp.com/search.php?search={s}\ntostar thestar\tThe Star\twww.thestar.com/search.html?q={s}\ntouhou\tTouhou Wiki\ten.touhouwiki.net/index.php?search={s}\ntperth\ttransperth\twww.transperth.wa.gov.au/Search-Results?Search={s}\ntrackr\tPackagetrackr\twww.packagetrackr.com/track/?submit=&n={s}&c=\ntrainb zugtafel trainboard\tTrainboard\ttrainboard.eu/bang.html?station={s}\ntravel\tThe Well Travelled Family\tthewelltravelledfamily.com/?s={s}\ntravis\tTravis CI\ttravis-ci.org/search/{s}\ntrello\tTrello\ttrello.com/search?q={s}\ntrends gtrends\tGoogle Trends\ttrends.google.com/trends/explore?date=all&geo=US&q={s}\ntropes\tAll the tropes\tallthetropes.wikia.com/wiki/Special:Search?search={s}\ntrouva\tTrouva\twww.trouva.com/shop/search/{s}\ntrrust\tTRRUST\twww.grnpedia.org/trrust/result.php?gene={s}&species=human&confirm=0\ntrulia\tTrulia\twww.trulia.com/validate.php?tst=h&display=for+sale&search={s}&type=&min_price=min&max_price=max&min_num_beds=0&min_num_baths=0&min_size=0&submit_btn=SEARCH\ntshirt\tTpop\twww.tpop.fr/search?type=product&q={s}\ntubafm\tTuba FM\tfm.tuba.pl/artysta/{s}\ntumblr\ttumblr\twww.tumblr.com/search/{s}\ntureng\tTureng\ttureng.com/tr/turkce-ingilizce/{s}\ntvdbfr\tTheTVDB\twww.thetvdb.com/search?q={s}&l=fr\ntvmaze\tTVmaze\twww.tvmaze.com/search?q={s}\ntvthek\tORF TVThek\ttvthek.orf.at/search?q={s}\ntwitch twitchc\tTwitch Channel\ttwitch.tv/{s}\ntwittv\tTWiT\ttwit.tv/search/{s}\ntwuser\tTwitter users\tx.com/search/users?q={s}\ntydade\tTyda.se Dictionary (Swedish-German)\ttyda.se/search/{s}?lang[0]=de&lang[1]=sv\ntydala\tTyda.se Dictionary (Swedish-Latin)\ttyda.se/search/{s}?lang[0]=la&lang[1]=sv\ntypstu\tTypst Universe\ttypst.app/universe/search?q={s}\nuappex\tuApp Explorer\tuappexplorer.com/apps?q={s}&sort=relevance\nubclib\tUniversity of British Columbia Library\tubc.summon.serialssolutions.com/search?s.cmd=addFacetValueFilters(ContentType,Newspaper+Article:t)&spellcheck=true&s.q={s}\nubottu\tUbottu.com\tubottu.com/factoids.cgi?search={s}\nubuntu\tUbuntu\twww.ubuntu.com/search?q={s}\nuchamp\tU.GG Champion\tu.gg/lol/champions/{s}\nucllib\tUCL Library\tucl-new-primo.hosted.exlibrisgroup.com/primo-explore/search?query=any,contains,{s}&offset=0&tab=local&vid=UCL_VU2&search_scope=CSCOP_UCL\nucscgb\tUCSC Genome Browser on Human\twww.genome.ucsc.edu/cgi-bin/hgTracks?hgsid=592541357_hq8TArn5c0CoLwcXM3n3eZOaR8ZC&org=Human&db=hg38&position={s}&pix=800\nuitinv\tUIT in Vlaanderen\twww.uitinvlaanderen.be/agenda/search?query={s}\nukcsgo\tUKCSGO\tukcsgo.com/forums/search/{s}/\nulabox\tUlabox\twww.ulabox.com/busca?q={s}\numassd\tUniversity of Massachusetts Dartmouth\twww.umassd.edu/universitysearch/?q={s}\nunclib\tUniversity of North Carolina at Chapel Hill Library\tlibrary.unc.edu/find/?q={s}\nunicat\tUnicat\tunicat.be/uniCat?func=search&language=en&fromWeb=1&formQuery={s}\nunicef\tUNICEF\twww.unicef.org/search/search.php?q_en={s}\nunilad\tUNILAD\twww.unilad.co.uk/search/{s}\nuniqlo\tUniqlo\twww.uniqlo.com/us/en/search/?q={s}&lang=default\nunitym\tUnity Manual\tdocs.unity3d.com/Manual/30_search.html?q={s}\nunivie\tUniversity of Vienna\tufind.univie.ac.at/en/search.html?query={s}\nunizar\tUniversidad de Zaragoza\twww.unizar.es/search/node/{s}\nunterm\tUN terminology search portal\tunterm.un.org/unterm2/en/search?searchTerm={s}\nunxprn\treddit.com/r/unixporn\twww.reddit.com/r/unixporn/search?q={s}&restrict_sr=1\nuoalib\tUniversity of Auckland Library\twww.library.auckland.ac.nz/search/{s}\nuplabs\tUpLabs\twww.uplabs.com/search?q={s}\nupwork\tUpwork\twww.upwork.com/o/jobs/browse/?q={s}\nurbout\tUrban Outfitters\twww.urbanoutfitters.com/fr/catalog/search.jsp?q={s}\nusclib\tUniversity of Southern California Libraries\tusc-primo.hosted.exlibrisgroup.com/primo-explore/search?institution=01USC_INST&vid=01USC&mode=Basic&facet=&displayMode=full&bulkSize=25&highlight=true&dum=true&query=any,contains,{s}&displayField=all&pcAvailabiltyMode=true&sortby=rank&lang=en_US\nusmint\tThe United States Mint\tsearch.usmint.gov/search?affiliate=usmint.gov&formFocused=0&query={s}\nusopen\tUS Open Tennis\twww.usopen.org/en_US/search/results.html?query={s}\nutaite\tUtaite Database\tutaitedb.net/Search?filter={s}\nutopia\tUtopia Wiki\twiki.utopia-game.com/index.php?title=Special:Search&search={s}&go=Go\nuwalib\tThe University of Western Australia Library\tonesearch.library.uwa.edu.au/discovery/search?query=any,contains,{s}&tab=Everything&search_scope=MyInst_and_CI&sortby=rank&vid=61UWA_INST:UWA&offset=0\nuwflow\tUniversity of Waterloo Flow\tuwflow.com/courses?keywords={s}\nvagssp\tProCarManuals.com\tprocarmanuals.com/?s={s}\nvalves valvesonline\tValves Online\twww.valvesonline.co.uk/catalogsearch/result/?q={s}\nvatera\tVatera\twww.vatera.hu/listings/index.php?q={s}\nvector\tVectorMe\tvector.me/search/{s}\nvedant\tVedant Computers\twww.vedantcomputers.com/index.php?route=product/search&search={s}&description=true\nveekun\tVeekun Pokedex\tveekun.com/dex/lookup?lookup={s}\nverbfi\tFinnish Verb Conjugator\twww.dictionar-finlandez.net/online/verbs/conjugate_verb.php?verb={s}\nverbix\tVerbix\tverbix.com/find-verb/?verb={s}\nveroot\tVeroot\tveroot.com/search/{s}\nversus\tVersus\tversus.com/en/{s}\nvicgov vicgovau\tVictorian Government\twww.vic.gov.au/search?q={s}\nvidaxl\twww.vidaxl.nl\twww.vidaxl.nl/catalogsearch/result/?q={s}\nvidlii\tVidLii\twww.vidlii.com/results?q={s}\nvigcit\tThe Vigilant Citizen\tvigilantcitizen.com/?s={s}\nvimdoc\tVimdoc\tvimdoc.sourceforge.net/search.php?search={s}&docs=help\nvivino\tVivino\twww.vivino.com/search/wines?q={s}\nvmdocs\tVMware Docs\tdocs.vmware.com/en/search/#/{s}\nvnillo\tVanillo\tvanillo.co/search?q={s}\nvocadb\tVocaDB\tvocadb.net/Search?filter={s}\nvossey\tVossey.com\twww.vossey.com/recherche/index.php?ac=recherche&titre={s}\nvrchat\tVRChat\tvrchat.net/home/search/{s}\nvscode\tVisual Studio Code Extensions\tmarketplace.visualstudio.com/search?term={s}&target=VSCode&sortBy=Relevance\nvsdocs\tVisual Studio Code Docs\tcode.visualstudio.com/Search?q={s}\nvtfile vthash\tVirusTotal File\twww.virustotal.com/gui/file/{s}\nvtluug\tvtluug wiki\tvtluug.org/w/index.php?title=Special:Search&search={s}\nw3satt\tW3Schools Tag Attributes\twww.w3schools.com/tags/att_{s}.asp\nw3stag\tW3 Schools Tag\twww.w3schools.com/tags/tag_{s}.asp\nwadoku\tWaDoKu\twww.wadoku.de/search/{s}\nwalrus\tThe Walrus\tthewalrus.ca/?s={s}\nwandsk\tWikiwand (sk)\twww.wikiwand.com/sk/{s}\nwanelo\tWanelo\twanelo.com/search?query={s}\nwatson\tWatson\twww.watson.ch/u/search?q={s}\nwdtprs\tFr. Z's Blog (Wdtprs.com)\twdtprs.com/blog/?s={s}\nweb2py\tWeb2Py\tweb2py.com/books/default/search/29?search={s}\nwebbco\tWebb Companies USA\twebbco.us/search.php?q={s}\nwebext\tWebExtension Docs\tdeveloper.mozilla.org/en-US/search?q={s}&topic=addons\nweblio weblioj\tWeblio\twww.weblio.jp/content/{s}\nwebmin\tWebmineral\twebmineral.com/cgi-bin/search/search.pl?sitesearch=&Terms={s}&x=0&y=0\nwebsta\tWebsta\twebsta.me/search/{s}\nweezer\tWeezerpedia\tweezerpedia.com/wiki/index.php?search={s}\nweixin\tweixin\tweixin.sogou.com/weixin?type=2&query={s}\nwetten\tNederlandse wet- en regelgeving\twetten.overheid.nl/zoeken/rs/2,3,4/titel/{s}/\nwetter\twetter.com\twww.wetter.com/suche/?q={s}\nwhatis\tWhatIs.com\twhatis.techtarget.com/wsearchResults/1,290214,sid9,00.html?query={s}\nwhoint\tWorld Health Organization\twww.who.int/search?query={s}\nwhoizh\tHeroku Whoiz\twhoiz.herokuapp.com/lookup?url={s}\nwhosam whosampled\tWhoSampled\twhosampled.com/search/?q={s}\nwickes\tWickes\twww.wickes.co.uk/search?text={s}\nwikith\tThai Wikipedia\tth.wikipedia.org/w/index.php?search={s}\nwiktbr\tWikeriadur\tbr.wiktionary.org/w/index.php?search={s}\nwiktgr\tWikrionary(GR)\tel.m.wiktionary.org/wiki{s}\nwiktla\tLatin Wiktionary\tla.wiktionary.org/wiki/Special:Search?search={s}&go=Define\nwiktnl\tDutch Wiktionary\tnl.wiktionary.org/w/index.php?search={s}&title=Speciaal:Zoeken\nwiktno\tNorwegian Wiktionary (book language)\tno.wiktionary.org/w/index.php?search={s}\nwindev\tWindows Developer Feedback\twpdev.uservoice.com/search?query={s}\nwinget\twinget.run\twinget.run/search?query={s}\nwissen\twissen.de\twww.wissen.de/wissensserver/search?keyword={s}\nwmphab\tWikimedia Phabricator installation\tphabricator.wikimedia.org/search/?query={s}\nwookie starwars\tWookiepedia\tstarwars.wikia.com/wiki/Special:Search?search={s}&go=&fulltext=Search\nworten\tWorten\twww.worten.es/?qs={s}\nwowtrk\tWOW TRK\twww.wowtrk.com/offers/?keyword={s}\nwrdefr wrfrde\tWordReference DE -> FR\twww.wordreference.com/frde/{s}\nwrende\tWordReference en->de\twww.wordreference.com/ende/{s}\nwrenes\tWordReference (enes)\twww.wordreference.com/redirect/translation.aspx?w={s}&dict=enes\nwrengr\twordreference english to greek translation\twww.wordreference.com/engr/{s}\nwrennl\tWordReference (ennl)\twww.wordreference.com/ennl/{s}\nwrenpl\tWordReference (enpl)\twww.wordreference.com/enpl/{s}\nwrensv wrsven\tWordReference en->sv\twww.wordreference.com/ensv/{s}\nwresen\tWordReference (esen)\twww.wordreference.com/es/en/translation.asp?spen={s}\nwresit\tWordReference es > it\twww.wordreference.com/esit/{s}\nwrespt\tWordReference (espt)\twww.wordreference.com/espt/{s}\nwrfres\tWordReference (fres)\twww.wordreference.com/fres/{s}\nwrgren\twordreference greek to english translation\twww.wordreference.com/gren/{s}\nwrnlen\tWordReference NL -> EN\twww.wordreference.com/nlen/{s}\nwrplen\tWord Reference\twww.wordreference.com/plen/{s}\nwrsyes\tWord Reference Spanish Synonym\twww.wordreference.com/sinonimos//{s}\nwuming\tWu Ming Foundation\twww.wumingfoundation.com/giap/?s={s}\nwurthe\tWurth Elektronik\twww.we-online.com/web/en/wuerth_elektronik/searchpage.php?search={s}\nxinhua\tXinhuanet\tso.news.cn/#search/0/{s}/1/\nyayimg\tYAYIMAGES\tyayimages.com/search?phrase={s}\nyelpde\tYelp.de\twww.yelp.de/search?find_desc={s}&ns=1&rpp=10&find_loc=\nyelpsd\tYelp San Diego\twww.yelp.com/search?find_desc={s}&find_loc=san+diego&ns=1\nyjwiki\tYoung Justice Wiki\tyoungjustice.wikia.com/wiki/Special:Search?query={s}\nyoudao\tYoudao\twww.youdao.com/search?q={s}&ue=utf8&keyfrom=web.index\nyoupak clipzag\tClipzag\tclipzag.com/search?q={s}\nyourei\tYourei.jp\tyourei.jp/{s}\nytdate\tYouTube (sort by date)\twww.youtube.com/results?search_query={s}&search_sort=video_date_uploaded\nytlist\tYouTube Playlist\twww.youtube.com/results?filters=playlist&lclk=playlist&search_query={s}\nytrack\tYouTrack\tyoutrack.jetbrains.com/issues?q={s}\nzameq2\tZAM - EQ2\teq2.zam.com/search.html?q={s}\nzanran\tZanran\twww.zanran.com/q/?search={s}\nzapiks\tZapiks\twww.zapiks.fr/search.php?action=search&search={s}\nzappos\tZappos\twww.zappos.com/{s}\nzargan\tZargan\twww.zargan.com/tr/q/{s}\nzbmath\tZentralblatt MATH Database\twww.zentralblatt-math.org/zbmath/search/?q={s}\nzbsamp\tZapadni Balkan SA:MP\twww.zbsamp.com/index.php?action=search2;search={s}\nzenodo\tZenodo\tzenodo.org/search?q={s}\nzikinf\tZikinf\twww.zikinf.com/recherche/?query={s}\nzillow\tZillow\twww.zillow.com/homes/{s}_rb/\nzomato\tZomato\tzomato.com/restaurants?q={s}\nzoopla\tZoopla\twww.zoopla.co.uk/search/?q={s}&geo_autocomplete_identifier=&country_code=&flatshare_q=&section=for-sale&search_source=nav&include_shared_ownership=true&include_retirement_homes=true&new_homes=include\nzulily\tzulily\twww.zulily.com/search?q={s}\n27crags\t27crags\t27crags.com/site/search?qs={s}\n3tailer\t3tailer\t3tailer.com/search/?q={s}\n4chnews\t4chan's /news/ board\tboards.4chan.org/news/catalog#s={s}\n4shared\t4shared\tsearch.4shared.com/q/CCAD/1/{s}\n7switch\t7switch\twww.7switch.com/fr/list/search/page/1?q={s}\n8tracks\t8tracks\t8tracks.com/explore/all?q={s}\nabadise\tAbadis English to Persian dictionary\tdictionary.abadis.ir/?LnType=entofa&Word={s}\nabadisf\tAbadis Persian to English dictionary\tdictionary.abadis.ir/?lntype=fatoen&word={s}\nabcnews\tABCNews\tabcnews.go.com/search?searchtext={s}\nabfahrt\tAbfahrtsplan Deutsche Bahn\tmobile.bahn.de/bin/mobil/bhftafel.exe/dox?input={s}&productsFilter=1111111111000000&time=actual&maxJourneys=40&start=Suchen&boardType=Abfahrt&rt=1\nabshire\tAberdeenshire council\taberdeenshire.gov.uk/search?search={s}\nabtimes abandonia\tAbandoned Times (fka Abandonia)\twww.abandonedtimes.com/?s={s}\nabuseip\tAbuseIPDB\twww.abuseipdb.com/check/{s}\nacortar shorten\tCortas\tcortas.elpais.com/encode.pl?u=https://{s}\nadablog\tAdafruit Blog\tblog.adafruit.com/?s={s}\naddgene\tAddgene\twww.addgene.org/search/advanced/?q={s}\naddtips\tAddictive Tips\twww.addictivetips.com/archives/search/?q={s}\nadslabs\tNASA ADS Labs\tlabs.adsabs.harvard.edu/ui/cgi-bin/topicSearch?q={s}\nadtalem\tAdtalem Careers\tcareers.adtalem.com/us/en/search-results?keywords={s}\nadverts\tAdverts.ie\twww.adverts.ie/for-sale/q_{s}/\naerobis\taerobis fitness\twww.aerobis.com/en/?s={s}\nagerrit\tAndroid Code Review (Gerrit)\tandroid-review.googlesource.com/q/{s}\nagorail\tAgora.co.il\tagora.co.il/toGet.asp?iseek={s}\naikatsu\tAikatsu Wikia\taikatsu.wikia.com/wiki/Special:Search?query={s}\naistars\tAikatsu Stars Wikia\taikatsustars.wikia.com/wiki/Special:Search?query={s}\nakiduki\takizukidenshi\takizukidenshi.com/catalog/goods/search.aspx?keyword={s}&goods=&number=&name=&min_price=&max_price=&search.x=0&search.y=0\nalatest\talaTest\talatest.de/searchaction.html?keyword1={s}\nalberta\tGovernment of Alberta\twww.alberta.ca/search-results.aspx?q={s}\nalesund\talesund kommune\talesund.kommune.no/sok.aspx?MId1=8&searchTerm={s}\nalexalt\tAlexalt\twww.alexalt.es/?s={s}\nalexasi\talexa\twww.alexa.com/siteinfo/{s}\nalexion\tAlexion CRM software\talexion.nl/?s={s}&post_type=faq\nalibris\talibris\twww.alibris.com/booksearch?keyword={s}\nallegro\tAllegro\tallegro.pl/listing?string={s}\nallelec aretronics\tAretronics (fka All Electronics)\taretronics.com/search?type=product&q={s}\nalmanac\tThe Old Farmer's Almanac\twww.almanac.com/store/product-search?keys={s}\namalexa\tAmazon Alexa Skills Search Page\twww.amazon.com/s?k={s}&i=alexa-skills\namcloud\tAmazon Cloud\twww.amazon.com/clouddrive/#G=0&path={s}\nametsoc\tAmerican Meteorology Society\tjournals.ametsoc.org/action/doSearch?AllField={s}\namnesty\tAmnesty International\twww.amnesty.org/en/search/?q={s}\nampwhat amp-what\tAmp What\twww.amp-what.com/unicode/search/{s}\namukmp3\tAmazon.co.uk MP3\twww.amazon.co.uk/s?k={s}&i=digital-music\namusing\tAmusing Planet\twww.google.com/cse?cx=partner-pub-4049870445958322:pxmbpw-atgu&ie=ISO-8859-1&q={s}\nanagram\tOne Across\twww.oneacross.com/cgi-bin/search_anagram.cgi?p0={s}&c0=&s=+Go+\nanghami\tanghami\twww.anghami.com/search/{s}\nanimeka\tAnimeka\tanimeka.com/search/index.html?req={s}\nanoikis\tAnoik.is\tanoik.is/systems/{s}\nanswers\tAnswers.com\twww.answers.com/{s}\nantiwar\tAntiwar.com\tnews.antiwar.com/?s={s}\nantonym\tSynonyms.net\twww.synonyms.net/antonyms/{s}\nantyweb\tAntyweb\tantyweb.pl/?s={s}\nao3tags\tArchive of Our Own (Tag Search)\tarchiveofourown.org/tags/search?query[name]={s}\naplcart\tAPLcart\taplcart.info/?q={s}\napplebr\tApple (Brasil)\twww.apple.com/br/search/{s}\naptoide\tAptoide.com\ten.aptoide.com/search?query={s}\narageek\tArageek\twww.arageek.com/?s={s}\narcblog\tArcGIS Blogs\twww.esri.com/en-us/search/?q={s}\narchaur\tArchLinux User Repository\taur.archlinux.org/packages?O=0&K={s}\narchive\tInternet\tarchive.org/search.php?query={s}\nardmoor\tArdMoor\twww.ardmoor.co.uk/search/{s}\narduino\tArduino Stack Exchange\tarduino.stackexchange.com/search?q={s}\nargosie\tArgos Ireland\twww.argos.ie/webapp/wcs/stores/servlet/Search?storeId=10152&catalogId=14551&langId=111&searchTerms={s}\narkwiki\tArk official Wiki\tark.wiki.gg/index.php?search={s}\narmtemp\tAzure Quickstart Templates\tazure.microsoft.com/de-de/resources/templates/?term={s}\nartfire\tArtFire\twww.artfire.com/browse/?term={s}\nartsmia\tThe Collection at the Minneapois Institute of Arts\tcollections.artsmia.org/index.php?page=search#query={s}\nartstor\tArtStor\tlibrary.artstor.org/#/search/{s};page=1;size=48\nartwork\tartcyclopedia.com\twww.artcyclopedia.com/scripts/tsearch.pl?t={s}&type=2\naskimam\tASK IMAM\taskimam.org/public/processsearch/Question.keywords:{s}/Question.type:1\natmatix\tATmatix\twww.atmatix.pl/patterns/all?q={s}\naud2eur\tXE (AUD2EUR)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=AUD&To=EUR\naud2gdp\tXE (AUD2GBP)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=AUD&To=GBP\naud2usd\tXE (AUD2USD)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=AUD&To=USD\naudible audible.com\tAudible.com\twww.audible.com/search?advsearchKeywords={s}\naudubon\tNational Audubon Society\twww.audubon.org/search/node?keys={s}\nausopen\tAustralian Open\tausopen.com/search?search={s}\nauspost\tAustralia Post\tauspost.com.au/track/track.html?id={s}\naustlii\tAustLII (Australasian Legal Information Institute)\twww.austlii.edu.au/cgi-bin/sinosrch.cgi?query={s}&results=50&submit=Search&mask_world=&mask_path=&callback=on&method=auto&meta=/au\nautobus\tseznam-autobusu.cz\tseznam-autobusu.cz/seznam?numberPlateOrNumber={s}\nautocar\tAutocar.co.uk\twww.autocar.co.uk/SearchResults.aspx?q={s}\nautosar\tAutosar\twww.autosar.org/nc/document-search/?tx_sysgsearch_pi1[query]={s}\navakotw wavakot\tAvakot Wiki\twiki.avakot.org/?search={s}\navaktiv\talpenvereinaktiv\twww.alpenvereinaktiv.com/en/search/?q={s}\nawisdom\tAncient Wisdom\twww.ancientwisdom.biz/search.php?q={s}\nazfonts\tAZFonts\twww.azfonts.net/search.html?query={s}\nbabdedk\tbab\tfr.bab.la/dictionnaire/danois-allemand/{s}\nbabende\ten.bab.la/dictionary/english-german/\ten.bab.la/dictionary/english-german/{s}\nbabeneo\tBab.la English-Esperanto\ten.bab.la/dictionary/english-esperanto/{s}\nbabensw\tbab.la english swedish\ten.bab.la/dictionary/english-swedish/{s}\nbabesde\tbab.la Spanish-German\tde.bab.la/woerterbuch/spanisch-deutsch/{s}\nbabplru\tBab.la pl ru\tpl.bab.la/slownik/polski-rosyjski/{s}\nbaixaki\tBaixaki\twww.baixaki.com.br/busca.asp?q={s}\nbargain\tShopping-Bargains\twww.shopping-bargains.com/?s={s}\nbase64e\tcryotography.cc\tcryptography.cc/convert?text={s}&algorithm=base64encode\nbazarbg\tbazar.bg\tbazar.bg/obiavi?q={s}\nbbcfood\tBBC Food\twww.bbc.co.uk/food/recipes/search?keywords={s}&x=0&y=0\nbbcnews\tBBC News\twww.bbc.co.uk/search/news/?q={s}\nbcb-atm\tBCB ATM\tbcb-atm.com/map?keyword={s}\nbedbath\tBed Bath and Beyond\twww.bedbathandbeyond.com/store/s/{s}\nbedrock\tBedrock Co.\tbedrockgranitecompany.com/?s={s}\nbeewigs\tBees Beauty\tbeewigs.com/search?q={s}\nbehance\tbehance\twww.behance.net/search?search={s}\nbergfex\tbergfex\twww.bergfex.com/sommer/suchen/?q={s}\nberneri\tCircolo anarchico \"C. Berneri\"\tcircoloberneri.indivia.net/?s={s}\nbeslist\tBESLIST.nl\twww.beslist.nl/products/r/{s}/\nbetches\tBetches\twww.betches.com/search/{s}\nbibgent\tBibliotheek Gent\tzoeken.gent.bibliotheek.be/?q={s}\nbiblija\tBiblija.net\twww.biblija.net/biblija.cgi?m={s}\nbiblsrv\tBibleserver\twww.bibleserver.com/search/{s}\nbigfish\tBig Fish Games\twww.bigfishgames.com/download-games/search.html?search={s}\nbigoven\tBigOven\twww.bigoven.com/recipes/{s}/best\nbikenet\tBikenet\tbikenet.nl/occasions/?zoeken={s}\nbiltema\tBiltema\twww.biltema.se/soksida/?query={s}\nbiluppg\tBiluppgifter\tbiluppgifter.se/fordon/{s}\nbinggif\tBing Animated Images (GiFs)\twww.bing.com/images/search?q={s}&qft=+filterui:photo-animatedgif\nbintray\tJFrog Bintray\tbintray.com/search?query={s}\nbiobelp\tbiohelp\twww.biohelp-profi.at/store-search-result.php?keywords={s}\nbiogrid\tBioGRID\tthebiogrid.org/search.php?search={s}\nbiology\tAll You Need Is Biology\tallyouneedisbiology.wordpress.com/?s={s}\nbiorxiv\tbioRxiv\tbiorxiv.org/search/{s}\nbirikim\tBirikim Dergisi\twww.birikimdergisi.com/arama/{s}\nbitcoin\tBlockchain.info\tblockchain.info/search?search={s}\nbitlair\tbitlair\twiki.bitlair.nl/index.php?title=Special:Search&search={s}&go=Go\nbitview\tBitView\twww.bitview.net/results.php?search={s}&t=Search+Videos\nbizgift\tBizgift.vn\tbizgift.vn/?s={s}\nbizrate\tBizrate\twww.bizrate.com/classify?search_box=1&keyword={s}&originalKeyword=&SEARCH_GO=\nbkkpost\tBangkok Post\tsearch.bangkokpost.com/search/result_advanced?category=all&xChannel=&q={s}\nbkshare\tBookshare.org\twww.bookshare.org/search?keyword={s}\nbladehq\tBladeHQ\twww.bladehq.com/?search={s}\nblender\tBlender Manual\tdocs.blender.org/manual/en/latest/search.html?q={s}&check_keywords=yes\nblocket\tBlocket\twww.blocket.se/annonser/hela_sverige?q={s}\nbodyfit\tBody & Fit\twww.bodyandfit.com/nl-nl/search?text={s}\nbolapkg parabola\tParabola GNU/Linux Packages\twww.parabola.nu/packages/?q={s}\nbonfire\tBonfire\twww.bonfire.com/results/{s}\nbookbaz\tBookBaz\tbookbaz.ir/?s={s}\nbookdep\tbookdepository\tbookdepository.com/search?searchTerm={s}&search=Find+book\nbookeen\tBookeen Store\twww.bookeenstore.com/search?words={s}\nbooknet\tBooknet\twww.booknet.co.il/subc.asp?serin=3&c=3947&ser={s}\nboomkat\tboomkat\tboomkat.com/products?q[keywords]={s}\nbootleg\tBootleg Games Wiki\tbootleggames.wikia.com/wiki/Special:Search?search={s}\nbotlist\tBotlist\tbotlist.co/search?query={s}\nbourbon\tBourbon\tbourbon.io/docs/?q={s}\nbrakdag\tBrakdag\tbrakdag.nl/?s={s}\nbritish\tBritish Slang\twww.britishslang.co.uk/search/default.aspx?q={s}\nbrl2eur\tXE (brl2eur)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=BRL&To=EUR\nbrl2gbp\tXE (brl2gdp)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=BRL&To=GBP\nbrl2usd\tXE (brl2usd)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=BRL&To=USD\nbro-ids\tThe Bro Network Security Monitor\twww.bro.org/sphinx/search.html?check_keywords=yes&q={s}\nbrutsel\tBrutsellog Eetblog\twww.brutsellog.nl/?s={s}\nbsishop\tBSI Shop\tshop.bsigroup.com/SearchResults/?q={s}\nbsocial\tBing Social\twww.bing.com/social/search/updates?q={s}\nbtcaddr\tBlockchain Address\twww.blockchain.com/btc/address/{s}\nbunware bunnings\tBunnings Warehouse\twww.bunnings.com.au/search/products?q={s}&redirectFrom=Any\nburbuja\tBurbuja.info\twww.burbuja.info/inmobiliaria/search.php?do=process&query={s}\nbuycott\tBuycott\twww.buycott.com/search/all?query={s}\nbwbooks\tBetter World Books\twww.betterworldbooks.com/search/results?q={s}\nc2csite\tCamp to Camp (sites)\twww.camptocamp.org/documents/search?type=sites&q={s}\ncadence\tCadence Community\twww.cadence.com/content/cadence-www/global/en_US/home/search.html?k={s}\ncallook\tCallook\tcallook.info/{s}\ncamelfr\tCamelCamelCamel (French)\tfr.camelcamelcamel.com/search?sq={s}\ncamesen\tCambridge Dictionary Spanish-English\tdictionary.cambridge.org/dictionary/spanish-english/{s}\ncamfren\tCambridge French-English Dictionary\tdictionary.cambridge.org/dictionary/french-english/{s}\ncamplen\tCambridge Polish-English Dictionary\tdictionary.cambridge.org/dictionary/polish-english/{s}\ncandade\tC-and-A DE\twww.c-and-a.com/webapp/wcs/stores/servlet/SearchDisplay?catalogId=10001&storeId=10153&langId=-3&articleSearch=false&searchTerm={s}&x=0&y=0\ncapital\tCapital.bg\twww.capital.bg/search.php?stext={s}\ncastbox\tCastBox\tcastbox.fm/podcasts/{s}\ncbsnews\tCBSNews\tsearch.cbsnews.com/?source=cbs&q={s}\nccplace\tCoworking & Coffee: search for place\twww.coworking.coffee/places?q={s}\ncdandlp\tcdandlp\twww.cdandlp.com/en/search/?q={s}\ncdirect\tcomdirect\twww.comdirect.de/inf/search/general.html?SEARCH_VALUE={s}\ncernmap\tCern map\tmaps.cern.ch/mapsearch/mapsearch.htm?n=['{s}']\ncharity charitynavigator\tCharity Navigator\twww.charitynavigator.org/index.cfm?bay=search.results&keyword_list={s}\ncharmed\tThe Charmed Wikia\tcharmed.wikia.com/wiki/Special:Search?search={s}\ncheatcc cheatcodes gamecheats\tCheatCC.com\twww.cheatcc.com/search/{s}/\ncheck24\tCheck24 Preisvergleich\tpreisvergleich.check24.de/suche.html?query={s}\ncheddar\tCheddar\tcheddar.com/search?q={s}\nchicken\tChicken Scheme\twiki.call-cc.org/search?text={s}\nchinook\tUniversity of Colorado Libraries Catalog\tucblibraries.summon.serialssolutions.com/search?q={s}\nchordie\tChordie\twww.chordie.com/?q={s}\ncircuit\tRacingCircuits.info\tracingcircuits.info/misc/search-results.html?search={s}\ncitatum\tCitatum\twww.citatum.hu/kereso.php?kereses={s}\nclearly\tClearly.ca\twww.clearly.ca/eyewear/search?query={s}\nclicrbs\tClicRBS\twww.clicrbs.com.br/busca/rs/?q={s}\nclipart\tMicrosoft Clipart\toffice.microsoft.com/en-us/clipart/results.aspx?qu={s}&sc=20\ncliqist\tCliqist\tcliqist.com/?s={s}\nclojars\tClojars\tclojars.org/search?q={s}\nclojure clojuredocs\tClojure Docs\tclojuredocs.org/search?x=0&y=0&q={s}\ncloogle\tCloogle\tcloogle.org/#{s}\ncmake30\tCMake 3.0 Documentation\twww.cmake.org/cmake/help/v3.0/search.html?q={s}\ncny2eur\tXE (cny2eur)\twww.xe.com/currencyconverter/convert/?From=CNY&To=EUR&Amount={s}\ncodegov\tCode.gov\tcode.gov/search?query={s}\ncodrops\tCodrops\ttympanus.net/codrops/?s={s}\ncololib\tColorado State University library\tcolostate-primo.hosted.exlibrisgroup.com/primo-explore/search?vid=01COLSU&lang=en_US&primoQueryTemp=d&search_field=any&search_scope=Everything&query=any,contains,{s}\ncomixeu\tComixology.eu\twww.comixology.eu/search?search={s}\ncomixuk\tComiXology UK\twww.comixology.co.uk/search?search={s}&submit=Submit\ncompass\tCompass\tcompass-style.org/search/?q={s}\nconarte\tCONARTE\tconarte.org.mx/?s={s}\nconsent\tConsent Games\tconsent.games/?s={s}\nconvert\tClipConverter.cc\twww.clipconverter.cc/?url={s}\ncookpad\tCookpad\tcookpad.com/search/{s}\ncoolapk\tCoolapk\twww.coolapk.com/search?q={s}\ncoop_de\tCoop (DE)\twww.coop.ch/pb/site/search/search/2057/Lde/index.html?qs={s}&fr=coop2012&SuchButton.x=0&SuchButton.y=0&search=search&backend=backend_coop2012&la=de&_sid=4aea1684-910e-4741-9099-86fff3d8a570\ncoop_fr\tCoop (FR)\twww.coop.ch/pb/site/search/search/2057/Lfr/index.html?qs={s}&fr=coop2012&SuchButton.x=0&SuchButton.y=0&search=search&backend=backend_coop2012&la=fr&_sid=2fae98df-7f08-49a8-86b5-38148b71ebdb\ncoop_it\tCoop (IT)\twww.coop.ch/pb/site/search/search/2057/Lit/index.html?qs={s}&fr=coop2012&SuchButton.x=0&SuchButton.y=0&search=search&backend=backend_coop2012&la=it&_sid=537d493c-9c35-41dc-8881-d878b57e702f\ncoop_se\tCoop Sweden\twww.coop.se/Sok/Receptsok/{s}\ncop2usd\tXe (cop2usd)\twww.xe.com/currencyconverter/convert/?From=COP&To=USD&Amount={s}\ncopilot\tMicrosoft Copilot\tcopilot.microsoft.com/?q={s}&bypassredir=1\ncosmoty\tCOSMOTY.de\twww.cosmoty.de/suche/{s}/\ncouleur\tCouleur Science\tcouleur-science.eu/index.php?q={s}\ncountry\tCountryCode.org\twww.countrycode.org/{s}\ncourant\tHartford Courant\twww.courant.com/search/dispatcher.front?target=article&sortby=display_time++descending&Query={s}\ncourttv\tCourt TV\twww.courttv.com/?s={s}\ncracked\tCracked\twww.cracked.com/search/search.php?sa=search&q={s}\ncraftsy\tCraftsy\twww.craftsy.com/search?query={s}\ncrawldb\t##Crawl Learndb\tloom.shalott.org/learndb.html#{s}\ncritiki\tCritiki\tcritiki.com/search/?t={s}\ncrocker\tBetty Crocker\twww.bettycrocker.com/search?term={s}\ncrowdin\tCrowdin\tcrowdin.com/projects?q={s}#advanced-search\ncstrade gotrade\t/r/globaloffensivetrade\twww.reddit.com/r/GlobalOffensiveTrade/search?q={s}&restrict_sr=on&sort=new&t=all\nctvnews\tCTV News\twww.ctvnews.ca/search-results/search-ctv-news-7.137?q={s}\ncubanet\tCubanet\twww.cubanet.org/?s={s}\ncults3d\tcults3d\tcults3d.com/fr/recherche?utf8=%E2%9C%93&q={s}\nczk2eur\tXE (czk2eur)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=CZK&To=EUR\ndagobah\tDagobah Flash Gallery\tdagobah.net/?search={s}\ndaniweb\tDaniWeb\twww.daniweb.com/search/index?q={s}\ndariusf\tDarius Foroux\tdariusforoux.com/?s={s}\ndartlib\tDartmouth College Libraries\tsearch.library.dartmouth.edu/discovery/search?vid=01DCL_INST:01DCL&tab=All&search_scope=MyInst_and_CI&mode=basic&displayMode=full&bulkSize=10&highlight=true&dum=true&query=any,contains,{s}&displayField=all&pcAvailabilityMode=true\ndartpub\tDart Packages\tpub.dartlang.org/packages?q={s}\ndatagov\tData.Gov\tcatalog.data.gov/dataset?q={s}&sort=score+desc,+name+asc\ndatpiff\tDatpiff\tdatpiff.com/mixtapes-search?criteria={s}&sort=rating\ndavidsw\tDavidSW\tdavidsw.com/?s={s}&post_type=product\ndbguide\tDotabuff Hero Guides\twww.dotabuff.com/heroes/{s}/guides\ndbmovie\tDouban (movie)\tmovie.douban.com/subject_search?search_text={s}&cat=1002\ndbmusic\tDouban Music\tmusic.douban.com/subject_search?search_text={s}&cat=1003\ndbpedia\tDBPedia\twiki.dbpedia.org/Search?phrase={s}\nddg-api\tDuckDuckGo API\tapi.duckduckgo.com/?q={s}&o=json&pretty=1&no_html=1&no_redirect=1\nddg-day\tDuckDuckGo (past day)\tduckduckgo.com/?q={s}&df=d\nddg-tim ddg-timer\tDuckDuckGo Timer\tduckduckgo.com/?q=timer+{s}&ia=answer\ndealabs\tDealabs\twww.dealabs.com/search/?q={s}\ndebwiki\tdebian.org\twiki.debian.org/FrontPage?action=fullsearch&context=180&value={s}&titlesearch=Titles\ndecitre\tDecitre\twww.decitre.fr/rechercher/result/?q={s}\ndedalus\tUniversity of Sao Paulo Library\tdedalus.usp.br/F/?func=find-b&request={s}\ndeeplef\tDeepL (enfr)\twww.deepl.com/translator#en/fr/{s}\ndeepleg\tDeepL (ende)\twww.deepl.com/translator#en/de/{s}\ndeeplen deepleen\tDeepL ES-EN\twww.deepl.com/translator#es/en/{s}\ndeeplfr\tdeepl.com\twww.deepl.com/translator#fr/en/{s}\ndeeplge\tDeepL (deen)\twww.deepl.com/translator#de/en/{s}\ndeeplru\tDeepL Translator (RU)\twww.deepl.com/ru/translator#en/ru/{s}\ndelfiee\tDelfi.ee\totsing.delfi.ee/find?c=dns&q={s}&x=0&y=0\ndevotee\tDevot:ee\tdevot-ee.com/search/results?keywords={s}&addon_version_support=ee2\ndevrant\tdevRant\tdevrant.com/search?term={s}\ndevtube\tDevTube\tdev.tube/?q={s}\ndialnet\tDialnet\tdialnet.unirioja.es/buscar/documentos?querysDismax.DOCUMENTAL_TODO={s}\ndigiato\tdigiato\tdigiato.com/?q={s}:\ndigikey\tDigi-Key\twww.digikey.com/product-search/en?x=17&y=13&lang=en&site=us&KeyWords={s}\ndigitec\tDigitec\twww.digitec.ch/Search?q={s}\ndilbert\tDilbert\tdilbert.com/search_results?terms={s}\ndiscord\tDiscord Invite\tdiscordapp.com/invite/{s}\ndissent\tDissenter\tdissenter.com/search?q={s}\ndivaliu\tdivaliu\tliu.diva-portal.org/smash/resultList.jsf?searchType=SIMPLE&query={s}\ndjtrans\tDictJuggler.net Japanese-English and English-Japanese Translation Dictionary\twww.dictjuggler.net/en/yakugo/?word={s}\ndkstore\tDocker Store\tstore.docker.com/search?q={s}\ndndwiki\tDungeons and Dragons Wiki\tdnd-wiki.org/w/index.php?search={s}\ndnevnik\tDnevnik.bg\twww.dnevnik.bg/search/{s}\ndocksal\tDocksal\tdocksal.readthedocs.io/en/master/search.html?q={s}\ndogpile\tDogpile\tresults.dogpile.com/search/web?q={s}&ql=&topSearchSubmit.x=0&topSearchSubmit.y=0&fcoid=417&fcop=topnav&fpid=27&om_nextpage=True\ndolphin\tDolphin Emulator Wiki\twiki.dolphin-emu.org/index.php?title=Special:Search&profile=default&search={s}&fulltext=Search\ndomainr\tDomainr\tdomainr.com/?q={s}\ndotwhat\tDotWhat\tdotwhat.net/search/{s}\ndouglas\tDouglas\twww.douglas.nl/nl/search?q={s}\ndpdpost\tDPD\ttracking.dpd.de/parcelstatus?query={s}&locale=en_DE\ndpldocs\tThe D Programming Language's Unofficial Docs\tdpldocs.info/locate?q={s}\ndpolicy\tDebian Policy Manual\twww.debian.org/doc/debian-policy/search.html?q={s}&check_keywords=yes&area=default\ndraomai\tDRAOMAI\tviolettacyra.blogspot.com/search/?term={s}\ndropbox\tDropbox\twww.dropbox.com/search/personal?query={s}\ndropout\tDropout\twww.dropout.tv/search?q={s}\ndrupmod\tDrupal modules repository\twww.drupal.org/project/project_module/token?f[0]=&f[1]=&f[2]=&f[3]=&f[4]=sm_field_project_type:full&f[5]=&f[6]=&text={s}&solrsort=iss_project_release_usage+desc&op=Search\ndsource\tDebian Code Search\tcodesearch.debian.net/search?q={s}\ndstarve dontstarve\tDon't Starve Wiki\tdontstarve.wiki.gg/index.php?search={s}\nduluxdc\tDulux Decorator Centre\twww.duluxdecoratorcentre.co.uk/servlet/SiteAdvancedSearchHandler?searchString={s}\nduluxuk\tDulux UK\twww.dulux.co.uk/en/search?s={s}\ndumpert\tDumpert\twww.dumpert.nl/tag/{s}/\ndymocks\tDymocks Booksellers\twww.dymocks.com.au/books/?term={s}\neastbay\tEastbay\twww.eastbay.com/_-_/keyword-{s}\neasybib\tEasybib\twww.easybib.com/cite/eval?url={s}\neatthis\teat-this.org\twww.eat-this.org/?s={s}\nebookde\teBook.de\twww.ebook.de/de/quickSearch?searchString={s}\neconbiz\tEconbiz\twww.econbiz.de/Search/Results?lookfor={s}&type=AllFields&submit=Suchen\neconlib\tLibrary of Economics and Liberty\teconlib.org/cgi-bin/fullsearch.pl?query={s}\necowiki\tEco Wiki\twiki.play.eco/index.php?search={s}&title=Special:Search\nedutalk\tedutalk.id\tedutalk.id/?s={s}\negghead\tEgghead\tegghead.io/search?q={s}\nelastic\tElasticsearch Documentation\twww.elastic.co/search?q={s}&section=Learn/Docs/\nelfster\tElfster\twww.elfster.com/shop/search/?q={s}\nelheneu\tElhuyar Hiztegia EN-->EU\thiztegiak.elhuyar.eus/en_eu/{s}\nelheseu\tElhuyar Hiztegia ES-->EU\thiztegiak.elhuyar.eus/es_eu/{s}\nelheuen\tElhuyar Hiztegia EU-->EN\thiztegiak.elhuyar.eus/eu_en/{s}\nelheues\tElhuyar Hiztegia EU-->ES\thiztegiak.elhuyar.eus/eu_es/{s}\nelheufr\tElhuyar Hiztegia EU-->FR\thiztegiak.elhuyar.eus/eu_fr/{s}\nelhfreu\tElhuyar Hiztegia FR-->EU\thiztegiak.elhuyar.eus/fr_eu/{s}\nelmundo\tEl Mundo\tariadna.elmundo.es/buscador/archivo.html?q={s}&b_avanzada=\neloquii\tEloquii\twww.eloquii.com/on/demandware.store/Sites-eloquii-Site/default/Search-Show?q={s}\nemplois\tJobillico.com\twww.jobillico.com/recherche-emploi/0?skwd={s}&scty=&icty=0&ipc=0&sil=&sjdpl=&sdl=&imc1=0&imc2=0&flat=0&flng=0&mfil=40&ipg=1&clr=1\nengadin stmoritz\tEngadin St. Moritz\twww.engadin.ch/de/guide/suche?q={s}\nengrish\tEngrish\twww.engrish.com/?s={s}\nengtips\tEng Tips\twww.eng-tips.com/search.cfm?q={s}&action=search\neoearth\tEncyclopedia of Earth\twww.eoearth.org/results/all/?searchnext=true&q={s}\nepfldir\tEPFL Directory\tsearch.epfl.ch/psearch.action?q={s}&f=directory&lang=en&pageSize=10&sort=\neshopuk\tNintendo eShop UK\twww.nintendo.co.uk/Search/Search-299117.html?q={s}\nesolang\tEsolang\tesolangs.org/w/index.php?search={s}\nesotalk\tesoForum\tesotalk.net/#search:{s}\nesseffr\tESSEF (fr)\twww.essef.be/fr/cataloog/index.search.asp?zoek={s}\nestadao\tO Estado de S. Paulo\tbusca.estadao.com.br/?q={s}\netbm.ro\tetbm.ro\twww.etbm.ro/search?Q={s}\neur2brl\tXE (eur2brl)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=EUR&To=BRL\neur2cny\tXE (eur2cny)\twww.xe.com/currencyconverter/convert/?From=EUR&To=CNY&Amount={s}\neur2usd\tXE (eur2usd)\twww.xe.com/currencyconverter/convert/?From=EUR&To=USD&Amount={s}\nevafing\tEVA Fing\teva.fing.edu.uy/course/search.php?search={s}\neventid\tEventID\teventid.net/display.asp?eventid={s}&source=\neventim\tEventim\twww.eventim.de/Tickets.html?affiliate=TUG&fun=search&fuzzy=yes&doc=search&action=grouped&inline=false&suchbegriff={s}&btn=true&x10=4\nevirtat\tEstante Virtual (by author and/or title)\twww.estantevirtual.com.br/q/{s}\nevirtau\tEstante Virtual (by author)\twww.estantevirtual.com.br/qau/{s}\nevirted\tEstante Virtual (by publisher)\twww.estantevirtual.com.br/qed/{s}\nexalead\tExalead\twww.exalead.com/search/web/results/?q={s}\nexistgo\tExist.ua\texist.ua/price.aspx?pcode={s}&sortType=\nexpired\tExpired Domains\twww.expireddomains.net/domain-name-search/?searchinit=1&q={s}\nexplara\tExplara\twww.explara.com/search/{s}\nfabienm\tfabienm\twww.fabienm.eu/wordpress/?s={s}\nfallout\tFallout Wiki\tfallout.wiki/wiki/Special:Search?search={s}&fulltext=Search\nfanartm\tFanart.tv (Music)\tfanart.tv/?s={s}&sect=2\nfancade\tFancade\twww.fancade.com/search/?q={s}\nfanlore\tFanlore\tfanlore.org/w/index.php?search={s}\nfansale\tfansale\twww.fansale.de/fansale/events.htm?searchText={s}\nfarmfor\tBlog do Farmfor\twww.farmfor.com.br/?s={s}\nfarnell\tFarnell (UK)\tuk.farnell.com/webapp/wcs/stores/servlet/Search?&st={s}\nfcpeuro\tFCP Euro\twww.fcpeuro.com/products?utf8=%E2%9C%93&keywords={s}\nfdobugs\tfreedesktop.org bugs\tbugs.freedesktop.org/buglist.cgi?quicksearch={s}\nffstory\tFanFiction Stories\twww.fanfiction.net/search.php?keywords={s}&type=story&match=any&formatid=any&sort=0&genreid1=0&genreid2=0&characterid1=0&characterid2=0&characterid3=0&characterid4=0&words=0&ready=1&categoryid=0\nffxivtc\tFFXIV Teamcraft\tffxivteamcraft.com/search?query={s}&onlyRecipes=true\nfileext\tFile-Extensions.org\twww.file-extensions.org/search/?searchstring={s}\nfilmart\tFilmArt Gallery\tfilmartgallery.com/pages/search-results?q={s}\nfindlaw\tFindLaw\tpublic.findlaw.com/LCsearch.html?entry={s}\nfirebox\tFirebox\twww.firebox.com/search/{s}\nfirmycz\tfirmy.cz\twww.firmy.cz/?thru=&q={s}\nflickrc\tFlickr (comm/deriv)\twww.flickr.com/search/?q={s}&l=commderiv\nfolkets\tFolkets lexikon\tfolkets-lexikon.csc.kth.se/folkets/#lookup&{s}&0\nfonecta\tFonecta\twww.fonecta.fi/henkilot/haku/-/{s}/\nfootage stockvideo\tdissolve.com\twww.dissolve.com/products?keywords={s}\nfotolog\tFotolog\tfotolog.com/search?query={s}\nfoxnews\tFoxNews\twww.foxnews.com/search-results/search?q={s}\nfpstory\tFictionPress (stories)\twww.fictionpress.com/search/?keywords={s}&ready=1&type=story\nfrazeit\tFrazeIt\tfraze.it/n_search.jsp?q={s}\nfreecol\tFreeCollocation.com\twww.freecollocation.com/search?word={s}\nfreedom\tFreedom Mobile Support\twww.freedommobile.ca/support/search/faq-search-results?q={s}\nfreepik\tFreepik\twww.freepik.com/index.php?goto=2&searchform=1&k={s}\nfreesfx\tfreeSFX\twww.freesfx.co.uk/sfx/{s}\nfreitag\tDer Freitag\twww.freitag.de/@@search?SearchableText={s}&SubmitSearch=Suche\nftbwiki\tUnofficial Feed The Beast Wiki\tftbwiki.org/index.php?title=Special:Search&search={s}\nfunfact\tWTF Fun Fact\twtffunfact.com/?s={s}\nfuskanu\tFuska.nu\tfuska.nu/sok/?search={s}\nfuthead\tFuthead\twww.futhead.com/16/players/?name={s}\nfviewau\tFreeview Australia\twww.freeview.com.au/tv-search/?search={s}&x=0&y=0\ng6month\tGoogle (Past 6 Months)\twww.google.com/search?tbs=qdr:m6&q={s}&safe=off&ie=utf-8&oe=utf-8\ngaccess\tGoogle Accessible\twww.google.com/cse?ie=UTF-8&cx=000183394137052953072:zc1orsc6mbq&q={s}t&btnG=Search\ngadgets\tGdgts\tgdgts.de/?s={s}\ngalaxus\tGalaxus.ch\twww.galaxus.ch/de/Search?searchSectors=0&q={s}\ngalerts\tgoogle alerts\twww.google.com/alerts?q={s}\ngalinos\tgalinos.gr\twww.galinos.gr/web/drugs/main/search?q={s}\ngallica\tGallica\tgallica.bnf.fr/Search?ArianeWireIndex=index&p=1&lang=FR&q={s}\ngamefly\tGamefly\twww.gamefly.com/#!/search/all?q={s}\ngamemar\tGameMar\twww.gamemar.com/arama?tip=1&word={s}\ngayburg\tGayburg\tgayburg.blogspot.com/search?q={s}:\ngbp2brl\tXE (gbp2brl)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=GBP&To=BRL\ngbp2eur\txe.com\twww.xe.com/currencyconverter/convert/?Amount={s}&From=GBP&To=EUR\ngbp2nzd\tXE (gbp2nzd)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=GBP&To=NZD\ngbp2usd\tXE (gbp2usd)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=GBP&To=USD\ngcenter\tGuitar Center\twww.guitarcenter.com/search?typeAheadSuggestion=true&typeAheadRedirect=true&Ntt={s}\ngdoodle\tGoogle Doodles\twww.google.com/doodles?q={s}\ngematsu\tGematsu\tgematsu.com/?s={s}\ngenbank\tGenBank Database\twww.ncbi.nlm.nih.gov/nuccore/?term={s}\ngenshin\tGenshin Impact Wiki\tgenshin-impact.fandom.com/wiki/Special:Search?query={s}\ngeorges\tZeno.org - Georges 1913\twww.zeno.org/Zeno/0/Suche?q={s}&k=Georges-1913\ngeotool\tGeotool\tiplookup.flagfox.net/?ip={s}\ngforums\tGoogle Forums\tproductforums.google.com/forum/#!topicsearch/{s}\nghtopic\tGitHub Topic\tgithub.com/topic/{s}\ngiphytv\tGiphy TV\ttv.giphy.com/{s}\ngit-scm gitdocs\tGit Documentation\tgit-scm.com/search/results?search={s}\nglatest\tGoogle Latest\twww.google.com/search?q={s}&tbs=rltm:1\ngmanews\tGMA NEWS\twww.gmanetwork.com/news/search/?q={s}\ngmarket\tGMarket\tsearch.gmarket.co.kr/search.aspx?keyword={s}\ngodaddy\tgodaddy\twww.godaddy.com/dpp/find?checkAvail=1,1&isc=daytona08&ci=8962&domainToCheck={s}\ngodotqa\tGodot Engine Q&A\tgodotengine.org/qa/search?q={s}\ngonthis\tGossip on This\tgossiponthis.com/search/{s}\ngorilla\tGorilla Sports\twww.gorillasports.de/search?page=search&page_action=query&desc=on&sdesc=on&keywords={s}\ngothere\tgothere.sg\tgothere.sg/maps#q:{s}\ngpcanfr\tGreenpeace Canada (French)\twww.greenpeace.org/canada/fr/System-templates/Site-Settings-Pages/Recherche/?all={s}\ngpindia\tGreenpeace India\twww.greenpeace.org/india/en/System-templates/Search-results/?all={s}\ngrabcad\tGrabCAD\tgrabcad.com/library?per_page=20&query={s}\ngradlep\tgradle plugins\tplugins.gradle.org/search?term={s}\ngrailed\tgrailed\twww.grailed.com/search?search={s}\ngrammis\tGrammis\tgrammis.ids-mannheim.de/suche?search={s}\ngraylog\tGraylog Marketplace\tmarketplace.graylog.org/addons?search={s}\ngreddit\tReddit on Google\twww.google.com/search?q=site:reddit.com+{s}\ngrepmed\tgrepmed\twww.grepmed.com/?q={s}\ngroupon\tGroupon\twww.groupon.com/browse/?query={s}\ngrouvee\tGrouvee\twww.grouvee.com/search/?q={s}\ngrubhub\tGrubHub\twww.grubhub.com/search?queryText={s}\ngsmpunt\tGSMpunt\twww.gsmpunt.nl/zoeken?z={s}\ngtawiki\tGTA Wiki\tgta.wiki/?search={s}&title=Special%3ASearch\ngtzh-cn gtchinese gt-chinese\tGoogle Translate (to Chinese)\ttranslate.google.com/#auto/zh-CN/{s}\ngtzh-tw\tGoogle Translate (to traditional Chinese)\ttranslate.google.com/#auto/zh-TW/{s}\ngumball\tThe Amazing World of Gumball Wiki\ttheamazingworldofgumball.fandom.com/wiki/Special:Search?query={s}\ngumtree\tgmtr\twww.gumtree.com.au/s-melbourne/{s}/k0l3001317\ngv100en\tGoogle Search Verbatim 100 English Results\twww.google.com/search?q={s}&tbo=1&num=100&tbs=li:1&lr=lang_en\ngw2bltc\tGW2BLTC\twww.gw2bltc.com/en/tp/search?name={s}\ngwentdb\tGwentDB\twww.gwentdb.com/search?search={s}\nhaaretz\tHaaretz\twww.haaretz.co.il/misc/search-results?searchType=textSearch&simpleSearch=simpleSearch&text={s}\nhansard\tHansard (UK Parliament)\thansard.parliament.uk/search?searchTerm={s}\nhanzidb\thanziDB\thanzidb.org/character/{s}\nhardocp\t[H]ardOCP\twww.hardocp.com/search/?q={s}\nhashtag\tTwitter Hashtags\tx.com/search?q=\\#{s}\nhastane\tHastane\twww.trhastane.com/arama.php?sehir=0&word={s}\nhaxelib\tHaxelib\tlib.haxe.org/search?v={s}\nheaters\tHeater Shop\twww.heatershop.co.uk/search?query={s}\nheureka\tHeureka!\twww.heureka.cz/?h[fraze]={s}\nhexdocs\tHex Docs\thexdocs.pm/{s}\nhfuboss\tHS Furtwangen BOSS\thsfu.boss.bsz-bw.de/Search/Results?lookfor={s}&limit=20\nhintafi\tHinta.fi\thinta.fi/haku?q={s}\nhistory\tHistory\twww.history.com/search?search-field={s}&x=0&y=0\nhklegco\tHong Kong Leg-Co\twww.legco.gov.hk/tc/search/index.html?q={s}\nhotline\tHotline\thotline.ua/sr/?q={s}\nhtmldog\tHTML Dog\twww.htmldog.com/search/?q={s}\nhubspot\tHubSpot\tknowledge.hubspot.com/search?q={s}\nhvstore\tHV-Store\twww.hv-store.de/navi.php?qs={s}:\nhymnary\tHymnary.org\thymnary.org/search?qu={s}\nhypixel\tHypixel\thypixel.net/player/{s}/\niappmag\tiAppMag\twww.iappmag.de/?s={s}\nibiblio\tibiblio\twww.ibiblio.org/gsearch/?q={s}\nicecast\tIcecast Directory\tdir.xiph.org/search?search={s}\nikanoon indiankanoon\tIndian Kanoon\tindiankanoon.org/search/?formInput={s}\nilfatto\tIl Fatto Quotidiano\twww.ilfattoquotidiano.it/{s}\nillumos\tillumos man\tillumos.org/man/{s}\nilounge\tiLounge\twww.ilounge.com/index.php/search/results/search&keywords={s}\nimagely\tImagely\twww.imagely.com/?s={s}\nimgflip\tImgflip\timgflip.com/search?q={s}\nimgurul\tUpload to imgur\timgur.com/api/upload/?url={s}\nincense\tIncense Pro\twww.incensepro.com/search?type=product&q={s}\nindiedb\tIndieDB\twww.indiedb.com/search?q={s}\ninfogal infogalactic\tInfogalactic\tinfogalactic.com/w/index.php?search={s}\ninitium\tinitium wiki\tinitium.fandom.com/wiki/Special:Search?query={s}\ninktweb\tInktweb.nl\twww.inktweb.nl/search.php?search={s}\ninnsida\tInnsida NTNU\tinnsida.ntnu.no/sok/?q={s}\ninrocks\tlesinrocks.com\tlesinrocks.com/recherche/?q={s}\ninsider\tInsider.in\tinsider.in/search?q={s}\nintodns\tintodns\twww.intodns.com/{s}\niptrack iptracker\tIP Tracker\twww.ip-tracker.org/locator/ip-lookup.php?ip={s}\nirowiki\tIroWiki\tirowiki.org/w/index.php?search={s}\nislamqa\tIslamqa.com\tislamqa.info/en/search?key={s}&yt0=search\nisprime\tisprimenumber\twww.calculator.net/prime-factorization-calculator.html?cvar={s}&x=Calculate\nitninja\tIT-Ninja\twww.itninja.com/search?q={s}\njacobin\tJacobin Magazine\tjacobinmag.com/search?query={s}\njavadoc\tJava 23 API Specification\tdocs.oracle.com/en/java/javase/23/docs/api/search.html?q={s}\njetpens\tJetPens\twww.jetpens.com/search?q={s}\njezebel\tjezebel.com\tjezebel.com/search?q={s}\njguitar\tJGuitar\tjguitar.com/chordsearch?chordsearch={s}\njorudan\tJorudan\twww.jorudan.co.jp/jt/cgi/qsearch/qsearch.cgi?s={s}\njuninet\tJuniper networks\twww.juniper.net/search/gsa/?keyword={s}\nkaartje\tKaartje2go\twww.kaartje2go.nl/zoeken?q={s}\nkakijun\tKakijun.jp\tkakijun.jp/main/u_kensaku.php?KANJI={s}\nkalimah\tKalimah.top\tkalimah.top/results/?q={s}\nkateglo\tKateglo\tkateglo.lostfocus.org/?phrase={s}&mod=dictionary\nkdeblog\tKDE Blog\twww.kdeblog.com/?s={s}\nkekanto\tKekanto\tkekanto.com.br/newsearch?search={s}\nkgforum\tKvinneguiden forum\tforum.kvinneguiden.no/?q={s}\nkgitlab\tKDE GitLab\tinvent.kde.org/search?utf8=%E2%9C%93&snippets=&scope=&search={s}\nkhronos\tKhronos\twww.khronos.org/search/?q={s}\nkimovil\tKimovil\twww.kimovil.com/en/compare-smartphones/name.{s}\nkinguin\tKinguin\twww.kinguin.net/catalogsearch/result/?q={s}\nkithara\tkithara.to\tkithara.to/index.php?cmd=fi&query={s}\nkjellno\tKjell & Company Norge\twww.kjell.com/no/sok?query={s}\nkmartau\tKmart Australia\twww.kmart.com.au/webapp/wcs/stores/servlet/SearchDisplay?searchTerm={s}&categoryId=&storeId=10701&catalogId=10102&langId=-1&pageSize=30&beginIndex=0&sType=SimpleSearch&resultCatEntryType=2&showResultsPage=true&searchSource=Q&pageView=\nkojipkg fedkojip\tFedora: Koji package search\tkoji.fedoraproject.org/koji/search?match=glob&type=package&terms={s}\nkollekt\tKollekt.FM\tkollekt.fm/search/?q={s}&type=all\nkolwiki\tThe KoL Wiki\tkol.coldfront.net/thekolwiki/index.php?title=Special:Search&profile=default&search={s}&fulltext=Search\nkoodous\tKoodous\tkoodous.com/apks?search={s}\nkoorong\tKoorong\twww.koorong.com/search/results.jhtml?w={s}\nkraftly\tKraftly\tkraftly.com/search?q={s}\nlabdoor\tLabdoor\tlabdoor.com/review?q={s}\nlaemmle\tLaemmle\twww.laemmle.com/search?q={s}\nlaposte\tLa Poste Suivi\twww.csuivi.courrier.laposte.fr/suivi?id={s}\nlaravel\tLaravel\tlaravel.com/docs/{s}\nlarenfr\tLarousse EN - FR translation\twww.larousse.fr/dictionnaires/anglais-francais/{s}\nlaresfr\tLarousse (es2fr)\twww.larousse.fr/dictionnaires/espagnol-francais/{s}/\nlarfren\tLarousse FR - EN translation\twww.larousse.fr/dictionnaires/rechercher?q={s}&l=francais-anglais&culture=\nlarfres\tLarousse (fr2es)\twww.larousse.fr/dictionnaires/francais-espagnol/{s}/\nlarfrit\tLarousse (fr2it)\twww.larousse.fr/dictionnaires/francais-italien/{s}/\nlatdict\tLatdict\tlatin-dictionary.net/search/latin/{s}\nlatexwb\tLaTeX - Wikibooks\ten.wikibooks.org/wiki/Search?search={s}&prefix=LaTeX\nlatimes\tLATimes\tsearch.latimes.com/search?q={s}\nlatlong\tLatLong.net\twww.latlong.net/search.php?keyword={s}\nlawphil\tLawphil.net\tcse.google.com/cse?cx=000327027907964447955:65fjwortx5c&q={s}\nlcharts\tLitCharts\twww.litcharts.com/search?query={s}\nleclerc\tEspace Culturel E.Leclerc\twww.culture.leclerc/pageRecherche?q={s}&univers=all\nlernuen\tLernu!\tlernu.net/en/vortaro/{s}\nlernues\tLernu! (es)\tlernu.net/es/vortaro/{s}\nlftwiki\tLapfox Trax Wiki\tlapfoxtrax.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nlibdems\tLiberal Democrats (UK)\twww.libdems.org.uk/search?q={s}\nliberia libuniversitaria\tLibreria Universitaria\twww.libreriauniversitaria.it/c_power_search.php?shelf=BIT&q={s}&submit=\nlibgfic\tLibrary Genesis (Fiction)\tlibgen.is/fiction/?q={s}\nlibgsci\tLibrary Genesis (Scientific Articles)\tlibgen.is/scimag/?q={s}\nlibrefm\tlibre.fm\tlibre.fm/search.php?search_term={s}\nliferay\tLiferay\tdev.liferay.com/es/search?p_p_id=3&p_p_lifecycle=0&p_p_state=maximized&p_p_mode=view&_3_struts_action=/search/search&_3_redirect=/es/develop/tutorials/-/knowledge_base/7-1/upgrading-a-liferay-mvc-portlet&_3_keywords={s}&_3_groupId=10184\nliveatc\tLiveATC.net\twww.liveatc.net/search/?icao={s}\nlizzart\tLizzart - Original Handmade in France\twww.lizzart.fr/boutique/tout/recherche.html?keyword={s}&limitstart=0&option=com_virtuemart&view=category\nloblaws\tLoblaws\twww.loblaws.ca/search/?search-bar={s}\nlocalch\tlocal.ch\ttel.local.ch/de/q?what={s}\nlovdata\tLovdata\tlovdata.no/sok?q={s}\nlowcarb\tRecipe Gym\trecipegym.com/?s={s}\nlubuntu\tLubuntu.me\tlubuntu.me/?s={s}\nlunaavr\tLuna (AVR)\tavr.myluna.de/doku.php?do=search&id={s}\nlunalux\tLuna Lux\tlunalux.io/search/?q={s}\nlvoenru\tLingvo Live English Russian\twww.lingvolive.com/en-us/translate/en-ru/{s}\nlyrster\tLyrster\twww.lyrster.com/songs-lyrics/{s}.html\nmaalbum\tMetal Archives (album)\twww.metal-archives.com/search?searchString={s}&type=album_title\nmacewan\tMacewan Library\tlibrary.macewan.ca/library-search?query={s}\nmacwelt\tMacwelt\twww.macwelt.de/suche?searchStr={s}\nmadison\tMadison.com\thost.madison.com/search/?l=25&sd=desc&s=start_time&f=html&t=article,video,youtube,collection&app=editorial&q={s}&nsa=eedition\nmagento\tMagento\tmagento.com/search/gss/{s}\nmakemac\tMakeMac\tmakemac.com/?s={s}\nmankier\tMankier\twww.mankier.com/?q={s}\nmariadb\tMariadb\tmariadb.com/kb/en/+search/?q={s}\nmarvelc\tComics in marvel.com\tmarvel.com/search/?q={s}&category=comics\nmathjax\tMathJax\tdocs.mathjax.org/en/latest/search.html?q={s}&check_keywords=yes&area=default\nmatprat\tMatPrat\twww.matprat.no/sok?searchFor={s}\nmaxspar\tMaxSpar\twww.maxspar.de/s/{s}\nmazemap\tMazeMap\tuse.mazemap.com/?search={s}\nmbglick\tMoses B. Glick\twww.mbglick.com/catalogsearch/result/?q={s}\nmblabel\tMusicBrainz Labels\tmusicbrainz.org/search?query={s}&type=label\nmbplace\tMusicBrainz Places\tmusicbrainz.org/search?query={s}&type=place\nmbsdman\tMirBSD Manpages\twww.mirbsd.org/man.cgi?q={s}\nmcstats\tMinecraft Statistics\tminecraft-statistic.net/en/search/?q={s}\nmdnhtml\tMozilla Developer Network (HTML)\tdeveloper.mozilla.org/en-US/search?q={s}&topic=html\nmedical tfdmedical\tThe Free Dictionary (Medical)\tmedical-dictionary.thefreedictionary.com/{s}\nmedimax\tMediMax\twww.medimax.de/search?search={s}\nmegaman\tMega Man Knowledge Base\tmegaman.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nmelorra\tMelorra\twww.melorra.com/jewellery/search/?q={s}:\nmemegen\tMeme Generator\tmemegenerator.net/memes/search?q={s}\nmemento\tMemento Project\ttimetravel.mementoweb.org/list/2013/{s}\nmemidex\tMemidex\twww.memidex.com/{s}\nmemrise\tMemrise\twww.memrise.com/courses/english/?q={s}\nmenadoc\tMENAdoc\tmenadoc.bibliothek.uni-halle.de/search/quick?query={s}\nmenards\tMenards\twww.menards.com/main/search.html?search={s}\nmennlex\tMennonitisches Lexikon\twww.mennlex.de/doku.php?do=search&id={s}\nmercari\tmercari US\twww.mercari.com/search/?keyword={s}\nmercola\tMercola\tsearch.mercola.com/results.aspx?q={s}\nmetager\tMetager\twww.metager.de/meta/meta.ger3?eingabe={s}\nmetalab\tMetalab Mediawiki\tmetalab.at/wiki/index.php?search={s}\nmetalit\tMetalitalia.com\tmetalitalia.com/?s={s}\nmingpao\tMing Pao\tnews.mingpao.com/cfm/search2.cfm?keywords={s}\nmironet\tMironet.cz\twww.mironet.cz/Productlist/showSearch?EXPS={s}\nmixergy\tMixergy\tmixergy.com/?s={s}\nmixesdb\tMixesDB\twww.mixesdb.com/db/index.php?title=Special:Search&search={s}&go=Go\nmnnthbx\tMNNTHBX\tmnnthbx.com/?post_type=product&s={s}\nmoddota\tModDota\tmoddota.com/forums/search?Search={s}\nmodes4u\tmodeS4u\twww.modes4u.com/japanese/{s}\nmodhelp\tReddit Modhelp\twww.reddit.com/r/modhelp/search?q={s}\nmoedict\tMoedict\twww.moedict.tw/{s}\nmoegirl\tMoe Girl Pedia\tzh.moegirl.org/Special:Search?search={s}\nmondefr\tle monde\twww.lemonde.fr/recherche/?keywords={s}\nmonster\tMonster.com\tjobsearch.monster.com/Search.aspx?re=130&cy=us&brd=1&JSNONREG=1&q={s}&rad=20&rad_units=miles\nmoonpig\tMoonPig\twww.moonpig.com/uk/testpages/search/ab277/?q={s}\nmotonet\tMotonet Finland\twww.motonet.fi/fi/haku?q={s}\nmoztest\tMozilla Observatory Test\tobservatory.mozilla.org/analyze/{s}\nmozwiki\tMozilla Wiki\twiki.mozilla.org/index.php?search={s}\nmpgpure\tMax Planck Publication Repository\tpure.mpg.de/pubman/faces/SearchResultListPage.jsp?cql=escidoc.objecttype=item+AND+escidoc.content-model.objid=escidoc:persistent4+AND+((escidoc.metadata={s})+OR+((escidoc.any-identifier={s}+OR+escidoc.property.latest-release.objid={s})))\nmpgrena\tMPG.ReNa - Max Planck Reseource Navigator\trena.mpdl.mpg.de/rena/Search/Results?lookfor={s}\nmsocial\tMastodon Social\tmastodon.social/tags/{s}\nmtawiki\tMulti Theft Auto Wiki\twiki.multitheftauto.com/index.php?title=Special:Search&profile=default&fulltext=Search&search={s}\nmtgwiki\tMTG Salvation\tmtgsalvation.gamepedia.com/index.php?search={s}\nmusicme\tMusicMe\twww.musicme.com/page.php?q={s}\nmusopen\tMusopen\tmusopen.org/search?q={s}\nmuzofon\tMuzofon\tmuzofon.com/search/{s}\nmycroft\tMycroft Project\tmycroftproject.com/search-engines.html?name={s}&opensearch=yes\nmydealz\tMyDealz\twww.mydealz.de/search?q={s}\nmyfonts\tMyfonts\twww.myfonts.com/search?query={s}\nmygofer\tMyGofer\twww.mygofer.com/search={s}\nmynixos\tMyNixOS\tmynixos.com/search?q={s}\nmyspace\tMySpace\tsearchservice.myspace.com/index.cfm?fuseaction=sitesearch.results&orig=search_Header&origpfc=Splash&type=People&qry={s}&submit=Search\nnaarden\tNaardense Bijbel\twww.naardensebijbel.nl/?search-class=DB_CustomSearch_Widget-db_customsearch_widget&widget_number=preset-default&-0=vers&cs-booknr-1=&cs-bijbelhoofdstuk-2=&cs-versnummer-3=&cs-bijbelvers_v2-4={s}&search=Zoeken\nnamchey\tNamchey\tnamchey.com/search/?searchKeyword={s}\nnaslovi\tNaslovi.net\twww.naslovi.net/search.php?q={s}\nnatural\tNaturallyBeautyCare\tnaturallybeautycare.com/search/{s}\nnbnotes\tNational Bank Structured Notes\tnbcstructuredsolutions.ca/listeProduits.aspx?search={s}\nnbsdman\tNetBSD manual pages\tman.netbsd.org/{s}\nncsulib\tNCSU Libraries\tsearch.lib.ncsu.edu/?q={s}\nnetacad\tNetworking Academy\twww.netacad.com/search/node/{s}\nnetgear\tNetgear\tnetgear.com/Search.aspx?q={s}\nnettuts\tNettuts+\tcode.tutsplus.com/tutorials/search/{s}\nnevakit\tNe Vakit\tnevakit.com/ara/{s}\nnewhome\tNewHome.se\twww.newhome.se/index.php?route=product/search&filter_name={s}\nnewport\tNewport\twww.newport.com/search/?text={s}\nnewsday\tNewsDay.com\twww.newsday.com/7.25434?q={s}\nnewsela\tNewsela\tnewsela.com/search/#/?needle={s}\nnewsmax\tNewsMax.com\twww.google.com/search?domains=NewsMax.com&sitesearch=Newsmax.com&q={s}\nnewsnow\tNewsNow\twww.newsnow.co.uk/h/?search={s}\nnicodic\tNico Nico Pedia\tdic.nicovideo.jp/s/al/t/{s}/rev_created/desc/1-\nnielsen\tNielsen\twww.nielsen.com/us/en/search.html?q={s}&sp_cs=UTF-8\nnikonuk\tNikon UK\twww.nikon.co.uk/en_GB/search.page#keywords={s}\nnimvelo\tNimvelo\tkb.nimvelo.com/search?query={s}\nnirsoft\tNirsoft\twww.nirsoft.net/search_freeware_result_new.html?q={s}\nnitrome\tNitrome\twww.nitrome.com/search.php?id={s}&search_type=default\nnixpkgs\tNixOS Packages Search\tsearch.nixos.org/packages?query={s}\nnkurier\tNordkurier\twww.nordkurier.de/suche?text={s}\nnmlegis\tNew Mexico Legislature\tnmlegis.gov/?q={s}\nnnumber\tFAA Aircraft Registry\tregistry.faa.gov/aircraftinquiry/NNum_Results.aspx?NNumbertxt={s}\nnovinky\tNovinky.cz\twww.novinky.cz/hledej?w={s}\nnumista\tNumista\ten.numista.com/catalogue/index.php?r={s}&mode=simplifie&p=1\nnwvault\tNeverwinter Vault\tneverwintervault.org/search/node/{s}\nocremix\tOverClocked Remix\tocremix.org/quicksearch/remix/?qs_query={s}\noffline isonline isoffline\tDown For Everyone Or Just Me?\twww.downforeveryoneorjustme.com/{s}\noiseaux\tOiseaux.net\twww.oiseaux.net/search/?q={s}\nokidoki\tokidoki kuulutused\twww.okidoki.ee/buy/all/?query={s}\nokkazeo\tOkkazeo\twww.okkazeo.com/jeux/searchJeux?rech_nom={s}\noldapps\tOldApps.com\twww.oldapps.com/betasearch.php?q={s}\noldcpan searchcpan\tCPAN\tsearch.cpan.org/search?query={s}&mode=all\nomelete\tomelete\tomelete.uol.com.br/busca/?q={s}\noncyclo\tOncyclopedia\toncyclopedia.org/wiki/Speciaal:Zoeken?search={s}&go=Zoeken\nonecard\tSouth Australia Public Library\tonecard.network/client/en_AU/sapubliclibraries/search/results?qu={s}\nonelook\tOneLook\tonelook.com/?w={s}\nonshape\tOnshape Docs\tcad.onshape.com/documents?resourceType=filter&nodeId=1&column=modifiedAt&order=desc&viewMode=0&q={s}\nonvista\tOnvista\twww.onvista.de/suche/?onvHeaderSearchBoxAction=true&searchValue={s}\nopenbox\tOpenbox\topenbox.org/wiki/Special:Search?search={s}\nopenbsd\tOpenBSD\tman.openbsd.org/?query={s}\nopendns\tOpenDNS\twww.opendns.com/search/?s={s}\nopenhub\tOpen HUB\twww.openhub.net/p?query={s}&sort=relevance\nopenuni\tOpen University\tsearch.open.ac.uk/public/search/results?q={s}\noptimot\tOptimot\taplicacions.llengua.gencat.cat/llc/AppJava/index.html?action=Principal&method=cerca_generica&input_cercar={s}&tipusCerca=cerca.tot\noradocs\tOracle Docs\tdocs.oracle.com/apps/search/search.jsp?q={s}\nordguru\tOrdguru\twww.ordguru.se/synonymer/{s}\nordnett\tOrdnett\twww.ordnett.no/search?language=no&phrase={s}\nosmnode\tOpenStreetMap Node\twww.openstreetmap.org/node/{s}\nosummon\tOberlin Summon\toberlin.summon.serialssolutions.com/search?q={s}\nourdocs\tUmbraco Documentation\tour.umbraco.com/search?q={s}&cat=documentation\noutlook\tOutlook\tmail.live.com/default.aspx?skws=hello#fid=flsearch&srch=1&skws={s}&sdr=4&satt=0\noxlinte oxlintes oxlinteslint\tOxlint (ESLint Rule)\toxc.rs/docs/guide/usage/linter/rules/eslint/{s}\npacific\tPacific Packaging Products\twww.pacificpkg.com/search.php?kw={s}\npackers\tPackers\tpackers.com/?={s}\npackman\tPackMan\tpackman.links2linux.org/search?q={s}\npantone\tPantone Color Finder\twww.pantone.com/color-finder?q={s}\nparcels\tParcels\tparcelsapp.com/en/tracking/{s}\nparking\tParkWhiz\twww.parkwhiz.com/search/?destination={s}\nparkrun\tParkrun\twww.parkrun.com/search?q={s}\npartsdr\tParts Dr\tpartsdr.com/model-number-search/?query={s}\npatheos\tPatheos\twww.patheos.com/search?q={s}\npathway\tDJ Direct Inc.\twww.wholesalehome.com/collections/outdoor-{s}-lighting\npatient patientuk patientinfo\tPatient Info\tpatient.info/search.asp?searchterm={s}\npatreon\tPatreon\twww.patreon.com/search?q={s}\npcworld\tPC World\twww.pcworld.com/search?qt={s}&tk=srch_top\npective\tPective\tpective.com/search?q={s}\npelando\tPelando\twww.pelando.com.br/search?q={s}\nperdola\tPerdola\tchildishgiant.github.io/perdola/?app={s}\nperldoc\tPerldoc Browser\tperldoc.pl/search?q={s}\nperseus\tPerseus Digital Library\twww.perseus.tufts.edu/hopper/searchresults?q={s}\nphilips\tPhilips Careers\twww.careers.philips.com/professional/global/en/search-results?keywords={s}\nphoenix phoenixde\tphoenix\twww.phoenix.de/suche.html?vt={s}\nphrasen\tPhrasen.com\twww.phrasen.com/index.php?do=suche&q={s}\nphysics\tPhysics Forums\twww.physicsforums.com/search/90229641/?q={s}&o=relevance\npictame\tPictame\twww.pictame.com/search?query={s}\npinside\tPinside Forums\tpinside.com/pinball/forum/search?s=1&q={s}&include_basement=0#results\npinvoke\tPinvoke.net\tpinvoke.net/search.aspx?search={s}\npinyin1\tpin1yin1.com\twww.pin1yin1.com/#{s}\nplaisio\tplaisio.gr\twww.plaisio.gr/search.aspx?query={s}&catalogue=all&mode=searchlist\nplancke\tPlancke\tplancke.io/hypixel/player/stats/{s}\nplosmed\tPLoS Medicine\twww.plosmedicine.org/search/simple?query={s}&filterJournals=PLoSMedicine\nplunket\tPlunket\twww.plunket.org.nz/home/SearchForm?Search={s}&action_results=Search\nplyrics\tPLyrics.com\twww.plyrics.com/search.php?q={s}\npodnews\tPodnews\tpodnews.net/search?q={s}\npoepage\tPath of Exile page\twww.poewiki.net/wiki/{s}\npoewiki\tPath of Exile Gamepedia\tpathofexile.gamepedia.com/index.php?title=Special:Search&profile=default&search={s}&fulltext=Search\npokedex\tPokemon Official Website Pokedex\twww.pokemon.com/us/pokedex/{s}\npokemmo\tPokemon MMO Wiki\tpokemmo.wikia.com/wiki/Special:Search?search={s}\npolygon\tPolygon\twww.polygon.com/search?q={s}\npolymtl\tPolytechnique Montreal\twww.polymtl.ca/etudes/cours/recherche/*?sigle={s}\npopsike\tPopsike\twww.popsike.com/php/quicksearch.php?searchtext={s}\nporkbun\tporkbun\tporkbun.com/checkout/search?q={s}\nposters allposters\tAll Posters\twww.allposters.com/gallery.asp?txtSearch={s}\npowells\tPowells\twww.powells.com/searchresults?keyword={s}\npoweren\tPower Engineering\tpoweren.ir/?s={s}\npowerui\tPowerUI\tpowerui.kulestar.com/wiki/index.php?search={s}\npplware\tPplware\tpplware.sapo.pt/resultados-da-pesquisa/?q={s}\npplwiki\tThe Plugin People Wiki\tthepluginpeople.atlassian.net/wiki/dosearchsite.action?queryString={s}\npptrack\tPolish Post tracking\temonitoring.poczta-polska.pl/?lang=en&numer={s}\npricehk\tPrice.com.hk\twww.price.com.hk/search.php?g=A&q={s}\npricero\tprice.ro\twww.price.ro/index.php?action=q&text={s}&submit=Cauta\nprivacy rprivacy\tr/privacy Subreddit\twww.reddit.com/r/privacy/search?q={s}&restrict_sr=on\nprocomm\tProgress Community\tcommunity.progress.com/search#q={s}\nprocook\tProCook\twww.procook.co.uk/shop/search/?searchDep=main+site&searchstr={s}\nprodhun\tProducthunt\twww.producthunt.com/#!/s/posts/{s}\nprogram\tCodeSpeedy\twww.codespeedy.com/?s={s}\nproshop\tProshop\twww.proshop.dk/?s={s}\nprotein\tNCBI Protein\twww.ncbi.nlm.nih.gov/protein/?term={s}\nprovigo\tProvigo Grocery Store\twww.provigo.ca/search/?search-bar={s}\npsddude\tPSDDude Photoshop Tutorials\twww.psd-dude.com/tutorials/?search={s}\npsych22\thttps://psychologytoday.com\twww.psychologytoday.com/us/archive?search={s}&op=Search\npubchem\tPubChem\twww.ncbi.nlm.nih.gov/pccompound/?term={s}\npublico\tPublico\twww.publico.pt/pesquisa?q={s}\npumpbiz\tPumpBiz\twww.pumpbiz.com/shopping_search.asp?searchString={s}&searchType=0&FIND.x=0&FIND.y=0&FIND=FIND+IT\npuptype\tPuppet Docs\tdocs.puppet.com/puppet/latest/type.html#{s}\npuzzles\tPuzzlopia\twww.puzzlopia.com/search-results?search={s}\npy36doc\tPython 3.6 Documentation\tdocs.python.org/3.6/library/{s}.html\npyramid\tdocs.pylonproject.org\tdocs.pylonsproject.org/projects/pyramid/en/latest/search.html?q={s}\npyside2\tPyside2 Docs\tdoc-snapshots.qt.io/qtforpython/search.html?q={s}&check_keywords=yes&area=default\npython2\tPython\tdocs.python.org/2/search.html?q={s}\npytorch\tpytorch.org\tpytorch.org/docs/stable/search.html?q={s}&check_keywords=yes&area=default\npyvideo\tpyvideo.org\tpyvideo.org/search?models=videos.video&q={s}\nqueryrs\tQuery.rs\tquery.rs/?q={s}\nquizlet\tQuizlet\tquizlet.com/subject/{s}/\nquttera\tQuttera\tquttera.com/sitescan/{s}\nradio24\tRadio24\twww.radio24.ilsole24ore.com/ricerca/{s}\nravelry\tRavelry\twww.ravelry.com/patterns/search#query={s}\nraycast\tRaycast Store\twww.raycast.com/search?q={s}\nraymond\tRaymond-nh\traymond-nh.com/?s={s}\nrclippy\tRust Clippy Lints\trust-lang.github.io/rust-clippy/master/index.html#{s}\nrclivre\tRecyclivre\twww.recyclivre.com/shop/recherche?orderby=price&orderway=asc&search_query={s}&submit_search=&s=\nreaktor nativeinstruments\tNative Instruments User Library\twww.native-instruments.com/en/reaktor-community/reaktor-user-library/all/all/all/all/{s}/latest/1/all/\nrealtor\tRealtor.com\twww.realtor.com/realestateandhomes-search/{s}\nrecfren\tReverso Context (fren)\tcontext.reverso.net/traduction/francais-anglais/{s}\nreclame\tReclame Aqui\twww.reclameaqui.com.br/busca/?q={s}\nrecruit\taustralia.recruit.net\taustralia.recruit.net/search.html?query={s}&location=&s=\nrecycle earth911\tEarth911.com\tsearch.earth911.com/?what={s}\nredable\tRedable\twww.redable.nl/catalogsearch/result/?q={s}\nredalyc\tREDALYC\twww.redalyc.org/busquedaArticuloFiltros.oa?q={s}\nredbull\tRed Bull\twww.redbull.com/int-en/search/{s}\nredmine\tRedmine\twww.redmine.org/search?q={s}\nredtram\tRedTram\tru.redtram.com/search/?q={s}\nreflets\tReflets.info\treflets.info/?s={s}\nrefresh\tRefresh Cartridges\twww.refreshcartridges.co.uk/advanced_search_result.php?q={s}\nrelword\tRelated Words\trelatedwords.org/relatedto/{s}\nrestobe\tRestoBE\ten.resto.be/business/search?searchbox=true&businessTypeId=1&fullText={s}\nrestofr\tRestoFR\twww.resto.fr/business/search?searchbox=true&businessTypeId=1&fullText={s}\nrestolu\tResto.lu\twww.resto.lu/fr/Luxembourg/guide.cfm?searchmode=classic&RESTOTYPE=isresto&nom={s}&idcuisine_type=&ville=&region=\nrevamed\tRevaMed B.V.\twww.revamed.com/search?s={s}\nrevenit\tReverso Context (enit)\tcontext.reverso.net/translation/english-italian/{s}\nrevesen\tReverso context\tcontext.reverso.net/translation/spanish-english/{s}\nrevolve\tRevolve\twww.revolve.com/r/Search.jsp?search={s}\nrfsanae\tRedFox Sanakirja (enfi)\tredfoxsanakirja.fi/sanakirja/-/s/eng/fin/{s}\nricardo\tRicardo\twww.ricardo.ch/de/s/{s}\nrigveda rigvedawiki\tRigveda Wiki\trigvedawiki.net/r1/wiki.php/{s}\nrobloxl\tRoblox Creator Store\tcreate.roblox.com/store/models?keyword={s}\nrocwiki\tRochester Wiki\trocwiki.org/?action=search&string={s}\nroetgen\tGemeinde Roetgen\twww.roetgen.de/?s={s}\nroutard\tLe Guide Du Routard\twww.routard.com/recherche.asp?q={s}\nrozetka\tRozetka\trozetka.com.ua/search/?section_id=&section=&text={s}&rz-search-button=\nrpggeek\tRPGGeek\trpggeek.com/geeksearch.php?action=search&objecttype=rpgunified&q={s}&B1=Go\nrphilos\tRadical Philosophy\twww.radicalphilosophy.com/?s={s}\nrsibank\tRisibank\trisibank.fr/#{s}\nrswikin\tRunescape Wiki (new)\trunescape.wiki/?search=test&title=Special:Search&fulltext={s}\nrubocop\tRuboCop\trubocop.readthedocs.io/en/latest/search.html?q={s}\nrubydoc\tRuby-Doc.org\twww.ruby-doc.org/search.html?q={s}\nrustrfc\tRust RFC GitHub.com\tgithub.com/rust-lang/rfcs/issues?utf8=%E2%9C%93&q={s}\ns.fyapp\tShopify App Store\tapps.shopify.com/search?q={s}&st_source=\nsaltmod\tSaltStack Execution Modules\tdocs.saltstack.com/en/latest/ref/modules/all/salt.modules.{s}.html\nsampled whosama whosamart whosamartist whosamartists\tWhoSampled (Artists)\twww.whosampled.com/search/artists/?q={s}\nsaphelp\tSAP Help Portal\thelp.sap.com/viewer/search?q={s}\nsapnote\tSAP notes\tlaunchpad.support.sap.com/#/notes/{s}/E\nsaporta\tSaportaReport\tsaportareport.com/?s={s}\nsbmania\tSpongeBuddy Mania\twww.sbmania.net/advsearch.php?l=80&q={s}\nscidict\tThe Science Dictionary\tthesciencedictionary.org/search2/?q={s}\nscienze\tLe Scienze\twww.lescienze.it/?q={s}\nscimago\tSCImago Journal Rank\tscimagojr.com/journalsearch.php?q={s}\nsciplus\tAmerican Science and Surplus(SciPlus)\twww.sciplus.com/s/?q={s}\nscrooge\tScrooge\twww.scrooge.co.uk/search?keyphrase={s}\nseatalk\tNautical Dictionary\twww.seatalk.info/cgi-bin/nautical-marine-sailing-dictionary/db.cgi?db=db&view_records=1&uid=default&Term={s}\nsecjobs\tinfosec-jobs.com\tinfosec-jobs.com/?search_keywords={s}\nsefaria\tSefaria\twww.sefaria.org/search?q={s}\nsemrush\tSEM Rush\twww.semrush.com/info/{s}+(full+search)\nsendict\tSentenceDict\tsentencedict.com/{s}.html\nsephora\tSephora\twww.sephora.com/search?keyword={s}\nserebii\tSerebii\twww.serebii.net/search.shtml?q={s}\nserenes\tSerenes Forest\tserenesforest.net/?s={s}\nsession thesession\tThe Session\tthesession.org/search?where=&q={s}\nshabbat\tHebcal.com\twww.hebcal.com/shabbat/?cfg=json&m=50&b=18&zip={s}&a=on\nsharese\tSharePoint Stack Exchange\tsharepoint.stackexchange.com/search?q={s}\nsherdog\tSherdog\twww.sherdog.com/stats/fightfinder?SearchTxt={s}\nsherwin\tSherwin-Williams\twww.sherwin-williams.com/SearchDisplay?categoryId=&storeId=10151&catalogId=11051&langId=-1&sType=SimpleSearch&resultCatEntryType=2&showResultsPage=true&searchSource=Q&pageView=list&beginIndex=0&searchType=1000&pageSize=15&globalSearch=true&searchTerm={s}\nshiatsu\tShiatsu Stijlen\twww.shiatsu-stijlen.nl/zoeken.php?q={s}\nshinden\tShinden\tshinden.pl/search?q={s}\nshkwiki\tStronghold Kingdoms Wiki\thelp.strongholdkingdoms.com/index.php?search={s}&title=Special:Search\nshoopde\tShoop.de\twww.shoop.de/suche?q={s}\nshopify shopifyforum\tShopify\thelp.shopify.com/en/search?utf8=%E2%9C%93&q={s}\nsimages\tStartpage Picture Search\tstartpage.com/do/metasearch.pl?cat=pics&query={s}\nsimania\tSimania\tsimania.co.il/searchBooks.php?searchType=tabAll&query={s}\nsimilar\tSimilarSites\twww.similarsites.com/site/{s}\nsinopak\tsinopak\tsinopak.net/search?controller=search&orderby=position&orderway=desc&search_query={s}&submit_search=Search\nsischmi\tSilberschmiede Online\twww.silberschmiede-online.de/advanced_search_result.php?keywords={s}\nsjiauto\tScience Jobs India\tsjiauto.wordpress.com/?s={s}\nskalman\tSkalman\twww.skal-man.se/sok/{s}\nskelbiu\tSkelbiu\tskelbiu.lt/skelbimai/?keywords={s}\nskimage\tscikit-image\tscikit-image.org/docs/dev/search.html?q={s}&check_keywords=yes&area=default\nskroutz\tSkroutz\twww.skroutz.gr/search?keyphrase={s}\nslanggr\tSLANG.gr\twww.slang.gr/lemmas?q={s}\nslatefr\tSlate.fr\twww.slate.fr/search?mot-cle={s}\nslotech\tSlo-Tech\tslo-tech.com/forum/isci/?q={s}\nslyrics\tSONG LYRICS\twww.songlyrics.com/index.php?section=search&searchW={s}&submit=Search\nsmartos\tSmartOS Man Pages\tsmartos.org/man/{s}\nsmitten\tSmitten Kitchen\tsmittenkitchen.com/?s={s}\nsmulweb\tSmulweb\twww.smulweb.nl/recepten/{s}\nsnogard\tSnogard.de\twww.snogard.de/suche.html?suchwort={s}\nsnpedia\tSNPedia\twww.snpedia.com/index.php?title=Special:Search&search={s}&fulltext=Search\nsociete\tsociete.com\twww.societe.com/cgi-bin/search?champs={s}\nsocwall\tSocwall - Social Wallpapering\twww.socwall.com/wallpapers/search:{s}\nsofurry\tSoFurry\twww.sofurry.com/browse/search?search={s}\nsolomid\tSolomid\twww.solomid.net/searchresults.php?q={s}\nsorabel\tSorabel\twww.sorabel.com/products/search?query={s}\nsoyluna\tSoy Luna Wiki\tsoyluna.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nspartan\tSpartan Donate\twww.spartan-donate.com/?s={s}\nspeccie\tThe Spectator\twww.spectator.co.uk/?s={s}\nspekbio\tSpektrum Akademischer Verlag - Lexikon der Biologie\twww.spektrum.de/lexikon/biologie/?q={s}\nspekgeo\tSpektrum\twww.spektrum.de/lexikon/geographie/?q={s}\nspinoza\tSpinoza\twww.spinoza.it/?s={s}\nsporcle\tSporcle\twww.sporcle.com/games/tags/{s}\nsportsi\tSports Illustrated\twww.si.com/search?q={s}\nsproget\tSproget\tsproget.dk/lookup?SearchableText={s}\nsputnik\tSputnik\twww.sputnik.ru/search?q={s}\nssllabs\tssllabs\twww.ssllabs.com/ssltest/analyze.html?d={s}\nstadium\tStadium\twww.stadium.se/search?SearchTerm={s}\nstaples\tStaples.com\twww.staples.com/search?query={s}\nstartup\tStartup Buffer\tstartupbuffer.com/search?s={s}\nsteamdb\tSteam Database\tsteamdb.info/search/?a=app&q={s}\nsteamgl\tSteam Greenlight\tsteamcommunity.com/workshop/browse/?appid=765&searchtext={s}\nsteamid\tSteam app ID\tstore.steampowered.com/app/{s}/\nsteamio\tsteamid.io\tsteamid.io/lookup/{s}\nsteemit\tSteemit\tsteemit.com/static/search.html?q={s}\nsteigan\tSteigan.no\tsteigan.no/?s={s}\nstocksy\tStocksy United\twww.stocksy.com/search/{s}\nstrongs\tStrong's Exhaustive Concordance\twww.biblestudytools.com/search/?q={s}&t=kjv&s=Bibles\nststock shutterstock\tShutterstock\twww.shutterstock.com/search/{s}\nsttexts\tSacred Texts\twww.sacred-texts.com/cat/srchtitl.htm?search_str={s}\nstubhub tickets\tStubHub\twww.stubhub.com/search/doSearch?searchStr={s}&pageNumber=1&resultsPerPage=50&searchMode=event&start=0&rows=50\nstuffnz\tstuff.co.nz\twww.stuff.co.nz/searchresults?q={s}\nsubldoc\tSublime Text Unofficial Documentation\tdocs.sublimetext.info/en/latest/search.html?q={s}\nsublime\tSublime Package Control\tsublime.wbond.net/search/{s}\nsudomod\tsudomod\tsudomod.com/?s={s}\nsulekha\tSulekha\tsearch.sulekha.com/sulekhasearch.aspx?txtsearch={s}\nsundell\tSwift by Sundell\twww.swiftbysundell.com/search?query={s}\nsurplus\tSurplusTraders\twww.surplustraders.net/catalogsearch/advanced/result/?name={s}\nsvgrepo\tSVG Repo\twww.svgrepo.com/vectors/{s}/\nswalter\tS. Walter Packaging\twww.swalter.com/catalogsearch/result/?q={s}\nsynapse\tSage Synapse\twww.synapse.org/#!Search:{s}\nsysensw\tSystranet English-Swedish\twww.systranet.com/fr/fr/dictionary/english-swedish/{s}?\nsysswen\tSystranet Swedish-English\twww.systranet.com/fr/fr/dictionary/swedish-english/{s}?\ntableau\tTableau Software\twww.tableau.com/search#q={s}\ntabroom\tTabroom\twww.tabroom.com/index/search.mhtml?search={s}\ntaginfo\tOpenStreetMap Taginfo\ttaginfo.openstreetmap.org/search?q={s}\ntalaios\tTalaios.net\ttalaios.net/?s={s}\ntanishq\ttanishq\twww.tanishq.co.in/search-result/{s}\ntapwage\tTapwage.com\ttapwage.com/search?q={s}\ntdnotes\ttdnotes\twww.tdstructurednotes.com/snp/searchByKeyword.action?criteria.keyword={s}\ntech-wd\ttech-wd.com\twww.tech-wd.com/wd/?s={s}\ntechnet\tMicrosoft TechNet\tsocial.technet.microsoft.com/search/en-us/?query={s}\ntecmint\tTecmint\twww.tecmint.com/search/?q={s}\nteketen\tTeketen\tteketen.com/?s={s}&submit=Search\ntelstra\tTelstra\twww.telstra.com.au/search/simple-search?inpSearch={s}&requestSiteId=personal&searchFormSubmited=Yes\ntermcat\tTermcat\twww.termcat.cat/cercaterm/{s}?type=basic\ntermium\tTERMIUM Plus\twww.btb.termiumplus.gc.ca/tpv2alpha/alpha-eng.html?srchtxt={s}\ntextise\tTextise\twww.textise.net/showText.aspx?strURL={s}\nthecrag\tThe Crag\twww.thecrag.com/nodes/fuzzy-search/{s}\nthetvdb\tThe TV db\twww.thetvdb.com/search?q={s}&l=en\ntheweek\tThe Week\twww.theweek.co.uk/search/site/{s}\nthilina\tBlog of Thilina Piyasundara\tthilina.piyasundara.org/search?q={s}\nthriftb\tThriftBooks\twww.thriftbooks.com/browse/?b.search={s}\nticmate\tTicmate\twww.ticmate.com/search?freeText={s}\ntiketti\tTiketti\twww.tiketti.fi/tapahtumat#q={s}\ntimmail\tTim Mail\tmail.tim.it/?q={s}\ntinypic\tTinyPic\ttinypic.com/search.php?tag={s}\ntinyurl\tTinyURL.com\ttinyurl.com/create.php?url={s}\ntkkrlab\ttkkrlab\ttkkrlab.nl/wiki/Special:Search?search={s}&go=Go\ntmarket\tTorn Market\twww.torn.com/imarket.php#/p=shop&step=shop&type=&searchname={s}\ntockdom\tCustom Mario Kart Wiki\twiki.tockdom.com/w/index.php?title=Special:Search&search={s}&fulltext=Search\ntodoist\tTodoist\ttodoist.com/app?lang=en#agenda/{s}\ntopgeek\tTop Geek\twww.topgeek.net/fr/recherche?controller=search&orderby=position&orderway=desc&search_query={s}&submit_search=Rechercher\ntopshop\tTopshop\tus.topshop.com/webapp/wcs/stores/servlet/CatalogNavigationSearchResultCmd?langId=-1&storeId=13052&catalogId=33060&beginIndex=1&viewAllFlag=false&pageSize=20&sort_field=Relevance&searchTerm={s}\ntorwiki\tTorproject Wiki\ttrac.torproject.org/projects/tor/search?q={s}\ntppress\tTheme Park Press\tthemeparkpress.com/?s={s}\ntradera\tTradera\twww.tradera.com/search?q={s}\ntraeger\tTraeger Pellet Grill Recipes\twww.traegergrills.com/recipes?types=RecipeDetail&term={s}\ntrailer traileraddict\tTrailer Addict\twww.traileraddict.com/search/{s}\ntriplea\tAxis & Allies Wiki\taxisandallies.wikia.com/wiki/Special:Search?search={s}&fulltext=Search&ns0=1&ns14=1#\ntripoto\tTripoto\twww.tripoto.com/travel-guide/{s}\ntripsit\tTripSit\twiki.tripsit.me/index.php?search={s}\ntrivago\ttrivago\twww.trivago.com/?sQuery={s}\ntshirts\tTee Territory\twww.teeterritory.com/search?q={s}\ntstypes\tDefinitelyTyped\twww.npmjs.com/search?q=@types/{s}\nttb-ita\tTatoeba to Italian\ttatoeba.org/eng/sentences/search?query={s}&from=und&to=ita\nttbooks\ttalk to books\tbooks.google.com/talktobooks/query?q={s}\ntunebat\tTunebat\ttunebat.com/Search?q={s}\ntuttich\ttutti.ch\twww.tutti.ch/ganze-schweiz?q={s}\ntv4play\tTv4play\twww.tv4play.se/sok/{s}\ntvguide\tTV Guide\twww.tvguide.com/search/index.aspx?keyword={s}\ntyndale\tTyndale Publishers\twww.tyndale.com/search?q={s}&f=\nubuntuf ubuntuforums\tUbuntu Forums\tubuntuforums.org/search.php?do=process&query={s}\nucsc-eu\tUCSC Genome Browser (Europe, GRCH38)\tgenome-euro.ucsc.edu/cgi-bin/hgTracks?db=hg38&position={s}\nue4docs unrealengine\tUnreal Engine Documentation\tdocs.unrealengine.com/en-us/Search-Results?Search={s}\nuketabs\tUkulele Tabs\twww.ukulele-tabs.com/search-uke-chords.html?find={s}\numagine youmagine\tYouMagine\twww.youmagine.com/search/designs?utf8=%E2%9C%93&search={s}\nuniprot\tUniprotKB\twww.uniprot.org/uniprot/?query={s}\nuniwiki\tUniWiki\twiki.eveuniversity.org/index.php?title=Special:Search&search={s}&button=\nunomaha\tunomaha\twww.unomaha.edu/search/?q={s}\nuntappd\tUntappd\tuntappd.com/search?q={s}\nurbaani\tUrbaani Sanakirja\turbaanisanakirja.com/search/?q={s}\nurbanfx\turbaneffect.net\turbaneffect.net/?s={s}\nurlscan\turlscan\turlscan.io/search/#{s}\nurlvoid\tUrlvoid\twww.urlvoid.com/scan/{s}\nuschess\tUS Chess Federation\twww.uschess.org/datapage/player-search.php?name={s}&state=ANY&ratingmin=&ratingmax=&order=N&rating=R&mode=Find\nuscript\tUnity Script Reference\tdocs.unity3d.com/Documentation/ScriptReference/30_search.html?q={s}\nusd2brl\tXE (usd2brl)\twww.xe.com/currencyconverter/convert/?Amount={s}&From=USD&To=BRL\nusd2cop\tXE (usd2cop)\twww.xe.com/currencyconverter/convert/?From=USD&To=COP&Amount={s}\nusd2eur\tXe.com\twww.xe.com/currencyconverter/convert/?From=USD&To=EUR&Amount={s}\nusd2gbp\txe\twww.xe.com/currencyconverter/convert/?Amount={s}&From=USD&To=GBP\nusydlib\tUniversity of Sydney Library\tsydney.primo.exlibrisgroup.com/discovery/search?query=any,contains,{s}&tab=Everything&search_scope=MyInst_and_CI&vid=61USYD_INST:sydney&offset=0\nvagrant\tVagrant Cloud\tapp.vagrantup.com/boxes/search?q={s}\nvakblog\tVakblog\trsnijders.info/vakblog/?s={s}\nvaladoc\tValadoc\tvaladoc.org/?q={s}\nvandale\tVan Dale\twww.vandale.nl/opzoeken?pattern={s}&lang=nn\nvariety\tVariety\tvariety.com/results/#?q={s}\nvarsome\tVarSome\tvarsome.com/variant/search?query={s}\nvatican\tVatican\tgsearch.vatican.va/search?q={s}&btnG=Search+on&site=default_collection&client=default_frontend&output=xml_no_dtd&proxystylesheet=default_frontend&sort=date:D:L:d1&entsp=a__policy_documenti&wc=200&wc_mc=1&oe=UTF-8&ie=UTF-8&ud=1&exclude_apps=1&filter=0\nvegewel\tVegewel\tvegewel.com/en/search?utf8=%E2%9C%93&q[g][1][restaurant_search]={s}&q[g][0][m]=or&commit=Search\nviaplay\tViaplay\tviaplay.com/search?query={s}\nviasona\tViasona\twww.viasona.cat/cerca?que={s}&cerca=\nvijesti\tVijesti Online\twww.vijesti.me/trazi/?q={s}\nvikatan\tvikatan\twww.vikatan.com/search.php?search={s}\nvillain\tVillains Wikia\tvillains.wikia.com/wiki/Special:Search?search={s}\nvivaldi\tVivaldi Forums\tforum.vivaldi.net/search?term={s}\nvogueuk\tVogue.co.uk\twww.vogue.co.uk/search?q={s}\nvolcans\tLibrairie Les Volcans\twww.librairielesvolcans.com/listeliv.php?RECHERCHE=simple&MOTS={s}&x=0&y=0\nvoltron\tVoltron Wiki\tvoltron.wikia.com/wiki/Special:Search?query={s}\nvoterly\tVoterly\tvoterly.com/search/politicians?q={s}\nvotraro\tPlena Ilustrita Vortaro de Esperanto\tvortaro.net/?w={s}\nvrijuit\tVrij Uit vakanties\tvrijuit.nl/algemeen/ListerPage.aspx?filter=search({s})\nvschart\tvsChart.com\tvschart.com/search?q={s}\nvuetify\tVuetifyjs\tvuetifyjs.com/en/components/{s}\nvulners\tVulners.com\tvulners.com/search?query={s}\nvulnhub\tVulnhub\twww.vulnhub.com/?q={s}&sort=date-asc&type=vm\nwafresh\tWA Fresh Delivered\twww.wafresh.com.au/search.php?Search=&search_query={s}\nwakoopa\tWakoopa\tsocial.wakoopa.com/search?query={s}\nwalmart\tWalmart\twww.walmart.com/search/?query={s}\nwarwick\tUniversity of Warwick\tsearch.warwick.ac.uk/?q={s}\nwattpad\tWattpad\twww.wattpad.com/stories/search/{s}\nwayfair\tWayfair\twww.wayfair.com/keyword.php?keyword={s}\nwcanaan\tWiki Canaan\twww.wikicanaan.org/wiki/bienvenue?do=search&id={s}&fulltext=Recherche\nwcoulls\tWhitcoulls\twww.whitcoulls.co.nz/search?q={s}\nweather\tWeather.com\twww.weather.com/search/enhancedlocalsearch?where={s}&loctypes=1/5/9/11/13/19/&from=hdr\nweb1913\tWebster's Dictionary (1913)\twww.websters1913.com/words/{s}\nwebbspy\twebbspy.com\twww.webbspy.com/?s={s}\nwebcams\twebcams.travel\twww.webcams.travel/search/{s}\nwebcomp webcomponents\twebcomponents.org\twww.webcomponents.org/search/{s}\nwebliot\tWeblio Thesaurus\tthesaurus.weblio.jp/content/{s}\nwegmans\tWegmans\twww.wegmans.com/search.html?searchKey={s}\nwehkamp\tWehkamp\twww.wehkamp.nl/Winkelen/SearchOverview.aspx?N=186&Nty=1&Ntk=ART&VIEW=Grid&Ntt={s}\nweladee\tJob Weladee\tjob.weladee.com/?q={s}\nwestelm\tWest Elm\twww.westelm.com/search/results.html?words={s}\nwhatcms\tWhatCMS\twhatcms.org/?s={s}\nwhfoods\tThe World's Healthiest Foods\twhfoods.org/sitesearch.php?sstr={s}&how=1\nwhichit\tWhichit\twww.getwhichit.com/whichitapp.html#!/Search/{s}\nwhisper\tWhisper.sh\twhisper.sh/search?q={s}\nwhoisbg\twhoisbg.com\twww.whoisbg.com/?domain={s}\nwhoisbr\tRegistro.br\tregistro.br/cgi-bin/whois/?qr={s}\nwhosamt whosamtrack whosamtracks\tWhoSampled (Tracks)\twww.whosampled.com/search/tracks/?q={s}\nwiki.pl\tWikipedia Polska\tpl.wikipedia.org/wiki/{s}\nwikiart wikipainting wikipaintings\tWikiArt\twikiart.org/en/search/{s}/1\nwikidex\tWikiDex\twww.wikidex.net/index.php?search={s}\nwikifur\tWikiFur\ten.wikifur.com/wiki/Special:Search?search={s}&go=Go\nwikirby\tWikirby\twikirby.com/w/index.php?title=Special:Search&search={s}&go=Go\nwikisum\tWiki Summaries\twww.wikisummaries.org/index.php?title=Special:Search&search={s}&go=Go\nwikitox\tWikiTox\twww.wikitox.org/doku.php?do=search&id=start&q={s}\nwiringa\tWiringa Technische Groothandel\twiringa.nl/search?q={s}\nwitredk\tWitre Denmark\twww.witre.dk/SearchDisplay?storeId=11712&sType=SimpleSearch&searchTerm={s}\nwitrefi\tWitre Finland\twww.witre.fi/SearchDisplay?storeId=11713&sType=SimpleSearch&searchTerm={s}\nwitreno\tWitre Norway\twww.witre.no/no/wno/SearchDisplay?storeId=11714&sType=SimpleSearch&searchTerm={s}\nwitrese\tWitre Sweden\twww.witre.se/SearchDisplay?storeId=11715&sType=SimpleSearch&searchTerm={s}\nwoodmac\tWood Mackenzie\twww.woodmac.com/store/search/?q={s}\nwoolies woolworths\tWoolworths\twww.woolworths.com.au/shop/search/products?searchTerm={s}\nwordery\tWordery\twordery.com/search?term={s}\nwordnet\tWordNet\twordnetweb.princeton.edu/perl/webwn?s={s}&sub=Search+WordNet&o2=&o0=1&o7=&o5=&o1=1&o6=&o4=&o3=&h=\nwordweb\tWordWeb Online\twww.wordwebonline.com/search.pl?w={s}\nwoutick\tWoutick\twww.woutick.es/?busqueda={s}\nwowwiki\tWoWWiki\twww.wowwiki.com/Special:Search?search={s}\nwrensyn\tWordReference.com English Synonyms\twww.wordreference.com/thesaurus/{s}\nwrhymer wikirhymer\tWikiRhymer\twikirhymer.com/words/{s}\nwulfila\tProject Wulfila\twww.wulfila.be/gothic/browse/search/?find={s}&mode=1\nwurmweb\twurmweb\twww.wurmweb.at/?s={s}\nxamarin\tXamarin developer\tdeveloper.xamarin.com/search?q={s}\nyesasia\tYes Asia\twww.yesasia.com/us/search/{s}/0-0-0-q.{s}_bpt.48-en/list.html\nyopmail\tYopMail\twww.yopmail.com/en/index.php?login={s}\nyouloop\tyouloop.org\tyouloop.org/search.php?q={s}\nysports\tYahoo Sports\tsearch.yahoo.com/search?p=/{s}\nyume100\tYume100 Wiki\tyume100prince.wikia.com/wiki/Special:Search?search={s}\nzalando\tZalando (uk)\twww.zalando.co.uk/catalog/?q={s}\nzentrum\tZentrum Online\tzentrum-online.at/?s={s}\nzoom.us\tzoom.us\tzoom.us/?q={s}\nzzounds\tZZounds\twww.zzounds.com/prodsearch?q={s}\n15mpedia\t15Mpedia\t15mpedia.org/w/index.php?search={s}\n24matins\t24matins\twww.24matins.fr/?s={s}\n2dehands\t2dehands.be\twww.2dehands.be/markt?qq={s}\n2ememain\t2ememain.be\twww.2ememain.be/marche/?qq={s}\n34travel\t34travel.me\t34travel.me/search?text={s}\n401games\t401 Games\tstore.401games.ca/pages/search-results?q={s}\n7digital\t7digital\twww.7digital.com/search?q={s}\n95google\t9to5Google\t9to5google.com/?s={s}\nabcgames\tABCgames.cz\twww.abcgames.cz/?p=sekcia_hladaj&key={s}\nabebooks\tabebooks\twww.abebooks.com/servlet/SearchResults?kn={s}\nabiunity\tabiunity\twww.abiunity.de/datenbank.php?boardid=48#!v=searchdb&search={s}&boardid=48\nacademia\tacademia.edu\twww.academia.edu/people/search?utf8=%E2%9C%93&q={s}\naceforum\tAceLab official forum\tforum.acelab.eu.com/search.php?keywords={s}\nadlibris adlibrisse\tAdlibris\twww.adlibris.com/se/sok?q={s}\nagricola\tAGRICOLA\tagricola.nal.usda.gov/vwebv/search?searchArg={s}&searchCode=GKEY^&setLimit=1&recCount=10&searchType=1&page.search.search.button=Search\naitopics\tAITopics\taitopics.org/search?q={s}\nalarmpkg\tArch Linux ARM Packages\tarchlinuxarm.org/packages/?q={s}\nalbumart\tiTunes Album Artwork Finder\tbendodson.com/projects/itunes-artwork-finder/index.html?entity=album&country=us&query={s}\nalliance\tAlliance Champions Training Center\talliancechampions.com/?s={s}\nallmovie\tAllMovie\tallmovie.com/search/all/{s}\nallsides\tAllSides\twww.allsides.com/allsides-search-results?search_api_views_fulltext={s}\nallsongs\tAllSongs\tallsongs.tv/search/?q={s}\nalmedina\tLivraria Almedina\twww.almedina.net/search.php?query={s}\nalternet\tAlternet\twww.alternet.org/search/site/{s}\namademp3\tAmazon.de\twww.amazon.de/s?k={s}&i=digital-music\namazonnl\tAmazon Nederland\twww.amazon.nl/s?k={s}\namazontr\tAmazon.com.tr\twww.amazon.com.tr/s?k={s}\namerican\tAmerican National Careers\tagentcareers.americannational.com/search-results?keywords={s}\namglobal\tAmazon (GLOBAL)\twww.amazon.com/s?k={s}&i=us-worldwide-shipping-aps\nampparit\tAmpparit.com\twww.ampparit.com/haku?q={s}\nancestry\tAncestry\twww.ancestry.com/search/?keyword={s}\nantonimo\tAntonimos\twww.antonimos.net/?termino={s}\naopscomm\tArt Of Problem Solving Community\tartofproblemsolving.com/community/search/{s}\napertium\tApertium Wiki\twiki.apertium.org/w/index.php?title=Special:Search&search={s}&go=Go\nappbrain\tAppBrain\twww.appbrain.com/search?q={s}\napppedia\tAppPedia\tprograms.wikia.com/wiki/Special:Search?search={s}\narabnews\tArab News\twww.arabnews.com/search/google/{s}\narcgames\tArcGames\twww.arcgames.com/en/games/all-games/query/{s}\narchbugs\tArchLinux Bugtracker\tbugs.archlinux.org/index.php?string={s}&project=0\narchivpd\tArchivportal-D\tarchivportal-d.de/objekte?query={s}\narkpedia\tArk Gamepedia\tark.gamepedia.com/index.php?search={s}&title=Special:Search&go=Go\narmadeus\tArmadeus Project\twww.armadeus.com/wiki/index.php?search={s}\narmslist\tARMSLIST\twww.armslist.com/classifieds/search?search={s}&location=usa&category=all&posttype=7&ships=\nartifact\tArtifact Wiki\tartifact.gamepedia.com/index.php?search={s}\nasiavape\tAsiaVape.co\tasiavape.co/?s={s}&post_type=product\nastrobin\tAstroBin\twww.astrobin.com/search/?q={s}&search_type=1&solar_system_main_subject=&telescope_type=any&camera_type=any&aperture_min=&aperture_max=&pixel_size_min=&pixel_size_max=&start_date=&end_date=&integration_min=&integration_max=&moon_phase_min=&moon_phase_max=\natlantis\tAtlantis Time-Line\twww.atlantistime.com/?s={s}\natlaspiv\tAtlas piv\twww.atlaspiv.cz/?beername={s}\naudiogon\tAudiogon\tapp.audiogon.com/listings?&global_search_text={s}\naudubonb\tNational Audubon Society (birds)\tbirds.audubon.org/search/node?keys={s}\nautoblip\tAutoblip\twww.autoblip.com/used/{s}\nautozone\tAutoZone\twww.autozone.com/searchresult?searchText={s}\navenwiki\tAVENwiki\twww.asexuality.org/wiki/index.php?search={s}\navtoprom\tavtoprom.org\tavtoprom.org/search.php?keywords={s}\nb-rhymes\tB-Rhymes\twww.b-rhymes.com/rhyme/word/{s}\nbabelnet\tBabelNet\tbabelnet.org/search?word={s}&lang=EN\nbabymigo\tBabymigo\tbabymigo.com/search/questions?query={s}\nbaeldung\tBaeldung\twww.baeldung.com/?s={s}\nbandband\tBand-Band Paris\tband-band.com/?s={s}\nbanggood\tBang good\twww.banggood.com/index.php?keywords={s}&cat_id=0&com=search\nbarchive\tThe /b/ Archive\tthebarchive.com/_/search/text/{s}\nbartlets\tBartelby\twww.bartleby.com/search?q={s}\nbbcmusic\tBBC Music\twww.bbc.co.uk/music/search-results?q={s}\nbbcsport\tBBC Sport\twww.bbc.co.uk/search/sport/{s}?video=on&audio=on&text=on\nbeatport\tBeatport\twww.beatport.com/search?q={s}\nbeckshop\tbeck-shop.de\twww.beck-shop.de/trefferliste.aspx?q={s}&action=search&page=0\nbergdorf\tBergdorf Goodman\twww.bergdorfgoodman.com/search.jsp?N=0&Ntt={s}\nbertrand\tLivraria Bertrand\twww.bertrand.pt/pesquisa/{s}\nbetalist\tBetaList\tbetalist.com/search?q={s}\nbgunikat\tSterling silver jewelry\tbgunikat.eu/index.php?route=product/search&search={s}\nbibliomi\tSistema Bibliotecario di Milano\tmilano.biblioteche.it/opac/search/lst?q={s}\nbibunipi\tOnesearch Unipi\tonesearch.unipi.it/primo_library/libweb/action/search.do?fn=search&ct=search&initialSearch=true&mode=Basic&tab=default_tab&indx=1&dum=true&srt=rank&vid=39UPI_V1&frbg=&tb=t&vl(freeText0)={s}&scp.scps=scope:(39UPI),39UPI_EbscoLocal,primo_central_multiple_fe\nbidorbuy\tbidorbuy\twww.bidorbuy.co.za/search/{s}\nbigstock\tBigstock\twww.bigstockphoto.com/search/{s}/\nbigwords\tBigWords.com\twww5.bigwords.com/search/easy-search/?producttype=all&searchtype=isbn&searchstring={s}&buySell=\nbikedsct\tBike-Discount\twww.bike-discount.de/de/suche?q={s}\nbittrust\tBitTrust\tbittrust.org/search#stq={s}\nblendapi\tBlender Current API\tdocs.blender.org/api/current/search.html?q={s}&check_keywords=yes&area=default\nbloodcat\tBloodcat Beatmap Mirror\tbloodcat.com/osu/?q={s}&c=b&s=&m=&g=&l=\nbluehive\tBlueHive\twww.bluehive.com/providers/search/{s}\nblueline\tBlueline\trsw.me.uk/blueline/methods/search?q={s}\nbmonotes\tBMO Structured Notes\twww.bmonotes.com/Search/GeneralSearch?query={s}\nbmwparts\tBMW Parts\twww.getbmwparts.com/search?search_str={s}\nboardman\tBoardman Perspective\tdillonboardman.wordpress.com/?s={s}&submit=Search\nbobdylan\tBob Dylan\twww.bobdylan.com/?s={s}\nbocpages\tbocpages\tbocpages.org/w/index.php?search={s}\nbondfaro\tBondfaro\twww.bondfaro.com.br/cprocura?produto={s}\nbooklive\tBookLive!\tbooklive.jp/search/keyword?keyword={s}\nbooksetc\tBooks etc UK\twww.booksetc.co.uk/books/search?q={s}\nbookshop\tBookshop\tbookshop.org/search?keywords={s}\nboyslife\tBoys' Life magazine\tboyslife.org/search/?q={s}\nbrickset\tBrickset\tbrickset.com/sets?query={s}\nbricoman\tBricoman\twww.bricoman.it/search/?q={s}\nbritimgq imagequest\tBritannica ImageQuest\tquest.eb.com/search/{s}\nbritsche britannicaschoole\tBritannica School (Elementary)\tschool.eb.com/levels/elementary/search/articles?query={s}\nbritschh britannicaschoolh\tBritannica School (High)\tschool.eb.com/levels/high/search/articles?query={s}\nbritschm britannicaschoolm\tBritannica School (Middle)\tschool.eb.com/levels/middle/search/articles?query={s}\nbrumario\tBiblioteca - Universidad de Salamanca\tbrumario.usal.es/search/?searchtype=X&searcharg={s}&op=Buscar&SORT=D&searchscope=\nbrussels\tWe Love Brussels\twelovebrussels.org/?s={s}\nbugforum\tBug Online Forum\twww.bug.hr/forum/search/topic/?txt={s}\nbugguide\tBug Guide\tbugguide.net/index.php?q=search&keys={s}\nbustimes\tBus Times\tbustimes.org/search?q={s}\nbyggahus\tByggaHus.se\twww.byggahus.se/sokresultat/?q={s}\nc2cforum\tCamptocamp (forum)\twww.camptocamp.org/documents/search?type=forums&q={s}\ncakebook\tCakePHP Cakebook 3.x\tbook.cakephp.org/3.0/en/search.html?check_keywords=yes&area=default&q={s}\ncamerapb\tCamera Price Buster\twww.camerapricebuster.co.uk/Search?q={s}\ncannabis\tAND Cannabis\twww.andcannabis.com/?s={s}\ncarsales\tCarsales\twww.carsales.com.au/cars/results/?q=CarAll.keyword({s}).&area=Stock&vertical=car&WT.z_srchsrcx=makemodel\ncasetext\tcasetext\tcasetext.com/search?q={s}\ncatholic\tCatholic Answers\twww.catholic.com/search?q={s}\nccsearch\tCreative commons search\tccsearch.creativecommons.org/search?q={s}\ncfpforum\tCurve Fever Pro Forum\tforum.curvefever.pro/search?q={s}\nchairish\tChairish\twww.chairish.com/search?q={s}\nchambers\tChambers\tchambers.co.uk/search.php?query={s}&title=21st\nchannel5\tChannel 5\twww.channel5.com/search?q={s}\nchatters\tChatters Salons\tchatters.ca/catalogsearch/result/?q={s}\nchefkoch\tchefkoch.de\twww.chefkoch.de/suche.php?wo=2&suche={s}\nchilango\tChilango\twww.chilango.com/?s={s}\nchordify\tChordify\tchordify.net/?search={s}\nciteseer\tCiteSeer\tciteseer.ist.psu.edu/search?q={s}&submit=Search&sort=rlv&t=doc\nclearweb\tClearWebStats\twww.clearwebstats.com/process.php?q={s}\nclinical\tAdvanced Clinical Careers\tjobs.advancedclinical.com/search-results?keywords={s}\ncloudron\tCloudron\tcloudron.io/appstore.html?search={s}\ncodeberg\tCodeberg\tcodeberg.org/explore/repos?q={s}\nconcerts pollstar\tPollstar\twww.pollstar.com/tour/searchall.pl?By=All&Content={s}&go_green.x=0&go_green.y=0\nconfrank\tComputing Research and Education Association of Australasia, CORE\tportal.core.edu.au/conf-ranks/?search={s}&by=all&source=all&sort=atitle&page=1\ncongress\tCongress\twww.congress.gov/search?q={\"source\":\"legislation\",\"search\":\"{s}\"}\nconradat\tConrad Austria\twww.conrad.at/de/Search.html?searchType=REGULAR&search={s}\ncontamet\tcontamet.wordpress.com\tcontamet.wordpress.com/?s={s}\ncookbook\tOpscode community cookbooks\tsupermarket.chef.io/cookbooks?q={s}\ncoolshop\tCoolshop\twww.coolshop.dk/s/?q={s}\ncorreios\tCorreios\twww.linkcorreios.com.br/{s}\ncorriere\tCorriere della Sera\tsitesearch.corriere.it/forward.jsp?q={s}\ncostcoca\tCostco Canada\twww.costco.ca/CatalogSearch?dept=All&keyword={s}\ncottages\tSelf Cater\tselfcater.com/find?query={s}\ncoursera\tCoursera\twww.coursera.org/search?query={s}\ncozydays\tCozyDays\twww.cozydays.com/search.aspx?q={s}\ncpandeps\tCPAN Dependencies Checker\tdeps.cpantesters.org/?module={s}&perl=any+version&os=any+OS\ncpuworld\tcpu-world.com\twww.cpu-world.com/cgi-bin/SearchSite.pl?SEARCH={s}&PROCESS=Search\ncreation\tCreation Ministries\tcreation.com/search?q={s}\ncricbuzz\tCricbuzz\twww.cricbuzz.com/search?q={s}\ncricinfo\tCricinfo\tsearch.espncricinfo.com/ci/content/site/search.html?search={s}&gblsearch=\ncritique\tCritiqueBrainz\tcritiquebrainz.org/search/?query={s}&type=artist\ncritrole\tCritical Role Wiki\tcriticalrole.miraheze.org/w/index.php?search={s}&title=Special:Search\ncronista\tEl Cronista Comercial\twww.cronista.com/buscar/{s}\ncrossclj\tCrossClj\tcrossclj.info/search?q={s}\ncstheory\tTheoretical Computer Science - Stack Exchange\tcstheory.stackexchange.com/search?q={s}\ncubehero\tCube Hero\tcubehero.com/search?q={s}\ncubicles\tSkutchi Designs\twww.skutchi.com/catalogsearch/result/?q={s}\ncultpens\tCult Pens\twww.cultpens.com/s?q={s}\ncybrhome\tCybrHome\twww.cybrhome.com/search?q={s}\ncycletec\tCycleTec GmbH\twww.cycletec.ch/index.php?route=product/search&search={s}\nd20pfsrd\tPathfinder SRD\twww.d20pfsrd.com/system/app/pages/search?scope=search-site&q={s}\ndagjeweg\tDagjeWeg.NL\twww.dagjeweg.nl/zoeken?dq={s}\ndailymed\tDailyMed\tdailymed.nlm.nih.gov/dailymed/search.cfm?labeltype=all&query={s}\ndatacite\tdatacite.org\tsearch.datacite.org/works?query={s}\ndatagouv\tDataGouv\twww.data.gouv.fr/fr/search/?q={s}\ndblp.pub\tDBLP\tdblp.uni-trier.de/search/publ?q={s}\ndccomics\tDC Comics\twww.dccomics.com/search/node/{s}\ndcinside\tdcinside\tsearch.dcinside.com/combine/q/{s}\nddg-help\tDuckDuckGo Help\thelp.duckduckgo.com/search?q={s}\nddg-week ddg-recent\tDuckDuckGo Last Week\tduckduckgo.com/?q={s}&df=w\ndeadline\tDeadline Hollywood\tdeadline.com/results/#?q={s}\ndeadspin\tDeadspin\tdeadspin.com/search?q={s}\ndealnews\tDeal News\tdealnews.com/search.html?search={s}\ndebfiles debcontent\tDebian Package Contents\tpackages.debian.org/search?searchon=contents&keywords={s}\ndebianfr\tDebian Pages (French)\twww.google.com/cse?cx=007724375775369850404:jwpah_hbbjk&ie=UTF-8&q={s}&siteurl=www.google.com/cse/home?cx=007724375775369850404:jwpah_hbbjk\ndecipher\tDecipher Genomics\twww.deciphergenomics.org/search?q={s}\ndeepdyve\tDeepDyve\twww.deepdyve.com/search?query={s}\ndelfruit\tDelicious Fruit\tdelicious-fruit.com/ratings/full.php?s={s}\ndelivery\tYelp Delivery Search\twww.yelp.com/search?&rpp=10&find_loc=&start=0&attrs=RestaurantsDelivery&find_desc={s}\ndexigner\tDexigner\twww.dexigner.com/search?q={s}\ndicpixiv\tPixiv Dictionary\tdic.pixiv.net/a/{s}\ndigibron\tDigibron\twww.digibron.nl/search/results?q={s}\ndigikala\tDigikala\twww.digikala.com/Search?q={s}\ndigitick\tDigitick\twww.digitick.com/fr/recherche?query={s}\ndisboard\tDISBOARD\tdisboard.org/search?keyword={s}\ndjticket\tDjango Ticket\tcode.djangoproject.com/ticket/{s}\ndocbook5\tDocBook 5: The Definitive Guide\tdocbook.org/search/?q={s}\ndoccheck\tdoccheck\twww.doccheck.com/de/search/?q={s}\ndoctrine\tDoctrine.fr\twww.doctrine.fr/?q={s}\ndonedeal\tDone Deal\twww.donedeal.ie/all?words={s}\ndoomsday\tDoomsday Prep\twww.doomsdayprep.com/?s={s}&post_type=product\ndoordash\tDoorDash\twww.doordash.com/search/store/{s}?event_type=search\ndownpour\tDownpour\twww.downpour.com/catalogsearch/result/?q={s}\ndragball\tDragon Ball Wiki\tdragonball.wikia.com/wiki/Special:Search?query={s}\ndragcave\tDragon Cave Wiki\tdragcave.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\ndrinkify\tDrinkify\twww.drinkify.org/{s}\ndrugbank\tdrugbank.ca\twww.drugbank.ca/search?query={s}\ndubizzle\tdubizzle.com\tdubai.dubizzle.com/search/?keywords={s}&is_basic_search_widget=1&is_search=1\ndustloop\tDustloop Wiki\twww.dustloop.com/wiki/index.php?search={s}\ndynamite\tDynamite Entertainment\tdynamite.com/htmlfiles/search2.html?0=19&next0=&KMPZ={s}\nearthcam\tearthcam\twww.earthcam.com/?q={s}\neaterlon\tEater London\tlondon.eater.com/search?q={s}\nebatesca\tEbates Canda\twww.ebates.ca/srch/all?query={s}\nebseller\teBay Seller\twww.ebay.com/sch/{s}/m.html\necodices\te-codices: Virtual Manuscript Library of Switzerland\twww.e-codices.unifr.ch/en/search/all?sQueryString={s}\necuavisa\tEcuavisa (Ecuador)\twww.ecuavisa.com/busqueda?search_api_views_fulltext={s}\nedmsauce\tEDM Sauce\twww.edmsauce.com/?s={s}\neggtimer\tEgg Timer\te.ggtimer.com/{s}\nekspress\tEesti Ekspress\tekspress.delfi.ee/otsing/?query={s}\nelectron\telectron.atom.io\telectron.atom.io/apps/?q={s}\nemoneyge\temoney.ge\twww.emoney.ge/index.php/main/services?search_query={s}\nenggramm\tEnglish Grammar\twww.englishgrammar.org/?s={s}\nenkcwiki\tKancolle Wiki\ten.kancollewiki.net/index.php?search={s}&title=Special:Search&go=Go\nentearth\tEntertainment Earth\twww.entertainmentearth.com/s/?query1={s}\nepflbook\tEPFL Library\tbeast-epfl.hosted.exlibrisgroup.com/primo-explore/search?query=any,contains,{s}&tab=default_tab&search_scope=default_scope&vid=EPFL&lang=fr_FR&offset=0&fn=search\nepriceit\tePrice\twww.eprice.it/search/qs={s}\nequaldex\tEqualdex\tequaldex.com/search?q={s}\nestraviz\tEstraviz\testraviz.org/{s}\neternity\tEternity Engine Wiki\teternity.youfailit.net/index.php?title=Special:Search&search={s}\neukeries\teukeries\twww.eukeries.com/?s={s}\neurobuch\tEurobuch\twww.eurobuch.de/buch/isbn/9604672819.html?search={s}\neuronics\tEuronics\twww.euronics.de/search/?sSearch={s}&log=search\neuroparl\tEuropean Parliament\twww.europarl.europa.eu/portal/en/search?q={s}\nevernote\tEvernote\twww.evernote.com/Home.action#x={s}\neveryeye\tEveryeye\twww.everyeye.it/ricerca/?q={s}\nevirtdes\tEstante Virtual (description)\twww.estantevirtual.com.br/qdes/{s}\nevirttit\tEstante Virtual (by title)\twww.estantevirtual.com.br/qtit/{s}\nevreward\tEvreward\tevreward.com/store/find?store[name]={s}\nexastris\tEx Astris Scientia\twww.ex-astris-scientia.org/search/search.cgi?Terms={s}:\nexlibris\texlibris.ch\twww.exlibris.ch/de/suche/?q={s}\nexpresso\tExpresso\texpresso.pt/pesquisa?q={s}\nfailliet\tFaillissementen.com\twww.faillissementen.com/insolventies/nederlandse-insolventies/?q={s}\nfandango\tFandango\twww.fandango.com/search/?q={s}\nfangamer\tFangamer\twww.fangamer.com/search?type=product&q=*{s}*\nfarsi123\tFarsi123\tfarsi123.com/?word={s}\nfastmail\tFastMail\twww.fastmail.com/help/search/?q={s}\nfculture\tFrance Culture\twww.franceculture.fr/recherche?q={s}\nfeedough\tFeedough\twww.feedough.com/?s={s}\nfegtherm\tfegtherm\tfegtherm.hu/?s={s}\nfileinfo\tFile info\tfileinfo.com/extension/{s}\nfilmanic\tFilmanic\tfilmanic.com/search-for-movies-actors-directors/?q={s}\nfilmtvde\tFILM.TV\twww.film.tv/google-suchergebnisse.html?cx=partner-pub-3004436243331931:1982226405&query={s}\nfinedict\tFine Dictionary\twww.finedictionary.com/{s}.html\nfinelien\tFineli English\tfineli.fi/fineli/en/elintarvikkeet?q={s}\nfinelisv\tFineli Swedish\tfineli.fi/fineli/sv/elintarvikkeet?q={s}\nfinnjobb\tFinn.no Jobb\twww.finn.no/job/fulltime/search.html?q={s}\nfinnkino\tFinnkino\twww.finnkino.fi/Search?query={s}\nfinntorg finntorget\tFinn.no Torget\twww.finn.no/bap/forsale/search.html?q={s}\nfireball\tFireball\tfireball.de/q/{s}\nfirstcry\twww.firstcry.com\twww.firstcry.com/search.aspx?q={s}\nfishpond\tFishpond\twww.fishpond.com.au/advanced_search_result.php?keywords={s}\nflaticon\tFlatIcon\twww.flaticon.com/search?word={s}\nflexjobs\tFlexjobs\twww.flexjobs.com/search?search={s}&Location=\nflickrcc\tFlickr (All Creative Commons)\twww.flickr.com/search/?text={s}&license=2,3,4,5,6,9\nflipjuke\tFlipJuke\twww.flipjuke.fr/search.php?keywords={s}\nfolkwiki\tFolkWiki\twww.folkwiki.se/?n=Meta.Start&action=search&q={s}\nfoodsubs\tCook's Thesaurus\tsearch.freefind.com/find.html?id=81296093&pageid=r&query={s}\nforosuse\tForoSUSE\twww.forosuse.org/?q={s}\nfortinet\tFortinet\twww.fortinet.com/search.html?q={s}\nfortnite\tEpic Games Fortnite\tepicgames.com/fortnite/en-US/search?q={s}\nfpwriter\tFictionPress (writers)\twww.fictionpress.com/search/?keywords={s}&ready=1&type=writer\nfreenode\tFreenode\twebchat.freenode.net/?channels={s}\nfrinkiac\tFrinkiac\tfrinkiac.com/?p=search&q={s}\nfunplass\tFunplass\tfunplass.com/recherche.php?what={s}&where=0&when=0\nfusetron\tfusetron\twww.fusetronsound.com/search?q={s}\nfussball\tFussball.de\twww.fussball.de/suche/-/text/{s}\nfuturama infosphere\tThe Infosphere\twww.theinfosphere.org/index.php?search={s}\ngamejolt\tGamejolt\tgamejolt.com/search/?q={s}\ngamergen\tGAMERGEN\twww.gamergen.com/s/{s}\ngameslol\tGames.lol\tgames.lol/search/{s}\ngamespot\tGameSpot\twww.gamespot.com/search/?q={s}\ngamestar\tGameStar\twww.gamestar.de/index.cfm?pid=109&s={s}\ngamestop\tGameStop\twww.gamestop.com/search/?q={s}&lang=default\ngamezebo\tGamezebo\twww.gamezebo.com/search/games?query={s}\ngasolina\tMais Gasolina\twww.maisgasolina.com/pesquisa/{s}/\ngematria\tGematrix\twww.gematrix.org/?word={s}\ngeocache geocaching\tGeocaching.com\twww.geocaching.com/seek/nearest.aspx?key={s}\ngeograph\tGeograph Britain and Ireland\twww.geograph.org.uk/of/{s}\ngeonames\tGeoNames\twww.geonames.org/search.html?q={s}\ngeonorge\tGeoNorge\tkartkatalog.geonorge.no/search?text={s}\ngfactory\tGenius Factory\tgeniusfactory.fr/search/{s}\ngiffgaff\tGiffGaff\tcommunity.giffgaff.com/t5/forums/searchpage/tab/message?q={s}\ngiftinfo\tGiftinformationscentralen\twww.giftinformation.se/searchpage/?query={s}\ngigabyte\tGigabyte support\twww.gigabyte.com/Search?kw={s}\ngigantti\tGigantti Finland\twww.gigantti.fi/search?SearchTerm={s}\ngizoogle\tGizoogle\twww.gizoogle.net/index.php?search={s}\ngloriatv\tGloria.tv\tgloria.tv/?search={s}\nglotenes\tInterglot EN -> ES\twww.interglot.com/dictionary/en/es/search?q={s}\nglotennl\tInterglot\twww.interglot.com/dictionary/en/nl/search?q={s}\nglotesen\tInterglot ES -> EN\twww.interglot.com/dictionary/es/en/search?q={s}\ngnomedev\tGNOME Developer Center\tdeveloper.gnome.org/symbols/?q={s}\ngocomics\tGoComics\twww.gocomics.com/search/results?utf8=%E2%9C%93&terms={s}\ngodville\tGodville Wiki\twiki.godvillegame.com/index.php?search={s}\ngofundme\tGoFundMe\twww.gofundme.com/mvc.php?route=search&term={s}\ngoodguys\tThe Good Guys\twww.thegoodguys.com.au/SearchDisplay?categoryId=&storeId=900&catalogId=30000&langId=-1&sType=SimpleSearch&resultCatEntryType=2&showResultsPage=true&searchSource=Q&pageView=&beginIndex=0&orderBy=0&pageSize=60&searchTerm={s}\ngooglebe\tGoogle Belgium\twww.google.be/#q={s}\ngooglech\tGoogle Suisse/Schweiz/Switzerland\twww.google.ch/search?q={s}\ngooglefr\tGoogle France\twww.google.fr/#q={s}\ngoogleit\twww.google.it\tgoogle.com/search?hl=it&q={s}\ngooglepl\tGoogle Poland\twww.google.pl/#q={s}\ngooglept\tGoogle Portugal\twww.google.pt/search?hl=pt_pt&q={s}\ngooglese\tGoogle Sweden\tgoogle.se/?q={s}\ngoogletr\tGoogle Turkey\twww.google.com.tr/search?q={s}\ngovtrack\tgovtrack.us\twww.govtrack.us/search?q={s}\ngpafrica\tGreenpeace Africa\twww.greenpeace.org/africa/en/Search-results/?all={s}\ngpphilip\tGreenpeace Philippines\twww.greenpeace.org/seasia/ph/System-templates/Search-results/?all={s}\ngpsearch\tGroup Policy Search\tgpsearch.azurewebsites.net/default.aspx?search={s}\ngpseasia\tGreenpeace Southeast Asia\twww.greenpeace.org/seasia/System-templates/Search-results/?all={s}\ngradcafe\tGrad Cafe\tthegradcafe.com/survey/index.php?q={s}\ngrainger\tGrainger\twww.grainger.com/search?nls=1&searchQuery={s}\ngrosbill\tGrosBill\twww.grosbill.com/catv2.cgi?mode=recherche&recherche={s}\ngroupees\tGroupees\tgroupees.com/?q={s}:\ngt-nl-du\tgoogle translate\ttranslate.google.com/m/translate#nl/de/{s}\nguardian\tThe Guardian\twww.theguardian.com/{s}\ngundeals\tgun.deals\tgun.deals/search/apachesolr_search/{s}\ngurtband\tGurtbandlager.de\twww.gurtbandlager.de/search?sSearch={s}\ngussmark\tGUSSMARK GesmbH & Co KG\twww.gussmark.at/_/search?query={s}\ngwentify\tGwentify\tgwentify.com/cards/?st={s}\nhackster\tHackster\twww.hackster.io/search?i=projects&q={s}\nhafelenl\tHafele.nl\twww.hafele.nl/INTERSHOP/web/WFS/Haefele-HNL-Site/nl_NL/-/EUR/ViewParametricSearch-SimpleOfferSearch?SearchType=all&SearchTerm={s}\nhappycow\tHappyCow\twww.happycow.net/searchmap?lat=&lng=&location={s}\nharptabs\tHarpTabs\twww.harptabs.com/searchsong.php?Name={s}&HarpType=0\nhcommons\tHumanities Commons\thcommons.org/?s={s}\nheritage\tHeritage Foundation\twww.heritage.org/search?contains={s}\nhighsnob\thighsnobiety\twww.highsnobiety.com/?s={s}\nhilux4x4\tHilux 4x4\twww.hilux4x4.co.za/views/search.php?keywords={s}&terms=all&author=&sc=1&sf=all&sr=posts&sk=t&sd=d&st=0&ch=300&t=0&submit=Search\nhintoeng\tMax Gyan Hindi to English\twww.maxgyan.com/search/hindi-to-english/index.php?q={s}\nhlectura\tHoraLectura\thoralectura.blogspot.com/search?q={s}\nhockeydb\thockeydb.com\twww.hockeydb.com/ihdb/stats/findplayer.php?full_name={s}\nhollbarr\tHolland and Barrett\twww.hollandandbarrett.com/search?query={s}&isSearch=true\nhomebase\tHomebase\twww.homebase.co.uk/webapp/wcs/stores/servlet/Search?storeId=10151&catalogId=1500001201&langId=110&searchTerms={s}&authToken=\nhomesnap\tHomesnap\twww.homesnap.com/search?q={s}\nhomework\tHomework Help For Kids\thomeworkhelpforkids.co.uk/?s={s}\nhoneypot\tProject Honey Pot\twww.projecthoneypot.org/ip_{s}\nhornbach\tHornbach\twww.hornbach.de/shop/suche/sortiment/{s}\nhottopic\tHot Topic\twww.hottopic.com/search?q={s}\nhsozkult\tH-Soz-Kult\twww.hsozkult.de/searching/page?q={s}\nhtml2txt\tHtml2Txt\twww.w3.org/services/html2txt?url={s}\nhuffpost huffingtonpost\tHuffington Post\twww.huffingtonpost.com/search?keywords={s}&sortBy=recency&sortOrder=desc\nhvnorman\tHarvey Norman\twww.harveynorman.com.au/catalogsearch/result/?q={s}\niarchive\tarchive.org\twww.archive.org/search.php?query={s}\niasutoya irasutoya\tIrasutoya\twww.irasutoya.com/search?q={s}\nidentica\tIdenti.ca\tidenti.ca/search/people?q={s}&search=Search\niltapulu\tIltapulu\twww.iltapulu.fi/search.php?q={s}\nimagenet\tImageNet\twww.image-net.org/search?q={s}\nindieweb\tIndie Web Camp\tindieweb.org/wiki/index.php?title=Special:Search&search={s}&go=Go\ninfogram\tInfogram\tinfogr.am/search#{s}\ninfoseek\tRakuten Infoseek\twebsearch.rakuten.co.jp/Web?qt={s}\nintegral\tWolframAlpha integration\twww.wolframalpha.com/input/?i=integral+{s}\nipernity\tIpernity\twww.ipernity.com/search/doc?q={s}&w=on\niphonees\tActualidad iPhone\twww.actualidadiphone.com/search/{s}\niplookup\ttheel0ja.info's IPLookup\tiplookup.theel0ja.info/?host={s}\nishuffle\tIndieShuffle\twww.indieshuffle.com/search/songs/{s}\nislam21c\tIslam21c\twww.Islam21c.com/?s={s}\nitebooks\tIT eBooks\tit-ebooks.info/search/?q={s}&type=title\njavalibs\tJavalibs\tjavalibs.com/search?q={s}\njetphoto\tJetPhotos\twww.jetphotos.com/photo/keyword/{s}\njoefresh\tJoe Fresh\twww.joefresh.com/search?text={s}\njpralves\tjpralves.net\tjpralves.net/search.html?q={s}\njsonlint\tJsonLint\tjsonlint.com/?json={s}\njssupply\tJohnstone Supply\twww.johnstonesupply.com/search/go?w={s}\njutarnji\tJutarnji.hr\twww.jutarnji.hr/search/?q={s}\nkamailio\tKamailio\twww.kamailio.org/w/?s={s}\nkancolle\tKantai Collection Wiki\tkancolle.wikia.com/wiki/Special:Search?search={s}\nkatacoda\tkatacoda\tkatacoda.com/search?q={s}\nkchannet\tkonachan.net\tkonachan.net/post?tags={s}\nkelkoose\tKelkoo Sweden\twww.kelkoo.se/sok?sokterm={s}\nkenteken\tRDW (Dutch governmental traffic agency)\tovi.rdw.nl/default.aspx?kenteken={s}\nkicknews\tKickNews\twww.kicknews.net/news/search?q={s}\nkicktraq\tKicktraq\twww.kicktraq.com/search/?find={s}\nkijijigm\tKijiji Great Montreal\twww.kijiji.ca/b-grand-montreal/{s}/k0l80002\nkijijiit\tkijiji.it\twww.kijiji.it/{s}/\nkijijiog\tKijiji Ottawa/Gatineau\twww.kijiji.ca/b-ottawa-gatineau-area/{s}/k0l1700184?dc=true\nkilimall\tKilimall\twww.kilimall.co.ke/?act=search&keyword={s}\nkimdeyir\tKimdeyir\tkimdeyir.com/?s={s}\nkindlecn\tAmazon Kindle (China)\twww.amazon.cn/s?k={s}&i=digital-text\nkindlede\tKindle Shop (German)\twww.amazon.de/s?k={s}&i=digital-text\nkindlees\tKindle Spain\twww.amazon.es/s?k={s}&i=digital-text\nkindlejp\tAmazon Kindle (Japan)\twww.amazon.co.jp/s?k={s}&i=digital-text\nkindleuk\tAmazon UK Kindle\twww.amazon.co.uk/s?k={s}&i=digital-text\nkitkraft\tKit Kraft\tkitkraft.com/search_a.php?q={s}\nkochwiki\tKoch-Wiki\twww.kochwiki.org/w/index.php?search={s}&go=Seite\nkoherald\tThe Korea Herald\twww.koreaherald.com/search/index.php?q={s}&kr=0\nkomplett\tKomplett\twww.komplett.no/search?q={s}\nkotakuau\tKotakuAus\twww.kotaku.com.au/?s={s}\nkritiker\tKritiker.se\tkritiker.se/sok/?q={s}\nkuopassa\tKuopassa.net\tkuopassa.net/haku/?q={s}\nkuribo64\tKuribo64\tkuribo64.net/board/search.php?q={s}&inposts=0\nlacuerda\tLaCuerda\tacordes.lacuerda.net/busca.php?canc=0&exp={s}\nlainwiki\tSEL wiki\tlain.wiki/index.php?search={s}\nlapatria\tLa Patria\tlapatria.com/?q={s}\nlastampa\tLa Stampa\twww.lastampa.it/ricerca?search={s}\nlazadaid\tLazada Indonesia\twww.lazada.co.id/catalog/?q={s}\nlearn-js\tlearn.javascript.ru\tlearn.javascript.ru/search?query={s}\nlearnlol\tleague of legends summoner school\twww.reddit.com/r/summonerschool/search/?q={s}&restrict_sr=1\nlegowiki\tBrickipedia\tlego.fandom.com/search?query={s}\nlernabit\tLernabit\tlernabit.com/search?q={s}\nlibiiitd\tIIITD library\tlibrary.iiitd.edu.in/cgi-bin/koha/opac-search.pl?idx=&q={s}\nlibrivox\tLibriVox\tlibrivox.org/newcatalog/search.php?title={s}&author=&status=all&action=Search\nlidwoord welklidwoord\tWelk lidwoord\twww.welklidwoord.nl/{s}\nlin-nlen\tLinguee (NL-EN)\twww.linguee.nl/nederlands-engels/search?source=auto&query={s}\nlistcorp\tListcorp\twww.listcorp.com/search?q={s}\nliterana\tLiterana\tliterana.de/?s={s}\nlivemint\tLive Mint\twww.livemint.com/Search/Link/Keyword/{s}\nlmddgtfy\tLMDDGTFY.NET\tlmddgtfy.net/?q={s}\nlobsters\tLobsters\tlobste.rs/search?q={s}\nlolchamp\tlolalytics\tlolalytics.com/ranked/worldwide/current/diamond/plus/champion/{s}\nlolnames\tLoL Names\tlolnames.gg/en/na/{s}/\nlolskill\tLolskill\twww.lolskill.net/{s}\nlookdocs\tLooker Documentation\tdocs.looker.com/#stq={s}&stp=1\nlosource\tLibreOffice Source Code\topengrok.libreoffice.org/search?q={s}&project=core\nlovelive\tLove Live! Wiki\tlove-live.wikia.com/wiki/Special:Search?query={s}\nloveseat\tLoveseat\twww.loveseat.com/search/?term={s}\nlowongan\tLowongan Kerja Terbaru\twww.lowonganterpadu.com/search?q={s}\nls.de-sv\tLangenscheid dictionary German-Swedish\tde.langenscheidt.com/deutsch-schwedisch/search?term={s}&q_cat=/deutsch-schwedisch/\nluadoc51\tLua 5.1 Documentation\twww.lua.org/manual/5.1/manual.html#pdf-{s}\nluadoc52\tLua 5.2 Documentation\twww.lua.org/manual/5.2/manual.html#pdf-{s}\nluadoc53\tLua 5.3 Documentation\twww.lua.org/manual/5.3/manual.html#pdf-{s}\nluaforge\tLuaForge\tluaforge.net/search/?type_of_search=soft&words={s}&Search=Search\nluxflair\tLuxflair\twww.luxflair.de/search?sSearch={s}\nmabiwiki\tMabinogi World Wiki\twiki.mabinogiworld.com/index.php?search={s}\nmacports\tMacPorts\twww.macports.org/ports.php?by=name&substr={s}\nmacworld\tMacworld\twww.macworld.com/search?query={s}&submit=search\nmanorama\tManoramaonline\twww.manoramaonline.com/search-results.html?q={s}\nmarisela\tMarisela Veludo\tmariselaveludo.fashion/?s={s}\nmartinka\tmartinka\twww.martinka.com/catalogsearch/result/?q={s}\nmartinus\tMartinus\twww.martinus.sk/?uMod=list&uTyp=search&uQ={s}\nmassdrop\tMassdrop\tdrop.com/search/{s}/drops\nmateriel\tmateriel.net\twww.materiel.net/achat/{s}/\nmatlabfx\tMatlab File Exchange\twww.mathworks.com/matlabcentral/fileexchange/?term={s}\nmbamblog\tMalwarebytes Unpacked\tblog.malwarebytes.org/?s={s}\nmbartist\tMusicBrainz Artists\tmusicbrainz.org/search?query={s}&type=artist\nmbcdstub\tMusicBrainz CD Stubs\tmusicbrainz.org/search?query={s}&type=cdstub\nmbeditor\tMusicBrainz Editors\tmusicbrainz.org/search?query={s}&type=editor\nmbseries\tMusicBrainz series\tmusicbrainz.org/search?query={s}&type=series\nmcatwiki\tMonstercat Wiki\tmonstercat.wikia.com/wiki/Special:Search?query={s}\nmcwikide\tGerman Minecraft Wiki\tde.minecraftwiki.net/index.php?title=Spezial:Suche&search={s}\nmcwikifr\tMinecraft Wiki FR\tfr.minecraft.wiki/?search={s}\nmcwikizh\tMinecraft Wiki (Chinese)\tzh.minecraft.wiki/?search={s}\nmediatum\tmediaTUM\tmediatum.ub.tum.de/?query={s}\nmedimops\tMedimops\twww.medimops.de/produkte-C0/?fcIsSearch=1&searchparam={s}\nmedscape emedicine\tMedscape Reference\tsearch.medscape.com/reference-search?newSearchHeader=1&queryText={s}\nmegatenw megamitensei\tMegami Tensei Wiki\tmegatenwiki.com/index.php?search={s}&title=Special%3ASearch\nmelopero\tMelopero\twww.melopero.com/?s={s}&post_type=product\nmendeley\tMendeley\twww.mendeley.com/research-papers/search/?query={s}\nmendesah\tMediaMarkt DE\twww.mediamarkt.de/de/search.html?query={s}\nmetappcg\tMeta Programming Problems & Code Golf\tcodegolf.meta.stackexchange.com/search?q={s}\nmeteorjs\tMeteor Docs\tdocs.meteor.com/#/full/{s}\nmichaels\tMichaels Stores\twww.michaels.com/search?q={s}\nmiitopia\tMiitopia WIki\tmiitopia.wikia.com/wiki/{s}\nmilitary\tThe Military Channel\twww.military-stuff.org/?s={s}\nmillersv\tMillersville University\twww.millersville.edu/search-results.php?query={s}\nminiclip minigame\tMiniclip\twww.miniclip.com/games/en/search.php?query={s}\nminimins\tMiniMins\twww.minimins.com/index.php?search/search&keywords={s}:\nmirabile\tMirabile: Digital Archives for Medieval Culture\twww.mirabileweb.it/search/results;fulltext={s}\nmistborn\tMistborn Wiki\tmistborn.wikia.com/wiki/Special:Search?search={s}\nmobafire\tMobaFire LOL Strategy\twww.mobafire.com//?q={s}:\nmobythes\tMoby Thesaurus\twww.moby-thesaurus.org/search?q={s}\nmodcloth\tModCloth\twww.modcloth.com/shop/search?keyword={s}\nmofakult\tMofakult\twww.mofakult.ch/catalogsearch/result/?q={s}\nmojposao\tMojPosao\twww.moj-posao.net/Pretraga-Poslova/?keyword={s}&area=&category=\nmovieweb\tMovie Web\twww.movieweb.com/search?search={s}\nmrporter\tMr. Porter\twww.mrporter.com/mens/search?keywords={s}\nmsammler\tMusik-Sammler\twww.musik-sammler.de/search/{s}/\nmsdotnet\t.NET Docs\tdocs.microsoft.com/en-us/search/index?search={s}&scope=.NET\nmsupdate\tMicrosoft Update Catalog\twww.catalog.update.microsoft.com/Search.aspx?q={s}\nmtforums\tMinetest Forums\tforum.minetest.net/search.php?keywords={s}\nmugshots\tMugshots.com\tmugshots.com/search.html?q={s}\nmungfali\tMungfali\tmungfali.com/explore.php?q={s}\nmuralpsi\tMural psicologia\tmuralpsicologia.com.br/eventos/pesquisa?s={s}\nmusicmap\tmusic-map\twww.music-map.com/{s}\nmuylinux\tMuyLinux\twww.muylinux.com/?s={s}\nnakedsec\tNaked Security (by Sophos)\tnakedsecurity.sophos.com/?s={s}\nnautilus\tNautil.us\tnautil.us/search/{s}\nndeutsch\tNeues Deutschland\twww.neues-deutschland.de/suche/index.php?and={s}&s0_d=00&s0_m=00&s0_y=0000&s1_d=00&s1_m=00&s1_y=0000&modus=2&sort=1&searchfields[]=0&searchfields[]=1&searchfields[]=2&searchfields[]=3&searchfields[]=4&display=1&search=Suchen\nnetbible\tnetbible\tnetbible.org/bible/search?q={s}\nnetcraft\tNetcraft\ttoolbar.netcraft.com/site_report?url={s}\nnetolink\tNetolink\tnetolink.com/?s={s}\nnetonnet\tNetOnNet\twww.netonnet.no/Search?query={s}\nnewhomes\tNew Home Source\twww.newhomesource.com/locationhandler?searchtext={s}\nnewstapa\tNewstapa\tnewstapa.org/?s={s}\nnewsweek\tNewsweek\twww.newsweek.com/search/site/{s}\nnexpress\tNExpress Catalog\tcatalog.nexpresslibrary.org/cgi-bin/koha/opac-search.pl?q={s}\nngramsde\tGoogle Ngram Viewer (German)\tbooks.google.com/ngrams/graph?content={s}&year_start=1800&year_end=2000&corpus=20&smoothing=3\nnicegear\tnicegear\tnicegear.co.nz/search/?q={s}\nnightbot\tNightbot Commands\tnightbot.tv/t/{s}/commands\nnintendo\tNintendo\twww.nintendo.com/search/#category=all&page=1&query={s}\nnixcraft\tNix Craft\twww.cyberciti.biz/faq/?s={s}\nnjuskalo\tNjuskalo.hr\twww.njuskalo.hr/?ctl=search_ads&keywords={s}\nnlverbix\tVerbix (Dutch)\twww.verbix.com/webverbix/go.php?D1=24&T1={s}\nnoverbix\tVerbix (Norwegian)\twww.verbix.com/webverbix/go.php?D1=25&T1={s}\nnsissues\tNSIndex\tnsindex.net/w/index.php?search={s}\nnullbyte\tNull Byte\tnull-byte.wonderhowto.com/search/{s}\nnumerama\tNumerama\twww.numerama.com/magazine/recherche/1/{s}/date\nnusearch\tNUsearch\tnusearch.nottingham.ac.uk/primo_library/libweb/action/search.do?dscnt=0&scp.scps=scope:(UNUK),scope:(unuk_pda_ebl)&frbg=&tab=default_tab&dstmp=1430162925299&srt=rank&ct=search&mode=Basic&dum=true&indx=1&tb=t&vl(freeText0)={s}&fn=search&vid=UNUK\nobspydev\tObspy documentation of development version\tdocs.obspy.org/master/search.html?q={s}\noeticket\toeticket\twww.oeticket.com/Tickets.html?affiliate=EOE&fun=search&fuzzy=yes&doc=search&action=grouped&inline=false&suchbegriff={s}\noglasnik\tOglasnik\twww.oglasnik.hr/search?q={s}&category_id=\nohmygear\tOhMyGear\tohmygear.net/en/search/{s}\nokcaller\tokcaller.com\twww.okcaller.com/detail.php?number={s}\nolibtext\tOpen Library (Full Text Search)\topenlibrary.org/search/inside?q={s}\nolivetti\tDizionario Italiano Olivetti\twww.dizionario-italiano.it/dizionario-italiano.php?parola={s}\nondarock\tOndaRock\twww.ondarock.it/websearch.php?q={s}\nonedrive\tOneDrive\tonedrive.live.com/#qt=search&q={s}\nonelookr\tOneLook Reverse\tonelook.com/?w=*&loc=revfp2&clue={s}\nonepiece\tOne Piece Wiki\tonepiece.wikia.com/wiki/Special:Search?search={s}\nonzetaal\tGenootschap Onze Taal\tonzetaal.nl/zoekresultaten/?q={s}\nopencomp\tOpenCompanies\twww.opencompanies.nl/zoekresultaten?q={s}\nopenings\tOpenings.moe\topenings.moe/list/?s={s}\nopenparl\topenparliament.ca\topenparliament.ca/search/?q={s}\nopenrent\tOpenRent\twww.openrent.co.uk/properties-to-rent/{s}\nopenrice\tOpenRice\twww.openrice.com/zh/hongkong/restaurant/sr1.htm?tc=sr1quick&s=1&region=0&inputstrwhat={s}&inputstrwhere=\nopenstax\tOpenStax\tcnx.org/search?q={s}\noperaext\tOpera Extensions\taddons.opera.com/addons/extensions/?query={s}&order=new&top=0\nordbogen\tOrdbogen\twww.ordbogen.com/opslag.php?word={s}&dict=auto\noriantnu\tOria NTNU\tbibsys-almaprimo.hosted.exlibrisgroup.com/primo-explore/search?query=any,contains,{s}&tab=default_tab&search_scope=default_scope&vid=NTNU_UB&lang=no_NO&offset=0\nostadium\tOStadium\tostadium.com/search?q={s}\nosxdaily\tOsxdaily\tosxdaily.com/gsearch/?q={s}\noutclock\tForum Outclock\twww.outclock.org/index.php?searchword={s}&searchphrase=all&Itemid=548&option=com_search\noutletpc\tOutlet PC\twww.outlet-pc.es/?q={s}:\nowmaster\tOverWatchMaster\tmasteroverwatch.com/search/{s}\npaloalto\tPalo Alto Networks Documentation\twww.paloaltonetworks.com/documentation/document-search.html?q={s}\npanideas\tThe Ideas Kitchen\twww.theideaskitchen.co.uk/search/-{s}\npasetrad\tPasetrad\twww.pasetrad.com/search-engine.html?#gsc.tab=0&gsc.q={s}&gsc.sort==\npassmark\tpassmark.com\twww.passmark.com/search/zoomsearch.php?zoom_query={s}&search=Search\npastebin\tpastebin\tpastebin.com/search?q={s}\npayscale\tPayscale\twww.payscale.com/rcsearch.aspx?category=&str={s}&CountryName=United+States&SourceId=/research/US/Country=United_States/Salary\npdict.cc\tPocket dict.cc\tpocket.dict.cc/?s={s}\npdqtopen\tProQuest Dissertations & Theses Open\tpqdtopen.proquest.com/results.html?QryTxt={s}\npedigree\tPedigree Database\twww.pedigreedatabase.com/search.html?q={s}\npeppernl\tPepper NL\tnl.pepper.com/search?q={s}\npetitweb\tPetit Web\twww.petitweb.fr/?s={s}\npetsmart\tPetSmart\twww.petsmart.com/search/?q={s}\npfonline\tPathfinders Online\twww.pathfindersonline.org/component/search/?searchword={s}&ordering=newest&searchphrase=all\nphoronix\tPhoronix\twww.phoronix.com/scan.php?page=search&q={s}\nphotopin\tPhotoPin\tphotopin.com/search/{s}\npicolisp\tpicolisp.com\tpicolisp.com/wiki/?home&*Search={s}\nplanplus\tDigitalna mapa Srbije\twww.planplus.rs/#!pretraga/{s}\nplayasia\tPlay-asia\twww.play-asia.com/paOS-19-71-99-15-{s}.html\nplayterm\tPlayTerm\twww.playterm.org/s/?tags={s}\npleiades\tPleiades\tpleiades.stoa.org/search?SearchableText={s}&portal_type=Place&submit=Search\npodcloud\tpodCloud\tpodcloud.fr/search?q={s}\npolitico\tPolitico\twww.politico.com/search?q={s}\npomagalo\tpomagalo.com\tsearch.pomagalo.com/?keywords_id=&keywords={s}\nponsdepl\tPons German-Polish\ten.pons.com/translate?q={s}&l=depl&in=&lf=de\nponsderu\tPONS Deutsch-Russisch\ten.pons.com/translate?q={s}&l=deru&in=&lf=de&cid=\nponsensl\tPons en->sl\ten.pons.com/translate?q={s}&l=ensl&in=en&lf=en\nponsplen\tPons PL-EN\ten.pons.com/translate?q={s}&l=enpl&in=&lf=en\nportal12\tportal12.bg\tportal12.bg/search?q={s}\npostnord\tPostnord\twww.postnord.no/minside/SOPS/{s}\npragprog\tThe Pragmatic Bookshelf\tpragprog.com/search?q={s}\npreloved\tPreloved\tpreloved.com/?q={s}\npricerun\tPricerunner\twww.pricerunner.dk/results?q={s}\nprimrose\tPrimrose\twww.primrose.co.uk/search.mvc?search_term={s}\nprogress\tProgress\tknowledgebase.progress.com/pkb_Home?q={s}\nprogrock progarchives\tProg Archives\twww.progarchives.com/google-search-results.asp?q={s}\npromobit\tPromobit\twww.promobit.com.br/buscar?q={s}\npsprices\tPSPrices\tpsprices.com/search/?q={s}\npubgwiki\tPLAYERUNKNOWN'S BATTLEGROUNDS Wiki\tpubg.wiki.gg/index.php?search={s}\npuredata\tPure Data\tpuredata.info/search?SearchableText={s}\npython26\tPython2.6 Docs\tdocs.python.org/2.6/search.html?q={s}&check_keywords=yes&area=default\npython27\tPython2.7 Docs\tdocs.python.org/2.7/search.html?q={s}&check_keywords=yes&area=default\npython30\tPython3.0 Docs\tdocs.python.org/3.0/search.html?q={s}&check_keywords=yes&area=default\npython31\tPython3.1 Docs\tdocs.python.org/3.1/search.html?q={s}&check_keywords=yes&area=default\npython32\tPython3.2 Docs\tdocs.python.org/3.2/search.html?q={s}&check_keywords=yes&area=default\nqrdecode\tZXing QR decode\tzxing.org/w/decode?u={s}\nraamattu\tKoivuniemen Raamattuhaku\twww.koivuniemi.com/raamattuhaku?tila=pikahaku&hakuehto={s}\nraiderio\tRaider.io\traider.io/search?type=character&name[0][contains]={s}\nrakuteng\tRakuten Global Market\tglobal.rakuten.com/en/search/?k={s}\nratgeber\tTopRatgeber24\twww.topratgeber24.de/suche?s={s}\nrazzball\tRazzball\trazzball.com/index.php?s={s}\nreactome\tReactome\treactome.org/content/query?q={s}\nreckless\tReckless Records\twww.reckless.com/index.php?keywords={s}&format=&cond=&store=&is_search=true&srch=Search\nredpanda roterpanda\tRed Pandazine\tredpandazine.com/?s={s}\nreelgood\tReelgood\treelgood.com/search?q={s}\nregexper\tRegexper\tregexper.com/#{s}\nreichelt\tReichelt\tsecure.reichelt.de/?ACTION=446;SEARCH={s}\nreleases\tReleases\twww.releases.com/search?q={s}\nrepeater\tRepeater Book\twww.repeaterbook.com/repeaters/keyword.php?func=result&keyword={s}\nrepology\tRepology\trepology.org/projects/?search={s}\nrevolico\tRevolico\twww.revolico.com/search.html?q={s}\nrevzilla\tRevZilla\twww.revzilla.com/search?query={s}&commit=Search\nrightnow\tRightnow Media\twww.rightnowmedia.org/Search?q={s}\nrijnmond\trijnmond.nl\twww.rijnmond.nl/zoeken?query={s}\nrknastro\tRKN Astrology vastu\trknastrovastu.com/?s={s}\nrobloxgr\tRoblox Communities\twww.roblox.com/search/communities?keyword={s}\nrockauto\tRockAuto\twww.rockauto.com/en/partsearch/?partnum={s}\nrokomari\trokomari.com\trokomari.com/search?term={s}\nroll205e\tRoll20 DnD 5e Compendium\troll20.net/compendium/dnd5e/searchbook/?terms={s}\nrti51cpp\tRTI DDS 5.1 C++ API Search\tcommunity.rti.com/rti-doc/510/ndds.5.1.0/doc/html/api_cpp/search.php?query={s}\nrti523um\tRTI Connext-DDS 5.2.3 User Manual\tcommunity.rti.com/static/documentation/connext-dds/5.2.3/doc/manuals/connext_dds/html_files/RTI_ConnextDDS_CoreLibraries_UsersManual/index.htm#search-{s}\nrubydocs\tRubyDocs\trubydocs.org/d/ruby-latest/?q={s}\nrubylane\tRuby Lane\twww.rubylane.com/search?q={s}\nrustlabs\tRustlabs\trustlabs.com/search={s}\nrutronik\tRutronik\twww.rutronik24.com/search-result/qs:{s}\nrvrental\tEl Monte RV Rentals\twww.elmonterv.com/search/?q={s}\nrymgenre\tRate Your Music genre search\trateyourmusic.com/search?searchtype=g&searchterm={s}\nsamsclub\tSam's Club\twww.samsclub.com/sams/search/searchResults.jsp?searchTerm={s}&searchCategoryId=all\nsandiego\tSan Diego - The Official Travel Resource for the San Diego Region\twww.sandiego.org/search/site.aspx?q={s}\nsanskrit\tSpoken Sanskrit Dictionary\tspokensanskrit.de/index.php?tinput={s}\nsapblogs\tSAP Community Blogs\tblogs.sap.com/?s={s}\nsapnotes\tSAP Notes\tlaunchpad.support.sap.com/#/solutions/notes/?q={s}\nsapphire\tSapphire\tforums.sapphirecommunity.com/search.php?keywords={s}&terms=all&author=&fid[]=4&fid[]=6&sc=1&sf=all&sr=posts&sk=t&sd=d&st=0&ch=800&t=0&submit=Search\nsaptable saptables\tTCodeSearch Tables\twww.tcodesearch.com/sap-tables/detail?id={s}\nsaucenao\tSauceNAO\tsaucenao.com/search.php?db=999&url={s}\nsavannah\tSavannah\tsavannah.gnu.org/search/?type_of_search=soft&words={s}\nscalaapi\tScala Standard Library\twww.scala-lang.org/api/current/index.html?search={s}\nscoop-it\tScoop.it\twww.scoop.it/search?q={s}\nscope.dk\tscope.dk\twww.scope.dk/sogning?sog={s}\nscrabble\tScrabble Word Solver\twww.scrabblewordsolver.com/word-checker/{s}/\nscrewfix\tScrewfix\twww.screwfix.com/search?search={s}\nseamless\tSeamless\twww.seamless.com/search?queryText={s}\nsearchch\tsearch.ch\twww.search.ch/?q={s}&search=Suchen\nseatgeek\tSeatGeek\tseatgeek.com/search/?search={s}\nsecedgar\tSEC Edgar\twww.sec.gov/cgi-bin/browse-edgar?CIK={s}&owner=exclude&action=getcompany\nseclists\tSecLists.org\tinsecure.org/search.html?q={s}\nselfhtml\tSELFHTML\tde.selfhtml.org/navigation/suche/index.htm?Suchanfrage={s}\nsentence\tYour Dictionary\tsentence.yourdictionary.com/{s}\nseriebox\tSeriebox\twww.seriebox.com/search.php?txt={s}&submit=OK\nserver24\tservershop24\twww.servershop24.de/?ActionCall=WebActionArticleSearch&BranchId=0&multishop_id=0&customer_class=9&lang=de&Params[SearchParam]={s}\nshironet\tShironet\tshironet.mako.co.il/search?q={s}\nshirtoid\tShirtoid\tshirtoid.com/search/{s}\nshitcore\tshitcore.org\tshitcore.org/search.php?keywords={s}\nshopcade\tShopcade\twww.shopcade.com/search?query={s}\nshopeeph\tShopee\tshopee.ph/search?keyword={s}\nsimpsons\tSimpsons Wikia\tsimpsons.wikia.com/wiki/Special:Search?search={s}\nsinonimi\tSinonimi Master\tluirig.altervista.org/sinonimi/hypertext/ricerca.php?title={s}\nsitusali\tSitus Ali\tsitusali.com/?s={s}&submit=Search\nskeptoid\tSkeptoid\tskeptoid.com/search.php?q={s}\nskindeep\tSkin Deep Cosmetics Database\twww.ewg.org/skindeep/search.php?query={s}\nskystore\tSky Store\twww.skystore.com/search?q={s}\nslackdoc\tSlackware Documentation Project\tdocs.slackware.com/start?do=search&id={s}&fulltext=Search\nslackpkg\tSlackware Package Browser\tpackages.slackware.com/?search={s}\nsmartcat\tSmartcat\trug.on.worldcat.org/search?databaseList=&queryString={s}\nsmention\tSocial Mention\tsocialmention.com/search?q={s}\nsmogonbw\tStrategy Pokedex Black and White Smogon\twww.smogon.com/dex/bw/pokemon/{s}\nsmogondp\tStrategy Pokedex Diamond Perl Smogon\twww.smogon.com/dex/dp/pokemon/{s}\nsmogongs\tStrategy Pokedex Gold Silver Smogon\twww.smogon.com/dex/gs/pokemon/{s}\nsmogonrb\tStrategy Pokedex Re Blue Smogon\twww.smogon.com/dex/rb/pokemon/{s}\nsmogonsm\tSmogon\twww.smogon.com/dex/sm/pokemon/{s}/\nsmogonxy\tSmogon X/Y strategydex\twww.smogon.com/dex/xy/pokemon/{s}\nsnapdeal\tSnapdeal\twww.snapdeal.com/search?keyword={s}\nson2teuf\tSon2Teuf\tson2teuf.org/search/category_sort/Page-1?searchphrase=any&searchword={s}&view=search\nsonglink\tSonglink/Odesli\todesli.co/?q={s}\nsongtext\tSongtexte.com\twww.songtexte.com/search?q={s}&c=all\nsophoskb sophoscom\tSophos Community\tcommunity.sophos.com/search?q={s}\nsorocaba\tPrefeitura de Sorocaba\twww.sorocaba.sp.gov.br/pesquisar/?q={s}\nsoscrapy\tStack Overflow\tstackoverflow.com/search?q={s}[scrapy]\nsparkfun\tSparkFun\twww.sparkfun.com/search/results?term={s}\nspattern subtlepatterns\tSubtle Patterns\tsubtlepatterns.com/?q={s}\nspeakers\tSpeakers Associates\twww.speakersassociates.com/search?search_api_views_fulltext={s}\nspeedrun\tSpeedrun.com\tspeedrun.com/{s}\nsphereon\tSphereon\tsphereon.com/?s={s}\nsplatoon\tInkpedia\tsplatoonwiki.org/w/index.php?search={s}\nspriters spritersresource\tThe Spriters Resource\twww.spriters-resource.com/search/?q={s}\nsquidmag\tSquid Mag\tsquidmag.ink/?s={s}\nsrcforge sourceforge\tSourceForge\tsourceforge.net/directory/?q={s}\nstackage\tHoogle at Stackage\twww.stackage.org/lts/hoogle?q={s}\nstargate\tStargate Wiki\tstargate.wikia.com/wiki/Special:Search?query={s}\nstarmade\tOfficial StarMade Wiki\tstarmadepedia.net/index.php?title=Special:Search&search={s}&go=Go\nstartech startechus\tStartech\twww.startech.com/en-us/search?search_term={s}\nstatista\tStatista\twww.statista.com/search/?q={s}\nstdebook\tStandard Ebooks\tstandardebooks.org/ebooks/?query={s}\nsteamrep\tSteamRep\tsteamrep.com/?q={s}\nsteamspy\tSteamSpy\tsteamspy.com/search.php?s={s}\nstickpng\tStickPNG\twww.stickpng.com/search?q={s}\nsublevel\tSublevel\tsublevel.net/search/?q={s}\nsubstack\tSubstack\tsubstack.com/search/{s}\nsuntimes\tSunTimes\tchicago.suntimes.com/?s={s}\nswarajya\tSwarajya\tswarajyamag.com/search?q={s}\nswissbib\tswissbib\twww.swissbib.ch/Search/Results?lookfor={s}&type=AllFields\nsymantec\tSymantec\twww.symantec.com/search?hiddenq=Pedroerkul&q={s}&searchJson={\"filter\":[],\"startPage\":1,\"start\":0,\"sort\":\"score\"}\nsynoniem synoniemen\tSynoniemen.net\tsynoniemen.net/index.php?zoekterm={s}\nsystemet systembolaget\tSystembolaget\twww.systembolaget.se/sortiment/?q={s}\ntakealot\ttakealot.com\twww.takealot.com/all/?qsearch={s}\ntapestry\tApache Tapestry\ttapestry.apache.org/search.html?q={s}\ntapology\tTapology\twww.tapology.com/search?term={s}\ntastekid\tTasteKid\twww.tastekid.com/like/{s}\ntbaddons\tAdd-ons for Thunderbird\taddons.thunderbird.net/en-US/thunderbird/search/?q={s}\ntbbtwiki\tThe Big Bang Theory Wiki\tbigbangtheory.wikia.com/wiki/Special:Search?search={s}&fulltext=Search&ns0=1&ns14=1#\ntdcanada\tTD Canada Trust\twww.tdcanadatrust.com/search/index.jsp?query={s}&language=en&site=td_tdct_tdcb_en\ntechdirt\tTechDirt\twww.techdirt.com/search.php?site=&q={s}\ntechinfo\tTech info easy\ttechinfoeasy.blogspot.com/search?q={s}\ntechspot\tTechspot\twww.techspot.com/search/?q={s}\ntechtudo\tTechTudo\twww.techtudo.com.br/busca/?q={s}\ntechvorm\tTechVorm\ttechvorm.com/?s={s}\ntecmundo\tTecmundo\twww.tecmundo.com.br/busca?q={s}\ntekstowo\tTekstowo\twww.tekstowo.pl/szukaj,{s}.html\ntelefang\tWikifang\twiki.telefang.net/index.php?search={s}\ntelegram\tTelegram.hr\twww.telegram.hr/?s={s}\ntematimi\tTematimi\twww.tematimi.com/ara&search={s}\nteradata\tTeradata\twww.teradata.com/Search?SearchText={s}\ntermania\tTermania\twww.termania.net/iskanje?query={s}&SearchIn=All\nterraria\tOfficial Terraria Wiki\tterraria.wiki.gg/index.php?search={s}\ntfdlegal\tThe Free Dictionary (Legal Dictionary)\tlegal-dictionary.thefreedictionary.com/{s}\ntheblaze\tTheBlaze\twww.theblaze.com/search/?q={s}\nthebrick\tThe Brick\twww.thebrick.com/pages/search-results?limit=48&q={s}\nthefella\tTheFella\tthefella.com/search?q={s}\nthegreat\tGreatness Reinvented\twww.thegreat.uk/?s={s}\nthislife\tThis American Life\twww.thisamericanlife.org/archive?keyword={s}\nthousand\tThousand-Sunny.org\twww.thousand-sunny.org/?s={s}\ntimezone\tTime and Date (time zone)\twww.timeanddate.com/time/zones/{s}\ntinglesa\tTienda Inglesa Uy\twww.tiendainglesa.com.uy/busqueda?0,0,{s},0\ntinhouse\tTin House\twww.tinhouse.com/blog/search_results?q={s}\ntipranks\tTip Ranks\twww.tipranks.com/stocks/{s}\ntjournal\tTJ\ttjournal.ru/search/{s}\ntokmanni\tTokmanni\twww.tokmanni.fi/catalogsearch/result/?q={s}\ntookapic\ttookapic\tstock.tookapic.com/search?q={s}\ntopachat\tTopachat\twww.topachat.com/pages/recherche.php?mc={s}\ntoswikia\tTower of Saviors Wikia\ttowerofsaviors.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\ntotalcmd\tTotalCmd.Net\twww.totalcmd.net/search.php?s={s}\ntraining\tTraining Industry\ttrainingindustry.com/?s={s}\ntreccani\ttreccani\twww.treccani.it/vocabolario/tag/{s}\ntrictrac\tTric Trac\twww.trictrac.net/recherche?query={s}\ntripwire\tTripwire The State of Security\twww.tripwire.com/state-of-security?s={s}\ntrisquel\tTrisquel\ttrisquel.info/en/search/node/{s}\ntumbview\tTumbview\ttumbview.com/{s}/grid/\ntunearch\tTune Arch: The Traditional Tune Archive\ttunearch.org/w/index.php?search={s}\ntutanota\tTutanota Mail\tmail.tutanota.com/search/mail/LSWThzP--3-1?query={s}\ntutsplus\tEnvato Tuts+\ttutsplus.com/tutorials/search?utf8=%E2%9C%93&search[topic]=&search[terms]={s}&button=\ntweakers\ttweakers.net\ttweakers.net/nieuws/zoeken/?keyword={s}\nubiquiti\tUbiquiti Forums\tcommunity.ubnt.com/t5/forums/searchpage/tab/message?q={s}\nubuntufr\tubuntu-fr\twww.google.fr/search?q={s}+site:ubuntu-fr.org&gws_rd=ssl\nunisalib\tUniSA Library Catalogue\tfind.library.unisa.edu.au/discovery/search?query=any,contains,{s}&tab=LIBCOLL&search_scope=MyInst_and_CI&vid=61USOUTHAUS_INST:UNISA&offset=0\nunityans\tUnity3D answers\tunity3d.com/search?refinement=answers&gq={s}\nunityast\tUnity asset store\twww.assetstore.unity3d.com/en/#!/search/page=1/sortby=relevance/query={s}\nunseen64\tUnseen64\twww.unseen64.net/?s={s}\nunspider\tUN-SPIDER Knowledge Portal\twww.un-spider.org/search/apachesolr_search/{s}\nuptodown\tUptodown\ten.uptodown.com/android/search?query={s}\nurlquery\tUrlquery\turlquery.net/search.php?q={s}&type=string&max=50\nusatoday\tUSA Today\twww.usatoday.com/search/{s}/\nutoronto\tUniversity of Toronto\tfind.utoronto.ca/search?proxystylesheet=default_frontend&q={s}\nuvafaulk\tFaulkner at Virginia\tfaulkner.lib.virginia.edu/results?type=transcription&q={s}\nvagalume\tVagalume\twww.vagalume.com.br/search.php?q={s}\nvanguard\tVanguard\twww.vanguardinvestments.com.au/retail/mvc/searchresults.htm?https://www.vanguardinvestments.com.au/retail/mvc/searchresults.htm=&searchtext={s}\nvapetime\tVapetime EC\twww.vapetime-ec.com/?s={s}\nvecteezy\tVecteezy\twww.vecteezy.com/free-vector/{s}\nverbixes\tVerbix Spanish\twww.verbix.com/webverbix/Spanish/{s}.html\nverbixpt\tVerbix (pt)\twww.verbix.com/webverbix/Portuguese/{s}.html\nverisure\tVerisure\twww.verisure.se/hidden/search-results.html?query={s}\nverkoper\tControleer verkopergegevens Politie\twww.politie.nl/zoek?query={s}\nvertalen\tvertalen.nu\twww.vertalen.nu/vertaal?van=nl&naar=en&vertaal={s}\nvidangel\tVidAngel\twww.vidangel.com/?s={s}\nvikipedi\tVikipedi (Turkish Wikipedia)\ttr.wikipedia.org/wiki/Special:Search?search={s}\nviveport\tViveport\twww.viveport.com/list/desktop?keyword={s}\nvocaloid\tVocaloid Wiki\tvocaloid.wikia.com/wiki/Special:Search?search={s}\nvodafone\tVodafone\twww.vodafone.com/content/index/search.html?search-query={s}\nvoiddocs\tVoid Linux Handbook\tdocs.voidlinux.org/?search={s}\nvtdomain\tVirusTotal Domain\twww.virustotal.com/gui/domain/{s}\nwacotrib\tWaco Tribune-Herald\twww.wacotrib.com/search/?sd=desc&l=25&s=start_time&f=html&t=article,video,youtube,collection&app=editorial&nsa=eedition&q={s}\nwaitrose\tWaitrose\twww.waitrose.com/ecom/shop/search?searchTerm={s}\nwallapop\tWallapop\tes.wallapop.com/search?keywords={s}\nwatchkin\tWatchkin\twatchkin.com/search.php?q={s}\nwebbkoll\tWebbkoll\twebbkoll.dataskydd.net/en/results?url={s}\nwebnovel\tWebnovel\twww.webnovel.com/search?keywords={s}\nwebstats\twebstatsdomain\twww.webstatsdomain.com/?q={s}\nwebsters\tOnline Dictionary and Translations\twww.webster-dictionary.org/definition/{s}\nwebstore\tWebstore\twww.webstore.com/search.php?option=basic_search&basic_search={s}&form_basic_search=Search\nwebxicon\twebxicon\twebxicon.org/search.php?q={s}\nweltbild\twww.weltbild.de\twww.weltbild.de/suche?q={s}\nwetterde\twetter.de\twww.wetter.de/suche.html?search={s}\nwhatruns\twhatruns\twww.whatruns.com/website/{s}\nwhiskyde\twhisky DE\twww.whisky.de/shop/index.php?&cl=search&searchparam={s}\nwikiarms\tWikiArms\twww.wikiarms.com/guns?q={s}\nwikichip\tWikiChip\ten.wikichip.org/w/index.php?search={s}\nwikicook\tWiki Cookbook\ten.wikibooks.org/wiki/Special:Search?search={s}&prefix=Cookbook:&fulltext=Search+Cookbook&fulltext=Search\nwikimoon\tWikiMoon\twikimoon.org/index.php?search={s}\nwisepick\tThe Minds Journal\tthemindsjournal.com/?s={s}\nwonkette\tWonkette\twww.wonkette.com/search/?q={s}\nwordinfo\tWord Information\twordinfo.info/results?searchString={s}\nwordlift\tWordLift\twordlift.io/blog/en/?s={s}\nworldcat\tWorldCat.org\twww.worldcat.org/search?qt=worldcat_org_all&q={s}\nwowpedia\tWowpedia\twww.wowpedia.org/index.php?title=Special:Search&search={s}\nwpthemes\tWordPress.org Themes\twordpress.org/extend/themes/search.php?q={s}\nwresconj wrspconj\tWordReference (esconj)\twww.wordreference.com/conj/ESverbs.aspx?v={s}\nwritconj\tWordReference Italian Conjugator\twww.wordreference.com/conj/ItVerbs.aspx?v={s}\nwtsbooks\tWestminster Bookstore\twww.wtsbooks.com/index/page/search?FullText={s}\nxpresate\tXpresate\txpresate.com.mx/busqueda.php?search={s}\nyanswers\tYahoo! Answers\tanswers.yahoo.com/search/search_result;_ylt=AnPnri0ekBBFsWt64sNbHmvj1KIX;_ylv=3?p={s}&submit-go=Search+Y!+Answers\nyellowlu\tYellow.lu\twww.yellow.lu/en/yellow-pages/search?location=&query={s}&sort_by=relevance\nyellownz\tYellow NZ\tyellow.co.nz/yellow+pages/{s}/New+Zealand\nylilauta\tylilauta.org\tylilauta.org/{s}\nyogscast\tYogscast Wiki\tyogscast.wikia.com/wiki/index.php?search={s}&fulltext=Search\nyouglish\tYouGlish\tyouglish.com/search/{s}/us\nyugiohdb\tYu-Gi-Oh! Card Database\twww.db.yugioh-card.com/yugiohdb/card_search.action?ope=1&sess=1&keyword={s}&stype=1&ctype=&starfr=&starto=&atkfr=&atkto=&deffr=&defto=&othercon=1\nzaragoza\tAyuntamiento de Zaragoza\twww.zaragoza.es/ciudad/servicios/buscar_Web?q={s}\nzerochan\tZerochan\twww.zerochan.net/search?q={s}\nzetawiki\tzetawiki\tzetawiki.com/w/index.php?search={s}\n1001fonts\t1001 Fonts\twww.1001fonts.com/search.html?search={s}&x=0&y=0\n101domain\t101domain\twww.101domain.com/domain-availability-search.htm?q={s}\n11freunde\t11 Freunde\twww.11freunde.de/search/gss/{s}\n4chsearch\t4chansearch\t4chansearch.com/?q={s}\n4x4direct\t4x4 Direct\twww.4x4direct.co.za/search?controller=search&orderby=position&orderway=desc&search_query={s}&submit_search=\naamulehti\tAamulehti\tduckduckgo.com/?sites=www.aamulehti.fi&kh=1&q={s}&ia=web\nacurazine\tAcuraZine\tacurazine.com/forums/search.php?do=showgcs&query={s}\nadaderana\tAdaDerana\tadaderana.lk/search_results.php?mode=1&show=1&query={s}\naddicting addicting-games\tAddicting Games\twww.addictinggames.com/search/games.jsp?gameKeyword={s}\nadminwiki\tAdminWiki\twww.adminwiki.fr/start?do=search&id={s}\naftership\tAftership\ttrack.aftership.com/{s}\naftvhacks\taftvhacks\taftvhacks.de/?s={s}\naifriends\tAikatsu Friends Wikia\taikatsu-friends.wikia.com/wiki/Special:Search?query={s}\nairforums\tAirforums\tairforums.com/?={s}:\nairframes\tAircraft Registration Database Lookup\twww.airframes.org/reg/{s}\nairliners\tAirliners.net\twww.airliners.net/search?keywords={s}\nairsoftdb\tAirsoftdb\twww.airsoftdb.com/search/?q={s}\naktuality\tAktuality\twww.aktuality.sk/vyhladavanie/?q={s}\nalipaczka\tAliPaczka\talipaczka.pl/?track={s}\nallabolag\tAlla Bolag\twww.allabolag.se/what/{s}\nallbibles\tOnline Parallel Bible\tbiblez.com/search.php?q={s}\nalmaanyfa\tAlmaany persian\twww.almaany.com/ar/dict/ar-fa/{s}/\nalternate\tAlternate\twww.alternate.de/html/search.html?searchCriteria={s}\nalvanista\tAlvanista\talvanista.com/search?s={s}\nanandtech\tAnandtech\tanandtech.com/SearchResults?q={s}\nangelajey\tAngela Jey\twww.angelajey.com/index.php?route=product/search&search={s}\nangellist\tAngelList\tangel.co/search?q={s}\nangularjs\tAngular JS (1.0) documentation\tdocs.angularjs.org/?as_q={s}\nanisearch\taniSearch\twww.anisearch.com/search?q={s}\napcentral\tAP Central College Board\tapstudent.collegeboard.org/search?searchq={s}&searchType=aps_site&tp=aps_site\nappengine\tApp Engine Docs\tcode.google.com/query/#p=appengine&q={s}\nappsliced\tApp Sliced\tappsliced.co/apps?search={s}\naptbrowse\tApt-Browse\twww.apt-browse.org/search/?query={s}\narcgisres\tArcGIS Resource Center\tresources.arcgis.com/content/search-result?searchKeyWord={s}\narchdaily\tArchDaily\twww.archdaily.com/search/all?q={s}\narchiplus\tArchipel plus\tunivtoulouse.summon.serialssolutions.com/search?s.q={s}\narchivetv\tInternet Archive TV News\tarchive.org/details/tv?q={s}\narchlinux archforums\tArch Linux Forums\tbbs.archlinux.org/search.php?action=search&keywords={s}&author=&search_in=0&sort_by=0&sort_dir=DESC&show_as=topics&search=Submit\nasianwiki\tAsianWiki\tasianwiki.com/index.php?title=Special:Search&search={s}&fulltext=Search\naskfedora\tAsk Fedora\task.fedoraproject.org/en/questions/scope:all/sort:activity-desc/page:1/query:{s}/\naskreddit\t/r/AskReddit\twww.reddit.com/r/AskReddit/search?q={s}&restrict_sr=on&sort=relevance&t=all\naudiblede audible.de\tAudible.de\twww.audible.de/search?advsearchKeywords={s}\naudibleuk\tAudible UK\twww.audible.co.uk/search/?advsearchKeywords={s}&filterby=field-keywords&x=0&y=0\nbabylonee\tBabylon Translator <en-es>\ttraductor.babylon-software.com/ingles/a-espanol/{s}\nbackloggd\tBackloggd\tbackloggd.com/search/games/{s}\nbakatsuki\tBaka-Tsuki\twww.baka-tsuki.org/project/index.php?search={s}\nbancodata\tBanco Data\tbancodata.com.br/busca/?i={s}\nbarnivore\tBarnivore\twww.barnivore.com/search?keyword={s}\nbartender\tWebtender\twww.webtender.com/cgi-bin/search?name={s}&show=15&verbose=on\nbasenotes\tBasenotes\twww.basenotes.net/fragrancedirectory/?search={s}\nbattledex\tPokemon Go Hub Battledex\tpokemongohub.net/?s={s}\nbattlenet\tBattle.Net\teu.battle.net/en/search?q={s}\nbeautymnl\tBeauty MNL\tbeautymnl.com/search?utf8=%E2%9C%93&q={s}\nbelsimpel\tBelsimpel\twww.belsimpel.nl/zoeken?s={s}\nberekenen\tBerekenHet\twww.berekenhet.nl/zoeken.html?q={s}\nberufenet\tBERUFENET - Berufsinformationen einfach finden\tberufenet.arbeitsagentur.de/berufenet/faces/index?path=null/suchergebnisse&such={s}\nbestprice\tBestPrice\twww.bestprice.gr/search?q={s}\nbibliotek\tBibliotek.dk\tbibliotek.dk/search/work/{s}\nbibsonomy\tBibSonomy\twww.bibsonomy.org/search/{s}\nbigbasket\tBigBasket\tbigbasket.com/ps/?q={s}\nbigfuture\tBigFuture\tbigfuture.collegeboard.org/sitesearch?searchType=bf_site&tp=bf&q={s}\nbilpriser\tBilpriser\twww.bilpriser.se/bilvardering?regnr={s}\nblablacar\tBlaBlaCar\twww.blablacar.fr/trajets/vers-{s}\nblackbook blackbookmag\tBlackBook\twww.blackbookmag.com/search/articles#keywords:{s}\nblacklist spamcheck\tMXToolbox (blacklist)\tmxtoolbox.com/SuperTool.aspx?action=blacklist:{s}&run=toolpage\nblindekuh\tBlindekuh.de\twww.blinde-kuh.de/bksearch.cgi?input=bksearchbox+start&query={s}\nblueapron\tBlue Apron\tblueapron.com/?q={s}\nbluelight\tBluelight\tcse.google.com/cse?cx=009513296995230692334:6ksgwcos37i&q={s}\nboulanger\tBoulanger\twww.boulanger.com/resultats?tr={s}\nbratabase\tBratabase\twww.bratabase.com/search/?q={s}\nbricklink\tBricklink\twww.bricklink.com/search.asp?q={s}\nbrickpart\tBrickset (parts)\tbrickset.com/parts?query={s}\nbrockhaus\tBrockhaus\tbrockhaus.de/search/?t=enzy&q={s}\nbrownells\tBrownells\twww.brownells.com/search/index.htm?k={s}\nbukalapak\tBukalapak\twww.bukalapak.com/products?utf8=%E2%9C%93&search[keywords]={s}\nbullmoose\tBull Moose\twww.bullmoose.com/search?q={s}&SC=1\nc2csummit\tCamp to Camp (summits)\twww.camptocamp.org/documents/search?type=summits&q={s}\ncafepress\tCafePress\twww.cafepress.com/+{s}\ncagematch\tCagematch - The Internet Wrestling Database\twww.cagematch.net/?id=666&search={s}\ncampusnav\tTU Dresden Campus Navigator\tnavigator.tu-dresden.de/erweitertesuche/{s}\ncanopener\t11foot8.com\t11foot8.com/?s={s}\ncantodict\tCantoDict\twww.cantonese.sheik.co.uk/dictionary/search/?searchtype=1&text={s}\ncardboard\tThe Cardboard Connection\twww.cardboardconnection.com/search-results?q={s}\ncarousell\tcarousell\tcarousell.com/search/products/?query={s}\ncbssports\tCBS Sports\twww.sportsline.com/info/search?q={s}\nccgrforum\tChrist Centered Gamer Forums\twww.christcenteredgamer.com/phpBB3/search.php?keywords={s}&submit=Search\ncdiscount\tCdiscount\twww.cdiscount.com/search/10/{s}.html\ncdnfinder\tCDNPlanet CDN Finder Tool\twww.cdnplanet.com/tools/cdnfinder/#host:{s}\ncelebrity\tCelebrity Magazine\tcelebrity.tn/?s={s}\ncercavino\tCercaVino\tcercavino.com/cerca?vino={s}\nchakrapkg\tThe Chakra Project Packages\twww.chakraos.org/packages/index.php?act=search&subdir=&sortby=date&order=descending&searchpattern={s}\ncheckhost\tCheck-host.net\tcheck-host.net/ip-info?host={s}\nchemie.de\tChemie.de\twww.chemie.de/search/?q={s}\nchequeado\tChequeado\tchequeado.com/?s={s}\nchipoteka\tChipoteka\twww.chipoteka.hr/search?q={s}\nchordwiki\tChord Wiki\tja.chordwiki.org/search.html?q={s}\ncifraclub\tCifra Club\twww.cifraclub.com.br/?q={s}\ncinemagay\tCinemaGay\twww.cinemagay.it/ricerca.asp?tipo=0&campo={s}&Submit=Cerca\nclassicdb\tClassicDB\tclassicdb.ch/?search={s}\nclipstijl\tClipstijl\twww.clipstijl.nl/zoeken.php?zoek={s}\nclosebook\tWorldCat\twww.worldcat.org/search?qt=worldcat_org_bks&q={s}&fq=dt:bks\ncocatalog\tCopyright Catalog (title)\tcocatalog.loc.gov/cgi-bin/Pwebrecon.cgi?Search_Arg={s}&Search_Code=TALL&CNT=25&HIST=1\ncollinsge\tCollins German to English\twww.collinsdictionary.com/dictionary/german-english/{s}\ncombodeck\tComboDeck\tcombodeck.net/Query/{s}\ncomicvine\tComic Vine\twww.comicvine.com/search/?q={s}\nconfranks\tConference Ranks\twww.conferenceranks.com/?searchall={s}\nconjuguer\tLe figaro\tleconjugueur.lefigaro.fr/conjugaison/verbe/{s}.html\nconnectny\tConnect NY\twww.connectny.info/search/?searchtype=X&SORT=D&searcharg={s}\ncptdbwiki\tCanadian Public Transit Discussion Board Wiki\tcptdb.ca/wiki/index.php?search={s}&title=Special:Search&go=Go\ncrickhero\tCRICKET HERO\tcrickhero.blogspot.com/search/?q={s}\ncriticker\tCriticker\twww.criticker.com/?search={s}&type=films\ncrossover\tCodeWeavers\twww.codeweavers.com/compatibility/search/?name={s}&search=app\ncrossword\tWordFun crossword solver\twww.wordfun.ca/words/fw?q={s}\ncrxviewer\tExtension Source Viewer\trobwu.nl/crxviewer/?crx={s}\ncsgostats\tCSGO-STATS.NET\tcsgo-stats.net/search?q={s}\ncsmonitor\tCSMonitor\twww.csmonitor.com/content/search?SearchText={s}&SearchButton=Search\nculibrary\tClemson University Library\tlibraries.clemson.edu/?s={s}\ncultofmac\tCult of Mac\twww.cultofmac.com/?s={s}\ncurrclick\tCurrClick\twww.currclick.com/browse.php?keywords={s}\ncyberport\tCyberport\twww.cyberport.de/?EVENT=itemsearch&query={s}\ndailymail\tDaily Mail Online\twww.dailymail.co.uk/home/search.html?sel=site&searchPhrase={s}\ndarkhorse\tDark Horse Comics\twww.darkhorse.com/Search/{s}\ndatagovau\tAustralia Government Datasets\tdata.gov.au/dataset?q={s}\ndbrartist\tDanbooru Artists\tdanbooru.donmai.us/artists?commit=Search&search[any_name_matches]={s}&search[order]=created_at&utf8=%E2%9C%93\nddg-month\tDuckDuckGo (past month)\tduckduckgo.com/?q={s}&df=m\ndealagora\tDealAgora\twww.dealagora.com/recherche?q={s}\ndebbuildd\tDebian Package Auto-Building\tbuildd.debian.org/status/package.php?p={s}\ndebenhams\tDebenhams\twww.debenhams.com/search/{s}\ndecathlon\tDecathlon\twww.decathlon.co.uk/Buy/{s}\ndeeplenpt\tDeepL en-pt\twww.deepl.com/translator#de/pt/{s}\ndeeplpten\tDeepL pt-en\twww.deepl.com/translator#pt/en/{s}\ndeltarune\tDeltarune Wiki\tdeltarune.wiki/index.php?search={s}&title=Special:Search\ndewikihow\tde.wikihow.com\tde.wikihow.com/Special:GoogSearch?ie=UTF-8&q={s}&sa=Suche\ndexonline\tDexonline\tdexonline.ro/definitie/{s}\ndictleode\tLeo Translation EN<->DE\tdict.leo.org/ende?cmpType=relaxed&search={s}\ndiepresse\tDie Presse\tdiepresse.com/user/search.do?resetForm=1&resultsPage=0&searchText={s}&x=0&y=0\ndiscourse\tDiscourse Meta\tmeta.discourse.org/search?q={s}\ndiscovery\tDiscovery.com\tdsc.discovery.com/search.htm?terms={s}\ndiscworld pratchett\tTerry Pratchett Wiki\twiki.lspace.org/index.php?search={s}&title=Special%3ASearch\ndogechain\tDogeChain\tdogechain.info/address/{s}\ndopeclics\tDopeclics\twww.dopeclics.com/search?q={s}\ndrugs.com\tDrugs.com\twww.drugs.com/search.php?searchterm={s}\ndutchnews\tDutch News\twww.dutchnews.nl/?s={s}&post_type=post\nduunitori\tDuunitori\tduunitori.fi/tyopaikat/?haku={s}\neattender\tEat Tender\teattender.com/recipes/search?q={s}\nebgamesca\tEB Games Canada\twww.ebgames.ca/SearchResult/QuickSearch?q={s}\neconomist\tThe Economist\twww.economist.com/search?q={s}\nedbpriser\tEDBpriser.dk\twww.edbpriser.dk/Search/General.aspx?q={s}}\nedinburgh\tCity of Edinburgh Council\twww.edinburgh.gov.uk/site/scripts/google_results.php?q={s}\nen-sutsis\tla sutsis\tmw.lojban.org/extensions/ilmentufa/i/en/#sisku/{s}\nentireweb\tEntireweb\tentireweb.com/?q={s}\nepicmafia\tEpic Mafia Wiki\tepicmafia.fandom.com/wiki/Special:Search?query={s}&scope=internal&navigationSearch=true\neplibrary\tEvanston Public Library\tccs.polarislibrary.com/polaris/search/searchresults.aspx?ctx=19.1033.0.0.2&type=Keyword&term={s}&by=KW&sort=PD&limit=TOM=*&query=&page=0&searchid=1\neslexicon\tLexicon (Es)\tlexicoon.org/es/{s}\nespacenet\tEspacenet\tworldwide.espacenet.com/searchResults?ST=singleline&query={s}&Submit=Search\nesvonline\tESVonline\twww.esvonline.org/search/{s}/\neurogamer\tEurogamer.net\twww.eurogamer.net/search.php?q={s}\neuropeana\tEuropeana\teuropeana.eu/search?query={s}\nevesearch\tEVE Search\teve-search.com/search/{s}\nevillecom\te-ville.com\twww.e-ville.com/fi/q/{s}\nexpert-nl\tExpert\twww.expert.nl/catalogsearch/result/?q={s}\nexploitdb\texploit-db\twww.exploit-db.com/search?q={s}\nfacephoto\tGoogle (facephoto)\twww.google.com/search?q=\"{s}\"&tbm=isch&tbs=ic:color,isz:lt,itp:face,isg:to&filter=0&safe=off&pws=0&tbs=rl:0\nfactbites\tFactbites\twww.factbites.com/topics/{s}\nfancythat\tFancy That\twww.shopfancythat.com/search?q={s}\nfarmaline\tFARMALINE\twww.farmaline.be/apotheek/zoeken/{s}/\nfarnellfr\tFarnell france\tfr.farnell.com/{s}\nfatsecret\tFatSecret\twww.fatsecret.com/calories-nutrition/search?q={s}\nfeedbooks\tFeedbooks\twww.feedbooks.com/search?query={s}\nfextrads3\tDark Souls 3 wiki\tdarksouls3.wiki.fextralife.com/{s}\nfifthcity\tThe Fifth City: Fallen London Lore Wikia\tthefifthcity.wikia.com/wiki/Special:Search?query={s}\nfilefacts\tFilefacts\twww.filefacts.net/search.php?ext={s}\nfindchips\tFindChips\twww.findchips.com/avail?part={s}\nfirstmats\tFirst Mats\twww.firstmats.co.uk/search?type=product&q={s}\nfirstpost\tFIRSTPOST\twww.firstpost.com/?s={s}\nflashback\tFlashback\twww.flashback.org/sok/{s}\nflatmusic\tFlat\tflat.io/search?q={s}\nfontslike\tIdentifont (similar)\twww.identifont.com/find?similar={s}&q=Go\nfontspace\tFontSpace\twww.fontspace.com/search/?q={s}\nfood2fork\tFood2Fork\tfood2fork.com/top?q={s}\nforrester\tForrester\twww.forrester.com/search?tmtxt={s}\nfoxracing\tFox Racing\twww.foxracing.com/search?facade=&q={s}&lang=en_US\nfreqcheck frequencycheck\tFrequencyCheck\twww.frequencycheck.com/search?s={s}\nfreshdesk\tFreshdesk Support Home\tsupport.freshdesk.com/support/search?term={s}\nfsarating\tFood Standards Agency - Food Hygiene Ratings\tratings.food.gov.uk/business-search?business-name-search={s}&business_type=-1&country_or_la=all&hygiene_rating=all&range=Equal&hygiene_status=all\nfullforms\tFullForms\tfullforms.com/{s}\ngamasutra\tGamasutra\twww.gamasutra.com/search/?search_text={s}\ngamefront\tGameFront\twww.gamefront.com/search/files?q={s}\ngamekings\tGamekings\twww.gamekings.tv/index.php?cat=3&s={s}\ngamingbox\tThe Gamingbox\tthegamingbox.pfweb.eu/?s={s}\ngarbarino\tGarbarino\twww.garbarino.com/productos?q={s}\ngcultinst\tGoogle Cultural Institute\twww.google.com/culturalinstitute/browse/{s}\ngeekbench\tGeekbench Browser\tbrowser.geekbench.com/v4/cpu/search?q={s}\ngeeksided\tGeekSided\tgeeksided.com/?s={s}\ngeenstijl\tGeenstijl\twww.geenstijl.nl/fastsearch?query={s}&zoek=zoek\ngenecards\tGeneCards\twww.genecards.org/index.php?path=/Search/keyword/{s}\ngenerasia\tgenerasia\twww.generasia.com/w/index.php?title=Special:Search&search={s}&go=Go\ngeography\tGeoFact of the Day\tgeofactoftheday.blogspot.com/search?q={s}\ngeoiptool\tGeo IP Tool\tgeoiptool.com/fr/?IP={s}\nghananews\tGhanaNews.xyz\tghananews.xyz/?s={s}\ngiantbomb\tGiantBomb\twww.giantbomb.com/search/?q={s}\ngifcities\tGifcities\tgifcities.org/?q={s}\ngitignore\tgitignore.io\twww.gitignore.io/api/{s}\nglottolog\tGlottolog\tglottolog.org/glottolog?search={s}\ngnomebugs\tGNOME Gitlab Issues\tgitlab.gnome.org/groups/GNOME/-/issues?search={s}\ngnomewiki\tGNOME Wiki\twiki.gnome.org/Home?action=fullsearch&context=180&value={s}&titlesearch=Titles\ngo-search\tGo Search\tgo-search.org/search?q={s}\ngocompare\tGocompare.com\twww.gocompare.com/searchresults/?q={s}\ngolfparks\tGolfparks Migros\twww.golfparks.ch/de/suche?q={s}\ngoodfeeds\tGoodFeeds\tgoodfeeds.net/search?q={s}\ngoodreads\tGoodReads\twww.goodreads.com/search/search?search_type=books&search[query]={s}\ngoogle.kr\tGoogle Korea\twww.google.co.kr/search?q={s}\ngoproblog\tGoPro Blog\twww.goproblog.nl/component/search/?searchword={s}\ngovimages\tUS Government Image Search\tsearch.usa.gov/search/images?affiliate=usagov&query={s}\ngreensdic\tGreen's Dictionary of Slang\tgreensdictofslang.com/search/basic?q={s}\ngryonline\tGry-Online\twww.gry-online.pl/gry/{s}/\nguardiana\tGuardiana\twww.guardiana.net/MDG-Database/Search/?search_value={s}\nguidestar\tGuideStar\twww.guidestar.org/search?q={s}\nguildwiki\tGuild Wiki\twww.guildwiki.org/index.php?title=Special:Search&redirs=0&search={s}&fulltext=Search&ns0=1\ngulesider\tGule Sider\twww.gulesider.no/?q={s}\ngumtreeuk\tGumtree UK\twww.gumtree.com/search?search_category=all&q={s}\ngumtreeza\tGumtree South Africa\twww.gumtree.co.za/s-{s}/v1q0p1\ngunbroker\tGunBroker\twww.gunbroker.com/All/BI.aspx?Keywords={s}\ngunengine\tGunEngine\twww.gunengine.com/guns?q={s}\ngutefrage\tGutefrage\twww.gutefrage.net/search?query={s}\ngutschein\tGutscheine.de\twww.gutscheine.de/suche?search={s}\ngworkshop\tGames Workshop\twww.games-workshop.com/searchResults?_dyncharset=UTF-8&_dynSessConf=1497710725317319147&qty=&sorting=&view=&Ntt={s}\ngwsonline gwsonlinegh\tGhana Web Solutions\twww.ghanawebsolutions.com/search.php?q={s}\nhackology\tHackology\tblog.drhack.net/?s={s}\nhalaltube\tHalal Tube\twww.halaltube.com/?s={s}\nhalopedia\tHalopedia\twww.halopedia.org/index.php?search={s}\nhannaford\tHannaford\twww.hannaford.com/catalog/search.cmd?form_state=searchForm&keyword={s}\nhearthpwn\tHearthpwn\twww.hearthpwn.com/search?search={s}#t1:cards\nheurekask\tHeureka.sk\twww.heureka.sk/?h[fraze]={s}\nhihostels\tHostelling International\twww.hihostels.com/search/hostels?q={s}\nhitchwiki\tHitchwiki\thitchwiki.org/en/index.php?search={s}&fulltext=Search&title=Special:Search\nhobbyking\tHobby King\thobbyking.com/en_us/catalogsearch/result/?q={s}\nhomestuck\tHomestuck.com\twww.homestuck.com/search?search={s}\nhousetrip\tHouseTrip\twww.housetrip.com/en/search-holiday-apartments/{s}?guests=2\nhpsupport\tHP Support\twww.support.hp.com/us-en/search?q={s}&filter=\nhuskermax\thuskermax\thuskermax.com/?q={s}\niberlibro\tIberlibro\twww.iberlibro.com/servlet/SearchResults?sts=t&an=&tn=&kn={s}&isbn=\nicannwiki\tICANNWiki\ticannwiki.org/index.php?search={s}\nicarecept\tICA - Recept\twww.ica.se/recept/?q={s}\niconbuddy\tIconbuddy\ticonbuddy.app/search?q={s}\nicstation\ticstation.com\twww.icstation.com/advanced_search_result.php?keywords={s}&search_in_description=1\nikkepedia\tIkkepedia\tikkepedia.org/wiki/{s}\nindiamart\tIndiaMART\tdir.indiamart.com/cgi/catprdsearch.mp?ss={s}\ninfoworld\tInfoWorld\twww.infoworld.com/search/google?query={s}\ninkipedia\tInkipedia\tsplatoonwiki.org/w/index.php?search={s}&go=Go\nintercept\tThe Intercept\ttheintercept.com/search/?s={s}\ninvesting\tinvesting.com\twww.investing.com/search/?q={s}\nisrgrajan\tIsrg Rajan\twww.isrgrajan.com/?s={s}\njbovlaste\tJbovlaste - search the lojban dictionary in any language\tjbovlaste.lojban.org/dict/{s}\njbplugins\tJetBrains IDE Plugins\tplugins.jetbrains.com/search?correctionAllowed=true&search={s}\njedipedia\tJedipedia Wikia\tjedipedia.wikia.com/wiki/Spezial:Suche?search={s}&fulltext=Search\njensonusa\tJensonUSA\twww.jensonusa.com/search?q={s}\njetbrains\tJetbrains\twww.jetbrains.com/search/?q={s}\njrdevjobs\tJr.DevJobs\twww.jrdevjobs.com/jobs?query={s}\nkashipara\tKashipara\twww.kashipara.com/search/search.php?search={s}\nkaspersky\tKaspersky Lab Technical Support\tsupport.kaspersky.com/search?query={s}\nkdnuggets\tKDnuggets\twww.kdnuggets.com/?s={s}\nkhinsider\tKingdom Hearts Insider\twww.khinsider.com/search?search={s}\nkijijiyyc\tKijiji Calgary\twww.kijiji.ca/b-calgary/{s}/k0l1700199?dc=true\nkomputeko\tKomputeko\twww.komputeko.net/index_eo.php?vorto={s}\nkotikokki\tKotikokki\twww.kotikokki.net/reseptit/?freeText={s}\nkprofiles\tKProfiles\tkprofiles.com/?s={s}\nkprojects\tKDE Git Projects\tprojects.kde.org/search?q={s}&all_words=1&projects=1&submit=Submit\nkruizinga\tKruizinga\twww.kruizinga.de/search?q={s}\nkthplaces\tKTH Places\twww.kth.se/places/search/?query={s}\nkuserbase\tKDE Userbase\tuserbase.kde.org/index.php?search={s}&title=Special:Search\nlametayel\thttps://forum.lametayel.co.il/\tforum.lametayel.co.il/index.php?t=search&forum_limiter=0&field=all&search_logic=AND&type=msg&srch={s}&btn_submit=\nlegoideas\tLEGO Ideas\tideas.lego.com/search/global_search/ideas?query={s}\nleidenlib\tBibilotheek Universiteit Leiden\twww.bibliotheek.universiteitleiden.nl/zoeken?q={s}\nlexicanum\tLexicanum\twh40k.lexicanum.com/mediawiki/index.php?title=Special:Search&search={s}\nlibreflix\tLibreflix\twww.libreflix.org/busca/{s}\nlibreture\tLibreture\twww.libreture.com/search/?q={s}\nlifeprint\tLifeprint\tcse.google.com/cse?cx=partner-pub-2513564923850231:nzof3qz9abm&ie=ISO-8859-1&q={s}&sa=Search\nlingualeo\tlingualeo.com\tlingualeo.com/ru/glossary/learn/dictionary#{s}\nlingueefe\tLinguee\twww.linguee.de/francais-englisch/search?source=auto&query={s}\nlinkiesta\tLinkiesta\twww.linkiesta.it/cerca/{s}\nlinuxmint\tLinux Mint Forums\tforums.linuxmint.com/search.php?keywords={s}\nlistverse\tListverse\tlistverse.com/search/?q={s}&sa=Search\nlocaltime\tTime an Date (local time)\twww.timeanddate.com/time/zone/?query={s}\nlparchive\tLet's Play Archive\tlparchive.org/title/{s}#results\nlyricsing\tHindi Lyrics\tlyricsing.com/search/{s}\nmacrumors\tMacRumors\twww.macrumors.com/search/?s={s}\nmagiskmod\tMagisk modules repo\tgithub.com/Magisk-Modules-Repo?&q={s}\nmailcatch\tmailcatch.com\tmailcatch.com/en/temporary-inbox?box={s}\nmailchimp\tMailChimp\tmailchimp.com/search/?q={s}\nmaltapark\tMaltapark\twww.maltapark.com/search?c=s1&search={s}\nmandarake\tMandarake\tekizo.mandarake.co.jp/shop/en/search.do?action=keyword&doujin=all&searchStrategy=keyword&keyword={s}\nmangahigh\tMangahigh\twww.mangahigh.com/browse/?q={s}\nmangarock\tmangarock\tmangarock.com/search?q={s}\nmanutanbe\tManutan Belgium\twww.manutan.be/SearchDisplay?storeId=11706&sType=SimpleSearch&searchTerm={s}\nmanutanch\tManutan Switzerland\twww.manutan.ch/SearchDisplay?storeId=11705&sType=SimpleSearch&searchTerm={s}\nmanutancz\tManutan Czech Republic\twww.manutan.cz/SearchDisplay?storeId=11716&sType=SimpleSearch&searchTerm={s}\nmanutanes\tManutan Spain\twww.manutan.es/SearchDisplay?storeId=11704&sType=SimpleSearch&searchTerm={s}\nmanutanfr\tManutan France\twww.manutan.fr/earchDisplay?storeId=11701&sType=SimpleSearch&searchTerm={s}\nmanutanhu\tManutan Hungary\twww.manutan.hu/SearchDisplay?storeId=11717&sType=SimpleSearch&searchTerm={s}\nmanutanit\tManutan Italy\twww.manutan.it/SearchDisplay?storeId=11702&sType=SimpleSearch&searchTerm={s}\nmanutannl\tManutan Netherlands\twww.manutan.nl/SearchDisplay?storeId=11708&sType=SimpleSearch&searchTerm={s}\nmanutanpl\tManutan Poland\twww.manutan.pl/SearchDisplay?storeId=11718&sType=SimpleSearch&searchTerm={s}\nmanutanpt\tManutan Portugal\twww.manutan.pt/SearchDisplay?storeId=11703&sType=SimpleSearch&searchTerm={s}\nmanutansk\tManutan Slovakia\twww.manutan.sk/SearchDisplay?storeId=11719&sType=SimpleSearch&searchTerm={s}\nmanutanuk\tManutan United Kingdom\twww.manutan.co.uk/SearchDisplay?storeId=11709&sType=SimpleSearch&searchTerm={s}\nmathisfun\tMath is fun\twww.mathsisfun.com/sphider/search.php?query={s}&submit=&search=1\nmatlabans\tMATLAB Answers\tes.mathworks.com/matlabcentral/answers/?term={s}\nmcgilllib\tMcGill University Library\tmcgill.worldcat.org/search?q={s}&qt=owc_search&scope=2\nmdplugins mrplugins\tModrinth (Plugins)\tmodrinth.com/plugins?q={s}\nmdproject mrproject\tModrinth (Project by slug)\tmodrinth.com/project/{s}\nmdshaders mrshaders\tModrinth (Shaders)\tmodrinth.com/shaders?q={s}\nmediadico\tMediadico\tmediadico.com/dictionnaire/definition/{s}\nmediainfo\tmedia.info\tmedia.info/search?s={s}\nmediapart\tMediapart\twww.mediapart.fr/search?search_word={s}\nmediawiki\tMediaWiki\twww.mediawiki.org/w/index.php?search={s}\nmegalodon\tmegalodon jp\tmegalodon.jp/?url={s}\nmeligrana\tmeligrana.com\twww.meligrana.com/es/alojamiento-turismo/buscar-alojamiento.asp?q={s}\nmercarijp\tmercari JP\twww.mercari.com/jp/search/?keyword={s}\nmesseinfo\tEglise info\tegliseinfo.catholique.fr/horaires/{s}\nmetaculus\tMetaculus\twww.metaculus.com/questions/?search={s}\nmetageren\tMetaGer English\tmetager.de/meta/cgi-bin/meta.ger1?ui=en&lang=en&wikiboost=on&QuickTips=off&langfilter=yes&eingabe={s}&mm=and&time=1&exalead=on&fastbot=on&yacy=on&nebel=on&atsearch=on&acoon=on&overture=on&base=on&yandex=on&onenewspage=on&dmozint=on\nmeteociel\tMeteociel\twww.meteociel.fr/prevville.php?action=getville&ville={s}\nmeucrespo\tMeuCrespo\tmeucrespo.com.br/?s={s}\nmightyape\tMighty Ape\twww.mightyape.co.nz/search/?i=All&prev=&s={s}&SearchButton=Search\nmigros_de migros_fr migros_it\tMigros (DE)\tsearch.migros.ch/de/q:{s}\nmijnserie\tMijnSerie\twww.mijnserie.nl/zoeken/?search={s}\nmimovrste\tMimovrste\twww.mimovrste.com/iskanje?s={s}\nminiology\tMiniology\tminiology.com/?s={s}&submit=Search\nmmlafleur\tMM.LaFleur\tmmlafleur.com/shop/catalogsearch/result/?q={s}\nmobygames\tMoby Games\twww.mobygames.com/search/quick?q={s}&x=0&y=0\nmoneyland\tmoneyland.ch\twww.moneyland.ch/search?q={s}\nmonolecte\tLe Monolecte\tblog.monolecte.fr/?s={s}\nmonoprice\tMonoprice\twww.monoprice.com/products/search.asp?keyword={s}\nmoshville\tThe Moshville Times\twww.moshville.co.uk//?s={s}\nmoviechat\tMovieChat\tmoviechat.org/search?name={s}\nmoviefone\tMoviefone\twww.moviefone.com/search/{s}/\nmscdirect\tMSC Direct\twww.mscdirect.com/browse/?searchterm={s}\nmsmalware\tMS Malware Encyclopedia\twww.microsoft.com/security/portal/Threat/Encyclopedia/Search.aspx?query={s}\nmultcolib\tMultnomah County Library\tmultcolib.org/search/site/{s}\nmultitron\tmultitronic\twww.multitronic.fi/en/search/results#lang=en&c=search&keywords={s}\nmusescore\tMuseScore.com\tmusescore.com/sheetmusic?text={s}\nmusimundo\tMusimundo\twww.musimundo.com/Busqueda?cbrand=0&title=0&artist=0&categories=&search={s}&typeGrid=grid\nmusipedia\tMusipedia\twww.musipedia.org/result.html?tx_mpsearch_pi1[pc]={s}&tx_mpsearch_pi1[submit_button]=Search\nmuzikersk\tMuziker.sk\twww.muziker.sk/search?q={s}\nmygovscot\tmygov.scot\twww.mygov.scot/search?q={s}&cat=sitesearch\nmyvidster\tMyVidster\twww.myvidster.com/search/?q={s}\nnautiljon\tNautiljon\twww.nautiljon.com/search.php?q={s}\nneedsnest\tNeeds Nest\twww.needsnest.com/search/?search_keywords={s}\nnerdstore\tNerd Store\twww.nerdstore.com.br/{s}\nnetbsdman\tNetBSD Manual Pages\tman.netbsd.org/man/{s}\nnewscomau\tNews.com.au\tsearch.news.com.au/search?us=ndmnews&as=NEWS&q={s}\nnewyorker\tThe New Yorker\twww.newyorker.com/search/q/{s}\nnixcourse\tNix Discourse\tdiscourse.nixos.org/search?q={s}\nnominatim\tOpenStreetMap Nominatim\tnominatim.openstreetmap.org/search?q={s}\nnordstrom\tNordstrom\tshop.nordstrom.com/sr?origin=keywordsearch&keyword={s}\nnoslivres\tNosLivres\tnoslivres.net/?r={s}\nnpmtrends\tNPM Trends\twww.npmtrends.com/{s}\nnusagates\tNusagates Institute\tnusagates.com/?s={s}\noccuprint\tOccuprint\toccuprint.org/?action=search&q={s}\nopenfreax\tOpen-Freax\topen-freax.fr/?s={s}\nopenhours\tOpenHours Denmark\topenhours.dk/spots?utf8=%E2%9C%93&q={s}\nopenradar\tOpenRadar\topenradar.appspot.com/search?query={s}\nopenrepos\tOpenRepos\topenrepos.net/search/node/{s}\noverstock\tOverstock\twww.overstock.com/search?keywords={s}\noverwatch\tOverwatch Wiki\toverwatch.wikia.com/wiki/Special:Search?search={s}&fulltext=Search&ns0=1&ns14=1#\noxfordref\tOxford Reference\twww.oxfordreference.com/search?siteToSearch=aup&q={s}\nozstoners\tOZ Stoners\tcannabis.community.forums.ozstoners.com/index.php?search_term={s}&search_app=forums\npagespeed\tGoogle PageSpeed insights\tdevelopers.google.com/speed/pagespeed/insights/?url={s}\npaleoleap\tPaleo Leap\tpaleoleap.com/?s={s}\npapersera\tIl Forum del Papersera\twww.papersera.net/cgi-bin/yabb/YaBB.cgi{s}\nparadigit\tParadigit\twww.paradigit.nl/zoekresultaten/?tn_q={s}\npaytmmall\tPaytmMall\tpaytmmall.com/shop/search?q={s}&from=organic&child_site_id=6&site_id=2&brand=16051\npcmasters\tPCMasters.de\twww.pcmasters.de/suche?search_keywords={s}\npdpreddit\tPewDiePieSubmissions\twww.reddit.com/r/PewdiepieSubmissions/search?q={s}&restrict_sr=1\npeeringdb\tPeeringDB\twww.peeringdb.com/search?q={s}\npennbooks\tUPENN: The Online Books Page\tonlinebooks.library.upenn.edu/webbin/book/search?author=&amode=words&title={s}&tmode=words&c=x\nperlmonks\tPerlMonks.org\twww.perlmonks.org/?node={s}\npewdiepie\tPewDiePie\twww.youtube.com/user/PewDiePie/search?query={s}\nphilenews\tPhilenews\twww.philenews.com/search?kw={s}\nphilibert\tPhilibert\twww.philibertnet.com/fr/recherche?orderby=position&orderway=desc&search_query={s}&submit_search=C'est+parti+!\nphonemore\tPhoneMore\twww.phonemore.com/search/?q={s}\nphotodune\tPhotoDune\tphotodune.net/search?utf8=%E2%9C%93&term={s}\npietsmiet\tPietSmiet\twww.pietsmiet.de/search?query={s}\npikipedia\tPikipedia\twww.pikminwiki.com/index.php?title=Special:Search&search={s}&go=Go\npinterest\tpinterest.com/\tpinterest.com/search/?q={s}\nplanetkey\tPlanetKey\twww.planetkey.de/suche/?s={s}\nplayright\tPlay:Right\twww.playright.dk/playright/soeg?_submit=1&_soeg=0&soeg={s}\npluggedin\tPlugged In\twww.pluggedin.com/search/?q={s}&i=titles&p=0&l=20&c={}\npluscodes\tPlus Codes\tplus.codes/{s}\npokepedia\tPokepedia\twww.pokepedia.fr/index.php?title=Special:Recherche&search={s}\npolitiken\tPolitiken.dk\tpolitiken.dk/search/?q={s}\nporomagia\tPoromagia\tporomagia.com/fi/search/?q={s}\nposterspy\tPosterSpy\tposterspy.com/posters/?s={s}&post_type=poster\npostillon\tDer Postillon\twww.der-postillon.com/search?q={s}\npotafocal\tPota Focal\twww.potafocal.com/?s={s}\npredictit\tPredictIt\twww.predictit.org/markets/search?query={s}\nprezzybox\tPrezzybox\twww.prezzybox.com/Search/?s={s}\nprimeabgb\tPrimeABGB\twww.primeabgb.com/?s={s}&post_type=product\nprinceton\tPrinceton\twww.princeton.edu/main/tools/search/?q={s}&x=0&y=0\nproofwiki\tProofWiki\tproofwiki.org/w/index.php?title=Special:Search&search={s}\nprusahelp\tPrusa Help\thelp.prusa3d.com/search?s={s}\nprusashop\tPrusa E-shop\twww.prusa3d.com/search/?q={s}\npurolator\tPurolator shipment tracking\teshiponline.purolator.com/ShipOnline/Public/Track/TrackingDetails.aspx?pin={s}\npythondev\tPython dev doc\tdocs.python.org/dev/search.html?q={s}\nquantcast\tQuantcast\twww.quantcast.com/home/site/search/{s}\nquickdocs\tQuickdocs\tquickdocs.org/search?q={s}\nrailsdock\tRails-Dock\tapidock.com/rails/search?query={s}\nrecipetin\tRecipetin Eats\twww.recipetineats.com/?s={s}\nredbubble\tRedBubble\twww.redbubble.com/shop/{s}\nreelviews\tReelviews\twww.reelviews.net/search/{s}\nrfclipart\tRFclipart\trfclipart.com/search.html?text={s}\nriksdagen\tRiksdagen.se\twww.riksdagen.se/sv/global/sok/?q={s}&st=1\nrockethub\tRocketHub\trockethub.com/projects?utf8=%E2%9C%93&q={s}\nroyalroad\tRoyal Road\twww.royalroad.com/fictions/search?title={s}\nrpmfusion\tRPMFusion Packages\tadmin.rpmfusion.org/pkgdb/packages/{s}/\nrti51java\tRTI DDS 5.1 Java API Search\tcommunity.rti.com/rti-doc/510/ndds.5.1.0/doc/html/api_java/search.php?query={s}\nrunescape\tRunescape Wiki\trunescape.wiki/w/Special:Search?search={s}\nsaabforum\tSaabforum.nl\twww.saabforum.nl/search.php?keywords={s}\nsafariext\tSafari Extensions Gallery\tapps.apple.com/us/mac/search?term={s}\nsafebooru\tSafebooru\tsafebooru.org/index.php?page=post&s=list&tags={s}\nsailguide\tSailguide\twww.sailguide.com/boats?boatname={s}\nsandstorm\tSandstorm App Market\tapps.sandstorm.io/search?term={s}\nscarecrow\tScarecrow Video\twww.scarecrow.com/45/search.html?keywords={s}\nscheidung\tScheidung.de\twww.scheidung.de/suche.html?tx_kesearch_pi1[sword]={s}\nseamonkey\tSeamonkey Add-on\taddons.mozilla.org/en-US/seamonkey/search/?q={s}&cat=all&lver=any&pid=1&sort=&pp=20&lup=&advanced=\nsearchbug\tSearchBug\twww.searchbug.com/tools/reverse-phone-lookup.aspx?TYPE=phonerev&TAG=tools&FULLPHONE={s}\nseefelder\tSeefelder\twww.seefelder.net/suche?id=&searchTerm={s}\nselectome\tSelectome\tselectome.unil.ch/cgi-bin/getResult.cgi?query={s}&res_type=auto\nsephoraau\tSephora Australia\twww.sephora.com.au/search?q={s}\nsfxsearch\tSound Effects Search\tsoundeffectssearch.com/find-a-sound-library/?library={s}\nshadertoy\tshadertoy.com\twww.shadertoy.com/results?query={s}\nshopclues\tSHOPCLUES\tshopclues.com/?q={s}:\nshopzilla\tShopzilla\twww.shopzilla.com/{s}/search\nshoutcast\tShoutcast Streaming Internet Radio\tdirectory.shoutcast.com/Search?query={s}\nshroomery\tShroomery\twww.shroomery.org/search.php?terms={s}\nsindonews\tSINDOnews\tsearch.sindonews.com/search?type=artikel&q={s}\nsinemalar\tSinemalar\twww.sinemalar.com/ara/?type=all&page=1&q={s}\nsinonimit\tSinonimi.it\tsinonimi.it/{s}\nsitepoint\tSitepoint\twww.sitepoint.com/?s={s}\nsiteslike\tsiteslike\twww.siteslike.com/similar/{s}\nskelbimai\tSkelbimai\twww.skelbimai.lt/paieska?q={s}\nsketchfab\tSketchfab\tsketchfab.com/models?q={s}&sort_by=-likeCount\nskinflint\tSkinflint\tskinflint.co.uk/?fs={s}\nskyvector\tSkyVector\tskyvector.com/search/site/{s}\nslovnenya\tSlovnenya\tslovnenya.com/dictionary/{s}\nsmashbomb\tSmashbomb\tsmashbomb.com/search?keyword={s}\nsoccerway\tSoccerway\tint.soccerway.com/search/?q={s}&module=all\nsoftpedia\tSoftpedia\twww.softpedia.com/dyn-search.php?search_term={s}&x=0&y=0\nsolidaris\tSolidaris\tsolidaris.be/MonsWP/Pages/recherche.aspx?k={s}\nsolopress\tSolopress\twww.solopress.com/search?searchTerm={s}\nsongfacts\tSongfacts\twww.songfacts.com/search/songs/{s}\nsonnentor\tSonnentor\twww.sonnentor.com/de-at/find?q={s}&c=Alle\nsounddogs\tSounddogs\twww.sounddogs.com/search?keywords={s}\nsouthpark\tSouth Park Studios\twww.southparkstudios.com/search?keywords={s}\nspacedock\tSpaceDock\tspacedock.info/search?query={s}\nspeedyhen\tSpeedyHen\twww.speedyhen.com/Search/Keyword?keyword={s}\nspinrilla\tSpinrilla\tspinrilla.com/search?q={s}\nstaplesca\tStaples Canada\twww.staples.ca/search?query={s}\nstarbound starbounder\tStarbound Wiki\tstarbounder.org/mediawiki/index.php?title=Special:Search&search={s}\nstartpage\tStartpage\twww.startpage.com/do/dsearch?query={s}&cat=web&pl=opensearch\nstaticice\tStatic Ice\tstaticice.com.au/cgi-bin/search.cgi?q={s}\nsteamgift\tSteamgift\twww.steamgifts.com/giveaways/search?q={s}\nsteelcase\tSteelcase\twww.steelcase.com/?s={s}\nstellaris\tStellaris Wiki\tstellaris.paradoxwikis.com/index.php?search={s}\nstorybank\tstorybank\tstorybank.id/?s={s}\nstrumenti\tStrumentiMusicali.net\twww.strumentimusicali.net/advanced_search_result.php?manufacturers_id=&keywords={s}&inc_subcat=1\nsublforum\tSublime Text Forum\tforum.sublimetext.com/search?q={s}\nsubmarino\tSubmarino\twww.submarino.com.br/busca?conteudo={s}\nsvartling\tSvartling Network\twww.svartling.net/search?q={s}\nswagbucks\tSwagbucks\tswagbucks.com/?q={s}\nswisscows\tSwisscows\tswisscows.com/?query={s}\nswtsearch\tSweet Search\twww.sweetsearch.com/search?q={s}\nsynonymes\tSynonymes\tsynonymes.com/resultats.php?mot={s}\nsystranet\tSystranet\twww.systranet.com/translate?text={s}\ntagfinder\tTagfinder\ttagfinder.herokuapp.com/search?query={s}\ntaginfoch\ttaginfo Switzerland\ttaginfo.openstreetmap.ch/search?q={s}\ntasteline\tTasteline\twww.tasteline.com/ReceptSok/{s}\ntcfreview\tThe Christian Film Review\twww.thechristianfilmreview.com/?s={s}\ntech2days\tTech2days\ttech2days.com/?q={s}:\ntechified\tTechified\ttechified-news.blogspot.co.uk/{s}uds-search-results\ntechposts\tTechPosts\ttechposts.org/?s={s}\ntechradar\tTechRadar\twww.techradar.com/search?searchTerm={s}\ntecnoblog\tTecnoblog\ttecnoblog.net/?s={s}\ntelegraaf\tTelegraaf\twww.telegraaf.nl/zoeken/{s}\ntelegraph\tTelegraph\twww.telegraph.co.uk/search.html?q={s}\nteletekst\tTeletekst\tteletekst-data.nos.nl/webplus?p={s}\ntelsearch\tSchweizer Telefonbuch tel.search.ch\ttel.search.ch/{s}\nteslarati\tTeslarati\twww.teslarati.com/?s={s}\nthedonald\tReddit r/the_donald\twww.reddit.com/r/the_donald/search?q={s}&restrict_sr=on&sort=relevance&t=all\nthehdroom\tTheHDRoom\twww.thehdroom.com/?s={s}\nthemighty\tThe Mighty\twww.themighty.com/search/?search={s}\ntheorytab\tTheorytab\twww.hooktheory.com/theorytab/results?path={s}\nthermatru\tTherma-tru Doors\twww.thermatru.com/search/?q={s}\nthesource\tThe Source\twww.thesource.ca/en-ca/search/?text={s}&search_submit=\ntheyarddr\tThe Yard Dr\ttheyarddr.com/?s={s}\nthinkwiki\tThinkWiki\twww.thinkwiki.org/w/index.php?search={s}&go=Go&title=Special:Search\nthoughtco\tThoughtCo\twww.thoughtco.com/search?q={s}\ntibiawiki\tTibia Wikia\ttibia.wikia.com/wiki/Special:Search?query={s}\ntikettien\tTiketti (English)\twww.tiketti.fi/events#q={s}\ntinycards\tTinycards\ttinycards.duolingo.com/search?query={s}\ntldrlegal\tTL;DR Legal\ttldrlegal.com/search?q={s}\ntophatter\tTophatter\ttophatter.com/catalogs/search?utf8=%E2%9C%93&category=&query={s}\ntoppreise\tToppreise.ch\twww.toppreise.ch/index.php?search={s}&res=OK\ntracemyip\ttracemyip\ttools.tracemyip.org/lookup/{s}\ntrashwiki\tTrashWiki\ttrashwiki.org/w/index.php?search={s}&title=Special:Search\ntrendstop\tTrendsTop\ttrendstop.knack.be/nl/results.aspx?s1={s}\ntriviaowl\tTriviaOwl\ttriviaowl.com/?s={s}\ntruesteam\tTrueSteamAchievements\ttruesteamachievements.com/searchresults.aspx?search={s}\nturnstone\tTurnstone\tmyturnstone.com/?s={s}&lang=en\ntutorilio\tTutorilio Tech\twww.tutorilio.com/?q={s}\ntwitchpop\tTwitch.tv\tplayer.twitch.tv/?volume=0.5&channel={s}\nubergizmo\tubergizmo\twww.ubergizmo.com/search/?q={s}\nuberspace\tUberspace-Wiki\twiki.uberspace.de/start?do=search&id={s}\nukgovpeti\tPetitions UK Government and Parliament\tpetition.parliament.uk/petitions?q={s}\nundertale\tUndertale Wiki\tundertale.wiki/index.php?search={s}&title=Special:Search\nunderwear\tcalida.com\twww.calida.com/search/#/q/{s}\nunescowhc\tUNESCO World Heritage Centre\twhc.unesco.org/en/search/?criteria={s}\nunshorten\tUnshorten.me\tunshorten.me/s/{s}\nuntergang\tLinux und Technik\tuntergang.de/index.php?option=search&searchword={s}\nusegalaxy\tGalaxy Community Hub\tgalaxyproject.org/search/?q={s}\nuserbench\tUser Benchmark\twww.userbenchmark.com/Search?searchTerm={s}\nutlibrary\tUniversity of Texas in Austin - Library\tcatalog.lib.utexas.edu/search/?searchtype=X&SORT=D&searcharg={s}&searchscope=29\nvancouver\tCity of Vancouver\tvancouver.ca/search.aspx?q={s}&searchEngine=GSA\nvapefiend\tVapefiend\tvapefiend.co.uk/search?q={s}&type=product\nverbixeng\tVerbix (English conjugation verb)\twww.verbix.com/webverbix/English/{s}r.html\nvgcollect\tVGCollect\tvgcollect.com/search/{s}\nvideohive\tVideoHive\tvideohive.net/search?utf8=%E2%9C%93&term={s}\nvideonews\tVideo News\twww.videonews.com/?s={s}\nvideosift\tVideosift\tvideosift.com/search?q={s}\nvisuwords\tVisuwords\tvisuwords.com/{s}\nvortaronl\tvortaro.nl\tvortaro.nl/?v={s}\nvukajlija\tVukajlija\tvukajlija.com/pretraga/izraz?s={s}\nwalkscore\tWalk Score\twww.walkscore.com/score/{s}\nwalmartca\tWalmart Canada\twww.walmart.ca/search/{s}\nwarhammer\tTotal war Warhammer Wiki\ttotalwarwarhammer.gamepedia.com/index.php?search={s}\nwayfairca\tWayfair.ca\twww.wayfair.ca/keyword.php?keyword={s}&command=dosearch&new_keyword_search=true\nweathergc\tEnvironment Canada Weather Office\tweather.gc.ca/city/jump_e.html?city={s}\nwebhallen\tWebhallen\twww.webhallen.com/se/search?searchString={s}&sort=searchRating\nweheartit\tWe Heart It\tweheartit.com/search?query={s}\nwfootball\tWorldFootball\twww.worldfootball.net/search/?q={s}&kind=1\nwhitakers\tWhitaker's Words English\twww.archives.nd.edu/cgi-bin/wordz.pl?english={s}\nwhois.com\tWhois.com\twww.whois.com/search.php?query={s}\nwhoscored\tWhoScored\twww.whoscored.com/Search/?t={s}\nwikibound\tWikiBound\twikibound.info/index.php?title=Special:Search&search={s}&fulltext=Search\nwikichips\tWikiChips\ten.wikichip.org/w/index.php?title=Special:Search&search={s}\nwikiindex\tWikiIndex\twikiindex.org/index.php?search={s}\nwikimapia\tWikimapia\twww.wikimapia.org/#search={s}\nwikiquote\tWikiquote\ten.wikiquote.org/w/index.php?search={s}\nwikitroid\tWikitroid\tmetroid.wikia.com/wiki/Special:Search?search={s}\nwoodbrass\tWoodbrass\twww.woodbrass.com/advanced_search_result.php?keywords={s}\nwordsmyth\tWordsmyth\twww.wordsmyth.net/?level=3&ent={s}\nwortvogel\tWortvogel\twortvogel.de/?s={s}\nwowarmory wowarmoryus\tBattle.net\tus.battle.net/wow/en/search?q={s}\nwowheadde\tWowhead german\tde.wowhead.com/search?q={s}\nwpplugins\tWordPress.org Plugins\twordpress.org/extend/plugins/search.php?q={s}&sort=\nxenoblade\tXenoblade Wiki\twww.xenoserieswiki.org/w/index.php?search={s}&title=Special%3ASearch\nxfce-look\tXfce-Look\twww.xfce-look.org/search?projectSearchText={s}\nxmostrata\tXmo Strata\txmostrata.com/?s={s}\nxmpprooms\tTrafficpixel XMPP Rooms\ttrafficpixel.tk/chatrooms/showRooms.php?search={s}&numberResults=10\nyodobashi\tYodobashi.com\twww.yodobashi.com/ec/category/index.html?word={s}\nyop.email\tYopMail.com\twww.yopmail.com/en/?login={s}\nyourglish\tYourglish\tyouglish.com/search/{s}?\nzalandode\tZalando.de\twww.zalando.de/katalog/?q={s}\nzemljevid\tZemljevid Najdi.si\tzemljevid.najdi.si/search_maps.jsp?q={s}\nzerohedge\tZeroHedge\twww.zerohedge.com/search/apachesolr_search/{s}\nzivefirmy\tZiveFirmy.cz\twww.zivefirmy.cz/?q={s}\n24sessions\t24sessions\t24sessions.com/search/text:{s}\n7digitalno\t7digital (Norway)\tno.7digital.com/search?q={s}\nabebooksde\tAbeBooks.de\twww.abebooks.de/servlet/SearchResults?kn={s}&sts=t&x=0&y=0\naccountcia\tAccountcia\twww.accountcia.com/?geodir_search=1&stype=gd_place&sgd_placecategory[]=&s={s}\nadlibrisfi\tAdlibris FI\twww.adlibris.com/fi/haku?q={s}\nadlibrisno\tAdlibris NO\twww.adlibris.com/no/sok?q={s}\nairlinehyd\tAirline Hydraulics\twww.airlinehyd.com/Results.aspx?srh={s}\nalbumartcd\tAlbumart (Music)\twww.albumart.org/index.php?skey={s}&itempage=1&newsearch=1&searchindex=Music\nallerhande\tAllerhande\twww.ah.nl/allerhande/recepten-zoeken?Ntt={s}\nallexperts\tAll Experts\twww.allexperts.com/web?q={s}\nalnaturade\tAlnatura(DE)\twww.alnatura.de/de-de/suche?q={s}\nandroidpit\tAndroidPit\twww.androidpit.com/en/android/search?st={s}\nans.splunk\tSplunk Answers\tanswers.splunk.com/search.html?q={s}\nansiblemod\tAnsible Module Documentation\tdocs.ansible.com/ansible/latest/collections/ansible/builtin/{s}_module.html\napolloduck\tApollo Duck\twww.apolloduck.com/search.phtml?search={s}&exact=1&sr=1&q=1\nappledaily\tApple Daily (Hong Kong)\tappledaily.com/?s={s}\nappshopper\tAppshopper\tappshopper.com/search/?search={s}\nappstoreuk ukappstore\tApp Store UK (iPhone)\tapps.apple.com/gb/iphone/search?term={s}\narchangels\tHeavenly Archangels\theavenlyarchangels.wordpress.com/?s={s}\narmorgames\tarmorgames\tarmorgames.com/search/games?type=games&q={s}\narnzenarms\tArnzen Arms\tsecure.arnzenarms.com/catalog-search?fulltext={s}\nartstation\tArtstation\twww.artstation.com/search?q={s}&sorting=recent\natomthemes\tAtom themes\tatom.io/themes/search?q={s}\naudubonmag\tAudubon Magazine\twww.audubonmagazine.org/search/node?keys={s}\nawesomecow\tAwesome Cow\tawesomecow.com/index.php?ieska={s}\nbackpacker\tBackpaker Magazine\twww.backpacker.com/search?query={s}\nbangpeople\tPipl - Profile Search enguine\tpipl.com/search/?q={s}\nbasesearch\tBASE Search\twww.base-search.net/Search/Results?lookfor={s}\nberlingske\tBerlingske\tb.dk/search/{s}\nbibleatlas\tBible Atlas\tbiblehub.net/searchatlas.php?q={s}\nbibletools\tBible Study Tools\twww.biblestudytools.com/search/?q={s}\nbio-online\tBiology Online\twww.biology-online.org/search.php?search={s}\nblackwells\tBlackwell's\tblackwells.co.uk/bookshop/search/?keyword={s}\nbleepingpc\tBleeping Computer\twww.bleepingcomputer.com/search/?q={s}\nblenderapi\tBlender API\tdocs.blender.org/api/current/search.html?q={s}\nblockchain\tblockchain\tblockchain.info/en/search?search={s}\nblockchair\tBlockchair\tblockchair.com/search?q={s}\nbloganchoi\tBlogAnChoi\tbloganchoi.com/?s={s}\nbloonswiki\tBloons Wiki\twww.bloonswiki.com/index.php?search={s}&title=Special%3ASearch\nboingboing\tboingboing\twww.google.com/cse?cx=partner-pub-2170174688585464:d58nno-rqp8&ie=ISO-8859-1&q={s}&siteurl=www.boingboing.net/\nbookbrainz\tBookBrainz\tbookbrainz.org/search?q={s}\nbookfinder\tBook Finder\twww.bookfinder.com/search/?author=&title={s}&lang=en&submit=Begin+search&new_used=*&destination=us&currency=USD&mode=basic&st=sr&ac=qr\nbookflavor\tBookflavor\tbookflavor.com/#!{s}\nbuffalolib\tBuffalo & Erie County Public Library\twww.buffalolib.org/vufind/Union/Search?lookfor={s}&type=keyword&submit=Find&sort=title\ncanadapost\tCanada Post Tracking\twww.canadapost.ca/cpotools/apps/track/personal/findByTrackNumber?trackingNumber={s}&LOCALE=en&LOCALE2=en\ncasalsport\tCasal Sport\twww.casalsport.com/SearchDisplay?storeId=13151&sType=SimpleSearch&searchTerm={s}\ncatawikibe\tCatawiki\twww.catawiki.be/search?q={s}\ncbtnuggets\tCBT Nuggets\twww.cbtnuggets.com/search?q={s}\nchakrawiki\tChakra Wiki\tchakraos.org/wiki/index.php?search={s}&go=Go\nchemspider\tChemSpider\twww.chemspider.com/Search.aspx?q={s}\nchessgames\tChess Games\twww.chessgames.com/perl/ezsearch.pl?search={s}\nchichester\tChichester District Council\twww.chichester.gov.uk/article/23353/Search?q={s}\nchronopost\tChronopost France\twww.chronopost.fr/fr/chrono_suivi_search?lang=fr&listeNumerosLT={s}\ncleanfreak\tCleanFreak\twww.cleanfreak.com/catalogsearch/result/?q={s}\nclimatempo\tClimatempo\twww.climatempo.com.br/?q={s}\ncloudsdale\tCloudsdale\twww.cloudsdale.org/explore/clouds/search?q={s}\nclovia.app\tClovia\tnightwear.clovia.com/search/?q={s}\ncocatalogn\tCopyright Catalog (name)\tcocatalog.loc.gov/cgi-bin/Pwebrecon.cgi?Search_Arg={s}&Search_Code=NALL&CNT=25&HIST=1\ncodecanyon\tCodeCanyon\tcodecanyon.net/search?utf8=%E2%9C%93&term={s}\ncodeforces\tCodeforces\tcodeforces.com/search?query={s}\ncodepoints\tCodepoints\tcodepoints.net/search?q={s}\ncodinglove\tthecodinglove.com\tthecodinglove.com/search/{s}\ncoffeeshop\tGetSmokin'\tgetsmokin.nl/coffeeshops?shopsearch={s}\ncoldfusion\tColdFusion Docs\thelpx.adobe.com/search.html?q={s}&filters={%22products%22%3A[%22ColdFusion%22]}\ncolormango\tColorMango\twww.colormango.com/search/index.asp?keyword={s}\ncompumundo\tCompumundo\twww.compumundo.com.ar/shop?search={s}\ncontinente\tContinente\twww.continente.pt/stores/continente/pt-pt/public/Pages/searchResults.aspx?k={s}\ncoopathome\tCoop at Home\twww.coopathome.ch/search/?text={s}\ncoppermind\tThe Coppermind\tcoppermind.net/wiki/Special:Search?search={s}\ncouponmeup\tCouponMeUp\twww.couponmeup.com/cgi-bin/display.pl?search=1&q={s}\ncrackberry\tCrackberry\tcrackberry.com/search/{s}\ncreacables\tCreative Cables NL\twww.creative-cables.nl/zoeken?controller=search&orderby=position&orderway=desc&search_query={s}\ncuprinoluk\tCuprinol UK\twww.cuprinol.co.uk/servlet/SiteAdvancedSearchHandler?searchtype=all&searchString={s}\ndafoodmall\tdafoodmall\twww.dafoodmall.com/goods/search.asp?sword={s}\ndailytimes delcotimes\tDelaware County Daily Times\twww.delcotimes.com/search?text={s}\ndallasnews\tThe Dallas Morning News\twww.dallasnews.com/search?q={s}\ndanmurphys\tDan Murphy's\twww.danmurphys.com.au/search?searchTerm={s}\ndansverine\tDansverine\twww.dansverine.com/search?q={s}\ndarklyrics\tDarkLyrics.com\twww.darklyrics.com/search?q={s}\ndatavicgov\tVictorian Government Datasets\twww.data.vic.gov.au/data/dataset?q={s}\nddg-videos\tDuckDuckGo Videos\tduckduckgo.com/?q={s}&ia=videos&iax=1\ndebtracker\tDebian Package Tracker\ttracker.debian.org/search?package_name={s}\ndefinekids\tKids Wordsmyth\tkids.wordsmyth.net/we/?ent={s}\ndelectable\tDelectable\tdelectable.com/search/{s}\nderedactie\tderedactie.be\tderedactie.be/cm/vrtnieuws/1.516538?text={s}&action=submit\ndev.splunk\tdev.splunk.com\tdev.splunk.com/search/dev?q={s}\ndevonforum\tDEVONtechnologies Forum\tforum.devontechnologies.com/search.php?keywords={s}\ndiccionari\tDiccionari de la llengua Catalana\twww.diccionari.cat/cgi-bin/AppDLC3.exe?APP=CERCADLC&GECART={s}\ndigitalspy\tDigitalSpy\twww.digitalspy.com/search/{s}\ndimensions\tDimensions\tapp.dimensions.ai/discover/publication?search_text={s}&search_type=kws&search_field=full_search\ndisclosetv\tDisclose.tv\twww.disclose.tv/search/desk?title={s}\ndisconnect\tDisconnect Search\tsearch.disconnect.me/searchTerms/search?query={s}&ses=Google\ndjpackages\tDjango Packages\tdjangopackages.com/search/?q={s}\ndomainsbot\tdomainsbot.com\tdomainsbot.com/?q={s}\ndreambible\tDream Bible\twww.dreambible.com/search.php?q={s}\ndrivetribe\tDrive Tribe\tdrivetribe.com/search/{s}\ndrnerdlove\tDr Nerdlove\twww.doctornerdlove.com/?s={s}\ndrupalcode\tdrupalcode.org\tcgit.drupalcode.org/{s}\nearthbound\tEarthbound Wiki\twikibound.info/w/index.php?title=Special%3ASearch&search={s}\necole-club\tEcole-club Migros\twww.ecole-club.ch/Cours/recherche@{s}\necoshopper\tecoshopper.de\twww.ecoshopper.de/ecoshopper2/faces/SuchErgebnis.jsp?query={s}&brancheDropDown=alle&preisspanneDropDown=0&_charset_=UTF-8&suchen=Suchen&searchrange=namen\neddiebauer\tEddie Bauer\twww.eddiebauer.com/search/a-search.jsp?sTerm={s}\nedfeminism\tEveryday Feminism\teverydayfeminism.com/?s={s}\nelgiganten\tElgiganten\twww.elgiganten.se/search?SearchTerm={s}\nelotrolado\tElOtroLado\twww.elotrolado.net/search.php?keywords={s}&type=h\neluniverso\tEl Universo (Ecuador)\twww.eluniverso.com/resultados?search={s}\nenergystar\tEnergy Star\tessearch.energystar.gov/search?query={s}&affiliate=www.energystar.gov\nepicurious\tEpicurious\twww.epicurious.com/tools/searchresults?search={s}&x=0&y=0\nequipboard\tEquipboard\tequipboard.com/search?search_term={s}\nethnologue\tEthnologue\twww.ethnologue.com/search?keys={s}\neuronewsen\tEuronews English\twww.euronews.com/search?query={s}\neveryclick\tEvery Click\twww.everyclick.com/search?keyword={s}&filterType=&sortType=&searchArea=web&sbtn=\nfairtragen\tfairtragen\twww.fairtragen.de/advanced_search_result.php?keywords={s}\nfanfiction\tFanfiction\twww.fanfiction.net/search/?keywords={s}\nfedorawiki\tFedora Project\tfedoraproject.org/wiki/Special:Search?search={s}&go=Go\nfilmstarts\tFilmstarts\twww.filmstarts.de/suche/?q={s}\nfinnkinoen\tFinnkino (en)\twww.finnkino.fi/eng/Search/?query={s}\nflickchart\tFlickchart\twww.flickchart.com/SearchResults.aspx?s={s}\nflickriver\tFlickriver\tflickriver.com/search/{s}/\nfootlocker\tFoot Locker\twww.footlocker.com/_-_/keyword-{s}\nfreelancer\tfreelancer.com\twww.freelancer.com/work/{s}/\nfreepascal\tFreepascal\twiki.freepascal.org/index.php?search={s}\nfreshports\tFreshPorts\twww.freshports.org/search.php?query={s}&search=go&num=10&stype=name&method=match&deleted=excludedeleted&start=1&casesensitivity=caseinsensitive\nfusionfall\tFusionFall Wikia\tfusionfall.wikia.com/wiki/Special:Search?query={s}\ngadgetflow\tThe Gadget Flow\tthegadgetflow.com/?s={s}&submit=Search\ngadgetsnow\tGadgets Now\tgadgetsnow.indiatimes.com/topic/{s}\ngamersgate\tGamersGate\tgamersgate.com/games?q={s}\ngamesradar\tGamesRadar\twww.gamesradar.com/search/?searchTerm={s}\ngeekbuying\tGeekBuying\twww.geekbuying.com/Search/?keyword={s}\ngeizhalsde\tgeizhals.de\tgeizhals.de/?fs={s}&in=\ngeoawesome\tGeoawesomeness\tgeoawesomeness.com/?s={s}\nglobaledge\tglobalEDGE\tglobaledge.msu.edu/search?q={s}\ngoldenline\tGoldenLine\twww.goldenline.pl/szukaj/?q={s}\ngoodfoodau\tGood Food Australia recipes\twww.goodfood.com.au/search?text={s}&type=recipe\ngraphemica\tGraphemica\tgraphemica.com/search?q={s}\ngreenpeace\tGreenpeace\twww.greenpeace.org/usa/?s={s}\ngrokipedia\tGrokipedia\tgrokipedia.com/search?q={s}\nguitartabs\tGuitarTabsExplorer.com\twww.guitartabsexplorer.com/search.php?search={s}\ngunwatcher\tGunWatcher\tgunwatcher.com/Search/{s}\nhanzicraft\tHanziCraft\twww.hanzicraft.com/character/{s}\nharvardlib\tHarvard University Library\thollis.harvard.edu/primo_library/libweb/action/dlSearch.do?institution=HVD&vid=HVD&tab=everything&displayField=all&search_scope=everything&mode=Basic&onCampus=false&displayMode=full&query=any,contains,{s}\nheadtalker\tHeadTalker\theadtalker.com/?s={s}&post_type[]=campaigns\nhealthable\tHealthable\twww.healthable.org/?s={s}\nheartbleed\tHeartbleed Test\tfilippo.io/Heartbleed/#{s}\nheatspring\tHeatSpring\twww.heatspring.com/app/courses/?query={s}\nhistorious\tHistorious\thistorio.us/search/?q={s}\nhobbyworks\tHobbyWorks\twww.hobbyworks.com/index.cfm?action=search&searchText={s}\nhumblewiki\tThe Humble Wiki\thumble.wikia.com/w/{s}\nibergourfr\tibergour.fr\twww.ibergour.fr/fr/search?query={s}\niconsearch\tIconSearch\ticonsear.ch/?q={s}\nimageshack\tImage Shack\timageshack.us/photos/{s}\nincredible\tIncredible Connection\twww.incredible.co.za/search/?q={s}\nindiemerch\tIndieMerchstore\twww.indiemerchstore.com/search?q={s}\ninstapaper\tInstapaper\twww.instapaper.com/search?q={s}\nintersport\tIntersport\twww.intersport.se/soksida/?q={s}\nirishtimes\tThe Irish Times\twww.irishtimes.com/search/search-7.4195619?q={s}\nisbnsearch\tISBN Search\tisbnsearch.org/search?s={s}\njesuerocha\tJesue Rocha\tjesuerocha.com/search/{s}\njoofficial\tJoOfficial\twww.joofficial.com/website/search?query={s}\nkarmadecay\tKarma Decay\tkarmadecay.com/{s}\nkarmaplace\tKarmaPlace\twww.karmaplace.com/catalogsearch/result/?q={s}\nkcommunity\tKDE Community Wiki\tcommunity.kde.org/index.php?title=Special:Search&search={s}\nkidsinmind\tKids-In-Mind\twww.kids-in-mind.com/cgi-bin/search/search.pl?q={s}\nkieskeurig\tKIESKEURIG\twww.kieskeurig.nl/zoeken/index.html?q={s}\nkingarthur\tKing Arthur Baking\twww.kingarthurbaking.com/search?query={s}#all_indices\nkinokuniya\tKinokuniya\twww.kinokuniya.co.jp/disp/CSfDispListPage_001.jsp?qsd=true&ptk=01&q={s}&SEARCH.x=0&SEARCH.y=0\nkitapyurdu\tKitapyurdu\twww.kitapyurdu.com/index.php?route=product/search&filter_name={s}\nklubschule\tKlubschule Migros\twww.klubschule.ch/Kurse/suche@{s}\nkoopjedeal\tkoopjedeal\twww.koopjedeal.nl/catalogsearch/result/?q={s}\nkooponline\tKoop Online\twww.kooponline.com/search.php?q={s}\nkrebsonsec\tKrebs on Security\tkrebsonsecurity.com/?s={s}&x=0&y=0\nkubapichci\tKuba Pichci\twww.kuba-pichci.pl/?s={s}\nkulinarian\tkulinarian\twww.kulinarian.com/recipe/search?q={s}\nlaopinione\tLaOpinione.com\tlaopinione.com/?s={s}\nlcuerdanet\tLa Cuerda.net\tacordes.lacuerda.net/busca.php?exp={s}\nleisurepro\tLeisurePro\twww.leisurepro.com/search?searchinfo={s}\nletssingit\tLetssingit\tsearch.letssingit.com/?s={s}&a=search&l=archive\nlexisnexis\tLexisNexis Australia\twww.lexisnexis.com.au/en/global-pages/search?query={s}\nlibadwaita\tlibadwaita Documentation\tgnome.pages.gitlab.gnome.org/libadwaita/doc/1-latest/index.html?q={s}\nlibrestock\tLibrestock\tlibrestock.com/search/?query={s}\nlilearning\tLinkedIn Learning\twww.linkedin.com/learning/search?keywords={s}\nliquipedia\tLiquipedia2\twiki.teamliquid.net/starcraft2/index.php?title=Special:Search&go=Go&search={s}\nliquorland\tLiquorland\twww.liquorland.com.au/Search?q={s}\nliveplasma\tLivePlasma\twww.liveplasma.com/#/artist/{s}\nlivestrong\tLIVESTRONG\twww.livestrong.com/search/?mode=standard&search={s}\nlogosearch\tLogo Search\tlogosear.ch/?q={s}\nlolcounter\tLOL counter\twww.lolcounter.com/champions/{s}\nlololyrics\tLololyrics\twww.lololyrics.com/search?q={s}\nlouisville\tLouisvilleKy.gov\tlouisvilleky.gov/search/site/{s}\nlstarcraft\tLiquipedia Starcraft 2\tliquipedia.net/starcraft2/index.php?search={s}\nmacstories\tMacStories\twww.macstories.net/?s={s}\nmaerklinde\tMaerklin.de\twww.maerklin.de/index.php?id=247&q={s}\nmailinator\tMailinator\twww.mailinator.com/v3/index.jsp?zone=public&query={s}\nmanualslib\tManualsLib\twww.manualslib.com/a/{s}.html\nmarginalia\tMarginalia Search\tsearch.marginalia.nu/search?query={s}\nmarvelwiki\tMarvel Comics Database\tmarvel.wikia.com/Special:Search?search={s}&fulltext=Search\nmcmodpacks\tCurseforge Minecraft Modpacks\twww.curseforge.com/minecraft/modpacks/search?search={s}\nmdmodpacks mrmodpacks\tModrinth (Modpacks)\tmodrinth.com/modpacks?q={s}\nmecabricks\tMecabricks.com\tmecabricks.com/en/library/search?q={s}\nmediamarkt\tMediaMarkt\twww.mediamarkt.nl/nl/search.html?storeId=10259&langId=-11&searchProfile=onlineshop&channel=mmnlnl&searchParams=&path=&query={s}\nmemalphade\tMemoryAlpha Deutsch\tde.memory-alpha.wikia.com/wiki/Spezial:Suche?query={s}\nmemorybeta\tMemory Beta\tmemory-beta.wikia.com/wiki/Special:Search?search={s}\nmessaggero\tIl Messaggero\twww.ilmessaggero.it/?p=search&q={s}\nmetacanada\tSubreddit r/metacanada\twww.reddit.com/r/metacanada/search?q={s}&restrict_sr=on\nmetalstorm\tMetal Storm\twww.metalstorm.net/home/search.php?search_where=band&search_what={s}&x=0&y=0\nmeteomedia\tMeteoMedia\twww.meteomedia.com/ca/search?q={s}\nmobileread\tMobileRead\twww.mobileread.com/forums/gcs.php?cx=011403329271260343335:mzng3fi-cti&q={s}&sa=Search&siteurl=www.mobileread.com/\nmodes4u_it\tmodeS4u [IT]\twww.modes4u.com/carino/{s}\nmorchstore\tMorchStore\twww.morchstore.com/?post_type=product&s={s}\nmotorsport\tMotorsport.com\twww.motorsport.com/all/search/?q={s}\nmovieguide\tMovieGuide\twww.movieguide.org/?s={s}&submit.x=0&submit.y=0&submit=Search&key=hs\nmozbrowser\tMozBrowser.nl\twww.mozbrowser.nl/forum/search.php?keywords={s}\nmozillians\tMozillians\tmozillians.org/en-US/search/?q={s}\nmsanctuary\tManga Sanctuary\twww.manga-sanctuary.com/recherche.php?keywords={s}\nmsulibrary\tMichigan State University Library\tlib.msu.edu/searchresults/?Ntt={s}\nmusicaneto\tMusicaneto\twww.musicaneto.com/?s={s}\nmusicstack\tMusicStack\twww.musicstack.com/show.cgi?find={s}\nmysongbook\tmySongBook\twww.mysongbook.com/search?utf8=%E2%9C%93&search[type_item]=4&search[name]={s}\nnaijalingo\tNaija Lingo\tnaijalingo.com/search?word={s}\nnatgeokids\tNational Geographic Kids\twww.natgeokids.com/?s=testhttps://www.nationalgeographic.com/search/?q={s}\nnaturespic\tNature's Pic Images\twww.naturespic.com/NewZealand/result_search.asp?search={s}\nnaverdicfr\tNaver Dictionnaire Fr\tdict.naver.com/frkodict/#/search?query={s}\nnerdwallet\tNerdWallet\twww.nerdwallet.com/search/results#q={s}\nnetflixdvd\tNetflix DVD\tdvd.netflix.com/Search?v1={s}\nnewgrounds\tNewgrounds\twww.newgrounds.com/search/summary?suitabilities=etm&terms={s}\nnieuwsblad\tHet Nieuwsblad\twww.nieuwsblad.be/Search/Index.aspx?searchString={s}\nnintendode\tNintendo Deutschland\twww.nintendo.de/Suche-/Suche-299117.html?q={s}&f=147393\nnotdoppler\tNot Doppler\twww.notdoppler.com/search.php?q={s}\nnoteflight\tNoteflight\twww.noteflight.com/public_scores#/search/{s}\nobservador\tobservador\tobservador.pt/pesquisa/?q={s}\nocregister\tOrange County Register\twww.ocregister.com/search/?q={s}&x=0&y=0\noffliberty\tOffliberty\toffliberty.com/#{s}\noliveyoung\tOlive Young\tglobal.oliveyoung.com/display/search?query={s}\nopenbsdman\tman.openbsd.org\tman.openbsd.org/?query={s}&apropos=0&sec=0&arch=default&manpath=OpenBSD-current\nopensource\tOpensource.com\topensource.com/sitewide-search?search_api_views_fulltext={s}\nopenthebox\tOpenthebox\topenthebox.be/search?q={s}&v=t\nopenuserjs\tOpenUserJS\topenuserjs.org/?q={s}\nosmforumnl\tOpenstreetmap forum Netherlands\tcommunity.openstreetmap.org/search?q={s}%20%23communities:nl\nostarrichi\tOstarrichi\twww.ostarrichi.org/dictionary-search.html?search={s}\noutsidemag\tOutside Magazine\twww.outsideonline.com/search/site/{s}\npdqtglobal\tProQuest Dissertations & Theses Global\tfedsearch.proquest.com/search/sru/pqdtglobal?operation=searchRetrieve&version=1.2&maximumRecords=30&query={s}\npennydeals\tbest of deals and coupons\tpennydeals.in/usearch.php?search={s}\nperrypedia\tPerrypedia\twww.perrypedia.proc.org/mediawiki/index.php?search={s}\npetsmartca\tPetSmart Canada\twww.petsmart.ca/search?SearchTerm={s}\nphalcondoc\tPhalcon Docs\tcse.google.com/cse?cx=009733439235723428699:lh9ltjgvdz8&q=validation&oq=validation&gs_l=partner.3...77240.79724.1.80133.10.10.0.0.0.0.325.1627.4j2j1j3.10.0.gsnos,n=13...0.2495j1017187j10..1ac.1.25.partner..10.0.0.XePJcoeor8s#gsc.tab=0&gsc.q={s}&gsc.page=1\nphilpapers\tPhilPapers\tphilpapers.org/s/{s}\nphonearena\tPhone Arena\twww.phonearena.com/search/term/{s}\nphonespell\tPhoneSpell\tphonespell.org/combo.cgi?n={s}\nphotocrati\tPhotocrati\twww.photocrati.com/?s={s}\nplanetmath\tPlanet Math (GitHub repo)\tgithub.com/search?l=TeX&q=org:planetmath+{s}&type=Topics\npoliticoeu\tPolitico EU\twww.politico.eu/?s={s}\npolitifact\tPolitiFact\twww.politifact.com/search/?q={s}\nportalwiki\tPortal Wiki\ttheportalwiki.com/w/index.php?search={s}\npostgresql\tPostgreSQL.org\twww.postgresql.org/search?q={s}&a=1&submit=Search\npoststatus\tPostStatus\tpoststatus.com/?s={s}\npricemania\tPricemania\twww.pricemania.sk/katalog/vyhladavanie/{s}.html\nprimevideo\tAmazon Prime Video\twww.amazon.com/s?url=search-alias=prime-instant-video&field-keywords={s}\nprintables\tPrintables\twww.printables.com/search/models?q={s}\nprotonmail\tProton Mail\tmail.proton.me/u/0/all-mail#keyword={s}\npurplemath\tPurpleMath\tsearch.freefind.com/find.html?id=5014414&pageid=r&mode=ALL&n=0&query={s}\nqueryposts\tQueryPosts\tqueryposts.com/?s={s}\nradioshack\tRadioShack\twww.radioshack.com/search?q={s}\nradiotimes\tRadioTimes\twww.radiotimes.com/search?q={s}\nrailscasts\tRailsCasts\trailscasts.com/?search={s}\nrallypoint\tRallyPoint\twww.rallypoint.com/answers?q={s}\nreactparts\tReact Parts Libraries\treact.parts/?search={s}\nreasonator\tReasonator\ttools.wmflabs.org/reasonator/?find={s}\nreplicante\tLa mirada del replicante\tlamiradadelreplicante.com/?s={s}\nrepubblica\tLa Repubblica\tricerca.repubblica.it/ricerca/repubblica?query={s}\nreviewgeek\tReviewGeek\twww.reviewgeek.com/?s={s}\nrhymebrain\tRhymeBrain\trhymebrain.com/en/What_rhymes_with_{s}.html\nrightscale\tRightScale Docs\tdocs.rightscale.com/search.html?q={s}\nrymrelease\trateyourmusic.com\trateyourmusic.com/search?searchterm={s}&type=l\nsabahlatan\tSabahlatan\tsabahlatan.com/?s={s}\nsahibinden\tsahibinden.com\twww.sahibinden.com/kelime-ile-arama?query_text={s}\nsainsburys\tSainsbury's\twww.sainsburys.co.uk/webapp/wcs/stores/servlet/SearchDisplayView?storeId=10151&searchTerm={s}\nsaltstates\tSaltStack State Modules\tdocs.saltstack.com/en/latest/ref/states/all/salt.states.{s}.html\nsaltystock\tsaltystock\twww.saltystock.com/search.pp?keyword={s}\nsamaritans\tSamaritan's Purse\twww.samaritanspurse.org/?s={s}\nsanalpazar\tSanal Pazar\twww.sanalpazar.com/urunara?criteria={s}\nsandiamesa\tSandia Mesa Animation Studios\tsandiamesa.com/?s={s}\nscholieren\tscholieren.com\twww.scholieren.com/zoek?q={s}\nscottwyden\tScott Wyden Imagery\tscottwyden.com/?s={s}\nsearchcode\tsearchco.de\tsearchco.de/?q={s}\nsecuredrop\tSecureDrop Read the Docs\tsecuredrop.readthedocs.org/en/latest/search.html?q={s}\nsecuritynl\tSecurity.nl\twww.security.nl/zoeken?search={s}\nsenderbase\tSenderBase\twww.senderbase.org/senderbase_queries/detailhost?search_string={s}\nsimilarweb\tSimilarWeb\twww.similarweb.com/website/{s}\nsixdegrees\tSix Degrees of Kanye West\tsixdegreesofkanyewest.com/artist?q={s}\nsketchport\tSketchPort\twww.sketchport.com/search?q={s}\nslideshare\tSlideShare\twww.slideshare.net/search/slideshow?q={s}&submit=post&commit=Search\nsmashwords\tSmashwords\twww.smashwords.com/books/search?query={s}\nsnappygoat\tSnappyGoat\tsnappygoat.com/s/?q={s}\nsoccerwiki\tSoccer Wiki\tsoccerwiki.com/wiki.php?action=search&q={s}&searchType=players\nsonarcloud\tSonarCloud\tsonarcloud.io/explore/projects?search={s}\nsonicretro\tSonic Retro / Sega Retro\tinfo.sonicretro.org/Special:Search?search={s}&go=Go\nsoulflower\tSoul Flower\twww.soul-flower.com/mm5/merchant.mvc?Screen=search&onlyone=1&sort=id.desc&x=0&y=0&Search={s}\nspare-part\tKFZ-Schlachter\tkfz-schlachter.de/Store?q={s}\nsparknotes\tSparkNotes\twww.sparknotes.com/search?q={s}\nsplunkbase\tSplunkbase\tapps.splunk.com/apps/#/search/{s}/page/1\nsqlalchemy\tSQL Alchemy Docs\twww.sqlalchemy.org/docs/search.html?q={s}&check_keywords=yes&area=default\nstackshare\tStackShare\tstackshare.io/search/q={s}\nstacksproj\tThe Stacks project\tstacks.math.columbia.edu/search?query={s}\nstartechat\tStartech Austria\twww.startech.com/de-at/search?search_term={s}\nstartechau\tStartech Australia\twww.startech.com/en-au/search?search_term={s}\nstartechbe\tStartech Belgium\twww.startech.com/en-be/search?search_term={s}\nstartechca\tStartech Canada\twww.startech.com/en-ca/search?search_term={s}\nstartechch\tStartech Switzerland\twww.startech.com/de-ch/search?search_term={s}\nstartechcl\tStartech Chile\twww.startech.com/es-cl/search?search_term={s}\nstartechco\tStartech Colombia\twww.startech.com/es-co/search?search_term={s}\nstartechde\tStartech Germany\twww.startech.com/de-de/search?search_term={s}\nstartechdk\tStartech Denmark\twww.startech.com/en-dk/search?search_term={s}\nstarteches\tStartech Spain\twww.startech.com/es-es/search?search_term={s}\nstartecheu\tStartech Europe\twww.startech.com/en-eu/search?search_term={s}\nstartechfi\tStartech Finland\twww.startech.com/en-fi/search?search_term={s}\nstartechfr\tStartech France\twww.startech.com/fr-fr/search?search_term={s}\nstartechie\tStartech Republic of Ireland\twww.startech.com/en-ie/search?search_term={s}\nstartechit\tStartech Italy\twww.startech.com/it-it/search?search_term={s}\nstartechjp\tStartech Japan\twww.startech.com/ja-jp/search?search_term={s}\nstartechmx\tStartech Mexico\twww.startech.com/es-mx/search?search_term={s}\nstartechnl\tStartech Netherlands\twww.startech.com/nl-nl/search?search_term={s}\nstartechnz\tStartech New Zealand\twww.startech.com/en-nz/search?search_term={s}\nstartechpe\tStartech Peru\twww.startech.com/es-pe/search?search_term={s}\nstartechse\tStartech Sweden\twww.startech.com/sv-se/search?search_term={s}\nstartechsg\tStartech Singapore\twww.startech.com/en-sg/search?search_term={s}\nstartechuk\tStartech United Kingdom\twww.startech.com/en-gb/search?search_term={s}\nstarticket\tStarticket\twww.starticket.ch/de/suche?_csquery={s}\nstdtplnlmn\tStadtplan Ilmenau\tstadtplan-ilmenau.de/?query={s}\nsteimatzky\tSteimatzky\twww.steimatzky.co.il/Steimatzky/Pages/SearchResult.aspx?SearchType=Simple&SearchSimpleText={s}\nstilltasty\tStillTasty\tstilltasty.com/Search?q={s}\nstortinget\tStortinget\twww.stortinget.no/no/sok/?query={s}\nstudybible\tStudy bible\tstudybible.info/YLT/{s}\nsubnautica\tSubnautica Wiki\twiki.subnautica.com/sn/?search={s}&title=Special%3ASearch\nsummitpost\tSummitPost\twww.summitpost.org/object_list.php?object_type=0&object_name_0={s}&page=1\ntabcrawler\tTabcrawler\ttabcrawler.com/search/{s}\ntagesschau\tTagesschau\twww.tagesschau.de/suche#/all/1/?searchText={s}\ntageswoche\tTageswoche\twww.tageswoche.ch/search/?q={s}\ntechnetlib\tMicrosoft TechNet Library\tsocial.technet.microsoft.com/search/en-us/?query={s}#refinementChanges=85\ntechnobyte\tTechnobyte\twww.technobyte.org/?s={s}\ntechrights\tTechRights\ttechrights.org/wiki/index.php/Special:Search?search={s}&fulltext=Search\ntechtips4u\tTechTips4U\twww.techtips4u.com/?s={s}\nteknofiyat\tTeknoFiyat\twww.teknofiyat.com/?search={s}\nteknoseyir\tTeknoSeyir\tteknoseyir.com/?s={s}\ntheitdepot\tThe IT Depot\twww.theitdepot.com/search.html?keywords={s}\nthetoptens\tTheTopTens\twww.thetoptens.com/search.asp?q={s}\nthoriummod\tOfficial Thorium Mod Wiki\tthoriummod.wiki.gg/index.php?search={s}\ntimhortons\tTim Hortons\twww.timhortons.com/ca/en/search/search-results.php?q={s}\ntokyonoise\tTokyoNoise\twww.tokyonoise.net/cerca.php?s={s}&p=1\ntonymacx86\ttonymacx86\twww.tonymacx86.com/search/48223690/?q={s}&o=date\ntoptenrevs\tTopTenReviews\twww.toptenreviews.com/search/?q={s}\ntoutvendre\tToutVendre\twww.toutvendre.fr/s?k={s}\ntrademarks\tTrademarkia\twww.trademarkia.com/trademarks-search.aspx?tn={s}\ntraxsource\tTraxsource\twww.traxsource.com/search?term={s}\ntrendmicro\tTrend Micro\twww.trendmicro.com/en_us/common/cse.html#?cludoquery={s}\ntrulytexan\tTruly Texan\twww.trulytexan.com/?{s}\ntrustpilot\tTrustpilot\twww.trustpilot.com/search?query={s}\ntuttocitta\tTuttoCitta\twww.tuttocitta.it/mappe/{s}\ntwitchbots\tTwitch Bit Directory\ttwitchbots.info/check?username={s}\ntwitchchat\tTwitch Chat\twww.twitch.tv/{s}/chat?popout=\nuserstyles\tUserstyles\tuserstyles.org/styles/browse/all/{s}\nveganistan\tVeganistan\tveganistan.se/search/innehall/{s}\nvertalennu\tVertalen.nu\twww.vertalen.nu/vertaal?vertaal={s}&van=en&naar=nl\nvimscripts\tVim Scripts\twww.vim.org/scripts/script_search_results.php?keywords={s}&script_type=&order_by=rating&direction=descending&search=search\nwaitbutwhy\tWait But Why\twaitbutwhy.com/?s={s}\nwatchcount\tWatchCount.com\twww.watchcount.com/completed.php?bkw={s}&bcat=0&bcts=&sfsb=Show+Me!&csbin=all&cssrt=ts&bslr=&bnp=&bxp=\nweatherbug\tWeatherBug\tweather.weatherbug.com/Common/SearchResults.html?loc={s}&nav_section=1&zcode=z6169&lang_id=en-us&country=US&x=0&y=0&is_search=true\nwebcrawler\tWebCrawler\twww.webcrawler.com/serp?q={s}\nwebstagram\tWebstagram\tweb.stagram.com/search/{s}\nwebutation\tWebutation\twww.webutations.org/go/review/{s}\nwebxiconen\tWebxicon -> English\twebxicon.org/search.php?l=-1&l2=3&q={s}\nwebxiconfi webxiconsu\tWebxicon -> Finnish\twebxicon.org/search.php?l=-1&l2=17&q={s}\nwebxiconse webxiconsv\tWebxicon -> Swedish\twebxicon.org/search.php?l=-1&l2=15&q={s}\nweeronline\tWeeronline\twww.weeronline.nl/Go/Search/SearchResults?searchCriteria={s}&pageIndex=0&searchAction=WeatherInformation\nwerstreamt\tWerStreamt.es\twww.werstreamt.es/filme-serien?q={s}\nwhoscalltw\tWhoscall TW\twhoscall.com/en-US/tw/{s}\nwikimodule\tWikipedia Modules\ten.wikipedia.org/wiki/Module:{s}\nwikisearch\tWikiSpaces\twww.wiki.com/results1.htm?q={s}\nwikizimbra\tZimbra wiki\twiki.zimbra.com/index.php?search={s}\nwirecutter\tThe Wirecutter\tthewirecutter.com/search/?s={s}\nworkcircle\tWorkcircle\twww.workcircle.com/jobs/?search=1&query={s}\nworldatlas\tWorld Atlas\twww.worldatlas.com/search?q={s}\nwpackagist\tWordPress Packagist\twpackagist.org/search?q={s}&type=any&search=\nyahoofinau\tYahoo Finance Australia\tau.finance.yahoo.com/quote/{s}\nzabasearch\tZabasearch\twww.zabasearch.com/people/{s}\nabcnotation\tabcnotation.com\tabcnotation.com/searchTunes?q={s}&f=c&o=a&s=0\naccuweather\tAccuWeather\twww.accuweather.com/us-city-list.asp?zipcode={s}\nactivestate\tActiveState.com\twww.activestate.com/search/index.html?q={s}#1013\naddtopocket\tAdd to Pocket\tgetpocket.com/edit?url={s}\nalbumartdvd\tAlbumart (DVD)\twww.albumart.org/index.php?skey={s}&itempage=1&newsearch=1&searchindex=DVD\nallacronyms\tAll Acronyms\twww.allacronyms.com/{s}\nalternatenl\tAlternate Nederland\twww.alternate.nl/html/search.html?query={s}\nanimefiller\tAnime Filler List\twww.animefillerlist.com/search/node/{s}\nanimelyrics\tAnimeLyrics\twww.animelyrics.com/search.php?q={s}\napert-en-es\tApertium (English to Spanish)\twww.apertium.org/index.spa.html?dir=eng-spa&q={s}#translation\napidockruby\tAPIdock\tapidock.com/ruby/search/quick?query={s}\napplerealty\tApple Realty\tapplesold.com/search?q={s}\napps.splunk\tapps.splunk.com\tapps.splunk.com/apps/#/search/{s}\narcadeotaku\tArcade Otaku Wiki\twiki.arcadeotaku.com/index.php?search={s}\narchivedmoe\tArchived.Moe\tarchived.moe/_/search/text/{s}\narchiveteam\tArchive Team Wiki\twww.archiveteam.org/index.php?title=Special:Search&search={s}&fulltext=Search\narrow-wikia\tArrowverse Wikia\tarrow.wikia.com/wiki/Special:Search?query={s}\naskapatient\tAskaPatient.com\twww.askapatient.com/searchresults.asp?searchField={s}\naudiobookjp\taudiobookjp\taudiobook.jp/search?q={s}\naudiojungle\tAudioJungle\taudiojungle.net/search?utf8=%E2%9C%93&term={s}\navatarpress\tAvatar Press\twww.avatarpress.com/?s={s}\nbeautypedia\tBeautypedia\twww.beautypedia.com/skin-care-reviews/?Ntt={s}\nbeforeiplay\tBefore I Play\tbeforeiplay.com/index.php?search={s}\nbergfreunde\tBergfreunde\twww.bergfreunde.de/s/*/?searchparam={s}\nbibleserver\tbibleserver.com\tbibleserver.com/search/LUT/{s}/1\nbiblionetka\tBiblionetka.pl\twww.biblionetka.pl/search.aspx?searchType=book_catalog&searchPhrase={s}\nborderlands\tBorderlands Wiki\tborderlands.wikia.com/wiki/Special:Search?query={s}\nbostonglobe\tBoston Globe\twww.bostonglobe.com/queryResult/search?q={s}\nbrainyquote\tBrainyQuote\twww.brainyquote.com/search_results.html?q={s}\nbrettspiele\tBrettspiel Angebote\twww.brettspiel-angebote.de/spiele/?s={s}&t=\nbudgetbytes\tBudget Bytes\twww.budgetbytes.com/?s={s}\nbulletproof\tBulletproof blog\tblog.bulletproof.com/?s={s}\ncajunlyrics\tCajunLyrics\twww.cajunlyrics.com/?page=search&word={s}\ncardkingdom\tCardKingdom\twww.cardkingdom.com/catalog/search?search=header&filter[name]={s}\nccgrreviews\tChrist Centered Gamer Reviews\twww.christcenteredgamer.com/index.php/component/search/?searchword={s}&ordering=newest&searchphrase=all&areas[0]=blogs\nchakraforum\tThe Chakra Project\tchakraos.org/forum/search.php?action=search&keywords={s}&author=&search_in=0&sort_by=0&sort_dir=DESC&show_as=topics&search=Submit\ncheezburger\tCheezburger\tsearch.cheezburger.com/?q={s}\nchemicalize\tChemicalize\twww.chemicalize.org/structure/#!mol={s}&source=fp\nchimerarevo\tChimera Revo\twww.chimerarevo.com/search/{s}\ncocklestorm\tCocklestorm Fencing Ltd\twww.cocklestorm.com/catalogsearch/result/?q={s}\ncodeweavers\tCodeweavers\twww.codeweavers.com/compatibility/search/?name={s}\ncollocation\tOnline Oxford Collocation Dictionary\toxforddictionary.so8848.com/search1?word={s}\ncomicrocket\tComic Rocket\twww.comic-rocket.com/search?q={s}\ncommitstrip\tCommit Strip\twww.commitstrip.com/?s={s}\nconsumerlab\tConsumerLab.com\twww.consumerlab.com/Search/{s}\ncoolinarika\tCoolinarika\twww.coolinarika.com/recepti/pretrazivanje/?upit={s}\ncouponcabin\tCouponCabin\twww.couponcabin.com/ps/{s}/1/\ncourrierint\tCourrier International\twww.courrierinternational.com/search/result/{s}\ncreativecow\tCreative Cow Forums\tcreativecow.net/forums/search/{s}/\ncrowdsupply\tCrowdSupply\twww.crowdsupply.com/search?q={s}\ncrunchyroll\tCrunchyRoll\twww.crunchyroll.com/search?q={s}\ndacardworld\tDave & Adam's\twww.dacardworld.com/search?Search={s}\ndandyfellow\tDandy Fellow\twww.dandyfellow.com/search/{s}\ndatablogger\tData Blogger\twww.data-blogger.com/?s={s}&submit=Search\ndavesgarden\tDave's Garden\tdavesgarden.com/sitewidesearch.php?q={s}\ndavidnesher\tDavid Nesher Blog\tdavidnesher.com.ar/?q={s}:\ndealspricer\tDealsPricer\twww.dealspricer.com/search?q={s}\ndecathlonfr\tDecathlon France\twww.decathlon.fr/Acheter/{s}\ndecathlonit\tDecathlon Italia\twww.decathlon.it/Comprare/{s}\nderstandard\tderStandard.at\twww.derstandard.at/search?query={s}\ndestructoid\tDestructoid\twww.destructoid.com/search.phtml?q={s}\ndivinipedia\tDivinipedia\tkidicarus.wikia.com/wiki/Special:Search?search={s}\ndmaciasblog\tdmaciasblog\tdmaciasblog.com/?s={s}\ndocs.splunk\tSplunk Docs\tdocs.splunk.com/Special:SplunkSearch/docs?q={s}\ndocumentary\tDocumentary Heaven\tdocumentaryheaven.com/find/?q={s}\ndougscripts\tDoug's AppleScripts for iTunes\tdougscripts.com/itunes/itinfo/searchform.php?my_srch_term={s}\ndreamincode\tDream In Code\twww.dreamincode.net/forums/index.php?app=core&module=search&section=search&do=quick_search&search_app=core&fromsearch=1&search_term={s}&search_app=forums\neclipsewiki\tEclipse Wiki (Eclipsepedia)\twiki.eclipse.org/index.php?search={s}&fulltext=search\nelixirforum\telixirforum.com\telixirforum.com/search?q={s}\nexplainxkcd\texplain xkcd\twww.explainxkcd.com/wiki/index.php?search={s}\nfantasylife\tFantasy Life Wikia\tfantasy-life.wikia.com/wiki/{s}\nfettrechner\tFettrechner\twww.fettrechner.de/cgi-bin/kalorientabelle.pl?t=temsearch&sort=BEZEICHNUNG&f=*RUBRIK,*SUCHBEGRIFFE,*BEZEICHNUNG,*HERSTELLER&f1=HERSTELLER&start=1&dif=50&c={s}\nfibercables\tFiberCables.com\twww.fibercables.com/search?q={s}\nfindanyfilm\tFindAnyFilm\twww.findanyfilm.com/search?term={s}\nfinecooking\tFIne Cooking\twww.finecooking.com/?s={s}\nfontlibrary\tFont Library\tfontlibrary.org/en/search?query={s}\nfoodnetwork\tFood Network\twww.foodnetwork.com/search/delegate.do?fnSearchString={s}&fnSearchType=site\nfragrantica\tFragrantica\twww.fragrantica.com/search/?q={s}\nfuraffinity\tFurAffinity\twww.furaffinity.net/search/?q={s}\ngenereviews\tGeneReviews\twww.ncbi.nlm.nih.gov/books/n/gene/?term={s}\ngenickbruch\tGenickbruch.com\tgenickbruch.com/index.php?befehl=suche&sname={s}\ngetabstract\tgetAbstract\twww.getabstract.com/en/search?initial=true&query={s}\ngetlinkinfo\tGetLinkInfo\twww.getlinkinfo.com/info?link={s}\ngfycatdepot\t/r/GfycatDepot\twww.reddit.com/r/GfycatDepot/search?q={s}&restrict_sr=on&sort=relevance&t=all\ngithubstars\tGitHub Stars\tgithub.com/stars?q={s}\ngraphhopper\tGraphHopper Maps\tgraphhopper.com/maps/?point={s}\ngrottopress\tGrottoPress\twww.grottopress.com/?s={s}\ngunstreamer\tGun Streamer\tgunstreamer.com/search?q=Test&idx=videos&p=0&keyword={s}\nhandytarife\thandytarife.de\twww.handytarife.de/?q={s}\nharrypotter\tHarry Potter wiki\tharrypotter.wikia.com/wiki/Special:Search?query={s}\nhaskellwiki\tHaskell Wiki\twww.haskell.org/haskellwiki/Special:Search/{s}\nhumbledeals\tHumble Bundle\twww.humblebundle.com/store/search?sort=discount&search={s}\nicaruspedia\tIcaruspedia\twww.kidicaruswiki.org/index.php?title=Special:Search&search={s}\niconarchive\tIconArchive\twww.iconarchive.com/tag/{s}\niltasanomat\tIlta-Sanomat\tiltasanomat.fi/haku/?search-term={s}\nimpericonde\tImpericon(de)\twww.impericon.com/de/advancedsearch/result/?q={s}\nimpericonuk\tImpericon(uk)\twww.impericon.com/uk/advancedsearch/result/?q={s}\nindependent\tThe Independent\twww.independent.co.uk/search/simple.do?destinationSectionUniqueName=search&publicationName=ind&searchString={s}\nintheclouds\tINTHECLOUDS\tintheclouds.io/search?q={s}\nironmongery\tIronmongery Direct\twww.ironmongerydirect.co.uk/search?query={s}\njavalibhunt\tJava LibHunt\tjava.libhunt.com/search?query={s}\njustwalkers\tJust Walkers\tjustwalkers.com/catalogsearch/result/?q={s}\njustwatchau\tJustWatch AU\twww.justwatch.com/au/search?q={s}\njustwatchde\tjustwatch german\twww.justwatch.com/de/Suche?q={s}\njustwatchfi\tJustwatch (Finnish)\twww.justwatch.com/fi/search?q={s}\njustwatchuk\tJustWatch UK\twww.justwatch.com/uk/search?q={s}\nkamelopedia\tKamelopedia\tkamelopedia.mormo.org/index.php?title=Spezial:Suche&search={s}&button=Senden\nkorrekturen\tkorrekturen.de\twww.korrekturen.de/suche/searcher.php?q={s}\nkotlinlinks\tKotlin Links\tkotlin.link/?q={s}\nkreativfont\tKreativ Font\twww.kreativfont.com/?s={s}\nlearngaelic\tLearnGaelic.net\twww.learngaelic.net/dictionary/index.jsp?slang=both&wholeword=false&abairt={s}\nlifehacking\tLifehacking\tlifehacking.nl/?s={s}\nlinternaute\tlinternaute\twww.linternaute.com/encyclopedie/recherche/?f_libelle={s}\nliquidation\tLiquidation\twww.liquidation.com/auction/search?cmd=keyword&searchparam_words={s}&flag=new\nliquidpedia\tLiquidpedia\twiki.teamliquid.net/starcraft2/index.php?title=Special:Search&search={s}&go=Go\nmaakjetaart\tMaak Je Taart\twww.maakjetaart.nl/advanced_search_result.php?search_in_description=0&keywords={s}\nmacobserver\tThe Mac Observer\twww.macobserver.com/?s={s}\nmajorsbooks\tMajors Books\twww.majorsbooks.com/search/?searchQuery={s}\nmakeupalley\tMakeupAlley\twww.makeupalley.com/search.asp?q={s}&x=0&y=0\nmarineparts\tMarinePartsSource\twww.marinepartssource.com/catalogsearch/result/?q={s}\nmarktplaats\tMarktplaats\twww.marktplaats.nl/z.html?query={s}\nmddatapacks mrdatapacks\tModrinth (Datapacks)\tmodrinth.com/datapacks?q={s}\nmedlineplus\tMedlinePlus\tvsearch.nlm.nih.gov/vivisimo/cgi-bin/query-meta?v:project=medlineplus&query={s}\nmercurynews\tMercury News\twww.mercurynews.com/circare/html/sca_template.jsp?runSearch=true&query={s}&searchButton.x=0&searchButton.y=0&searchButton=Search&view=entiresitesppublished\nmetacrawler\tMetaCrawler\twww.metacrawler.com/search/web?q={s}\nmetroidwiki\tMetroid Wiki\twww.metroidwiki.org/w/index.php?title=Special:Search&search={s}\nmichaelispt\tMichaelis English - Portuguese\tmichaelis.uol.com.br/busca?r=1&f=1&t=0&palavra={s}\nmicrocenter\tMicro Center\twww.microcenter.com/search/search_results.phtml?Ntt={s}\nmobilegeeks\tMobile Geeks\twww.mobilegeeks.com/?s={s}\nmodulargrid\tModularGrid\twww.modulargrid.net/e/modules/browser?SearchName={s}\nmorningstar\tMorningstar Search\twww.morningstar.com/search?query={s}\nmoviepilotm\tMoviepilot Mobile\tm.moviepilot.de/suche?utf8=%E2%9C%93&q={s}\nmtgotraders\tMTGO Traders\twww.mtgotraders.com/store/search.php?q={s}&x=0&y=0\nmusikazblai\tMusikazblai Euskaraz\teu.musikazblai.com/foro/search.php?q={s}\nmuusikoiden\tMuusikoiden.net\tmuusikoiden.net/tori/haku.php?keyword={s}&title_only=0&location=all&province=&city=&type=all&price_min=&price_max=&category=all&with_image=0\nmuycomputer\tMuyComputer\twww.muycomputer.com/?s={s}\nmyallsearch\tMyAllSearch\twww.myallsearch.com/Web/{s}.html\nnatobserver nationalobserver\tNational Observer\twww.nationalobserver.com/search?keywords={s}\nnetcore2api\t.NET API Browser - .NET Core 2.0\tdocs.microsoft.com/en-us/dotnet/api/?view=netcore-2.0&term={s}\nnetzpolitik\tNetzpolitik.org\tnetzpolitik.org/?s={s}\nnewsarchive\tGoogle News Archive\twww.google.com/#q={s}&hl=en&tbm=nws&prmd=imvnsfd&source=lnt&tbs=ar:1&sa=X&ei=UJrnT8LwO8Sf6QGHmIjhDg&ved=0CCcQpwUoBQ&bav=on.2,or.r_gc.r_pw.r_cp.r_qf.,cf.osb&fp=3c6a142c5aa1edc2&biw=1366&bih=706\nnewsjournal\tThe News Journal\twww.delawareonline.com/search/{s}/\nnihongodict\tNihongoDict\twww.nihongodict.com/?s={s}\nnordicnames\tNordic Names Wiki\twww.nordicnames.de/w/index.php?title=Special:Search&search={s}\nnyheteridag\tNyheter Idag\tnyheteridag.se/?s={s}\nnzlibraries\tNew Zealand Libraries' Catalogue\ttepuna.on.worldcat.org/external-search?queryString={s}\nofficedepot\tOfficeDepot\twww.officedepot.com/catalog/search.do?Ntt={s}\nopenbsdmisc\tOpenBSD misc list\tmarc.info/?l=openbsd-misc&w=2&r=1&s={s}&q=b\nopenclipart\tOpenClipart\topenclipart.org/search/?query={s}\nopensecrets\tOpenSecrets.org\twww.opensecrets.org/usearch/?q={s}\noreillyauto\tO'Reilly Auto Parts\twww.oreillyauto.com/search/?q={s}\nosmrelation\tOpenStreetMap Relation\twww.openstreetmap.org/relation/{s}\nowgamepedia\tOverwatch Gamepedia\toverwatch.gamepedia.com/index.php?search={s}&title=Special:Search&go=Go\npagesjaunes\tPages Jaunes\twww.pagesjaunes.fr/annuaire/chercherlespros?quoiqui={s}&monochamp={s}\nparisreview\tThe Paris Review\twww.theparisreview.org/search?q={s}\npepperplate\tPepperplate\twww.pepperplate.com/search/?text={s}\nperezhilton\tPerezHilton\tperezhilton.com/?s={s}\nperfectgame\tPerfect Game\twww.perfectgame.org/Search.aspx?search={s}\nphotobucket\tPhotoBucket.com\tphotobucket.com/images/{s}/\npianostreet\tPianostreet\twww.pianostreet.com/index_sr.php?q={s}\npiratenwiki\tWiki der Piratenpartei Deutschland\twiki.piratenpartei.de/Spezial:Suche?search={s}&fulltext=Suchen\npiratetimes\tPirate Times\tpiratetimes.net/?s={s}&submit=Search\nplanetdepos\tPlanet Depos\tplanetdepos.com/?s={s}\nplaygrounds\tCustom Playground Equipment\twww.customplaygroundequipment.com/search?search={s}\npluralsight\tPluralsight\twww.pluralsight.com/search/?searchTerm={s}\npocketgamer\tPocket Gamer\twww.pocketgamer.co.uk/latest.asp?srch={s}\npotterybarn\tPottery Barn\twww.potterybarn.com/search/results.html?words={s}\npricerunner\tPriceRunner\twww.pricerunner.se/results?q={s}\nprotocolsio\tProtocols.io\tprotocols.io/search?key={s}\nprotondrive\tProton Drive\tdrive.proton.me/search#q={s}\npsimplified\tProgramming Simplified\twww.programmingsimplified.com/search/node/{s}\npsnprofiles\tPSN Profiles\tpsnprofiles.com/search/games?q={s}\nrapidonline\tRapid Online\twww.rapidonline.com/Catalogue/Search?Query={s}\nrecordclick\tRecordClick\trecordclick.com/?s={s}&x=0&y=0\nredensarten\tRedensarten-Index\twww.redensarten-index.de/suche.php?suchbegriff={s}&bool=relevanz&gawoe=an&suchspalte[]=rart_ou&suchspalte[]=rart_varianten_ou\nretailmenot\tRetailgMeNot\twww.retailmenot.com/view/{s}\nreversoiten\tReverso DIctionary\tdictionary.reverso.net/italian-english/{s}\nrobotreview\tRobotReview\trobot-review.ru/search?q={s}\nrocketbeans\tRocket Beans TV\twww.rocketbeans.tv/?s={s}\nrubytoolbox\tRuby Toolbox\twww.ruby-toolbox.com/search?utf8=%E2%9C%93&q={s}\nsalixforums\tSalixOS Forums\twww.salixos.org/forum/search.php?keywords={s}\nscienceblog\tScienceBlog.com\tscienceblog.com/?s={s}\nscratchwiki\tScratch Wiki\twiki.scratch.mit.edu/w/index.php?search={s}&fulltext=Search&title=Special:Search\nsearchworks\tSearchWorks (SULAIR)\tsearchworks.stanford.edu/?q={s}&search_field=search\nsearsoutlet\tSears Outlet\twww.searsoutlet.com/d/products.jsp?md=srh_md&stxt={s}\nseriouseats\tSerious Eats\twww.seriouseats.com/search?term={s}&site=all\nsilvergames\tSilvergames.com\twww.silvergames.com/en/s?q={s}\nsimplyhired\tSimplyHired\twww.simplyhired.com/a/jobs/list/q-{s}\nsimplyscuba\tSimply Scuba\twww.simplyscuba.com/pages/search-results-page?q={s}\nsmartsearch\tSmartSearch\tsmartsearch.altervista.org/?q={s}\nsmithsonian\tSmithsonian\tsi.edu/sisearch?edan_q={s}\nsnappywords\tSnappy Words\twww.snappywords.com/?lookup={s}\nsocialblade\tSocialblade\tsocialblade.com/search/{s}\nsockandmore\tSocks & More\twww.socksandmore.dk/catalogsearch/result/?q={s}\nsocompanies\tStackOverflow Companies\tstackoverflow.com/jobs/companies?q={s}\nsongmeaning\tSongmeaning\twww.songmeanings.net/query/?q={s}&type=artists&page=1&start=0&mm=1&pp=20&b=Go\nsourcewatch\tSourceWatch\twww.sourcewatch.org/index.php?search={s}&title=Special:Search\nspieletipps\tSpieletipss\twww.spieletipps.de/suche/?keyword={s}\nspoonacular\tspoonacular\tspoonacular.com/{s}\nstacksocial\tStack Social\tstacksocial.com/search?utf8=%E2%9C%93&query={s}\nstartupjobs\tStartup Jobs\tstartup.jobs/?q={s}\nstationsweb\tStationsweb\twww.stationsweb.nl/stationlijst.asp?station={s}\nsteamcharts\tSteam Charts\tsteamcharts.com/search/?q={s}\nsteammarket\tSteam Community Market\tsteamcommunity.com/market/search?q={s}\nsteamprices\tSteam Prices\twww.steamprices.com/us/search?{s}\nsteamtrades\tSteam Trades\twww.steamtrades.com/forum/search/{s}\nsthlmbibbla\tStockholms stadsbibliotek\tbiblioteket.stockholm.se/sok?freetext={s}\nstockcharts\tStockCharts\tstockcharts.com/h-sc/ui?s={s}&p=D&yr=0&mn=6&dy=0\nsubetashops\tSubeta\tsubeta.net/user_shops.php/search/shops/{s}\nsuconlavite\tSuconlavite.it\twww.suconlavite.it/?s={s}\nsunnysports\tSunnySports\twww.sunnysports.com/search?searchinfo={s}\nsurveygizmo\tSurveyGizmo help\thelp.surveygizmo.com/help/search/?phrase={s}\nsweetsearch\tSweetSearch4me\tsweetsearch.com/search?q={s}\ntelefonbuch\tDas Telefonbuch\twww.dastelefonbuch.de/?pid=OpenSearch&cmd=search&kw={s}\ntfdacronyms\tThe Free Dictionary (Acronyms)\tacronyms.thefreedictionary.com/{s}\ntheatlantic\tThe Atlantic\twww.theatlantic.com/search/?q={s}\nthefastmode\tTheFastMode\twww.thefastmode.com/site-search?q={s}\nthemeforest\tThemeForest\tthemeforest.net/search?utf8=%E2%9C%93&term={s}\nthinkwikide\tthinkwiki.de\tthinkwiki.de/index.php?search={s}\nthrustcurve\tThrustCurve Hobby Rocket Motor Data\twww.thrustcurve.org/motorsearch.jsp?designation={s}\ntigerdirect\tTigerDirect\twww.tigerdirect.com/applications/SearchTools/search.asp?keywords={s}\ntn-annonces\tTunisie Annonces\twww.tunisie-annonce.com/search.asp?q={s}\ntoucharcade\tTouch Arcade\ttoucharcade.com/?s={s}\ntouslesprix\tTouslesprix.com\twww.touslesprix.com/achat,{s}.html\ntravelgator\tTravelGator\twww.travelgator.com/en/search/?locationquery={s}\ntripadvisor\tTrip Advisor\twww.tripadvisor.com/Search?q={s}&sub-search=Go\ntrovaprezzi\tTrovaprezzi.it\twww.trovaprezzi.it/categoria.aspx?libera={s}&id=-1&prezzomin=&prezzomax=\ntudogostoso\tTudo Gostoso\twww.tudogostoso.com.br/busca?q={s}\ntvspielfilm\tTV Spielfilm\twww.tvspielfilm.de/suche/?q={s}\nubuntuchina\tUbuntu China Forum\tforum.ubuntu.org.cn/search.php?keywords={s}\nubuntuusers\tUbuntuusers\tubuntuusers.de/search/?query={s}&area=all\nultrastares\tUltrastar Espana\tultrastar-es.org/en/canciones?busqueda={s}\nunlimitedbr\tKindle Unlimited Brasil\twww.amazon.com.br/s?k={s}&i=digital-text\nusaspending\tusaspending.gov\twww.usaspending.gov/search?form_fields={\"search_term\":\"{s}\"}\nvalidatecss\tCSS Validation Service\tjigsaw.w3.org/css-validator/validator?uri={s}&profile=css3&usermedium=all&warning=1&vextwarning=&lang=en\nvalidatornu\tValidator.nu\tvalidator.nu/?doc={s}\nvectorlogos\tVectorLogoZone\twww.vectorlogo.zone/q={s}\nvectorspace\tVectorspace AI\tvectorspace.ai/recommend/app/crypto_discover?query={s}\nventurebeat\tVentureBeat\tventurebeat.com/?s={s}\nvoteformost\tvoteformost\tvoteformost.net/?s={s}\nwaterstones\tWaterstones\twww.waterstones.com/books/search/term/{s}\nweathforyou\tWeather For You\twww.weatherforyou.com/reports/index.php?forecast=zandh&pands={s}&Submit=Get+Weather\nwiki.splunk\twiki.splunk.com\twiki.splunk.com/Special:SplunkSearch/wiki?q={s}\nwikianswers\tWikiAnswers\tanswers.wikia.com/wiki/Special:Search?search={s}&fulltext=Search&ns0=1&ns112=1&ns500=1&ns502=1\nwindowparts\tWindowParts\twww.windowparts.co.uk/catalogsearch/result/?q={s}\nwoerterbuch\twoerterbuch.info\twww.woerterbuch.info/?query={s}\nwordcentral\tMerriam-Webster's Word Central\twordcentral.com/cgi-bin/student?book=Student&va={s}\nwowarmoryeu wowbattlenet\tWOW Armory (EU)\teu.battle.net/wow/en/search?q={s}\nwowprogress\tWoWProgress\twww.wowprogress.com/search?q={s}\nwrighttools\tWright Tools\twright.tools/en/stable/search.html?q={s}&check_keywords=yes&area=default\n4x4community\t4x4 Community\twww.4x4community.co.za/forum/threadloom/threadloom.php?query={s}\nallerstorfer\tAllerstorfer.at\twww.allerstorfer.at/?s={s}\nandroidpitfr\tAndroidPit (Fr)\twww.androidpit.fr/search?st={s}\napidockrails\tAPIDock - Rails\tapidock.com/rails/search/quick?query={s}\nappledailytw\tApple Daily (Taiwan)\ttw.appledaily.com/search/result?querystrS={s}\napplediscuss\tApple Discussions\tdiscussions.apple.com/search?source=aml&origin=asc_serp&q={s}\napplefritter\tApplefritter\twww.applefritter.com/search/node/{s}\nappleinsider\tAppleInsider\tappleinsider.com/search/{s}\napplesupport applesoftware\tApple Support\tsupport.apple.com/kb/index?page=search&product=&q={s}\narchpackages\tArchLinux Package Search\twww.archlinux.org/packages/?q={s}\nasapsupplies\tA.S.A.P. Supplies\twww.asap-supplies.com/catalogsearch/result/?q={s}\naudiofanzine\tAudiofanzine\tfr.audiofanzine.com/recherche/{s}.html\naudionetwork\tAudio Network\twww.audionetwork.com/show-production-results.aspx?stype=4&keywords={s}\nautoanything\tAutoAnything\twww.autoanything.com/shop/{s}\nawesomenauts\tAwesomenauts Wiki\tawesomenauts.gamepedia.com/index.php?title=Special:Search&profile=default&search={s}&fulltext=Search\nbeautyheaven\tBeautyheaven\twww.beautyheaven.com.au/search?term={s}\nbeeradvocate\tBeerAdvocate\twww.beeradvocate.com/search/?q={s}\nbitesizegcse\tBBC GCSE Bitesize\twww.bbc.co.uk/schools/gcsebitesize/search/index.shtml?scope=gcsebitesize_include&q={s}\nbookcrossing\tBookCrossing\tbookcrossing.by/books?find={s}\nbountysource\tBountysource\twww.bountysource.com/search?query={s}\nbricklinkcat\tBricklink Catalog\twww.bricklink.com/catalogList.asp?q={s}\ncaranddriver\tCar and Driver\tcaranddriver.com/search/{s}\ncashoverflow\tCashOverflow\twww.cashoverflow.in/?s={s}\nchampssports\tChamps Sports\twww.champssports.com/_-_/keyword-{s}\ncheatography\tCheatography\twww.cheatography.com/explore/search/?q={s}\nclashofclans\tClash of Clans\tclashofclans.wikia.com/wiki/Special:Search?search={s}&fulltext=Search&ns0=1&ns14=1#\ncoastercrazy\tCoasterCrazy\twww.coastercrazy.com/forums/search.php?keywords={s}\ncollegeboard\tCollegeBoard\twww.collegeboard.org/search?tp=usearch&x=15&x1=t4&y=13&searchType=site&word={s}\ncomparegames\tCompare Games\twww.comparegames.com.br/comprar/{s}\ncomputrabajo\tCompuTrabajo\twww.computrabajo.com.ar/ofertas-de-trabajo/?q={s}\ncouponsurfer\tCouponSurfer\twww.couponsurfer.com/coupon_search.cfm?q={s}\ncowboylyrics\tCowboy Lyrics\twww.cowboylyrics.com/search.html?q={s}\ndailywriting\tDailyWritingTips\twww.dailywritingtips.com/?s={s}\ndebianforums\tDebian Forums\tforums.debian.net/search.php?keywords={s}\ndebianizzati\tForum Debianizzati.org\tforum.debianizzati.org/search.php?keywords={s}\ndemocracynow\tDemocracy Now!\twww.democracynow.org/search?query={s}\ndictzonespma\tDictZone spanyol-magyar\tdictzone.com/spanyol-magyar-szotar/{s}\ndraftexpress\tDraftExpress\twww.draftexpress.com/search/term/{s}\ndragonflyman\tDragonFly BSD Manual Pages\tleaf.dragonflybsd.org/cgi/web-man?command={s}\neasymerchant\tEasyMerchant\twww.easymerchant.co.uk/?product_cat=&s={s}&post_type=product\nelconjugador\tEl conjugador\twww.elconjugador.com/conjugaison/verbe/espagnol/{s}.html\nempregosaqui\tEmpregos Aqui\twww.empregosaqui.com.br/?s={s}\nendlessphere\tendless-sphere\tendless-sphere.com/forums/?q{s}\nfallenlondon\tFallen London wiki\tfallenlondon.wikia.com/wiki/Special:Search?search={s}&fulltext=Search\nfilmaffinity\tFilmAffinity\twww.filmaffinity.com/en/search.php?stext={s}\nfnacportugal\tFnac Portugal\tpesquisa.fnac.pt/Search/SearchResult.aspx?Search={s}\nforexstation\tForex Station\tforex-station.com/search.php?keywords={s}&terms=all&author=&sc=1&sf=all&sr=posts&sk=t&sd=d&st=0&ch=300&t=0&submit=Search\nfreedompress\tFreedom of the Press Foundation\tfreedom.press/search/?query={s}\nfuskanuforum\tFuska.nu forum\tfuska.nu/forum/sok.php?sok={s}\ngameinformer\tGameInformer\twww.gameinformer.com/search?keyword={s}\ngamepressure\tGamepressure\tgames.gamepressure.com/games_encyclopedia.asp?search={s}\ngamerankings\tGameRankings.com\twww.gamerankings.com/browse.html?search={s}\nglobetrotter\tGlobetrotter\twww.globetrotter.de/search?q={s}\ngloboesporte\tGloboEsporte.com\tgloboesporte.globo.com/busca/?q={s}\ngolivelively\tGo Live Lively\tgolivelively.com/tag/{s}\ngraphicriver\tGraphicRiver\tgraphicriver.net/search?utf8=%E2%9C%93&term={s}\nhabbotrading\tHabbo Ruilwaarde\twww.ruilwaarde.nl/?p={s}\nhandelsblatt\tHandelsblatt\tapp.handelsblatt.com/suche/?sw={s}\nheilkraeuter\tHeilkraeuter\theilkraeuter.de/cgi-bin/search.cgi?Terms={s}\nheinzelnisse\tHeinzelnisse\twww.heinzelnisse.info/dict?searchItem={s}\nhockessinlib\tHockessin Library\tdlc.lib.de.us/client/en_US/default/search/results?qu={s}&te=\nhockeymonkey\tHockey Monkey\twww.hockeymonkey.com/nsearch?q={s}\nigorandandre\tIgor + Andre\tigorandandre.com/search/{s}\ninsectimages\tInsect Images\twww.insectimages.org/search/action.cfm?q={s}\niplayerradio\tBBC iPlayer Radio\twww.bbc.co.uk/radio/programmes/a-z/by/{s}/player\nirc-galleria\tIrc-Galleria\tirc-galleria.net/users/search?username={s}\nitunesartist\tiTunes\titunes.apple.com/us/artist/{s}\nkasperskymal\tSecurelist Malware info\twww.securelist.com/en/descriptions?words={s}&behavior=&Search=Search&search_type=1\nkubadownload\tKubaDownload\tkubadownload.com/search?q={s}\nkultofathena\tKult of Athena\tkultofathena.com/s_results.asp?search={s}\nlafourchette\tlafourchette\twww.lafourchette.com/search-refine/{s}\nlaptopdirect\tLaptopDirect\twww.laptopdirect.co.za/search.php?SearchTerm={s}\nlinuxtracker\tLinux Tracker\tlinuxtracker.org/index.php?page=torrents&search={s}\nlonelyplanet\tLonely Planet\twww.lonelyplanet.com/search?q={s}\nlubimyczytac\tlubimyczytac\tlubimyczytac.pl/szukaj/ksiazki?phrase={s}\nmbannotation\tMusicBrainz Annotations\tmusicbrainz.org/search?query={s}&type=annotation\nmbinstrument\tMusicBrainz instruments\tmusicbrainz.org/search?query={s}&type=instrument\nmediamarktfr\tMediaMarkt FR\twww.mediamarkt.be/fr/search.html?query={s}\nmediamarktnl\tMediaMarkt Nederland\twww.mediamarkt.nl/nl/search.html?query={s}&searchProfile=onlineshop&channel=mmnlnl\nmillionshort\tMillion short\tmillionshort.com/search.php?q={s}&remove=1000k\nminecraft-ru\tru.minecraft.wiki\tru.minecraft.wiki/?search={s}\nminiinthebox\tMiniInTeBox\twww.miniinthebox.com/index.php?main_page=advanced_search_result&inc_subcat=1&search_in_description=0&keyword={s}\nmoneycontrol\tMoneyControl\twww.moneycontrol.com/stocks/cptmarket/compsearchnew.php?search_data=&cid=&mbsearch_str=&topsearch_type=1&search_str={s}\nmosaicmarble\tMosaic Marble\tmosaicmarble.com/products/search?query={s}\nmusixmatchde\tMusixmatch DE\twww.musixmatch.com/de/search/{s}\nmwunabridged\tMerriam-Webster Unabridged\tunabridged.merriam-webster.com/unabridged/{s}\nmybestbrands\tMYBESTBRANDS\twww.mybestbrands.de/search/?q={s}\nnationalpost\tNational Post\tnationalpost.com/?s={s}\nnextcloudapp\tNextcloud App Store\tapps.nextcloud.com/?search={s}\nnintendowiki\tNintendo Wiki\tnintendo.wikia.com/wiki/Special:Search?search={s}\nopenbsdports\tmarc.info\tmarc.info/?l=openbsd-ports&w=2&r=1&s={s}&q=b\nopticsplanet\tOptics Planet\twww.opticsplanet.com/s/{s}\nopussoftware\tOpus Software\twww.opus-software.com.br/?s={s}\northodoxwiki\tOrthodoxWiki\torthodoxwiki.org/index.php?title=Special:Search&search={s}\nowl-you-need\tOwl-You-Need\twww.owl-you-need.de/suche/{s}\nowliquipedia\tOverwatch Liquipedia\tliquipedia.net/overwatch/index.php?search={s}\npenguinmagic\tPenguin Magic\twww.penguinmagic.com/s/{s}\nplattentests\tPlattentests.de\twww.plattentests.de/suche.php?parameter=all&suche={s}\npleatedjeans\tPleated Jeans\twww.pleated-jeans.com/?s={s}\nplombservice\tPlombservice\twww.plombservice.fr/catalogsearch/result/?imageField.x=0&imageField.y=0&q={s}\npricegrabber\tPrice Grabber\twww.pricegrabber.com/{s}/products/\nprimeinspire\tPrime Inspiration\twww.primeinspiration.com/?s={s}\nprimevideojp\tamazon prime video jp\twww.amazon.co.jp/s/?url=search-alias=instant-video&field-keywords={s}\nprincetonlib\tPrinceton University Library\tlibrary.princeton.edu/find/all/{s}\nprotocentral\tProtocentral\twww.protocentral.com/search?controller=search&orderby=position&orderway=desc&search_query={s}\npunctumbooks\tpunctum books\tpunctumbooks.com/?s={s}\nrabbionrails\tRabbi On Rails\tblog.yechiel.me/search?q={s}\nracksforcars\tRacks For Cars\twww.racksforcars.com/store/search.asp?keyword={s}\nrapidracking\tRapid Racking\twww.rapidracking.com/SearchDisplay?storeId=11612&sType=SimpleSearch&searchTerm={s}\nreadwriteweb\tReadWriteWeb\treadwrite.com/search?keyword={s}\nredflagdeals\tRed Flag Deals\twww.redflagdeals.com/search/?={s}\nrevengerists\tThe Revengerists Consortium of Stuff\trevengerists.wikia.com/wiki/Special:Search?search={s}\nreverbnation\tReverb Nation\twww.reverbnation.com/main/search?q={s}\nritchiespecs\tRitchieSpecs\twww.ritchiespecs.com/results/{s}\nrollingstone\tRolling Stone\twww.rollingstone.com/search?q={s}\nschottenland\tSchottenland\twww.schottenland.de/suche/?searchstring={s}\nscienceblogs\tScience Blogs\twww.google.com/cse?cx=017254414699180528062:uyrcvn__yd0&q={s}\nseekingalpha\tSeeking Alpha\tseekingalpha.com/search/?q={s}\nselfhtmlwiki\tSELFHTML wiki\twiki.selfhtml.org/wiki/Spezial:Suche?search={s}\nshopdisciple\tDisciple Records Shop\twww.shopdisciple.com/search?q={s}\nsigningsavvy\tSigning Savvy\twww.signingsavvy.com/search/{s}\nskipthedrive\tSkipTheDrive\twww.skipthedrive.com/jobs/?search={s}\nslitazforums\tSliTaz Forums\tforum.slitaz.org/search.php?q={s}\nsoundonsound\tsoundonsound.com\twww.soundonsound.com/search/all/{s}\nspeedsolving\tSpeedSolving Forum\twww.speedsolving.com/forum/searchresults.php?q={s}\nspringsource\tSpringSource\twww.springsource.org/search/google?query={s}\nsputnikmusic\tSputnik Music\twww.sputnikmusic.com/search_results.php?search_in=Bands&search_text={s}\nstarmadedock\tStarMade Dock\tstarmadedock.net/search/1/?q={s}\nsteam2twitch twitch2steam\ttwitch tab bot\ttab-bot.net/botcheck?twitchname_botcheck=&steam_botcheck={s}\nstraightdope\tStraight Dope\twww.straightdope.com/columns/search?query={s}&action=search\nstraitstimes\tThe Straits Times\twww.straitstimes.com/search?searchkey={s}\nstrategywiki\tStrategyWiki\tstrategywiki.org/w/index.php?search={s}\nstudiofutbol\tStudioFutbol\tstudiofutbol.com.ec/?submit=&s={s}\ntacticalguru\tThe Tactical Guru\tthetacticalguru.com/?s={s}\ntestberichte\tTestberichte.de\twww.testberichte.de/d/search.php?searchstr={s}&submit=Suchen\ntfdfinancial\tThe Free Dictionary (Financial Dictionary)\tfinancial-dictionary.thefreedictionary.com/{s}\ntheatricalia\tTheatricalia\ttheatricalia.com/search?q={s}\nthecolumbian\tThe Columbian\twww.columbian.com/search/?q={s}\nthriftyfoods\tThrifty Foods\twww.thriftyfoods.com/search?k={s}\nticketmaster\tTicket Master\twww.ticketmaster.com/search?q={s}\ntodonoticias\tTN.com.ar\ttn.com.ar/buscar/{s}\ntorrentfreak\tTorrent Freak\ttorrentfreak.com/search/{s}\ntractorhouse\tTractorHouse\twww.tractorhouse.com/listings/farm-equipment/for-sale/list/?fulltext={s}\ntraumdeutung\tTraum-Deutung\ttraum-deutung.de/?s={s}\ntruetrophies\tTrueTrophies\twww.truetrophies.com/searchresults.aspx?search={s}\ntryggehandel\tTrygg E-Handel\twww.tryggehandel.se/?s={s}\nunicodeparty\tUnicode Party\tunicode.party/?query={s}\nunityanswers\tUnity Answers\tanswers.unity3d.com/search.html?q={s}\nusedvictoria\tUsedVictoria\twww.usedvictoria.com/classifieds/all?description={s}\nvirgiliomail\tVirgilio Mail\tmail.virgilio.it/login/?q={s}:\nvisiondirect\tVisionDirect\twww.visiondirect.com.au/search?query={s}\nweatherspark\tWeather Spark\tweatherspark.com/#!dashboard;q={s}\nwikitemplate\tWikipedia Templates\ten.wikipedia.org/wiki/Template:{s}\nwikivoyagede\tWikivoyage (Deutsch)\tde.wikivoyage.org/w/index.php?search={s}&title=Special:Search&go=Go\nwikivoyageit\tWikivoyage (Italiano)\tit.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikivoyagenl\tWikivoyage (Netherlands)\tnl.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikivoyagepl\tWikivoyage (Polski)\tpl.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikivoyagesv\tWikivoyage (Svenska)\tsv.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikizionario\twikizionario\tit.wiktionary.org/wiki/{s}\nwindowsphone\tWindows Phone\twww.microsoft.com/en-us/search/result.aspx?q={s}&form=apps\nwookieepedia\tStar Wars Wiki\tstarwars.wikia.com/wiki/Special:Search?search={s}&fulltext=Search&ns0=1&ns14=1\nwoordenlijst\tWoordenlijst\twoordenlijst.org/zoek/?q={s}&w=w\nzuckerzauber\tCaros Zuckerzauber Shop\tshop.zuckerzauber.at/epages/es121414.sf/de_AT/?ObjectPath=/Shops/es121414_Caros_Zuckerzauber&ViewAction=DetailSearchProducts&Search=SF-AllStrings&SearchString={s}\nacademicearth\tAcademic Earth\tacademicearth.org/?s={s}\nangelhalowiki\tAngelhalo Wiki\twww.rigvedawiki.net/r1/wiki.php/{s}\nbehindsurname\tBehind the name - Surnames\tsurnames.behindthename.com/name/{s}\nbellissimi.bg\tBellissimi Jewelry BG\tbellissimi.bg/index.php?route=product/search&search={s}\nblockexplorer\tBlock Explorer\tblockexplorer.com/searchgo/{s}\nblogtalkradio\tBlogTalkRadio\tblogtalkradio.com/search/{s}\nboardgamegeek\tBoardGameGeek\tboardgamegeek.com/geeksearch.php?action=search&objecttype=boardgame&q={s}\nbusinessgovau\tBusiness.gov.au\twww.business.gov.au/search?q={s}\ncareerbuilder\tCareerBuilder\twww.careerbuilder.com/Jobseeker/Jobs/JobResults.aspx?IPath=QH&ch=&rs=&s_rawwords={s}&s_jobtypes=ALL&s_freshness=30&s_education=DRNS&s_freeloc=&qsbButton=Find+Jobs+>>\ncatholicstore\tZieglers - Catholic Store\twww.zieglers.com/search.php?search_query={s}\ncellartracker\tCellarTracker\twww.cellartracker.com/list.asp?fInStock=0&Table=List&iUserOverride=0&szSearch={s}\ncelticpodcast\tIrish & Celtic Music Podcast\tcelticmusicpodcast.com/?s={s}\ncheapassgamer\tCheap Ass Gamer\twww.cheapassgamer.com/query.php?keywords={s}\nchefkochvegan\tChefkoch.de Vegan\twww.chefkoch.de/rs/s0t57/{s}/Vegan-Rezepte.html\nchurchclarity\tChurch Clarity\twww.churchclarity.org/search?query={s}\nchurchofsatan\tChurch of Satan Official Site\twww.churchofsatan.com/search-results.php?q={s}\nclimatecounts\tClimate Counts\tclimatecounts.org/searchresults.php?p=term&term={s}\nconservapedia\tConservapedia\twww.conservapedia.com/index.php?search={s}\ncryptoanalyst\tCryptoAnalyst\twww.cryptoanalyst.co/?s={s}\ncryptocoinspy\tCryptocoin Spy\tcryptocoinspy.com/?s={s}\ncyclingweekly\tCycling Weekly\twww.cyclingweekly.com/?s={s}\ndeepthidevaki\tDeepthi Devaki Akkoorath\tdd.thekkedam.org/search/?q={s}\ndierenkruiden\tDierenkruiden\twww.dierenkruiden.nl/search?s={s}\ndigitalcomics digitalcomicmuseum\tDigital Comic Museum\tdigitalcomicmuseum.com/index.php?ACT=dosearch&terms={s}\ndigitaltrends\tDigitalTrends\twww.digitaltrends.com/?s={s}\ndisconnectimg\tDisconnect Image Search\tsearch.disconnect.me/searchTerms/search?query={s}&option=Images\ndomaindossier\tDomain Dossier\tcentralops.net/co/DomainDossier.aspx?addr={s}&dom_whois=true&dom_dns=true&traceroute=true&net_whois=true&svc_scan=true\necotimesindia\tEconomic Times\teconomictimes.indiatimes.com/topic/{s}\neternalwarcry\tEternal Warcry\teternalwarcry.com/cards?Query={s}\neuro-industry\tEuro Industry\teuro-industry.com/main.php?index=search&search={s}\nfantagraphics\tFantagraphics Books\twww.fantagraphics.com/index.php?keyword={s}\nfilmportal.de\tfilmportal.de\twww.filmportal.de/search?search_api_fulltext={s}\nfortnitestats\tFortnite stats\tfortnitestats.com/stats/{s}\nfussballdaten\tFussballdaten\twww.fussballdaten.de/suche/?{s}\ngadgetsdirect\tGadgets Direct\twww.gadgetsdirect.com.au/index.php?main_page=advanced_search_result&search_in_description=1&keyword={s}\ngartenexperte\tmein Gartenexperte\twww.mein-gartenexperte.de/suche?keywords={s}\ngoodreadslist\tGoodreads Lists\twww.goodreads.com/search?search_type=lists&q={s}\nhowstuffworks\tHow Stuff Works\twww.howstuffworks.com/search.php?terms={s}\nhowtodoinjava\tHowtodoinjava\thowtodoinjava.com/search-results/?q={s}\niconarchivecc\tIconArchive (Commercial Free)\twww.iconarchive.com/search?q={s}&license=commercialfree\nidownloadblog\tiDownloadBlog\twww.idownloadblog.com/search/?q={s}\ninsideschools\tInsideschools\tinsideschools.org/search?q={s}\ninstantgaming\tInstant Gaming\twww.instant-gaming.com/en/search/?q={s}\nkleinezeitung\tKleine Zeitung\twww.kleinezeitung.at/user/search.do?searchText={s}&action=1&resetForm=1&resultsPage=0\nleroymerlinit\tLeroyMerlin.it\twww.leroymerlin.it/ricerca?q={s}&page=1\nlinternautesy\tlinternaute synonyme\twww.linternaute.fr/dictionnaire/fr/synonyme/{s}/\nmarinetraffic\tMarine Traffic\twww.marinetraffic.com/en/ais/index/search/all?keyword={s}\nmarkandgraham\tMark and Graham\twww.markandgraham.com/search/results.html?words={s}\nmarketplacetf\tScrap.TF\tmarketplace.tf/search?q={s}&?r=76561198039950396\nmusiker-board\tMusiker Board\twww.google.de/search?q={s}+site:www.musiker-board.de\nmvnrepository\tMVNRepository\tmvnrepository.com/search.html?query={s}\nnettimarkkina\tNettiMarkkina\twww.nettimarkkina.com/haku?tag_cld=Y&site=A&status_typeF=F&status_typeR=R&status_typeP=P&search_keyword[]={s}&\nnonciclopedia\tNonciclopedia\tnonciclopedia.wikia.com/index.php?title=Speciale:Ricerca&search={s}&go=Vai\nnuclearthrone\tNuclear Throne Wiki\tnuclear-throne.wikia.com/wiki/Special:Search?query={s}\nnutritiondata\tNutritionData\tnutritiondata.self.com/foods-{s}000000000000000000000.html\nottawacitizen\tOttawa Citizen\tottawacitizen.com/?s={s}\npagesblanches\tPages Blanches\twww.pagesjaunes.fr/pagesblanches/recherche?quoiqui={s}\npocketexplore\tPocket Explore\twww.getpocket.com/explore/{s}\npockettactics\tPocket Tactics\twww.pockettactics.com/home/SearchForm?Search={s}\nqueenslibrary\tQueensLibrary\twww.queenslibrary.org/search/apachesolr_search/{s}\nreisartikelen\tReisartikelen.nl\twww.reisartikelen.nl/search/?q={s}\nrightsidenews\tRight Side News\twww.rightsidenews.com/?s={s}\nscratchforums\tScratch Forums Search\tscratchforums.asun.co/search?q={s}\nsearchtempest\tSearch Tempest\twww.searchtempest.com/search?location=12345&search_string={s}&cityselect=zip\nsecurityshelf\tSecurity Shelf\tsecurityshelf.com/index.php?s={s}\nservicepublic\tservice-public.fr\twww.service-public.fr/particuliers/recherche?keyword={s}\nstabihannover\tStadtbibliothek Hannover OPAC\tbibliothek.hannover-stadt.de/alswww3.dll/APS_ZONES?fn=SEARCH?q={s}\nstudentdoctor\tStudent Doctor Network\twww.studentdoctor.net/search-sdn/?cx={s}\nsuivicourrier\tLa Poste\twww.csuivi.courrier.laposte.fr/suivi/index?id={s}#\nsuperphysique\tSuperphysique\twww.google.fr/search?q=site:www.superphysique.org+{s}\nsuperstropdas\tSuperStropdas\tsuperstropdas.nl/?s={s}\ntechnikdirekt\tTechnikDirekt\twww.technikdirekt.de/search?sSearch={s}\ntextileschool\tTextile School\twww.textileschool.com/?s={s}\nthehackernews\tThe Hacker News\twww.google.com/cse?q=test&cx=partner-pub-7983783048239650:3179771210#gsc.tab=0&gsc.q={s}&gsc.page=1\nticketnetwork\tTicketNetwork\twww.ticketnetwork.com/en/search/?text={s}\ntiragegagnant\tTirage Gagnant\ttirage-gagnant.com/?s={s}\ntrademachines\tTradeMachines\ttrademachines.com/search?phrase={s}\ntranslatesite\tMicrosoft Translator (for websites)\twww.microsofttranslator.com/bv.aspx?from=&to=en&a={s}\ntropicalprice\tTropical Price\ttropicalprice.com/?query={s}\ntuffyproducts\tTuffy Security Products\twww.tuffyproducts.com/search.aspx?searchterm={s}\nunkompliziert\tunkompliziert.eu\tunkompliziert.eu/index.php?search={s}\nvertigocomics\tVertigo Comics\tvertigo.wikia.com/wiki/Special:Search?query={s}\nvideoculinary\tvideoculinary.ru\twww.videoculinary.ru/search/?q={s}\nvideogamegeek\tVideoGameGeek\tvideogamegeek.com/geeksearch.php?action=search&objecttype=videogameunified&q={s}&B1=Go\nwindowsreport\tWindowsReport\twindowsreport.com/?s={s}\nwiringherlant\tRSG Wiringherlant\twww.wiringherlant.nl/?s={s}\nworldbuilding\tworldbuilding.stackexchange.com\tworldbuilding.stackexchange.com/search?q={s}\nxamarinforums\tXamarin Forums\tforums.xamarin.com/search?Search={s}\nyentlendeboer\tYentl en de Boer\twww.yentlendeboer.nl/?s={s}\nanguscatalogue\tAngus Libraries Catalogue\tlibrary.angus.gov.uk/ipac20/ipac.jsp?session=138BN7L458484.310312&menu=search&aspect=subtab184&npp=10&ipp=20&spp=20&profile=ang--7&ri=&term={s}&index=.AW&x=-354&y=-218&aspect=subtab184&term=&index=.TW&term=&index=.SE&term=&index=.SW&term=&index=BSTLLR&sort=\nanswers.splunk\tanswers.splunk.com\tanswers.splunk.com/search/?q={s}&Submit=Search\nbesteveralbums\tBesteveralbum\twww.besteveralbums.com/search.php?s_o=all&s_q={s}\nbuytruckwheels\tBuy Truck Wheels\twww.buytruckwheels.com/index.php?route=product/search&filter_name={s}\ncartoonnetwork\tCartoon Network\twww.cartoonnetwork.com/search/index.html?keywords={s}\nchicagotribune\tThe Chicago Tribune\twww.chicagotribune.com/?s={s}&orderby=date\ncompanieshouse\tUK Companies House\tbeta.companieshouse.gov.uk/search/companies?q={s}\ndarknetmarkets\tDarknet Markets News\twww.darknetmarkets.net/?s={s}\ndiscountoffice\tDiscount Office\tdiscountoffice.co.nz/search?type=product&q={s}*\neliteprospects\tElite Prospects\twww.eliteprospects.com/search/team?q={s}\nengineering360\tIHS Engineering360\twww.globalspec.com/search/all?query={s}\nestantevirtual\tEstante Virtual\twww.estantevirtual.com.br/busca?utf8=%E2%9C%93&type=q&new=&q={s}\nexplorecourses\tExplore Courses\texplorecourses.stanford.edu/search?q={s}\nfedoramagazine\tfedoramagazine.org\tfedoramagazine.org/?s={s}\nfischertechnik\tfischertechnik.de\twww.fischertechnik.de/desktopdefault.aspx/tabid-1//tabid-35/searchcall-4/4_keepvisible-true/redirected-1/?/sid-3230669/mid-4/tid-1/ct-0/q-{s}//k-/et-0/rpp-10/sar-False/t-/p-0/ap-True/cat-/cr-0/pr-0/icp-False/icc-False/ifc-False/sl-1/sp-0/cs-/\nfolktunefinder\tfolktunefinder\twww.folktunefinder.com/tunes?text={s}\ngardenersworld\tGardeners' World\twww.gardenersworld.com/search/{s}\nindiabookstore\tIndiaBookStore\twww.indiabookstore.net/search?q={s}\ninspirationhut\tInspiration Hut\tinspirationhut.net/?s={s}\nislamicboighor\tIslamic Boighor\tislamicboighor.com/?s={s}&post_type=product\nkeithspecialty\tKeith Specialty\tkeithspecialty.com/cgi-keithspecialty/sb/productsearch.cgi?storeid=*0ee0f14a0870280c8d&search_field={s}\nkillerstartups\tKiller Startups\twww.killerstartups.com/?s={s}\nkitchenstories\tKitchen Stories\tkitchenstories.io/en/search?search={s}\nloweringthebar\tLowering the Bar\twww.loweringthebar.net/?s={s}\nmbreleasegroup\tMusicBrainz Release Groups\tmusicbrainz.org/search?query={s}&type=release_group\nminecraftseeds\tMinecraft Seeds\tminecraft-seeds.net/seeds/search/?q={s}\nmobafirebuilds\tMobafire Builds\twww.mobafire.com/league-of-legends/browse/?q={s}:\nmobilefriendly\tMobile-Friendly Test - Google\tsearch.google.com/test/mobile-friendly?url={s}\nmondadoristore\tMondadori Store\twww.mondadoristore.it/search/?tpr=10&g={s}&swe=N&search-input=active\nmonstercoupons\tMonster-Coupons\tmonster-coupons.com/search.php?q={s}\nmoraneducation\tMoran Education\twww.moraneducation.com/index.php?route=product/search&search={s}\nmozillasupport\tMozilla Support\tsupport.mozilla.org/search?q={s}\nnationalreview\tNational Review\twww.nationalreview.com/?s={s}\nniebezpiecznik\tNiebezpiecznik\tniebezpiecznik.pl/?s={s}\nnotalwaysright\tNot Always Right\tnotalwaysright.com/?s={s}\nnutritionfacts\tNutritionFacts.org\tnutritionfacts.org/?s={s}\nonestopenglish\tOnestopenglish\twww.onestopenglish.com/searchResults.aspx?keywords={s}\nopenprocessing\tOpenProcessing\twww.openprocessing.org/search/?q={s}\noxfordlearners\tOxford learners dictionary\twww.oxfordlearnersdictionaries.com/definition/english/{s}\nozsmoke.com.au\twww.ozsmoke.com.au\tozsmoke.com.au/search/?q={s}\nparticleforums\tParticle Community\tcommunity.particle.io/users/{s}/\npathfinderwiki\tPathfinder Wiki\tpathfinderwiki.com/mediawiki/index.php?title=Special:Search&search={s}\nplatekompaniet\tPlatekompaniet\tplatekompaniet.no/search/?q={s}\nprotoncalendar\tProton Calendar\tcalendar.proton.me/search#keyword={s}\nrollingstoneit\tRolling Stone Italia\twww.rollingstone.it/?s={s}\nscrabblelookup\tscrabblelookup\twww.scrabblelookup.com/word/portion/search/{s}\nsechenovclinic\twww.sechenovclinic.ru\twww.sechenovclinic.ru/search/index.php?q={s}\nsfxperformance\tSFX performance\tsfxperformance.com/search/part-search.asp?search={s}\nsheetmusicplus\tSheet Music Plus\twww.sheetmusicplus.com/search?q={s}\nsiemenssupport\tSiemens Industry Support\tsupport.industry.siemens.com/cs/search?search={s}\nskypecommunity\tSkype Community\tcommunity.skype.com/t5/forums/searchpage/tab/message?filter=labels,location&location=category:English&q={s}\nslidescarnival\tSlides Canival\twww.slidescarnival.com/?s={s}\nsonofmarketing\tSon of Marketing\twww.sonofmarketing.it/?q={s}\nsoundtrackinfo\tSoundtrack info project\twww.soundtrackinfo.com/search/{s}/\nsqprofessional\tSQ Professional\twww.sqprofessional.com/?q={s}\nsuivicolissimo\tSuivi Colissimo\twww.colissimo.fr/portail_colissimo/suivre.do?language=fr_FR&parcelnumber={s}\nsupercoachtalk\tSupercoachTalk\tsupercoachtalk.com/?s={s}\nthefutoncritic\tThe Futon Critic\twww.thefutoncritic.com/search.aspx?q={s}&type=titles\nticketmasteruk\tTicketmaster UK\twww.ticketmaster.co.uk/search?tm_link=tm_homeA_header_search&user_input=test&q={s}\ntvseriesfinale\tTVSeriesFinale\ttvseriesfinale.com/?s={s}\nvideodetective\tVideo Detective\twww.videodetective.com/Search/Results?id={s}\nvoedingswaarde\tVoedingswaardetabel.nl\twww.voedingswaardetabel.nl/voedingswaarde/?q={s}\nwikipediocracy\tWikipediocracy (blog)\twikipediocracy.com/?s={s}\nwilliamssonoma\tWilliams-Sonoma\twww.williams-sonoma.com/search/results.html?words={s}\nbellevuecollege\tBellevue College\twww.bellevuecollege.edu/search/?txtQuery={s}&search=Search\ncanadacomputers\tCanada Computers\twww.canadacomputers.com/advanced_search_result.php?keywords={s}\nchillingeffects\tChilling Effects\twww.chillingeffects.org/notices/search?&term={s}\ncitroenc3owners\tcitroenC3owners.com\tcitroenc3owners.com/search.php?keywords={s}&terms=all&author=&fid[]=5&sc=1&sf=all&sk=t&sd=d&sr=posts&st=0&ch=300&t=0&submit=Search\ndemeureetjardin\tDemeure et Jardin\twww.demeure-et-jardin.com/?q={s}\ndesigndirectory\tDesign Directory\twww.dexigner.com/directory/search.html?q={s}\neveningstandard\tLondon Evening Standard\twww.standard.co.uk/search/site/{s}\nforewordreviews\tForeword Reviews\twww.forewordreviews.com/search/?q={s}\nfotbollskanalen\tFotbollskanalen\twww.fotbollskanalen.se/sok?q={s}\nguardianproject\tGuardian Project\tguardianproject.info/?s={s}\nhobby-machinist\tThe Hobby Machinist\twww.hobby-machinist.com//?={s}\nhowtomakemyblog\tHowToMakeMyBlog\thowtomakemyblog.com/?s={s}\nistoric-preturi\tIstoric Preturi\twww.istoric-preturi.info/search/{s}\njumbosupermarkt\tJumbo Supermarkten\twww.jumbo.com/zoeken?SearchTerm={s}\nkinderfilmliste\tKinderFilmListe.de\twww.kinderfilmliste.de/?suche={s}\nlyricstranslate\tLyrics Translate\tlyricstranslate.com/en/site-search?query={s}\nmdresourcepacks mrresourcepacks\tModrinth (Resource Packs)\tmodrinth.com/resourcepacks?q={s}\nmusiciansfriend\tMusician's Friend\twww.musiciansfriend.com/search/search.jsp?sB=r&question={s}\nmymovingreviews\tMyMovingReviews.com\twww.mymovingreviews.com/search.php?q={s}&x=0&y=0\nofferteinternet\tOfferte Internet\twww.offerteinternet.net/?s={s}\nofficefurniture\tOffice Furniture Direct\twww.office-furniture-direct.co.uk/search?query={s}\npalatinelibrary\tPalatine Public Library\tencore.palatinelibrary.org/iii/encore/search?target={s}\npoolsupplyworld\tPool Supply World\twww.poolsupplyworld.com/search.htm?searchBox={s}&x=0&y=0\nprincetonreview\tPrinceton Review\twww.princetonreview.com/search-results?q={s}\nprogrammerhumor\tReddit /r/ProgrammerHumor\twww.reddit.com/r/ProgrammerHumor/search?q={s}&restrict_sr=on\nrepubblicavideo\tLa Repubblica Video\tricerca.repubblica.it/ricerca/repubblica-video?query={s}&view=repubblica-video\nrobertchristgau\tRobert Christgau CG\trobertchristgau.com/get_artist.php?name={s}\nschnittberichte\tSchnittberichte\twww.schnittberichte.com/svds.php?Page=Suche&String={s}\nscottsradiosite\tScott's Radio Site\twww.scottsradiosite.co.uk/?s={s}\nsecurityheaders\tsecurityheaders.io\tsecurityheaders.io/?q={s}&followRedirects=on\nstartpagevideos\tStartPage (videos)\tstartpage.com/do/search?cat=video&cmd=process_search&query={s}\ntfdencyclopedia\tThe Free Dictionary (Encyclopedia)\tencyclopedia2.thefreedictionary.com/{s}\nvisitwarrington\tVisit Warrington\tvisitwarrington.com/explore/?type=search-all&search_keywords={s}&sort=latest\nworshiptogether\tworshiptogether.com\tworship-songs-resources.worshiptogether.com/search?w={s}\nallaboutcircuits\tallaboutcircuits\twww.allaboutcircuits.com/scripts/search.html?q={s}\nanswersingenesis\tAnswers in Genesis\tanswersingenesis.org/search/?q={s}\nbetterworldbooks\tbetterworldbooks.com\tbetterworldbooks.com/?q={s}\ncentredailytimes\tCentre Daily Times\twww.centredaily.com/search/?q={s}\nclockworksynergy\tClockwork Synergy\twww.clockworksynergy.com/?s={s}&post_type=product\ncultureunplugged\tCultureUnplugged.com\twww.cultureunplugged.com/festival/gsearch.php?q={s}\ndatasheetarchive\tDatasheet Archive\twww.datasheetarchive.com/{s}-datasheet.html\nebgamesaustralia\tEB Games Australia\twww.ebgames.com.au/any/any?q={s}\nebukaokoriesblog\tebuka okories blog\tebukaokorie.blogspot.com/search?q={s}\nfreelancinghacks\tFreelancing Hacks\tfreelancinghacks.com/?s={s}\nlistadomangablog\tListado manga blog\twww.listadomanga.es/blog/?s={s}\nlovebusinessexpo\tLove Business EXPO\twww.lovebusinessexpo.co.uk/search/?q={s}\nstatsbiblioteket\tStatsbiblioteket Aarhus\twww.statsbiblioteket.dk/au/?locale=en#/search?query={s}\nthecheckeredflag\tThe Checkered Flag\twww.thecheckeredflag.co.uk/?s={s}\ntrueachievements\tTrueAchievements\twww.trueachievements.com/searchresults.aspx?search={s}\nwebdesignerdepot\tWeb Designer Depot\twww.webdesignerdepot.com/?q={s}\nbaseballreference\tBaseball-Reference\twww.baseball-reference.com/pl/player_search.cgi?search={s}\nbrainpopeducators\tBrainPOP Educators\teducators.brainpop.com/search/?q={s}\ncatalandictionary\tCatalanDictionary.org\twww.catalandictionary.org/en/search/?q={s}\ndanielshomecenter\tDaniel's Home Center\twww.danielshomecenter.com/catalogsearch/result/?q={s}\nenvatomarkettheme\tEnvato Marketplace\tthemeforest.net/search?term={s}\nilovefreesoftware\tI Love Free Software\twww.ilovefreesoftware.com/gsearch?q={s}\nmountainwarehouse\tMountain Warehouse\twww.mountainwarehouse.com/search/{s}/\noutdoorandcountry\tOutdoor and Country\twww.outdoorandcountry.co.uk/search/go?w={s}\nquoteinvestigator\tQuote Investigator\tquoteinvestigator.com/?s={s}\nsearchenginewatch\tSearch Engine Watch\tsearchenginewatch.com/?s={s}\nthehimalayantimes\tThe Himalayan Times\tthehimalayantimes.com/?s={s}\ndreamcareerbuilder\tDreamCareerBuilder\twww.dreamcareerbuilder.com/findjob.php?keyword={s}\ninnerlightcrystals\tInner Light Crystals\tinnerlightcrystals.co.uk/sales/index.php?main_page=advanced_search_result&keyword={s}&search_in_description=1\nmarginalrevolution\tMarginal Revolution\tmarginalrevolution.com/?s={s}\npublicintelligence\tPublic Intelligence\tpublicintelligence.net/?s={s}\namericastestkitchen\tAmericasTestKitchen\tamericastestkitchen.com/search?q={s}\nasearchoficeandfire\tA Search of Ice and Fire\tasearchoficeandfire.com/?q={s}\nbostonpubliclibrary\tBoston Public Library\tbpl.bibliocommons.com/search?q={s}&t=smart&search_category=keyword&commit=Search&submitsearch=go&se=catalog\ncandlestickpatterns\tCandlestick Patterns\twww.candlestickpatterns.org/?s={s}\ncollegeconfidential\tCollegeConfidential Forums\twww.collegeconfidential.com/search_results.htm?q={s}\ncottrillcompassblog\tCottrill Compass blog\tcottrillcompass.com/blog/?s={s}\ncuchilleriaalbacete\tCuchilleria Albacete - Grupo Marpasi S.L.\tcuchilleriaalbacete.com/articulos-buscar.php?busco={s}\nwhitetailproperties\tWhitetail Properties\twww.whitetailproperties.com/hunting-land/filtered-search?search_mode=all&keywords={s}\nworldcubeassociation\tWorld Cube Association\twww.worldcubeassociation.org/search?q={s}","unicode":"g п goog google\tGoogle\twww.google.com/search?q={s}\nõ õs\tEesti õigekeelsussõnaraamat\twww.eki.ee/dict/qs/index.cgi?Q={s}\nγ ggr\tGoogle GR\twww.google.gr/search?q={s}&meta=&aq=f&aqi=g10&aql=&gs_rfai=\nв\tWikipedia (Ukraine)\tuk.m.wikipedia.org/wiki/{s}\nг\tGoogle Ru\tgoogle.com/search?hl=ru&q={s}\nл\tЛабиринт\twww.labirint.ru/search/{s}\nц вики\tВикипедия\tru.wikipedia.org/w/index.php?search={s}&\nш wru шру ruwk w.ru ruwiki wikiru\tRussian Wikipedia\tru.wikipedia.org/w/index.php?search={s}\nя ya yandex\tYandex\tya.ru/search?text={s}\nג gil\tGoogle Israel\twww.google.co.il/#q={s}\nو\tويكيبيديا العربية\tar.wikipedia.org/wiki/Special:Search?search={s}\nㄴ na nv naver\tNAVER\tsearch.naver.com/search.naver?query={s}\n3m\tTrójmiasto\twww.trojmiasto.pl/s/{s}/\nac allo allocine allociné\tAllociné\twww.allocine.fr/rechercher/?q={s}\naj ajl ajp amjp amazonjp\tアマゾン (Amazon Japan)\twww.amazon.co.jp/s?k={s}\näx\tLevykauppa Äx\twww.levykauppax.fi/search/?q={s}\nd3 д3\tdirty.ru\tdirty.ru/search/?query={s}\ne1 е1\te1\twww.e1.ru/news/search/?search={s}\nfl фл гмп gluck lucky\tGoogle Feeling Lucky\twww.google.com/search?btnI&q={s}\ngc contacts gcontact контакты\tGoogle Contacts\tcontacts.google.com/search/{s}\ngd гд гдок gdocs гдокс гдокументы\tGoogle Docs\tdocs.google.com/document/u/0/?q={s}\ngg гг ggroups\tGoogle Groups\tgroups.google.com/groups/search?q={s}&qt_s=Search+Groups\ngm gmap gmaps гкарты googlemap googlemaps\tGoogle Maps\tmaps.google.com/maps?q={s}\ngp gapp play плей gplay гплей плейстор playstore googleplay\tGoogle Play Store\tplay.google.com/store/search?q={s}\ngt гп gten gtenglish gt-english gtranslate\tGoogle Translate (to English)\ttranslate.google.com/#auto/en/{s}\ngv гв\tGoogle Video\twww.google.com/search?tbm=vid&q={s}\njá\tJá.is\tja.is/?q={s}\njd\t京东网上商城\tsearch.jd.com/Search?keyword={s}&enc=utf-8\nkg кг\tKG-Portal\tkg-portal.ru/?search&s_str={s}\nor\tObchodní rejstřík – Ministerstvo spravedlnosti České republiky\tor.justice.cz/ias/ui/rejstrik-$firma?jenPlatne=PLATNE&nazev={s}&polozek=50&typHledani=STARTS_WITH\npa\tPáginas Amarillas\twww.paginasamarillas.es/search/all-ac/all-ma/all-pr/all-is/all-ci/all-ba/all-pu/all-nc/1?what={s}\npe\tDicionário Porto Editora\twww.infopedia.pt/dicionarios/pesquisa/{s}\nqc\tQuestões de Concursos\twww.qconcursos.com/busca?q={s}\nsz\tSüddeutsche Zeitung\tsuche.sueddeutsche.de/news?search={s}\nty yt υτ ют you ytb ютуб watch youtube\tYouTube\twww.youtube.com/results?search_query={s}\nub\tGöteborgs universitetsbibliotek / University of Gothenburg library\tgu-se-primo.hosted.exlibrisgroup.com/primo-explore/search?query=any,contains,{s}&tab=default_tab&search_scope=default_scope&vid=46GUB_VU1&lang=sv_SE&offset=0\nvk вк\tVkontakte\tvk.com/search?c[q]={s}&c[section]=auto\nvz\tVerslo žinios\twww.vz.lt/section/?template=search&search={s}\nyr\tyr.no/NRK/Meteorologisk institutt Weather\twww.yr.no/nb/søk?q={s}\nys яп яс yad ytr slov yaslovari\tYandex Translate\ttranslate.yandex.ru/?text={s}\nвн\tвикиновости\tru.wikinews.org/wiki/Служебная:Поиск?search={s}\nвс wikru wiktru\tВикисловарь\tru.wiktionary.org/w/index.php?search={s}\nгз keep гзаметки\tGoogle Keep\tkeep.google.com/#search/text={s}\nгк\tGoogle Images Russian\twww.google.ru/search?q={s}&tbm=isch\nгн gnru\tGoogle News RU\twww.google.ru/search?q={s}&tbm=nws&cad=h\nгс гпрез гслайд gslides гслайдс гпрезентации\tGoogle Slides\tslides.google.com/presentation/u/0/?q={s}\nгш gsh гшит гшитс gsheet gsheets гтаблицы gspreadsheets\tGoogle Spreadsheets\tdocs.google.com/spreadsheets/u/0/?q={s}\nд2 d2r drive2 драйв2\tDrive2.ru\twww.drive2.ru/search?text={s}\nкп kino kpoisk кинопоиск\tKinopoisk\twww.kinopoisk.ru/index.php?first=no&what=&kp_query={s}\nмш myshows\tmyshows.ru\tmyshows.me/search/?q={s}\nпш\tGoogle Images (ru)\twww.google.ru/search?tbm=isch&q={s}\nрк rcruen реверсо\tReverso Context Russian-English\tcontext.reverso.net/translation/russian-english/{s}\nрт рутуб rutube\tRuTube\trutube.ru/search.html?page=index&search={s}&search_type=track\nяв yav\tYandex Video\tya.ru/video/search?text={s}\nяк yai yak\tYandex Images\tya.ru/images/search?text={s}\nям mya яма yama yandexm ямаркет\tYandex Market\tmarket.yandex.ru/search?text={s}\n사전 stdict\tStandard Korean Language Dictionary\tstdict.korean.go.kr/search/searchResult.do?searchKeyword={s}\n3ds exaled\tDassault Systèmes\twww.3ds.com/search/?q={s}\na.a\tAktüel Adam\taktueladam.com/?s={s}\naae aax àax albex\tAlbum Art Exchange\twww.albumartexchange.com/covers.php?q={s}\naat\tArt & Architecture Thesaurus® Online\twww.getty.edu/vow/AATServlet?english=N&find={s}&logic=AND&page=1&note=\namx amazonmx\tAmazon México\twww.amazon.com.mx/s?k={s}\nart\tApărătorul Ortodox\twww.aparatorul.md/?s={s}\naru arukereso\tÁrukereső\twww.arukereso.hu/CategorySearch.php?st={s}\nasi\tAsíHablamos\twww.asihablamos.com/www/significado/palabra/{s}\nbbm\tBiblioteca Brasiliana Guita e José Mindlin\tdigital.bbm.usp.br/simple-search?location=&query={s}\nbdg bdt bedetheque\tBedethèque\twww.bedetheque.com/search/tout?RechTexte={s}&RechWhere=0\nbdl\tBanque de dépannage linguistique\tbdl.oqlf.gouv.qc.ca/bdl/gabarit_bdl.asp?T1={s}&T3.x=0&T3.y=0\nbgm\tBangumi 番组计划\tbgm.tv/subject_search/{s}?cat=all\nbin\tBeygingarlýsing íslensks nútímamáls\tbin.arnastofnun.is/leit/?q={s}\nbkl\t博客來\tsearch.books.com.tw/search/query/key/{s}/cat/all\nblk booklooker\tBooklooker\twww.booklooker.de/Bücher/Angebote/infotext={s}\nbna\tBanco de la Nación Argentina\twww.bna.com.ar/Buscador?q={s}\nbpb\tBundeszentrale für politische Bildung\twww.bpb.de/suche/?suchwort={s}&suchen=Suchen\nbpp\tBibliothèques de prêt de la Ville de Paris\tbibliotheques.paris.fr/Default/search.aspx?SC=CATALOGUE&QUERY={s}&QUERY_LABEL=\nbvs\tBiblioteca Virtual em Saúde\tpesquisa.bvsalud.org/regional/?q={s}\nchm\tLa chaine météo\twww.lachainemeteo.com/synthese-previsions-meteo-{s}\nclt\t東京都の図書館横断検索 | カーリル\tcalil.jp/local/search?csid=tokyo&q={s}\ncsn\tCatálogo cisne UCM\tcisne.sim.ucm.es/search*spi~S/X?SEARCH={s}&sort=D\ndba\tDen Blå Avis\twww.dba.dk/soeg/?soeg={s}\ndcs\tRutgers University – Digital Classroom Services\tdcs.rutgers.edu/search/node/{s}\nded\tDedalus - Catálogo Geral\tdedalus.usp.br/F/2GT4AME1FV9M25Q886NF9PCLB2BK39NF8XMFRXNHCQIL1JX5IG-19193?func=find-b&request={s}&find_code=WRD&adjacent=N&local_base=USP01&x=39&y=11&filter_code_1=WLN&filter_request_1=&filter_code_2=WYR&filter_request_2=&filter_code_3=WYR&filter_request_3=&filter_code_4=WMA&filter_request_4=&filter_code_5=WBA&filter_request_5=\ndin\tDicionário inFormal\twww.dicionarioinformal.com.br/{s}\ndle rae\tDiccionario de la lengua española, 23.ª Edición, RAE\tdle.rae.es/?w={s}\ndme\tDMM英会話なんてuKnow?\teikaiwa.dmm.com/uknow/search/?keyword={s}\ndmf\tDictionnaire du Moyen Français\twww.cnrtl.fr/definition/dmf/{s}\ndnv\tDiccionari Normatiu Valencià\twww.avl.gva.es/lexicval/dnv?paraula={s}\ndoe\tDas Örtliche\twww.dasoertliche.de/Controller?form_name=search_inv&page=5&context=4&action=43&ph={s}\ndpd\tDiccionario panhispánico de dudas\tlema.rae.es/dpd/?key={s}\ndrw\tDeutsches Rechtswörterbuch\tdrw-www.adw.uni-heidelberg.de/drw-cgi/zeige?term={s}&index=lemmata\ndsn retskriv\tDansk Sprognævn\tdsn.dk/?retskriv={s}&ae=0\ndsv\tDSV SU\tdsv.su.se/sök?q={s}\ndwb\tDeutsches Wörterbuch von Jacob Grimm und Wilhelm Grimm\twoerterbuchnetz.de/DWB/?lemma={s}\ndwe\tDW - Actualidad en español\twww.dw.com/search/es?languageCode=es&item={s}\ne2u\tАнглійсько-українські словники\te2u.org.ua/s?w={s}&dicts=all&highlight=on\neir\tEncyclopædia Iranica\twww.iranicaonline.org/articles/search/keywords:{s}\nekk\tebay Kleinanzeigen Köln\twww.ebay-kleinanzeigen.de/s-koeln/{s}/k0l945\nekm\teBay Kleinanzeigen München\twww.ebay-kleinanzeigen.de/s-muenchen/{s}/k0l6411\neow\t英辞郎 on the WEB Pro\teowp.alc.co.jp/search?q={s}\nfcb\tFC Bayern München\twww.fcbayern.de/de/search#search={s}&chronology=chrono\nfdb\tFilmová Databáze\twww.fdb.cz/vyhledavani.php?co=vsechno&hledat={s}\nfes\tEesti fraseologismide elektrooniline alussõnastik\twww.folklore.ee/justkui/sonastik/?otsing={s}&paring=Otsi\ngaf\tGaffiot latin -> français\twww.lexilogos.com/latin/gaffiot.php?q={s}\ngai гии googleai\tGoogle AI Mode\twww.google.com/search?q={s}&udm=50\ngbg гбг\tGoogle BG\twww.google.bg/search?q={s}\ngdz\tGöttinger Digitalsieriungszentrum\tgdz.sub.uni-goettingen.de/en/dms/suche/?tx_goobit3_search[formquery]={s}&tx_goobit3_search[order]=1&tx_goobit3_search[default]=METADATA&tx_goobit3_search[orderfield]=BYCREATOR&tx_goobit3_search[link]=0\ngic гкк\tGoogle Images Classic\twww.google.com/search?q={s}&tbm=isch&sout=1\ngoe\tStadtportal Göttingen\twww.goettingen.de/portalsuche.html?keyword={s}\ngoo\tgoo検索\tsearch.goo.ne.jp/web.jsp?MT={s}&IE=UTF-8&OE=UTF-8\ngre брэ bigenc\tБольшая российская энциклопедия\tbigenc.ru/search?q={s}\ngue guenstiger\tGünstiger.de\twww.guenstiger.de/Katalog/Preis.pl?suche={s}\ngyk kerdes\tGyakorikérdések.hu\twww.gyakorikerdesek.hu/kereses.php?keres={s}\nijp ujc\tInternetová jazyková příručka\tprirucka.ujc.cas.cz/?slovo={s}\nisl\tİslam Ansiklopedisi\tislamansiklopedisi.org.tr/arama/?q={s}&p=m\njlm\tJean-Luc Mélenchon\twww.jean-luc-melenchon.fr/?s={s}\nkji\t漢字辞典オンライン (Online kanji dictionary)\tkanji.jitenon.jp/cat/search.php?getdata={s}\nliu\tLinköping University\tsearch.liu.se/en/?query={s}\nlmc\tLes maîtres composeurs\tles-maitres-composeurs.fr/?s={s}&post_type=product\nlmu\tUniversitätsbibliothek der Ludwig-Maximilians-Universität (LMU) München\topac.ub.uni-muenchen.de/TouchPoint/start.do?View=sunrise&Language=de&Query=-1=\"{s}\"\nlnu\tLinnéuniversitetet Bibliotek LNU\tlnu-se-primo.hosted.exlibrisgroup.com/primo-explore/search?query=any,contains,{s}&search_scope=default_scope&sortby=rank&vid=primo-custom-lnu&pcAvailability=false&lang=sv_SE\nlor лор\tLinux.org.ru\twww.linux.org.ru/search.jsp?q={s}&range=ALL&interval=ALL&user=&_usertopic=on\nlpo\tLa Política Online\twww.lapoliticaonline.com/0/buscar/index.vnc?id={s}\nlsf\tLibrerías Santa Fe\twww.lsf.com.ar/resulta.aspx?key={s}\nmdu\tManual do Usuário\tmanualdousuario.net/?s={s}\nmdz\tMünchener DigitalisierungsZentrum\tdigitale-sammlungen.de/search?query={s}\nmfx morfix מורפיקס\tMorfix\twww.morfix.co.il/{s}\nmgm\tTürkiye Cumhuriyeti Orman ve Su İşleri Bakanlığı Meteoroloji Genel Müdürlüğü\twww.mgm.gov.tr/tahmin/il-ve-ilceler.aspx?il={s}\nmkp\tMěstská knihovna v Praze\tsearch.mlp.cz/cz/?query={s}\nmrw\tMRW España\twww.mrw.es/seguimiento_envios/MRW_resultados_consultas.asp?modo=nacional&envio={s}\nmvv\tMünchner Verkehrs- und Tarifbund (MVV)\tefa.mvv-muenchen.de/index.html?name_destination={s}\nmyo\tMedios y Opinión\twww.plazademayo.com/mediosyopinion/?s={s}\nmyt ytm ютм ytmu ytmusic\tYouTube Music\tmusic.youtube.com/search?q={s}\nnbd bokmålsordboka\tBokmålsordboka\tordbokene.no/nob/bm/{s}\nnem m163\t网易云音乐\tmusic.163.com/#/search/m/?s={s}\nngü\tNGÜ auf Bibleserver\twww.bibleserver.com/search/NGÜ/{s}\nnls\tNational Library of Scotland=Leabharlann Nàiseanta na h-Alba\tsearch.nls.uk/discovery/search?query=any,contains,{s}&tab=MainCatalogue&search_scope=MainCatalogue&vid=44NLS_INST:44NLS_VU1&offset=0\nnlw\tNolife-Wiki\tnolife-wiki.fr/index.php?title=Spécial:Recherche&go=Lire&search={s}\nnoi\tCCF NOI 官网\twww.noi.cn/search.html?q={s}\nnoz\tNeue Osnabrücker Zeitung\twww.noz.de/suche/?q={s}\nnzz\tNeue Zürcher Zeitung\twww.nzz.ch/suche?form[q]={s}\noas\tOffres à Saisir\twww.offresasaisir.fr/recherche?q={s}\nole\tOlé\tbuscador.ole.com.ar/{s}\noqc\tOùQuoiComment\twww.ouquoicomment.ch/?s={s}&search_by=all\nord\tNorstedts ordböcker\tne.ord.se/ordbok/svenska/engelska/sök/{s}\noru\tÖrebro University\twww.oru.se/funktioner/sokresultat/?query={s}\npap\tPapskubber.dk\twww.papskubber.dk/?q={s}&s=search&submitbutton=Søg\npkb пкб pikabu пикабу\tPikabu.ru\tpikabu.ru/search.php?q={s}\npor\tPoradnia Języka Polskiego\tsjp.pwn.pl/poradnia/szukaj/{s}.html\nqes\tQuora Español\tes.quora.com/search?q={s}\nqim qimartiste quebecinfomusique\tQuébec Info Musique\twww.qim.com/artistes/artiste.asp?search={s}\nqun\t群点科技\tqunwang6.github.io/?q={s}\nr2u\tРосійсько-українські словники\tr2u.org.ua/s?w={s}&scope=all&dicts=all&highlight=on\nrcf\tRCF, Radio Chrétienne Francophone\trcf.fr/rechercher/{s}\nrex\tREX – The Royal Library and Copenhagen University Library Service\trex.kb.dk/primo_library/libweb/action/search.do?fn=search&vl(freeText0)={s}\nrkn\tРоскомсвобода (rublacklist)\treestr.rublacklist.net/search/?q={s}\nrte\tRaidió Teilifís Éireann\twww.rte.ie/search/?query={s}\nrts\tRadio télévision suisse\twww.rts.ch/services/recherche/?q={s}\nrxp рукс руксперт\tRuxpert\truxpert.ru/index.php?search={s}\nscz\tABZ.cz: slovník cizích slov\tslovnik-cizich-slov.abz.cz/web.php/hledat?typ_hledani=prefix&cizi_slovo={s}\nsin sinonimos\tDicionário de Sinônimos\twww.sinonimos.com.br/{s}\nsjp\tSłownik Języka Polskiego\tsjp.pwn.pl/szukaj/{s}.html\nsk1\tSk1er’s Stats\tsk1er.club/stats/{s}\nskd korpus slovak slovniky\tSlovenské slovníky\tslovnik.juls.savba.sk/?w={s}\nsys\tSünonüümisõnastik\twww.eki.ee/dict/sys/index.cgi?Q={s}&F=M&C06=en\ntåg\tTåginformation Sverige (Trafikverket)\twww.trafikverket.se/trafikinformation/tag/?&TrainOrStation={s}\ntdg\tTribune de Genève\twww.tdg.ch/services/recherche/?order=date&q={s}&submitSearch=Chercher&date=alle\ntdk\tTürk Dil Kurumu\tsozluk.gov.tr/?kelime={s}\nthb\tTHBWiki\tthwiki.cc/特殊:搜索?search={s}&go=前往&searchToken=d3hpaqueyzu0cl5im2izrofz8\ntib\tTIB/UB-OPAC (Library of Leibniz Universität Hannover)\topac.tib.uni-hannover.de/DB=1/CHARSET=UTF-8/SRCH?IKT=1016&TRM={s}\ntmk\tTemátika\twww.tematika.com/catalogsearch/result/?q={s}\nubl\tUniversitätsbibliothek Leipzig\tkatalog.ub.uni-leipzig.de/Search/Results?lookfor={s}\nubt\tUniversitätsbibliothek Tübingen\trds-tue.ibs-bw.de/opac/RDSIndex/Search?lookfor={s}\nubu\tUbuWeb\tsearch.freefind.com/find.html?si=61902956&pid=r&n=0&_charset_=UTF-8&bcd=÷&query={s}\nugo\tUGO decoración\twww.ugodecoracion.com/buscar?controller=search&orderby=position&orderway=desc&search-cat-select=0&search_query={s}&submit_search=\nuib norsk ordbok\tBokmålsordboka og Nynorskordboka\tordbokene.no/nob/bm,nn/{s}\nuio\tUiO emnesøk\twww.uio.no/studier/emner/?course-query={s}&vrtx=search&searchMode=emne\nuja\tUniversidad de Jaén\twww.ujaen.es/search?s={s}\nulb\tBibliothèques de l'Université Libre de Bruxelles\tcibleplus.ulb.ac.be/primo-explore/search?query=any,contains,{s}&tab=default_tab&search_scope=default_scope&vid=32ULB_VU1&lang=fr_FR&offset=0\nvcp\tVCP Sanitärfachhandel\tshop.vcp-san.at/index.php?main_page=advanced_search_result&search_in_description=1&keyword={s}\nvgn\tVer­kehrs­ver­bund Groß­raum Nürn­berg\twww.vgn.de/verbindungen/?td={s}\nvkv вкв\tVkontakte video\tvk.com/video?q={s}\nwbj\tWikibooks JP\tja.wikibooks.org/w/index.php?search={s}&title=特別:検索&go=表示\nwhe ויקי hewiki wikihe hebwiki\tHebrew Wikipedia\the.wikipedia.org/w/index.php?search={s}\nwob\tWorld of Boardgames\twww.worldofboardgames.com/webshop-sok.php?searchString={s}&search=S�k\nwoo воо\tWooordHunt\twooordhunt.ru/word/{s}\nwse\tWikipedia – Friddje diehtosátnegirji\tse.wikipedia.org/w/index.php?search={s}\nzhi zhihu\t知乎\twww.zhihu.com/search?type=content&q={s}\nzli\tZLI Zürich\twww.zli.ch/service/suche/?q={s}\nςγρ\tgreek wikipedia\tel.wikipedia.org/wiki/?search={s}\nднс dnsshop\tDNS\twww.dns-shop.ru/search/?q={s}\nлео leor leoru\tLEO Dictionary Russian\tdict.leo.org/russisch-deutsch/{s}\nсцп scpru\tSCP foundation --- Russian branch\tscpfoundation.net/search:site/q/{s}\nтст te-st теплица\tТеплица социальных технологий\tte-st.ru/?s={s}\nюла youla\tYoula / Юла\tyoula.ru/?q={s}\nяму yamu yamusic\tYandex Music\tmusic.yandex.ru/search?text={s}\nնայ\tNayiri\tnayiri.com/search?l=hy_LB&dt=HY_HY&r=0&query={s}\nחוק\tIsraeli Open Law project at Hebrew Wikisource\the.wikisource.org/w/index.php?search=חוק+{s}\n1177\t1177 Vårdguiden\twww.1177.se/Sok/?q={s}\n11st\t11번가\tsearch.11st.co.kr/SearchPrdAction.tmall?method=getTotalSearchSeller&kwd={s}\n2gis 2гис двагис дубльгис\t2GIS\t2gis.ru/search/{s}\nabol\tÅbo Alma-Finna\tabo.finna.fi/Search/Results?lookfor={s}&type=AllFields\nacad акад академик\tСловари и энциклопедии на Академике\tdic.academic.ru/searchall.php?SWord={s}\nadme адми\tAdme.ru\twww.adme.ru/search/?q={s}\nagri\tAgri-Réseau\twww.agrireseau.net/documents?r={s}\nbanq\tBibliothèque et Archives Nationales du Québec\twww.banq.qc.ca/techno/recherche/rms.html?keyword={s}&Recherche=tout&fonction=chercher&afficherPortail=checked&afficherIris=checked&afficherPistard=checked&afficherColNum=checked\nbdtr\t百度翻译\tfanyi.baidu.com/#en/zh/{s}\nbfde\tbabelfish.de\twww.babelfish.de/dict?query={s}&src=auto&dst=en&submit=übersetzen\nbsag\tBremer Straßenbahn AG\twww.bsag.de/index.php?q={s}\nbund\tBund für Umwelt und Naturschutz\twww.bund.net/service/suchergebnis/?L=0&q={s}\nbup8\tUniversité Paris 8 (Bibliothèque)\tcatalogue.bu.univ-paris8.fr/cgi-bin/koha/opac-search.pl?idx=&q={s}\ncnne\tCNN en español\tcnnespanol.cnn.com/?s={s}\ncsfd\tČSFD\twww.csfd.cz/hledat/?q={s}\ncybl кибл киберленинка\tКиберленинка\tcyberleninka.ru/search?q={s}\nddic 다음사전 daumdic\tDaum 어학사전\tdic.daum.net/search.do?q={s}\ndeco\tDecoración 2.0\tdecoracion2.com/search/{s}\ndefr\tdict.cc Deutsch-Französisch\tdefr.dict.cc/?s={s}\ndenl\tDict.cc Deutsch-Niederländisch\tdenl.dict.cc/?s={s}\ndhbb\tDicionário Histórico e Biográfico Brasileiro do CPDOC\twww.fgv.br/cpdoc/acervo/arquivo?busca={s}&TipoUD=0&MacroTipoUD=0&nItens=100\ndplg\tDicionário de Pronúncia da Língua Galega\tilg.usc.es/pronuncia/?pq=&q={s}&l=1&c[]=0\ndrae\tDiccionario de la Lengua Española\tdle.rae.es/srv/fetch?w={s}&m=30\ndrom дром\tdrom.ru\twww.drom.ru/search/?q={s}\neksi ekşi sozluk eksisozluk\tEkşi Sözlük\teksisozluk.com/?q={s}\nekss\tEesti keele seletav sõnaraamat\twww.eki.ee/dict/ekss/index.cgi?Q={s}&F=M\nfass\tFass allmänhet\twww.fass.se/m/sok/{s}/public\nffch\tadmin.ch - Feuille fédérale\twww.admin.ch/opc/search/?lang=fr&language[]=fr&product[]=fg&text={s}&lang=fr\nfinf\tFinf-Forum (Forum des Fachrats Informatik der Leibniz Universität Hannover)\tforum.finf.uni-hannover.de/index.php?form=Search&q={s}\nfran\tSlovarji Inštituta za slovenski jezik Frana Ramovša ZRC SAZU\twww.fran.si/iskanje?View=2&Query={s}\ng100 г100\tGoogle Search 100 Results\twww.google.com/search?q={s}&tbo=1&num=100\ngael\tFóclair.ie New English-Irish Dictionary\twww.focloir.ie/en/spellcheck/ei/?q={s}\ngcal гкал calendar календарь\tGoogle Calendar\tcalendar.google.com/calendar/b/0/r/search?q={s}\nggif ггиф\tGoogle Images (Animated)\twww.google.com/search?q={s}&site=webhp&tbm=isch&tbs=itp:animated\ngnbe\tGoogle news België\tnews.google.com/news/search/section/q/{s}/?gl=BE&ned=nl_be&hl=nl\ngode\tgoo 辞書 英和/和英 (en)\tdictionary.goo.ne.jp/word/en/{s}/\ngodj\tgoo 辞書 英和/和英\tdictionary.goo.ne.jp/srch/jn/{s}/m1u/\ngods\tgoo 辞書 類語\tdictionary.goo.ne.jp/thsrs/3913/meaning/m1u/{s}/\ngwes\tGames Workshop Webstore España\twww.games-workshop.com/es-ES/searchResults?_dyncharset=UTF-8&_dynSessConf=7453102396832862391&qty=&sorting=&view=&Ntt={s}\nhabr хабр\tHabraHabr\thabr.com/ru/search/?&q={s}\nhuma\tL'Humanité\twww.humanite.fr/search/{s}\nigif\tImgur — gifs\timgur.com/search/score?q=ext:gif+{s}\nikso\tIkso Kantaro\tkantaro.ikso.net/?do=search&id={s}&fulltext=Serĉo\ninah\tInstituto Nacional de Antropología e Historia\twww.inah.gob.mx/buscador?searchword={s}\njuls\tSlovníkový portál\tslovniky.juls.savba.sk/?w={s}&s=exact&c=608a&d=kssj4&d=psp&d=sssj&d=scs&d=sss&d=peciar&d=ma&d=hssjV&d=bernolak&d=obce&d=priezviska&d=un&d=locutio&d=pskcs&d=psken&d=noundb&ie=utf-8&oe=utf-8#\njwde\tJehovas Zeugen — Offizielle Website: jw.org\twww.jw.org/de/suche/?q={s}\njwes\tSitio oficial de los testigos de Jehová: jw.org\twww.jw.org/es/búsquedas/?q={s}:\nkeel\te-keelenõu\tkn.eki.ee/?Q={s}\nkirp\tKrajowa Izba Radców Prawnych\tkirp.pl/?s={s}\nkwzf\t묻지마 검색\tkwzf.net/#search={s}&page=1\nlaec\tLAEC.fr – Le programme de Jean-Luc Mélenchon en ligne – L'Avenir En Commun\tlaec.fr/recherche?termes={s}\nleof leofr\tLEO Dictionary French\tdict.leo.org/französisch-deutsch/{s}\nlibe\tLibération\twww.liberation.fr/recherche/?q={s}\nlidf lingf\tLinguee Deutsch <-> Français (German <-> French)\twww.linguee.de/deutsch-franzoesisch/search?source=auto&query={s}\nlifd linfd\tLinguee Français <-> Deutsch (German <-> French) with French interface\twww.linguee.fr/francais-allemand/search?source=auto&query={s}\nlove\tLÖVE\tlove2d.org/w/index.php?title=Special:Search&search={s}&go=Go\nlsdh\tLa sombra del helicóptero\tlasombradelhelicoptero.com/?s={s}\nmedf\tMechanical Engineering » Discussion Forum » Questions & Answers\tmechanicalsite.com/?s={s}\nmlmx mercadolibremx\tMercadolibre México\tlistado.mercadolibre.com.mx/{s}\nmmnt ммнт mamont мамонт\tMamont\twww.mmnt.ru/get?st={s}&in=w\nmppb\tMedienpädagogik Praxis-Blog\twww.medienpaedagogik-praxis.de/?s={s}\nnaob\tNAOB – Det Norske Akademis ordbok\tnaob.no/søk?q={s}\nosaa\tOSAA Wiki\tosaa.dk/wiki/index.php?title=Speciel:Search&search={s}&go=Gå+til\nozon озон\tOZON\twww.ozon.ru/search/?text={s}\npmfe\tPale Moon forum en español\tforum.palemoon.org/search.php?keywords={s}&fid[0]=9\npwde pokewiki\tPokéWiki.de\twww.pokewiki.de/index.php?search={s}&button=&title=Spezial:Suche\nqima qimalbum\tQuébec Info Musique (album)\twww.qim.com/albums/albums.asp?search={s}\nrsch\tadmin.ch - Recueil systématique\twww.admin.ch/opc/search/?text={s}&lang=fr&product[]=cc&date_range_min=&date_range_max=&d_compilation=both&d_is_in_force=yes&thesaurus=1\nrtes\tRT en Español\tactualidad.rt.com/search?q={s}\nrtve\tCorporación de Radio y Televisión Española\twww.rtve.es/buscador/?q={s}\nruen кгут руан руен\tGoogle Translate (ruen)\ttranslate.google.com/#ru/en/{s}\nrufr кгак руфр\tGoogle Translate RU-FR\ttranslate.google.com/#ru/fr/{s}\nsack\tSackmühle\twww.sackmuehle.de/?s=({s})\nsaob svenska\tSvenska Akademiens Ordböcker\tsvenska.se/tre/?sok={s}&pz=1\nsbrm\tslounik.org: беларускія слоўнікі і энцыкляпэдыі\twww.slounik.org/search?dict=&search={s}\nsezs\tSeznam.cz Slovník En-Cz\tslovnik.seznam.cz/en-cz/word/?q={s}\nsiec\tSinònims - Institut d'Estudis Catalans\tsinonims.iec.cat/sinonims_cerca_sin.asp?pclau2={s}&button=Cerca+arreu\nsokr сокр\tSokr.ru - словарь сокращений\tsokr.ru/{s}/\nsopt\tStack Overflow em Português\tpt.stackoverflow.com/search?q={s}\nsqfa скфа\tSquare Faction\tsquarefaction.ru/main/search/google?searchQuery={s}\nsrde\tSaarländischer Rundfunk\twww.sr.de/sr/suche.jsp?phrase={s}\nssjc\tSlovník spisovného jazyka českého\tssjc.ujc.cas.cz/search.php?heslo={s}\nsued\tsüddeutsche.de\twww.sueddeutsche.de/news?search={s}\nsuub\tStaats- und Universitätsbibliothek Bremen\tsuche.suub.uni-bremen.de/cgi-bin/CiXbase/brewis/CiXbase_search?act=search&INDEXINFO=awCN&LAN=DE&ORDER=&IHITS=15&FHITS=15&PRECISION=220&RELEVANCE=40&NO_RBITS=&n_dtyp=1LZ&n_rtyp=ceEdX&index=L&XML_STYLE=/styles/cns-DE.xml?20130610&dtyp=&mtyp=&section=&term={s}&CID=&x=0&y=0\nsvwe\tStardew Valley Wiki Español\tes.stardewvalleywiki.com/{s}\nthme\tThomann en Español\twww.thomann.de/es/search_dir.html?sw={s}&smcs=80cfba\nubfr\tUniversitätsbibliothek Freiburg\tkatalog.ub.uni-freiburg.de/opac/RDSIndex/Search?lookfor={s}&source=homepage\nubhd\tUniversitätsbibliothek Heidelberg\twww.ub.uni-heidelberg.de/suche/suche.html?q={s}\nubks\tUniversitätsbibliothek Kassel\thds.hebis.de/ubks/Discover/EBSCO?lookfor={s}\nulbd\tUniversitätsbibliothek Düsseldorf\tkatalog.ulb.hhu.de/Search/Results?lookfor={s}&type=AllFields\nunja\tアンサイクロペディア\tja.uncyclopedia.info/wiki/{s}\nuxul\tEin Templatesystem Für Templatesysteme\tuxul.de/find?search={s}\nvdfn\tVandale français-néerlandais\twww.vandale.nl/opzoeken?pattern={s}&lang=fn\nwaru worldart ворлдарт\tWorld-Art.ru\twww.world-art.ru/search.php?public_search={s}&global_sector=all\nwhes whowes\tWikihow Español\tes.wikihow.com/wikiHowTo?search={s}\nwifr wtfr wiktfr fr.wiktionary\tWiktionary Français\tfr.wiktionary.org/wiki/{s}\nwjvf\tWiki de JV Flux\twiki.jvflux.com/index.php?title=Spécial:Recherche&search={s}\nwklt\tLithuanian Wiktionary (Vikižodynas)\tlt.wiktionary.org/w/index.php?search={s}\nwqes\tWikiquote Español\tes.wikiquote.org/w/?search={s}\nwqpl\tWikiquote Polish\tpl.wikiquote.org/w/index.php?search={s}&title=Specjalna:Szukaj&go=Przejdź\nwsfr\tWikisource (FR)\tfr.wikisource.org/w/index.php?search={s}&title=Spécial:Recherche&go=Lire\nwsjp\tWielki Słownik Języka Polskiego\twsjp.pl/index.php?szukaj={s}&pwh=0\nwtbg\tУикиречник\tbg.wiktionary.org/wiki/{s}\nwtpt wiktpt\tWikcionário (PT)\tpt.wiktionary.org/wiki/{s}\nwtsv\tWiktionary (SV)\tsv.wiktionary.org/w/index.php?search={s}&button=&title=Special:Sök\nwtta\tவிக்சனரி (Wiktionary Tamil)\tta.wiktionary.org/wiki/Special:Search?search={s}&go=Go\nwtvi\tWiktionary tiếng Việt\tvi.wiktionary.org/w/index.php?search={s}\nwves\tWikivoyage español\tes.wikivoyage.org/w/index.php?search={s}\nwvfr\tWikivoyage Français\tfr.wikivoyage.org/w/index.php?search={s}\nwvpt\tWikivoyage Português\tpt.wikivoyage.org/w/index.php?search={s}\nwwes\tWikiWand en Español\twww.wikiwand.com/es/{s}\nwwpt\tWikiwand em Portugês\twww.wikiwand.com/pt/{s}\nwwtr\tWikiWand Türkçe\twww.wikiwand.com/tr/{s}\nyttv юттв\tYouTube TV\ttv.youtube.com/search/{s}\nytwd\tYahoo奇摩字典\ttw.dictionary.search.yahoo.com/search?p={s}\nzdic\t汉典\twww.zdic.net/search/?q={s}\nβικι\tΒικιπαίδεια\tel.m.wikipedia.org/wiki/{s}\nгост\tdocs.cntd.ru\tdocs.cntd.ru/search/intellectual?q={s}\nлица faces\tGoogle Images (Faces)\twww.google.com/search?tbm=isch&tbs=itp:face&q={s}\nмапс\tGoogle Maps BG\twww.google.bg/maps/search/{s}/\nнпсд\tНПСД\tnpsd.party/?s={s}\nобои wallpaper\tGoogle Images (wallpapers)\tgoogle.com/search?tbm=isch&imgsz=xxlarge&gbv=2&safe=off&q={s}+wallpaper&btnG=Search+Images&tbs=imgo:1\nуики\tWikipedia (BG)\tbg.wikipedia.org/wiki/{s}\nхайн hinews хайньюс\tHi-News.ru\thi-news.ru/?s={s}\n360so\t360搜索\twww.so.com/s?q={s}\nadefb\tAmazon.de Fremdsprachige Bücher\twww.amazon.de/s?k={s}&i=english-books\naladi\tCatàleg de la Xarxa de Biblioteques Municipals de la Diputació de Barcelona\taladi.diba.cat/search*cat/-{s}\naltbe\tAlternate België\twww.alternate.be/html/search.html?query={s}\nargep\tÁrGép\twww.argep.hu/main.aspx?suche={s}&x=0&y=0\nasahi\t朝日新聞\tsitesearch.asahi.com/.cgi/sitesearch/sitesearch.pl?Keywords={s}\natilf\tAcadémie Française\tacademie.atilf.fr/9/consulter/{s}?page=1\navito авито\tAvito\twww.avito.ru/?q={s}\nbazos\tBazoš.cz\twww.bazos.cz/search.php?hledat={s}\nbbusp\tBiblioteca Brasiliana Guita e José Mindiin\tdigital.bbm.usp.br/simple-search?location=&query={s}&rpp=100\nbdimg\t百度图片\timage.baidu.com/search/index?tn=baiduimage&ipn=r&ct=201326592&cl=2&lm=-1&st=-1&fm=index&fr=&hs=0&xthttps=111111&sf=1&fmq=&pv=&ic=0&nc=1&z=&se=1&showtab=0&fb=0&width=&height=&face=0&istype=2&ie=utf-8&word={s}&oq=test&rsp=-1\nbilka\tBilka\twww.bilka.dk/søg?tekst={s}\nbrreg\tBrønnøysundregistrene\tw2.brreg.no/enhet/sok/treffliste.jsp?navn={s}&orgform=0&fylke=0&kommune=0\ncisne\tCatálogo Cisne UCM\tcisne.sim.ucm.es/search*spi~S/X?SEARCH={s}\nddgal\tDuckDuckGo América Latina con Pale Moon\tduckduckgo.com/?t=palemoon&kl=xl-es&ko=1&k1=1&q={s}\ndhnet\tLa Dernière Heure\twww.dhnet.be/search/?query={s}\ndicpt infopedia\tDicionário Infopédia da Língua Portuguesa\twww.infopedia.pt/dicionarios/lingua-portuguesa/{s}\ndrive гдиск драйв gdrive\tGoogle Drive\tdrive.google.com/drive/search?q={s}\nearth земля\tGoogle Earth\tearth.google.com/web/search/{s}\nenfoc gafoc\tFoclóir\twww.focloir.ie/en/dictionary/ei/{s}\nenges\tEngadget en español\tes.engadget.com/search/?q={s}\neo2en\tglosbe eo › en\tglosbe.com/eo/en/{s}\neorfr\tBase de données d'Éorzéa\tfr.finalfantasyxiv.com/lodestone/playguide/db/search/?q={s}\netnet\tETNet 經濟通\tetnet.com.hk/?q={s}\nfassv\tFass Vårdpersonal\twww.fass.se/LIF/result?userType=0&query={s}\nfbbva fundeu\tFundéu BBVA\twww.fundeu.es/?s={s}\nffinv\t파판14 인벤\tff14.inven.co.kr/dataninfo/item/?itemname={s}&datagroup=search\nfutar\tBKK Futár\tfutar.bkk.hu/search/query/?query={s}\ngagol\tGraf-Anton-Günther Schule\tgymnasium-gag.de/?s={s}\ngizes\tGizmodo en español\tes.gizmodo.com/search?q={s}\ngw2fr\tGuild Wars 2 Wiki Français\twiki-fr.guildwars2.com/index.php?search={s}\nheidi\tUniversitätsbibliothek Heiedelberg OPAC\tkatalog.ub.uni-heidelberg.de/cgi-bin/search.cgi?fsubmit=1&query={s}\nhitta\tHitta.se\twww.hitta.se/sök?vad={s}\nhmiku\t初音ミク Wiki\twww5.atwiki.jp/hmiku/?cmd=search&keyword={s}\nhoror horory horormagoria\tHorormagória\thorormagoria.sk/?s={s}\niciba\t爱词霸\twww.iciba.com/{s}\ninbox гмейл гпочта\tInbox by Gmail\tinbox.google.com/search/{s}\njrady\tIDS JMK – jízdní řády Brno a Jihomoravský kraj\twww.idsjmk.cz/jrady/{s}.pdf\nkbors\tKuldne Börs\tkuldnebors.ee/search/search.mec?search_evt=onsearch&pob_action=search&search_O_string={s}\nkkbib\tKøbenhavns Biblioteker ( Copenhagen Libraries)\tbibliotek.kk.dk/search/ting/{s}\nköket\tKöket\twww.koket.se/search?searchtext={s}\nlibre\t리브레 위키\tlibrewiki.net/wiki/Special:Search?search={s}&go=Go\nlugat\tKubbealtı Lugatı\twww.lugatim.com/s/{s}\nluxor\tKnihkupectví NeoLuxor\tneoluxor.cz/vyhledavani/?query={s}\nmalid\tMálið\tmalid.is/leit/{s}\nmaori māori maoridictionary\tMāori Dictionary\tmaoridictionary.co.nz/search?keywords={s}\nmc-pl\tMinecraft wiki poland\tminecraft-pl.gamepedia.com/index.php?search={s}&title=Specjalna:Szukaj&go=Przejdź\nmsdjp\tMSD Manual Japanese\twww.msdmanuals.com/ja-jp/ホーム/SearchResults?query={s}\nne.se\tSvenska Nationalencyklopedin\twww.ne.se/sök/?t=uppslagsverk&q={s}\nnifty\tNifty\tsearch.nifty.com/websearch/search?cflg=検索&q={s}\nopacp\tUniversitätsbibliothek Potsdam\topac.ub.uni-potsdam.de/DB=1/SET=4/TTL=1/CMD?ACT=SRCHA&IKT=1016&SRT=YOP&TRM={s}\norell\tOrell Füssli\twww.orellfuessli.ch/suche?utf8=%E2%9C%93&filterPATHROOT=&sq={s}\npkmce pocewiki\tPokémon Central Wiki\twiki.pokemoncentral.it/index.php?search={s}\nplatt\tPlattdeutsch-Hochdeutsches Wörterbuch\twww.platt-wb.de/platt-hoch/?term={s}\nproff\tProff\twww.proff.no/rollesøk?q={s}\npucsp\tPUC-SP - Pontifícia Universidade Católica de São Paulo\twww.pucsp.br/buscar?search_api_fulltext={s}&field_area_de_conhecimento=All&field_escola=&type=All\nrconj спряжение\tBab.la Russian Verbs Conjugation\tbab.la/conjugaison/russe/{s}\nrenpl\tReverso Context (enpl)\tcontext.reverso.net/tłumaczenie/angielski-polski/{s}\nrplen\tcontext.reverso.net\tcontext.reverso.net/tłumaczenie/polski-angielski/{s}\nscdpo\tSCD de l'Université de Poitiers (bibliothèques universitaires)\tscd.summon.serialssolutions.com/search?s.q={s}\nsesli\tSesli Sözlük\twww.seslisozluk.net/?ssQBy=0&word={s}\nsmzdm\t什么值得买\tsearch.smzdm.com/?c=home&s={s}\nsogou sougou\t搜狗\twww.sogou.com/web?query={s}\nsspai\t少数派\tsspai.com/search/article?q={s}\ntieba\t百度贴吧\ttieba.baidu.com/f?ie=utf-8&kw={s}\ntmall\t天猫\tlist.tmall.com/search_product.htm?q={s}\ntüren\ttuerenmarkt24\ttuerenmarkt24.de/suche?controller=search&orderby=position&orderway=desc&search_query=deur{s}\ntwpro\tツイプロ\ttwpro.jp/search?word={s}\nubjgu\tUniversitätsbibliothek Mainz\thds.hebis.de/ubmz/Search/Results?lookfor={s}&trackSearchEvent=Einfache+Suche&type=allfields&search=new&submit=Suchen\nufind\tu:find - Universität Wien\tufind.univie.ac.at/de/search.html?filter=all&query={s}\nufret\tU-フレット\twww.ufret.jp/search.php?key={s}\nunbri\tUniversidade de Brasília / Repositório Institucional\trepositorio.unb.br/simple-search?query={s}&submit=Ir\nunigö\tGeorg-August-Universität Göttingen\twww.uni-goettingen.de/de/suche.html?query={s}\nunimc\tUniversità degli Studi di Macerata\twww.unimc.it/@@search?SearchableText={s}\nvarle\tVarlė\twww.varle.lt/search/?q={s}\nvdisk\t微盘\tvdisk.weibo.com/search/?type=public&keyword={s}\nvegas\tVegas\tfind.vegas.com/search?entqr=1&output=xml_no_dtd&sort=date:D:L:d1&entsp=0&client=vegas&ud=1&oe=UTF-8&ie=UTF-8&proxystylesheet=vegas&site=vegas&q={s}&btnG=⌕\nvkdia\tVikidia\tfr.vikidia.org/w/index.php?search={s}&title=Spécial:Recherche&go=Trouver\nw3scn\tw3school中文\twww.google.com/search?q={s}+site:w3school.com.cn\nwaapt\tWe Are All Pokémon Trainers Wiki\twaapt.wiki.tropi.us/wiki/Special:Search/{s}\nwitgr λεξικό\tWiktionary(GR)\tel.m.wiktionary.org/wiki/{s}\nzbozi\tZboží.cz\twww.zbozi.cz/hledani/?q={s}\nайрек irecommend айрекомменд\tIRecommend\tirecommend.ru/srch?query={s}\nгфото gphotos\tGoogle Photos\tphotos.google.com/search/{s}\nкплюс consplus консультант\tConsultant Plus\twww.consultant.ru/search/?q={s}\nასტრო\tAstronet.Ge\tastronet.ge/?s={s}\nتبسيط\tموقع تبسيط\ttapseet.com/?s={s}\n360iso\t360图片\timage.so.com/i?q={s}\nakakce\tAkakçe\twww.akakce.com/arama/?q={s}\nalibro abretelibro\tÁbretelibro\twww.abretelibro.com/foro/search.php?keywords={s}&sf=titleonly\nappinn\t小众软件\twww.appinn.com/?s={s}\narchfr\tarchlinux.fr\twiki.archlinux.fr/index.php?title=Spécial:Recherche&profile=default&search={s}&fulltext=Search\naulete\tiDicionário Aulete\twww.aulete.com.br/{s}\nbaneks\tАнекдоты категории Б\tbaneks.site/search/{s}\nbanglg\tPons (dela)\tde.pons.com/übersetzung?q={s}&l=dela&in=&lf=de\nbeinsa\tbeinsa.bg\tbeinsa.bg/search.php?q={s}&submit=ТЪРСИ&s_type=all&id=&status=1\ncbdbcz\tČeskoslovenská bibliografická databáze\tcbdb.cz/hledat?text={s}\nclanky\tSeznam Články\tclanky.seznam.cz/?q={s}\nclarin\tClarín\twww.clarin.com/buscador/?q={s}\nclimed\tClimed Seviços de Saude\twww.climedweb.com/?s={s}\ncnrtle\tcnrtl étymologie\twww.cnrtl.fr/etymologie/{s}\ncoccoc\tCốc Cốc\tcoccoc.com/search#query={s}\ndiddal\tEncyclopédie de Diderot et d'Alembert\tportail.atilf.fr/cgi-bin/search2e?title={s}&author=&class=&speech=&objtype=&word=&CONJUNCT=PHRASE&PROXY=moins+de&DISTANCE=3&OUTPUT=conc&SYSTEM_DIR=/var/artfla/encyclopedie/textdata/IMAGE/\ndörner\tBücher Dörner Onlineshop\tbuecher-doerner.buchhandlung.de/shop/quickSearch?searchString={s}\nevesta\tEVESTA KASHI KENSAKU\twww.evesta.jp/lyric/search2.php?ct=1&go=検索&a=&ca=0&l=&cl=0&k=&t={s}\nexodus\tεxodus Privacy\treports.exodus-privacy.eu.org/reports/search/{s}\ngandhi gdhimx\tLibrerías Gandhi\twww.gandhi.com.mx/catalogsearch/result/?q={s}\ngbooks гкниги\tBooks.google.com\twww.google.com/search?nfpr=1&tbm=bks&q={s}\ngdmaps\t高德地图\tditu.amap.com/search?query={s}\nggrlaw\tgulden röttger rechtsanwälte - wir schätzen die Kraft achtsamer Kommunikation in Wort und Bild\tggr-law.com/suche/?id=1843&tx_kesearch_pi1[sword]={s}\nicones\tIcônes\ticones.js.org/collection/all?s={s}\nimaths\tImages des mathématiques\timages.math.cnrs.fr/spip.php?page=recherche&page=recherche&recherche={s}\ninkeri\tInkeri Klubi – Клуб Ингрия\tinkeri-klubi.radioviola.net/system/app/pages/search?scope=search-site&q={s}\nitnews\tIT-NEWS: Новости Интернета\tit-news.space/#gsc.q={s}\nkotoba kotobank\tコトバンク\tkotobank.jp/word/{s}\nlesnum lesnumeriques\tLes Numériques\twww.lesnumeriques.com/recherche?q={s}\nlingpl\tLinguee PL\twww.linguee.pl/angielski-polski/tłumaczenie/{s}.html\nlingvo лингво\tLingvo Live\tlingvolive.ru/translate/en-ru/{s}\nlitres литрес\tLitres\twww.litres.ru/pages/rmd_search/?q={s}\nlittre\tDictionnaire Littré\twww.littre.org/definition/{s}\nmaajim\tمعاجم\twww.maajim.com/dictionary/{s}\nmailru мейлру\tgo.mail.ru\tgo.mail.ru/search?fm=1&q={s}\nmeyers\tMeyers Großes Konversationslexikon\twoerterbuchnetz.de/Meyers/?lemme={s}\nnikkei\t日経新聞\tr.nikkei.com/search?keyword={s}\nnpedia dicnico\tニコニコ大百科\tdic.nicovideo.jp/a/{s}\nopachu\tUniversitätsbibliothek Humboldt (Grimmzentrum)\thu-berlin.hosted.exlibrisgroup.com/primo-explore/search?query=any,contains,{s}&search_scope=default_scope&displayField=all&pcAvailabiltyMode=false&dum=true&vid=hub_ub&displayMode=full&bulkSize=30&mode=Basic&tab=default_tab&highlight=true&institution=HUB_UB&sortby=rank&lang=de_DE\npaxgal\tPáxinas Galegas\twww.paxinasgalegas.es/resultados.aspx?tipo=0&texto={s}\npcasio\tPlanète Casio\twww.planet-casio.com/Fr/aide/recherche.php?q={s}\npersee\tPersée\twww.persee.fr/search?q={s}\nperu21\tPerú21\tperu21.pe/buscar/?query={s}\npokedb pokemondb\tPokémon Database\tpokemondb.net/search?q={s}\nponsde ponsge ponsende\tPons (deen)\tde.pons.com/übersetzung?q={s}&l=deen&in=&lf=de\nrcplde\tReverso dictionary Polish- German\tcontext.reverso.net/tłumaczenie/niemiecki-polski/{s}\nshopee\tshopee 蝦皮\tshopee.tw/search/?keyword={s}\nstream\tInternetová televize Stream\twww.stream.cz/vyhledavani?dotaz={s}\nsznsde\tslovnik.seznam.cz němčina\tslovnik.seznam.cz/de/?q={s}\nsznsfr\tSeznam.cz slovník Fr-Cz\tslovnik.seznam.cz/fr-cz/?q={s}\nszotar\tSzótár.net\twww.szotar.net/mind/{s}/\nsztaki\tSZTAKI Szótár\tszotar.sztaki.hu/search?searchWord={s}\ntesoro\tTesoro lexicográfico del español de Puerto Rico\ttesoro.pr/busqueda?q={s}\ntuwlib\tTUW Library\tcatalogplus.tuwien.ac.at/primo_library/libweb/action/dlSearch.do?queryfield=&x=0&y=0&institution=UTW&vid=UTW&tab=default_tab&search_scope=UTW&mode=Basic&indx=1&bulkSize=10&dum=true&highlight=true&pcAvailabiltyMode=false&prefLang=en_US&dummyChar=♥&query=any,contains,{s}&displayField=title\nverbes\tVERBES - Conjugaison française\twww.les-verbes.com/conjuguer.php?verbe={s}\nwebref вебреф вэбреф\tWebReference\twebref.ru/search/?s={s}\nwfdehu\tWebfordítás de-hu\twww.webforditas.hu/szotar.php?S={s}&l1=de&l2=hu\nwfenhu\tWebfordítás en-hu\twww.webforditas.hu/szotar.php?S={s}&l1=en&l2=hu\nwfhude\tWebfordítás hu-de\twww.webforditas.hu/szotar.php?S={s}&l1=hu&l2=de\nwfhuen\tWebfordítás hu-en\twww.webforditas.hu/szotar.php?S={s}&l1=hu&l2=en\nwiktde\tWiktionary, das freie Wörterbuch\tde.wiktionary.org/wiki/Special:Search?search={s}&go=Go\nwikthu\tWiktionary (hu)\thu.wiktionary.org/w/index.php?search={s}&title=Speciális:Keresés\nwiktko\t위키낱말사전\tko.wiktionary.org/wiki/{s}\nwiktsv\tSwedish Wiktionary\tsv.wiktionary.org/w/index.php?search={s}&title=Special:Sök\nwowhes\tWowhead (Español)\tes.wowhead.com/search?q={s}\nwrptes\tWordReference Português-Español\twww.wordreference.com/ptes/{s}\nyamaps yxmaps якарты yandexmaps\tYandex Maps\tya.ru/maps/?text={s}\nzakony\tZákony pre ľudí\twww.zakonypreludi.sk/main/search.aspx?text={s}\nzaycev\tЗайцев.нет!\tzaycev.net/search.html?query_search={s}\nангляз\tВики-учебник Английского Языка\tengramm.su/start?do=search&id={s}\nписьмо compose\tCompose Email (Gmail)\tmail.google.com/mail/?view=cm&to=&su={s}\nموبايل\tأكاديمية الموبايل\tmobilesacademy.com/?s={s}\nadelung\tAdelung: Grammatisch-Kritisches Wörterbuch der Hochdeutschen Mundart\twoerterbuchnetz.de/Adelung/?lemma={s}\nalibros\tÁbrete libro\twww.abretelibro.com/foro/search.php?keywords={s}\nbdbaike\t百度百科\tbaike.baidu.com/item/{s}\nbuscape\tBuscapé\twww.buscape.com.br/cprocura?produto={s}\ncorreos\tLocalizados Correos de España\twww.correos.es/ss/Satellite/site/aplicacion-4000003383089-herramientas_y_apps/detalle_app-sidioma=es_ES?numero={s}\ncoupang\t쿠팡\twww.coupang.com/np/search?component=&q={s}\ncuspide\tCúspide\twww.cuspide.com/resultados.aspx?c={s}\ndeuturk\tDeutsch-Türkisch.net\tdeutsch-tuerkisch.net/suche/{s}\ndicinfo\tDicionário Informal\twww.dicionarioinformal.com.br/{s}/\ndict-ua\tDictionary of Ukrainian Language (Словник української мови)\tsum.in.ua/?swrd={s}\ndivazus\tDivazus ®\tdivazus.com/?s={s}\ne-words\tIT用語辞典 e-Words\te-words.jp/?q={s}\nfantlab фантлаб\tЛаборатория Фантастики\tfantlab.ru/searchmain?searchstr={s}\nffbbunt\tFürstenfeldbruck ist bunt!\tffbbunt.wordpress.com/?s={s}\nfravega\tFrávega\twww.fravega.com/{s}\ngramota грамота\tgramota.ru\tgramota.ru/slovari/dic/?word={s}&all=x\nhapshoe\tHapshoe.com | Aklındaki Ayakkabı, Tıkla Ayağına Gelsin !\twww.hapshoe.com/Arama?1&kelime={s}\nhdrapin\tLES MISCELLANÉES NUMÉRIQUES\thdrapin.com/?s={s}\niacobus\tCatálogo Iacobus - Universidade de Santiago de Compostela\tiacobus.usc.gal/discovery/search?query=any,contains,{s}&tab=Everything&search_scope=MyInst_and_CI&vid=34CISUG_USC:VU1&offset=0\njofogas\tJófogás\twww.jofogas.hu/magyarorszag?q={s}\njustice\tJustice - obchodní rejstřík\tor.justice.cz/ias/ui/rejstrik-$firma?jenPlatne=PLATNE&nazev={s}\nkhamsat\tKhamsat | خمسات\tkhamsat.com/search?utf8=%E2%9C%93&q={s}\nkkbruce\tKingKong Bruce記事\twww.google.com/cse?cx=002209521788924011185:wzz9w-qvlhi&q={s}\nlegisqc\tLégis Québec\tlegisquebec.gouv.qc.ca/fr/result?command=search&length=10&search_type=all&title_search_type=any&corpus=all&corpusType=c&langCont=fr&fragment={s}&shorttitle=&stemmed=stemmed\nlugatım\tKubbealtı Lugati\tlugatim.com/s/{s}\nmaedler\tMÄDLER\twww.maedler.de/ShopSearch?query={s}\nmeneame\tMenéame\twww.meneame.net/search?q={s}\nmeteofr\tMétéo-France\twww.meteofrance.com/recherche/resultats?facet=previsions&lieuId=&lieuType=&search-type=previsions&query={s}\nmostaql\tMostaql | مستقل\tmostaql.com/freelancers?keyword={s}\nmoxo.ir\tموکسو\twww.moxo.ir/?s={s}\nmuragon\tMuragon\tmuragon.com/search/?ie=UTF-8&q={s}&sa=検索\nobrazky\tSeznam Obrázky\twww.obrazky.cz/?q={s}\nopennet опеннет\tOpenNET\twww.opennet.ru/search.shtml?exclude=index|/man.shtml&words={s}\npanstwo\tMoje Państwo\tmojepanstwo.pl/?q={s}\nraparts\tReliable Aftermarket Parts, Inc®\twww.reliableaftermarketparts.com/search?q={s}\nskapiec\tSkąpiec.pl\twww.skapiec.pl/szukaj/w_calym_serwisie/{s}\nslovnik\tSeznam Slovník\tslovnik.seznam.cz/en/?q={s}\nszpravy\tSeznam Zprávy\twww.seznam.cz/zpravy/hledani?q={s}&search--active=1\ntenkijp\ttenki.jp(日本気象協会/)\twww.tenki.jp/search/zip/?keyword={s}\ntezaurs\tTēzaurs\ttezaurs.lv/#/sv/?{s}\ntiebaid\t贴吧id\tpassport.baidu.com/v2/?regnamesugg&username={s}\nweblioe\tweblio 英和辞典\tejje.weblio.jp/content/{s}\nхтмлбук htmlbook\thtmlbook.ru\thtmlbook.ru/search/?as_q={s}\nالاخبار\tصحيفة تيفي\twww.sahifatv.com/category/{s}\n931women\t臭い女性から卒業宣言\t931women.com/?s={s}:\naktualne\tAktuálně.cz\twww.aktualne.cz/hledani/?query={s}\nbangfren ponsenfr\tPons.eu (enfr)\tde.pons.com/übersetzung?q={s}&l=enfr&in=&lf=fr\nbibparis\tcatalogue des bibliothèques de Paris\tbibliotheques.paris.fr/Default/search.aspx?SC=CATALOGUE&QUERY={s}\nclinicas\tClínicas y Hospitales\tclinicasyhospitales.com.co/buscar?q={s}\nconversa\tConversa de Sofá\twww.conversadesofa.com/?s={s}\nduckgoes\tDuck Duck Go Español\tduckduckgo.com/?q={s}&kp=-1&k5=1&kah=wt-wt&kl=xl-es&kad=es_ES\nedpanama\tEl Digital Panamá\teldigitalpanama.com/?s={s}\nlateinde\tLatein Wörterbuch\twww.albertmartin.de/latein/?q={s}\nlovewiki\tLÖVE Wiki\tlove2d.org/w/index.php?search={s}\nnaturvin\tNaturvin – The Sound of Soil\tnaturvin.wordpress.com/?s={s}\nnisanyan\tNişanyan Etimolojik Sözlük\twww.nisanyansozluk.com/?k={s}\nponsdees\tPons de<>es\tde.pons.com/übersetzung?q={s}&l=dees&in=&lf=de\nponsdefr\tPons de<>fr\tde.pons.com/übersetzung?q={s}&l=defr&in=&lf=de\nponsdeit\tPons de<>it\tde.pons.com/übersetzung?q={s}&l=deit&in=&lf=de\nponsdela\tPons Online-Wörterbuch Latein\tde.pons.com/übersetzung?q={s}&l=dela\nponsdesv\tpons.com\tde.pons.com/übersetzung?q={s}&l=desv&in=&lf=de\nponsitpl\tPons it<>pl\tpl.pons.com/tłumaczenie?q={s}&l=itpl\nponsplde\tPons pl-de\tpl.pons.com/tłumaczenie?q={s}&l=depl&in=&lf=de\nponsples\tPons Polish->Spanish\tpl.pons.com/tłumaczenie?q={s}&l=espl&in=&lf=es\npravidla\tPravidla českého pravopisu\twww.pravidla.cz/hledej/?qr={s}\nprotocol פרוטוקול\tProtocol\twww.protocol.co.il/?s={s}\nqcubbrux\tQui connaît un bon : Bruxelles\twww.qcunbon.be/bruxelles?q={s}\nshowdown\tPokémon Showdown\tdex.pokemonshowdown.com/?q={s}\nsonaveeb\tSõnaveeb\tsonaveeb.ee/search/est-est/detail/{s}/\nsynonyma\tABZ slovník českých synonym\twww.slovnik-synonym.cz/web.php/hledat?typ_hledani=prefix&cizi_slovo={s}\ntelerama\tTélérama\twww.telerama.fr/recherche/recherche.php?query={s}\nthesetel\tTEL - Thèses en ligne\ttel.archives-ouvertes.fr/search/index/?q={s}\nubuntutr\tUbuntu Türkiye\tforum.ubuntu-tr.net/index.php?action=search;q={s}\nvartoslo\tVårtOslo\twww.vartoslo.no/cse?q={s}\nwikimini\tWikimini\tfr.wikimini.org/w/index.php?search={s}&title=Spécial:Recherche&fulltext=Rechercher\nyomikata\t読み方は？\tyomikatawa.com/kanji/{s}\nвикивояж wikivoyageru\tWikivoyage (Русский)\tru.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nalexshoes\tAlexShoes Calçados\twww.alexshoes.com.br/buscacomfab.asp?chaves={s}\nantonimos\tAntônimos.com.br\twww.antonimos.com.br/busca.php?q={s}\nberlinmap\tBerlin.de – Stadtplan\twww.berlin.de/stadtplan/?ADR_STREET={s}\nbiberfurt\tKatalog der Universitäts- und Forschungsbibliothek Erfurt/Gotha\twww.uni-erfurt.de/suche?tx_solr[q]={s}\nbookinges\tBooking España\twww.booking.com/search.es.html?ss={s}\ncitizenes\tCitizen España\twww.citizen.es/search?s={s}\ndenicheur\tLe Dénicheur\tledenicheur.fr/search?query={s}\ndirencnet\tDirenç.net\twww.direnc.net/arama?q={s}\nexpressio\tExpressio Français\twww.expressio.fr/search.php?q={s}&lang=\ngookokugo\tGoo国語辞典検索\tdictionary.goo.ne.jp/srch/jn/{s}/m0u/\nlibrewiki\tLibreWiki\tlibrewiki.net/index.php?title=특수:검색&search={s}\nlicentium\t자유인사전(Licentium Wiki)\tlicentium.net/w/index.php?search={s}\nmichaelis\tMichaelis - Português - Inglês\tmichaelis.uol.com.br/busca?r=1&f=0&t=1&palavra={s}\nnoiseless\tノイズレスサーチ\tpasokatu.com/nsearch#gsc.q={s}\nodpiralni\tOdpiralni časi\todpiralnicasi.com/spots?utf8=%E2%9C%93&q={s}\nordnet.dk\tOrdnet\tordnet.dk/ddo/ordbog?query={s}+&search=Søg\nplanetebd\tPlanète BD\twww.planetebd.com/recherche?mot-clef={s}\nsaiyasune\t最安値.com\twww.saiyasune.com/I1W{s}.html\nsirogohan\t白ごはん.com\twww.sirogohan.com/recipe/index/keyword:{s}\nwaschbaer\tWaschbär\twww.waschbaer.de/shop/frontend/search/result?q={s}\nпапазнает daddyknows\tПапа знает\tdaddyknows.ru/?s={s}\nbomnegocio\tBom Negócio\twww.bomnegocio.com/brasil?q={s}\nconjugacao\tconjugação.com.br\twww.conjugacao.com.br/busca.php?q={s}\ncoolbluebe\tCoolblue België\twww.coolblue.be/zoeken?query={s}\ncppsamples\tC++​Samples\twww.cppsamples.com/#/search/{s}\ndobreknihy\tDobré Knihy.cz\twww.dobre-knihy.cz/vyhledavani/?q={s}\nelcomercio elcomerciope\tEl Comercio Perú\telcomercio.pe/buscar/?query={s}\ngjensidige\tGjensidige\twww.gjensidige.no/søk?query={s}\ngoettingen\tWiki Göttingen\twww.wiki-goettingen.de/index.php?search={s}\nkakosepise\tКако се пише\tkakosepise.com/?s={s}\nnaointendo\tNão Intendo\twww.naointendo.com.br/blog/busca?utf8=%E2%9C%93&q={s}\nnosdeputes\tNosDéputés.Fr\twww.nosdeputes.fr/recherche/{s}\nrecettesqc\tRecettes du Québec\twww.recettes.qc.ca/recettes/recherche?search[query]={s}&search[sort]=\nrensoruigo\t連想類語辞典\trenso-ruigo.com/word/{s}\nsimplicite\tSimplicité.io\twww.simplicite.io/resources/search?q={s}\nwikilengua\tWikilengua del español\twww.wikilengua.org/index.php/Especial:Buscar?search={s}&fulltext=Buscar\narchlinuxfr\tWiki Français Archlinux\twiki.archlinux.fr/index.php?title=Spécial:Recherche&profile=default&fulltext=Search&search={s}\ndecathlones\tDecathlon España\twww.decathlon.es/Comprar/{s}\nseslisozluk\tsesli sözlük\twww.seslisozluk.com/?word={s}\nthnuernberg\tTH Nürnberg\twww.th-nuernberg.de/suche/?id=1&L=0&q={s}\nuniversalis\tEncyclopædia Universalis\twww.universalis.fr/recherche/q/{s}\nahmetcadirci\tAhmet Çadırcı\tahmetcadirci.com.tr/search/?q={s}\nciberduvidas\tCiberdúvidas da Língua Portuguesa\tciberduvidas.iscte-iul.pt/pesquisa?termo={s}\ncomptoirsecu\tLe Comptoir Sécu\twww.comptoirsecu.fr/?s={s}\ncuantocabron\tCuánto Cabrón\twww.cuantocabron.com/busqueda/0/{s}\ndatabaze-her\tDatabáze her\twww.databaze-her.cz/hledani/?fraze={s}\neducalingofr\tEducalingo Français\teducalingo.com/fr/dic-fr/{s}\nstrefasluchu\tStrefa Słuchu\twww.strefasluchu.pl/?s={s}\nuludagsozluk\tuludağ sözlük\twww.uludagsozluk.com/?q={s}\nwikivoyageel\tWikivoyage (Ελληνικά)\tel.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikivoyagees\tWikivoyage (Español)\tes.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikivoyagefr\tWikivoyage (français)\tfr.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikivoyagehe\tWikivoyage (עברית)\the.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikivoyagept\tWikivoyage (português)\tpt.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikivoyagero\tWikivoyage (Română)\tro.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikivoyageuk\tWikivoyage (Українська)\tuk.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikivoyagevi\tWikivoyage (Tiếng Việt)\tvi.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\nwikivoyagezh\tWikivoyage (中文)\tzh.wikivoyage.org/wiki/Special:Search?search={s}&go=Go\ndavetiyebaski\tdavetiye baskı\twww.davetiyebaski.net/arama?q={s}\npokecommunity\tPokécommunity\twww.pokecommunity.com/search.php?do=q{s}\nannex.931women\tなんぽるとこわ別館\tannex.931women.com/?s={s}:\narbeitsagentur\tAgentur für Arbeit\twww.arbeitsagentur.de/jobsuche/suche?sort=Relevanz&angebotsart=1&was={s}\nfilmaffinityes\tfilmaffinity españa\tm.filmaffinity.com/es/search.php?stext={s}\njornaldaparaiba\tJornal da Paraíba\twww.jornaldaparaiba.com.br/?s={s}\npokebrickbronze\tPokémon Brick Bronze Wikia\tbrickbronze.wikia.com/wiki/Special:Search?query={s}\nwoerterbuchnetz\tWörterbuchnetz\twoerterbuchnetz.de/cgi-bin/WBNetz/startGlobalSearch.tcl?stichwort={s}\nbibliotekkavlinge\tKävlinge Bibliotek\tbibliotek.kavlinge.se/search?query={s}\nmanutancollectives\tManutan Collectivès\twww.manutan-collectivites.fr/catalogsearch/result/?q={s}\nglutenfreerecipebox\tCarla’s Gluten Free Recipe Box\tglutenfreerecipebox.com/?s={s}"};
});
globalThis.ArdiaCore = __require("packages/core/src/mobile.ts");
})();
