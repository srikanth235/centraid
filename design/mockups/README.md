# Mobile design boards

[`boards.json`](boards.json) groups the HTML boards and controls their order in the [viewer](index.html). Start with [Design rules](DesignRules.dc.html) and [Decisions](Decisions.dc.html). Each board shows a screen state. Shared boards cover both apps, with Android-specific boards where the platforms differ.

From the repository root, run `python3 -m http.server 8000 --bind 127.0.0.1 --directory design/mockups` and open [the viewer](http://127.0.0.1:8000/). Switch themes to check the same board with its dark roles.

## Changing a screen

1. Edit the light board alongside the app change. Add new boards to [the index](boards.json). For a shared block, edit the variant in its `Part*.dc.html` source. The [generator](../../crates/xtask/src/design_boards.rs) fills the corresponding part regions.
2. Use role references such as `var(--text-ink)`. Add new colors in [the token source](../tokens.toml) with both light and dark values. The generated [stylesheet](tokens.css) applies the dark values under `data-theme="dark"`.
3. Link a control to its destination with an anchor such as `<a href="Calendar.dc.html">`. Use `data-next` for a destination that has no board yet.
4. Regenerate, review and commit the affected boards and generated outputs together.

```sh
cargo xtask design
cargo xtask design --check
```

## Checking the result

With a supported headless Chrome installed, run the layout checks or render a named board. [Rendering](../../crates/xtask/src/design_render.rs) writes PNGs under `target/design-render/`.

```sh
cargo xtask design --check --render
cargo xtask design render --only Calendar
cargo xtask design render --dark --only Calendar
```

Compare the result with the [running app](../../mobile/README.md) on each affected platform. A board render checks the HTML only.
