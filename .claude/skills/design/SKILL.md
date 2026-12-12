---
name: design
description: Unlintable screen taste, copy register, mockups-first workflow and visual exceptions. Read for a visible control, layout, word, board, icon or token change.
---

# Design

Start visible changes in the light boards under `design/mockups/`; change `design/tokens.toml` when a value changes, then run `cargo xtask design`. Dark boards, native tables and site styles are generated.

| Trigger | Read |
| --- | --- |
| Shared chrome, menu placement, feedback, glass, color or accessibility judgement | [behaviour](behaviour.md) |
| Member sentence, noun, reassurance or label | [wording](wording.md) |
| Authored versus generated board region; `data-keep`; dark roles | [mockups](mockups.md) |
| Scope or owner exception | [product decisions](../product/SKILL.md) |

`cargo xtask design --check` and [design_boards tests](../../../crates/xtask/src/design_boards_tests.rs) own board syntax, palette references, generated drift and forbidden words. They do not establish that a native screen is usable or matches the board.
