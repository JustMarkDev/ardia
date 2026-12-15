# Window Stack, Z-Order, Focus, and Modal Ownership Statechart

This statechart documents the user-visible window stacking, native-view Z-order, modal/menu focus precedence, and AppKit layout-pass deferral model verified by the property-based state machine suite in [`crates/ardia-app/tests/window_stack_props.rs`](../crates/ardia-app/tests/window_stack_props.rs).

## Statechart

```mermaid
stateDiagram-v2
    [*] --> WindowStack

    state "Window Stack and Z-Order" as WindowStack {
        [*] --> ZOrder
        state "Window Level Layering" as ZOrder {
            [*] --> NormalWindow
            state "Main Window (level 0)" as NormalWindow
            state "Little Ardia Floating (level 3)" as FloatingLittleArdia
            state "Utility Window Normal (level 0)" as UtilityNormal
            state "Utility Window Promoted (level 4)" as UtilityPromoted

            NormalWindow --> FloatingLittleArdia : OpenLittleArdia or RestoreLittleArdia
            FloatingLittleArdia --> NormalWindow : HideLittleArdia or CloseLittleArdia

            NormalWindow --> UtilityNormal : OpenSettings or OpenUtility
            UtilityNormal --> UtilityPromoted : OpenLittleArdia or RestoreLittleArdia
            FloatingLittleArdia --> UtilityPromoted : OpenSettings or OpenUtility
            UtilityPromoted --> UtilityNormal : HideLittleArdia or CloseLittleArdia
        }

        --

        [*] --> IntroLayer
        state "Intro Screen Cover (Independent)" as IntroLayer {
            [*] --> IntroClosed
            state "Intro Closed" as IntroClosed
            state "Intro Screen Cover (level 25)" as IntroCover

            IntroClosed --> IntroCover : OpenIntro
            IntroCover --> IntroCover : OpenIntro reuse keeps level 25
            IntroCover --> IntroClosed : CloseIntro preserves underlying stack
        }

        --

        [*] --> NativeView
        state "Native View Z-Order" as NativeView {
            [*] --> DemotedUnderGPUI
            state "Under GPUIView (defers hit-test)" as DemotedUnderGPUI
            state "Above GPUIView (opaque, unobstructed)" as PromotedAboveGPUI

            DemotedUnderGPUI --> PromotedAboveGPUI : PromoteNativeView while opaque and unobstructed
            PromotedAboveGPUI --> DemotedUnderGPUI : DemoteNativeView, overlay open, covered, or detach
        }

        --

        [*] --> Focus
        state "Browser Window Focus and Modal Precedence" as Focus {
            [*] --> PageFocused
            state "Active Tab Page Focused" as PageFocused
            state "Menu, Popover, or Prompt Holds Keys" as OverlayHoldingKeys
            state "Chrome Window Root Focused" as ChromeRootFocused

            PageFocused --> OverlayHoldingKeys : OpenMenuOrPopover
            OverlayHoldingKeys --> OverlayHoldingKeys : SwitchTab queues deferred page focus
            OverlayHoldingKeys --> PageFocused : CloseMenuOrPopover flushes deferred focus
            OverlayHoldingKeys --> ChromeRootFocused : CloseMenuOrPopover while viewport detached
            PageFocused --> ChromeRootFocused : DetachViewport
            ChromeRootFocused --> PageFocused : Viewport reattached with no overlay
            PageFocused --> PageFocused : CloseActiveTab moves focus to live tab
        }

        --

        [*] --> AppActivation
        state "App Activation and Key Window" as AppActivation {
            [*] --> AppActiveKeyWindow
            state "App Active (key window: Intro, Utility, Little Ardia, or Main)" as AppActiveKeyWindow
            state "App Inactive (no key window)" as AppInactive

            AppActiveKeyWindow --> AppInactive : DeactivateApp leaves per-window focus intact
            AppInactive --> AppActiveKeyWindow : ActivateApp restores highest-priority live window
        }

        --

        [*] --> LayoutGuard
        state "AppKit Layout-Pass Guard" as LayoutGuard {
            [*] --> LayoutIdle
            state "Layout Idle (depth 0, apply immediately)" as LayoutIdle
            state "Layout Active (depth positive, queue FIFO)" as LayoutActive

            LayoutIdle --> LayoutActive : BeginLayoutPass
            LayoutActive --> LayoutActive : Nested BeginLayoutPass or queued mutation
            LayoutActive --> LayoutIdle : EndLayoutPass unwinds depth to 0 and flushes
        }
    }
```

## Verified Invariants

| Invariant | Regression Ref | Property Enforced at Every Step |
| --- | --- | --- |
| No hitTest Z-order cycle | `#9501` | A promoted native view never simultaneously sits above `GPUIView` and defers hits back to `GPUIView` while visible and unobstructed; covered, hidden, non-opaque, detached, or overlay-obstructed views are never promoted. |
| Floating Little Ardia & Utility Stacking | `#9820` | While Little Ardia is visible and floating (`level = 3`), open utility windows (`Settings`, `Import`, `Onboarding`) sit strictly above it (`level = 4`); closing or hiding Little Ardia demotes utilities back to `level = 0`; `Intro` preserves its screen-cover level (`level = 25`) across reuse without altering underlying window levels on close. |
| Modal / Menu Focus Precedence | `#8276`, `#8266` | While a menu, popover, or close prompt is open, tab activations defer page focus until dismissal; closing the focused tab or detaching a viewport always leaves focus on a valid live owner (never orphaned or stale). |
| Layout-Pass Re-entrancy Guard | `#9231`, `#8385` | Window and view mutations requested while `layout_depth > 0` never mutate live state mid-layout; they remain queued and flush in FIFO order only once `EndLayoutPass` unwinds `layout_depth` to `0`. |
