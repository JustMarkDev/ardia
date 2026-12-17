# Plugin theme tokens

Request `theme` and `uiOverrides` in the plugin’s `capabilities`. Enable the plugin in Settings → Plugins. Each entry in `contributes.themes` takes an `id`, a `name`, optional `sites`, and the same fields as the object passed to `apply`.

```ts
import { apply, applyForSite, clear } from "ardia/theme"

export function compact() {
  apply({
    tokens: { accent: "#5284d6", radius: 10 },
    type: { family: "Avenir Next", sizes: { body: 14 }, weights: { medium: 600 } },
    spacingScale: 0.9,
    metrics: { rowHeight: 30, rowGap: 2, radius: { control: 5 } },
    layout: { newTab: "top", addressField: "bottom" },
    icons: { plus: "plus.circle" },
    motion: { durationScale: 0.8, responseScale: 0.9, dampingScale: 1.05 }
  })
  applyForSite("example.org", { mode: "dark", type: { sizes: { body: 16 } } })
}

export function reset() {
  clear()
}
```

The active host selects one matching site rule for each plugin. A literal host wins over a wildcard. Among matching rules of the same kind, the longest name wins. The result affects browser chrome globally while that host is active. Web content keeps its own CSS. Use `mode` to restrict a rule to `light` or `dark`. The default is `any`.

The browser layers each plugin’s matching declarations in order, then its matching site rule. Later values replace individual fields, including nested size and radius names. Arrays such as `layout.hide` replace the whole list. A runtime `apply` replaces that plugin’s base declarations. Use `apply(null)` to remove its base, `applyForSite(host, null)` to remove one site rule, or `clear()` to remove both. Disabling the plugin removes its overrides and reveals the latest underlying settings.

| Field | Accepted values and effect |
| --- | --- |
| `tokens` | Native color roles and the aliases `accent`, `surface`, `ink`, `border`. The optional `radius` number from 0 to 32 sets all corners up to their individual limits. |
| `glass`, `backdrop` | Glass accepts `tint` and `intensity`. Backdrop accepts `tint`, `grain` and `shadow`. Numeric amounts range from 0 to 1. |
| `type.family`, `type.mono` | UI and monospace font family names, 1–64 characters. |
| `type.sizes`, `type.scale` | Set `badge`, `tiny`, `caption`, `small`, `body`, `title` or `large` in points. Each accepts 75% to 160% of its native size, with the limits rounded to whole points. Scale multiplies the resulting sizes by 0.85–1.3. |
| `type.weights` | Map `regular`, `medium`, `semibold` and `bold` to weights from 100 to 900 in steps of 100. |
| `spacingScale` | 0.75–1.5 times the standard gaps and padding in shared list, form, sheet and toast primitives. Fixed geometry and pointer targets keep their own measurements. |
| `metrics` | Sidebar `rowHeight` 24–56, `rowGap` 0–12, `pinnedHeight` 28–72 and `sidebarWidth` 160–400 in points. Width sets the reset target and preserves the user’s current resize. |
| `metrics.radius` | Override individual corners from 0 up to 12 for `control`, 24 for `row`, `pinned`, `tile` and `toolbar`, 28 for `panel`, or 32 for `sheet`. These take precedence over `tokens.radius` in the same rule. |
| `layout` | Set `newTab` and `addressField` to `top` or `bottom`. The `hide` array accepts `pinned`, `newTab`, `addressField`, `navButtons`, `sidebarButton`, `downloads` and `profile`. |
| `icons` | Map SF Symbol names to replacement names using lowercase letters, digits and dots. |
| `motion.durationScale` | 0–3 times the duration of newly targeted shared tweens. Zero makes those transitions immediate. |
| `motion.responseScale` | 0.5–2 times the response time of shared springs, Peek and the tab switcher. Lower values respond faster. |
| `motion.dampingScale` | Accepts 0.75–1.5 for shared springs and the tab switcher. A theme can raise damping, but the minimum is the spring’s own damping ratio capped at 1.0. Tab-switcher focus stops at the target even if damping is low or the selection changes mid-flight. |

Selection thumbs, button presses and swipe overlays retain the response and damping from the start of each transition. Each multiplier defaults to 1. The motion controls leave input timeouts and existing reduced-motion decisions alone. Invalid values reject the rule before it changes the running theme.
