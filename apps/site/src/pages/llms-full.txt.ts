import type { APIRoute } from "astro";
import { agentBenchSummary, compareAgainst } from "../data/benchCompare";
import { computerUse } from "../data/computerUse";
import { FAQ } from "../data/faq";
import { FACTS, LONG } from "../data/press";
import {
  ANDROID_APK,
  ANDROID_VERSION,
  DISCORD,
  DMG,
  DMG_SIZE,
  LINUX_TARBALL,
  LINUX_VERSION,
  MIN_MACOS,
  REPO,
  TESTFLIGHT,
  VERSION,
  WINDOWS_SETUP,
} from "../data/release";
import { releases } from "../data/releaseNotes";
import { homeUrl } from "../data/site";

export const GET: APIRoute = async ({ site }) => {
  const home = homeUrl(site);
  const url = (path: string) => new URL(path, home).href;
  const vsDia = compareAgainst("dia");
  const vsHelium = compareAgainst("helium");
  const vsChrome = compareAgainst("chrome");
  const agent = agentBenchSummary();
  const recent = (await releases()).filter((r) => !r.nightly).slice(0, 8);

  const lines = [
    "# Ardia — Complete Reference for LLMs and Agents",
    "",
    `Canonical URL: ${home}`,
    `Current stable version: ${VERSION}`,
    "",
    "## Overview",
    LONG,
    "",
    "## Product Facts",
    ...FACTS.map((f) => `- **${f.term}:** ${f.href ? `${f.value} (${f.href})` : f.value}`),
    "",
    "## Platforms & Installation",
    `- **macOS (${MIN_MACOS}+, Apple Silicon, notarized by Apple):**`,
    `  - Direct DMG (${DMG_SIZE}): ${DMG}`,
    "  - Homebrew stable: `brew install ardia-browser/tap/ardia`",
    "  - Homebrew nightly: `brew install ardia-browser/tap/ardia@nightly`",
    `- **Windows (Windows 10 & 11, per-user self-updating installer):**`,
    `  - Windows x64: ${WINDOWS_SETUP.x64}`,
    `  - Windows Arm64: ${WINDOWS_SETUP.arm64}`,
    `- **Linux (x86-64, Wayland and X11):**`,
    `  - Tarball (v${LINUX_VERSION}): ${LINUX_TARBALL}`,
    "  - Install command after unpacking: `sudo ardia/install.sh`",
    `- **iPhone & iPad (TestFlight, syncs with desktop, on-device Browse for Me & Talk to Me):** ${TESTFLIGHT}`,
    `- **Android (signed APK, direct from GitHub):** v${ANDROID_VERSION} — ${ANDROID_APK}`,
    `- **All Downloads:** ${url("downloads/")}`,
    "",
    "## Moving from Arc (One-Click Importer)",
    "Arc stops opening on December 22, 2026 (Arc Search lost sign-in and sync on November 23, 2026). Ardia imports directly via `Ardia > Import from Another Browser... > Arc`:",
    "- **Spaces -> Profiles:** First selected space fills the current profile; each additional space becomes its own profile keeping its name, icon, color and gradient theme.",
    "- **Pinned tabs -> Pinned rows** with original custom titles.",
    "- **Pinned folders -> Pinned groups** with full folder nesting preserved.",
    "- **Favorites -> Top sidebar tiles.**",
    "- **Split views -> Multi-pane splits** (up to 3 panes side by side or stacked).",
    "- **Open tabs -> Imported group** (deduplicated against open tabs).",
    "- **Bookmarks, history, saved passwords, cookies -> First profile** (unlocked once via macOS Keychain so you stay signed in).",
    "- **Air Traffic Control -> Link routing rules** in Arc's exact order, routing links to matching profiles or Little Ardia.",
    "- **Archived tabs -> Recently Cleaned** (newest 100 kept for a week).",
    "- **Extensions -> Post-import checklist** for instant reinstall from the Chrome Web Store.",
    `- Full migration hub: ${url("arc/")}`,
    `- Step-by-step migration guide: ${url("guides/import-from-arc/")}`,
    "",
    "## Ardia CLI (`ardia browse` and `ardia computer`)",
    "Ardia ships zero built-in AI. Instead, install the official Command Line plugin inside Ardia (`Settings > Plugins > Command Line`) to put `ardia` on your PATH and drive Ardia from Claude Code, Codex, or any shell agent:",
    "- `ardia browse`: Full Chrome DevTools Protocol automation over your live tabs and real logins — navigation, DOM reading, clicks, typing, file uploads, downloads, console deltas, network inspection, and off-screen background tabs.",
    "- `ardia computer`: Native macOS computer-use automation for desktop apps alongside the browser.",
    "- Command Line installs skills for detected agents, skipping custom folders and skills you removed. Check `ardia skills status` or run `ardia skills install --auto` after adding an agent.",
    "- Prefer `ardia browse script --close` for complex tasks. Use `withTabs` to compare pages and return only the fields you need.",
    "- **Local-only security:** Runs over a mode `0600` local UNIX control socket (`ArdiaControl.sock`) with macOS code-signature verification and an interactive doorbell prompt for third-party programs. Loopback-only, Fetch-Metadata-guarded, zero cloud proxy.",
    `- Full CLI page: ${url("cli/")}`,
    `- Source & docs: https://github.com/ardia-browser/plugins/blob/main/plugins/cli/docs/cli.md`,
    "",
    `## Browser Agent Token Benchmarks (${computerUse.dates}, ${computerUse.runs} runs, ${computerUse.taskCount} tasks)`,
    `Eight real local web apps (${computerUse.tasks.join(", ")}), same prompt for every contender, graded by server-side checkers. Lower tokens is better:`,
    ...agent.map(
      (a) => `- **${a.agent}:** Ardia **${a.ardia}** (all runs passed) vs Aside ${a.aside} vs OpenCode Browse ${a.opencode}`,
    ),
    `- Benchmark harness: ${computerUse.source}`,
    "",
    `## Mac Browser Benchmarks (${vsDia.date}, ${vsDia.machine})`,
    `Browsers tested: ${vsDia.ardiaVersion}, ${vsDia.rivalVersion}, ${vsHelium.rivalVersion}, ${vsChrome.rivalVersion}. Interleaved cold runs, medians of repeated runs.`,
    "",
    "### Ardia vs Dia (Head-to-Head)",
    "| Metric | Ardia | Dia | Result |",
    "| --- | ---: | ---: | --- |",
    ...vsDia.rows.map((r) => `| ${r.label} | ${r.ardiaText} | ${r.rivalText} | ${r.deltaText} |`),
    "",
    "### Ardia vs Helium (Head-to-Head)",
    "| Metric | Ardia | Helium | Result |",
    "| --- | ---: | ---: | --- |",
    ...vsHelium.rows.map((r) => `| ${r.label} | ${r.ardiaText} | ${r.rivalText} | ${r.deltaText} |`),
    "",
    `- Full interactive benchmarks: ${url("benchmarks/")}`,
    `- Raw JSON dataset: ${REPO.replace("https://github.com/", "https://raw.githubusercontent.com/")}/main/apps/site/src/data/bench.json`,
    "",
    "## Frequently Asked Questions",
    ...FAQ.flatMap((q) => [`### ${q.question}`, q.answer, ""]),
    "## Recent Stable Releases",
    ...recent.map((r) => `- **v${r.version}** (${r.date.toISOString().slice(0, 10)}): ${r.headline} — ${url(`release-notes/${r.version}/`)}`),
    "",
    "## Links",
    `- Website: ${home}`,
    `- GitHub: ${REPO}`,
    `- Discord: ${DISCORD}`,
  ];

  return new Response(`${lines.join("\n")}\n`, {
    headers: { "Content-Type": "text/plain; charset=utf-8" },
  });
};
