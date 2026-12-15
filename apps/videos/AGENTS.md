# AGENTS.md — `apps/videos`

Read `apps/videos/DESIGN.md` before creating or editing any composition.

## Non-Negotiable Rules

1. **Zero eyebrows, kickers, pre-heads, or overlines.** Never place uppercase metadata, step counters, version chips, or category labels above a headline.
2. **Use the design system tokens.** Import colors, typography, radii, shadows, and motion helpers from `src/design/`. Never hardcode ad-hoc fonts, old Archivo/Newsreader styles, or bright neon borders.
3. **Keep recordings real.** Capture footage from real Ardia builds using `scripts/fixes/gpui-run.mjs` (or `scripts/demo-rec.swift`). Never fabricate UI mockups for browser behavior.
4. **No comments in code.** Follow the root `AGENTS.md` zero-comments rule across all `.ts`, `.tsx`, `.mjs`, `.py`, `.sh`, and `.swift` files.
5. **Inspect rendered frames.** Always run `pnpm -C apps/videos typecheck` and inspect rendered stills of intro, mid-action, and outro frames before delivering a video.

## All future films

Use the shared system for every render path and expand it when a film needs a reusable treatment. Read the evolution and review rules in DESIGN.md. Run `node scripts/check-design.mjs` from this directory. Show behavior sequentially in one camera move. Every visual UI change needs matched PNGs side by side with prominent Before and After labels. Never pair moving footage. Use soft light and clear glass for real input cues. Avoid rectangular highlights.
