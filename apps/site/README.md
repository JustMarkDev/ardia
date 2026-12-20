# [ardia.dev](https://ardia.dev)

The Astro site has its own lockfile. With Node 24 and pnpm 12 installed, start at the repository root.

```sh
cd apps/site
pnpm install
pnpm dev
```

Open [localhost:4321](http://localhost:4321/). Check changes with `pnpm test`, `pnpm check` and `pnpm typecheck`.
`pnpm build` writes static files to `dist/`. Inspect them with `pnpm preview`. `SITE_URL` sets the canonical origin.

## Local previews

| View | URL |
| --- | --- |
| Christmas | [December 25](http://localhost:4321/?winter=2026-12-25) |
| Regular meadow | [January 1](http://localhost:4321/?winter=2027-01-01) |
| Windows on Arm | [Desktop downloads](http://localhost:4321/?nndevice=other&nnos=windows&nnarch=arm) |
| Android | [Phone downloads](http://localhost:4321/?nndevice=phone&nnos=android) |

The [winter scene](src/scripts/season.ts) follows the visitor’s local date. Only the dev server accepts
`?winter=YYYY-MM-DD`. [Device.astro](src/components/Device.astro) accepts platform overrides on localhost.

## Releases

Add [release notes](src/content/release-notes/README.md) in `src/content/release-notes/<version>.md`.
The app opens `/release-notes/#<version>` after updating. After publication, follow the
[release guide](../../.agents/guides/releasing.md) to refresh [download versions](src/data/release.json),
the root README and Nix pins. A skipped platform keeps its previous download.

## Screenshots

Replace files in [src/assets/shots](src/assets/shots) with 2× transparent captures from a
[hidden test instance](../../.agents/guides/verification.md). Keep filenames and check each
[mobile crop](src/components/Shot.astro). Astro generates the smaller sizes.

With the dev server running, refresh meadow posters using
`node scripts/hero-posters.mjs --url 'http://localhost:4321/?winter=2027-01-01'`.
Run `node scripts/build-fonts.mjs` when new copy needs additional Latin characters.

## Analytics

Register events in [SITE_EVENTS](src/data/telemetry.ts) and send them with `data-track` or `capture()`.
Replays mask inputs and elements marked `.ac-private` or `data-private`. Local telemetry is off by default.
To test it, set `localStorage.setItem("ac:telemetry", "dev")` and reload. Remove the key afterward and reload.
