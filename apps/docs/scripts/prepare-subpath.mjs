import { readdir, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export function normalizeBasePath(raw) {
  if (!raw || raw === "/") return "";
  const trimmed = raw.replace(/\/+$/, "");
  if (!/^\/[a-z0-9][a-z0-9/_-]*$/i.test(trimmed)) {
    throw new Error(`Invalid base path: ${raw}`);
  }
  return trimmed;
}

function prefixRootPath(value, basePath) {
  if (!basePath || typeof value !== "string") return value;
  if (!value.startsWith("/") || value.startsWith("//")) return value;
  if (value === basePath || value.startsWith(`${basePath}/`)) return value;
  return `${basePath}${value}`;
}

export function prefixMarkdownLinks(markdown, rawBasePath) {
  const basePath = normalizeBasePath(rawBasePath);
  if (!basePath) return markdown;
  let fence = null;
  return markdown
    .split("\n")
    .map((line) => {
      const marker = line.match(/^\s*(`{3,}|~{3,})/);
      if (marker) {
        if (!fence) fence = marker[1][0];
        else if (marker[1][0] === fence) fence = null;
        return line;
      }
      if (fence) return line;
      return line
        .replace(/\]\((\/[^)\s]*)/g, (_, path) => `](${prefixRootPath(path, basePath)}`)
        .replace(/\bhref=(["'])(\/[^"']*)\1/g, (_, quote, path) => `href=${quote}${prefixRootPath(path, basePath)}${quote}`);
    })
    .join("\n");
}

async function markdownFiles(dir) {
  const entries = await readdir(dir, { recursive: true, withFileTypes: true });
  return entries
    .filter((entry) => entry.isFile() && /\.(md|txt)$/.test(entry.name))
    .map((entry) => join(entry.parentPath, entry.name));
}

function replaceRequired(source, pattern, replacement, label) {
  const updated = source.replace(pattern, replacement);
  if (updated === source) {
    throw new Error(`Expected pattern not found in ${label}`);
  }
  return updated;
}

async function patchJsonFile(filePath, mutate) {
  const raw = await readFile(filePath, "utf8");
  const parsed = JSON.parse(raw);
  mutate(parsed);
  await writeFile(filePath, `${JSON.stringify(parsed, null, 2)}\n`);
}

async function patchTextFile(filePath, transform) {
  const raw = await readFile(filePath, "utf8");
  const next = transform(raw);
  if (next !== raw) {
    await writeFile(filePath, next);
  }
}

export async function prepareSubpath(appDir, rawBasePath = "/docs") {
  const basePath = normalizeBasePath(rawBasePath);
  const root = resolve(appDir);

  await patchJsonFile(join(root, "package.json"), (pkg) => {
    pkg.dependencies.ws ??= "8.23.4";
  });

  await patchTextFile(join(root, "next.config.ts"), (source) => {
    const lines = [
      `  output: "standalone",`,
      `  outputFileTracingRoot: process.cwd(),`,
      ...(basePath ? [`  basePath: ${JSON.stringify(basePath)},`] : []),
    ].join("\n");
    if (source.includes(`output: "standalone"`)) return source;
    return replaceRequired(
      source,
      /const nextConfig: NextConfig = \{\n/,
      `const nextConfig: NextConfig = {\n${lines}\n`,
      "next.config.ts",
    );
  });

  if (!basePath) return;

  await patchJsonFile(join(root, "theme.json"), (theme) => {
    if (theme.logo && typeof theme.logo === "object") {
      if (typeof theme.logo.light === "string") {
        theme.logo.light = prefixRootPath(theme.logo.light, basePath);
      }
      if (typeof theme.logo.dark === "string") {
        theme.logo.dark = prefixRootPath(theme.logo.dark, basePath);
      }
    }
  });

  await patchJsonFile(join(root, "icons.json"), (icons) => {
    for (const key of ["icon", "iconDark", "appleIcon"]) {
      if (typeof icons[key] === "string") {
        icons[key] = prefixRootPath(icons[key], basePath);
      }
    }
  });

  await patchJsonFile(join(root, "config.json"), (cfg) => {
    if (typeof cfg.icon === "string") {
      cfg.icon = prefixRootPath(cfg.icon, basePath);
    }
  });

  for (const file of await markdownFiles(join(root, "public"))) {
    await patchTextFile(file, (source) => prefixMarkdownLinks(source, basePath));
  }

  await patchJsonFile(join(root, "services/mcp/docs-content.json"), (docs) => {
    for (const doc of docs) {
      if (typeof doc.content === "string") {
        doc.content = prefixMarkdownLinks(doc.content, basePath);
      }
    }
  });

  await patchTextFile(join(root, "app/(site)/page.tsx"), (source) =>
    replaceRequired(source, /canonical: "\/"/, "canonical: config.url", "app/(site)/page.tsx"),
  );

  await patchTextFile(join(root, "app/manifest.ts"), (source) =>
    replaceRequired(
      source,
      /start_url: "\/",/,
      `start_url: ${JSON.stringify(basePath)},`,
      "app/manifest.ts",
    ),
  );

  await patchTextFile(join(root, "components/SearchDocs.tsx"), (source) => {
    let next = replaceRequired(
      source,
      /`\/api\/search\?/,
      `\`${basePath}/api/search?`,
      "components/SearchDocs.tsx (search API)",
    );
    next = replaceRequired(
      next,
      /window\.open\(\s*\n(\s*)url,/g,
      `window.open(\n$1\`${basePath}\${url}\`,`,
      "components/SearchDocs.tsx (shift-open)",
    );
    next = replaceRequired(
      next,
      /window\.open\(url,/g,
      `window.open(\`${basePath}\${url}\`,`,
      "components/SearchDocs.tsx (tab-open)",
    );
    return next;
  });

  await patchTextFile(join(root, "components/layout/ActionBar.tsx"), (source) =>
    replaceRequired(
      source,
      /return `\$\{base === "" \? "\/index" : base\}\.md`;/,
      `return \`${basePath}\${base === "" ? "/index" : base}.md\`;`,
      "components/layout/ActionBar.tsx",
    ),
  );

  await patchTextFile(join(root, "components/layout/DocsComponents.tsx"), (source) => {
    let next = replaceRequired(
      source,
      /const indexHref = "\/" \+ joinVariantSlug\(prefix, "llms\.txt"\);/,
      `const indexHref = "${basePath}/" + joinVariantSlug(prefix, "llms.txt");`,
      "components/layout/DocsComponents.tsx (llms.txt)",
    );
    next = replaceRequired(
      next,
      /const fullHref = "\/" \+ joinVariantSlug\(prefix, "llms-full\.txt"\);/,
      `const fullHref = "${basePath}/" + joinVariantSlug(prefix, "llms-full.txt");`,
      "components/layout/DocsComponents.tsx (llms-full.txt)",
    );
    return next;
  });

  await patchTextFile(join(root, "components/Chat.tsx"), (source) =>
    replaceRequired(
      source,
      /fetch\("\/api\/rag",/,
      `fetch("${basePath}/api/rag",`,
      "components/Chat.tsx",
    ),
  );

  await patchTextFile(join(root, "components/layout/SiteGate.tsx"), (source) =>
    replaceRequired(
      source,
      /fetch\("\/api\/gate",/,
      `fetch("${basePath}/api/gate",`,
      "components/layout/SiteGate.tsx",
    ),
  );

  await patchTextFile(join(root, "components/layout/ApiPlayground.tsx"), (source) =>
    replaceRequired(
      source,
      /fetch\("\/api\/playground",/,
      `fetch("${basePath}/api/playground",`,
      "components/layout/ApiPlayground.tsx",
    ),
  );
}

const invokedPath = process.argv[1] ? resolve(process.argv[1]) : "";
if (invokedPath === fileURLToPath(import.meta.url)) {
  const basePath = process.argv[2] ?? "/docs";
  const appDir = process.argv[3] ?? resolve(fileURLToPath(new URL("../nextjs-app", import.meta.url)));
  await prepareSubpath(appDir, basePath);
}
