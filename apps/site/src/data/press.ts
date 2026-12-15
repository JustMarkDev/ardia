import { DISCORD, MIN_MACOS, REPO } from "./release";

export const SITE = "ardia.dev";
export const FIRST_RELEASE = "September 25, 2026";
export const MAKER = "Mantra Patel";

export const SHORT =
  "Ardia is a free, open-source Chromium browser that keeps tabs in a collapsible sidebar. It includes uBlock Origin, Split View and end-to-end encrypted sync.";
export const LONG = `Ardia is a browser for people who keep several projects open at once. Give each project a profile, pin the pages you return to and group related tabs in folders. Open up to three pages side by side or hide the sidebar to read. You can import spaces and pinned tabs from Arc.

The desktop app runs on Chromium, supports Chrome extensions and includes uBlock Origin. Ardia uses Helium’s privacy patches to remove Google background services. Sync uses end-to-end encryption and stores files in iCloud Drive or a folder you choose. The optional Command Line plugin lets you automate the browser from a terminal.

Ardia is free and open source under GPL-3.0. It first shipped on ${FIRST_RELEASE}. It’s available on Mac, Windows, Linux, iPhone, iPad and Android.`;

export const FACTS: { term: string; value: string; href?: string }[] = [
  { term: "Name", value: "Ardia" },
  { term: "What", value: "A free, open-source browser with a collapsible sidebar" },
  { term: "Engine", value: "Chromium, with Helium’s privacy patches and built-in uBlock Origin" },
  { term: "Platforms", value: `macOS (${MIN_MACOS}+, Apple Silicon), Windows 10/11 (x64 & Arm64), Linux (x86-64), iOS (TestFlight), Android (APK)` },
  { term: "AI & Agents", value: "The desktop browser has no built-in AI. The optional CLI works with Claude Code and Codex." },
  { term: "Sync", value: "End-to-end encrypted through your own iCloud Drive or local folder" },
  { term: "Price", value: "Free" },
  { term: "License", value: "GPL-3.0 (Ardia’s own code: Apache-2.0)" },
  { term: "First release", value: FIRST_RELEASE },
  { term: "Made by", value: MAKER },
  { term: "Website", value: SITE, href: `https://${SITE}` },
  { term: "Source", value: REPO.replace("https://", ""), href: REPO },
  { term: "Community", value: "Discord", href: DISCORD },
];

export const COLOURS: { name: string; hex: string; use: string }[] = [
  { name: "Solstice", hex: "#EEC15E", use: "The winter sun." },
  { name: "Glacier", hex: "#A8C8E2", use: "The snow-covered ridge." },
  { name: "Spruce", hex: "#163846", use: "The ridge in the foreground." },
  { name: "Frost", hex: "#F2F6FA", use: "The winter icon plate." },
  { name: "Paper", hex: "#F1ECE2", use: "The site’s warm background." },
  { name: "Ink", hex: "#0F1823", use: "Primary ink." },
];

export const FONTS = [
  {
    name: "Allo",
    by: "Josh Puckett",
    use: "Headlines and body text.",
    href: "https://allo.joshpuckett.me",
    family: "var(--poster)",
  },
  {
    name: "Martian Mono",
    by: "Evil Martians",
    use: "Inline commands and code snippets.",
    href: "https://github.com/evilmartians/mono",
    family: "var(--mono)",
  },
];

export type Format = "svg" | "png";
export interface Logo {
  id: string;
  title: string;
  use: string;
  ground: "light" | "night";
  formats: Format[];
}

export const LOGOS: Logo[] = [
  { id: "app-icon", title: "App icon", use: "The winter glass tile as it appears in the Dock.", ground: "light", formats: ["svg", "png"] },
  { id: "mark-painted", title: "Winter mark", use: "The sun and ridges without the app icon background.", ground: "light", formats: ["png"] },
  { id: "mark-colour", title: "Flat mark", use: "Three flat colors, for small sizes and print.", ground: "light", formats: ["svg", "png"] },
  { id: "mark-black", title: "One color, black", use: "On light backgrounds.", ground: "light", formats: ["svg", "png"] },
  { id: "mark-white", title: "One color, white", use: "On dark backgrounds and photos.", ground: "night", formats: ["svg", "png"] },
];

export const SHOTS: { id: string; title: string }[] = [
  { id: "window", title: "The window" },
  { id: "split", title: "Split view" },
  { id: "tab-group", title: "Tab groups" },
  { id: "pip", title: "The mini player" },
  { id: "address-sidebar", title: "Address bar in the sidebar" },
  { id: "little-ardia", title: "Little Ardia" },
  { id: "extensions", title: "Chrome Web Store" },
  { id: "privacy", title: "Privacy settings" },
];

export const colour = (name: string) => COLOURS.find((c) => c.name === name)!.hex;

export const logoFile = (id: string, format: Format) => `ardia-${id}.${format}`;
export const shotFile = (id: string) => `ardia-screenshot-${id}.jpg`;
export const ZIP_NAME = "ardia-press-kit.zip";

export const megabytes = (bytes: number) => `${Math.max(1, Math.round(bytes / 1e6))} MB`;
