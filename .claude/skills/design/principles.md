# Design foundations

How screens behave and what they say. Values (colours, type sizes, radii, spacing, motion durations, glass recipes) are not here: they live in the mockups in `design/mockups/` (the rules board is `DesignRules.dc.html`, the open decisions `Decisions.dc.html`) and in `design/tokens.toml`. Parity between the shells is the same behaviour, words and selector ids, never the same pixels.

**Chrome is the platform's; content is the kit's.** The navigation bar (back, title, trailing verb) and a sheet's grabber and detents are drawn by the platform, never by a screen. Everything under the bar is drawn from the kit, never hand-rolled.

| Decision | Source |
| --- | --- |
| Type scale, readable width and spacing | [Layout](foundations/layout.md) |
| Role, contrast or semantic state | [Colour](foundations/colour.md) |
| Feedback, haptics and reduced motion | [Motion](foundations/motion.md) |
| Screen reader, scaling, touch and contrast | [Accessibility](accessibility.md) |
| Values and generated outputs | [Mockups](mockups.md) |

Check [the interaction pattern](behaviour.md) and [member vocabulary](wording.md) for the surface.
