# Shared design tokens

Edit [tokens.json](tokens.json), run `node scripts/generate-design-tokens.mjs` from the repo root, then run `node --test scripts/design-tokens-check.test.mjs`. Commit the outputs with the source. Conventions CI verifies every byte. For a read-only check, run `node scripts/design-tokens-check.mjs`.

| Platform | Shared spacing | Light and dark sRGB colors |
| --- | --- | --- |
| GPUI | `tokens::space` logical pixels, retaining live overrides | `ColorRoles.form_accent` and `destructive` |
| SwiftUI | `Spacing` points | `ColorRoles.formAccent` and `notSecure` |
| Compose | `Spacing` dp in the design module shared by both Android builds | `Palette.formAccent` and `SystemPalette.red` |
| Site | `--ardia-space-*` CSS pixels | `--ardia-form-accent-*` and `--ardia-destructive-*` with explicit light and dark suffixes |

The validator keeps shared steps ordered around the iPhone one-point step and the desktop six- and ten-pixel steps. Platform-specific corner radii, typography, high-contrast colors and the site's editorial palette keep their existing roles. To share a new role, first verify it has the same meaning on each platform. Register its name in the generator and test the native representations together.
