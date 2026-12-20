import { untilTomorrow, winterAt } from "./season";

const preview = import.meta.env.DEV ? new URLSearchParams(location.search).get("winter") : null;
const override = preview && /^\d{4}-\d{2}-\d{2}$/.test(preview) ? new Date(preview + "T12:00:00") : null;
const listeners = new Set<(season: ReturnType<typeof winterAt>) => void>();
const root = document.documentElement;
const theme = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
const paper = theme?.content;
let current: ReturnType<typeof winterAt>;
let timer: number;

function refresh() {
  const now = new Date();
  window.clearTimeout(timer);
  if (!override && !document.hidden) timer = window.setTimeout(refresh, untilTomorrow(now));
  const next = winterAt(override ?? now);
  if (current?.snow === next.snow && current?.christmas === next.christmas) return;
  current = next;
  const active = current.snow > 0;
  root.toggleAttribute("data-winter", active);
  if (theme && paper) theme.content = active ? "#fbefe3" : paper;
  for (const listener of listeners) listener(current);
}

export function onSeason(listener: (season: ReturnType<typeof winterAt>) => void) {
  listeners.add(listener);
  listener(current);
}

document.addEventListener("visibilitychange", refresh);
window.addEventListener("pageshow", refresh);
window.addEventListener("focus", refresh);
refresh();
