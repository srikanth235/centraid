# Interaction decisions

## Where will Back go?

Use a root for a destination, a pushed page for drill-down, a compact sheet for a choice and an editor for focused work. The band returns Home. Back names the actual parent and restores its state, even across apps. On iOS the pill carries the name when short, its first word when long; on Android the key is a chevron alone on the title's row and TalkBack says the name (2026-12-18, replacing the 12-character limit of 2026-12-04). Remember the root’s view. Anchor time views to Today on cold launch (2026-12-04).

Keep content and the band in a centred readable column on wide screens. Let Home widgets and the Photos and Calendar grids use the full width. Leave sheet sizing to the platform (rulings 26, 27 and 30).

Keep the title in the top row (2026-11-09). Follow the shared [app frame](../../../design/mockups/AppFrame.dc.html) for action order (2026-12-10). Use one sort and filter key. Show an active filter as one removable chip. A sort or view change does not count as filtering (2026-12-01).

Search opens in place from the band and restores the previous view on close. Explain an empty result with the query and offer Ask about except in Locker (#1097). Distinguish a failed read and incomplete indexing. Follow [search scope and recall](../product/rulings/connect-find.md). A refused permission gets a local path to Settings.

A long list, grid, chooser or set of results loads its next rows as the member nears the end, with no button, because a button in the middle of a list is work the phone can do (owner, 2026-12-22, #1301). If the next rows can’t be read, keep the rows already shown and end the list with one line to tap, “Couldn’t load the rest. Try again.” Never retry by itself. A short preview inside a page keeps “Show all”: one tap opens it and the rest then loads as above. A native menu holds every choice from the start.

## What will be saved?

- Inherit the place the member started from. The keyboard opens by itself only where typing is the purpose: quick add, search, a note or text document, and the tag field. A form or sheet opens without it, and the first tap on a field raises it. Rust owns the choice (`focused` on the field or editor). Keep the field visible above the keyboard. Reuse one keyboard toolbar, attachment picker and inline Add pattern. Offer optional fields under More details. Keep empty subsections quiet. Give a genuinely empty page one useful next step. Use a menu for long or numerous choices (#1284, 2026-12-12).
- Structured forms have Cancel and Save. Enable Save only after a change. Ask once before throwing edits away. A sheet’s Done can simply finish a choice. Preserve [draft and interruption rules](../product/rulings/change-safely.md).
- Autosave prose. Edit text documents in place (2026-12-04). Render Markdown while editing Notes. Keep checklists interactive, continue a list on Return and end it on an empty item. Show session history as a timeline with changes and Restore.
- A tag is a word. Edit chips inline with suggestions. Keep Notes chips and written tags in agreement. Headings and code are exempt. Removing a tag everywhere leaves items intact and offers Undo. No nesting, colour or trash for tags (#1284).
- Use mentions in prose, outside titles and structured inputs. An item shows what is Linked and what is Around this, as the [links ruling](../product/rulings/connect-find.md) orders them (#1301, 2026-12-23). Linking and removing both offer one Undo, also for a row of several. Around this makes no link by itself.

## What needs confirmation?

Long press offers shortcuts also available on detail. Swipe to trash an ordinary item. Selection replaces the band and offers only shared actions and one Undo (2026-11-25). Star marks importance. Archive hides without deleting.

Use an outlined destructive confirmation sheet for irreversible actions. Show counts for non-empty holders and preserve [deletion boundaries](../product/rulings/change-safely.md). Every app supports restore, permanent deletion and emptying trash (#1185). Photos keeps a grid. Warn about unconfirmed originals on individual, selection and empty-trash decisions (#1209, 2026-11-23). [Chat writes](../assistant/SKILL.md) always require preview and a tap.

## What stays visible?

Use one status line with at most one action (#1219, #1284). Update it in place. Success fades with Undo where available. Let screen readers finish. A failure or refusal stays until action, dismissal or departure. Keep Undo reachable and name the affected item if the action left its page. A swipe or accessible Dismiss hides progress without stopping the work. No close icon or tap-away dismissal. Only an action that navigates carries its outcome to the receiving page (W-8).

- **Time of day** follows the phone’s 12 or 24 hour setting everywhere a member reads one: rooms, widgets, notifications, pickers and the assistant’s answers (2026-12-18, extending the Calendar ruling of 2026-12-09). Rust words every time through `HourCycle` in [`civil.rs`](../../../crates/screens/src/kit/civil.rs), read from the one `Environment.hour_cycle_12` the shell reports at launch, on foreground and when the setting changes, and open rooms, widgets and pending notifications are worded again at once. Stored values, picker values, sort keys and the assistant’s model input stay 24-hour. A narrow block shortens by a rule in `civil.rs`, never by cutting digits. Boards keep 24-hour samples.
- **Chat** stays a shell destination. Keep the composer steady and the status line above it. Hide the band only for an onscreen keyboard. Distinguish setup from loading an installed model. Make Send or Stop primary. Show work alongside the answer and live items together. Put actions under the latest answer and allow editing the latest question. Say plainly when it was not understood. Keep earlier questions intact and return to the thread after inspecting a result. Confirm model removal and refuse while busy (2026-12-12, clarified 13 December in #1294).
- **Backup** separates Records, Photo previews and Photos and files. Make Home agree with [what the gateway acknowledged](../backup/SKILL.md). Give different remedies for update, pairing and storage failures.
- **Calendar** names events in Month (2026-12-09). Day, Week and List keep the title (with the app tile on Android), with the month ("December 2026" and a small down chevron) as the subtitle under it, in the slot other apps give theirs; tapping it goes up to Month, and List shows no range line (2026-12-21). Every view shares that header, as Apple’s Calendar does (2026-12-22, #1301): the view key and plus stay top right, the subtitle goes up one level (Month to Year; Year has nowhere to go up), tapping a month or day goes down, and swiping sideways changes the period, with Previous and Next actions for screen readers. Today sits left of the view key and shows only away from today. Suggest a future local slot when creating an event today. Respect a chosen time or resumed draft. List alerts in firing order, longest lead first (2026-11-13). Respect [date-only reminders](../product/rulings/be-told-glance.md).
