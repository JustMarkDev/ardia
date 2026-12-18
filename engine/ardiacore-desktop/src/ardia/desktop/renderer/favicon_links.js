((report, initial = false) => {
  if (window !== window.top || !/^(https?|file):$/.test(location.protocol)) return;
  const Observer = window.MutationObserver;
  const schedule = window.setTimeout;
  const iconRel = (rel) => /(^|\s)icon(\s|$)/i.test(rel || "");
  const touchRel = (rel) => /(^|\s)apple-touch-icon(\s|$)/i.test(rel || "");
  const usable = (link) => link.getAttribute("href")?.trim() && /^(https?:\/\/|data:image\/)/i.test(link.href);
  const start = () => {
    const head = document.head;
    if (!head) return;
    const current = (allowFallback) => {
      const links = head.querySelectorAll("link[rel]");
      let touch = "";
      for (let i = links.length - 1; i >= 0; i--) {
        const link = links[i];
        const rel = link.getAttribute("rel");
        if (iconRel(rel) && usable(link)) return { url: link.href, fallback: false };
        if (allowFallback && touchRel(rel) && usable(link)) touch = link.href;
      }
      if (!allowFallback) return { url: "", fallback: false };
      const site = /^https?:$/.test(location.protocol) ? location.origin + "/favicon.ico" : "";
      return { url: touch || site, fallback: true };
    };
    let previous = current(initial);
    const watchedRel = (rel) => iconRel(rel) || (previous.fallback && touchRel(rel));
    const icon = (node) => node.nodeName === "LINK" && watchedRel(node.getAttribute("rel"));
    if (initial) {
      report(previous.url);
      window.addEventListener("pageshow", (event) => {
        if (!event.persisted) return;
        previous = current(true);
        report(previous.url);
      });
    }
    let pending = false;
    let removed = false;
    new Observer((records) => {
      let touched = false;
      for (const record of records) {
        if (record.type === "childList") {
          if (Array.from(record.removedNodes).some(icon)) removed = true;
          if (Array.from(record.addedNodes).some(icon)) touched = true;
        } else if (record.target.nodeName === "LINK") {
          if (icon(record.target)) {
            touched = true;
            if (!usable(record.target)) removed = true;
          } else if (record.attributeName === "rel" && watchedRel(record.oldValue)) removed = true;
        }
      }
      if (pending || (!touched && !removed)) return;
      pending = true;
      schedule(() => {
        pending = false;
        const next = current(previous.fallback);
        if (initial || removed || !next.url || !previous.url || next.url === previous.url ||
            next.url.startsWith("data:") || previous.url.startsWith("data:")) report(next.url);
        previous = next;
        removed = false;
      }, 50);
    }).observe(head, { childList: true, subtree: true, attributes: true, attributeOldValue: true, attributeFilter: ["href", "rel"] });
  };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start, { once: true });
  else start();
})
