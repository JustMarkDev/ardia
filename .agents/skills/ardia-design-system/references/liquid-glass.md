# Liquid Glass On vs. Off Architecture

## The Core Rule (Apple HIG + Browser Craft)

Liquid Glass (`NSGlassEffectView`) is a **floating navigation and control material** that separates transient browser chrome from the webpage underneath. It is **not** a universal texture for buttons, rows, cards, or tooltips.

Three principles govern Ardia's glass balance (synthesized from Apple HIG Liquid Glass, Dia parity, and the cleanest Arc alternatives like Zigzag, Search, and Zephium):

1. **Strict Layer Separation:** Only the **floating layer** (and optionally coarse top-level chrome on the window frame) wears Liquid Glass. The **content layer** (webpages, Settings, History, Downloads, Bookmarks, Reader, grouped cards) is **always solid**.
2. **Never Stack Glass on Glass:** If a parent container is already Liquid Glass (`glass_panel` / `popover` / `panel_surface`), **zero children inside it** may render `liquid_glass()`, `control_glass()`, `stateful_glass()`, or faux `surface_glass()`. Children inside glass use clean, high-contrast neutral washes (`p.menu_hover`, `p.popover_row_pressed`, `p.row_selected`, `p.control`). The one exception is the sidebar tab hover card's action tiles, which wear `GlassStates::TILE` glass through `ActionTile::glass` to match the pinned tiles they act on.
3. **One Toggle Must Not Glassify Every Pixel:** `GlassLook` should distinguish **pane/overlay glass** (floating surfaces) from **control glass** (coarse chrome objects), rather than turning every hover row, button, and tooltip into an `NSGlassEffectView`.

---

## Surface-by-Surface On vs. Off Matrix

| Surface | Layer | Liquid Glass ON | Liquid Glass OFF | Reduce Transparency / Non-macOS |
| --- | --- | --- | --- | --- |
| **Window / Docked Sidebar Ground** | 0 (Frame) | Window backdrop (`BackdropDriver`: subtle translucency/tint + grain); **disabled in native fullscreen** (nothing behind window) | Opaque/themed profile backdrop (`BackdropDriver`) | Solid profile/theme ground |
| **Floating / Peek Sidebar** | 3 (Floating over page) | **Frosted vibrancy** + strong space tint cover (high legibility; do **not** use clear refractive Liquid Glass that warps webpage text behind tab titles) | Opaque/frosted themed card + `sidebar::peek_backdrop::panel_shadow` + hairline | Solid themed card + hairline + `peek_backdrop::panel_shadow` |
| **Web Page Card** | 1 (Content) | **Solid** opaque card, concentric radius (`PageFrame`) | **Solid** opaque card, concentric radius (`PageFrame`) | **Solid** |
| **Internal Pages (Settings, History, Downloads, Bookmarks, Reader)** | 1 (Content) | **Solid** `p.panel` / `p.card` + `p.group_fill` cards (optional subtle tinted sidebar rail only); the nav-sidebar search field wears `GlassRole::Command` glass, as in macOS System Settings | **Solid** `p.panel` / `p.card` + `p.group_fill` cards | **Solid** |
| **Popovers & Menus** (Site Controls, Downloads, Group Panel, Extensions, Live Feed, Personalize, Icon Picker) | 3 (Floating) | Single **`glass_panel`** (`LiquidGlassStyle::Regular` + `p.glass_panel_tint` + `page_hole` + `shadow_outside_only()`); **plain wash rows inside** | `popover_material` (`NSVisualEffectView::Menu` + `popover_tint`) + `0.5px` `popover_border` + `shadow::POPOVER` | Solid `p.popover_fill` + `0.5px` `popover_border` + `shadow::POPOVER` |
| **Command Bar / Omnibox Overlay / Tab Switcher** | 3 (Floating) | Single **`glass_panel`** (`Regular` + `page_hole`); **plain wash rows & focus pills inside** | `popover_material` or solid `p.command_panel` + `command_border` + `shadow::POPOVER` | Solid `p.command_panel` + hairline + shadow |
| **Find Bar** | 3 (Floating) | Single **`glass_panel`** (`Regular` + `page_hole`); plain `IconButton`s inside | `popover_material` + hairline + `shadow::POPOVER` | Solid `p.popover_fill` + hairline |
| **Modal Dialogs & Sheets** (`Dialog`, `panel_surface`) | 3 (Floating) | Single **`panel_surface`** (`Regular` glass over dimming `p.scrim`, or high-opacity `Regular` tint so form text stays >= 7:1 contrast) | Solid `p.panel` + `0.5px` `panel_border` + `shadow::DIALOG`/`SHEET` over `p.scrim` | Solid `p.panel` + `1px` border + shadow |
| **Toasts** | 3 (Floating) | Single **`Palette::toast_panel`** shell (Popover role, `Regular`); never call `liquid_glass_shell` directly | `VisualEffectMaterial::HudWindow` + `p.toast_fill` + hairline | Solid `p.toast_fill` + hairline |
| **Sidebar Tab Rows (Vertical)** | 2 (Chrome) | **NO GLASS.** Solid/wash `tab_hover`, `tab_pressed`, `tab_selected` card with hairline | Identical washes & selected card | Identical (boosted contrast in High Contrast) |
| **Pinned Favorite Tiles (Layer 0 Chrome)** | 2 (Chrome) | *Optional* single grouped `Clear` glass (`PINNED_GRID_GLASS_GROUP`), **never** 3 stacked views per tile; hover/press via lightweight wash overlay | `pinned_resting` + `0.5px` `pinned_resting_stroke`, `pinned_selected_fill` | Solid resting/selected fill + stronger stroke |
| **Horizontal Tab Strip Tabs** | 2 (Chrome) | Active tab = clean lifted card (`tab_selected`) or single `Clear` glass pill; inactive tabs = **NO GLASS** (plain hover wash only) | Active tab card + inactive hover wash | Solid active tab card + border |
| **Toolbar Icon Buttons, URL Pill, Row Buttons** | 2 (Chrome) | **NO GLASS.** Plain transparent rest + `toolbar_hover` / `toolbar_pressed` wash | Identical | Identical |
| **Rows & Tiles Inside Popovers** (Downloads rows, Site Controls tiles, Group Panel rows, MenuRows) | Inside Layer 3 | **FORBIDDEN.** Never `GlassBacking::Native` and never `GlassBacking::Surface`. Plain `menu_hover` / `row_selected` / `control` washes only | Plain `menu_hover` / `row_selected` / `control` washes | Plain high-contrast fills |
| **Tooltips & Hover Cards** | Micro-overlay | **NO GLASS** on `<= 24px` tooltips (solid high-contrast `tooltip_fill` + `tooltip_text` so 11pt text stays razor-sharp). Tab hover cards (page card, mini player, calendar) and group panels all use **`Palette::hover_panel`** at `radius::card()` (Popover role, non-occluding); the sidebar page card uses its named variant `Palette::sidebar_hover_panel`, which keeps the sidebar backdrop when glass is off | Solid `tooltip_fill` / `p.panel` | Solid high-contrast fill + border |
| **Close Buttons (`CloseButton`), Badges, Keycaps, Toggles, Checkboxes** | Micro-control | **NO GLASS.** Use `toolbar_hover` (panel), `CLOSE_ON_ART` scrim (art/video), or `hud_close_fill` (HUD) | Identical | Identical |
| **AI Plugin Chat** (plugin only) | Plugin | **Only** user message bubbles and composer use Liquid Glass; AI answers and timeline run full width with **no background** | Tinted neutral user bubbles + solid composer surface | Solid composer + bordered user bubbles |

---

## GPUI / macOS Technical Rules for Glass

1. **Always punch a `page_hole(radius)`** on every floating surface (`glass_panel`, `panel_surface`, tooltips, menus) that can overlap the native Chromium/WebKit `NSView` web content.
2. **Always pair translucent glass with `.shadow_outside_only()`.** GPUI paints `BoxShadow` underneath its own quad; under `0.5` translucent glass (`Underlay::view_alpha`), an unmasked shadow darkens the glass interior by `~shadow_alpha / 2` and can invert light tiles.
3. **Never place a blur behind the opaque web page card.** Like Search's `GlassPanes`, avoid forcing WindowServer to re-blur the full webpage rect on every scroll frame behind an opaque page card.
4. **Never mount multiple `liquid_glass()` views per control for hover/press states.** `stateful_glass_in` toggling `opacity(0.)`/`opacity(1.)` across `glass-rest`, `glass-lit`, and `glass-pressed` allocates up to 3 `NSGlassEffectView`s per widget. Use one glass backing at most (only where allowed) and drive hover/press via a plain painted wash child on top.
5. **Respect `Reduce Transparency`, `Increase Contrast`, and `window.liquid_glass_available()`.** Never hardcode `true` for glass. Route every glass check through `look.glass` / `p.glass` which must factor in `liquid_glass_available() && settings.liquid_glass_enabled() && !reduce_transparency`.
6. **Keep foreground text vibrant and readable over glass.** Never drop text below 4.5:1 (3.0:1 for large UI icons) on glass; tint the glass underlay (`panel_glass_tint`), never wash out foreground text.

---

## Verify the active material

- For [Site Controls and Downloads](refactor-playbook.md#site-controls-and-downloads), inspect both the AppKit host and the GPUI fallback. The matrix describes the intended appearance. A native `NSPopover` owns its own window and does not need a GPUI page cutout.
- Trace the resolved glass preference to the visible backing. A flag, tinted fill, blur, or glass on a child tile alone cannot establish that the panel uses native Liquid Glass. Check for an existing system effect before adding one.
- In GPUI, inspect `panel_shell` in `primitives/controls/surfaces.rs`. The `popover` and `surface_popover` variants use different backings. Preserve the appropriate one and test glass-off behavior. Keep the shell attached to the same bounds during motion.
- For tiny controls and dense rows, inspect hover and press states as well as idle rendering. Keep these states on the existing surface and respect Reduce Motion.
