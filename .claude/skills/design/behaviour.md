# Design behaviour

How screens behave and what they say. Values (colours, type sizes, radii, spacing, motion durations, glass recipes) are not here: they live in the mockups in `design/mockups/` (the rules board is `DesignRules.dc.html`, the open decisions `Decisions.dc.html`) and in `design/tokens.toml`. Parity between the shells is the same behaviour, words and selector ids, never the same pixels.

## Rooms

A mobile screen is one of seven rooms, and nothing else. The room owns the header, the back control, search, the empty/loading/error states, the status host, selection and the gutter; the app supplies content and copy. A screen that hand-rolls any of those is a finding, not a variant.

| Room | Anatomy | Examples |
| --- | --- | --- |
| `HomeRoom` | the vault lockup (the vault's mark and name, one status line under it with its one verb), round Search and Settings keys at its trailing edge, then one `widgets` block: a widget per app, each a face at a size or its invitation | Home |
| `AppPlace` | **the title in the top row**: the app's name large at the leading edge on the same row as at most two trailing keys (iOS 26 Photos' "Library"), the scope line (`HeaderSubtitle`) directly under it, no empty band and no row of chips under it, the app band floating at the foot | Photos grid, Calendar, Reminders |
| `PushedPage` | **a round back key** (the chevron alone in a glass circle, spoken "Back to {parent}", the parent computed by Rust, never a string) and at most one trailing action in the top row; **the title large at the leading edge at the head of the content**, scrolling with it, the scope line under it; a hero first (a person, a workout) is the title, so no second one is drawn; a "…" key that opens the platform menu counts as that action | album, contact, document, settings sub-page |
| `EditorRoom` | full screen, autosave, close = done, band hidden, status line hosted inside; prose autosaves; a structured form saves on an explicit Save, drawn with X (cancel) and the title in the room's own header above the form (`PartHeader` `sheet`) so the keyboard never covers it, and keeps a new item's draft across a kill (ruling 29), Locker's excepted | note, document, expense, event |
| `SheetRoom` | grabber, title carrying the noun, at most one ink button, status line hosted inside | confirm delete, pick date, add to album |
| `SystemPlace` | `PlaceHeader` and section or row blocks only; a place root draws the Home band, a sub-page keeps its back key | Settings, Backup |
| `StageRoom` | full-bleed media ground, no header and no band, the caller's own floating chrome, one close act reached by a control and by a swipe down | photo lightbox, slideshow, video |

**Home is a board of widgets** (`HomeWidgets.dc.html`, built from the `HeaderLockup` and `Widgets` parts). Rust says which widgets, their size class, face and state, the rows, and every word; the shell draws four columns on the `widget*` metrics in `design/tokens.toml`. The order and sizes are the same at every stage (Calendar and Reminders medium and tall, Photos large and tall, Money, Health, People and Locker small, Notes and Docs medium); only the welcome card above the grid comes and goes on day zero. A widget with nothing to show invites with one quiet action in its app's colour, or, when the app holds something and only has nothing to show now, says so in ink ("Nothing due today"); one that could not be read is never drawn empty. A title or a line too long for a widget wraps to a second line and does not end in an ellipsis. Reminders counts what is due today; with none due it says "Nothing due today" even when undated tasks wait in the Inbox. Calendar says "No more events today" once today's events have ended. A widget's spoken label names its app and what it holds. The photo plate is opaque, so it reads over any thumbnail in either appearance. The status line in the lockup is not the docked status line: one sentence, one verb when it needs one, a dot for its tone.

`StageRoom` takes none of the room furniture on purpose: one piece of media has nothing to be empty of, nothing to search, no list to select from. What it owes is a way out, so a stage that brings no chrome gets the room's own close key. **The Photos viewer is a light page, not a stage** (only its slideshow is one): it opens photo-only on the page's own ground, with no black letterbox and the details closed every time; (i) or a swipe up opens the details and the photograph shrinks up (an M3 bottom sheet on Android), (i) or a swipe down closes them before a swipe down closes the viewer; the floating bar is the page's last row, so it never covers the details.

The shell's places are not apps. `ShellModel.Tab` is `home`, `chat` and `backup`; Chat and Backup have no tile and no catalogue row. **Chat** follows `HomeRoom`'s frame: the shell band at its foot, hidden only while the on-screen keyboard is up for the composer (a hardware keyboard keeps it), one filled ink element (Send, Stop while a turn runs); with nothing typed Send is a quiet disc with a clearly legible soft arrow, never the filled key faded to nothing. Its status line ("Looking in Tasks…") sits just above the composer while a turn runs, and a card in an answer pushes the real row's route over the shell so back returns to the chat. **Chat opens to a ready conversation**; its header holds the title, one **Chats** key (the clock) that pushes the Chats page (a chevron back, the threads newest first, search by the foot's key, no band under it) and, only inside a saved chat, the New chat pencil. There is no drawer and no New chat button.

**Wide screens get a readable column (ruling 27).** On an Android tablet, a foldable's inner screen and an iPad, the page's content and the floating band cap at `CentraidGeometry.readableWidth` (720 dp/pt, `design/tokens.toml`) and centre, with the page colour either side; a phone is narrower than the cap and unchanged. The cap lives once in each shell's room scaffold (`AppPlace`, `PushedPage`, `EditorRoom` and the band), never per screen; on both platforms the shell band caps itself wherever it is drawn (Home, Chat, Backup), and Backup's page is in the column while Home's widget grid keeps the full width (ruling 30). Photos (its justified rows) and the Calendar's Day, Week, Month and Year grids opt out and keep the full width; the band stays capped there too. Sheets are left to the platform (Material caps at 640 dp, iOS sizes them on iPad). Board: `ReadableColumn.dc.html`.

Six rulings sit behind the rooms and are not re-decided per screen: trash, casing, editors, push-versus-sheet, the band under a selection, and where Settings is reachable from.

## App roots

**One way home.** The band holds the Home key, up to four places and the search key. Back chevrons appear only on pages you drill into. A swipe in from the leading edge of an app root (the trailing edge in right-to-left) is the Home key too: on iOS the root states it itself, since hiding the back chevron also puts the system swipe away; on Android it is the system back gesture, which pops the root. **Under the title an app root draws at most the subtitle and one control row** (a view picker leading, its stepper trailing): the period or scope and its count are the subtitle ("November 2026 · 8 events"), never also a heading or a second line in the content. The shell band lists Home, Chat and Backup, never an installed app; every app is a tile on Home. A locked Locker keeps the whole band (Home and the plate of its places, dimmed with none lit, no search): a tap on a place starts the unlock and lands there once it opens.

| Slot | Holds | Never |
| --- | --- | --- |
| Header, title | **in the top row on every screen** (item 23, 2026-11-09): an app root draws it large at the leading edge beside the trailing keys, a sheet inline beside its close key; a pushed page draws it large at the head of its content under the round back key (and no section heading repeats it). The scope line (`HeaderSubtitle`, count) is the only thing under it. A detail page's hero (a person, a workout, a Locker item) stands in for the large title, and the bar keeps the page's name for VoiceOver | an app root's title under an empty key row, a second large title in the content |
| Header, trailing | at most two keys: a glass tool key (the filter menu) and a filled `+` in ink (every app, the same); Select where the app makes nothing | a word, a third key, search, any other menu (a "…" that opens the platform menu is allowed on a pushed or stage page, never on an app root) |
| Header, filter | **the filter is always the funnel**: one button that opens the platform's own menu (SwiftUI `Menu`, Material `DropdownMenu`), in every app that filters or sorts: filters as checked options, a Type / Modified / Tags style filter as a submenu, then the sort, then any view choice. Rust finishes the whole menu (`FilterMenu`) and says whether a filter is on (`filtering`): the funnel is then drawn solid, never a dot or a count, and "Clear filters" stands first. While a filter is on it also shows as one chip under the title naming it (`FilterMenu.chip`, "PDF · This month"), whose ✕ clears it (owner ruling 2026-12-01). A sort or a view never lights it. Ids `<app>-filter-menu`, `<app>-filter-<section>-<option>`. A scope the page is in (a notebook, Money's month) is the title's second line (`HeaderSubtitle`), with a ✕ when it can be cleared | a chip row, a sort sheet, a second sort control, a filter in More |
| Band, trailing | the search key, id `band-search` on both shells; tapped, the field takes the band's place at the foot, focused and just over the keyboard, with a ✕ that closes search and brings the band back. An app with no search draws no key | a bar under the title, a More row, a header glyph, a place in the plate |
| Band, zoom | a view of the same things (Photos' Years · Months · All) is a segmented control in the band; away while selecting | a chip, a toggle in More, a second floating bar |
| Band, places | two to four places, then More | a filter |
| More | an `OptionSheet` titled with the app's name, a tile, subtitle and chevron on each row, in the board's order: following (with the phone's permission state) first, the app's own rows, Import and Export, Trash, and the stop row last | Search, Sort, a filter |

An app has one home. Calendar (`Calendar · Calendars · More`) and Reminders (`Reminders · More`) are two apps with a home each, and Tasks is not an app of its own: the tasks are Reminders'. Every band ends with More; a one-shot tool is never a band tab.

## Muscle memory

One set of rules, the same in every app (owner, 2026-11-25). Values and words are in the mockups and the kit; these are the behaviours.

- **Long-press** a row opens the platform menu of what can be done to it (the same verbs as its detail page). It is the only place a verb needs no screen of its own.
- **A trailing swipe moves a row to the trash** with no confirm; the status line's Undo and the trash cover it.
- **Select** is one mode with one bar. Any verb the bar offers acts on one item or a hundred as **one commit with one Undo**. The band hides while selecting.
- **Here.** `+` inside a notebook, folder, album, list, task list, account or day files the new item there; `+` from a person's page links that person. The place is pre-filled and can be changed.
- **Capture in two seconds.** `+` opens with its primary input focused. Money opens New transaction with the amount focused and the last-used account chosen (Import statement is its first row); Reminders turns a typed date into a chip that can be removed; People logs a touch in one tap; Docs offers Scan and Choose file.
- **Keep my place.** Back restores the scroll position, the search term and the filter of the page below. An app root remembers its view (Day or Week, the photo zoom level) across launches; a cold start anchors time views to Today. The ✕ on search clears the term; Back does not.
- **Star** is the one mark of importance (Docs, People, Locker, Photos, Reminders). Notes keeps Pin, which is about position. Archive hides without trashing.
- **Prose autosaves; a form has Cancel and Save** and the one "Discard changes?" sheet when dismissed with changes.
- **Mentions, guests and places** join both sides on their own and show apart from hand-made links; **a photo or scan taken inside another app** is filed with that item.
- **Phone-sourced values** show "Phone says" or "Statement says" on the detail screen only.

What each is made of, in rooms and blocks, is in [the app plane](../change/app-plane.md).

## Reminders on a Calendar day, and Overdue

Calendar follows Apple's: a dated reminder is a row of its day, and the day is where it can be ticked (owner, 2026-11-09, "follow Apple"). The tick is the task's own action, `task.complete` or its reopen: actions belong to kinds, not apps, so Calendar runs the same one Reminders does and holds no write of its own.

| Moment | Draws | Never |
| --- | --- | --- |
| A dated reminder on a Calendar day | a row (Day's list, Week's and Day's hour grid, an all-day chip) with its check circle in the list's colour; a tap on the circle ticks it, a tap on the row opens it in Reminders | a Calendar-owned write, a second Reminders page |
| A ticked reminder | stays on its day with a filled circle; the circle un-ticks it; the status line says "Task done" with Undo, in the words Reminders uses | the row vanishing, a toast |
| A repeating reminder | every occurrence on its day: the open one is the real row and ticks; a later one is the series' projection, drawn read-only (its circle opens the reminder instead of ticking) | one row for the whole series, a tick on an occurrence that has no row |
| Overdue on Calendar | Day on today: an Overdue group above the day, oldest first, each row saying how long ago, ticking like any other; no Catch up verb (that page is Reminders') | the group on any other day, in red beyond the state colour |
| Overdue in Reminders | the Today list opens with an Overdue section at the top, its Catch up verb leading to the Catch up page; the Catch up page stays where it is | a separate "You were away" notice: Apple has none, so there is none |
| The Reminders home | the smart lists, My Lists, the Inbox's count (the true total of open reminders in it, never the board window's), and the filter funnel, which stays | a count that stops at 100 |

An event's alerts are shown **longest lead first** (owner, 2026-11-13): the first alert is the one that fires first (1440 then 60; 30 then 10), the editor's Reminder holds the longer lead and Second reminder the shorter, whatever order the member typed them. The order typed is not kept; the vault holds a set.

A task's alerts (owner, 2026-11-18): a timed reminder alerts at its time by default, and "Early reminder" adds one earlier alert beside it; the editor offers None, 10 minutes, 30 minutes, 1 hour and 1 day, and None means the alert at the time alone.

## Status line

State is reported on **one status line** and never a toast. It is a single persistent line docked at the foot of the place directly above its band, or at the foot of a pushed page, sheet or editor, which draw no band. It is a sentence in the small style (the refusal tone when refused), updated in place: no stacking, no overlay, no auto-dismiss animation, no dot, at most one inline text action. It is dismissed when the member navigates away (W-8): only an act that itself leaves the page (Move to trash on a detail page) carries its line, with Undo, to the page it returns to. The shell's import line takes the same seat: progress, then outcome, one action, and a close key once the work is done. No badge counts, red dots, bounces or parallax.

**Every undoable action says what happened, with Undo.** After a write the core can take back, the line is one fragment of what happened ("Note pinned", "Tag added", "{title} moved to trash") with the verb "Undo"; tapping it runs the core's inverse and the line says "Undone" with nothing more to tap. A write the core cannot take back (it asked first, or it writes nothing) says its fragment with no verb. An Undo whose record changed again is refused in the core's plain sentence ("This can no longer be undone: it has changed since."), and the later change stays. One kit door does all of this (`kit::undo`, see [inverses](../change/app-plane.md#4-the-action-catalogue-m4)); the verb is the kit's one `StatusActed` event on every screen.

A screen's load is a skeleton (`ReadStateView` in Compose, `PageReadStateView` in SwiftUI). A spinner (`KitSpinner`, `StageSpinner`) exists only for work with no shape to draw (a save in flight, a transfer starting). Work whose count is known gets a determinate bar and exact counts: a local-first product always knows how long.

## Trash

**One rule in every app (#1185).** Every item can be moved to trash, restored and deleted forever, and every trash can be emptied. No app offers restore only, and none promises a destruction it cannot perform: the vault's shared verbs (`entity.trash`, `entity.restore`, `entity.purge`, `entity.empty_trash`) do all four for every kind. The kind registry holds, per kind, its trash noun and inverse (`crates/domain/src/kind.rs`). The words are the kit's (`strings/shared.rs`, `kit/trash.rs`); an app passes only its noun (item, note, person, task, document, photo, event, workout, transaction) and, where something goes with the record, the first sentence of the purge confirm.

- **Verb and line.** "Move to trash", asking nothing (Undo and the trash restore it). Then the status line "{title} moved to trash" with Undo; a restore says "{title} restored" with Undo.
- **Entry.** "Trash", secondary "30 days, then erased", in the app's More sheet. The page header is "Trash · {n}".
- **Row.** "Deleted {day date} · Erased {day date}", actions "Restore" and "Delete forever". Trash lists only what was trashed on its own: what went with a holder or an item comes back with it, never alone.
- **A holder's confirm names how many.** Trashing a notebook, folder, task list or account that holds items says the count, and one Restore brings everything back. A list and an album never take their members.
- **Confirms** (outlined, destructive). One row: "Delete this {noun} forever?" / "It leaves this vault for good. This cannot be undone." / "Delete forever". The whole trash: "Empty trash?" / "Everything in trash leaves this vault for good. This cannot be undone." / "Empty trash". An app may replace the first sentence with what goes with the record; the last is always "This cannot be undone."
- **Photos' trash is a grid.** A photograph is recognised by its thumbnail and picked many at a time, so Photos keeps its Trash as a shelf of thumbnails instead of the kit's list of rows. It is held to the same four verbs and the kit's words; "Empty trash" is the shared verb, and purges exactly what the member saw if something was trashed since.
- **A photo no backup device holds whole carries a warning (owner, 2026-11-23, #1209).** Before "Delete forever" on one photo, on a selection, and before "Empty trash" over photos, the confirm adds one amber line above its body: "This photo isn’t backed up yet. No backup device can bring it back." (a count form for several: "3 of these photos aren’t backed up yet. No backup device can bring them back."). The member can still delete, the button and the rest of the confirm are unchanged, and a photo that is backed up gets no line. "Backed up" here is the Backup screen's own test for Photos and files: every chunk of the original confirmed at a backup device. Boards: `TrashPhotosConfirm`, `TrashPhotosConfirmMany`, `TrashPhotosEmpty`.
- **A trashed record is gone from every surface**: the grid, Today, search, notifications. A repeating event or a holder is trashed whole. A followed record the member trashed stays trashed when the source sends it again.

## Backup and restore, per class (#1209)

- **Three classes, drawn apart.** The Backup page's "In this backup" block (before "Backup devices") has one row per class: Records, Photo previews, Photos and files. Each row says what is backed up (a time, or a count), the count and reason that wait, and a state on the right: "Backed up", "Waiting", or "1 of 2 devices" when only some backup devices hold it. A class counts as backed up when every paired device holds all of it. The old per-app list is gone; the core no longer fills it.
- **"Backed up" stays per class and never claims more.** Records acknowledged with photos waiting read "Backed up 2 minutes ago. 120 photos waiting for Wi-Fi." in the card, and Home's line says the same. Never "continuous", never "all backed up" while a class waits.
- **One vault per phone.** No vault shelf, picker or switch anywhere; Settings has no Vault section, and no word says "vaults". Restore brings back the one vault.
- **Restore opens the vault after records.** The restore page lists the three classes in order (Records restoring, then Photo previews, then Photos and files, newest first). Once records are back the vault opens and Home's line reads "Restoring previews. 312 of 1,240 back.", then "Restoring photos. 410 of 1,282 back." Photos shows the scope line and a down arrow on a photo whose original has not come back; opening it says "This photo is still coming back. Showing its preview." with "Load the original". Counts and bytes only, never a time estimate. Boards: `RestoreRecords`, `RestoreOpened`, `RestorePhotos`, `RestorePhotoOpen`.
- **A backup device older than this phone says so.** The `too_old` reach reads "{name} needs an update" with "{name} runs an older version than this phone. Update it, then back up again." and "Back up now". It is not the pair-again state: the pairing is still good and nothing is sent until the device is updated. Board: `BackupTooOld`.

## Search and Ask about

Search says what it searched for, and offers the assistant when it found nothing ([#1097](https://github.com/srikanth235/centraid/issues/1097)).

| Moment | Draws | Never |
| --- | --- | --- |
| The core corrected a typo (the exact answer had fewer than three rows and a word a slip away added some) | one line directly over the open field (under it on Home's search page and the Chats page): "Including results for “sunscreen”" (`strings::shared::search_corrected`, id `search-corrected`), drawn once per field component; the machine puts the search field state's `corrected` in state | a banner, a toast, a second row of results, the line over an exact answer or when the corrected words added no row, or over rows for a term since changed |
| Home's search, matched or not | the Ask row at the foot of the answer: “Ask about “zzqx”” (`strings::shared::search_ask_about`, id `search-ask-about`). The shell switches to the Chat tab and sends "Find zzqx". The machine finishes the whole row (`SearchAsk`: label, question) in the search field state's `ask` block. | a second sentence, a button inside a row, an action in the empty state |
| An app's own search (Notes, People, Docs, Calendar for events, Reminders for tasks, Photos, Money) | the same Ask row whenever the machine supplied one in `search.ask`; it opens the one Chat with the typed text as the question (Chat is never scoped to an app). Both shells draw this machine-owned row through `RoomRowBlock`. **Locker's search never offers it**: its term can itself be a secret | a second presentation, a row the view decides to add |
| A search matched the name of a notebook, album, task list or Docs folder | one container row per match above that app's result rows: its kit glyph, title and kind in a soft word, id `search-container-<entity>-<id>`. Both shells draw each machine-owned row through `RoomRowBlock`; a tap opens it through the shell's one row router. A matched container is an answer: the no-match sentence is not drawn over it | a second router, a row of the view's own, "nothing found" over a notebook that was found |
| A search matched only words an earlier version of the item held (a note, event, task, person, document, photo, transaction or workout edited since) | the live item once, with a short line "In an earlier version" in the row's own meta position (a search row's meta; Home's second line after the kind; Calendar's line under the title), the same words in every app's search and Home's; a tap opens that item's Earlier versions (`<app>.earlier`), where the words can be read. An item that matches what it says now, or both, is the ordinary row with no line. Photos' search draws such a photograph as a row (thumbnail, title, the line) in a group under its grid, because a tile has no line; a photograph the grid already shows is not repeated; a Notes link sheet offers what things are called now | a second row for the same item, a different phrase per app, the line over a row that matched now, a row that opens the item when the words are only in its past |

## Controls

**Chrome is the platform's; content is the kit's.** The navigation bar (back, title, trailing verb) and a sheet's grabber and detents are drawn by the platform, never by a screen. Everything under the bar is drawn from the kit, never hand-rolled.

| Control | Kit (iOS · Android) | Behaviour |
| --- | --- | --- |
| Ink button | `KitInkButton` · `InkButton` | the one thing to do: full width, in ink in every app (owner, 2026-12-02); destructive is the outlined state-red variant at the same width, or, in a stop-following confirm (`ROOM_CONFIRM_CLASS_FILLED`), the filled red key beside Cancel. At most one filled element per view |
| Outline button | `KitOutlineButton` · `OutlineButton` | a secondary verb: hugs its label, aligns with the leading edge of the text above it |
| Link | `KitLink` · `KitLink` | a verb that reads as words, in ink and semibold in every app (owner, 2026-12-02); a link into another app wears that app's colour on its icon |
| Choice stack | `KitChoiceStack` · `ChoiceStack` | alternatives stacked vertically (an Ink button with Cancel or Not now) in one column sharing one full width |
| Icon key | `KitIconKey` · `IconKey` | 44 target |
| Chip | `KitChip` · `KitChip` | a filter or a choice among several; selected is never the accent |
| Segmented | `KitSegmented` · `KitSegmented` | one of two to four views |
| Stepper | `KitStepper` · `KitStepper` | previous / next, each key with its own id |
| Check · Switch | `KitCheckBox`, `.kitToggle()` · `KitCheckBox`, `kitSwitchColors()` | a check has four states: off, on, mixed (a dash: won't do) and partial (half filled: started) |

Width belongs to the control, not to the call: there is no per-call width switch. Rulings that hold for every control:

- **Chrome and floating controls.** Headers and tab bars are the platform's own, glass on iOS. Floating controls (the app band, its round keys, the search field, the Photos selection bar) take each platform's native look: Liquid Glass on iOS 26 (system material before it, paper under Reduce Transparency or Increase Contrast), source-backed frosted glass on Android 12+ with a translucent tint on earlier supported versions and an opaque plate for high contrast or secure rooms. Content stays paper. Parity between shells is the same behaviour, words and selector ids, not the same pixels. One row height of 44, page margin of 18, text follows the system size within a cap, text in a fixed-height box is clamped never clipped.
- **The keyboard never covers a focused field.** A page that scrolls and pins its answers at the foot (the words pages: Pair, Restore, Recovery key) rides the keyboard with the footer above it, and the field the member is in is scrolled into the middle of what is left, so neither the keys nor the footer's buttons sit over it (`WordsFrame` on iOS, `revealWhenFocused` on Android). The round X that leaves such a page carries its id on the button itself.

- **Destructive** confirms through `ConfirmSheet`, never an alert or a confirmation dialog.
- **Disabled** is drawn on the leaf, never a faded container, and a disabled verb is still drawn so the member sees what becomes possible.
- **Targets** are 44. A 34 target exists only inside a dense row, through the named constant (`targetMinFine`).
- **Radii and values** come from the generated tokens; a literal radius or colour is a finding.
- **Pressed is the one interaction state**, under the finger on the control's own rung: never a ripple, a scale or an opacity. A tappable row is a `Button`, never a tap gesture.
- **Haptics**: one selection tick when the lit tab of an app's band changes; nothing else buzzes. A success haptic fires when the write resolves, never at the tap.
- **Loading, empty and failure** go through the shared read-state view (`ReadStateView`, `PageReadStateView`); a bare spinner outside the kit is a finding, and an empty state with something to do carries its action.
- **A "…" key opens the platform's own menu** (SwiftUI `Menu`, Material `DropdownMenu`), unless Rust marks the menu a sheet (`RoomMenu.sheet`, with its `title`): then it is an `OptionSheet` of icon rows, the trash row last, as a detail page's boards draw it (NoteMenu, PersonMenu). Rust finishes the rows and their words. The Photos viewer's (Slideshow, Add to album, Adjust location, Download) is the popover model. A row whose verbs would otherwise sit only behind a long-press draws a trailing "…" key (`RoomRow.menu_key`).
- **More and Reads** sheets are `OptionSheet`s; a `NavigationStack` inside a sheet is for a sheet that pushes. An `OptionSheet` takes the height of its rows (one fitting detent on iOS, the M3 modal sheet opened at content height on Android), is one surface (the rows stand on the sheet itself, grouped by hairlines with none under the last, no inner card on the sheet's ground) and sits on the system's own sheet background. **Every sheet on iOS 26** (fit or tall, a form, a picker, a confirm, a routed sheet page) sits on the system's own sheet ground (Liquid Glass), set once in the kit's `SheetPresentation`; the cream `sheet` surface is the pre-26 fallback, and the ground of every sheet when Reduce Transparency or Increase Contrast is on (owner ruling 26, 20 November: the More and Add sheets stay compact glass for everyone else, and turn opaque for a member who asked for none; the audit excuses a flag on a sheet only per element, each with a screenshot proving its text whole and legible, never a whole screen). A grouped card or field inside a sheet takes the system's grouped fill (`sheetCardGround`), never a cream or white slab of its own. Android keeps the M3 modal bottom sheet.

## Colour

**Colour has one job each.**

- **Four tiers, each with one job (owner, 2026-12-02).**

  | Tier | What | Where |
  | --- | --- | --- |
  | Ink | every control: the header `+`, every filled button and a sheet's Save, switches, ticks, the band's lit tab, text links | every app, the same; drawn in `--accent` with `--on-accent` words (the page's own ink in dark) |
  | Meaning | red for destructive or failed, amber for attention, green for done | only where it is true: in words and badges to say overdue, pending or done, never as decoration |
  | The member's colours | lists, calendars, tags, photos | the loudest colour on a screen |
  | App colour | an app's identity | only where another place refers to that app: its Home tile, its icon, a linked row, a mention, a search result, a card in Chat. Not inside its own app: an app's hue is not used for its controls or its headings |

- An app colour is chosen so it never collides with a state that appears inside the app (Calendar red is out of Calendar because overdue is red, so Calendar keeps the logo blue; Reminders is a pine teal clear of every state colour; Money is not green because income is). A chart's data marks are content, not controls: inside Health every metric wears the Health colour (owner, 2026-12-02). Anything shown from another app, a linked row's icon among them, uses that app's colour. Rust hands a shell an app hue only for such a reference (a mention, a linked or search row, a Chat card, a Home widget) and never for a control or a heading inside the app's own rooms; a smart-list tile is a white card with its icon in a list colour (`reminders_smart.rs`), so red no longer means Scheduled.
- The shell has no colour of its own (Welcome, Home, Chat, Backup): its accent is the native ink, the same ink every app's controls wear; its tonal ground (a tinted key, an icon tile) is `accentTint`, the boards' lichen.
- Lists, calendars and categories draw from one shared palette, only as dots, bars, tiles and big titles. A month day with anything on it carries one neutral dot in the meta ink, never a calendar's colour (owner, 2026-12-01, D12). There are no red, amber or green lists; an imported red list becomes raspberry.
- Colour is never the only channel: every app mark is told apart by silhouette alone.

The values are in `design/tokens.toml`; the reasoning per app is on the rules board `design/mockups/DesignRules.dc.html`.

## Accessibility

- Text is 4.5:1 or more and controls 3:1 or more, in light and dark, on every surface they land on.
- Glass turns solid under Reduce Transparency (and Increase Contrast on iOS), on any OS version. Android bands use source-backed Haze blur on API 31+ and a translucent tint on API 24–30; Android high-contrast text and secure rooms use an opaque plate. Android has no Reduce Transparency setting to mirror.
- Cards reflow at large text sizes. Both shells follow the system text size up to the largest the system offers (iOS Dynamic Type up to `accessibility5`, Android font scale 2.0; owner ruling of 8 November), set once at the root, and layouts reflow from `xxxLarge` / 1.3 up; the band's labels hold their size at every setting, and so do the words inside a badge and along a chart's axis, like the calendar's seven-day grids (held at `xxxLarge` / 1.3; the figures a member reads, a total or a value in a row, never hold: they stack under their name or shrink, and are never cut to an ellipsis; a choice row's value drops under its name, a quoted command breaks at its spaces and never at a hyphen, a calendar block's title wraps inside the block (a thin lane turns it down the block, a task in one stands tall under its check), an all-day chip's name wraps whole and the all-day lane shows every chip or fades at its foot, and a viewer's stamp is two lines, the date then the time, each shrinking before it wraps). Components survive the largest permitted size, reduced motion, light and dark, VoiceOver and TalkBack, and RTL (leading and trailing, never left and right).
- Reduced motion is honoured everywhere: the slide or entry becomes the change.
- Text in a fixed-height container is line-clamped, never clipped. State is never expressed with container opacity. Icon-only controls carry a label; decorative glyphs say so.
- Targets and rows are 44 on iOS; Android draws the same sizes and holds the platform's 48dp hit area (Compose widens a smaller control's touch bounds to 48; the accessibility suite measures the touch bounds), and the page margin is the token's; a band holds at most five destinations because a tab below 44 stops being a tap target.
