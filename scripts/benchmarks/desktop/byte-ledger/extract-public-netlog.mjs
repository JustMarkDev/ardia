import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import { UBO_ORIGINS } from '../ubo-cache.mjs';
import { isUrlhaus, publicResponseHeaders } from './build-ledger-records.mjs';

const [dest, ...reports] = process.argv.slice(2);
if (!dest || reports.length === 0) {
  throw new Error('Usage: extract-public-netlog.mjs OUTPUT_DIR CAPTURE.json [CAPTURE.json ...]');
}
mkdirSync(dest, { recursive: true, mode: 0o700 });
const publicHosts = new Set([
  'ardia.dev', 'www.ardia.dev', 'malware-filter.gitlab.io', 'curbengh.github.io',
  'cdn.jsdelivr.net', 'publicsuffix.org', 'ublockorigin.github.io', 'ublockorigin.pages.dev', 'raw.githubusercontent.com',
]);
const selectedTypes = [
  'URL_REQUEST_START_JOB',
  'URL_REQUEST_JOB_BYTES_READ',
  'HTTP_TRANSACTION_READ_RESPONSE_HEADERS',
];

const hostAliases = new Map();

function safeHost(host) {
  if (!publicHosts.has(host)) {
    if (!hostAliases.has(host)) hostAliases.set(host, `host-${hostAliases.size + 1}.invalid`);
    return hostAliases.get(host);
  }
  return host;
}
function safeURL(raw, forInitiator = false) {
  if (typeof raw !== 'string') return null;
  if (UBO_ORIGINS.has(raw) || raw === 'not an origin') return raw;
  const url = URL.parse(raw);
  if (!url) return 'not an origin';
  if (!url.hostname) return 'about:blank';
  const host = safeHost(url.hostname);
  const domain = `${url.protocol}//${host}`;
  if (forInitiator) return domain;
  const path = url.pathname;
  if (isUrlhaus(url)) return domain + path;
  return domain + (path.startsWith('/otel/') && (host === 'ardia.dev' || host.endsWith('.ardia.dev')) ? '/otel/' : '/');
}
function responseStatus(headers) {
  for (const value of headers ?? []) {
    const match = /^(?:HTTP\/[\d.]+ |:status:\s*)([1-5]\d{2})(?:\s|$)/i.exec(value);
    if (match) return Number(match[1]);
  }
  return null;
}
for (const path of reports) {
  const report = JSON.parse(readFileSync(path, 'utf8'));
  const raw = JSON.parse(readFileSync(report.capture.netLog, 'utf8'));
  const eventTypes = Object.fromEntries(selectedTypes.map((name) => [name, raw.constants.logEventTypes[name]]));
  const events = [];
  for (const { type, time, source, params } of raw.events) {
    const core = { type, time, source: { id: source.id, type: source.type } };
    if (type === eventTypes.URL_REQUEST_START_JOB && typeof params?.url === 'string') {
      const targetDocument = report.url !== 'about:blank' && URL.parse(params.url)?.href === report.url;
      events.push({ ...core, params: { url: safeURL(params.url), initiator: safeURL(params.initiator, true), targetDocument } });
    } else if (type === eventTypes.URL_REQUEST_JOB_BYTES_READ && Number.isSafeInteger(params?.byte_count)) {
      events.push({ ...core, params: { byte_count: params.byte_count } });
    } else if (type === eventTypes.HTTP_TRANSACTION_READ_RESPONSE_HEADERS) {
      const headers = publicResponseHeaders(params?.headers);
      const status = responseStatus(params?.headers);
      if (headers.length || status !== null) events.push({ ...core, params: { headers, status } });
    }
  }
  const name = basename(path, '.json');
  writeFileSync(join(dest, name + '.netlog.json'), JSON.stringify({
    constants: { logEventTypes: eventTypes, timeTickOffset: raw.constants.timeTickOffset },
    events,
  }) + '\n');
}
