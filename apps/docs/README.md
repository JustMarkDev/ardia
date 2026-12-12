# Ardia Docs

The user documentation for Ardia, built with [Doccupine](https://doccupine.com). You write MDX in `docs/`, and Doccupine generates a Next.js site from it.

Only the sources are committed. The generated site (`nextjs-app/`) is rebuilt from them every time and is ignored by Git.

## What's in here

| Path              | What it is                                                        |
| ----------------- | ----------------------------------------------------------------- |
| `docs/`           | The pages, one `.mdx` file each. `docs/cli/` is the Command Line section. |
| `config.json`     | Site name, description, favicon, share image and public URL.      |
| `theme.json`      | Colors and logo, matched to ardia.dev.                            |
| `fonts.json`      | The Allo font, served from `public/fonts/`.                       |
| `links.json`      | Header links.                                                     |
| `doccupine.json`  | Doccupine settings: source folder, output folder, port, npm.      |
| `icon.png`        | The favicon (same as ardia.dev).                                  |
| `apple-icon.png`  | The icon iPhones show when the site is added to the home screen.  |
| `public/`         | Logos, font, fallback `favicon.ico` and share image, copied into the site. |

## Run it locally

You need Node.js 22.12 or newer.

```bash
cd apps/docs
npm install
npm run dev
```

Open http://localhost:3000. The site reloads when you save a page.

This folder has its own `package-lock.json` and isn't part of the pnpm workspace, so use npm here, not pnpm.

## Write a page

Add an `.mdx` file to `docs/` with frontmatter:

```yaml
---
title: "Page title"
description: "One line for search results and link previews."
date: "2026-12-01"
category: "Browsing"
categoryOrder: 1
categoryIcon: "panel-left"
order: 2
---
```

`category` and `categoryOrder` place the page in the sidebar, and `order` sorts it within its category. Icons are [Lucide](https://lucide.dev/icons) names. Built-in components such as `Callout`, `Steps`, `Tabs`, `Cards` and `Accordion` work without imports; see the [Doccupine docs](https://docs.doccupine.com) for each one.

## Deploy on Hexclave

The docs app deploys as a private Hexclave service (`ardia-docs` in `infra/docs/`) and is served at `https://ardia.dev/docs` through `infra/site/nginx.conf`.

`.github/workflows/deploy.yml` builds and deploys it on pushes to `main` touching `apps/docs/**` or `infra/docs/**`. For a local check of the source archive, run these commands from the repository root.

```bash
npm ci --prefix infra/hexclave-cli --ignore-scripts --no-audit --no-fund
infra/docs/deploy.sh build
node infra/hexclave-cli/check-docs.mjs
```

Hexclave applies `.gitignore` before `.dockerignore` and skips ignored directories before visiting their files. Keep both `!app/` and `!app/**` in `infra/docs/.dockerignore` so the staged docs reach the builder.

- `infra/docs/Dockerfile` installs Doccupine (`0.1.6`), generates `nextjs-app/`, runs `scripts/prepare-subpath.mjs /docs` to configure Next.js `basePath: "/docs"` and `output: "standalone"` and to prefix root links in the `.md` mirrors, `llms-full.txt` and the MCP corpus with `/docs`, and builds the Next.js server.
- `config.json` keeps `"url": "https://ardia.dev/docs"` so the sitemap, `robots.txt`, `llms.txt`, and `.well-known/mcp.json` point at `/docs`.
- To update Doccupine, change the version in `package.json`, run `npm install`, run `node --test scripts/prepare-subpath.test.mjs`, check the site locally, and commit both files.
- Building and checking the archive locally requires no secrets. CI supplies the Hexclave key for deployment.
