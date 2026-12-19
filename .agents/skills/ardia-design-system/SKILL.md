---
name: ardia-design-system
description: Design system, component discipline, token usage, and Liquid Glass on/off architecture for Ardia's GPUI desktop app (`crates/ardia-ui`, `crates/ardia-theme`). Use whenever building, reviewing, or refactoring any UI view, control, popover, sheet, toolbar, sidebar element, or glass surface in Ardia, or when deciding whether to use Liquid Glass vs. vibrancy vs. solid chrome. For motion curves and animation mechanics use `animate` or `review-animations`; for general Apple HIG philosophy use `apple-design`; for UI verification captures use `verify-ui`.
---

# Ardia Design System

Ardia combines **Dia's calm visual polish** with **Arc's spatial sidebar** on a custom **Rust + GPUI + Chromium** stack. The chrome gets out of the way of the page: every surface sits on one elevation tier, every control comes from one shared primitive, every number comes from `ardia-theme`, and **Liquid Glass is a scarce floating-navigation material — never wallpaper**.

## Core Doctrine (Non-Negotiable)

1. **One Primitive Per Role.** Never hand-roll a button, popover shell, dialog, menu row, list row, tooltip, or input with raw `div().on_click(...)`. If `crates/ardia-ui/src/primitives/` lacks a needed variant, extend the primitive once and reuse it everywhere; never create a one-off copy beside it.
2. **One Source of Truth for Values.** Never write raw `rgb()`, `rgba()`, `hsla()`, `black().opacity()`, `white().opacity()`, raw `BoxShadow { ... }`, raw `.rounded(px(>=4))`, or raw `.text_size(px(...))` in feature views. Route every color through `Palette` / `ColorRoles`, every dimension through `ardia_theme::tokens` or `ardia_theme::layout`, and every radius through `radius::*()` or `concentric(outer, inset)`.
3. **Liquid Glass Follows the Navigation-vs-Content Split.** Liquid Glass (`NSGlassEffectView`) is **only** for the floating navigation/control layer above content (floating panels, popovers, command bar, floating sidebar, and opt-in glass frame chrome). **Never stack glass on glass**, never put glass on content/high-density list rows/20px tooltips/tiny close buttons, and never hardcode `glass = true`.
4. **Glass Off Must Look First-Class, Not Broken.** Glass-off mode is a complete, deliberate aesthetic (solid/vibrancy Dia chrome with crisp hairlines and calm elevation), never "glass with blur deleted." Every floating surface must resolve through a single surface helper that handles **Glass On**, **Glass Off**, **Reduce Transparency**, **Increase Contrast**, and **non-macOS** cleanly.
5. **Motion Follows Frequency.** High-frequency actions (tab row hover, tab close, pinned tiles, folders/groups, toolbar buttons, menus, command bar, tab switches) are instant and tactile with **zero bounce, zero squish, zero overshoot**. Rare large transitions (floating sidebar 150 ms ease-out reveal/hide, sheets, profile switcher, onboarding) may use soft curves and glass.
6. **Delete Old Styling When Migrating.** When touching an inconsistent view, rebuild it on the canonical primitive and delete its bespoke styling and dead tokens instead of leaving two patterns side by side.
7. **Zero Comments in Code.** Follow Ardia's hard rule (`node apps/browser/src/conventions.test.mjs`): name types, tokens, and helpers so code reads itself without comments.

## Pick a Variant, Never Restyle

A call site may add only layout to a shared primitive: size, flex, margin and position. Colour, type, padding, shape, borders, shadows, opacity and hover or press states come from the primitive's variant or size.

1. **Pick a variant.** Choose the kind and size that fits (`ButtonKind`, `icon_button::*`, `SheetSize`).
2. **A generic look becomes a variant.** If no variant fits and other features could use the look, add the variant to the primitive once and show it in Design System.
3. **Feature looks stay in the feature.** A look only one feature uses lives in that feature's own component, built from tokens and roles.
4. **Layout goes on the parent.** Wrap the primitive in a `div()` for spacing or placement instead of chaining style onto it.

The `no-restyle-primitive` lint rule enforces this as an error, after `::new` and every other associated constructor of a primitive, and on the styled `base` passed to `IconButton::toolbar_surface_on`. Behavior-only shells (`PushButton::target`, `press_target`, `on_press`, `surface`, `choice`, `Dialog::layer`) carry no look and are exempt. The changed-line check rejects new restyles even in files listed in `tools/lint-rules/pending.txt`. Pick an existing variant or add the missing one.

## Migrate a user-facing flow

Choose a frequent action whose presentation code serves several entry points. Trace the action from the visible trigger to the host that draws it. Record which parts already use shared components, which layer owns the material, and which fallback runs when native presentation is unavailable.

Migrate the controls and the eligible glass shell together. Keep Settings cards and list content solid. For a select, use `Select::new(...).native_menu(host)` with its `PopUp` trigger, or preserve the existing anchored `pop_up_menu::show_choices_at` path. Retain keyboard navigation, checked choices, dismissal and the GPUI fallback.

Start with [Site Controls and Downloads](references/refactor-playbook.md#site-controls-and-downloads) when both need work. Their macOS host is shared. A gallery example or a background window can exercise different code from the foreground browser.

## Decision Gate (Run Before Writing Any UI)

Answer these 5 gates in order before adding or editing UI code:

### Gate 1: Which Elevation Layer Does This Surface Belong To?

Ardia has exactly **4 layers**, back to front. Nothing outside Layer 2–3 casts a drop shadow.

| Layer | What Lives Here | Glass OFF Material | Glass ON Material | Depth / Edge |
| --- | --- | --- | --- | --- |
| **0. Window Frame** | Sidebar ground, window border, horizontal tab strip ground | Profile backdrop (`BackdropDriver`: solid/gradient/grain or subtle vibrancy) | Window backdrop + optional subtle glass tint; **no** glass in native fullscreen | None |
| **1. Content & Page** | Web page card, internal pages (Settings, History, Downloads, Bookmarks, Reader), grouped sections inside panels | Opaque `p.card` / `p.panel` / `p.group_fill` | **ALWAYS SOLID** — never Liquid Glass | Concentric corner (`PageFrame`), quiet `card_edge` hairline |
| **2. Resting / Active Controls** | Selected tab card, pinned tiles, toolbar buttons, URL pill, form controls, rows inside panels | Semantic washes (`tab_selected`, `toolbar_hover`, `control`, `row_hover`) | **Solid/wash on chrome**; grouped `Clear` glass **only** for discrete top-level chrome pills/tiles on Layer 0 — **never** inside Layer 3 panels | Hairline or subtle contact lift; never soft shadow under 0.5 alpha glass |
| **3. Floating Overlays** | Popovers, menus, command bar, find bar, floating/peek sidebar, sheets, dialogs, toasts | `popover_material` (`NSVisualEffectView::Menu` + `popover_tint`) for popovers/menus; solid `p.panel` for dialogs/sheets; `HudWindow` for toasts | Single **`LiquidGlassStyle::Regular`** shell (`glass_panel` / `panel_surface`) over a `page_hole`; **frosted** (not refractive Liquid Glass) for floating sidebar over readable text | Single hairline + tokenized `shadow::*` (`shadow_outside_only()` on glass) |

### Gate 2: Should This Element Use Liquid Glass?

Use `primitives::glass::GlassRole` for Ardia tint values. Control, Popover, Command, Sheet and Sidebar describe the foreground task. The values describe Ardia's color layer, separate from the native material. Let AppKit manage the system appearance and native menus. Keep state-dependent control colors, respect Reduce Transparency and Increase Contrast, and leave content cards solid. Compare the roles in Design System → Calibration with `scripts/ui-preview.mjs glass`.

Use this hard pass/fail test whenever `p.glass` / `look.glass` is true:

- **YES — Use Liquid Glass (`Regular`):**
  - Top-level floating surfaces over the page: popovers (`glass_panel` / `popover`), command bar, find bar, sheets/dialogs (`panel_surface`), toasts, detached mini-player shell, AI plugin composer & user message bubbles.
  - The search field at the top of a window's navigation sidebar (the Settings nav search, matching macOS System Settings): `GlassRole::Command` through `glass_surface_styled`, solid `search_field_box` when glass is off. The nav rows under it and the content pane stay solid.
- **YES — Use Liquid Glass (`Clear`, grouped):**
  - *Only* discrete, coarse top-level chrome objects sitting directly on Layer 0 window frame (e.g., pinned favorite tiles grouped in `PINNED_GRID_GLASS_GROUP`, floating URL/omnibox capsule).
  - The sidebar tab hover card's action tiles (Pin, Bookmark, Split, PiP): `ActionTile::glass(look)` with `GlassStates::TILE`, so they match the pinned tiles they act on. Off in minimalism and when glass is off. This is the one sanctioned glass-on-glass case: two or three coarse tiles on a short-lived card. Site Controls tiles, menu rows and dialog buttons stay solid.
- **NO — NEVER Use Liquid Glass (Use Solid/Wash Tokens Instead):**
  - **Anything inside a glass panel or popover** (menu rows, downloads rows, site-controls tiles/rows, buttons inside dialogs/sheets). The tab hover card's action tiles above are the one exception. Stacking `NSGlassEffectView` or faux `surface_glass` inside a `glass_panel` destroys contrast, muddies refraction, and hurts GPU cost.
  - **High-density scrolling lists & tab rows** (vertical sidebar tab rows, history/bookmarks/downloads rows, settings lists). Use crisp washes (`tab_hover`, `tab_selected`, `row_hover`, `row_selected`).
  - **Tiny controls (`<= 24px`) and micro-overlays**: tooltips (`TooltipView`), `CloseButton`, badges, keycaps, checkboxes, toggles, steppers, resize handles.
  - **Web content & internal pages**: page card, Settings/History/Bookmarks/Downloads content bodies, Reader view. The nav-sidebar search field above is the one exception.
  - **Full-screen window ground** (nothing sits behind the window to refract) and **Reduce Transparency / Increase Contrast / non-macOS** (automatic solid/vibrancy fallback).
  - **Sliding/floating sidebar over a webpage**: prefer **frosted blur + strong tint cover** rather than raw refractive Liquid Glass so page text underneath does not distort behind tab titles.

For the full surface-by-surface on/off matrix and GPUI Metal/AppKit glass traps, read [references/liquid-glass.md](references/liquid-glass.md).

### Gate 3: Which Canonical Primitive Owns This Element?

Pick the single blessed primitive from `crates/ardia-ui/src/primitives/` before writing a `div()`:

| UI Need | Canonical Primitive | Do NOT Build Instead |
| --- | --- | --- |
| Icon-only action button | `IconButton::new(id, icon, p).size(icon_button::*)` | Custom `div().size(px(...)).on_click(...)` |
| Standard action / form button | `PushButton::new(id, label, p).kind(kind)` (`Plain`, `Primary`, `Destructive`, `Link`) | One-off styled pill/box button or `PillButton` in dialogs/settings |
| Inline link / subtle text action | `PushButton::new(id, label, p).kind(ButtonKind::Link)` | Unstyled clickable text `div()` |
| Close / dismiss `×` button | `CloseButton::new(id, p)` (solid/scrim, no glass on tiny `×`) | Inline `Icon::XMark` click handler |
| Floating menu / popover container | `popover(id, p.glass, popover_width::*, p)` or `glass_panel(id, p.glass, radius::card(), p)` | Raw `liquid_glass()`, raw `visual_effect()`, or hardcoded `glass = true` |
| Modal dialog / sheet | `Dialog::new` / `Dialog::sheet` + `panel_surface` (`SheetSize::Xs..Xl`) | Custom centered overlay card with bespoke scrim |
| Menu item inside a popover | `MenuRow::new(id, title, p)` (plain hover/selected wash — **no** `.glass_fill()`) | Custom flex row inside popover or glass-on-glass row |
| Selectable list item (pages/panels) | `ListRow::new(id, p)` | Bespoke hover-tracked `div()` per page |
| Form controls | `Toggle`, `Slider`, `Segmented`, `Checkbox`, `radio()`, `Select`, `PopUp`, `field_box` / `text_field_box` / `search_field_box` | Custom switches, selects, or input borders |
| Tooltip | `tooltip(text, p)` (a `TooltipView` on a solid high-contrast plate, never Liquid Glass); `tooltip_above_plate_raw(text, p)` only where a GPUI tooltip cannot attach | A hand-built tooltip plate |
| Context / native popup menu | Native `NSMenu` via `primitives/pop_up_menu.rs` | Custom GPUI fake menu when native macOS menu belongs |
| Dividers & section headers | `separator(p)`, `section_label(text, p)`, `edge_fade` for scroll boundaries | Raw `h(px(1.)).bg(...)` lines between unrelated sections |

For full token values, sizes, and component APIs, read [references/primitives-and-tokens.md](references/primitives-and-tokens.md).

### Gate 4: Are All Tokens & Geometry Exact?

- **Spacing**: `space::XXS` (2), `XS` (4), `S` (6), `M` (8), `ML` (10), `L` (12), `XL` (16), `XXL` (20), `XXXL` (24), `HUGE` (32).
- **Radii (5 roles, named like the iPhone's `CornerTier`)**: `radius::badge()` 4 (marks, chips, preview panes), `radius::control()` 8 (buttons, fields; `field()` returns it), `radius::card()` 12 (cards, tiles, popovers, menus), `radius::PANEL` 16 (large floating panels: tab search, tab switcher, Little Search, alerts; a constant with no theme key), `radius::sheet()` 16 (modal dialogs and sheets), and `capsule(h)` for pills. `radius::toolbar()` 8 is the toolbar plate role. Values are plain `f32`s in `ardia_theme::tokens::radius` with no GPUI types; the function forms follow a custom theme look. Nested surfaces use `concentric(outer, inset)`. For nested tab and sidebar icon buttons, use `icon_button::nested_radius(outer, inset, side)` so larger text cannot flatten their corners. Never invent intermediate radii; a surface that needs one (a Dia-measured shape, a window corner) names it in `ardia_theme::layout`, as `layout::sidebar::ROW_RADIUS` (10, Dia's tab rows, pinned tiles and `radius::chrome()`) does. Never leave internal page roots with square `.bg(...)` over rounded `PageFrame` bottom corners (GPUI's `overflow_hidden()` is a rectangular `ContentMask`, not a rounded clip).
- **Typography**: `TextRole` (`primitives/tokens/typography.rs`) and `type_size::badge()` (9), `tiny()` (10), `caption()` (11), `small()` (12), `body()` (13), `title()` (15), `large()` (17), `display()` (22), `hero()` (26), with matching `line_height::*()`. Never invent intermediate point sizes (`12.5`, `13.5`, `14`).
- **Elevation (3 shadcn-style tiers)**: Flat (hairline border only, no shadow: cards, grouped sections, inputs), Floating (`shadow::POPOVER`: menus, popovers, hover cards, toasts; tooltips and small page buttons use `shadow::CONTACT`, HUDs `shadow::HUD`, the floating sidebar `shadow::FLOATING_SIDEBAR`), Overlay (`shadow::DIALOG`: modal dialogs, sheets, command bar). Remember GPUI's `BoxShadow.blur_radius` equals `CALayer.shadowRadius` 1:1 (never double), and glass elements must use `.shadow_outside_only()`.
- **Accessibility & Contrast**: Every interactive element has an ID + `Role` (and `.aria_pressable()` if driven by `on_mouse_down`). Text >= 4.5:1, UI controls >= 3.0:1 across **all 10 saturated themes** in `visual_invariants.rs` plus `Increase Contrast` and `Reduce Transparency`.
- **US English Copy**: Always `"color"`, `"behavior"`, `"center"`.

### Gate 5: Multi-Mode & Real-Path Verification

Name the renderer you verified. For native materials, check the actual backing on a supported Mac and compare the same action with glass disabled. Exercise resize and fullscreen transitions while the panel is open. Check alignment to its trigger, dismissal, focus return and stale glass after closing. Follow the [verification guide](../../guides/verification.md) for scratch windows and native surfaces. If only the fallback ran, report native verification as pending.

Cover the relevant combinations below.
- **Glass ON** vs. **Glass OFF** (plus Reduce Transparency & Increase Contrast)
- **Light** vs. **Dark** vs. **Saturated custom profile theme** (e.g., bright green/yellow/white/black)
- **Vertical tabs** (docked & floating/peek) vs. **Horizontal tabs** (`simple` & `genius`) vs. **Minimalism on/off**
- **Nested tab groups** & **Split view**
- Use CI or the local checks in the repository guide. Include gallery coverage for new shared controls and attach real before/after video before landing visible changes.

## Forbidden Anti-Patterns (Fail Review Immediately)

| Anti-Pattern | Why It Breaks Consistency | Required Fix |
| --- | --- | --- |
| `stateful_glass(..., GlassBacking::Native)` inside a `glass_panel` | Double-refracting glass-on-glass; wrecks legibility and GPU frame time | Use plain `p.menu_hover` / `p.row_hover` / `p.row_selected` wash |
| `stateful_glass_in` mounting 3 stacked `liquid_glass()` views (`rest`/`lit`/`pressed`) | Triples native `NSGlassEffectView` allocation per control | Reserve native glass for container/coarse tile; drive hover/press via wash overlay or single glass tint |
| `glass_panel(id, true, ...)` hardcoded `true` | Leaks Liquid Glass when the user turned Glass OFF | Always pass `p.glass` / `look.glass` |
| Raw `gpui::liquid_glass()` or `gpui::visual_effect()` in feature files | Diverges in tint, corner radius, shadow, and glass-off fallback | Route through `glass_panel`, `popover`, or `panel_surface` |
| Adding a new feature-specific field to `ColorRoles` / `Palette` (`foo_button_hover`) | Bloats the 100+ field `Palette` with one-off colors | Reuse semantic roles (`control*`, `panel*`, `row_*`, `text_*`, `accent`) |
| Building a new `div().on_click(...)` button or row | Breaks keyboard focus, a11y roles, hover/press feel, and sizing | Use `IconButton`, `PushButton`, `MenuRow`, or `ListRow` |
| Soft `BoxShadow` without `.shadow_outside_only()` under translucent glass | Darkens glass by `~shadow_alpha / 2` and inverts light tiles | Always pair translucent glass with `.shadow_outside_only()` |
| Calling `Instant::now()` in sidebar/UI motion | Breaks deterministic films and flakes parallel tests | Use `sidebar::motion_clock::now()` |

## Refactoring Existing Messy Views

When cleaning up one-off components, duplicated panels, or Liquid Glass imbalance in existing Ardia code, follow the prioritized migration order and guard-tightening plan in [references/refactor-playbook.md](references/refactor-playbook.md).
