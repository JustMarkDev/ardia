import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const site = new URL("../../", import.meta.url);
const root = new URL("../../../../", import.meta.url);

test("nginx proxies /docs and rate-limits /docs APIs to the Hexclave docs service", () => {
  const nginx = readFileSync(new URL("infra/site/nginx.conf", root), "utf8");
  assert.match(nginx, /limit_req_zone \$client_ip zone=docs_api:10m rate=10r\/s;/);

  for (const block of ["location = /docs", "location ^~ /docs/"]) {
    const escaped = block.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const match = nginx.match(new RegExp(`${escaped} \\{(.*?)\\n  \\}`, "s"));
    assert.ok(match, `${block} in infra/site/nginx.conf`);
    assert.match(match[1], /set \$docs \$\{DOCS_HOST\};/);
    assert.match(match[1], /proxy_pass http:\/\/\$docs:3000;/);
    assert.match(match[1], /add_header Vary Accept always;/);
    assert.match(match[1], /proxy_hide_header X-Middleware-Rewrite;/);
    assert.match(match[1], /mirror \/_bot_crawl;/);
  }

  for (const block of ["location = /docs/mcp", "location ^~ /docs/api/"]) {
    const escaped = block.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const match = nginx.match(new RegExp(`${escaped} \\{(.*?)\\n  \\}`, "s"));
    assert.ok(match, `${block} in infra/site/nginx.conf`);
    assert.match(match[1], /limit_req zone=docs_api\b/);
    assert.match(match[1], /proxy_pass http:\/\/\$docs:3000;/);
    assert.match(match[1], /proxy_buffering off;/);
  }

  const siteDeploy = readFileSync(new URL("infra/site/hexclave.deploy.ts", root), "utf8");
  assert.match(siteDeploy, /DOCS_HOST:\s*service\(SERVICES\.docs\)\.hostname\(\)/);

  const docsDeploy = readFileSync(new URL("infra/docs/hexclave.deploy.ts", root), "utf8");
  assert.match(docsDeploy, /export const deploymentGroupId = "docs";/);
  assert.doesNotMatch(docsDeploy, /public:\s*true/);
  assert.doesNotMatch(docsDeploy, /NEXT_PUBLIC_/);

  const dockerfile = readFileSync(new URL("infra/docs/Dockerfile", root), "utf8");
  const buildStage = dockerfile.split(/^FROM /m)[1];
  assert.match(buildStage, /^ENV .*NEXT_PUBLIC_SITE_URL=https:\/\/ardia\.dev\/docs$/m);
  assert.ok(buildStage.indexOf("NEXT_PUBLIC_SITE_URL") < buildStage.indexOf("npm run build"));
});

test("site links and docs config point to ardia.dev/docs", () => {
  const footer = readFileSync(new URL("src/components/Footer.astro", site), "utf8");
  assert.match(footer, /href=\{`\$\{base\}\/docs`\}[^>]*>Docs<\/a>/);
  assert.doesNotMatch(footer, /docs\.ardia\.dev/);

  const robots = readFileSync(new URL("src/pages/robots.txt.ts", site), "utf8");
  assert.match(robots, /docs\/sitemap\.xml/);

  const docsConfig = JSON.parse(readFileSync(new URL("apps/docs/config.json", root), "utf8"));
  assert.equal(docsConfig.url, "https://ardia.dev/docs");
});

test("Linux package links on Downloads and Install lead to guide headings", () => {
  const downloads = readFileSync(new URL("src/pages/downloads.astro", site), "utf8");
  const guide = readFileSync(new URL("apps/docs/docs/linux.mdx", root), "utf8");
  const install = readFileSync(new URL("apps/docs/docs/install.mdx", root), "utf8");
  const sections = new Set(
    Array.from(guide.matchAll(/^#{2,3} (.+)$/gm), ([, title]) => title.toLowerCase().replaceAll(" ", "-")),
  );
  const links = Array.from(downloads.matchAll(/\/docs\/linux#([\w-]+)/g), ([, id]) => id);
  assert.ok(links.includes("arch-linux"));
  assert.ok(links.includes("nixos"));
  for (const [, id] of install.matchAll(/\/linux#([\w-]+)/g)) links.push(id);
  assert.ok(links.includes("manual-arch-installs"));
  for (const id of links) assert.ok(sections.has(id), `Missing Linux heading for #${id}`);
});
