# Links and search

## Which relationships are intentional?

Use one picker for linkable records (#1214, 2026-11-26), opened by "Link to…" at the end of an item's Linked section and, outside Locker, in its menu. Show both ends of links, guests, places and people in photos. A guest need not have an email address. Keep Chat threads out of the picker. A capture filed with its parent has a different lifetime from a link.

An item's page has two sections and no more (#1301, 2026-12-23).

- **Linked** is what the member joined, by hand or by naming it in a text, each with a quiet reason and a remove key.
- **Around this** is what the vault noticed. A shared person comes first, then a shared place, then this item's exact name in a text, then the closest in time. One row for each app; several of a kind fold into one that opens them. Three rows, then Show all. A Link key moves the row up into Linked.
- Time counts only for what happened at a moment: an event, a photo with its capture time, a payment, a workout, a touch, a journal entry and a reminder with a date. The day something was added or imported is never a reason.
- A person has "In your vault" and a place has its own list, so neither has Around this. Locker is in no one's Around this or Linked, and has only its own Linked on its own page.

- A person link is deliberate. Money alone can propose a payee match. Wait for confirmation and respect a dismissal for that visit.
- A picked mention follows the item through renames and duplicate titles. Handwritten `[[title]]` can resolve to all live matches. Export readable titles. A link to an item in Trash stays, opens it there and offers Restore, which mends the link without editing the note (#1301, 2026-12-23). Purge leaves plain text. An exact, case-sensitive whole name that is not linked counts as Around this ("Names this"). Require a tap to connect.
- Use `@` for items only. The mention sheet omits Locker. Manual links and typed titles can point to plain Locker titles. Manage Locker’s own links behind its wall. No secret in a label or mention. See [link cases](../../../../crates/vault/tests/suite/links.rs).
- Merge equivalent tags and named categories without dangling references. Renaming, merging or removing a tag updates written tags too; adding one never writes in the note. Tagging is not an edit, so “edited” keeps its time (#1301, 2026-12-23). Keep one name across differences in case, accents, spacing and hyphens.
- A tag chip anywhere opens the tag's page: everything that wears it, from every app, grouped as search is, each row as its own list draws it. Rename, Merge and Remove tag work from there. One Undo puts a removed tag back on every item. Locker's items are never on it and never counted (#1301, 2026-12-23).

## Why did this match?

Use one vault search everywhere, including Money (2026-11-19). Stay in place and keep results and scroll on return. Search current facts and retained versions where history exists. Show the live item once with context. A historical-only hit goes to Earlier versions. Trash removes both. Title pickers use current names.

[Search rulings #1244](https://github.com/srikanth235/centraid/issues/1244) govern relevance and coverage.

- Keep all matches reachable. Recency breaks ties. Opening a result adds no ranking signal. Correct sparse results only to words the vault holds and disclose corrections that add matches. Use consistent normalization across scripts, accents, dates and amounts. Say when indexing is incomplete.
- One best match, not said again below, then each app's own (#1301, 2026-12-23). "See all" shows only where there is more. A result is the row its own list draws, plus the line that matched. A kind is said only where no heading says it, and names follow in order after the best match.
- One letter lists the titles and names that start with it, in order, through the title index. Nothing is the best match then (#1301, 2026-12-23).
- A leading `#` finds only what wears that tag, in every app.
- Home gives each app its own room. A leading or trailing app name can narrow the query visibly. Fall back to the literal query on no results. Inside apps treat it literally. No facet chips. Keep the last ten opened terms on this device with Clear. Never keep Locker terms, including a scoped Home search.
- Include depicted people, dates, amounts and statement wording. Attachments match as themselves with the containing item’s name. Leave relative dates to Ask about.
- Search Chat titles and member words only. Health finds metric names and workouts, excluding individual readings. Locker exposes plain fields only, even in history. Opening requires unlock. Never offer Ask about in Locker or index secret material.
