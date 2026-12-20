# Vsync motion

Create a `Spring` with `Spring::new(SnappyPreset, 0.0, 1.0, VsyncNs(0))`. Supply timestamps from one monotonic display clock in nanoseconds. Velocity is in value units per second. Duplicate and stale samples hold the latest state. Invalid endpoints return `None` without advancing time.

Each flight evaluates the closed form from its original position, velocity and timestamp. Retargeting samples the previous flight first. Repeating the same target keeps its deadline. The two presets match the default responses in `ardia-theme`.

- `SnappyPreset` uses critical damping and a 180 ms response. The position and incoming velocity are preserved at the handoff. A reversal cannot both continue outward and stay inside the new interval. On the first positive step the constraint removes outward velocity. Inward velocity carries through until contact with the target.
- `SoftSpringPreset` uses a 400 ms response and damping ratio 0.85. It carries the full velocity through a reversal and can overshoot.

The first sample at or after 600 ms or 1.6 s respectively returns the exact target at rest. Both deadlines allow more than 20 exponential decay times. If arithmetic overflows, the spring settles immediately.

## Verification

```sh
cargo test --locked -p ardia-motion
RUSTC_WRAPPER='' cargo kani -p ardia-motion -Z stubbing --target-dir target/motion-kani --output-format terse -j 2
```

Kani models the analytical solver with arbitrary floating-point outputs, including infinities and NaNs. The proofs check the production constraints, finite state, deadline and interrupt handoff for arbitrary timestamps, plus three consecutive retargets. The one-step snappy invariant applies repeatedly because each new position lies between the previous one and the fixed target. Native tests exercise the equations themselves, including reference values, variable cadence and every four-step combination of seven time advances and four target choices per preset.
