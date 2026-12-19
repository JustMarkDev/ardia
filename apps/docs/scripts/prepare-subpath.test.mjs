import assert from "node:assert/strict";
import { mkdtemp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { normalizeBasePath, prefixMarkdownLinks, prepareSubpath } from "./prepare-subpath.mjs";

async function writeFixture(root) {
  await writeFile(join(root, "package.json"), JSON.stringify({ dependencies: { next: "16.4.6" } }));
  await mkdir(join(root, "app/(site)"), { recursive: true });
  await writeFile(join(root, "app/(site)/page.tsx"), `export const metadata = { alternates: { canonical: "/" } };`);
  await mkdir(join(root, "components/layout"), { recursive: true });

  await writeFile(
    join(root, "next.config.ts"),
    `import type { NextConfig } from "next";\nconst nextConfig: NextConfig = {\n  experimental: { useTypeScriptCli: false },\n};\nexport default nextConfig;\n`,
  );
  await writeFile(
    join(root, "theme.json"),
    JSON.stringify({ logo: { light: "/logo-light.svg", dark: "/logo-dark.svg" } }),
  );
  await writeFile(
    join(root, "icons.json"),
    JSON.stringify({ icon: "/icon.png?v=1", appleIcon: "/apple-icon.png?v=2" }),
  );
  await writeFile(
    join(root, "config.json"),
    JSON.stringify({ icon: "/favicon.ico", image: "/og.png", url: "https://ardia.dev/docs" }),
  );
  await writeFile(
    join(root, "app/manifest.ts"),
    `export default function manifest() {\n  return { start_url: "/", display: "standalone" };\n}\n`,
  );
  await writeFile(
    join(root, "components/SearchDocs.tsx"),
    [
      `const res = await fetch(\`/api/search?q=\${q}\`);`,
      `window.open(\n          url,\n          "_blank",\n        );`,
      `window.open(url, "_blank", "noopener");`,
    ].join("\n"),
  );
  await writeFile(
    join(root, "components/layout/ActionBar.tsx"),
    `function toMarkdownHref(pathname: string) {\n  const base = pathname.endsWith("/") ? pathname.slice(0, -1) : pathname;\n  return \`\${base === "" ? "/index" : base}.md\`;\n}\n`,
  );
  await writeFile(
    join(root, "components/layout/DocsComponents.tsx"),
    `const indexHref = "/" + joinVariantSlug(prefix, "llms.txt");\nconst fullHref = "/" + joinVariantSlug(prefix, "llms-full.txt");\n`,
  );
  await writeFile(join(root, "components/Chat.tsx"), `const res = await fetch("/api/rag", {});\n`);
  await mkdir(join(root, "public/cli"), { recursive: true });
  await mkdir(join(root, "services/mcp"), { recursive: true });
  await writeFile(join(root, "public/config.md"), "See [Sync](/sync) and [CLI](/cli#events).\n");
  await writeFile(join(root, "public/cli/call.md"), "Back to [CLI](/cli).\n");
  await writeFile(join(root, "public/llms-full.txt"), "Read [Install](/install) or [the index](https://ardia.dev/docs/index.md).\n");
  await writeFile(join(root, "public/og.png"), "](/not-markdown)");
  await writeFile(
    join(root, "services/mcp/docs-content.json"),
    JSON.stringify([{ uri: "docs://config", path: "app/(site)/config/page.tsx", content: "See [Hooks](/config#hooks)." }]),
  );
  await writeFile(join(root, "components/layout/SiteGate.tsx"), `const res = await fetch("/api/gate", {});\n`);
  await writeFile(join(root, "components/layout/ApiPlayground.tsx"), `const res = await fetch("/api/playground", {});\n`);
}

test("normalizeBasePath validates and trims trailing slashes", () => {
  assert.equal(normalizeBasePath("/docs"), "/docs");
  assert.equal(normalizeBasePath("/docs/"), "/docs");
  assert.equal(normalizeBasePath("/"), "");
  assert.throws(() => normalizeBasePath("docs"));
  assert.throws(() => normalizeBasePath("/docs?x=1"));
});

test("the generated app installs LangSmith's ws transport for Turbopack", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "ardia-docs-ws-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  await writeFixture(dir);
  await prepareSubpath(dir, "/docs");
  const { dependencies } = JSON.parse(await readFile(join(dir, "package.json"), "utf8"));
  assert.match(dependencies.ws, /^8\.\d+\.\d+$/);
  assert.equal(dependencies.next, "16.4.6");
});

test("prepareSubpath rewrites next config, assets, and client fetches for /docs", async () => {
  const dir = await mkdtemp(join(tmpdir(), "ardia-docs-subpath-"));
  try {
    await writeFixture(dir);
    await prepareSubpath(dir, "/docs");

    const nextConfig = await readFile(join(dir, "next.config.ts"), "utf8");
    assert.match(nextConfig, /output: "standalone",/);
    assert.match(nextConfig, /outputFileTracingRoot: process\.cwd\(\),/);
    assert.match(nextConfig, /basePath: "\/docs",/);

    const theme = JSON.parse(await readFile(join(dir, "theme.json"), "utf8"));
    assert.deepEqual(theme.logo, { light: "/docs/logo-light.svg", dark: "/docs/logo-dark.svg" });

    const icons = JSON.parse(await readFile(join(dir, "icons.json"), "utf8"));
    assert.deepEqual(icons, { icon: "/docs/icon.png?v=1", appleIcon: "/docs/apple-icon.png?v=2" });

    const cfg = JSON.parse(await readFile(join(dir, "config.json"), "utf8"));
    assert.equal(cfg.icon, "/docs/favicon.ico");
    assert.equal(cfg.image, "/og.png");

    const home = await readFile(join(dir, "app/(site)/page.tsx"), "utf8");
    assert.match(home, /canonical: config\.url/);

    const manifest = await readFile(join(dir, "app/manifest.ts"), "utf8");
    assert.match(manifest, /start_url: "\/docs",/);

    const search = await readFile(join(dir, "components/SearchDocs.tsx"), "utf8");
    assert.match(search, /`\/docs\/api\/search\?/);
    assert.match(search, /window\.open\(\n\s*`\/docs\$\{url\}`,/);
    assert.match(search, /window\.open\(`\/docs\$\{url\}`,/);

    const actionBar = await readFile(join(dir, "components/layout/ActionBar.tsx"), "utf8");
    assert.match(actionBar, /return `\/docs\$\{base === "" \? "\/index" : base\}\.md`;/);

    const docsComp = await readFile(join(dir, "components/layout/DocsComponents.tsx"), "utf8");
    assert.match(docsComp, /"\/docs\/" \+ joinVariantSlug\(prefix, "llms\.txt"\)/);
    assert.match(docsComp, /"\/docs\/" \+ joinVariantSlug\(prefix, "llms-full\.txt"\)/);

    assert.match(await readFile(join(dir, "components/Chat.tsx"), "utf8"), /fetch\("\/docs\/api\/rag",/);
    assert.match(await readFile(join(dir, "components/layout/SiteGate.tsx"), "utf8"), /fetch\("\/docs\/api\/gate",/);
    assert.match(await readFile(join(dir, "components/layout/ApiPlayground.tsx"), "utf8"), /fetch\("\/docs\/api\/playground",/);

    assert.equal(await readFile(join(dir, "public/config.md"), "utf8"), "See [Sync](/docs/sync) and [CLI](/docs/cli#events).\n");
    assert.equal(await readFile(join(dir, "public/cli/call.md"), "utf8"), "Back to [CLI](/docs/cli).\n");
    assert.equal(
      await readFile(join(dir, "public/llms-full.txt"), "utf8"),
      "Read [Install](/docs/install) or [the index](https://ardia.dev/docs/index.md).\n",
    );
    assert.equal(await readFile(join(dir, "public/og.png"), "utf8"), "](/not-markdown)");
    const corpus = JSON.parse(await readFile(join(dir, "services/mcp/docs-content.json"), "utf8"));
    assert.equal(corpus[0].content, "See [Hooks](/docs/config#hooks).");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("prefixMarkdownLinks prefixes root links once and leaves code, external and protocol-relative links alone", () => {
  const source = [
    "[Sync](/sync) [Home](/) [Docs](/docs) [Deep](/docs/cli) [Ext](https://example.com/x) [Proto](//cdn.example/x)",
    '<Card href="/install" /> <a href=\'/import\'>x</a>',
    "```md",
    "[Literal](/stay)",
    "```",
    "~~~",
    "[Tilde](/stay)",
    "~~~",
  ].join("\n");
  const expected = [
    "[Sync](/docs/sync) [Home](/docs/) [Docs](/docs) [Deep](/docs/cli) [Ext](https://example.com/x) [Proto](//cdn.example/x)",
    '<Card href="/docs/install" /> <a href=\'/docs/import\'>x</a>',
    "```md",
    "[Literal](/stay)",
    "```",
    "~~~",
    "[Tilde](/stay)",
    "~~~",
  ].join("\n");
  assert.equal(prefixMarkdownLinks(source, "/docs"), expected);
  assert.equal(prefixMarkdownLinks(expected, "/docs"), expected);
  assert.equal(prefixMarkdownLinks(source, "/"), source);
});
