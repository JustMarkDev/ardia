import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const site = new URL("../../", import.meta.url);
const root = new URL("../../../../", import.meta.url);

function readDemoSpec() {
  const html = readFileSync(new URL("public/demo/index.html", site), "utf8");
  const wasmName = html.match(/WASM_PATH\s*=\s*"\.\/(ardia_web_demo_bg\.([0-9a-f]{8})\.wasm)"/);
  const integrity = html.match(/WASM_INTEGRITY\s*=\s*"sha256-([A-Za-z0-9+/=]+)"/);
  return { html, wasmName: wasmName?.[1], hashPrefix: wasmName?.[2], integrityBase64: integrity?.[1] };
}

test("public /demo/ serves the GPUI WASM demo with Subresource Integrity and no redirect shadow", () => {
  assert.equal(existsSync(new URL("src/pages/demo.astro", site)), false);
  const { html, wasmName, hashPrefix, integrityBase64 } = readDemoSpec();
  assert.ok(wasmName && hashPrefix, "index.html must reference a content-hashed ardia_web_demo_bg.<hex8>.wasm");
  assert.ok(integrityBase64, "index.html must declare a sha256 Subresource Integrity digest");
  const digestHex = Buffer.from(integrityBase64, "base64").toString("hex");
  assert.equal(digestHex.length, 64);
  assert.equal(digestHex.slice(0, 8), hashPrefix);
  assert.match(html, /fetch\(WASM_PATH,\s*\{\s*integrity:\s*WASM_INTEGRITY\s*\}\)/);
  assert.ok(existsSync(new URL("public/demo/ardia_web_demo.js", site)));
  assert.equal(existsSync(new URL(`public/demo/${wasmName}`, site)), false);
});

function clickLight(light: string, { embedded = false, canGoBack = false, navigationApi = true } = {}) {
  const handler = readDemoSpec().html.match(/lights\.addEventListener\("click", (event => \{.*?\n {6}\})\);/s)?.[1];
  assert.ok(handler, "index.html must handle clicks on the traffic lights");
  const calls: string[] = [];
  const onClick = runInNewContext(`(${handler})`, {
    embedded,
    window: navigationApi ? { navigation: { canGoBack } } : {},
    history: { back: () => calls.push("back") },
    location: { assign: (url: string) => calls.push(new URL(url, "https://ardia.dev/demo/").href) },
    document: { fullscreenElement: null },
    frame: { requestFullscreen: async () => calls.push("fullscreen") },
  });
  onClick({ target: { closest: () => ({ dataset: { light } }) } });
  return calls;
}

test("the full-page demo's red light returns to the site and the embedded one stays put", () => {
  assert.deepEqual(clickLight("close", { canGoBack: true }), ["back"]);
  assert.deepEqual(clickLight("close"), ["https://ardia.dev/"]);
  assert.deepEqual(clickLight("close", { navigationApi: false }), ["https://ardia.dev/"]);
  assert.deepEqual(clickLight("close", { embedded: true, canGoBack: true }), []);
  assert.deepEqual(clickLight("minimize", { canGoBack: true }), []);
  assert.deepEqual(clickLight("zoom", { canGoBack: true }), ["fullscreen"]);
});

test("nginx caches and throttles the exact GPUI demo WASM before contacting GitHub", () => {
  const { wasmName } = readDemoSpec();
  assert.ok(wasmName);
  const escaped = wasmName.replaceAll(".", "\\.");
  const escapedLiteral = wasmName.replaceAll(".", "\\\\.");

  const nginx = readFileSync(new URL("infra/site/nginx.conf", root), "utf8");
  const publicMatch = nginx.match(new RegExp(`location = /demo/${escaped} \\{(.*?)\\n  \\}`, "s"));
  assert.ok(publicMatch, `exact public location for /demo/${wasmName} in infra/site/nginx.conf`);
  assert.match(publicMatch[1], /limit_req zone=demo_wasm_req\b/);
  assert.match(publicMatch[1], /proxy_cache demo_wasm;/);
  assert.match(publicMatch[1], /proxy_cache_use_stale error timeout updating/);
  assert.match(publicMatch[1], /add_header Content-Type application\/wasm;/);

  const fetchMatch = nginx.match(new RegExp(`location ~ "\\^/_demo_wasm_fetch/\\(\\?<demo_wasm>${escapedLiteral}\\(\\?:\\\\\\.gz\\)\\?\\)\\$" \\{(.*?)\\n  \\}`, "s"));
  assert.ok(fetchMatch, "internal loopback fetch location in infra/site/nginx.conf");
  assert.match(fetchMatch[1], /allow 127\.0\.0\.1;/);
  assert.match(fetchMatch[1], /deny all;/);
  assert.match(fetchMatch[1], /proxy_buffer_size 16k;/);
  assert.match(fetchMatch[1], /error_page 301 302 307 = @demo_wasm_redirect;/);

  const redirectMatch = nginx.match(/location @demo_wasm_redirect \{(.*?)\n  \}/s);
  assert.ok(redirectMatch, "@demo_wasm_redirect location in infra/site/nginx.conf");
  assert.match(redirectMatch[1], /set \$saved_redirect_location '\$upstream_http_location';/);

  const deploy = readFileSync(new URL("infra/site/deploy.sh", root), "utf8");
  assert.match(deploy, /--exclude 'demo\/\*\.wasm'/);

  const astroConfig = readFileSync(new URL("astro.config.mjs", site), "utf8");
  assert.match(astroConfig, /demoWasmProxy/);
  assert.match(astroConfig, /path === "\/demo\/"/);
});

test("Showcase renders only the interactive demo with no walkthrough video toggle", () => {
  const showcase = readFileSync(new URL("src/components/Showcase.astro", site), "utf8");
  const script = readFileSync(new URL("src/scripts/demo.ts", site), "utf8");
  const walkthrough = /Watch walkthrough|data-demo-video|data-demo-play|demo-video|demo-play|data-video|data-fallback|dataset\.(video|fallback)|FALLBACK_TIMEOUT|<video/i;
  assert.doesNotMatch(showcase, walkthrough);
  assert.doesNotMatch(script, walkthrough);
  assert.match(showcase, /class="demo-frame"/);
  const actions = showcase.match(/<div class="demo-actions">(.*?)<\/div>/s)?.[1] ?? "";
  assert.equal(actions.match(/class="btn demo-action"/g)?.length, 1);
  assert.match(actions, /href=\{`\$\{base\}\/demo\/`\}[^>]*>Open full screen<\/a>/);
});
