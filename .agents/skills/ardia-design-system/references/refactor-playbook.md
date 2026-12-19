# Ardia design system migration playbook

Prioritize visible flows by frequency and shared implementation. Treat the examples below as inspection points. Check the current call sites before changing a component.

## Site Controls and Downloads

1. Open Site Controls from the address bar and Downloads from its toolbar or sidebar button. Trace `native_popover::present` in `crates/ardia-ui/src/window/browser_window.rs` and `native_popovers()` in `crates/ardia-app/src/coordinator/ui_host.rs`. When Downloads moves into or out of a screen corner, verify that only one renderer owns the panel and ordinary dismissal still fades. Background mode disables the native route even on a Mac with the popover shim.
2. Follow the glass flag, anchor, action IDs and dismissal events through `crates/ardia-ui/src/native_popover.rs` into `PopoverHost.makeController` in `crates/ardia-app/swift/popovers/Popovers.swift`. Compare how `SitePanel` and `DownloadsPanel` consume the flag. Inspect `Controls.swift` for individual tile effects. Verify the system popover backing before adding any effect. Reuse the system material when it already provides glass.
3. Share the material decision at the host. Keep one glass shell when enabled and supported. Keep permission rows, download progress, action tiles and buttons legible with ordinary hover, selection and press feedback. Use shared native controls in Swift and the corresponding design primitives in GPUI. Preserve the same actions and accessibility labels.
4. Exercise the GPUI fallback in `site/parts.rs` and `popovers/downloads.rs` under `crates/ardia-ui/src/`. Preserve the existing `glass_panel` and `popover` shells, clipping and web content cutouts. Replace bespoke controls only where the shared primitive preserves their interaction.
5. Check `crates/ardia-ui/src/tests/native_popovers.rs` for routing, anchoring and event coverage. Verify a permission change, a download action, a secondary menu and outside-click dismissal. Check the anchor during resize, fullscreen and interface scaling. Record which renderer was actually visible. Mock host tests verify messages and geometry, while a foreground scratch window verifies AppKit rendering.

## Apply the same approach elsewhere

- Trace shared entry points before prioritizing a large file. A click handler can belong to a legitimate drag target or a shared component. Inspect its behavior before replacing it.
- For anchored GPUI panels, reuse `glass_panel`, `popover` or `surface_popover`. For modal sheets, use `Dialog` and `panel_surface`. Keep the existing focus order, web content cutout, anchor and dismiss behavior.
- Use `ListRow` for ordinary selectable rows and `MenuRow` for menu actions. Preserve virtualization, secondary actions and keyboard selection. Use semantic colors, typography, spacing and shadows from the [primitive registry](primitives-and-tokens.md).
- For held controls, check Reduce Motion with the pointer down. For compact dialogs, check the smallest window at maximum interface scale with long translated text and several buttons.
- Add regression coverage at the layer that failed. Remove obsolete exceptions when a call site is migrated. Recheck the current lint rules and gallery examples before adding a new guard.
