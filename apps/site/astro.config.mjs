import { defineConfig } from "astro/config";
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { constants, gunzipSync, gzipSync } from "node:zlib";

function demoWasmProxy() {
  const releaseBase = "https://github.com/ardia-browser/ardia/releases/download/web-demo-v1/";
  const demoDir = fileURLToPath(new URL("./public/demo/", import.meta.url));
  const indexHtml = readFileSync(join(demoDir, "index.html"), "utf8");
  const wasmName = indexHtml.match(/WASM_PATH\s*=\s*"\.\/(ardia_web_demo_bg\.[0-9a-f]{8}\.wasm)"/)?.[1];
  const expectedIntegrity = indexHtml.match(/WASM_INTEGRITY\s*=\s*"(sha256-[A-Za-z0-9+/=]+)"/)?.[1];
  let cachedGz = null;
  let cachedRaw = null;
  const attach = (middlewares) => {
    if (!wasmName || !expectedIntegrity) return;
    middlewares.use(async (req, res, next) => {
      const rawUrl = req.url ?? "";
      const qAt = rawUrl.indexOf("?");
      const path = qAt >= 0 ? rawUrl.slice(0, qAt) : rawUrl;
      const query = qAt >= 0 ? rawUrl.slice(qAt) : "";
      if (path === "/demo") {
        res.statusCode = 302;
        res.setHeader("Location", `/demo/${query}`);
        res.end();
        return;
      }
      if (path === "/demo/") {
        res.setHeader("Content-Type", "text/html; charset=utf-8");
        res.end(readFileSync(join(demoDir, "index.html")));
        return;
      }
      if (path !== `/demo/${wasmName}`) return next();
      if (existsSync(join(demoDir, wasmName))) return next();
      try {
        if (!cachedGz || !cachedRaw) {
          const upstream = await fetch(`${releaseBase}${wasmName}.gz`);
          if (!upstream.ok) {
            res.statusCode = upstream.status;
            res.end();
            return;
          }
          const gz = Buffer.from(await upstream.arrayBuffer());
          const raw = gunzipSync(gz);
          const actual = `sha256-${createHash("sha256").update(raw).digest("base64")}`;
          if (actual !== expectedIntegrity) {
            res.statusCode = 502;
            res.end("demo wasm integrity mismatch");
            return;
          }
          cachedGz = gz;
          cachedRaw = raw;
        }
        const acceptsGzip = /\bgzip\b/i.test(String(req.headers["accept-encoding"] ?? ""));
        res.setHeader("Content-Type", "application/wasm");
        res.setHeader("Vary", "Accept-Encoding");
        res.setHeader("Cache-Control", "public, max-age=31536000, immutable");
        if (acceptsGzip) {
          res.setHeader("Content-Encoding", "gzip");
          res.end(cachedGz);
        } else {
          res.end(cachedRaw);
        }
      } catch (err) {
        res.statusCode = 502;
        res.end(String(err));
      }
    });
  };
  return {
    name: "ardia:demo-wasm-proxy",
    configureServer: (server) => attach(server.middlewares),
  };
}

function dist() {
  const compressible = /\.(html|css|js|mjs|json|svg|xml|txt)$/;
  const walk = (dir) =>
    readdirSync(dir).flatMap((name) => {
      const path = join(dir, name);
      return statSync(path).isDirectory() ? walk(path) : [path];
    });
  return {
    name: "ardia:dist",
    hooks: {
      "astro:build:done": ({ dir, logger }) => {
        let files = 0;
        for (const path of walk(fileURLToPath(dir)).filter((p) => compressible.test(p))) {
          const raw = readFileSync(path);
          const gz = gzipSync(raw, { level: constants.Z_BEST_COMPRESSION, memLevel: 9 });
          if (gz.length > raw.length * 0.95) continue;
          writeFileSync(`${path}.gz`, gz);
          files++;
        }
        logger.info(`gzipped ${files} files`);
      },
    },
  };
}

export default defineConfig({
  site: process.env.SITE_URL ?? "https://ardia.dev",
  output: "static",
  trailingSlash: "ignore",
  build: { inlineStylesheets: "auto", assets: "_assets" },
  image: { responsiveStyles: false, domains: ["avatars.githubusercontent.com"] },
  devToolbar: { enabled: false },
  vite: { plugins: [demoWasmProxy()] },
  integrations: [dist()],
});
