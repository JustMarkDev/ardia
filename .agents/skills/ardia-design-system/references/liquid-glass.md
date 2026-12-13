# Liquid Glass On vs. Off Architecture

## The Core Rule (Apple HIG + Browser Craft)

Liquid Glass (`NSGlassEffectView`) is a **floating navigation and control material** that separates transient browser chrome from the webpage underneath. It is **not** a universal texture for buttons, rows, cards, or tooltips.

Three principles govern Ardia's glass balance (synthesized from Apple HIG Liquid Glass, Dia parity, and the cleanest Arc alternatives like Zigzag, Search, and Zephium):

1. **Strict Layer Separation:** Only the **floating layer** (and optionally coarse top-level chrome on the window frame) wears Liquid Glass. The **content layer** (webpages, Settings, History, Downloads, Bookmarks, Reader, grouped cards) is **always solid**.
2. **Never Stack Glass on Glass:** If a parent container is already Liquid Glass (`glass_panel` / `popover` / `panel_surface`), **zero children inside it** may render `liquid_glass()`, `control_glass()`, `stateful_glass()`, or faux `surface_glass()`. Children inside glass use clean, high-contrast neutral washes (`p.menu_hover`, `p.popover_row_pressed`, `p.row_selected`, `p.control`).
3. **One Toggle Must Not Glassify Every Pixel:** `GlassLook` should distinguish **pane/overlay glass** (floating surfaces) from **control glass** (coarse chrome objects), rather than turning every hover row, button, and tooltip into an `NSGlassEffectView`.

---

## Surface-by-Surface On vs. Off Matrix

| Surface | Layer | Liquid Glass ON | Liquid Glass OFF | Reduce Transparency / Non-macOS |
| --- | --- | --- | --- | --- |
| **Window / Docked Sidebar Ground** | 0 (Frame) | Window backdrop (`BackdropDriver`: subtle translucency/tint + grain); **disabled in native fullscreen** (nothing behind window) | Opaque/themed profile backdrop (`BackdropDriver`) | Solid profile/theme ground |
| **Floating / Peek Sidebar** | 3 (Floating over page) | **Frosted vibrancy** + strong space tint cover (high legibility; do **not** use clear refractive Liquid Glass that warps webpage text behind tab titles) | Opaque/frosted themed card + `shadow::PEEK` + hairline | Solid themed card + hairline + `shadow::PEEK` |
| **Web Page Card** | 1 (Content) | **Solid** opaque card, concentric radius (`PageFrame`) | **Solid** opaque card, concentric radius (`PageFrame`) | **Solid** |
| **Internal Pages (Settings, History, Downloads, Bookmarks, Reader)** | 1 (Content) | **Solid** `p.panel` / `p.card` + `p.group_fill` cards (optional subtle tinted sidebar rail only) | **Solid** `p.panel` / `p.card` + `p.group_fill` cards | **Solid** |
| **Popovers & Menus** (Site Controls, Downloads, Group Panel, Extensions, Live Feed, Personalize, Icon Picker) | 3 (Floating) | Single **`glass_panel`** (`LiquidGlassStyle::Regular` + `p.glass_panel_tint` + `page_hole` + `shadow_outside_only()`); **plain wash rows inside** | `popover_material` (`NSVisualEffectView::Menu` + `popover_tint`) + `0.5px` `popover_border` + `shadow::POPOVER` | Solid `p.popover_fill` + `0.5px` `popover_border` + `shadow::POPOVER` |
| **Command Bar / Omnibox Overlay / Tab Switcher** | 3 (Floating) | Single **`glass_panel`** (`Regular` + `page_hole`); **plain wash rows & focus pills inside** | `popover_material` or solid `p.command_panel` + `command_border` + `shadow::POPOVER` | Solid `p.command_panel` + hairline + shadow |
| **Find Bar** | 3 (Floating) | Single **`glass_panel`** (`Regular` + `page_hole`); plain `IconButton`s inside | `popover_material` + hairline + `shadow::POPOVER` | Solid `p.popover_fill` + hairline |
| **Modal Dialogs & Sheets** (`Dialog`, `panel_surface`) | 3 (Floating) | Single **`panel_surface`** (`Regular` glass over dimming `p.scrim`, or high-opacity `Regular` tint so form text stays >= 7:1 contrast) | Solid `p.panel` + `0.5px` `panel_border` + `shadow::DIALOG`/`SHEET` over `p.scrim` | Solid `p.panel` + `1px` border + shadow |
| **Toasts** | 3 (Floating) | Single **`liquid_glass_shell`** capsule (`Regular`) | `VisualEffectMaterial::HudWindow` + `p.toast_fill` + hairline | Solid `p.toast_fill` + hairline |
| **Sidebar Tab Rows (Vertical)** | 2 (Chrome) | **NO GLASS.** Solid/wash `tab_hover`, `tab_pressed`, `tab_selected` card with hairline | Identical washes & selected card | Identical (boosted contrast in High Contrast) |
| **Pinned Favorite Tiles (Layer 0 Chrome)** | 2 (Chrome) | *Optional* single grouped `Clear` glass (`PINNED_GRID_GLASS_GROUP`), **never** 3 stacked views per tile; hover/press via lightweight wash overlay | `pinned_resting` + `0.5px` `pinned_resting_stroke`, `pinned_selected_fill` | Solid resting/selected fill + stronger stroke |
| **Horizontal Tab Strip Tabs** | 2 (Chrome) | Active tab = clean lifted card (`tab_selected`) or single `Clear` glass pill; inactive tabs = **NO GLASS** (plain hover wash only) | Active tab card + inactive hover wash | Solid active tab card + border |
| **Toolbar Icon Buttons, URL Pill, Row Buttons** | 2 (Chrome) | **NO GLASS.** Plain transparent rest + `toolbar_hover` / `toolbar_pressed` wash | Identical | Identical |
| **Rows & Tiles Inside Popovers** (Downloads rows, Site Controls tiles, Group Panel rows, MenuRows) | Inside Layer 3 | **FORBIDDEN.** Never `GlassBacking::Native` and never `GlassBacking::Surface`. Plain `menu_hover` / `row_selected` / `control` washes only | Plain `menu_hover` / `row_selected` / `control` washes | Plain high-contrast fills |
| **Tooltips & Hover Cards** | Micro-overlay | **NO GLASS** on `<= 24px` tooltips (solid high-contrast `tooltip_fill` + `tooltip_text` so 11pt text stays razor-sharp). Hover cards use solid `p.panel` or match `glass_panel` consistently (pick one; never half-and-half) | Solid `tooltip_fill` / `p.panel` | Solid high-contrast fill + border |
| **Close Buttons (`CloseButton`), Badges, Keycaps, Toggles, Checkboxes** | Micro-control | **NO GLASS.** Use `toolbar_hover` (panel), `CLOSE_ON_ART` scrim (art/video), or `hud_close_fill` (HUD) | Identical | Identical |
| **AI Plugin Chat** (plugin only) | Plugin | **Only** user message bubbles and composer use Liquid Glass; AI answers and timeline run full width with **no background** | Tinted neutral user bubbles + solid composer surface | Solid composer + bordered user bubbles |

---

## GPUI / macOS Technical Rules for Glass

1. **Always punch a `page_hole(radius)`** on every floating surface (`glass_panel`, `panel_surface`, tooltips, menus) that can overlap the native Chromium/WebKit `NSView` web content.
2. **Always pair translucent glass with `.shadow_outside_only()`.** GPUI paints `BoxShadow` underneath its own quad; under `0.5` translucent glass (`Underlay::view_alpha`), an unmasked shadow darkens the glass interior by `~shadow_alpha / 2` and can invert light tiles.
3. **Never place a blur behind the opaque web page card.** Like Search's `GlassPanes`, avoid forcing WindowServer to re-blur the full webpage rect on every scroll frame behind an opaque page card.
4. **Never mount multiple `liquid_glass()` views per control for hover/press states.** `stateful_glass_in` toggling `opacity(0.)`/`opacity(1.)` across `glass-rest`, `glass-lit`, and `glass-pressed` allocates up to 3 `NSGlassEffectView`s per widget. Use one glass backing at most (only where allowed) and drive hover/press via a plain painted wash child on top.
5. **Respect `Reduce Transparency`, `Increase Contrast`, and `window.liquid_glass_available()`.** Never hardcode `true` for glass (see `bookmarks_bar/dialog.rs:615` bug). Route every glass check through `look.glass` / `p.glass` which must factor in `liquid_glass_available() && settings.liquid_glass_enabled() && !reduce_transparency`.
6. **Keep foreground text vibrant and readable over glass.** Never drop text below 4.5:1 (3.0:1 for large UI icons) on glass; tint the glass underlay (`panel_glass_tint`), never wash out foreground text.

---

## Known Glass Imbalances in Ardia Today (Fix When Touching)

- `crates/ardia-ui/src/bookmarks_bar/dialog.rs:615`: passes hardcoded `true` to `glass_panel("bookmark-prompt", true, ...)` — ignores Glass OFF.
- `crates/ardia-ui/src/popovers/downloads.rs:273, 1031`: puts `GlassBacking::Native` on rows *inside* a glass popover (glass-on-glass).
- `crates/ardia-ui/src/site/parts.rs:751, 945`: puts `GlassBacking::Native` on tiles and rows *inside* `site-controls` glass popover (glass-on-glass).
- `crates/ardia-ui/src/sidebar/group_list/panel.rs:526` & `crates/ardia-ui/src/window/page_overlays.rs:1532, 1610`: put painted `GlassBacking::Surface` on `MenuRow`s inside `glass_panel` (faux glass on real glass).
- `crates/ardia-ui/src/primitives/controls/surfaces.rs:166`: puts `LiquidGlassStyle::Regular` on 20px `TooltipView` while `tooltip_above_plate` is solid.
- `crates/ardia-ui/src/primitives/controls/buttons.rs:1043`: puts `LiquidGlassStyle::Regular` on 23px `CloseLook::Hud`.
- `crates/ardia-ui/src/sidebar/tab_switcher/{variant_loupe,variant_deck,motion}.rs` & `onboarding/parts.rs`: call raw `liquid_glass()` directly with hand-rolled `surface_glass()` fallbacks instead of a shared surface primitive.
- `crates/ardia-ui/src/bookmarks_bar/menus.rs:379`: uses raw `gpui::visual_effect(VisualEffectMaterial::Menu)` bypassing `glass_panel`.
- `crates/ardia-ui/src/primitives/glass.rs:44`: `GlassLook::of()` sets `controls = glass` and `panes = glass` from one boolean with no separation between floating overlays and chrome controls.
