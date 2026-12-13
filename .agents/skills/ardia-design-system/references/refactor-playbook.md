# Ardia UI De-Messing & Refactor Playbook

Concrete, prioritized cleanup roadmap derived from auditing `crates/ardia-ui` and `crates/ardia-theme` against the cleanest open-source Arc alternatives (Zigzag's single `Tokens`/`Materials`/`Components` contract, Search's single-plane holed glass & frosted floating column, Zephium's CI style linter + capability ladder, Nook's strict `NookDesign` surface recipes, and Zen's categorized token pipeline).

Execute in priority order — each step can ship as its own small, verifiable PR.

---

## Priority 1: Fix Liquid Glass Balance & Kill Glass-on-Glass

**Why first:** Highest immediate visual impact and directly solves "glass on vs. off feels messy/unbalanced."

1. **Fix Glass-Off leaks:**
   - `crates/ardia-ui/src/bookmarks_bar/dialog.rs:615`: replace hardcoded `true` in `glass_panel("bookmark-prompt", true, ...)` with `p.glass`.
   - `crates/ardia-ui/src/bookmarks_bar/menus.rs:379`: migrate raw `gpui::visual_effect(VisualEffectMaterial::Menu)` onto `glass_panel` / `popover`.
2. **Eliminate Glass-on-Glass inside popovers:**
   - Remove `GlassBacking::Native` calls inside `crates/ardia-ui/src/popovers/downloads.rs:273, 1031` and `crates/ardia-ui/src/site/parts.rs:751, 945`.
   - Remove `GlassBacking::Surface` + `MenuRow::glass_fill` inside `crates/ardia-ui/src/sidebar/group_list/panel.rs:526` and `crates/ardia-ui/src/window/page_overlays.rs:1532, 1610`. Delete `MenuRow::glass_fill` once all callers are removed.
   - Replace them with crisp semantic washes (`p.menu_hover`, `p.popover_row_pressed`, `p.row_selected`, `p.control_hover`).
3. **Remove glass from micro-controls (`<= 24px`):**
   - `crates/ardia-ui/src/primitives/controls/surfaces.rs:160-175` (`TooltipView`): render tooltips on a solid high-contrast plate in both glass-on and glass-off modes, and merge `TooltipView` + `tooltip_above_plate` into one tooltip surface.
   - `crates/ardia-ui/src/primitives/controls/buttons.rs:1041-1066` (`CloseLook::Hud`): use `hud_close_fill` + border (or `CLOSE_ON_ART` scrim) instead of `liquid_glass()` on a 23px circle.
4. **Decouple `GlassLook.panes` vs `GlassLook.controls` and kill 3x stacked `NSGlassEffectView`:**
   - In `crates/ardia-ui/src/primitives/glass.rs`, stop forcing every hoverable control onto native glass when `look.glass` is true.
   - Refactor `stateful_glass_in` (`primitives/glass_states.rs`) so coarse chrome tiles (e.g. `pinned_grid`) mount at most **one** `liquid_glass()` layer and render hover/press transitions via a lightweight wash overlay instead of 3 stacked `NSGlassEffectView`s.
5. **Unify ad-hoc glass call sites:**
   - Migrate raw `liquid_glass()` + `surface_glass()` fallbacks in `sidebar/tab_switcher/{variant_loupe,variant_deck,motion}.rs` and `onboarding/parts.rs` onto `glass_panel` / `panel_surface` (or a single documented helper in `primitives/glass.rs`).

---

## Priority 2: Collapse Competing Surface & Button Primitives

1. **Unify floating panel shells (5 -> 2):**
   - Keep `glass_panel` (with `popover` wrapper) for anchored overlays/popovers/menus, and `panel_surface` (with `Dialog`) for modal dialogs/sheets.
   - Audit and delete redundant `panel_glass()`, `surface()`, and `hover_card_surface()` divergence so every floating panel follows the exact same glass-on / glass-off / high-contrast contract.
2. **Adopt existing primitives over 344 raw `.on_click()` divs:**
   - Start with top offenders: `settings/panes.rs` (32 raw click divs), `settings/extras.rs` (16), `plugins/surface.rs` (15), `site/controls.rs` (15).
   - Wire `ListRow` (`primitives/list.rs`, currently **0 external callers**) into `pages/{history,bookmarks,downloads}.rs` and settings lists, or delete `ListRow` if a slimmer shared row replaces it — never keep an unused primitive alongside 10 hand-rolled copies.
3. **Rationalize button primitives:**
   - Fold `PillButton` (only 6 call sites) into a `.capsule()` / `ButtonKind` option on `PushButton`, leaving a clear 3-button mental model: `IconButton`, `PushButton`, `TextButton` (+ `CloseButton`).

---

## Priority 3: Burn Down Raw Color & Shadow Literals + Shrink `Palette`

Current baseline in `crates/ardia-ui/src/` (production code, excluding tests):
- `298` raw `rgb()`/`rgba()`/`hsla()` calls (top: `settings/mini_window.rs`, `window/page_overlays.rs`, `ntp/extras.rs`, `content/toolbar.rs`)
- `79` raw `black().opacity()` / `white().opacity()` calls (top: `sidebar/tab_switcher/variant_*.rs`, `sidebar/tab_strip.rs`)
- `14` raw `BoxShadow { ... }` structs (top: `sidebar/tab_switcher/variant_*.rs`)
- `16` literal `.text_size(px(...))` calls

**Cleanup approach:**
1. Replace raw shadows with `primitives::tokens::shadows(&shadow::*, p.dark)` or `glass_shadow(...)`.
2. Replace raw `text_size(px(N))` with `type_size::*()`.
3. Replace raw colors with semantic `Palette` tokens; only allow literal colors inside `crates/ardia-theme/src/tokens.rs` and explicitly exempt illustration/specimen files (`onboarding/mock.rs`, theme swatches).
4. Deduplicate `Palette` (`107` fields) and `ColorRoles` (`87` fields): collapse duplicate aliases (`secondary_label` -> `text_secondary`, `tertiary_label` -> `text_tertiary`, `group_box`/`group_stroke` -> `group_fill`/`group_border`, `hairline` -> `divider`, `prompt_fill*` -> `control*`) one small batch per PR.

---

## Priority 4: Harden `ui_consistency.rs` as an Automated CI Gate

Inspired by Zephium's `check-styles.mjs` and Zen's `stylelint` token enforcement, expand `crates/ardia-ui/src/tests/ui_consistency.rs` incrementally (with an explicit, shrinking allowlist for legacy files) to fail CI on new occurrences of:

1. Hardcoded `glass_panel(..., true, ...)` or raw `liquid_glass(` / `visual_effect(` outside `crates/ardia-ui/src/primitives/`.
2. `GlassBacking::Native` or `stateful_glass` inside popover/dialog modules (`popovers/`, `site/`, `group_list/panel.rs`).
3. Raw `gpui::rgb(`, `gpui::rgba(`, `gpui::hsla(`, `black().opacity(`, `white().opacity(` outside `primitives/` and `look.rs`.
4. Raw `BoxShadow {` outside `primitives/tokens.rs`, `primitives/controls/surfaces.rs`, and `primitives/glass.rs`.
5. Literal `.text_size(px(<num>))` outside `primitives/` and `onboarding/mock.rs`.

Every time a legacy file is cleaned up, remove it from the allowlist in the same PR so the codebase ratchets monotonically toward 100% consistency.
