# Home and first use

Home is one stable view of the vault, from empty to full. Every app has a named tile. At large text, reflow the tiles. Settings is reached only from the Home header, where the plus stands beside it. Search covers the vault and backup owns the line under the vault name. Keep permission refusals local to the affected tile and app.

## What ends day one?

The founding person alone does not count. The first addition or import counts. Only Notes has teaching starters. Changing and saving a starter counts. Undo can restore teaching status. Opening or saving it unchanged does not end day one (2026-11-17, clarified 2026-11-28). Check the [first-item and Undo cases](../../../../crates/vault/tests/suite/first_item.rs).

- Welcome leads to optional connections, then Home. Skip connection setup for populated or restored vaults. The [courtyard](courtyard.md) gives day one a single next step. No persistent checklist.
- Keep backup out of the day-one invitation. About a day after the first item, an unpaired vault invites pairing in the backup line. Ask about the recovery key after the first backup.
- Empty tiles give one quiet action. On first open an app says what it is for in one sentence. Keep a local action available alongside optional connections, even after refusing access. People, Calendar and Photos put that local action first (first-use review, #1316, 2026-12-29). Docs and Money start with files. Locker sets up the owner check before the first item. Show setup or Locked on Home without counts or contents (#1219, 2026-12-02).
- Offer Reminders connection only on iOS. Android invites the member to write one (#1202). Ask for a permission in context once. A refusal names the phone source that is unavailable and offers Open Settings on the affected page. Keep local items and actions usable without another prompt, alert or global message. It is kept across launches, since the phone ends the app when a permission changes, and the store connects by itself once the phone allows it (#1301, 2026-12-23).

- A card tells an app that was never used from one that is empty now. With everything in Trash it says “No notes”, not “Write your first note”, and day one does not come back. A starter note is on no card and in no count, and Home and Notes say the same number: neither starters nor journal entries. With nothing left today, Calendar and Reminders name what comes next with its day (2026-12-23, #1301).

## What does the plus do?

The plus opens one sheet, Add, with the keyboard up: a box for a note, and under it eight fixed choices in two rows that never move or scroll: Reminder, Event, Transaction, Person, Photo, Document, Health entry and Locker item (owner, locked 2026-12-23).

- Save note makes a note of what was typed. The box reads no dates or amounts and never becomes anything else. A guess that is sometimes wrong costs more than one tap on a choice.
- A choice opens that app’s own form. Reminder and Event take the typed words as the title, Transaction as the payee and Person as the name, exactly as typed. Photo, Document, Health entry and Locker item leave the words in the box as a draft. Words typed here never reach Locker.
- Every save returns to Home, names what was added and offers Undo. Closing keeps the words.
- At the largest text the choices are one list under the box.
- A Home card opens its app. Holding it offers nothing.

## Where actions belong

Keep the same widget order as the [Home boards](../../../../design/mockups/) (2026-12-03). Every app except Photos ends its band with More. Put connection status, import and export, then Trash there. Photos keeps Utilities in Collections and provides a shortcut in the Library header. One-time tools stay out of the band. Show the phone permission and last read where the connection is managed (2026-11-25, #1214 reaffirmed 2026-11-26, Photos exception 2026-12-04).
