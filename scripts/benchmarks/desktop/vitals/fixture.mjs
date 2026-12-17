import { createServer } from "node:http";
import { once } from "node:events";

const scripts = new Map([
  ["/ads/banner.js", 'window.adSlots = Array.from({length: 200}, (_, id) => ({id, bids: [3, 5, 8]}))'],
  ["/analytics/analytics.js", 'window.trackerEvents = Array.from(document.links, a => ({text: a.textContent, path: a.pathname}))'],
]);

function page(id, port) {
  const cards = Array.from({ length: 96 }, (_, i) => {
    const hue = (i * 79 + id * 31) % 360;
    return `<article><header><span>Edition ${id}</span><time>09:${String(i % 60).padStart(2, "0")}</time></header>
      <figure><svg viewBox="0 0 340 110" role="img"><rect width="340" height="110" fill="hsl(${hue} 55% 88%)"/>
      <path d="M0 90 Q80 ${i} 145 42 T340 50 V110 H0Z" fill="hsl(${hue} 50% 38%)"/></svg>
      <figcaption>Market close · Week ${i + 1}</figcaption></figure>
      <section><h2><a href="#story-${i}">City desk · Report ${i + 1}</a></h2>
      <p>New rail connections shorten journeys for commuters during the morning rush. Explore the daily timetable, service changes and regional forecasts.</p>
      <footer><button>Save</button><span></span></footer></section></article>`;
  }).join("");
  return `<!doctype html><meta charset=utf-8><title>Daily briefing ${id}</title>
  <style>body{margin:auto;max-width:1200px;padding:2rem;font:16px/1.5 system-ui;color:#243349;background:#f5f6f9}
  main{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:20px}
  article{border-radius:14px;padding:18px;background:white;box-shadow:0 2px 6px #0002}
  header,footer{display:flex;justify-content:space-between}figure{margin:1em 0}a{color:inherit}figcaption{font-size:.85em}</style>
  <script>
  window.vitals = {shown: [], fcp: null};
  new PerformanceObserver(list => {
    for (const e of list.getEntries()) if (e.name === "first-contentful-paint") vitals.fcp = performance.timeOrigin + e.startTime;
  }).observe({type:"paint",buffered:true});
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) requestAnimationFrame(() => requestAnimationFrame(() => {
      if (!document.hidden) vitals.shown.push(performance.timeOrigin + performance.now());
    }));
  });
  </script>
  <h1>Daily briefing</h1><main>${cards}</main>
  <script>
  window.feed = Array.from(document.querySelectorAll("article"), (card, id) => {
    const prices = Array.from({length: 256}, (_, day) => (day * 13 + id * 7 + ${id}) % 997);
    const average = prices.reduce((sum, n) => sum + n, 0) / prices.length;
    card.querySelector("footer span").textContent = average.toFixed(2);
    card.querySelector("button").onclick = e => e.target.textContent = "Saved";
    return {id, prices, average};
  }).sort((a,b) => b.average - a.average);
  </script>
  ${Array.from(scripts.keys(), (path) => `<script async src="http://127.0.0.1:${port}${path}"></script>`).join("")}`;
}

export async function startFixture() {
  const server = createServer((req, res) => {
    const path = req.url;
    res.setHeader("Cache-Control", "no-store");
    if (scripts.has(path)) return res.writeHead(200, { "Content-Type": "text/javascript" }).end(scripts.get(path));
    const id = path.match(/^\/story\/(\d{1,4})$/)?.[1];
    if (!id) return res.writeHead(404).end();
    res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" }).end(page(Number(id), server.address().port));
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const { port } = server.address();
  return {
    url: (id) => `http://page${id}.localhost:${port}/story/${id}`,
    origin: `http://127.0.0.1:${port}`,
    close: () => new Promise((resolve) => {
      server.close(resolve);
      server.closeAllConnections();
    }),
  };
}
