# Forms, keyboards and detail pages

- **Here.** `+` inside a notebook, folder, album, list, task list, account or day files the new item there; `+` from a person's page links that person. The place is pre-filled and can be changed.
- **Capture in two seconds.** `+` opens with its primary input focused. Money opens New transaction with the amount focused and the last-used account chosen (Import statement is its first row); People logs a touch in one tap; Docs offers Scan and Choose file. Events, money and health keep their forms.

- **Prose autosaves; a form has Cancel and Save** and the one "Discard changes?" sheet when dismissed with changes (see Forms).

- **Phone-sourced values** show "Phone says" or "Statement says" on the detail screen only.

## Focus and toolbar

- **The keyboard never covers a focused field.** A page that scrolls and pins its answers at the foot (the words pages: Pair, Restore, Recovery key) rides the keyboard with the footer above it, and the field the member is in is scrolled into the middle of what is left, so neither the keys nor the footer's buttons sit over it (`WordsFrame` on iOS, `revealWhenFocused` on Android). The round X that leaves such a page carries its id on the button itself.

- **One keyboard toolbar (owner, 2026-12-12, #1284).** The toolbar above the keyboard is the glass capsule, the same in every app: the Notes editor's floating plate (same radius, shadow, insets, 44 pt keys and icon size) just above the keyboard, or above the home indicator when no software keyboard shows. **Each screen chooses its actions** (Rust sends the list: `RoomNoteEditor.toolbar` for the prose editors, `RoomActions.toolbar` for the Reminders add row); the capsule always ends with a trailing ⌄ that hides the keyboard. Icons are ink and a set one is in the accent. Notes, Docs and Reminders use it, through one shared component (`KitKeyboardToolbar` on iOS, `KeyboardToolbar` on Android); no screen draws a keyboard accessory of its own. The Chat composer's send row is not a keyboard toolbar and stays.

## Forms and detail pages (owner, 12 Dec 2026, #1284)

**Forms.**

- **Prose autosaves; a structured form saves on an explicit Save.** Cancel and Save, and the one "Discard changes?" sheet when dismissed with changes. **Save is off until a field changes, in every structured form** (`form::explicit` ANDs `dirty`, and it is the only way a screen builds the explicit Save; a sheet's Done uses `form::done` and is on whenever the sheet says so).
- **A structured form lists the name, then the fields that have values, then "+ Add …" rows** (`RoomForm.lead`: the fields before the repeats). Every optional field sits behind **one "More details" disclosure** (a row with a chevron that expands in place, `RoomToggle.disclosure`, never a switch and never a second page). Its fields are **compact inline rows** under that row (`RoomText.row`): the label leading in ink, the value or a muted "Add" trailing on the same line, one row height, a hairline between that starts at the text's edge, in one card. Never a column of empty bordered inputs. A contact point is one row: a label menu ("work ▾") then the value, its type read from the value. A choice of a few named steps, or of more than three options, or whose labels would wrap, is one row with its current value over a kit menu ("Reach out · Every month ›"), not chips or a segmented control. The Reminders editor's More details is the same disclosure in its card (priority and trigger as menu rows, link, place, latitude, longitude and radius as "Add" rows).

**Add rows.**

- **An "Add …" row is accent text with a leading +**, left-aligned, a button ("+ Add contact", "+ Add list"; an attachments `+` and a header `+` are keys, not add rows).
- **A row being added to a list is the list card's last row**, parted by the same hairline, with the same leading control as its siblings (Reminders' empty circle, in the same column) and plain row text with the caret, no text box; its trailing control sits where a row's own sits.

[See section heading rules](../foundations/layout.md).

**Detail pages and attachments.**

- **A detail page's header is back, then "…" (the only More on the page), then a word key** (Edit, `RoomKeyRole::Word`) on the same glass plate as the round keys, the same weight on both platforms. Whatever a second "…" under the name once offered is in the header's "…". The hero is the initials circle in the app's tint, the name under it, on the page background: no tinted band. "Around this" is the shared rows card (title, kind on the right).
- **Attachments are one component on every detail page**: the heading "Attachments" with one `+` key at its trailing edge, which opens the kit menu Photos, Camera, Files (each with its icon); nothing attached is the one quiet empty line "No attachments". No separate Add buttons. Docs' About shows only when set and is set from the header "…" ("About a person…"); the Docs footer of items that point at the document is headed "Mentioned in"; "Linked to" stays on Locker.
- **A settings choice** of more than three options, or whose labels would wrap, is a row with its current value over a kit menu, not a segmented control.

[Prose editing](prose.md) · [Mentions](links.md) · [Draft and field implementation](../../change/reference/blocks.md)
