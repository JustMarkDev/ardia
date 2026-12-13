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

### Radii (`radius::*()` — Role-Named, Never Raw `px(>=4)`)
Always call the function forms (`radius::panel()`, etc.) so custom theme looks apply automatically. Enforced by `crates/ardia-ui/src/tests/ui_consistency.rs`.

| Token | Base pt | Role |
| --- | --- | --- |
| `radius::HAIR` | `2` | Hairline accents, micro-bars |
| `radius::control()` | `4` | Small buttons, tooltips, checkboxes, badges |
| `radius::toolbar()` | `7` | Toolbar icon buttons (`icon_button::TOOLBAR`) |
| `radius::tile()` | `8` | Tiles, fields, small cards |
| `radius::chrome()` | `10` | Sidebar tab rows, chrome cards |
| `radius::pinned()` | `10` | Pinned favorite tiles |
| `radius::panel()` | `12` | Popovers, floating menus, hover cards (`panel::RADIUS`) |
| `radius::sheet()` | `16` | Dialogs, modal sheets |
| `radius::HERO` | `20` | Hero / onboarding / large floating cards |
| `capsule(h)` | `h / 2` | Pills, toasts, circular icon buttons |
| `concentric(outer, inset)` | `max(0, outer - inset)` | **Mandatory** for any nested card, row, or button inside a rounded container |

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

Weights (`ardia_theme::tokens::FontWeight`): `Regular` (400), `Medium` (500), `Semibold` (600), `Bold` (700). Never bold secondary/muted text; selection should not shift font weight (causes horizontal jitter).

### Icon Button Sizes (`icon_button::*`)
| Token | Box pt | Glyph pt | Role |
| --- | --- | --- | --- |
| `icon_button::XS` | `20` | `9` | Dense inline indicators, row micro-actions |
| `icon_button::S` | `22` | `10` | Row close/mute, address bar accessories, panel close |
| `icon_button::M` | `24` | `11` | Compact bar buttons, split pane header buttons |
| `icon_button::L` | `26` | `12` | Secondary toolbar actions, footer controls |
| `icon_button::TOOLBAR` | `30` | `15` | Main browser toolbar buttons (`radius::toolbar()`) |

### Containers & Elevation (`shadow::*`, `sheet_width::*`, `popover_width::*`)
- **Popovers**: `popover_width::S` (`300`), `M` (`340`), `L` (`360`) + `shadow::POPOVER` (`y=8, blur=18`).
- **Dialogs / Sheets**: `SheetSize::Xs` (`320`), `S` (`420`), `M` (`440`), `L` (`480`), `Xl` (`560`) + `shadow::DIALOG` (`y=10, blur=24`) or `shadow::SHEET` (`y=8, blur=20`).
- **Cards / Peek**: `shadow::CARD` (`y=6, blur=16`), `shadow::PEEK` (`y=6, blur=20`).
- **Tooltips**: `shadow::TOOLTIP` (`y=1, blur=4`).
- **Hairlines**: `hairline::PANEL` (`0.5`), `hairline::RING` (`0.5`), `THICK_HAIRLINE` (`1.0`).
- **Disabled opacity**: `DISABLED_OPACITY` (`0.45`).

---

## 2. Canonical Primitive Registry (`crates/ardia-ui/src/primitives/`)

### Surfaces (Consolidate To These Three — Do Not Add New Shells)
1. **`glass_panel(id, p.glass, radius, p)`** / **`popover(id, p.glass, width, p)`** (`primitives/controls/surfaces.rs`)
   - Use for: anchored popovers, dropdown panels, floating toolbars, find bar, command overlays.
   - Handles: `occlude()`, click propagation stop, `page_hole(radius)`, `LiquidGlassStyle::Regular` when glass is on, `popover_material` + border + shadow when glass is off.
2. **`panel_surface(p, corner, shadow_level)`** + **`Dialog::new` / `Dialog::sheet`** (`primitives/sheets.rs`)
   - Use for: modal dialogs, sheets, confirmation overlays.
   - Handles: focus trapping (`SheetFocus`), `Tab`/`Shift+Tab` cycling, `Escape` dismissal, focus restoration on close, `page_hole`, glass vs. solid `p.panel` fallback.
3. **`separator(p)`**, **`section_label(text, p)`**, **`edge_fade`** (`primitives/edge_fade.rs`)
   - Use scroll edge fades where scrolling lists meet fixed headers/footers instead of hard static horizontal lines.

*Deprecated / avoid calling directly in features:* raw `liquid_glass()`, raw `visual_effect()`, `panel_glass()`, `surface()`, `surface_glass()`.

### Buttons (Consolidate — Stop Mixing 4 Button Types)
1. **`IconButton`** (`primitives/controls/buttons.rs`): all icon-only buttons. Always specify `.size(icon_button::*)`, `.tooltip(...)`, and accessible label.
2. **`PushButton`** (`primitives/controls/buttons.rs`): all standard labeled buttons (`ButtonKind::Primary`, `Secondary`, `Quiet`, `Destructive`). Prefer `PushButton` over `PillButton` in dialogs, settings, and forms.
3. **`TextButton`** (`primitives/controls/buttons.rs`): inline low-emphasis text links/actions (`Clear`, `Reset`, `Learn more`).
4. **`CloseButton`** (`primitives/controls/buttons.rs`): `CloseLook::Panel` (panel/sheet corner `×`), `CloseLook::Art` (over media/artwork), `CloseLook::Hud` (floating HUD).
5. **`StepperButton`**: paired `−`/`+` controls (zoom, font size).

*Avoid adding new `PillButton` call sites* unless strictly matching a Dia capsule prompt pill (`pill_height::PROMPT`); consolidate pill/push variants over time instead of multiplying button structs.

### Rows & Lists
1. **`MenuRow`** (`primitives/controls/menu.rs`): every clickable row inside a `popover` / `glass_panel`. Includes `Role::MenuItem`, keyboard focus, optional icon/checkmark slot alignment, trailing shortcut, detail line, and destructive tone. **Never pass `.glass_fill(...)` inside a glass popover.**
2. **`ListRow`** (`primitives/list.rs`): selectable rows in Settings, History, Bookmarks, Downloads, and side panels. **Adopt `ListRow` instead of writing bespoke `.on_click()` row `div()`s.**
3. **`virtual_list`** (`primitives/virtual_list.rs`): any list that can exceed ~50 items (tabs, history, bookmarks, downloads, search results).

### Forms & Indicators (`primitives/controls/forms.rs` & `buttons.rs`)
- **`Toggle`**, **`Checkbox`**, **`radio()`**, **`Slider`**, **`Segmented`**, **`PopUp`**, **`Swatch`**
- **`field_box(p)`**, **`text_field_box(p, invalid)`**, **`multiline_field_box(p, invalid)`**, **`search_field_box(p)`**, **`bare_search_field(p)`**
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

Automated checks run via `scripts/lint-patterns.sh --test` (`tools/lint-rules/rules/*.yml`, ported from Outtrue / `interfaces.dev/magazine/lint-rules` for GPUI) and `crates/ardia-ui/src/tests/`:

- **Accessibility (`tools/lint-rules/rules/`)**: `aria-label-needs-role`, `icon-button-label`, `reveal-on-focus`, `descriptive-link-text`.
- **Layout & Typography**: `flex-text-without-min-width`, `complete-truncation`, `no-squashed-icons`, `smart-punctuation`.
- **Tokens & Motion**: `no-raw-text-size`, `no-raw-rounded-literal` (warn), `no-raw-box-shadow`, `no-raw-color-literal` (warn), `spring-tokens`, `squared-alpha`.
- **Liquid Glass & Primitives**: `no-glass-on-glass`, `no-hardcoded-glass`, `no-raw-glass-outside-primitives`, `one-way-primitive-imports`.
- **Runtime & Visual Suites (`crates/ardia-ui/src/tests/`)**:
  - `ui_consistency.rs`: forbids literal `.rounded(px(>=4))` and UK `'colour'` spelling in production `crates/ardia-ui/src/`.
  - `visual_invariants.rs`: checks WCAG contrast (`>= 4.5:1` text, `>= 3.0:1` UI) across 10 extreme saturated themes + horizontal/viewport containment.
  - `ui_invariants.rs` & `a11y_labels.rs`: checks AX roles, labels, and UI invariants.

When fixing a class of UI drift, add a rule in `tools/lint-rules/rules/` (with valid/invalid tests in `tools/lint-rules/tests/`) or a guard in `ui_consistency.rs` in the same PR so the drift cannot return.
