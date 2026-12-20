# Suspected dead clicks

`app_suspected_dead_click` is an opt-in diagnostic. Each report names a fixed `window_kind`, `control`, `reason`, `attempts` and `wait_ms`. Keep this allowlist independent of labels, element IDs, profile and tab names, URLs, text and pointer positions.

- `no_dispatch` means an enabled GPUI click target received a matching primary press and release, but event propagation ended before its click callback ran. This check applies automatically to GPUI click handlers in observed windows.
- `unchanged` means the callback ran and the browser store revision stayed unchanged for 1.5 seconds. A switch to another profile, a group or pinned-section fold, or a direct settings toggle qualifies after one attempt. Sidebar, find, downloads, site controls and extensions need two attempts on the same control within two seconds. Add a state check only when a successful action is expected to change the store.

Any store change can suppress a report, including an unrelated background update. Work completing after the grace period can look like a failure. Generic callbacks can legitimately leave the store unchanged, so successful dispatch alone ends their observation. A window reports at most once every 30 seconds. Consent must remain in the same sharing period through the outcome.

Private browser windows report under `window_kind` `private`, with the same fixed fields and never a URL, title or window id (`spec/privacy.md`: a private window adds to counts). A second unanswered attempt on the same control also notes a `dead_click_repeat` `app_frustration` count. Coverage excludes web content, native widgets, alerts, blank areas, disabled controls, drags, modified clicks, keyboard actions and handlers implemented exclusively on mouse down. Loading pages, a focus change or another interaction can also suppress a candidate. The event count cannot establish an overall failure rate.

Run `cargo test --locked -p ardia-ui --lib -- press_telemetry::dead_click::` to exercise the policy and the GPUI input path with a stepped clock.
