# Ardia units

Use logical edges for placement, apply the text scale to text metrics once, and convert to physical edges at the display boundary. Screen points require an explicit platform mapping. Construction and conversions return `None` for nonfinite values, inverted edges and nonpositive factors.

```compile_fail
use ardia_units::{LogicalPx, TextScaleFactor};
fn scale(width: LogicalPx, text: TextScaleFactor) {
    width.to_physical(text);
}
```

```compile_fail
use ardia_units::{LogicalPx, PhysicalPx};
fn place(width: PhysicalPx) -> LogicalPx {
    width
}
```

A checked logical-to-physical conversion also rejects a result that cannot round-trip within one eighth of a logical pixel. Rectangles store ordered, finite edges. Placement shifts each axis independently, shrinking oversized popups to the work area. Use `edges()` to get left, top, right and bottom in that order.

Run `cargo test -p ardia-units` and `cargo kani -p ardia-units`. The proofs cover all finite rectangle edges, accepted round trips at display factors from 0.5 to 4, and text scaling from 1 to 2.25. The text proof checks successful conversion through 1,048,576 logical pixels in either direction. The clamp accepts every valid rectangle regardless of how it was scaled.
