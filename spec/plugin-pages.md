# Plugin pages

A manifest 3 plugin can give a native view its own address. For example, enable this plugin and open `ardia://plugin/reading/progress` in the address bar.

```json
{
  "manifest": 3,
  "id": "reading",
  "name": "Reading",
  "version": "1.0.0",
  "capabilities": { "chrome": true, "uiOverrides": true },
  "contributes": {
    "slots": [
      {
        "slot": "page.root",
        "key": "reading/progress",
        "mode": "replace",
        "view": "src/progress.tsx"
      }
    ]
  }
}
```

The route key is `<plugin-id>/<page-name>`. Each component uses 1–64 lowercase ASCII letters, digits or hyphens and starts with a letter or digit. The first component must match the plugin ID. The host rejects unkeyed registrations, foreign owners and modes other than `replace`. Built-in addresses stay separate. Queries, fragments, encoded separators and extra path components cannot select a view.

A command can open the view with `await open("ardia://plugin/reading/progress")` from `ardia/tabs`. Declare `tabs` in the manifest when using that module.

For a temporary page, use [registerSlot](plugins-v3.md) with the same fields and call `unregister` with the returned handle when finished. Tabs with the same address share the registered view. Use separate keys for independent views. A route carries no parameters or extra capabilities.

Closing a tab leaves its registration intact. Disabling the plugin, removing the view or muting the slot leaves existing tabs at their original address with a native unavailable message. Restoring the view makes those tabs usable again. The usual private-window rules for chrome slots apply.

## Built-in surfaces

| Slot | Optional key | Content |
| --- | --- | --- |
| `history.root`, `bookmarks.root`, `downloads.root` | Tab ID | The native manager page in that tab |
| `settings.section` | `general`, `profiles`, `tabs`, `appearance`, `automations`, `shortcuts`, `advanced` | A section at the end of the stock scrolling pane. Use `append` to coexist with other sections. |
| `settings.root` | `tabs`, `appearance`, `automations`, `shortcuts` | The scrolling body of the selected pane |
| `onboarding.root` | None | The question area on the layout, tabs, look and pins steps |

Omitting the key applies the contribution to all eligible instances. Replacing a settings body also hides its stock sections. Settings navigation, search results, detail pages, plugin controls and approval sheets stay native. Onboarding keeps its title bar and navigation, and Ardia handles import, default browser, privacy and plugin setup.
