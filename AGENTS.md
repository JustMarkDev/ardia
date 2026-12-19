# AGENTS.md

Ardia is a macOS, windows, linux, ios, android browser (GPUI/Rust desktop app in `crates/`, ArdiaCore Chromium framework in `engine/`, native iPhone app in `apps/iphone/`, native Android app in `apps/android/`, shared cores in `packages/`).

This file holds universal rules and pointers. Read the domain guide in `.agents/guides/` or the nearest nested `AGENTS.md` before working in that area.

## Knowledge & Anti-Scatter Rule

- **Everything that helps any contributor or agent belongs in this repo**, never in private scratch files or local agent memory:
  - Ardia-specific maintainer workflows -> `.agents/skills/<name>/SKILL.md` (`.claude/skills` symlinks here so every agent harness shares one copy). It holds only Ardia-specific skills (`release`, `stats`, `optimize-ci`, `ardia-design-system`) so a repo skill never overrides a contributor's personal one; personal workflow skills and generic design, motion, or language skills belong in each contributor's own user skills directory.
  - Engineering rules & gotchas -> `.agents/guides/` (or the nearest subsystem `AGENTS.md` / `README.md`).
  - Local machine memory holds *only* personal hostnames, credentials, and individual preferences.
- **Local multi-agent guards are opt-in.** `scripts/agent/guard-git`, `scripts/agent/guard-kill`, and the pre-push hook do nothing until a clone opts in with `scripts/agent/guard-launch --enable` (or `git config --global ardia.agentGuards true` for every clone); `--disable` opts out. They are off by default for contributors.
- **The system heals itself.** When something goes wrong (a shipped bug, a flaky test, a build collision, a misleading doc, or a review catch), fix the root cause in the code, script, guard, or guide in the same PR so the next person cannot hit it. Never paper over failures or skip/retry flakes — drive time from an injected clock and prove fixes under parallel load.
- **Fix discrepancies without being asked.** When you notice an outdated workflow, script, or doc, or a wasteful discrepancy, fix it on your own judgment in the current PR or a new PR to `main`. Stop for the user only on genuine product, safety, or anti-abuse decisions, and re-raise any unanswered decision on every later turn or tick until it is settled.

## Hard Rules

- **Follow the user's explicit constraints; never require local builds before pushing or opening a PR.** Explicit instructions from the person driving the session always override workflow defaults here. Local builds, Rust/Xcode checks (`scripts/gpui-checks.sh`), and running the app locally are optional before pushing or opening a PR — CI runs the full check suite on PRs. Never spin up a full local app build or refuse to push/open a PR when the user asks to skip local builds or does not have the full local toolchain (e.g. Xcode or Rust).
- **Stay on the user's chosen provider and harness.** Keep repo guidance provider-agnostic. Never spawn cross-provider subagents unless the user explicitly asks for a specific provider or model.
- **No comments in code.** Never write comments (`//`, `/* */`, `#`, `<!-- -->`, doc comments) in any source, script, or config file. Name things so code reads itself and put the "why" in the commit message. Only tool-read directives stay: shebangs, license headers, compiler/linter/type directives (`@ts-expect-error`, `eslint-disable`, `#pragma`, `swiftlint:`, `# noqa`), and a script's `--help` header. Enforced by `node apps/browser/src/conventions.test.mjs`.
- **Engine builds are CI-first.** All six desktop engine platforms (`mac-arm64`, `mac-x64`, `linux-x64`, `linux-arm64`, `win-x64`, `win-arm64`) build, seed, package, and publish on Blacksmith Engine CI (`.github/workflows/engine-ci.yml`, `.github/workflows/engine-seed.yml`). Local `~/chromium-build` checkouts are not required (local GPUI builds fetch prebuilt engines automatically). When a fix belongs in `engine/`, make it in-branch rather than hacking around it in UI code, verify patch series with `scripts/engine/series-zero-fuzz.py --platform all`, and validate via Engine CI (`/engine` on PRs or push to `main`).
- **Never steal focus or touch user data.** Launch test builds only as hidden instances (`open -g -n --env ARDIA_BACKGROUND=1 --env ARDIA_DATA_DIR=<short scratch dir under ~> ...`); only behavior that needs Ardia active or a key-window change (auto-PiP on deactivation), or a native surface background mode suppresses (`NSMenu` menus, alerts, open and save panels), is filmed from a visible scratch copy under `scripts/agent/locked pointer` on an unlocked test Mac nobody is using (`.agents/guides/verification.md`). Never touch live profiles, keychain, sync folders, the general pasteboard, `~/Downloads`, `~/Documents`, or `~/Desktop`, and never click system permission dialogs. Scrub `Chromium/Singleton*` and `Chromium/ardia-profile-owner` and disable sync before launching on any copied profile.
- **AI only through the plugin.** The base browser contains and runs zero AI code. AI ships as an opt-in first-party plugin using public extension points only. Phone exceptions (Browse for Me, Pinch to Summarize) are documented in `apps/iphone/AGENTS.md`.
- **Keep the CLI backwards compatible.** Preserve existing `ardia` commands and control-socket wire contracts with aliases or fallbacks. Publish nightly CLI builds under `@nightly` so stable users keep working. Errors must distinguish Ardia not running, `cliControl` being off, and a protocol or version mismatch, and tell users how to fix each.
- **No attribution lines.** Commit messages and PR descriptions carry no `Co-Authored-By: <agent>`, `Generated with ...`, or session-link lines.
- **No unrequested releases or public deploys.** Never cut/publish a release, deploy outside CI, or post publicly unless explicitly asked. Scheduled/background jobs stop at an open PR for review.

## Standard for Every Change

Every change must look right, run faster, fail gracefully, and pipe cleanly.

- **Move fast, be proactive, & work in parallel.** Don't break work into artificial phases or ask for permission on every step once the direction is clear: when a fix, guard, check, or ops/tooling improvement clearly helps in the long run (within Hard Rules), discern it, build it, and verify it directly. Run independent checks, builds, and subagents in parallel; only timing measurements run sequentially and interleaved with their control.
- **Goals run until met.** A target ("until 10/10", "until green") continues iterating (fix -> measure -> re-check) until reached or blocked on a user decision. In perf loops, merge only changes that beat run-to-run variance on-device with zero regressions.
- **Keep desktop behavior in sync.** Check every fix and new capability on macOS, Linux, and Windows. Fix the bug on every affected OS. Add each capability where missing and consolidate existing versions into one shared core with thin platform adapters. Confine `#[cfg(target_os = ...)]` to adapter modules. Keep OS branches out of shared state and UI code. No duplicated logic or silent no-ops.
- **Every bug gets three questions.** Explain in the PR why it happened, why tests, checks, and review missed it, and where else it occurs. Search the entire repo for the same bug class and reproduce each sibling. Fix all siblings on the affected code path in this PR and file a separate issue for each sibling outside it.
- **Prevent the whole bug class.** With every fix, add or tighten a deterministic check in the same PR that rejects the pattern wherever it recurs. Use an ast-grep rule in `tools/lint-rules/`, `scripts/gpui-invariants.test.mjs`, `apps/browser/src/conventions.test.mjs`, `apps/browser/src/boundaries.test.mjs`, `counted::guard`, or a crate-wide structural or contract test. Checker baselines only shrink. Remove obsolete exceptions.
- **Reviews shrink PRs, never grow them.** Default normal PRs (`<=300 LOC`) straight to Greptile (+ CodeRabbit) after local tests and fail-on-revert proof (when applicable and local verification is available; otherwise open the PR and let CI check it); do not run score-only `sol-loop`. Large or risky PRs (`>300 LOC`, or touching `screen_share`, `plugins`, `window`, `engine`, races, lifetimes, crashes, security, migrations, or sync) may run one single read-only prose review before opening the PR (concrete bugs only, no numeric score or loop). Any review round (prose audit, CodeRabbit, Greptile, human) fixes regressions in the intended change and nothing else: hardening for other paths, platforms, or rare states, and siblings outside the code path, go to follow-up issues. Cap PR review loops at 5 rounds (stop early once approved or only nits remain; anything still open after round 5 goes to the owner). If a PR grows past ~3× its first reviewed diff, stop and simplify or split it before another round.
- **Dia parity with numbers.** Match Dia's UI and UX (`spec/dia-parity.md`, `spec/dia-spec.md`) with Arc's sidebar layout; verify against captures in the same crop and state across layouts and modes (vertical/horizontal tabs, docked/floating sidebar, minimalism, light/dark, nested groups). High-frequency interactions stay instant and snappy with zero bounce or overshoot; rare large transitions may use soft springs and glass.
- **Verify on the real path when you can.** When the toolchain and compute are available and the user wants local verification, start fixes from a failing real-path test or real-input reproduction (`cua-driver` or `ARDIA_TEST_INPUT=1` control socket) and confirm it fails with the fix reverted; otherwise local verification is optional: push and let CI verify.
- **Attach video before human review.** For any behavior change the user can notice (UI, visual, layout, motion, focus, keyboard, mouse, gesture, PiP, popovers, dialogs, menus, window/tab/profile/settings/navigation behavior), attach a real before/after video to the PR before asking the owner or any other human to verify, review, or land it. Record in hidden instances with `verify-ui` and check with `screen-recording-analysis` (a visible scratch copy only when Ardia must be active or for a native menu, alert or panel). Use `gh pr create --attach` or `gh pr edit --attach` (GitHub `user-attachments`, never `media/*` branches or `visual-proof-waived`). Screenshots and test-output proof cards can supplement video and stand alone only for internal changes (CI workflows, test-only flakes, build tooling, docs, dead-code refactors). Without the toolchain, push and open the PR with the video marked outstanding. Never land without it (`.agents/guides/git-and-prs.md`).
- **Match local checks to the change.**
  - Rust (`crates/`): `scripts/gpui-checks.sh --touched fmt lint clippy test` (via `scripts/agent/run`); also run `--ci --runner ubuntu` when touching `cfg(not(macos))` paths.
  - Shared packages (`packages/`): `node apps/browser/src/conventions.test.mjs`, package tests, and `tsrs` typecheck.
  - Phone (`apps/iphone`, `apps/android`, `packages/phone`): build full iOS/Android app targets for native Swift/Kotlin changes; keep iPhone and Android at feature parity (`apps/iphone/AGENTS.md`, `apps/android/README.md`).
  - Security & telemetry: add boundary rows in `apps/browser/src/boundaries.json` for untrusted inputs, and add consent-gated counts/timings/error events (`crates/ardia-telemetry`) with zero URLs, titles, or free text.
- **Issues first, clean git hygiene, manual merge on green gate.** Every PR closes an issue (`Closes #N`). Use a git worktree (`scripts/agent/worktree-setup <dir>`) for isolated PRs, keep per-agent `CARGO_TARGET_DIR` inside `target/<name>`, stage only your own hunks, never pipe `git push` through `tail`/`head`, avoid polling GitHub (use `scripts/agent/land --watch <pr>`), label `land` only when completely ready, and merge by hand (`gh pr merge <pr> --squash`) once the Land gate is green.
- **Human UI sign-off.** PRs that add or move visible desktop UI chrome or Settings controls require `ui-approved` regardless of `bug` labels or external PR scope. Run `node .github/land/ui-surface.cjs --diff origin/main...HEAD` before taking over or landing UI PRs. After reviewing before/after visual proof, any human contributor or maintainer driving the session can approve the change. They can add `ui-approved` or explicitly ask their agent in chat to add it. Agents must never add it on their own. If neither has label access, ask a maintainer who does.

## Guides & Skills Map

Load the relevant guide or skill on demand before starting work in that area:

| Area | Read this |
| --- | --- |
| Architecture, stack, ArdiaCore map, UX decisions | `.agents/guides/architecture.md` |
| GPUI checks, rendering/color/shadows, AX tree, test traps, lldb | `.agents/guides/gpui.md` |
| Chromium Engine CI, seeds, patch series, publishing, prebuilt tables | `.agents/guides/engine.md` |
| Hidden instances, `cua-driver`, filming, frame analysis, glass parity, launch vars (optional local verification) | `.agents/guides/verification.md` |
| Multi-OS test lab on Apple Silicon Macs (macOS arm64/x86_64, Tart Linux X11/Wayland, Windows 11 ARM64 VM) | `.agents/guides/test-lab.md` |
| Worktrees, opt-in push guard, stacked PRs, PR media, landing, second-opinion reviews | `.agents/guides/git-and-prs.md` |
| Nightly/stable releases, perf gate, site deploys, symbolication | `.agents/guides/releasing.md` |
| Native iPhone app (SwiftUI + Rust core via UniFFI): layout, build, decisions, gaps | `apps/iphone/AGENTS.md` |
| Native Android app (Compose + Rust core via UniFFI): layout, build, architecture | `apps/android/README.md` |
| Ardia maintainer skills (`release`, `stats`, `optimize-ci`, `ardia-design-system`) | `.agents/skills/<name>/SKILL.md` |
| Personal workflow and generic design, motion, or language skills | Each contributor's own user skills directory, never this repo (repo rules win on any conflict) |
| CLI & native GUI skills (`ardia`, `cua-driver`) | Installed/updated via `ardia skills install --auto` |

## Repo Map

- `crates/`: GPUI desktop app (`ardia-app`, `ardia-ui`, `ardia-state`, `ardia-theme`, `ardia-telemetry`, `ardia-profile`, `ardia-engine`, `ardia-shell`); `third_party/gpui/` vendored GPUI fork.
- `engine/`: ArdiaCore (`engine/chromium` `//chrome/browser/ardia`, `engine/ardiacore` `//ardia/core`, `engine/ardiacore-linux`, `engine/patches`).
- `spec/`: cross-cutting product specs (`dia-parity.md`, `dia-spec.md`, `privacy.md`, `config.md`, `control-socket.md`, `automation.md`, `cli.md`, `feedback.md`, `omnibox-ux.md`, `peek-motion.md`, `plugins-v3.md`, `onboarding-redesign.md`, `engine/`, `known-issues/`, `research/`).
- `assets/brand/`: Ardia brand marks and icon build scripts.
- `apps/iphone/`, `apps/android/`, `packages/phone/`: native SwiftUI iPhone app, native Compose Android app, and shared Android/mobile native assets.
- `apps/browser/` (conventions, boundaries, official-plugins pin), `packages/{ardiacore,core,core-rs,import,sync}`: shared cores, sync, and engine helper scripts.
- `apps/site/` (`ardia.dev`, with release notes in `src/content/release-notes/`), `apps/docs/` (`ardia.dev/docs`), `apps/dashboard/`, `apps/videos/`, `infra/`, `extras/`, `scripts/`, `patches/`, `version.env`.
