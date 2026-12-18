# JavaScript and static sites

Use [Node and browser guidance](general/general-practices.md) for the runtime that executes each file. Validate external data before it enters the application. Model mutually exclusive states explicitly and keep transformations small and testable.

Keep the [landing site](../../../../scripts/home-site/) and [docs](../../../../scripts/docs-site/) static. Follow the [site scripts](../../../../package.json) for builds. Avoid JavaScript tooling dependencies. Put shared generators, checks and release automation in [xtask](../../../../crates/xtask/).

Use the same [design roles](../../design/mockups.md) as the phones. Generate the stylesheet from the tokens. Respect the system theme unless the member explicitly chose a theme. Keep the shared typeface, reserve code type for literals and use the named spacing roles. Inspect the built site in both themes. Preserve the intentionally blank, unindexed [docs route](../../../../scripts/docs-site/README.md) and verify the assembled bundle with its smoke test.

The state modeling, module design and profiling advice adapts [TypeScript Best Practices](https://github.com/ofershap/typescript-best-practices/blob/2b0ac4025116f7677cda34bc03827505885c0268/skills/typescript-best-practices/SKILL.md) ([MIT](../licenses/ofershap-typescript-best-practices-LICENSE)), [Anthony Fu’s skills](https://github.com/antfu/skills/blob/33347c73b1227a4e15ee653fc4d617ac2e820b86/skills/antfu/SKILL.md) ([MIT](../licenses/antfu-skills-LICENSE)) and [Bama](https://github.com/daveebbelaar/bama/tree/22dc792ea040a35270c219c669f626594267aa1f/) ([MIT](../licenses/Bama-LICENSE)).
