---
name: design
description: >-
  Use for any visual or UX change, interaction, member-facing wording, mockup, design token or icon. Covers shared screen behaviour and accessibility on SwiftUI and Compose.
---

# Design

Start in [the light boards](mockups.md). Check the relevant [product ruling](../product/SKILL.md) before adding a control. Use roles from [the tokens](../../../design/tokens.toml). The same behaviour, words and selector IDs must work in both native shells.

| Task | Read |
| --- | --- |
| Choose a room, root, back path or band | [Navigation](patterns/navigation.md), [app roots](patterns/app-roots.md) |
| Build a form, sheet, keyboard or editor | [Forms](patterns/forms.md), [controls](patterns/controls.md) |
| Bulk changes, Undo, deletion | [Selection](patterns/selection.md), [status](patterns/status-line.md), [confirmations](patterns/confirmations.md) |
| Load, permission, failure, no results | [Read states](patterns/empty-states.md), [permissions](patterns/permissions.md), [search](patterns/search.md) |
| Colour, type, motion, accessibility | [Foundations](principles.md), [accessibility](accessibility.md) |
| App-specific interaction or component | [Pattern index](behaviour.md) |
| Write a label, message or notice | [Wording](wording.md) |

Follow [the screen recipe](../change/recipes/add-screen.md) when implementing. Regenerate outputs with `cargo xtask design`, verify with `cargo xtask design --check`, then compare light and dark boards with actual screens for both platforms. [Report](../land/report.md) the screenshots examined and the layers still unverified.
