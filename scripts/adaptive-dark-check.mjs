import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { homedir } from "node:os";
import { join } from "node:path";
import { GpuiControl, gpuiSeedSession, writeGpuiAccess } from "./benchmarks/desktop/gpui-driver.mjs";
import { freePort, launch } from "./lib/instance.mjs";
import { decodePng, toRgba } from "./lib/png.mjs";

const app = process.argv[2];
assert(app, "node scripts/adaptive-dark-check.mjs <Ardia.app>");
const html = `<!doctype html><meta charset=utf-8><title>Chat reactions</title>
<style>
body { margin:0; font:18px system-ui; background:white }
header { background:white; color:black; padding:24px; font-weight:600 }
main { display:grid; grid-template-columns:20px 56px 140px 56px 56px; align-items:center;
  gap:20px; padding:24px; background:#202124; color:white }
i { display:block; background:white; border-radius:8px }
#pill { width:6px; height:40px }
#dot { width:10px; height:10px; background:#f4f5f6; background-clip:content-box }
img, #sprite { width:48px; height:48px }
#avatar { border-radius:50% }
#glyph { font-size:36px }
#sprite { background-position:-48px 0 }
</style>
<header>Team chat</header>
<main>
<i id=pill></i><img id=avatar><b>Design</b><span id=glyph>😀</span><img id=emoji>
<i id=dot></i><img id=server><b>General</b><span>🎉</span><div id=sprite></div>
</main>
<script>
const sheet = document.createElement("canvas");
sheet.width = 96;
sheet.height = 48;
const ctx = sheet.getContext("2d");
ctx.fillStyle = "#edf1fa";
ctx.fillRect(0,0,96,48);
ctx.fillStyle = "#272835";
ctx.fillRect(12,12,24,24);
ctx.fillRect(60,12,6,8);
ctx.fillRect(78,12,6,8);
ctx.fillRect(65,30,14,4);
ctx.fillRect(61,26,4,4);
ctx.fillRect(79,26,4,4);
document.getElementById("sprite").style.backgroundImage = "url(" + sheet.toDataURL() + ")";
const tile = document.createElement("canvas");
tile.width = tile.height = 48;
const pen = tile.getContext("2d");
pen.drawImage(sheet,0,0);
document.getElementById("avatar").src = tile.toDataURL();
pen.drawImage(sheet,-48,0);
document.getElementById("emoji").src = tile.toDataURL();
document.getElementById("server").src = "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48"><circle cx="24" cy="24" r="24" fill="#96a4ff"/><path fill="#222332" d="M24 7 41 37H7Z"/></svg>');
</script>`;

function crop({ width, rgba }, { x, y, w, h }) {
  return Buffer.concat(Array.from({ length: h }, (_, i) => {
    const start = ((y + i) * width + x) * 4;
    return rgba.subarray(start, start + w * 4);
  }));
}

const server = createServer((_, res) => res.writeHead(200, { "content-type": "text/html; charset=utf-8" }).end(html));
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const url = `http://127.0.0.1:${server.address().port}/`;
const data = mkdtempSync(join(homedir(), ".adm-"));
let instance, control, page;
try {
  writeGpuiAccess(data);
  const session = gpuiSeedSession(url, { appearance: "dark", adaptiveDarkMode: false, warnBeforeQuitting: false });
  instance = await launch(app, { data, port: await freePort(), js: "none", ready: false, onboarded: true, session });
  control = await GpuiControl.open(data, { timeoutMs: 60000 });
  page = await instance.page(t => t.url === url && t.title === "Chat reactions", { timeout: 30000 });
  const bounds = await page.eval(`(async () => {
    if (document.readyState !== "complete") await new Promise(resolve => addEventListener("load", resolve));
    await Promise.all([...document.images].map(image => image.decode()));
    await document.fonts.ready;
    const px = n => Math.round(n * devicePixelRatio);
    return Object.fromEntries([...document.querySelectorAll("main [id]")].map(el => {
      const r = el.getBoundingClientRect();
      return [el.id, { x:px(r.x), y:px(r.y), w:px(r.width), h:px(r.height) }];
    }));
  })()`);
  const capture = async () => {
    const shot = await page.send("Page.captureScreenshot", { format: "png" });
    return toRgba(decodePng(Buffer.from(shot.data, "base64")));
  };
  const original = await capture();
  assert(original.rgba[0] > 240, "control background should be white");
  const reply = await control.call("settings.set", { values: { adaptiveDarkMode: true } });
  assert.ifError(reply.error);
  let adapted;
  const deadline = Date.now() + 15000;
  do {
    adapted = await capture();
  } while (adapted.rgba[0] > 80 && Date.now() < deadline);
  assert(adapted.rgba[0] <= 80, "ordinary page backgrounds must still darken");
  const changed = [];
  for (const id of ["glyph", "emoji", "sprite", "avatar", "server", "dot", "pill"]) {
    const pixels = crop(original, bounds[id]);
    assert(pixels.some((v, i) => i % 4 === 0 && v > 128), `empty fixture for ${id}`);
    if (!pixels.equals(crop(adapted, bounds[id]))) changed.push(id);
  }
  assert.deepEqual(changed, [], "Adaptive Dark Mode changed chat artwork or unread indicators");
} finally {
  page?.close();
  control?.close();
  if (instance) await instance.quit().catch(() => instance.kill());
  server.close();
  rmSync(data, { recursive: true, force: true });
}
