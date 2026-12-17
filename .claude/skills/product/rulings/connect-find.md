# Links and search

## Which relationships are intentional?

Use one picker for linkable records (#1214, 2026-11-26). Show both ends of links, guests, places and people in photos. A guest need not have an email address. Keep Chat threads out of the picker. A capture filed with its parent has a different lifetime from a link.

- A person link is deliberate. Money alone can propose a payee match. Wait for confirmation and respect a dismissal for that visit.
- A picked mention follows the item through renames and duplicate titles. Handwritten `[[title]]` can resolve to all live matches. Export readable titles. Purge leaves plain text. Suggest unlinked mentions only for exact, case-sensitive whole names. Require a tap to connect.
- Use `@` for items only. The mention sheet omits Locker. Manual links and typed titles can point to plain Locker titles. Manage Locker’s own links behind its wall. No secret in a label or mention. See [link cases](../../../../crates/vault/tests/suite/links.rs).
- Merge equivalent tags and named categories without dangling references. Tag edits update written tags too. Keep one name across differences in case, accents, spacing and hyphens.

## Why did this match?

Use one vault search everywhere, including Money (2026-11-19). Stay in place and keep results and scroll on return. Search current facts and retained versions where history exists. Show the live item once with context. A historical-only hit goes to Earlier versions. Trash removes both. Title pickers use current names.

[Search rulings #1244](https://github.com/srikanth235/centraid/issues/1244) govern relevance and coverage.

- Keep all matches reachable. Recency breaks ties. Opening a result adds no ranking signal. Correct sparse results only to words the vault holds and disclose corrections that add matches. Use consistent normalization across scripts, accents, dates and amounts. Say when indexing is incomplete.
- Home gives each app room after Top hits. A leading or trailing app name can narrow the query visibly. Fall back to the literal query on no results. Inside apps treat it literally. No facet chips. Keep the last ten opened terms on this device with Clear. Never keep Locker terms, including a scoped Home search.
- Include depicted people, dates, amounts and statement wording. Attachments match as themselves with the containing item’s name. Leave relative dates to Ask about.
- Search Chat titles and member words only. Health finds metric names and workouts, excluding individual readings. Locker exposes plain fields only, even in history. Opening requires unlock. Never offer Ask about in Locker or index secret material.
