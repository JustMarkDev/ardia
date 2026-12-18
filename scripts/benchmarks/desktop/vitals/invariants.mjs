export function paintedWorkingSet(pages, seed, tabs, expected) {
  if (pages.length !== expected || tabs.length + 1 !== expected) return false;
  const remaining = new Map(pages.map(({ id, url }) => [id, url]));
  const painted = (id, page) => page?.state?.fcp > 0 && page.target.id === id &&
    remaining.get(id) === page.target.url && remaining.delete(id);
  return painted(seed.target.id, seed) && tabs.every(({ targetId, page }) => painted(targetId, page));
}

export function closeSample(memory, { pageCount, windowCount, seedSelected, legacy = false }) {
  const raw = { ...memory, pageCount, windowCount, seedSelected };
  let issue;
  if (pageCount !== 1) issue = Number.isInteger(pageCount) && pageCount > 1 ? `${pageCount - 1} pages leaked` : `${pageCount ?? "unknown"} pages`;
  else if (windowCount !== 1 && !(legacy && windowCount === undefined)) issue = `${windowCount ?? "unknown"} windows`;
  else if (seedSelected !== true && !(legacy && seedSelected === undefined)) issue = "seed not selected";
  if (issue) return { ...raw, valid: false, invalidReason: "close_leaked_pages", warning: `INVALID (${issue})` };
  return { ...raw, valid: memory.valid !== false };
}

export function checkedClose(s, { requireCount = false } = {}) {
  const m = s.memory?.closed;
  if (!m) return null;
  if (m.valid === false) return { warning: "INVALID (failed close)", ...m };
  if (!requireCount && s.pagesClosed === undefined && m.pageCount === undefined && s.windowsClosed === undefined && m.windowCount === undefined && m.valid === undefined) return m;
  return closeSample(m, { pageCount: s.pagesClosed ?? m.pageCount, windowCount: s.windowsClosed ?? m.windowCount, seedSelected: m.seedSelected, legacy: m.valid === undefined });
}

export const countWindows = (windows) => windows.filter((w) => w.layer <= 0 && w.w >= 300 && w.h >= 200 && w.alpha > 0).length;

export function buildWarnings(browsers) {
  const entries = Object.entries(browsers);
  const warnings = [];
  for (const [name, b] of entries) {
    if (!b.stripState || b.stripState === "unknown") warnings.push(`${name} strip state unknown`);
    if (b.engineMatch === "nearest") warnings.push(`${name} engine mismatch (nearest cached build)`);
  }
  for (const key of ["stripState", "signing", "displayHz"]) {
    const values = new Set(entries.map(([, b]) => b[key]).filter(Boolean));
    if (values.size > 1) warnings.push(`Build mismatch in ${key} (${[...values].join(" vs ")})`);
  }
  return warnings;
}

export const droppedIntervals = (gaps, refreshMs) => gaps.reduce((n, g) => n + Math.max(0, Math.round(g / refreshMs) - 1), 0);

export function turnP99(durations) {
  const sorted = durations.filter(Number.isFinite).sort((a, b) => b - a);
  return sorted[Math.ceil(sorted.length / 100) - 1] ?? null;
}

export function swipeStats(durations, elapsedMs, displayHz) {
  const sorted = durations.filter(Number.isFinite).sort((a, b) => b - a);
  const turns = sorted.length;
  const frames = displayHz > 0 ? Math.round(elapsedMs * displayHz / 1000) : null;
  const rank = frames && turns ? Math.ceil(Math.min(turns, frames) / 100) : null;
  return { p99: rank ? sorted[rank - 1] : null, turnP99: turnP99(sorted), max: sorted[0] ?? null, turns, rank, frames, displayHz };
}
