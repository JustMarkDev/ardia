# Onboarding redesign: "Arc brain or Dia brain?"

Approved by the owner on 2026-10-24, with one addition: every option is animated, so you see what it does
instead of reading about it.

## Idea

Ardia is Dia's polish with Arc's sidebar, and many settings already say "as in Arc" or "as in Dia". Onboarding
asks once which browser feels like home, uses the answer to fill in a preset, and then shows this-or-that cards.
The preview on the right keeps the same browser frame across questions. It follows the selected answer
even when the pointer moves over another choice.

## Flow

| # | Screen | Choices |
|---|---|---|
| 1 | Intro | unchanged |
| 2 | Which browser are you coming from? | Quick setup (default) or Custom setup · Arc · Dia · Chrome · Safari · Firefox · Brave/Edge · Starting fresh. Browsers found on this Mac come first ("Found on this Mac"). Picking one sets that browser's preset (see Presets) and, unless it's "Starting fresh", offers the import for that browser, which runs while the next screens are shown. |
| 3 | Layout | Tabs: Sidebar / Top · Address bar: Toolbar / Sidebar (hidden with top tabs) · ⌘L: Under the address / Centred. A tag shows "Arc-style", "Dia-style" or "Your mix". |
| 4 | Tabs | ⌘T: New Tab page / Command bar · New tabs: Bottom / Top · Old tabs: Keep / Tidy after 12 h, 1 day, 1 week · On quit: Restore / Start fresh · Windows: Separate / Shared tabs. More options: Top Apps grid, peek modifier, ⌘Z reopens closed tab, ⌘-click tab groups. |
| 5 | Look | Theme color · Auto / Light / Dark · Page frame: Framed / Thin / Edge to edge and a slider (Custom setup) · Website color in the tab bar on / off. More options: app icon, hide toolbar while scrolling, bookmarks bar. |
| 6 | Search | Choose a search engine in Custom setup. |
| 7 | Pin your apps | today's step, preselected from the imported history once the import has finished |
| 8 | Make it home | Default browser (7-day trial), Dock, open at login, links from other apps in Little Ardia / a tab |
| 9 | Want the extras? | Official plugins (`spec/plugins-v3.md`): Command Line, ticked. Install downloads the pinned archive; a fresh install is then turned on in Settings › Plugins before it runs. Left out where no official plugin can be offered. |
| 10 | Outro | New Tab in the selected theme and layout · Get Started / Take the Tour |

Quick setup asks for the browser, theme color, interface style when available, pins, system defaults
and any available extras, then opens the welcome screen. Custom setup includes the detailed questions in the table.
The setup control sits under the browser question. Switching modes keeps the selected browser and previous answers.
Scrolling forward, pressing Down or Page Down, or clicking the next question on the browser picker
keeps a selected browser or skips an empty picker. Setup code entry and review require an explicit action.
Review Each Step after applying a setup code opens Custom setup.

The `ardia` command is offered as an official plugin on screen 9 and in Settings › Plugins.

## Shared controls

Use the controls in `crates/ardia-ui/src/onboarding/parts.rs` for every setup path, including setup codes
and plugin states. Cards and the setup selector use the panel radius. Inset surfaces subtract their inset
from the outer radius so glass, selection rings and segment backgrounds follow the same curve.
Keep the border space reserved when a control changes state.

Back and the intro audio control are round. Primary and secondary actions are capsules of the same height.
Keep the Back slot in the footer even when disabled so the primary action stays under the pointer.

## Presets

Both modes use the selected browser's preset in `crates/ardia-ui/src/onboarding/flow.rs`. Continue applies
the preset when the selected browser changes. Custom setup lets you edit those defaults. Starting fresh and Skip
use the selected setup mode without applying an imported browser preset.

Each heading and option label stands on its own. Keep status, errors and permission prompts visible.

| Setting | Arc | Dia | Zen | Chrome | Firefox | Safari | Brave | Edge | Starting fresh |
|---|---|---|---|---|---|---|---|---|---|
| Tabs (`tabLayout`) | sidebar | sidebar | sidebar | top | top | top | top | top | sidebar |
| Address bar (`addressBar`) | sidebar | toolbar | sidebar | toolbar | toolbar | toolbar | toolbar | toolbar | sidebar |
| ⌘L (`commandBarPlacement`) | centred | field | centred | field | field | field | field | field | centred |
| ⌘T (`newTabOpens`) | commandBar | page | commandBar | page | page | page | page | page | page |
| New tabs (`newTabPosition`, `newTabButtonPosition`) | top | bottom | top | bottom | bottom | bottom | bottom | bottom | below the current tab |
| Old tabs (`cleanUpInactiveTabsAfterMinutes`) | 12 h | keep | keep | keep | keep | keep | keep | keep | keep |
| On quit (`restoreSession`) | restore | restore | restore | restore | restore | restore | restore | restore | restore |
| Windows (`shareTabsAcrossWindows`) | shared | separate | separate | separate | separate | separate | separate | separate | separate |
| Top Apps grow (`balancedTopApps`) | on | off | on | off | off | off | off | off | off |
| Peek (`peekModifier`) | ⇧-click | ⇧-click | ⌥-click | ⌥-click | ⌥-click | ⌥-click | ⌥-click | ⌥-click | ⇧-click |
| ⌘Z reopens tab (`undoReopensClosedTab`) | on | off | off | off | off | off | off | off | off |
| ⌘-click makes a group (`cmdClickCreatesTabGroup`) | off | on | off | off | off | off | off | off | on |
| Appearance (`appearance`) | auto | auto | auto | auto | auto | auto | auto | auto | auto |
| Site color in tab bar (`extendWebsiteColor`) | off | on | off | off | off | on | off | off | on |
| Hide toolbar while scrolling (`hideToolbarWhileScrolling`) | on | on | off | off | off | off | off | off | off |
| Bookmarks bar (`bookmarksBar`) | never | never | never | New Tab | New Tab | never | New Tab | New Tab | never |
| Search engine (`searchEngine`) | Google | Google | Google | Google | Google | Google | Brave Search | Bing | Google |
| Links from other apps (`openLinksInLittleArdia`) | Little Ardia | Little Ardia | tab | tab | tab | tab | tab | tab | Little Ardia |

Deliberate departures from the source browser:

- On quit always restores. Chrome, Brave and Edge open a blank New Tab page by default, but losing your tabs on the
  first quit is a bad surprise.
- Peek uses ⌥-click for browsers without peek. Their ⇧-click opens a new window (Chrome, Edge, Brave, Firefox) or adds
  to the Reading List (Safari), and ⌥-click only downloads the link, which hardly anyone does on purpose.
  Zen's Glance is ⌥-click too.

The Layout screen's tag names the chosen browser when the layout still matches its preset ("Chrome-style"), then
Arc or Dia when it matches theirs, otherwise "Your mix". Setup codes store the preset as its index in
`["arc", "dia", "chrome", "safari", "firefox", "zen", "brave", "edge", "fresh"]`, so older codes still read.

## Animation rules

- The preview follows the checked option on the active question. Hovering highlights the row only.
  Moving across other options or leaving the question must keep the selected demo playing.
- Use short, eased motion in the style of Dia's onboarding: 160–400 ms per move, ease-out, a demo of at most
  about 1.6 s.
- The mock window animates between states (the sidebar slides away for top tabs, the address field moves to
  the sidebar, the command bar drops in centred) instead of jumping.

## Choices that stay in Settings

After first setup, new desktop installs default to sharing anonymous crash reports and usage stats. A previous decision, a dismissed prompt or a repeat setup leaves the current preference alone. The switch stays in Settings › General.

Haptics, meeting tab groups, calendar and live folders, sync, profiles, passwords and autofill, shortcuts,
downloads, site permissions, the CLI, update channel, battery saver, PiP, video upscaling, media controls, and
the warn-before toggles.
