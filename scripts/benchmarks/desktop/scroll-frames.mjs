#!/usr/bin/env node
// Scroll smoothness: does content that follows the scroll (scroll events, rAF, JS headers and parallax, canvas, scroll-
// driven animations, a smooth-scroll library, inner scrollers) keep up with the compositor on a 120 Hz display? Local
// pages, real event paths, Chrome's own trace, apps run one after another in the same process (rounds alternate order).
//
//   node scripts/benchmarks/desktop/scroll-frames.mjs --out <dir> --arm <label>=<app>[,K=V][,battery][,--switch...] [--arm ...] [options]
//
//     --arm <label>=<app>[,K=V][,battery][,--switch...]
//                        repeatable: an app, extra environment (ARDIA_SWITCHES=…, ...) and Chromium switches
//                        (--energy-saver-fps-limit=30, or ARDIA_INSTANCE=chromiumSwitches=… forwarded in argv for GPUI);
//                        battery launches it as if macOS Low Power Mode were on (ARDIA_TEST=lowPowerMode), so Ardia
//                        turns Chrome's Battery Saver on as it does in Low Power Mode, and fails unless the engine says
//                        it's on
//     --reps <n>         gestures per case (default 3)
//     --rounds <n>       default 1; odd rounds run the arms in reverse order
//     --cases <a,b>      case ids or page names (default all; --list prints them)
//     --port <n>         CDP port (default 9561); --page-port <n> (default 9571)
//     --url <name>=<url> repeatable: adds <name>/trackpad and <name>/wheel cases that scroll a live page (a heavy
//                        real site such as https://www.amazon.de/dp/B0DTHS5J3G); the probe is added once it loads
//     --list             print the cases and exit
//     --min-draw-ratio <r>
//                        exit 1 when a trackpad, fingers or wheel case's median compositor draw rate (drawHz) for any
//                        arm is under r times the display rate (0.9 with a battery arm checks that Battery Saver never
//                        caps page scrolling). Requires movement and measured draws in every requested repetition.
//
// Input: trackpad, fingers and wheel gestures are CGEvent scroll-wheel events posted to the instance's pid and window
// (acperf postscroll: phases, then momentum events, at 120 events/s unless the case says 90 or 60; wheel is 12 notches
// 90 ms apart), so they take AppKit's and Chrome's own path (RenderWidgetHostViewMac, the renderer's
// InputHandlerProxy);
// track/hold presses the mouse on a scroller's scrollbar track below its thumb for 3 s without moving it (acperf
// postmouse), so the scrollbar pages on with no further input events. panes has two panes kept in step by a scroll
// handler that also dirties layout, so each frame has two scroll events with layout dirty between them. keys are CDP key events (3 Page Down, then a held Down arrow; a hidden instance's page never has the key window's
// focus for posted keys), so they skip AppKit.
// Each gesture starts from the top, 1.5 s after the last.
// idle is no input for 3 s on a page that draws in rAF (what a video or an idle animation costs).
// Per gesture, from its first event to the last scroll event: from the trace, the renderer's compositor draws
// (ProxyImpl::ScheduledActionDraw: drawHz, drawsLate = gaps over 1.5 refresh intervals), its main frames
// (ProxyMain::BeginMainFrame: mainHz) and stale draws (stalePct: draws with no main-frame activation since the one
// before, so whatever script or rAF placed shows the old scroll position for that frame), the renderer main thread's
// busy time (mainBusyMs) and the part of it in Ardia's page script (pageScriptMs, ardia://page-script) and in extension
// scripts (extensionMs, uBlock Origin's); from the page, rAF rate and gaps over 12.5 ms, and scroll events per second.
// A 60 Hz display makes every row 60; the display row says which. --cpu-throttle <n> slows the page's renderer n times
// (Emulation.setCPUThrottlingRate), so per-frame script costs show as they would on a slower Mac.
// pdf/trackpad scrolls a generated multi-page PDF (served as application/pdf). A PDF can't host the page probe, so its
// rows come from the trace alone: per gesture, one row for the PDF viewer's process (role viewer) and one for the process
// hosting the PDF content frame (role content), each with the draw and main-frame rates and stale draws above plus the
// frame counts (mains, draws); renderers that drew during the gesture and are neither are listed as role other in
// results.json. A gesture's window runs until the PDF's processes stop drawing after its last event (the first 100 ms
// with no draw, at most 1 s later; tailMs). Each frame's process is named by a performance.mark made through its own
// DevTools target, the viewer must sit under the bench's page and the content frame under the viewer, the page is
// reloaded before each gesture to start from the first page, and --cpu-throttle doesn't apply to it.
// From the trace, too: scroll input latency (EventLatency of scroll updates, from the OS event to the frame showing it:
// latencyMs and latencyP95Ms, and toCompositorMs, the part before the renderer's compositor sees the event, which the
// browser's main thread and the host app's own work delay) and the browser main thread's busy time (browserBusyMs).
// Writes <out>/results.json and prints a table of medians per case and arm. Run it on a quiet Mac, screen unlocked.
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { devtools, launch, sleep } from "../../lib/instance.mjs";
import { withPagePressure } from "./cpu-pressure.mjs";
import { browserBusyMs, frameRates, rate, scrollDrawFailure, scrollLatency } from "./frame-rates.mjs";
import { medianOrNull as median } from "./median.mjs";
import { armLaunchOptions, parseArm } from "./scroll-frames-arm.mjs";
import { liveCases, liveLoadFailure, navigationFailure, pageLoadFailure } from "./scroll-frames-live.mjs";
import { pdfFrameTargets, pdfRates, pdfRep, servePdf } from "./scroll-frames-pdf.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const { values: opt } = parseArgs({
  options: {
    out: { type: "string" },
    arm: { type: "string", multiple: true, default: [] },
    reps: { type: "string", default: "3" },
    rounds: { type: "string", default: "1" },
    cases: { type: "string" },
    "pressure-host": { type: "string" },
    "cpu-throttle": { type: "string", default: "1" },
    port: { type: "string", default: "9561" },
    "page-port": { type: "string", default: "9571" },
    list: { type: "boolean" },
    url: { type: "string", multiple: true, default: [] },
    "min-draw-ratio": { type: "string" },
    help: { type: "boolean", short: "h" },
  },
});

const CASES = [
  { id: "jsticky/idle", page: "jsticky", src: "idle" },
  { id: "article/trackpad", page: "article", src: "trackpad", noRaf: true },
  { id: "article/keys", page: "article", src: "keys", noRaf: true },
  { id: "article/wheel", page: "article", src: "wheel", noRaf: true },
  { id: "jsticky/trackpad", page: "jsticky", src: "trackpad" },
  { id: "jsticky/fingers", page: "jsticky", src: "fingers" },
  { id: "jsticky/keys", page: "jsticky", src: "keys" },
  { id: "jsticky/wheel", page: "jsticky", src: "wheel" },
  { id: "jsticky/trackpad90", page: "jsticky", src: "trackpad", rate: 90 },
  { id: "jsticky/trackpad60", page: "jsticky", src: "trackpad", rate: 60 },
  { id: "themed/trackpad", page: "themed", src: "trackpad", noRaf: true },
  { id: "lenis/trackpad", page: "lenis", src: "trackpad" },
  { id: "reveal/trackpad", page: "reveal", src: "trackpad" },
  { id: "inner/trackpad", page: "inner", src: "trackpad" },
  { id: "nonpassive/trackpad", page: "nonpassive", src: "trackpad" },
  { id: "track/hold", page: "track", src: "trackhold" },
  { id: "panes/trackpad", page: "panes", src: "trackpad" },
  { id: "pdf/trackpad", page: "pdf", src: "trackpad", pdf: true },
];
try {
  CASES.push(...liveCases(opt.url, CASES.map((c) => c.id)));
} catch (error) {
  console.error(error.message);
  process.exit(64);
}

if (opt.help || (!opt.list && (!opt.out || !opt.arm.length))) {
  const lines = readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1);
  console.log(lines.slice(0, lines.findIndex((l) => !l.startsWith("//"))).map((l) => l.replace(/^\/\/ ?/, "")).join("\n"));
  process.exit(opt.help ? 0 : 64);
}
if (opt.list) {
  for (const c of CASES) console.log(c.id);
  process.exit(0);
}

const PROBE = `(() => {
  const P = (window.__probe = { raf: [], scroll: [], on: false });
  const scroller = () => document.querySelector("[data-scroller]") || document.scrollingElement;
  const top = () => { const s = scroller(); return s === document.scrollingElement ? scrollY : s.scrollTop; };
  P.start = (withRaf) => { P.raf = []; P.scroll = []; P.on = true; P.y0 = top(); const loop = (t) => { if (!P.on || !withRaf) return; P.raf.push([t, top()]); requestAnimationFrame(loop); }; requestAnimationFrame(loop); };
  P.stop = () => { P.on = false; return { raf: P.raf, scroll: P.scroll, y0: P.y0, y1: top() }; };
  addEventListener("scroll", () => { if (P.on) P.scroll.push([performance.now(), top()]); }, { capture: true, passive: true });
  P.reset = () => { const s = scroller(); if (s === document.scrollingElement) scrollTo(0, 0); else s.scrollTop = 0; if (window.__reset) window.__reset(); };
})();`;
const filler = (n) => Array.from({ length: n }, (_, i) => `<h2>Section ${i + 1}</h2><p>Lorem ipsum dolor sit amet, consectetur adipiscing elit. Integer posuere erat a ante venenatis dapibus posuere velit aliquet. Cras mattis consectetur purus sit amet fermentum. Nullam quis risus eget urna mollis ornare vel eu leo. Vestibulum id ligula porta felis euismod semper.</p><div class=img style="background:linear-gradient(135deg,hsl(${(i * 37) % 360},60%,70%),hsl(${((i * 37) % 360) + 80},60%,50%))"></div><p>Etiam porta sem malesuada magna mollis euismod. Aenean lacinia bibendum nulla sed consectetur. Curabitur blandit tempus porttitor.</p>`).join("");
const head = (title, css = "") => `<!doctype html><meta charset=utf-8><title>${title}</title><style>body{font:17px/1.6 -apple-system,sans-serif;margin:0 auto;max-width:720px;padding:0 24px}.img{height:280px;border-radius:12px;margin:16px 0}${css}</style><script>${PROBE}</script>`;
const PAGES = {
  article: () => head("article") + filler(120),
  themed: () => head("themed").replace("<style>", '<meta name="theme-color" content="#1f6feb"><meta name="theme-color" media="(prefers-color-scheme: dark)" content="#0d1117"><style>') + filler(120),
  jsticky: () => head("jsticky", "#bar{position:fixed;left:0;right:0;top:0;height:56px;background:#123;color:#fff;display:flex;align-items:center;padding:0 24px;will-change:transform;z-index:5}#par{position:absolute;left:0;right:0;top:0;height:900px;background:repeating-linear-gradient(0deg,#fde 0 40px,#efd 40px 80px);z-index:-1;will-change:transform}#c{position:fixed;right:12px;bottom:12px;width:200px;height:120px;background:#fff;border:1px solid #ccc}#prog{position:fixed;left:0;top:0;height:4px;background:#e33;z-index:6}") +
    `<div id=par></div><div id=bar>JS header <span id=pos></span></div><div id=prog></div><canvas id=c width=400 height=240></canvas><div style=height:80px></div>${filler(120)}` +
    `<script>const bar=document.getElementById("bar"),par=document.getElementById("par"),pos=document.getElementById("pos"),prog=document.getElementById("prog"),cx=document.getElementById("c").getContext("2d");addEventListener("scroll",()=>{const y=scrollY;bar.style.transform="translateY("+Math.max(-56,Math.min(0,-y))+"px)";par.style.transform="translateY("+y*0.5+"px)";pos.textContent=y|0;prog.style.width=(100*y/(document.documentElement.scrollHeight-innerHeight))+"%"});function draw(){const y=scrollY;cx.clearRect(0,0,400,240);for(let i=0;i<24;i++){cx.fillStyle="hsl("+((i*15+y)%360)+",70%,55%)";cx.fillRect(i*17,120+Math.sin((y+i*40)/60)*90,14,14)}requestAnimationFrame(draw)}requestAnimationFrame(draw);</script>`,
  lenis: () => head("lenis") + filler(120) +
    `<script>let target=0,cur=0,running=false;addEventListener("wheel",e=>{e.preventDefault();target=Math.max(0,Math.min(document.documentElement.scrollHeight-innerHeight,target+e.deltaY));if(!running){running=true;requestAnimationFrame(step)}},{passive:false});function step(){cur+=(target-cur)*0.1;if(Math.abs(target-cur)<0.5)cur=target;scrollTo(0,cur);if(cur!==target)requestAnimationFrame(step);else running=false}window.__reset=()=>{target=cur=0};</script>`,
  reveal: () => head("reveal", ".r{opacity:0;transform:translateY(40px);transition:opacity .4s,transform .4s}.r.in{opacity:1;transform:none}@keyframes grow{from{width:0;background:#e33}to{width:100%;background:#33e}}#sda{position:fixed;top:0;left:0;height:6px;animation:grow linear both;animation-timeline:scroll(root)}@keyframes side{from{left:0}to{left:calc(100% - 40px)}}#sda2{position:fixed;bottom:8px;width:40px;height:40px;border-radius:50%;background:#3a3;animation:side linear both;animation-timeline:scroll(root)}") +
    `<div id=sda></div><div id=sda2></div>` + Array.from({ length: 120 }, (_, i) => `<div class=r><h2>Card ${i + 1}</h2><p>Etiam porta sem malesuada magna mollis euismod. Aenean lacinia bibendum nulla sed consectetur.</p><div class=img style="background:hsl(${(i * 37) % 360},60%,70%)"></div></div>`).join("") +
    `<script>const io=new IntersectionObserver(es=>es.forEach(e=>e.target.classList.toggle("in",e.isIntersecting)),{rootMargin:"0px 0px -10% 0px"});document.querySelectorAll(".r").forEach(e=>io.observe(e));</script>`,
  inner: () => head("inner", "body{max-width:none;padding:0}#s{position:absolute;inset:20px;overflow:auto;border:1px solid #ccc}#s>div{max-width:720px;margin:0 auto}#hdr{position:sticky;top:0;background:#fff;border-bottom:1px solid #ddd;padding:6px}") +
    `<div id=s data-scroller><div><div id=hdr>Inner <span id=pos></span></div>${filler(120)}</div></div><script>const s=document.getElementById("s"),pos=document.getElementById("pos");s.addEventListener("scroll",()=>{pos.textContent=s.scrollTop|0});</script>`,
  track: () => head("track", "body{max-width:none;padding:0}#s{position:fixed;left:0;top:0;width:50vw;height:100vh;overflow-y:scroll}#s::-webkit-scrollbar{width:16px;background:#eee}#s::-webkit-scrollbar-thumb{background:#888}#s>div{padding:0 24px}") +
    `<div id=s data-scroller><div>${filler(200)}</div></div><canvas id=c width=200 height=100 style="position:fixed;right:12px;bottom:12px"></canvas><script>const cx=c.getContext("2d");function d(){const y=s.scrollTop;cx.clearRect(0,0,200,100);cx.fillStyle="hsl("+(y/4%360)+",70%,50%)";cx.fillRect(0,0,200,100);requestAnimationFrame(d)}requestAnimationFrame(d)</script>`,
  panes: () => head("panes", "body{max-width:none;padding:0}.p{position:fixed;top:0;height:100vh;overflow-y:scroll}#a{left:0;width:60vw}#b{left:60vw;width:40vw}.p>div{padding:0 24px}#mark{height:4px;background:#e33}") +
    `<div id=a class=p data-scroller><div><div id=mark></div>${filler(120)}</div></div><div id=b class=p><div>${filler(120)}</div></div>` +
    `<script>const a=document.getElementById("a"),b=document.getElementById("b"),mark=document.getElementById("mark");a.addEventListener("scroll",()=>{b.scrollTop=a.scrollTop;mark.style.width=(a.scrollTop%100)+"%"});</script>`,
  nonpassive: () => head("nonpassive") + filler(120) + `<script>let n=0;addEventListener("wheel",e=>{n++;if(e.deltaY===12345)e.preventDefault()},{passive:false});</script>`,
};

const minDrawRatio = opt["min-draw-ratio"] === undefined ? null : Number(opt["min-draw-ratio"]);
if (minDrawRatio !== null && (!Number.isFinite(minDrawRatio) || minDrawRatio <= 0)) {
  console.error("--min-draw-ratio must be a finite positive number");
  process.exit(64);
}
const reps = Number(opt.reps);
const rounds = Number(opt.rounds);
if (![reps, rounds].every((n) => Number.isSafeInteger(n) && n > 0)) {
  console.error("--reps and --rounds must be positive integers");
  process.exit(64);
}
const port = +opt.port;
const pagePort = +opt["page-port"];
const only = opt.cases?.split(",");
const cases = CASES.filter((c) => !only || only.includes(c.id) || only.includes(c.page));
const drawCases = cases.filter((c) => !c.pdf && ["trackpad", "fingers", "wheel"].includes(c.src));
if (minDrawRatio !== null && !drawCases.length) {
  console.error("--min-draw-ratio requires a non-PDF trackpad, fingers or wheel case");
  process.exit(64);
}
const out = resolve(opt.out);
mkdirSync(out, { recursive: true });
const arms = opt.arm.map(parseArm);

const toolDir = join(out, ".tools");
function acperfBin() {
  const source = readFileSync(join(here, "acperf.swift"), "utf8");
  const bin = join(toolDir, "acperf");
  if (!existsSync(bin) || !existsSync(`${bin}.src`) || readFileSync(`${bin}.src`, "utf8") !== source) {
    mkdirSync(toolDir, { recursive: true });
    writeFileSync(join(toolDir, "acperf.swift"), source);
    execFileSync("swiftc", ["-O", join(toolDir, "acperf.swift"), "-o", bin], { stdio: "inherit" });
    writeFileSync(`${bin}.src`, source);
  }
  return bin;
}

function windowsOf(pid) {
  return JSON.parse(execFileSync("osascript", ["-l", "JavaScript", "-e",
    `ObjC.import("CoreGraphics"); JSON.stringify(ObjC.deepUnwrap(ObjC.castRefToObject($.CGWindowListCopyWindowInfo($.kCGWindowListOptionAll, 0)))
     .filter((w) => w.kCGWindowOwnerPID === ${pid} && w.kCGWindowIsOnscreen && w.kCGWindowBounds.Width >= 600).map((w) => ({ id: w.kCGWindowNumber, b: w.kCGWindowBounds })))`], { timeout: 20000 }).toString());
}
function display() {
  const screen = JSON.parse(execFileSync("osascript", ["-l", "JavaScript", "-e",
    `ObjC.import("AppKit"); const s = $.NSScreen.mainScreen; JSON.stringify({ maxHz: s.maximumFramesPerSecond, name: ObjC.unwrap(s.localizedName) })`], { timeout: 20000 }).toString());
  return { ...screen, locked: /"IOConsoleLocked" = Yes/.test(execFileSync("ioreg", ["-n", "Root", "-d1"]).toString()) };
}

async function traceStart(b) {
  await b.send("Tracing.start", {
    transferMode: "ReturnAsStream",
    traceConfig: { recordMode: "recordAsMuchAsPossible", includedCategories: ["cc", "benchmark", "blink.user_timing", "devtools.timeline", "toplevel", "__metadata"], excludedCategories: ["*"] },
  }, { timeout: 30000 });
}
async function traceStop(b) {
  const done = new Promise((r) => { const off = b.on("Tracing.tracingComplete", (p) => { off(); r(p); }); });
  await b.send("Tracing.end", {}, { timeout: 30000 });
  const { stream } = await done;
  let text = "";
  for (;;) {
    const r = await b.send("IO.read", { handle: stream, size: 1 << 19 }, { timeout: 30000 });
    text += r.base64Encoded ? Buffer.from(r.data, "base64").toString() : r.data;
    if (r.eof) break;
  }
  await b.send("IO.close", { handle: stream });
  const j = JSON.parse(text);
  return Array.isArray(j) ? j : j.traceEvents;
}

const batterySaverLines = (inst) => [...inst.output().matchAll(/Battery Saver (on|off): (\{.*\})/g)].map((m) => ({ on: m[1] === "on", ...JSON.parse(m[2]) }));
async function batterySaverOn(inst, timeout = 15000) {
  for (const end = Date.now() + timeout; Date.now() < end; await sleep(250)) {
    const last = batterySaverLines(inst).at(-1);
    if (last?.on && last.active) return last;
  }
  throw new Error(`Battery Saver didn't turn on: ${JSON.stringify(batterySaverLines(inst))}`);
}

async function keys(d) {
  const press = (key, code, autoRepeat, type) => d.send("Input.dispatchKeyEvent", { type, key, code: key, windowsVirtualKeyCode: code, autoRepeat });
  for (let i = 0; i < 3; i++) {
    await press("PageDown", 34, false, "rawKeyDown");
    await press("PageDown", 34, false, "keyUp");
    await sleep(300);
  }
  for (let i = 0; i < 16; i++) {
    await press("ArrowDown", 40, i > 0, "rawKeyDown");
    await sleep(40);
  }
  await press("ArrowDown", 40, false, "keyUp");
}

const gaps = (ts) => ts.slice(1).map((t, i) => t - ts[i]).filter((g) => g < 100);

function analyse(events, rep, refreshMs) {
  const mark = events.find((e) => e.name === rep.mark);
  if (!mark) return { error: "the start mark is missing from the trace" };
  const offset = mark.ts / 1000 - rep.now0;
  let last = rep.idle ? rep.now0 + 3000 : Math.max(rep.now0 + 50, ...rep.res.scroll.map((s) => s[0]));
  if (!rep.idle) for (let i = 1; i < rep.res.raf.length; i++) if (rep.res.raf[i][1] !== rep.res.raf[i - 1][1]) last = Math.max(last, rep.res.raf[i][0]);
  const t0 = (rep.now0 + offset) * 1000;
  const t1 = (last + offset) * 1000 + 30000;
  const frames = frameRates(events, mark.pid, t0, t1, refreshMs);
  const mainTid = events.find((e) => e.ph === "M" && e.name === "thread_name" && e.pid === mark.pid && e.args?.name === "CrRendererMain")?.tid;
  const inGesture = (e) => e.pid === mark.pid && e.tid === mainTid && e.ph === "X" && e.ts >= t0 && e.ts <= (last + offset) * 1000;
  const scriptMs = (test) => {
    let total = 0;
    let end = -Infinity;
    for (const e of events.filter((e) => inGesture(e) && e.name === "FunctionCall" && test(e.args?.data?.url ?? "")).sort((a, b) => a.ts - b.ts)) {
      if (e.ts < end) continue;
      total += e.dur ?? 0;
      end = e.ts + (e.dur ?? 0);
    }
    return Math.round(total / 100) / 10;
  };
  const rafs = rep.res.raf.filter((r) => r[0] >= rep.now0 && r[0] <= last).map((r) => r[0]);
  const scrolls = rep.res.scroll.filter((s) => s[0] >= rep.now0 && s[0] <= last).map((s) => s[0]);
  const rafGaps = gaps(rafs);
  return {
    ms: Math.round(last - rep.now0),
    dy: rep.res.y1 - rep.res.y0,
    drawHz: frames.drawHz,
    drawsLate: frames.drawsLate,
    mainHz: frames.mainHz,
    stalePct: frames.stalePct,
    rafHz: rafGaps.length ? +(1000 / median(rafGaps)).toFixed(1) : null,
    rafOver12: rafGaps.length ? Math.round((100 * rafGaps.filter((g) => g > 12.5).length) / rafGaps.length) : null,
    scrollHz: rate(scrolls),
    mainBusyMs: Math.round(events.filter((e) => inGesture(e) && e.name === "ThreadControllerImpl::RunTask").reduce((sum, e) => sum + (e.dur ?? 0), 0) / 1000),
    pageScriptMs: scriptMs((url) => url.startsWith("ardia://page-script")),
    extensionMs: scriptMs((url) => /^chrome-extension:|^extensions::/.test(url)),
    ...scrollLatency(events, t0, (last + offset) * 1000),
    browserBusyMs: browserBusyMs(events, t0, (last + offset) * 1000),
  };
}

const server = createServer((req, res) => {
  const name = new URL(req.url, "http://x").pathname.slice(1);
  if (name === "pdf") return servePdf(res);
  if (!PAGES[name]) {
    res.writeHead(404);
    return res.end();
  }
  res.writeHead(200, { "content-type": "text/html", "cache-control": "no-store" });
  res.end(PAGES[name]());
});
await new Promise((r) => server.listen(pagePort, "127.0.0.1", r));

const screen = display();
console.log(`display: ${screen.name}, ${screen.maxHz} Hz${screen.locked ? ", LOCKED (no display-link frames: rerun unlocked)" : ""}`);
const refreshMs = 1000 / (+screen.maxHz || 60);
const results = [];
const acperf = acperfBin();
try {
  for (let round = 0; round < rounds; round++) {
    for (const arm of round % 2 ? [...arms].reverse() : arms) {
      const data = join(out, `data-${arm.label}`);
      const startUrl = `http://127.0.0.1:${pagePort}/article`;
      const inst = await launch(arm.app, armLaunchOptions(arm, { data, port, startUrl }));
      try {
        let b = null;
        for (const end = Date.now() + 60000; !b && Date.now() < end; await sleep(200)) b = await inst.browser().catch(() => null);
        let target = null;
        for (const end = Date.now() + 30000; !target && Date.now() < end; await sleep(150)) target = (await inst.targets()).find((t) => t.type === "page" && t.url.startsWith(startUrl));
        if (!target) throw new Error(`the seeded tab never loaded ${startUrl}`);
        const d = await devtools(target);
        await sleep(3000);
        if (arm.battery) await batterySaverOn(inst);
        for (const c of cases) {
          const navigateTo = c.url ?? `http://127.0.0.1:${pagePort}/${c.page}`;
          const navigated = await d.send("Page.navigate", { url: navigateTo });
          const refused = navigationFailure(navigateTo, navigated);
          if (refused) throw new Error(`${c.id}: ${refused}`);
          const ready = c.url
            ? async () => (await d.eval("document.readyState === 'complete'").catch(() => false)) && (await d.eval(`(window.__probe || ${PROBE.trim().replace(/;$/, "")}, !!window.__probe)`).catch(() => false))
            : c.pdf
            ? async () => { const f = pdfFrameTargets(await inst.targets(), `http://127.0.0.1:${pagePort}/${c.page}`); return !!(f.viewer && f.content); }
            : () => d.eval("document.readyState === 'complete' && !!window.__probe").catch(() => false);
          let loaded = false;
          for (const end = Date.now() + (c.url ? 45000 : 15000); Date.now() < end; await sleep(150)) if ((loaded = await ready())) break;
          const unloaded = c.url
            ? liveLoadFailure(c.url, { loaded, location: await d.eval("location.href").catch(() => "") })
            : pageLoadFailure(navigateTo, loaded);
          if (unloaded) throw new Error(`${c.id}: ${unloaded}`);
          if (c.url) await sleep(3000);
          if (+opt["cpu-throttle"] > 1) await d.send("Emulation.setCPUThrottlingRate", { rate: +opt["cpu-throttle"] });
          await sleep(1500);
          const geo = await d.eval("({ x: screenX, y: screenY, iw: innerWidth, ow: outerWidth, oh: outerHeight })");
          const wins = windowsOf(inst.pid);
          const w = wins.find((w) => w.b.X === geo.x && w.b.Y === geo.y) ?? wins[0];
          const at = { x: Math.round(geo.x + geo.ow - geo.iw / 2), y: Math.round(geo.y + geo.oh / 2) };
          const { done, busy } = await withPagePressure(opt["pressure-host"], async () => {
            await traceStart(b);
            await sleep(300);
            const done = [];
            for (let r = 0; r < reps; r++) {
              if (c.pdf) {
                const pageUrl = `http://127.0.0.1:${pagePort}/${c.page}`;
                if (r > 0) await d.send("Page.navigate", { url: pageUrl }).then(() => sleep(1500));
                const args = ["postscroll", String(inst.pid), String(w.id), String(at.x), String(at.y), String(w.b.X), String(w.b.Y), c.src, String(c.rate ?? 120)];
                done.push(await pdfRep({ inst, pageUrl, r, postscroll: { acperf, args } }));
                continue;
              }
              await d.eval("__probe.reset()");
              await sleep(1500);
              const mark = `scroll-frames-${r}`;
              const now0 = await d.eval(`(__probe.start(${!c.noRaf}), performance.mark(${JSON.stringify(mark)}), performance.now())`);
              if (c.src === "idle") await sleep(3000);
              else if (c.src === "keys") await keys(d);
              else if (c.src === "trackhold") {
                const p = spawnSync(acperf, ["postmouse", String(inst.pid), String(w.id), String(at.x - 8), String(at.y), String(w.b.X), String(w.b.Y), "3000"], { encoding: "utf8", timeout: 20000 });
                if (p.status !== 0) throw new Error(`acperf postmouse: ${p.stderr}`);
              }
              else {
                const p = spawnSync(acperf, ["postscroll", String(inst.pid), String(w.id), String(at.x), String(at.y), String(w.b.X), String(w.b.Y), c.src, String(c.rate ?? 120)], { encoding: "utf8", timeout: 20000 });
                if (p.status !== 0) throw new Error(`acperf postscroll: ${p.stderr}`);
              }
              await sleep(900);
              done.push({ mark, now0, idle: c.src === "idle", res: await d.eval("__probe.stop()") });
            }
            return done;
          });
          const events = await traceStop(b);
          const saver = arm.battery ? batterySaverLines(inst).at(-1) : null;
          if (arm.battery && !(saver?.on && saver.active)) throw new Error(`Battery Saver turned off during ${c.id}: ${JSON.stringify(saver)}`);
          for (const rep of done)
            for (const found of c.pdf ? pdfRates(events, rep, refreshMs) : [analyse(events, rep, refreshMs)]) {
              const row = { round, arm: arm.label, case: c.id, ...found, busy };
              results.push(row);
              console.error(JSON.stringify(row));
            }
          writeFileSync(join(out, "results.json"), JSON.stringify({ display: screen, results }, null, 1));
        }
        b.close();
        d.close();
      } finally {
        await inst.quit();
      }
    }
  }
} finally {
  server.close();
}

const cols = ["mainHz", "stalePct", "rafHz", "rafOver12", "scrollHz", "drawHz", "drawsLate", "mainBusyMs", "pageScriptMs", "extensionMs", "latencyMs", "latencyP95Ms", "toCompositorMs", "browserBusyMs"];
console.log(["case".padEnd(20), "arm".padEnd(12), "n", ...cols.map((c) => c.padStart(9))].join(" "));
for (const c of cases)
  for (const role of c.pdf ? ["viewer", "content"] : [undefined])
    for (const arm of arms) {
      const rows = results.filter((r) => r.case === c.id && r.arm === arm.label && r.role === role && !r.error);
      if (rows.length) console.log([(role ? `${c.id}:${role}` : c.id).padEnd(20), arm.label.padEnd(12), String(rows.length), ...cols.map((k) => String(median(rows.map((r) => r[k])) ?? "-").padStart(9))].join(" "));
    }
for (const r of results.filter((r) => r.error && cases.some((c) => c.pdf && c.id === r.case))) console.log(`${r.case} ${r.arm} ${r.role ?? "frames"}: ${r.error}`);
if (minDrawRatio !== null) {
  const floor = minDrawRatio * (+screen.maxHz || 60);
  const failures = [];
  for (const c of drawCases) {
    for (const arm of arms) {
      const rows = results.filter((r) => r.case === c.id && r.arm === arm.label);
      const failure = scrollDrawFailure(rows, rounds * reps, floor);
      if (failure) failures.push(`${c.id} ${arm.label}: ${failure}`);
    }
  }
  if (failures.length) {
    console.error(failures.join("\n"));
    process.exitCode = 1;
  }
}
