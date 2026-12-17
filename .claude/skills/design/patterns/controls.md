# Native controls and kit components

Apply [the native chrome rule](../principles.md).

| Control | Kit (iOS · Android) | Behaviour |
| --- | --- | --- |
| Ink button | `KitInkButton` · `InkButton` | the one thing to do: full width, in ink in every app (owner, 2026-12-02); destructive is the outlined state-red variant at the same width, or, in a stop-following confirm (`ROOM_CONFIRM_CLASS_FILLED`), the filled red key beside Cancel. At most one filled element per view |
| Outline button | `KitOutlineButton` · `OutlineButton` | a secondary verb: hugs its label, aligns with the leading edge of the text above it |
| Link | `KitLink` · `KitLink` | a verb that reads as words, in ink and semibold in every app (owner, 2026-12-02); a link into another app wears that app's colour on its icon |
| Choice stack | `KitChoiceStack` · `ChoiceStack` | alternatives stacked vertically (an Ink button with Cancel or Not now) in one column sharing one full width |
| Icon key | `KitIconKey` · `IconKey` | 44 target |
| Chip | `KitChip` · `KitChip` | a filter or a choice among several; selected is never the accent |
| Segmented | `KitSegmented` · `KitSegmented` | one of two to four views |
| Check · Switch | `KitCheckBox`, `.kitToggle()` · `KitCheckBox`, `kitSwitchColors()` | a check has four states: off, on, mixed (a dash: won't do) and partial (half filled: started) |

Width belongs to the control, not to the call: there is no per-call width switch. Rulings that hold for every control:

- **Chrome and floating controls.** Headers and tab bars are the platform's own, glass on iOS. Floating controls (the app band, its round keys, the search field, the Photos selection bar) take each platform's native look: Liquid Glass on iOS 26 (system material before it, paper under Reduce Transparency or Increase Contrast), source-backed frosted glass on Android 12+ with a translucent tint on earlier supported versions and an opaque plate for high contrast or secure rooms. Content stays paper. **Content scrolls under the chrome (owner, 2026-12-10)**: under the band the gaps around and between its pills are clear (no page-coloured strip, no straight cut), each pill carries its own glass so its words stay readable, and the content fades softly only at the very foot; every scrolling list ends with padding the band's height, so its last row scrolls clear of it. The page header gets the same treatment: what scrolls under it goes behind glass and a fade, never a hard cut. Parity between shells is the same behaviour, words and selector ids, not the same pixels. One row height of 44, page margin of 18, text follows the system size within a cap, text in a fixed-height box is clamped never clipped.

- **Disabled** is drawn on the leaf, never a faded container, and a disabled verb is still drawn so the member sees what becomes possible.
- **Targets** are 44. A 34 target exists only inside a dense row, through the named constant (`targetMinFine`).

- **A "…" key opens the kit menu** (SwiftUI `Menu` on iOS; `KitMenu` on Android, the same card radius, soft surface and 44 to 48 dp rows as iOS, with a check column only in a section that holds a choice, used for every Android menu: the sort key, "…", a row's long-press), unless Rust marks the menu a sheet (`RoomMenu.sheet`, with its `title`): then it is an `OptionSheet` of icon rows, the trash row last, as a detail page's boards draw it (NoteMenu, PersonMenu). Rust finishes the rows and their words. The Photos viewer's (Slideshow, Add to album, Adjust location, Download) is the popover model. A row whose verbs would otherwise sit only behind a long-press draws a trailing "…" key (`RoomRow.menu_key`).
- **More and Reads** sheets are `OptionSheet`s; a `NavigationStack` inside a sheet is for a sheet that pushes. An `OptionSheet` takes the height of its rows (one fitting detent on iOS, the M3 modal sheet opened at content height on Android), is one surface (the rows stand on the sheet itself, grouped by hairlines with none under the last, no inner card on the sheet's ground) and sits on the system's own sheet background. **Every sheet on iOS 26** (fit or tall, a form, a picker, a confirm, a routed sheet page) sits on the system's own sheet ground (Liquid Glass), set once in the kit's `SheetPresentation`; the cream `sheet` surface is the pre-26 fallback, and the ground of every sheet when Reduce Transparency or Increase Contrast is on (owner ruling 26, 20 November: the More and Add sheets stay compact glass for everyone else, and turn opaque for a member who asked for none; the audit excuses a flag on a sheet only per element, each with a screenshot proving its text whole and legible, never a whole screen). A grouped card or field inside a sheet takes the system's grouped fill (`sheetCardGround`), never a cream or white slab of its own. Android keeps the M3 modal bottom sheet.

[Keyboard](forms.md) · [Destructive confirmation](confirmations.md) · [Read states](empty-states.md) · [Motion](../foundations/motion.md) · [Layout](../foundations/layout.md)
