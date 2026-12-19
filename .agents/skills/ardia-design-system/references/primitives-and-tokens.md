# Primitives & Token Reference

Single source of truth for Ardia's design tokens (`crates/ardia-theme/src/tokens.rs`, `layout.rs`) and UI primitives (`crates/ardia-ui/src/primitives/`).

---

## 1. Token Scales (`ardia_theme::tokens` & `primitives::tokens`)

### Spacing (`space::*`)
Use `space::*` for all padding, margins, and flex gaps:

| Token | pt | Typical Role |
| --- | --- | --- |
| `space::XXS` | `2` | Tight row gaps, badge/pill micro-gaps |
| `space::XS` | `4` | Inset for rows inside panels, compact gaps |
| `space::S` | `6` | Sidebar edges (Dia mode), pinned tile gap, toast stack gap |
| `space::M` | `8` | Standard icon-to-label gap, swatch gap, default control gap |
| `space::ML` | `10` | Capsule icon inset, medium rhythm |
| `space::L` | `12` | Panel padding, toast edge inset |
| `space::XL` | `16` | Section gaps, group padding |
| `space::XXL` | `20` | Dialog padding (`Dialog::new` default) |
| `space::XXXL` | `24` | Page section breaks |
| `space::HUGE` | `32` | Large layout gutters |

### Radii (`radius::*` — Role-Named, Never Raw `px(>=4)`)
Values live in `crates/ardia-theme/src/tokens/radius.rs`. Call the function forms where one exists so a custom theme look (`metrics.radius` in a theme file) applies automatically; the constants are the unthemed bases, for `const` contexts only.

| Token | Base pt | Theme key | Role |
| --- | --- | --- | --- |
| `radius::badge()` / `BADGE` | `4` | `control` | Marks, chips, keycaps, preview panes, tooltips |
| `radius::control()` / `CONTROL` | `8` | `tile` | Buttons, list and menu rows, fields (`field()` returns `control()`) |
| `radius::toolbar()` / `TOOLBAR` | `8` | `toolbar` | Toolbar button plates (`icon_button::TOOLBAR`) |
| `radius::chrome()` | `10` | `row` | Sidebar tab rows, the sidebar address field, top-strip tabs (`layout::sidebar::ROW_RADIUS`) |
| `radius::pinned()` | `10` | `pinned` | Pinned favorite tiles (`layout::sidebar::PINNED_TILE_RADIUS`) |
| `radius::card()` / `CARD` | `12` | `panel` | Cards, tiles, popovers, menus |
| `radius::PANEL` | `16` | none | Large floating panels: tab search, tab switcher, Little Search, alerts |
| `radius::sheet()` / `SHEET` | `16` | `sheet` | Dialogs, modal sheets |
| `capsule(h)` | `h / 2` | none | Pills, toasts, circular icon buttons |
| `concentric(outer, inset)` | `max(0, outer - inset)` | none | Nested cards, rows and surfaces |
| `icon_button::nested_radius(outer, inset, side)` | Concentric, at least half the smaller of the control and outer radii, capped at half the side | `tile` | Nested tab and sidebar actions. Use the same corner for hover, press and focus. A square parent keeps square actions. |

`TOOLBAR` and `SHEET` equal `CONTROL` and `PANEL` today but stay separate tokens because themes override them through their own keys. The theme key defaults in `theme_look.rs` read these constants, so a change here reaches theme files too.

### Typography (`type_size::*()` + `line_height::*()`)
System font via `crate::look::ui_font()` (`.SystemUIFont` / SF Pro on macOS) and `mono_font()` for URLs/codes/shortcuts only.

| Token | Base pt | Line Height | Role |
| --- | --- | --- | --- |
| `type_size::badge()` | `9` | `11` | Extension counts, tiny status chips |
| `type_size::tiny()` | `10` | `13` | Micro captions, keycap secondary hints |
| `type_size::caption()` | `11` | `14` | Section labels (`SEMIBOLD`), menu detail text, native tooltips |
| `type_size::small()` | `12` | `15` (`PROSE_SMALL`: `17`) | Secondary descriptions, compact controls, helper text |
| `type_size::body()` | `13` | `16` (`PROSE_BODY`: `18`) | Default UI text: tab titles, menu rows, buttons, form labels |
| `type_size::title()` | `15` | `20` | Panel titles, section headings |
| `type_size::large()` | `17` | `22` | Page headers, dialog titles |

Prefer `TextRole` (`primitives/tokens/typography.rs`), which pairs each size with its weight. Raw weights use `gpui::FontWeight` (`NORMAL` 400, `MEDIUM` 500, `SEMIBOLD` 600, `BOLD` 700); theme files name them `regular`, `medium`, `semibold` and `bold`. Never bold secondary/muted text; selection should not shift font weight (causes horizontal jitter).

### Icon Button Sizes (`icon_button::*`)
| Token | Box pt | Glyph pt | Role |
| --- | --- | --- | --- |
| `icon_button::XS` | `20` | `9` | Dense inline indicators, row micro-actions |
| `icon_button::S` | `22` | `10` | Row close/mute, address bar accessories, panel close |
| `icon_button::M` | `24` | `11` | Compact bar buttons, split pane header buttons |
| `icon_button::L` | `26` | `12` | Secondary toolbar actions, footer controls |
| `icon_button::TOOLBAR` | `30` | `15` | Main browser toolbar buttons (`radius::toolbar()`) |

### Containers & Elevation (`shadow::*`, `sheet_width::*`, `popover_width::*`)
- **Popovers, menus, hover cards, toasts**: `popover_width::S` (`300`), `M` (`340`), `L` (`360`) + `shadow::POPOVER` (`y=8, blur=18`, opacity `0.45` dark / `0.16` light).
- **Dialogs / Sheets**: `SheetSize::Xs` (`320`), `S` (`420`), `M` (`440`), `L` (`480`), `Xl` (`560`, long forms such as Report a Problem) + `shadow::DIALOG` (`y=10, blur=24`, the theme's `panel_shadow_opacity`). `shadow::SHEET` is the same level today, kept as the sheet role.
- **Floating sidebar**: `shadow::FLOATING_SIDEBAR` (`y=6, blur=20`, the theme's `panel_shadow_opacity` via `p.panel_shadow`).
- **HUDs** (status bubble, capture HUD, split drop preview): `shadow::HUD` (`y=2, blur=12`, `0.3` dark / `0.1` light) through `page_overlays::hud_shadows`.
- **Contact lift** (tooltips, small round buttons on a page): `shadow::CONTACT` (`y=1, blur=4`, `0.15` / `0.08`) through `contact_shadows(p)`.
- **Resting lift** (the New Tab hero bar): `shadow::RESTING_LIFT`, two layers, through `layered_shadows`.
- **Cards**: `card_shadows(p)` (`shadow::POPOVER` geometry at `p.card_shadow`).
- **Hairlines**: `HAIRLINE` (`0.5`, from `ardia_theme::tokens::hairline::PANEL`) and `THICK_HAIRLINE` (`1.0`). Border roles build on them: `border::DIVIDER` (`HAIRLINE`), `border::FIELD` (`THICK_HAIRLINE`), `border::FOCUS` (`3`).
- **Disabled opacity**: `DISABLED_OPACITY` (`0.45`).

---

## 2. Canonical Primitive Registry (`crates/ardia-ui/src/primitives/`)

### Surfaces (Consolidate To These Three — Do Not Add New Shells)
1. **`glass_panel(id, p.glass, radius, p)`** / **`popover(id, p.glass, width, p)`** (`primitives/controls/surfaces.rs`)
   - Use for: anchored popovers, dropdown panels, floating toolbars, find bar, command overlays.
   - For a Downloads button at the edge of the screen, `inset_popover` wraps the same glass panel. Pair it with `ListRow::panel_footer(true)` and `panel::ROW_INSET` on both sides and below. The outer radius includes that inset so the hover follows the panel curve.
   - Handles: `occlude()`, click propagation stop, `page_hole(radius)`, `LiquidGlassStyle::Regular` when glass is on, `popover_material` + border + shadow when glass is off.
2. **`panel_surface(p, corner, shadow_level)`** + **`Dialog::new` / `Dialog::sheet`** (`primitives/sheets.rs`)
   - Use for: modal dialogs, sheets, confirmation overlays.
   - Handles: focus trapping (`SheetFocus`), `Tab`/`Shift+Tab` cycling, `Escape` dismissal, focus restoration on close, `page_hole`, glass vs. solid `p.panel` fallback.
3. **`separator(p)`**, **`section_label(text, p)`**, **`edge_fade`** (`primitives/edge_fade.rs`)
   - Use scroll edge fades where scrolling lists meet fixed headers/footers instead of hard static horizontal lines.

*Deprecated / avoid calling directly in features:* raw `liquid_glass()`, raw `visual_effect()`, `panel_glass()`, `surface()`, `surface_glass()`.

### Buttons (Consolidate — Stop Mixing 4 Button Types)
1. **`IconButton`** (`primitives/controls/buttons.rs`): all icon-only buttons. Always specify `.size(icon_button::*)`, `.tooltip(...)`, and accessible label.
2. **`PushButton`** (`primitives/controls/buttons.rs`): all standard labeled buttons via `PushButton::new(id, label, p).kind(kind)` with `ButtonKind::Plain`, `Primary`, `Destructive` or `Link`. Prefer `PushButton` over `PillButton` in dialogs, settings, and forms.
3. **`PushButton` with `ButtonKind::Link`** (`primitives/controls/buttons.rs`): inline low-emphasis text links/actions (`Clear`, `Reset`, `Learn more`).
4. **`CloseButton::new(id, p)`** supplies the shared dismiss control. Set its tooltip and wire the close action.
5. **`StepperButton`**: paired `−`/`+` controls (zoom, font size).

*Avoid adding new `PillButton` call sites* unless strictly matching a Dia capsule prompt pill (`pill_height::PROMPT`); consolidate pill/push variants over time instead of multiplying button structs.

### Rows & Lists
1. **`MenuRow`** (`primitives/controls/menu.rs`): every clickable row inside a `popover` / `glass_panel`. Includes `Role::MenuItem`, keyboard focus, optional icon/checkmark slot alignment, trailing shortcut, detail line, and destructive tone. **Never pass `.glass_fill(...)` inside a glass popover.**
2. **`ListRow`** (`primitives/list.rs`): selectable rows in Settings, History, Bookmarks, Downloads, and side panels. **Adopt `ListRow` instead of writing bespoke `.on_click()` row `div()`s.**
3. **`virtual_list`** (`primitives/virtual_list.rs`): any list that can exceed ~50 items (tabs, history, bookmarks, downloads, search results).

### Forms & Indicators (`primitives/controls/forms.rs`, `forms/` & `buttons.rs`)
- **`Toggle`**, **`Checkbox`**, **`radio()`**, **`Slider`**, **`Segmented`**, **`Select`**, **`PopUp`**. Color swatches have no shared primitive yet; size them with `swatch::SIZE`, `INSET`, `RING` and `GAP`.
- **`field_box(p)`**, **`text_field_box(&input, p, invalid)`**, **`text_field(...)`**, **`multiline_field_box(&input, p, invalid)`**, **`multiline_text_field(...)`**, **`search_field_box(&input, p)`** (`primitives/controls/forms/fields.rs`, `primitives/text_input.rs`)
- **`Badge` / `badge(text, p)`**, **`KeyCap` / `keycap(text, p)`**, **`spinner`**, **`progress_ring`**, **`progress_bar`**

---

## 3. Semantic Color Token Discipline

`ColorRoles` (`crates/ardia-theme/src/tokens.rs`) and `Palette` (`crates/ardia-ui/src/look.rs`) currently suffer from feature-specific token sprawl (`go_button*`, `hud_close_*`, `ring_radio_*`, `ntp_bar_*`, `prompt_fill*`, `command_bar_*`, plus duplicate aliases like `text_secondary` vs `secondary_label`, `group_fill` vs `group_box`, `divider` vs `hairline`).

**Rule for all new UI:**
- **Do NOT add a new field to `ColorRoles` or `Palette` for a single feature.**
- Pick from the core semantic tiers:
  - **Text / Icons:** `p.text`, `p.text_secondary`, `p.text_tertiary`, `p.placeholder`, `p.icon`, `p.icon_disabled`, `p.on_accent`
  - **Surfaces:** `p.card`, `p.panel`, `p.popover_fill`, `p.group_fill`, `p.field`, `p.scrim`
  - **Borders / Hairlines:** `p.card_edge`, `p.panel_border`, `p.popover_border`, `p.group_border`, `p.field_border`, `p.divider`
  - **Interactive States:** `p.control`, `p.control_hover`, `p.control_pressed`, `p.toolbar_hover`, `p.toolbar_pressed`, `p.row_hover`, `p.row_selected`, `p.menu_hover`, `p.popover_row_pressed`
  - **Chrome Tab States:** `p.tab_hover`, `p.tab_pressed`, `p.tab_selected`, `p.tab_selected_text`, `p.pinned_resting`, `p.pinned_selected_fill`
  - **Semantic Status:** `p.accent`, `p.form_accent`, `p.destructive`, `p.warning`, `p.success`
- If a feature genuinely needs a new color role used in 2+ places, add it once to `ColorRoles` (both `DARK` and `LIGHT`), verify contrast against all 10 `SATURATED_THEMES` in `crates/ardia-ui/src/tests/visual_invariants.rs`, and wire it cleanly through `Palette`.

---

## 4. Structural Consistency Guards

- `scripts/lint-patterns.sh --test` runs the examples and scans source. Check `tools/lint-rules/design-system.cjs` and `tools/lint-rules/rules/` for the current rules and severity.
- `scripts/gpui-invariants.test.mjs` checks shared control gallery coverage and design conventions.
- Use `visual_invariants.rs` and `a11y_labels.rs` in `crates/ardia-ui/src/tests/` for contrast and accessibility coverage. Add a focused interaction test for changed behavior.
