# Performance

Use this workflow for performance work, not as a required step for every Swift change. Reproduce the slow action, measure an optimized build, find the cause, fix it, then repeat the same measurement. Prefer a physical device: debug Swift is substantially slower, and a simulator shares the host's CPU and disk, so its measurements do not set a device budget.

For a reproducible action, write down the steps or use a UI test. Record with Instruments using `xcrun xctrace record --template '<name>' --output <file>.trace --time-limit 10s`. It accepts `--attach <process>`, `--launch -- <app>`, and `--device <name or UDID>` for a device; omit `--device` for the simulator. Run `xcrun xctrace list templates` to see the installed templates.

| Symptom | Instruments template or tool |
| --- | --- |
| Slow action or high CPU | `Time Profiler` |
| Taps or scrolls freeze briefly | `Hangs` |
| Scroll or animation stutters | `Animation Hitches` |
| Memory grows | `Allocations`; `Leaks` for retained cycles |
| Battery, heat, or background work | `Energy Log`; inspect timers and polling |
| A view redraws too often | Instruments' SwiftUI template; temporarily use `let _ = Self._printChanges()` in `body` and remove it afterwards |

Read a trace as text with `xcrun xctrace export --input <file>.trace --toc`, then use `--xpath` for the table you need instead of screenshotting Instruments. Delete each trace after reading it; do not commit or share it. A trace can contain details about the profiled process's environment, including inherited shell state.

After the change, repeat the same action and compare measurements. Record meaningful before-and-after numbers with the change, for example: “Library opens in 40 ms, was 600 ms.”

Rules that often help once a measurement identifies the cause:

- Show the screen immediately, then do the work; do not make the UI wait unnecessarily.
- Keep UI work on the main actor and move decoding, file, database, and core work elsewhere.
- Decode images at display size with ImageIO and cache the result when measurement supports it.
- Give timers a tolerance and stop them when nothing visible needs them; prefer no polling.
- Narrow what a view reads. With `@Observable`, fewer stored properties read means fewer changes invalidate it.
- Avoid `AnyView` and deep conditional trees in lists; prefer `@ViewBuilder` and stable structure.

Follow [the gate policy](../../../../../AGENTS.md#checks) and [mobile verification](../../../land/mobile.md). The owner removed timing budgets on 2026-11-04. Keep timing measurements separate from pass criteria.

## View updates

- Keep initializers and `body` cheap. Move decoding, image preparation and expensive transformations out of repeated rendering. Cache only with a clear invalidation rule.
- Use [stable row identities](data.md#collection-identity) and predictable row structure in lazy containers. Filter the input before rendering where the owner can do so efficiently. Pass each row the values it needs.
- Inspect invalidations from broad state reads, geometry changes and high-frequency events. Publish the smallest meaningful change. Preserve [binding semantics](data.md#bindings), including writes that intentionally trigger an effect even when the value stays equal.
