# Desktop font fixtures

These synthetic fonts share the GPUI crate’s Apache-2.0 license. The generator draws rectangles from scratch. Some family names match cosmic-text’s Linux fallback lists so the tests can select them in an isolated font database. Keep them out of system font directories.

Run `uv run --no-project --with fonttools==4.69.1 python generate.py` from this directory to rebuild the ten fixtures. The Rust tests include the files directly and require no Python setup.

Each character list controls which glyphs a face can draw. The variable faces widen their bars at heavier weights. The common face substitutes a distinct glyph for initial Arabic beh so the shaping test can detect a broken join.
