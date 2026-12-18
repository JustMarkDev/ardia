export const HEADLINE = ["Room to", "browse."] as const;
export const TAGLINE = HEADLINE.join(" ");

export const base = (import.meta.env?.BASE_URL ?? "/").replace(/\/$/, "");
export const homeUrl = (site: URL | undefined) => new URL(`${base}/`, site).href;

export const PAGES = {
  home: "",
  try: "try/",
  cli: "cli/",
  arc: "arc/",
  benchmarks: "benchmarks/",
  downloads: "downloads/",
  donate: "donate/",
  notes: "release-notes/",
  vsDia: "vs/dia/",
  vsHelium: "vs/helium/",
  importFromArc: "guides/import-from-arc/",
  press: "press/",
  privacy: "privacy/",
  terms: "terms/",
} as const;
export const pagePath = (page: keyof typeof PAGES) => `${base}/${PAGES[page]}`;
