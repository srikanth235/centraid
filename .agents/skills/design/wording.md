# Member wording

Write for a glance. Give the outcome once and name what the member can do. Use sentence case everywhere, headings and captions included, and never draw words in capitals (owner, #1301). Use a concrete noun and the same name as the destination. Start an action with a verb. Name the “+” key and its form for the action: New for what the member writes (event, reminder, note, transaction, workout), Add for what they bring in (people, documents, Locker items). Keep empty states to one sentence and one useful action. Save full explanations for consent, irreversible decisions and privacy risks.

A message says what happened and what to do, in at most two short sentences. Leave out how it works and anything the title or button already says. Keep what would lose data if the reader didn’t know it (owner, 2026-12-24).

“Photo moved to trash” is enough. For a failure, name the problem and offer “Try again” where it can help ([#805](https://github.com/srikanth235/centraid/issues/805)). Avoid apology, filler, jargon, exception text and claims about work the phone cannot prove. Omit “please”, “successfully”, “simply”, “in order to”, “you can” and “we’re sorry”. Use the middle dot only between short metadata facts.

## Errors

An error a member has to decode is a product defect (owner, 2026-12-22, #1301). Write each one for someone worried about their data:

- Say what didn’t work in their terms, then the one step most likely to fix it. “Couldn’t open your vault” beats “Vault unavailable”. Start with “Couldn’t” and the task they were doing, not the state of a component.
- When they may fear a loss, say what is safe, but only if the phone knows it: “Nothing was deleted.”
- Avoid “unavailable”, “invalid”, “refused”, “failed” and “could not be”. They describe the system and leave the member nothing to do. For a wrong entry, say what to enter.
- Internal text never reaches a screen: field names, IDs, schema messages and log details become a plain sentence, and the detail stays in the log. When the cause is unknown, admit only that it didn’t work and offer “Try again”.
- One cause has one sentence everywhere it appears.
- A line beside an Open Settings key says only what is off: “Notifications are off.” A line without the key also says to turn it on in Settings.

## Vocabulary

The [board checker](../../../crates/xtask/src/design_boards.rs) reads this table. Members see “backup device”. Code and developer documentation use “gateway”.

| Say | Never |
| --- | --- |
| backup device | gateway, laptop, machine, NAS, server |
| recovery key | 24 words, seed, phrase, passphrase |
| QR code (button "Scan QR code"), pairing code | square, payload |
| this phone | this device |
| photo | photograph |
| Tags, tag (one word in every app: Photos, Docs, Notes, Money, Trash) | labels |
| backed up | synced, sealed, drained, copied to the gateway |
| Try again | Retry |
| connect, connected, disconnect (a phone store: Contacts, Calendar, Reminders, Photos, Apple Health on iOS, Health Connect on Android; named by the phone app's own name) | follow, following, followed, sync; camera roll, health store |
| Import (once, from a file: a statement, a contact file, Markdown, a CSV) | Import for a phone store; Connect for a file |
| vault (one per phone; "Restore my vault") | vaults |
| Records, Photo previews, Photos and files (the three backup classes) | thumbnails, originals, chunks, tree |
| contact file, calendar file (the file ending only where the member picks a file: “Choose a calendar file (.ics)”) | vCard, iCalendar |
| cellular | mobile data |
| details | metadata |
| recorded balance (Money), saved version (everywhere else) | checkpoint |
| counts in budget, not in budget | on budget, off budget |
| counts from (the second date of a transaction) | value date |
| backed up, not backed up yet (a photo no backup device holds whole) | held whole, unreplicated |

Keep literal commands exact. On the recovery entry screen, “the 24 words of your recovery key” is allowed. Use Connect for ongoing access to the phone app, naming it as the phone does. Use Import for a one-time file.
