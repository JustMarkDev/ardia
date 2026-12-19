# Contributing to Ardia

Ardia is a macOS browser with Dia's polish and Arc's sidebar, running on Chrome's own framework (Chromium 157). Two
people run it, with a lot of help from coding agents, and ship nightlies most days. We take bug fixes and features
from anyone. This page is the rules, and what the owner keeps asking for in review, written down so you don't have to
learn it there.

## Who can send what

We are short of review time, not of ideas or code. Reviewing a pull request takes longer than writing one, so how
much you can have open at once depends on who you are.

| You are | You can send | Limits |
| --- | --- | --- |
| Anyone | Bug reports, feature requests, bug fixes and features | 3 claimed issues and 3 open PRs; CI waits for a maintainer |
| On the vouched list, `.github/VOUCHED.td` | The same | None; CI runs by itself |
| The team, `.github/TEAM.td` | Anything | None |

A crash, a regression, and something that shipped and behaves wrong are bugs. A new setting, a new shortcut, a
restyle, a new platform, and a Dia feature Ardia doesn't have yet are features. Both start as an issue: use the bug
report or feature request form. If you only have a rough idea and want to talk it through first, post it in
[Ideas](https://github.com/ardia-browser/ardia/discussions/categories/ideas).

The best help often isn't a pull request:

- **Duplicates.** Comment on the issue or pull request with a link to the original.
- **Fixed bugs.** If an open issue no longer happens on the latest nightly, say so and give the version.
- **A pull request that already covers your bug.** Test it and comment with what you saw. That beats a second one.

Nothing is closed for breaking a rule on this page. The pull request gets a label and waits. A pull request that
follows every rule can still wait or be declined: we don't owe a review or a merge. These rules apply to pull
requests opened from 14 November 2026; earlier ones are looked at one by one.

## What we will and won't take

Ardia copies Dia's look and behaviour on purpose, and uses Arc's layout for the sidebar. A change that makes it
behave more like Dia is almost always welcome. A change that restyles it to taste is not, unless the owner asked.

Out of scope:

- **AI features in the base browser.** AI ships only as a first-party Plugins v3 plugin (#2462, #2463), off
  until the user enables it. Dia's AI rows in `spec/dia-parity.md` stay ⏸ until the plugin ships them.
- **Accounts or sign-in of our own.** Sync goes through the user's iCloud Drive and nothing else.
- **Telemetry that carries browsing data.** Crash reports are opt-in and never include sites or searches.

`spec/dia-parity.md` is the checklist of what's done and what isn't. If you want something to do, pick from there,
open or claim its issue, and update its row in the same PR.

## Getting it running

### Preview a Rust desktop view

Run `scripts/ui-preview.mjs --watch` from the checkout with Node 24 and the pinned Rust toolchain.
It opens the real GPUI onboarding view on an in-memory host. It needs the usual native GPUI build
dependencies (Xcode or Command Line Tools on macOS, X11 and Vulkan on Linux). It skips Chromium,
the app bundle and browser profiles.

```sh
scripts/ui-preview.mjs --watch layout fresh
scripts/ui-preview.mjs --watch browser
scripts/ui-preview.mjs --watch components
scripts/ui-preview.mjs settings
scripts/ui-preview.mjs --watch popovers
scripts/ui-preview.mjs --watch ntp ask
```

`ntp` opens the New Tab page with one of its cards showing: `ask` (Help fix Ardia?), `check-in`
or `postcard` (release notes). The ask never shows beside the other two, so each is its own preview.

Open Design System at `ardia://design-system` in Ardia Dev or use the `components` preview above.
Open `ardia://design-system#foundations` for Typography. The old `#tokens` link opens it too.
The eight Foundations sections are Typography, Colors, Spacing & Layout, Shape, Elevation,
Materials, Motion and Iconography. Try `#shape`, `#spacing-layout` and `#iconography`.
The previous radius, borders, spacing, layout and glyphs links still work.

See Patterns → Settings for grouped controls. Use `list::group_header`, `list::group` and
`list::Row` together so labels, dividers and headings stay aligned. Routine actions use
the default `PushButton`. Use `.says()` for search-only context and `.explains()` for
consequences or instructions that need to be visible. Route nested groups through
`Preferences::for_row` so navigation and search reveal the same rows.

Use `TextRole::Body.apply(div())` or another role from `primitives::tokens::typography`
to set size, line height and weight together. Use `border::DIVIDER`, `border::FIELD` and
`border::FOCUS` for separators, fields and focus rings. Use the Spacing & Layout width picker to see
columns wrap in smaller containers. Motion plays the shared easing curves once and supports
manual scrubbing with Reduce Motion enabled. Use `p.panel_text.supporting` for secondary
labels on neutral panels. Link and destructive buttons use the corresponding panel text
colors so adjusting their contrast leaves the accent and destructive fills alone. Color pair
ratios include alpha compositing over the preview canvas. Check glass separately against
real backdrops.

Components covers Buttons, Icon Buttons, Inputs, Selection Controls, Menus, Lists, Overlays,
Feedback and Badges & Keycaps. Patterns covers Sidebar, Site Controls, Toolbar, Settings and
Onboarding. Patterns compose the same production renderers with local example data. Use
`#sidebar` to review the selected-tab pill and hover cards, `#toolbar` for floating navigation
and `#site` for the interactive site popover. Expand individual controls there for edge cases.

On macOS, `scripts/ui-preview.mjs popovers` builds only the Swift panel sources and opens Site Controls and Downloads side by side with sample data. Toggle Liquid Glass to compare the system material with the solid fill. The Camera, Pause, Clear and Reset controls change preview data only. Use the browser for end-to-end action and anchor checks.

Keep actions, settings, form rows, onboarding choices and selection tiles on stable surfaces.
Use glass for floating navigation, popovers and transient overlays. Group related navigation
controls in one capsule. Keep tint experiments and merging diagnostics in the separate
`ardia://design-system#glass-playground` development view.

Use `PushButton` for actions, including `ButtonKind::Link` for inline links. Use a 24 pt chip for
compact toolbar actions and a 28 pt prompt for decisions in a popover. Use `Segmented` for
section navigation and `Select` for anchored choices. Use `KeyCap` for a shortcut chord and
`flow_buttons` for the 36 pt navigation actions in a setup flow. Only add a variant when a browser surface needs a distinct interaction
or layout. Keep disabled, selected and mixed states on the same control.

Shape uses five fixed radii (4, 8, 10, 12 and 16 pt), square edges and height-derived pills.
Choose a component role such as `radius::field()` or `radius::tile()` when styling a control.
Derive nested corners with `concentric(outer, inset)` and use `capsule(height)` for a full pill.
Colors starts with 12 semantic swatches and contrast examples. Expand Show all roles to
inspect the complete inventory. The light and dark neutral scales in `ardia-theme` supply
shared default values. Preserve role names that themes or contrast settings override separately.

Use `.loading(true)` on `PushButton`, `PillButton` and `IconButton` while a request is
in flight. The same button keeps its label and geometry, exposes a busy state and blocks
activation. Set `.disabled(...)` separately for any condition that remains after loading.
Use `progress_bar` for determinate progress and `spinner` for indeterminate work.

### Migrating a desktop surface

1. Choose an existing control in `ardia://design-system`. Compose its behavior in the
   feature. A new control belongs in `primitives/controls` with a working gallery example.
   The invariant suite scans public `RenderOnce` primitives, control functions returning
   elements, named variants and theme roles. It also checks indirect examples and excludes
   the nonvisual sheet focus wrapper. Review app-specific compositions in their own context.
2. Run `scripts/lint-patterns.sh --test crates/ardia-ui/src` and
   `node --test scripts/gpui-invariants.test.mjs`. Pattern lint rejects new raw colors,
   corner radii, arbitrary type measurements and styled clickable div chains in feature code.
   Existing findings remain warnings until migrated. Local comparisons use the merge base
   with `origin/main` (or `HEAD` when the remote is absent) and include untracked files.
   CI checks against the PR base. Set `ARDIA_DESIGN_BASE` to an explicit base for a stack.
3. Record the same interaction before and after migration in a hidden scratch instance.
   Include keyboard focus, disabled and loading states where applicable. Check light and
   dark appearances, contrast and reduced motion. Attach video to the PR before landing.
   The Land gate checks for visual evidence. Reviewers verify that it covers the change.

The gallery uses local example state. Select menus open over their triggers. The two raw
glass experiments are developer diagnostics at `ardia://design-system#glass-playground`.
High contrast and systems without native glass use Classic. Normal release builds exclude the page.

When adding a new control or visual variant, add a live example in
`crates/ardia-ui/src/pages/components/`. Use the production renderer and its own metrics.
The GPUI invariants check references to control variants and color roles. The browser interaction
test exercises each section and checks that the examples leave the real tab and settings alone.

Use `--help` for onboarding steps. An optional source such as `arc` applies the usual preset, which
can skip questions. Use `fresh` to see the full set. Omit `--watch` for one launch.

The first build prepares the cache. Keep the same checkout, `CARGO_TARGET_DIR` and compiler flags.
With `--watch`, saving a Rust file in `crates/ardia-ui` or `crates/ardia-theme` starts an incremental
build. A successful build restarts the preview at the requested step and source. In-window edits
reset on restart. A failed build leaves the previous window running. Ctrl-C stops the watcher.

This preview is for layout and interaction work. Use the full app for page content, plugins,
system integrations, persistence and performance measurements.

### Full app

You need an Apple Silicon Mac on macOS 14 or later, Xcode, CocoaPods, Node and pnpm 12.

```sh
pnpm install
pnpm pods
pnpm dev      # Metro, leave it running
pnpm macos    # builds the Debug app and opens it
```

You don't need to build Chromium. When there's no Chromium tree at `~/chromium-build`, the app's build downloads the
prebuilt engine that matches your checkout's `engine/` folder
(`packages/ardiacore/scripts/fetch-engine.sh`). That only works while `engine/` is unchanged from a commit on `main`.
If you change the engine you need your own Chromium build: `spec/engine/build.md` has the whole thing, and a first
build takes about five hours.

`pnpm macos` runs the app on its own data folder, `~/Library/Application Support/Ardia Dev`, so it never touches the
Ardia you browse with. Keep it that way. A Debug build refuses to start without `ARDIA_DATA_DIR`, and every test
instance should get a throwaway one. To run a build without it popping up over your work:

```sh
open -g -n --env ARDIA_BACKGROUND=1 --env ARDIA_DATA_DIR=/tmp/ardia-test \
  --env ARDIA_REMOTE_DEBUGGING_PORT=9333 apps/browser/build/Build/Products/Debug/Ardia.app
```

A JS-only change doesn't need a rebuild. Metro reloads it, though relaunch the instance before you judge the result.

Where things live:

| Path | What |
| --- | --- |
| `crates/` | The GPUI desktop app |
| `apps/browser` | Repo conventions, security boundary table, and official plugins pin |
| `packages/ardiacore` | Prebuilt engine index, fetch/strip scripts, and engine fixtures |
| `packages/core` | Omnibox parsing and suggestions, pure TypeScript with tests |
| `packages/core-rs`, `packages/sync` | Shared Rust cores, iCloud sync |
| `engine/` | Our patches to Chromium and our Chrome-side code |
| `apps/site` | ardia.dev (Astro) |
| `infra/<service>` | Deploy setups, one folder per service |

`.agents/guides/architecture.md` explains the architecture in depth. It's written for agents and is just as useful to people.

## What a good change looks like

### It matches Dia, measured

"Looks close" isn't a match. Compare against a Dia capture of the same state with the same crop, and give the
numbers: sizes, spacing, colours, and for motion, timing in frames. Record both browsers and step through at 30 fps.
A bug fixed at 24 fps has come back more than once because the glitch lived between frames. `spec/dia-spec.md` holds
the values already measured from Dia.

Parity covers behaviour too. Most bugs the owner reports are UX that any browser user expects without thinking:

- Dismissing something never pauses playback, opens a window, or drags you to another tab. Closing the mini player
  must not bring the browser forward.
- Going back to the source ends the temporary view. Open the tab whose video is in picture-in-picture and PiP stops.
- Clicking outside a popover or a focused field closes it.
- Nothing reopens right after you close it.
- Actions follow the active profile and the last active window. A link from another app opens in the profile you were
  just using, and ⌘⇧T reopens this profile's tab, not the other one's.
- Hover never moves anything.
- Motion animates. Sidebars slide, the toolbar eases away, the command bar grows out of the URL field. Nothing snaps
  into place or flickers, traffic lights included.
- Shortcuts match Chrome and Dia, in every focus. On a trackpad ⌘-scroll scrolls; with a mouse it zooms. That one
  has regressed twice.
- Check every layout you touched: address bar in the sidebar, address bar on top, horizontal tabs. Several bugs only
  showed up in one of them.

### It lets Chrome do the work

Ardia is real Chromium. Before writing our own version of something, check whether Chrome already does it and we're
getting in the way. "Shouldn't Chrome's default behaviour just work here?" is the first question the owner asks about
a bug, and the answer is often yes. When a fix needs a hook in Chrome's code, keep it the smallest hook that works.

### It's simple

A bug that happens sometimes usually means two pieces of code disagree about who owns the state. Pressing F to leave
full screen once put the video into PiP, flickered PiP, or worked, depending on timing. The fix there was deleting a
layer, not adding a guard. Prefer the change that removes code. Reject complexity out of proportion to the gain: a
900-line change to save 2 ms doesn't go in.

### It's fast, and stays fast

Performance is judged against the previous stable release: same or better, measured interleaved on a quiet machine
(`scripts/benchmarks/perf/README.md`). Every cache, prefetch or cut request ships with a staleness test. Create something, reload,
and it's there. Delete it, and it's gone. Fewer requests isn't a goal by itself, and a metric that hasn't been shown
to follow real wall-clock time doesn't count as proof.

## Code style

- **No comments.** Not in source, scripts or config. Name things so the code says what it does, and put the why in
  the commit message. Tool directives (`@ts-expect-error`, `#pragma`, `swiftlint:`), shebangs and license headers
  stay.
- Read the surrounding code first and match its naming and idioms. New features go in new files where that makes
  sense.
- Repo skills live only in `.agents/skills` (linked as `.claude/skills`) and hold only Ardia-specific maintainer
  workflows (`release`, `stats`). Personal workflow skills and generic design or language skills belong in your own
  agent's user directory, so the repo never overrides them. Deploy setups live only in `infra/<service>`.

## Testing

Reproduce the bug before you fix it, ideally with a check that fails. Then fix it and watch the same check pass.
Tests run the real production code. A copy of the logic inside a test proves nothing about the app.

Run what covers your change, once before and once after, then the checks next to it. You don't need the full suite
for a small fix.

Building or running the app locally is not required before you open a PR. If you have limited compute, or don't have
the full Xcode or Rust toolchain, push the fix and let CI run the build and the checks; its results are on the PR.

```sh
pnpm typecheck
pnpm test                               # every unit test, cached by Turbo
python3 engine/patches/series.py check  # if you touched engine/patches
```

The end-to-end checks (shortcuts, tab dragging, profile swipes, windowing, sync, import, the engine acceptance run)
need a built app and run hidden instances. `.agents/guides/testing.md` lists each one with what it guards. When you fix a
regression, add its case to the matching check so it can't come back quietly.

Never read a real browser profile in a test, Ardia's included. Build fixtures. Screenshots for the site, the README or
a PR use neutral pages, never someone's feed or personal data.

## Engine changes

Chromium builds are incremental. Never run `gn clean` or `gclient sync` on a tree you care about, and don't delete
`out/`: a full rebuild costs about five hours. Patches go in `engine/patches/` in the order `engine/patches/series`
gives, and our Chrome-side code lives in `engine/chromium` and `engine/ardiacore`. `spec/engine/build.md` covers
both. A PR that changes `engine/` means the next release publishes a new prebuilt engine, so say so in the
description.

Security-sensitive code gets extra care. Passwords and card numbers stay on their native path and never go through
the generic JS-to-engine call. Anything that weakens a Chrome security UI (the full-screen exit notice, permission
prompts, re-auth) needs a strong reason in the PR.

## Reporting a bug

Use the bug report form; blank issues are off. The form adds the `bug` label. Something Ardia doesn't do yet goes in
the feature request form instead, which adds `enhancement`: say what you want, why it helps, and show how Dia or Arc
does it if they do. A maintainer swaps the label when a report lands in the wrong form.

The fastest bug to fix is one with a screen recording. Include:

- the version and channel (Settings › General; stable or nightly),
- your layout: sidebar or top address bar, sidebar or horizontal tabs,
- how many profiles and windows you have open,
- the steps, and how often it happens if it's only sometimes,
- the same steps recorded in Dia, if Dia behaves differently,
- the crash report from `~/Library/Logs/DiagnosticReports`, if it crashed.

## Claiming an issue

One person works on an issue at a time, so two people don't build the same thing. Before you start, look at the issue's
assignee and its linked pull requests. If either is someone else, the issue is taken: pick another one, or ask on
it. [This search](https://github.com/ardia-browser/ardia/issues?q=is%3Aissue+is%3Aopen+no%3Aassignee+-linked%3Apr)
lists the free ones.

- **Take it.** Comment `/take` and you're assigned; or open a pull request, a draft is fine, with `Closes #<issue>`.
  Anyone can take any open issue, bug or feature. From outside the vouched list you can be assigned 3 at a time.
- **Give it back.** Comment `/drop` when you stop, and close your pull request if you opened one: an open pull
  request holds the issue for as long as it stays open. A claim with no pull request lapses by itself after 5 quiet
  days: no comment from you, no pull request of yours closed in that time.
- **Who holds it.** The assignee, or else the author of the earliest open pull request that closes it.
- **When it's taken.** A pull request for an issue someone else holds gets `already-claimed` and waits. Nothing is
  closed for it. When two people collide, a maintainer settles it by assigning the issue, and the assignee wins.

This covers pull requests opened from 12:00 UTC on 16 November 2026. Earlier ones still count as holding their
issue.

## Pull requests

- **Issue first.** Every PR closes an issue. Open one (or find the existing one) with the bug report or feature
  request form before you open the PR, then put `Closes #<issue>` in the PR description. A PR with no linked issue fails the
  "Land gate" check and won't be reviewed. Take the issue first ([Claiming an issue](#claiming-an-issue)): one
  person's PRs may close the same issue, but a PR for an issue someone else holds gets `already-claimed`. GitHub
  links an issue only for a PR into `main`; for a PR stacked on another PR's branch the check reads
  `Closes #<issue>` from the description itself.
- **Bug fixes and features.** Anyone can send either. A feature still has to fit
  [What we will and won't take](#what-we-will-and-wont-take): it makes Ardia behave more like Dia, or Arc for the
  sidebar, and puts no AI in the base browser.
- **One problem per PR.** Fix one problem and include everything that fix needs: code, tests, docs. Cleanup,
  refactors and a second fix go in their own PRs. Describe the change the way a user would notice it ("dragging a
  tab onto another groups them").
- **Show that it works.** Under Verification, say how you reproduced the bug and what you saw after the fix, with
  screenshots, or a video when the change is about motion or timing, ideally next to Dia's. Upload them to the PR;
  don't commit them. "Tests pass" is not evidence. A change with nothing to see still has something to show: the
  failing check before and the passing one after. You don't need a local build to open the PR: push it, let CI
  build and test it (once a maintainer starts it, if you aren't vouched), and add screenshots or a video once you
  or a maintainer can build it.
- **Handle the review bots.** Codex reviews every PR and must finish on your latest push before it can land;
  CodeRabbit and Greptile may comment too. Fix or answer each comment and resolve its thread.
- **`ready` and `incomplete`.** A PR is `ready` when it has a screenshot or video, no open bot threads, no conflicts
  with `main` and no failed check (the Land gate doesn't count: it only says whether a maintainer can land the PR).
  Otherwise it is `incomplete`. The labels update on every push and once a day;
  comment `/recheck` to update them now. We look at `ready` PRs first.
- **3 open PRs per person**, unless you're vouched. A fourth gets `over-limit` and waits until one of your earlier
  ones is merged or closed.
- **Keep it mergeable.** `main` moves fast and the owner commits straight to it. A PR that conflicts gets
  `needs-rebase`; rebase and it comes off.
- **Quiet PRs close.** An `incomplete`, `needs-rebase` or `vouch:unvouched` PR from outside the team with no push,
  comment or review for 7 days gets a note saying what's missing and the `stale` label; after 7 more quiet days it
  closes. Any push or comment takes the label off, and commenting on a PR it closed reopens it. `ready`, `pinned`
  and `keep-open` PRs are never touched.
- **Getting vouched.** Maintainers vouch for contributors with [vouch](https://github.com/mitchellh/vouch). The list
  is `.github/VOUCHED.td`; collaborators and bots always count as vouched. Being vouched means your builds run
  without a maintainer and the 3-at-a-time limits are off, so it follows a few good pull requests, not a first one. A maintainer comments `vouch` on your issue or
  pull request (`vouch @you` on someone else's), which adds you to the list until a maintainer removes you. Until
  then your PR carries `vouch:unvouched`, and every CI check (builds, tests and lint) and CodeRabbit wait until a
  maintainer vouches for you or starts them with the `run-ci` label; you don't need to push again.
- **Denouncing is for spam and abuse.** A maintainer does it by hand. No automation denounces anyone, and breaking a
  rule on this page never does. Apart from quiet PRs closing, it is the only thing that closes pull requests and
  issues automatically.
- Commit messages carry the why, since the code doesn't have comments. Look at `git log` for the style: a short
  subject saying what changed for the user, then a plain paragraph.
- Sometimes the owner lands your work in a different shape, or pulls part of a PR into their own commit. When that
  happens you stay on it as a `Co-authored-by:` trailer, and the release notes item ends with "Thanks, @you" linked
  to your PR.

Releases, the site deploy and anything posted publicly are the owner's job. Don't bump versions or touch the appcast
in a PR.

## Writing

Copy in the app, on the site and in release notes is short, plain and a little funny. Internet slang is fine.
Corporate-cute lines aren't. "Sign-up not included" got cut for being cringe, and so did the "no account" and
"no sign-up" tags and the price badge. Say what the thing does with a number or a mechanism. Release notes
follow `apps/site/src/content/release-notes/README.md`. The site has to look right on a phone.

## Working with a coding agent

Plenty of Ardia was written by agents, so using one is fine. Point it at `AGENTS.md` and `.agents/guides/architecture.md`
first. Those files hold the owner's standing rules (hidden test instances, no focus stealing, isolated builds, the
no-comments rule), and they're why a change goes in without a long back-and-forth. Your own instructions to the agent
come first: if you tell it to skip local builds, it pushes and lets CI check the change, and it never needs a full
local app build or the full toolchain to open a PR. If you want a second opinion on risky logic (races, object
lifetimes, security, migrations, sync), ask for one with the provider and model of your choice, and reproduce each
finding before acting on it; an agent doesn't start another provider's model unless you ask. The local multi-agent
guards (`scripts/agent/guard-git`, `scripts/agent/guard-kill` and a pre-push hook) are off unless you turn them on
with `scripts/agent/guard-launch --enable`. Check the agent's diff yourself before you open the PR. You're the one
answering for it. End the PR description with the model and harness that did the work.

## License

Ardia's own files are Apache-2.0, and Ardia as distributed is GPL-3.0 (see NOTICE). Before your first pull request
is merged you sign the [Contributor License Agreement](CLA.md): you keep the copyright in your work and license it to
the project, including the right to relicense it, commercially as well. The CLA bot asks on your pull request, and
signing is one comment.
