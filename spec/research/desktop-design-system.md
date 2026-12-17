# Desktop design system research

13 December 2026 · Ardia desktop at `e597190f6f` · macOS GPUI

## What already exists

[Theme tokens](../../crates/ardia-theme/src/tokens.rs) define color roles, type sizes and line heights, spacing, radii, and shadows. [Layout](../../crates/ardia-theme/src/layout.rs) owns browser geometry. [Palette](../../crates/ardia-ui/src/look.rs) resolves theme roles for views. The control implementations own the details of each interaction.

| Implementation | Decisions it owns |
| --- | --- |
| [Buttons](../../crates/ardia-ui/src/primitives/controls/buttons.rs) | Plain, primary, destructive and link push buttons. Pill, icon, close, stepper, text, badge and keycap treatments. |
| [Forms](../../crates/ardia-ui/src/primitives/controls/forms.rs) | Toggles, sliders, segmented controls, checks, radio buttons, swatches and pop-ups. Form, native form and panel switches intentionally measure 32 × 18, 26 × 15 and 30 × 17 pt. |
| [Menu rows](../../crates/ardia-ui/src/primitives/controls/menu.rs), [surfaces](../../crates/ardia-ui/src/primitives/controls/surfaces.rs) and [native tooltips](../../crates/ardia-ui/src/primitives/controls/native_tooltip.rs) | Menu content, hover treatments, panels, tooltips and popovers. |
| [Theme tests](../../crates/ardia-theme/src/profile_theme.rs) and [GPUI shots](../../crates/ardia-ui/tests/shots/mod.rs) | High contrast, custom themes, ink selection and reproducible rendering of whole views. |

One example worth preserving is `push_look`. Primary buttons keep their rest fill on hover and change to `form_accent_pressed` on press. A destructive button shares the plain control fills and changes its ink. A link has no plate. The existing `push_buttons_follow_the_old_kinds` test checks role choices in both appearances. A visual catalog should render those same constructors.

## Enforcement today

At `0f011a9b10` (17 December 2026), `scripts/lint-patterns.sh --test` with the CI version of ast-grep (0.51.3) reports 0 errors across `crates/`. The design rules are errors, so any new finding fails the run.

| Rule | Level | Findings |
| --- | --- | ---: |
| `no-raw-color-literal`, `no-raw-rounded-literal`, `no-raw-text-size`, `no-raw-typography`, `no-raw-spacing` | Error | 0 |
| `no-raw-box-shadow`, `no-raw-glass-outside-primitives`, `no-restyle-primitive` | Error | 0 |
| `no-raw-radius-const`, `no-raw-spacing-const` | Error | 0 open, 11 and 39 named consts in `tools/lint-rules/allow.txt` |
| `no-local-control` | Warning | 0 |

`tools/lint-rules/allow.txt` excuses only named statics and consts, each with a reason, and an entry no finding matches is itself an error. `tools/lint-rules/design-system.cjs` fails color, radius, typography and local-control findings on lines a branch changes even when the file is held in `tools/lint-rules/pending.txt`. The remaining warnings come from non-design rules such as nested options and I/O unwraps.

The original scan, at `e597190f6f` on 13 December 2026, found `no-raw-color-literal` (82 findings in 25 files) and `no-raw-rounded-literal` (55 in 26 files) as warnings. Those literals have since moved behind roles and tokens, and both rules were promoted to errors. The [white surface invariant](../../scripts/gpui-invariants.test.mjs) still records the owning function, reason and exact count of intentional exceptions.

## What other browsers enforce

Projects were selected from [Bye Arc](https://byearc.com/). The links below pin the implementations reviewed. The findings describe source inspection, not independent runs of their test suites.

| Project | Mechanism | Application to Ardia |
| --- | --- | --- |
| [Zen](https://github.com/zen-browser/desktop/blob/e9f9644fd72ebabb58288be68fd4d06b4e9a74f6/docs/style-tokens.md) | Its [property validator](https://github.com/zen-browser/desktop/blob/e9f9644fd72ebabb58288be68fd4d06b4e9a74f6/src/tools/lint/stylelint/stylelint-plugin-mozilla/property-validator-mjs.patch) merges Zen’s categories with Firefox’s. [Button definitions](https://github.com/zen-browser/desktop/blob/e9f9644fd72ebabb58288be68fd4d06b4e9a74f6/src/zen/tokens/components/buttons.tokens.json) distinguish foreground and background roles. [CI](https://github.com/zen-browser/desktop/blob/e9f9644fd72ebabb58288be68fd4d06b4e9a74f6/.github/workflows/design-tokens.yml#L19-L34) checks generated CSS against the definitions. | Keep Rust as the source of truth. Let a button accept a semantic kind and resolve its own foreground, background and border. Check generated references for drift if any are added. |
| [Tarn](https://github.com/Quavon-dev/tarn-browser/blob/be810a44c70d7721b8835d4e1947bd0f67c0c5b4/crates/ui/src/theme.rs) | Its GPUI layer consumes [named type styles](https://github.com/Quavon-dev/tarn-browser/blob/be810a44c70d7721b8835d4e1947bd0f67c0c5b4/crates/browser-core/src/type_scale.rs). [Tests](https://github.com/Quavon-dev/tarn-browser/blob/be810a44c70d7721b8835d4e1947bd0f67c0c5b4/crates/browser-core/src/theme.rs#L2296-L2335) composite accent fills over the surface, check label contrast for three interaction states across themes and verify the authoring guide lists each token. | Exercise resolved button fills and labels together, including custom themes, high contrast and translucent surfaces. Test how they look after compositing. |
| [Cra](https://github.com/VictorKildahl/cra/blob/1e69aafb1cdf75ba591e8155ef6ca8df220e7db8/scripts/lint.py#L360-L393) | A per-file, per-rule baseline fails increases. Separate [palette tests](https://github.com/VictorKildahl/cra/blob/1e69aafb1cdf75ba591e8155ef6ca8df220e7db8/Packages/CraCore/Tests/CraCoreTests/DialogPaletteTests.swift) and a [theme scenario](https://github.com/VictorKildahl/cra/blob/1e69aafb1cdf75ba591e8155ef6ca8df220e7db8/Tests/Scenarios/auto-theme.scenario) check exact roles and rendered light and dark states. | Block new raw values immediately while reviewing old ones. Require the baseline to shrink when a finding disappears. |
| [Compass](https://github.com/Compass-Browser/Compass/blob/b5382004c60caaeafd0f3bab15a224fed473bc3f/docs/design/page-look.md) | It [maps page tokens to upstream Chromium properties](https://github.com/Compass-Browser/Compass/blob/b5382004c60caaeafd0f3bab15a224fed473bc3f/resources/sidebar/page_look/tokens.css) and [checks real Downloads and Extensions pages](https://github.com/Compass-Browser/Compass/blob/b5382004c60caaeafd0f3bab15a224fed473bc3f/browser/ui/webui/page_look/page_look_browsertest.cc#L83-L109) as the space color changes. | Switch profile or appearance with a menu or settings surface already open. Verify the visible controls update without reopening. |
| [Vane](https://github.com/notnaki/vane/blob/08993078055006228cf6ae94188aeedb8ea6992c/Sources/Vane/SpaceChromeTheme.swift) | Window colors derive from the space while shared neutral overlays handle hover. The [Look definitions](https://github.com/notnaki/vane/blob/08993078055006228cf6ae94188aeedb8ea6992c/Sources/Vane/Look.swift) hold layout choices for density modes. | Check the same hover and selection semantics across very light, dark and saturated profile colors. |
| [Yalqen](https://github.com/YSamed/yalqen/blob/282444f3f255af21e0d94dc18da0ae0898d54dc1/apps/browser/src/renderer/public/controls.css) | One controls stylesheet defines sizes and states shared by text and icon buttons over [semantic colors](https://github.com/YSamed/yalqen/blob/282444f3f255af21e0d94dc18da0ae0898d54dc1/apps/browser/src/renderer/public/tokens.css). | Keep pressed, disabled and focus behavior in the primitive. Feature views should supply labels, actions and approved variants. |

## Yab and the button gallery

Reviewed [Yab at 92d965a](https://github.com/yetanotherbrowser/yab/tree/92d965a18c05bf2ee3f4bb9bf9aa92922a539c1f) alongside the Ardia gallery worktree based on [5ee90a0](https://github.com/mantrakp04/ardia/tree/5ee90a089de19fe2456aea34ce0c0b16d92cf40e). I ran Yab’s design checker and inspected its macOS source. I did not run the Yab app or its full test suite.

The most useful example is [Yab’s link routing dialog](https://github.com/yetanotherbrowser/yab/blob/92d965a18c05bf2ee3f4bb9bf9aa92922a539c1f/Sources/Fast/LinkRouteSettings.swift#L430-L463). Remove, Cancel and Save use the same `CardFrame.button` size. They differ in emphasis, destructive intent and shortcut. The surrounding card owns the gap above that row. This keeps a developer adding an action from having to choose its measurements again.

- [ButtonSize and YabButtonStyle](https://github.com/yetanotherbrowser/yab/blob/92d965a18c05bf2ee3f4bb9bf9aa92922a539c1f/Sources/YabDesign/Buttons.swift#L16-L161) tie height, padding, type, shortcut insets and press feedback together. The implementation defines four heights (24, 28, 36 and 48 pt) and six kinds. The introductory comment still says three sizes and five kinds. Derive gallery rows and labels from the supported Rust variants and their metrics.
- [Radius, CardFrame and MenuMetrics](https://github.com/yetanotherbrowser/yab/blob/92d965a18c05bf2ee3f4bb9bf9aa92922a539c1f/Sources/YabDesign/Design.swift#L340-L412) encode relationships. A card’s 20 pt corner follows from its 12 pt inset plus its 8 pt control corner. Ardia already has [concentric](../../crates/ardia-theme/src/tokens.rs#L1023). Use it where the enclosing surface determines an inner corner.
- [Design check](https://github.com/yetanotherbrowser/yab/blob/92d965a18c05bf2ee3f4bb9bf9aa92922a539c1f/design-check#L101-L153) runs on [staged changes](https://github.com/yetanotherbrowser/yab/blob/92d965a18c05bf2ee3f4bb9bf9aa92922a539c1f/.githooks/pre-commit#L24) and [added lines in CI](https://github.com/yetanotherbrowser/yab/blob/92d965a18c05bf2ee3f4bb9bf9aa92922a539c1f/.github/workflows/ci.yml#L51-L78). Running `python3 design-check --all` reported 102 findings in 22 files. Confirming visual defects would require inspecting the rendered controls. Calling its `judge` function on a rounded rectangle with a 9 pt radius and 7 pt padding flagged both. A plain Save button with a 29 pt frame passed. The checker catches specific patterns and leaves button adoption to contributors.

### Proposed Ardia pilot

Use the [container editor](../../crates/ardia-ui/src/settings/containers.rs#L279-L297) as the first working example in the gallery. Today [dialog_actions](../../crates/ardia-ui/src/primitives/sheets.rs#L425-L445) aligns arbitrary elements. Give ordinary action rows a typed path that accepts labels, roles, enabled state and actions. Let the surface pick metrics and the existing GPUI controls render the result. Keep the [22 pt default](../../crates/ardia-ui/src/primitives/controls/buttons.rs#L32), [24 pt reader control](../../crates/ardia-ui/src/popovers/site_controls.rs#L99-L101) and [28 pt alert](../../crates/ardia-ui/src/alert.rs#L21) visually unchanged during migration. Treat disabled as a state of each role.

Verify that changing one shared size updates the live dialog and its gallery example together. A feature requesting a new 29 pt height fails to compile through the typed API. Check for new uses of the legacy height override in migrated code with the existing Rust lint tooling. Record exceptions in the repository’s lint configuration to respect the no-comments rule.

## Original gallery proposal

Add a `components` destination to the existing GPUI preview. Start with `PushButton` and `Toggle` so the catalog covers both semantic variants and intentional size differences. Use the same GPUI view in the preview and the headless shot harness. Keep the runtime app unchanged.

1. Render every variant in light and dark, with keyboard focus, hover, press and disabled examples. Exercise Tab, Space and Return and verify disabled controls never dispatch. Drive transitions from the existing stepped motion clock.
2. Capture the same controls inside a Settings row and a sheet. Test theme changes in place and inspect the actual composited colors. Include high contrast, custom text sizing and reduced motion.
3. Compare new color and radius findings with the merge base by rule and owning function. Fail additions, give each approved exception a reason and reject stale exceptions. Avoid a global count that lets one cleanup conceal an unrelated addition.
4. Classify the existing Settings findings first. Move reusable styles behind roles. Keep artwork-specific constants scoped to the artwork. Promote each warning to an error once its remaining exceptions are explicit.

A useful acceptance test is to change a button role once. The catalog and Settings should both update, the light and dark comparisons should show the affected states, and a feature-local copy of the old fill should fail review automatically.
