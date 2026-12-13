import { findBang, type BangMatch, type BangTable } from "./bangs.ts";
import { calculate } from "./calculator.ts";
import { BUILT_IN_ENGINES, searchUrl, type SearchEngine } from "./engines.ts";
import { matchActions, type ActionCandidate } from "./fuzzy.reference.ts";
import { fixupUrl, hostOf, sameAddress, spacedAddressGuess, urlForDisplay } from "./omnibox.ts";
import { matchQuickCreate } from "./quickCreate.ts";
import { scopedSearchUrl, type SearchScope } from "./siteSearch.ts";

export type SuggestionSource = {
  tabs: readonly { id: string; url: string; title: string; customTitle?: string | null; favicon: string | null }[];
  history: readonly { url: string; title: string; favicon: string | null; visits: number; lastVisit: number }[];
  bookmarks?: readonly { url: string; title: string; favicon: string | null }[];
};

export type CommandAction = ActionCandidate & { icon?: string; hint?: string };

export type Suggestion =
  | {
      kind: "page";
      url: string;
      title: string;
      favicon: string | null;
      tabId?: string;
      bookmarked?: boolean;
      visited?: boolean;
    }
  | { kind: "search"; query: string; url: string; engine: string; suggested?: boolean; bang?: true }
  | { kind: "calc"; expression: string; value: string; url: string }
  | { kind: "action"; id: string; title: string; icon?: string; hint?: string }
  | { kind: "create"; id: string; title: string; url: string; site: string };

export type SuggestionResult = {
  items: Suggestion[];
  completion: string;
};

export type SuggestOptions = {
  limit?: number;
  now?: number;
  engine?: Pick<SearchEngine, "name" | "url">;
  preference?: "website" | "search";
  remote?: readonly string[];
  actions?: readonly CommandAction[];
  currentTabId?: string;
  currentUrl?: string;
  scope?: SearchScope | null;
  preventInline?: boolean;
  switchToOpenTab?: boolean;
  remotePending?: boolean;
  bangs?: BangTable | null;
};

export function displayUrl(url: string): string {
  return urlForDisplay(url).replace(/\/$/, "");
}

const DAY = 86_400_000;
const documentKey = (url: string) => url.replace(/#.*$/, "").replace(/\/$/, "");
const routeOf = (url: string) => /^[^#]*(#!?\/.*)/.exec(url)?.[1] ?? "";
const pageKey = (url: string) => documentKey(url) + routeOf(url);
const withRootSlash = (url: string) => url.replace(/^(https?:\/\/[^/?#]*)(?=[?#]|$)/i, "$1/");

type HistoryRow = SuggestionSource["history"][number];
type BookmarkRow = NonNullable<SuggestionSource["bookmarks"]>[number];
type TabRow = SuggestionSource["tabs"][number];

type PageText = {
  url: string;
  key: string;
  shown: string;
  shownLower: string;
  titleLower: string;
  host?: string;
  origin?: string | null;
};

const pageTexts = new WeakMap<object, PageText>();

function pageText(row: { url: string; title: string }): PageText {
  let text = pageTexts.get(row);
  if (!text) {
    const shown = displayUrl(row.url);
    text = { url: row.url, key: pageKey(row.url), shown, shownLower: shown.toLowerCase(), titleLower: row.title.toLowerCase() };
    pageTexts.set(row, text);
  }
  return text;
}

const hostOfPage = (t: PageText) => (t.host ??= hostOf(t.url));
const originOfPage = (t: PageText) => (t.origin === undefined ? (t.origin = /^https?:\/\/[^/?#]+/i.exec(t.url)?.[0] ?? null) : t.origin);

type Candidate = {
  url: string;
  title: string;
  pageTitle?: string;
  favicon: string | null;
  visits: number;
  lastVisit: number;
  bookmarked: boolean;
  tabId?: string;
  text: PageText;
  named?: PageText;
};

type Lookup = { get(key: string): Candidate | undefined; has(key: string): boolean };
type Pool = { list: Candidate[]; byKey: Lookup };

type BookmarkBase = { list: Candidate[]; byKey: Map<string, Candidate>; cursor: number; done: boolean };
type Builder = {
  base: BookmarkBase;
  history: readonly HistoryRow[];
  list: Candidate[];
  byKey: Map<string, Candidate>;
  historyCursor: number;
  bookmarkCursor: number;
  pool: Pool | null;
};

const bases = new WeakMap<readonly BookmarkRow[], BookmarkBase>();
const builders = new WeakMap<readonly HistoryRow[], WeakMap<readonly BookmarkRow[], Builder>>();
const NO_BOOKMARKS: readonly BookmarkRow[] = [];
const historyCandidates = new WeakMap<HistoryRow, Candidate>();
const SLICE_CHECK = 64;

function baseFor(bookmarks: readonly BookmarkRow[]): BookmarkBase {
  let base = bases.get(bookmarks);
  if (!base) bases.set(bookmarks, (base = { list: [], byKey: new Map(), cursor: 0, done: false }));
  return base;
}

function advance(b: Builder, bookmarks: readonly BookmarkRow[], deadline: number): boolean {
  if (b.pool) return true;
  let n = 0;
  const late = () => ++n % SLICE_CHECK === 0 && Date.now() > deadline;
  const base = b.base;
  while (!base.done && base.cursor < bookmarks.length) {
    const row = bookmarks[base.cursor++]!;
    const text = pageText(row);
    if (!base.byKey.has(text.key)) {
      const c: Candidate = { url: row.url, title: row.title, favicon: row.favicon, visits: 0, lastVisit: 0, bookmarked: true, text };
      base.list.push(c);
      base.byKey.set(text.key, c);
    }
    if (late()) return false;
  }
  base.done = true;
  while (b.historyCursor < b.history.length) {
    const h = b.history[b.historyCursor++]!;
    const text = pageText(h);
    if (!b.byKey.has(text.key)) {
      const mark = base.byKey.get(text.key);
      const named = mark?.title && mark.text.titleLower !== text.titleLower && withRootSlash(mark.url) === withRootSlash(h.url) ? mark.text : undefined;
      let c = historyCandidates.get(h);
      if (!c || c.bookmarked !== !!mark || c.named !== named) {
        c = { url: h.url, title: named ? mark!.title : h.title, pageTitle: named ? h.title : undefined, favicon: h.favicon, visits: h.visits, lastVisit: h.lastVisit, bookmarked: !!mark, text, named };
        historyCandidates.set(h, c);
      }
      b.list.push(c);
      b.byKey.set(text.key, c);
    }
    if (late()) return false;
  }
  while (b.bookmarkCursor < base.list.length) {
    const c = base.list[b.bookmarkCursor++]!;
    if (!b.byKey.has(c.text.key)) b.list.push(c);
    if (late()) return false;
  }
  const history = b.byKey;
  b.pool = {
    list: b.list,
    byKey: { get: (key) => history.get(key) ?? base.byKey.get(key), has: (key) => history.has(key) || base.byKey.has(key) },
  };
  return true;
}

function builderFor(history: readonly HistoryRow[], bookmarks: readonly BookmarkRow[]): Builder {
  let byBookmarks = builders.get(history);
  if (!byBookmarks) builders.set(history, (byBookmarks = new WeakMap()));
  let b = byBookmarks.get(bookmarks);
  if (!b) byBookmarks.set(bookmarks, (b = { base: baseFor(bookmarks), history, list: [], byKey: new Map(), historyCursor: 0, bookmarkCursor: 0, pool: null }));
  return b;
}

function poolFor(history: readonly HistoryRow[], bookmarks: readonly BookmarkRow[]): Pool {
  const b = builderFor(history, bookmarks);
  advance(b, bookmarks, Infinity);
  return b.pool!;
}

export function prepareSuggestions(source: SuggestionSource, deadline: number): boolean {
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

function tabPageText(t: TabRow, listed?: PageText): PageText {
  const text = pageText(t);
  if (!t.customTitle) return text;
  const titles = [t.customTitle.toLowerCase(), text.titleLower];
  if (listed && listed.titleLower !== text.titleLower) titles.push(listed.titleLower);
  return { ...(listed ?? text), titleLower: titles.join("\n") };
}

function tabsOver(pool: Pool, tabs: readonly TabRow[], now: number, currentTabId?: string) {
  const open: TabRow[] = [];
  const chosen = new Map<string, TabRow>();
  for (const t of tabs) {
    if (!t.url || t.id === currentTabId) continue;
    open.push(t);
    const key = pageText(t).key;
    const kept = chosen.get(key);
    if (!kept || (t.customTitle && !kept.customTitle)) chosen.set(key, t);
  }
  const tabIds = new Map<string, string>();
  for (const [key, t] of chosen) tabIds.set(key, t.id);
  const extra: Candidate[] = [];
  const renamed = new Set<string>();
  for (const t of open) {
    const key = pageText(t).key;
    const listed = pool.byKey.get(key);
    if (!listed) {
      if (!t.customTitle && chosen.get(key) !== t) continue;
      extra.push({ url: t.url, title: t.customTitle || t.title, pageTitle: t.title, favicon: t.favicon, visits: 0, lastVisit: now, bookmarked: false, tabId: t.id, text: tabPageText(t) });
    } else if (t.customTitle) {
      renamed.add(key);
      extra.push({ url: t.url, title: t.customTitle, favicon: t.favicon ?? listed.favicon, visits: listed.visits, lastVisit: listed.lastVisit, bookmarked: listed.bookmarked, tabId: t.id, text: tabPageText(t, listed.text), named: listed.named });
    }
  }
  return { tabIds, extra, renamed };
}

const isWordChar = (code: number) => (code >= 48 && code <= 57) || (code >= 97 && code <= 122);

function wordStartsWith(text: string, word: string): boolean {
  for (let i = text.indexOf(word); i >= 0; i = text.indexOf(word, i + 1)) {
    if (i === 0 || !isWordChar(text.charCodeAt(i - 1))) return true;
  }
  return false;
}

type Query = {
  q: string;
  segmentStarts: [string, string] | null;
  word: boolean;
  tokens: { text: string; word: boolean }[];
  needle: string;
};

const WORD = /^[a-z0-9]+$/;

function parseQuery(q: string, tokens: readonly string[]): Query {
  return {
    q,
    segmentStarts: /[./]/.test(q) ? null : [`.${q}`, `/${q}`],
    word: WORD.test(q),
    tokens: tokens.map((text) => ({ text, word: WORD.test(text) })),
    needle: tokens.reduce((a, b) => (b.length > a.length ? b : a), ""),
  };
}

function matchScore(t: PageText, query: Query): number {
  const shown = t.shownLower;
  const title = t.titleLower;
  const { q, segmentStarts } = query;
  if (!shown.includes(query.needle) && !title.includes(query.needle)) return 0;
  let s = 0;
  if (shown.startsWith(q)) s = 100;
  else if (segmentStarts && (shown.includes(segmentStarts[0]) || shown.includes(segmentStarts[1]))) s = 60;
  else if (q.length >= 2 && shown.includes(q)) s = 30;
  if (title.startsWith(q)) s += 40;
  else if (q.length >= 2 ? title.includes(q) : query.word && wordStartsWith(title, q)) s += 20;
  if (s > 0 || query.tokens.length < 2) return s;
  for (const token of query.tokens) {
    if (token.word && wordStartsWith(title, token.text)) s += 15;
    else if (token.word && wordStartsWith(shown, token.text)) s += 10;
    else if (token.text.length >= 3 && (title.includes(token.text) || shown.includes(token.text))) s += 5;
    else return 0;
  }
  return s;
}

function frecency(c: Candidate, tabId: string | undefined, now: number): number {
  const ageDays = c.lastVisit ? Math.max(0, (now - c.lastVisit) / DAY) : 10;
  return Math.log2(1 + c.visits) * 8 - Math.min(ageDays, 30) + (c.bookmarked ? 20 : 0) + (tabId ? 6 : 0);
}

let lastMatches: { pool: Pool; q: string; tokens: string[]; pages: Candidate[] } | null = null;

function narrowing(pool: Pool, q: string, tokens: readonly string[]): Candidate[] | null {
  const last = lastMatches;
  if (!last || last.pool !== pool || !q.startsWith(last.q)) return null;
  const i = last.tokens.length - 1;
  const word = last.tokens[i]!;
  return i === 0 || word === tokens[i] || word.length >= 3 ? last.pages : null;
}

type Ranked = { c: Candidate; tabId: string | undefined; m: number; s: number };

class TopList {
  readonly items: Ranked[] = [];
  private readonly size: number;
  constructor(size: number) {
    this.size = size;
  }
  offer(r: Ranked) {
    const items = this.items;
    if (items.length === this.size && items[items.length - 1]!.s >= r.s) return;
    const same = items.findIndex((x) => x.c.text.key === r.c.text.key);
    if (same >= 0) {
      if (items[same]!.s >= r.s) return;
      items.splice(same, 1);
    }
    let i = items.length;
    while (i > 0 && items[i - 1]!.s < r.s) i--;
    items.splice(i, 0, r);
    if (items.length > this.size) items.pop();
  }
}

const pageSuggestion = (c: Pick<Candidate, "url" | "title" | "favicon" | "visits" | "bookmarked" | "tabId">, tabId: string | null | undefined = c.tabId): Suggestion => ({
  kind: "page",
  url: c.url,
  title: c.title,
  favicon: c.favicon,
  ...(tabId ? { tabId } : {}),
  ...(c.bookmarked ? { bookmarked: true } : {}),
  ...(c.visits > 0 ? { visited: true } : {}),
});

export function suggestionKey(s: Suggestion): string {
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
  }
}

export function buildSuggestions(raw: string, source: SuggestionSource, options: SuggestOptions = {}): SuggestionResult {
  const { limit = 8, now = Date.now(), engine = BUILT_IN_ENGINES[0]!, preference = "website", remote = [], actions = [], scope } = options;
  const query = raw.trim();
  if (!query) return { items: [], completion: "" };
  const bare = query.replace(/^https?:\/\/(?=\S)/i, "");
  const q = bare.toLowerCase();
  const tokens = q.split(/\s+/).filter(Boolean);

  const bang = scope ? null : findBang(query, options.bangs);
  if (bang) return bangSuggestions(bang, source, options, limit);

  if (!scope && query.startsWith("?")) {
    const text = query.slice(1).trim();
    if (!text) return { items: [], completion: "" };
    const out = new Output(limit);
    out.push({ kind: "search", query: text, url: searchUrl(engine, text), engine: engine.name });
    out.push(...dedupeSuggestions(remote, text).slice(0, 4).map((t): Suggestion => ({ kind: "search", query: t, url: searchUrl(engine, t), engine: engine.name, suggested: true })));
    return { items: out.items, completion: "" };
  }

  const pool = poolFor(source.history, source.bookmarks ?? NO_BOOKMARKS);
  const { tabIds, extra, renamed } = tabsOver(pool, source.tabs, now, options.currentTabId);
  const currentKey = options.currentUrl ? pageKey(options.currentUrl) : null;
  const known = (url: string) => {
    const key = pageKey(url);
    let c = pool.byKey.get(key) ?? extra.find((x) => x.text.key === key);
    if (!c && !routeOf(url)) {
      const document = documentKey(url);
      c = pool.list.find((x) => documentKey(x.url) === document) ?? extra.find((x) => documentKey(x.url) === document);
    }
    if (!c) return undefined;
    const shown = { ...c, title: c.pageTitle ?? c.title };
    const opened = withRootSlash(url);
    const isOpened = (saved: Pick<Candidate, "url">) => withRootSlash(saved.url) === opened;
    if (isOpened(c)) return pageSuggestion(shown, null);
    const visit = source.history.find(isOpened);
    const bookmark = source.bookmarks?.find(isOpened);
    const lent = visit ?? bookmark ?? shown;
    return pageSuggestion({ url: visit?.url ?? opened, title: lent.title, favicon: lent.favicon, visits: visit?.visits ?? 0, bookmarked: bookmark !== undefined }, null);
  };
  const openTabAt = (url: string) => {
    const lower = (u: string) => withRootSlash(u.replace(/^[a-z][a-z0-9+.-]*:\/\/[^/?#]*/i, (origin) => origin.toLowerCase()));
    const opened = lower(url);
    const key = pageKey(opened);
    if (!options.switchToOpenTab || !tabIds.has(key)) return undefined;
    const tab = source.tabs.find((t) => t.url && t.id !== options.currentTabId && lower(t.url).replace(/#.*$/, "") === opened.replace(/#.*$/, "") && routeOf(lower(t.url)) === routeOf(opened));
    if (!tab) return undefined;
    const isOpened = (saved: { url: string }) => withRootSlash(saved.url) === opened;
    const visit = source.history.find(isOpened);
    const bookmark = source.bookmarks?.find(isOpened);
    const title = tab.customTitle || visit?.title || bookmark?.title || tab.title;
    return pageSuggestion({ url: opened, title, favicon: tab.favicon ?? visit?.favicon ?? bookmark?.favicon ?? null, visits: visit?.visits ?? 0, bookmarked: bookmark !== undefined }, tab.id);
  };

  const websiteFirst = preference === "website";
  const oneWord = tokens.length === 1;
  const noInline = options.preventInline || (oneWord && /\s$/.test(raw));
  const completes = !scope && oneWord && !noInline;
  const pages = narrowing(pool, q, tokens) ?? pool.list;
  const parsed = parseQuery(q, tokens);
  const matched: Candidate[] = [];
  const top = new TopList(limit + 1);
  const tabTop: Ranked[] = [];
  const onSite = scope ? new TopList(4) : null;
  let inline: Ranked | null = null;
  for (const list of [pages, extra]) {
    for (const c of list) {
      const m = c.named ? Math.max(matchScore(c.text, parsed), matchScore(c.named, parsed)) : matchScore(c.text, parsed);
      if (m <= 0) continue;
      if (list === pages) {
        matched.push(c);
        if (renamed.has(c.text.key)) continue;
      }
      const tabId = c.tabId ?? tabIds.get(c.text.key);
      const derank = currentKey !== null && c.text.key === currentKey ? 80 : 0;
      const r: Ranked = { c, tabId, m, s: m + frecency(c, tabId, now) - derank };
      top.offer(r);
      if (tabId && !scope) tabTop.push(r);
      if (onSite) {
        const host = hostOfPage(c.text);
        if (host === scope!.host || host.endsWith(`.${scope!.host}`)) onSite.offer(r);
      }
      if (completes && (!inline || r.s > inline.s) && c.visits > 0 && inlineMatch(c.text, q)) inline = r;
    }
  }
  lastMatches = q.length >= 2 ? { pool, q, tokens, pages: matched } : null;
  const ranked = top.items;

  const out = new Output(limit);
  const remoteRows = (url: (text: string) => string, name: string) =>
    dedupeSuggestions(remote, query)
      .slice(0, 4)
      .map((text): Suggestion => ({ kind: "search", query: text, url: url(text), engine: name, suggested: true }));

  if (scope) {
    const scopedUrl = (text: string) => scopedSearchUrl(scope, text, engine);
    out.push({ kind: "search", query, url: scopedUrl(query), engine: scope.name });
    out.push(...remoteRows(scopedUrl, scope.name));
    if (!options.remotePending) out.push(...onSite!.items.map((x) => pageSuggestion(x.c, x.tabId)));
    return { items: out.items, completion: "" };
  }

  const search: Suggestion = { kind: "search", query, url: searchUrl(engine, query), engine: engine.name };
  const typedUrl = fixupUrl(query);
  const guessedUrl = typedUrl ? null : spacedAddressGuess(query);
  const calc = calculate(query);
  const creates = matchQuickCreate(raw.trimStart());
  const actionRows = query.length >= 4 ? 4 : 2;
  const actionMatches = matchActions(query, actions, actionRows).filter((m) => m.exact || m.score >= 50);

  const best = ranked[0];
  const target = inline && inlineTarget(q, inline.c);
  const suffix = target ? target.text.slice(bare.length) : "";

  const typedIs = (x: Ranked) => !noInline || q === x.c.text.shownLower || q === hostPart(x.c.text.shownLower);
  const tabsLead = options.switchToOpenTab && websiteFirst && !guessedUrl;
  const tabsFirst = tabsLead ? [...tabTop].sort((a, b) => b.m - a.m || b.s - a.s).filter((t, i, all) => all.findIndex((x) => x.c.text.key === t.c.text.key) === i).slice(0, 5) : [];
  const bestTab = tabsFirst[0];
  const tabLeads = bestTab && bestTab.m >= 40 && typedIs(bestTab) ? bestTab : undefined;
  const rootOf = (url: string) => `${/^https?:\/\/[^/?#]+/i.exec(url)?.[0] ?? ""}/`.toLowerCase();
  const siteRoot = tabsLead && target && suffix ? target.url.toLowerCase() : null;
  let siteTab: { id: string; c: Candidate } | undefined;
  for (const t of siteRoot ? source.tabs : []) {
    if (siteTab || !t.url || t.id === options.currentTabId || rootOf(t.url) !== siteRoot) continue;
    const c = extra.find((x) => x.tabId === t.id) ?? pool.byKey.get(pageKey(t.url));
    if (c) siteTab = { id: c.tabId ?? t.id, c };
  }
  const tabOnSite = siteRoot ? (tabsFirst.find((x) => x.m >= 40 && rootOf(x.c.url) === siteRoot) ?? (siteTab ? { c: siteTab.c, tabId: siteTab.id, m: 0, s: 0 } : undefined)) : undefined;

  const inlinePage: Suggestion | null = target && suffix
    ? openTabAt(target.url) ?? (tabOnSite ? pageSuggestion(tabOnSite.c, tabOnSite.tabId) : (known(target.url) ?? { kind: "page", url: target.url, title: "", favicon: target.favicon }))
    : null;
  let first: Suggestion;
  if (creates.length && /^\S+\s+\S/.test(query)) first = createRow(creates[0]!);
  else if (inlinePage) first = inlinePage;
  else if (actionMatches[0]?.exact) first = actionRow(actionMatches[0].action);
  else if (typedUrl) first = openTabAt(typedUrl) ?? known(typedUrl) ?? { kind: "page", url: typedUrl, title: "", favicon: null };
  else if (!guessedUrl && websiteFirst && best && best.m >= 40 && typedIs(best)) first = tabLeads && !best.tabId && tabLeads.m >= best.m ? pageSuggestion(tabLeads.c, tabLeads.tabId) : pageSuggestion(best.c, best.tabId);
  else first = tabLeads ? pageSuggestion(tabLeads.c, tabLeads.tabId) : search;

  const savedGuess = guessedUrl ? ranked.find((x) => !x.tabId && sameAddress(x.c.url, guessedUrl)) : undefined;
  const guessTab = guessedUrl ? source.tabs.find((t) => t.id !== options.currentTabId && sameAddress(t.url, guessedUrl)) : undefined;
  const guessRow = !guessedUrl ? null : guessTab ? pageSuggestion({ url: guessTab.url, title: guessTab.customTitle || guessTab.title, favicon: guessTab.favicon, visits: 0, bookmarked: false }, guessTab.id) : (known(guessedUrl) ?? (savedGuess ? { ...pageSuggestion(savedGuess.c, null), url: guessedUrl } : { kind: "page", url: guessedUrl, title: "", favicon: null }));
  out.push(first);
  out.push(search);
  if (guessRow) out.push(guessRow);
  if (calc) out.push({ kind: "calc", expression: calc.expression, value: calc.display, url: searchUrl(engine, calc.expression) });
  out.push(...actionMatches.map((m) => actionRow(m.action)));
  out.push(...creates.map(createRow));
  const rowOf = (x: Ranked) => {
    const row = pageSuggestion(x.c, x.tabId);
    return guessedUrl && row.kind === "page" && row.tabId ? { ...row, url: source.tabs.find((t) => t.id === row.tabId)?.url ?? row.url } : row;
  };
  const shownRow = (x: Ranked) => {
    const row = rowOf(x);
    return !guessedUrl || row.kind !== "page" || !sameAddress(row.url, guessedUrl);
  };
  const listed = ranked.filter(shownRow);
  const lead = listed.filter((x, i) => listed.findIndex((y) => y.c.text.key === x.c.text.key) === i).slice(0, 3);
  const bar = lead.length === 3 ? lead[2]!.m : 0;
  const tabsByMatch = tabTop.filter(shownRow).sort((a, b) => b.m - a.m || b.s - a.s).filter((t, i, all) => all.findIndex((x) => x.c.text.key === t.c.text.key) === i).slice(0, 5);
  for (const t of tabsByMatch) if (lead.length < 5 && t.m >= bar && !lead.some((x) => x.c.text.key === t.c.text.key)) lead.push(t);
  out.push(...lead.map(rowOf));
  out.push(...remoteRows((text) => searchUrl(engine, text), engine.name));
  if (!options.remotePending) out.push(...listed.filter((x) => !lead.includes(x)).map(rowOf));
  const completion = out.items[0] === inlinePage ? suffix : "";
  return { items: out.items, completion };
}

function inlineMatch(t: PageText, q: string): boolean {
  if (hostPart(t.shownLower).startsWith(q) && originOfPage(t)) return true;
  return q.includes("/") && !/[?#]/.test(t.shown) && t.shownLower.startsWith(q);
}

const hostPart = (shown: string) => /^[^/?#]*/.exec(shown)![0];

function inlineTarget(q: string, c: Candidate): { text: string; url: string; favicon: string | null } {
  const origin = originOfPage(c.text);
  const host = hostPart(c.text.shown);
  if (origin && host.toLowerCase().startsWith(q)) return { text: host, url: `${origin}/`, favicon: c.favicon };
  return { text: c.text.shown, url: c.text.url, favicon: c.favicon };
}

function bangSuggestions(match: BangMatch, source: SuggestionSource, options: SuggestOptions, limit: number): SuggestionResult {
  const { bang, query } = match;
  const out = new Output(limit);
  if (!query) {
    out.push({ kind: "page", url: bang.home, title: bang.name, favicon: null });
    return { items: out.items, completion: "" };
  }
  out.push({ kind: "search", query, url: match.url, engine: bang.name, bang: true });
  const scope: SearchScope = { kind: "site", name: bang.name, host: hostOf(bang.home), url: bang.template };
  out.push(...buildSuggestions(query, source, { ...options, scope, remote: [], bangs: null }).items.slice(1));
  return { items: out.items, completion: "" };
}

class Output {
  readonly items: Suggestion[] = [];
  private readonly seen = new Set<string>();
  private readonly limit: number;
  constructor(limit: number) {
    this.limit = limit;
  }
  push(...rows: Suggestion[]) {
    for (const row of rows) {
      const key = suggestionKey(row);
      if (this.items.length >= this.limit || this.seen.has(key)) continue;
      this.seen.add(key);
      this.items.push(row);
    }
  }
}

const createRow = (c: { id: string; title: string; url: string; site: string }): Suggestion => ({ kind: "create", id: c.id, title: c.title, url: c.url, site: c.site });

const actionRow = (a: CommandAction): Suggestion => ({
  kind: "action",
  id: a.id,
  title: a.title,
  ...(a.icon ? { icon: a.icon } : {}),
  ...(a.hint ? { hint: a.hint } : {}),
});

function dedupeSuggestions(remote: readonly string[], query: string): string[] {
  const seen = new Set([query.trim().toLowerCase()]);
  return remote.filter((s) => {
    const key = s.trim().toLowerCase();
    if (!key || seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}
