export const PLUGIN_PAGE = "ardia://plugin/pdf-viewer/open";

export type Verdict = "pdf" | "maybe" | "no";

export type TabLike = { id: string; url?: string | null; loading?: boolean };

const PDF_MIME = new Set(["application/pdf", "application/x-pdf", "application/acrobat", "applications/vnd.pdf", "text/pdf", "text/x-pdf"]);

const NEVER_PDF_EXTENSIONS = /\.(?:html?|php|aspx?|jsp|png|jpe?g|gif|webp|svg|css|js|mjs|json|xml|txt|md|mp4|webm|mp3|zip)$/i;

const PROBE_SCHEMES = new Set(["http:", "https:"]);

export function stripUrl(url: string): string {
  const cut = url.search(/[?#]/);
  return cut < 0 ? url : url.slice(0, cut);
}

export function documentKey(url: string): string {
  const trimmed = url.trim();
  const hash = trimmed.indexOf("#");
  return hash < 0 ? trimmed : trimmed.slice(0, hash);
}

export function schemeOf(url: string): string {
  const match = /^([a-z][a-z0-9+.-]*):/i.exec(url.trim());
  return match ? `${match[1].toLowerCase()}:` : "";
}

function decoded(text: string): string {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}

export function pathOf(url: string): string {
  const bare = stripUrl(url.trim());
  const scheme = schemeOf(bare);
  if (!scheme) return bare;
  const rest = bare.slice(scheme.length);
  if (!rest.startsWith("//")) return rest;
  const slash = rest.indexOf("/", 2);
  return slash < 0 ? "/" : rest.slice(slash);
}

export function hostOf(url: string): string {
  const bare = stripUrl(url.trim());
  const scheme = schemeOf(bare);
  const rest = bare.slice(scheme.length);
  if (!rest.startsWith("//")) return "";
  const authority = rest.slice(2).split("/")[0] ?? "";
  const host = authority.slice(authority.lastIndexOf("@") + 1);
  return host.replace(/:\d+$/, "").toLowerCase();
}

function isArxivPdf(host: string, path: string): boolean {
  if (host !== "arxiv.org" && host !== "www.arxiv.org" && host !== "export.arxiv.org") return false;
  return /^\/pdf\/[^/]+(?:\/[^/]+)?\/?$/.test(path);
}

function isOpenReviewPdf(host: string, path: string, url: string): boolean {
  return host === "openreview.net" && path === "/pdf" && /[?&]id=/.test(url);
}

export function looksLikePdfUrl(url: string | null | undefined): boolean {
  if (!url) return false;
  const scheme = schemeOf(url);
  if (scheme !== "file:" && scheme !== "http:" && scheme !== "https:") return false;
  const path = decoded(pathOf(url));
  if (/\.pdf\/?$/i.test(path)) return true;
  if (scheme === "file:") return false;
  const host = hostOf(url);
  return isArxivPdf(host, path) || isOpenReviewPdf(host, path, url);
}

export function isPdfMime(contentType: string | null | undefined): boolean {
  if (!contentType) return false;
  const essence = contentType.split(";")[0].trim().toLowerCase();
  return PDF_MIME.has(essence);
}

export function canProbe(url: string | null | undefined): boolean {
  if (!url) return false;
  if (!PROBE_SCHEMES.has(schemeOf(url))) return false;
  const path = decoded(pathOf(url));
  return !NEVER_PDF_EXTENSIONS.test(path);
}

export function isPluginPage(url: string | null | undefined): boolean {
  return !!url && stripUrl(url).replace(/\/$/, "") === PLUGIN_PAGE;
}

export function pageFragment(url: string | null | undefined): number | null {
  if (!url) return null;
  const hash = url.indexOf("#");
  if (hash < 0) return null;
  const match = /(?:^|&)page=(\d+)/.exec(url.slice(hash + 1));
  if (!match) return null;
  const page = Number(match[1]);
  return Number.isFinite(page) && page >= 1 ? page - 1 : null;
}

export function localPathOf(url: string | null | undefined): string | null {
  if (!url || schemeOf(url) !== "file:") return null;
  const bare = stripUrl(url.trim()).slice("file:".length);
  let path = bare.startsWith("//") ? bare.slice(bare.indexOf("/", 2) < 0 ? bare.length : bare.indexOf("/", 2)) : bare;
  path = decoded(path);
  if (/^\/[A-Za-z]:[\\/]/.test(path)) path = path.slice(1);
  return path || null;
}

export function fileUrlOf(path: string): string {
  const normalized = path.replace(/\\/g, "/");
  const rooted = /^[A-Za-z]:\//.test(normalized) ? `/${normalized}` : normalized;
  return `file://${rooted.split("/").map((part, index) => (index === 1 && /^[A-Za-z]:$/.test(part) ? part : encodeURIComponent(part))).join("/")}`;
}

export function fileNameOf(url: string | null | undefined): string {
  if (!url) return "Document.pdf";
  const path = decoded(pathOf(url)).replace(/\\/g, "/").replace(/\/+$/, "");
  const last = path.slice(path.lastIndexOf("/") + 1);
  if (!last) return "Document.pdf";
  return /\.pdf$/i.test(last) ? last : `${last}.pdf`;
}

export function classify(tab: TabLike, optOuts: OptOuts): Verdict {
  const url = tab.url ?? "";
  if (!url || isPluginPage(url)) return "no";
  if (optOuts.has(tab.id, url)) return "no";
  if (looksLikePdfUrl(url)) return "pdf";
  return canProbe(url) ? "maybe" : "no";
}

export class OptOuts {
  private readonly byTab = new Map<string, string>();

  set(tabId: string, url: string): void {
    this.byTab.set(tabId, documentKey(url));
  }

  has(tabId: string, url: string): boolean {
    return this.byTab.get(tabId) === documentKey(url);
  }

  holds(tabId: string): boolean {
    return this.byTab.has(tabId);
  }

  clear(tabId: string): void {
    this.byTab.delete(tabId);
  }

  forgetIfMoved(tabId: string, url: string): void {
    const kept = this.byTab.get(tabId);
    if (kept !== undefined && kept !== documentKey(url)) this.byTab.delete(tabId);
  }

  size(): number {
    return this.byTab.size;
  }
}

export function sameDocument(a: string | null | undefined, b: string | null | undefined): boolean {
  if (!a || !b) return false;
  return documentKey(a) === documentKey(b);
}
