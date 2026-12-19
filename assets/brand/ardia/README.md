# Ardia winter icons

The winter mark has a glacier ridge (`#A8C8E2`), a spruce ridge (`#163846`) and a solstice sun (`#EEC15E`). Preserve the same silhouette and layer order in every palette. `AppIcon-Dev.icon` uses the Obsidian Blueprint Liquid Glass theme (carbon-slate plate with subtle etched drafting grid, titanium-ice back ridge, deep spruce-cobalt front ridge, and copper-amber sun). Use the single-color silhouette for template images.

## Regeneration

Use Python 3 with Pillow and WebP support on a Mac with Xcode 26+ and Icon Composer (`ictool --design-generation 27`). Run from the repository root.

```sh
uv run --with pillow python3 assets/brand/ardia/phone_app_icons.py
uv run --with pillow python3 assets/brand/ardia/build.py
uv run --with pillow python3 assets/brand/ardia/install.py
uv run --with pillow python3 assets/brand/ardia/phone_app_icons.py --report
cargo run -p ardia-theme --example phone_tinted_app_icons
node --test apps/phone/scripts/appIconSet.test.mjs
```

- The primary Icon Composer documents live in `crates/ardia-app/resources/AppIcon.icon` and `apps/phone/ios/App/AppIcon.icon` with vector `.svg` layers and matching 1024 px `.png` masks. Keep light, dark and tinted layers in sync. `source/app-icon.png` is captured from Apple’s native macOS 27 `IconServices` renderer (`actool` + `NSWorkspace.shared.icon(forFile:)`); `source/app-icon.svg` is its pure-vector Liquid Glass counterpart.
- `phone_app_icons.py` compiles and renders all seven Liquid Glass choices from the winter palette definitions via native macOS 27 `IconServices` and `ictool --design-generation 27`. It writes `source/app-icon.png`, Mac alternates, iOS alternates, Android adaptive layers and Settings previews, while preserving the seven committed classic Painted (`*-flat`) assets intact. Keep the existing choice identifiers so saved preferences still resolve.
- `crates/ardia-theme/examples/phone_tinted_app_icons.rs` renders the phone's sixteen tinted Default icons (each colored preset, light and dark) from the same `WinterIconPalette` the Mac's themed Dock icon uses: the iPhone alternates and Settings previews, the Android adaptive plate and hills, and the Settings pictures. It runs anywhere Rust does.
- `build.py` downsamples the native macOS 27 capture for `AppIcon.appiconset`, writes the opaque touch icon, monochrome glyph and separate New Tab animation layers at 1×, 2× and 3× to `output/brand/ardia/final/`.
- `install.py` installs the Mac catalog, Dev SVG/PNG layers, New Tab and UI assets, site/docs/dashboard/Raycast icons, iOS action icon, Chromium product images, notification helper catalog and Windows ICO. Changing engine inputs takes effect in the next engine builds. Keep the Windows ICO sizes and Android adaptive safe area intact.
- `uv run --with pillow python3 assets/brand/ardia/phone_app_icons.py --report` compares the centers of Mac and phone artwork without writing files. Check the edges visually at 16, 32 and 64 px. Check all four corners on phone previews. Phone tiles must be opaque so the OS can mask them.

## Chromium favicons

The two `components/resources/default_*_percent/chromium/favicon_product.png` files are inputs to the published step 3 patch bases. Keep those originals intact. Generate the current 16 px and 32 px icons in `chrome/app/theme/default_*_percent/common/favicon_ntp.png`. The Chromium and Windows layers install each into both slots in step 4. Run `python3 -m unittest discover -s scripts/engine/tests` and `python3 scripts/engine/series-zero-fuzz.py --platform all --offsets warn` after changing the layer.
