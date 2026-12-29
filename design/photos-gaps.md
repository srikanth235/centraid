# Photos: UX gaps against the phone's built-in Photos app (proposal)

Status: **the P1 rows (scrubber, drag-select, viewer strip, On this day, viewer camera details) are approved and built (2026-12-03); the rest is a proposal, not approved.** Patterns only; no names, icons or artwork are copied. Nothing here changes a ruling. Boards for the P1 rows are in `design/mockups/` (light only; dark twins are generated) and show "not approved" until the owner approves them. No code has been written.

Sources: rulings (`product/rulings/*`, Photos entries), `design/mockups/Photo*.dc.html`, `crates/screens/src/room/photos.rs` and `photos/editor.rs`, `mobile/iosApp/Sources/Kit/PhotoGridCanvasView.swift`.

## What exists

- **Built:** equal-square grid, the newest at the foot, with month and year headings at Months and Years only; zoom as a Years · Months · All segmented control; Show filter (All, Videos, Starred); Select with Organize, Star, Trash; viewer as a light page with pinch zoom, double-tap, horizontal swipe and a strip of neighbours, swipe up/down for the inline details (caption, captured with Adjust, file, camera card, place, albums, tags, links); crop, rotate, straighten and flip saved as a new photo; slideshow; video playback; albums, Places (named-place cards, rename, merge), search incl. earlier versions; Star; Archive; trash grid with the not-backed-up warning; delete from the phone too; load a missing original; Free up space.
- **Decided by the core, not on the phones yet:** playing a Live Photo (target), and Adjust, Filters, Draw and a video’s Trim in the editor (target). The grid already marks a Live Photo.

## Gaps

| # | Gap | Built-in Photos does | Centraid today | Proposal | Pri | Rulings |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | Scrub a long library by date | A thin scroll indicator at the trailing edge; dragging it moves through the library and the subtitle reads the date | Not built, no board. Years · Months · All only changes density; a library of 20,000 photos is a long fling | `PhotosScrubber`: a thin draggable indicator for the whole library, the date as the header's subtitle while it is held. Rust supplies the total and each run's date; the shell only reports position | P1 | Photos justified rows (2026-11-19); keep my place; no wall-clock budgets |
| 2 | Select many fast | Tap Select, then drag a finger across thumbnails to select a run; counts in the title; Select all; Share in the bar | Built: Select key, tap to pick, bar with Organize, Star, Trash. No drag-to-select, no copies sent from a selection (viewer sends one at a time) | `PhotosSelectDrag`: "4 selected" title, Done, check marks, drag across tiles selects the run (reverses on drag back), bar adds **Send copies** (hands copies to the share sheet) | P1 | Sharing non-goal (a copy handed to the OS only); share needs no owner check (2026-11-26); selection slot |
| 3 | Move through neighbours in the viewer | Photo follows the finger as you swipe; a thin strip of neighbours you can scrub; swipe down drags the photo and fades the page, then dismisses | Built: swipe emits a page index (a step, not a follow-the-finger carousel); prev/next keys; swipe down only closes details first, and does not close the viewer | `PhotoViewerStrip`: strip of neighbours above the bar, current one larger and ringed; drag scrubs, tap jumps. Behaviour: swipe down with details closed dismisses (the existing StageRoom rule says a swipe closes). Strip is part of the light page, hidden in a slideshow | P1 | Viewer is a light page; details closed every time; reduced motion |
| 4 | Resurface a day | Memories and Featured photos | Nothing. "Photos Memories" copy was audited out in #805 | `PhotosOnThisDay`: a row of cards at the top of Collections (moved from the top of the Library, owner 2026-12-04): "A year ago", "3 years ago" for today's date, each opening the day's photos as an ordinary shelf. Date only, no scoring, no generated movies | P1 | Recognition-plane non-goal allows date-based resurfacing ("On this day"); Home layout is fixed (do not add a widget) |
| 5 | Camera, file and place facts | Info panel: file name, lens, focal length, aperture, shutter, ISO, size; Adjust date and time; map thumbnail; related people | Built: Captured, one "camera · size · bytes" line, place with Change/Remove, albums, tags. No file name, no exposure, no date adjust. EXIF bag is stored (`photo.exif`) | `PhotoViewerCamera`: file name, camera and lens, chips for focal length, aperture, shutter, ISO; **Adjust date and time** (writes a version, like any edit); place as a named-place card (cover colour, count), never a map | P1 | Places ladder and no coordinates as names; no map SDK or tiles; earlier versions record the date change; one noun per thing |
| 6 | Live photo playback | Press and hold to play; badge | The import keeps both halves, the grid shows the badge and the core says when the viewer plays it (`photos/live.rs`); neither phone has the player | Play once on opening and while held, silent until asked (target). No "Live" shelf | P2 | Camera-roll import; product question 1 |
| 7 | Media-type shelves | Albums for Videos, Selfies, Screenshots, Panoramas, Slo-mo, Bursts, Imports | Pinned shelves: Starred, Videos, Places | Add **Screenshots** and **Panoramas** shelves from file metadata only (no ML). Skip selfies, bursts, slo-mo until import records them | P2 | Pinned shelves ruling; no recognition |
| 8 | Share several, share with a note | Share from a selection, share sheet with AirDrop | One photo at a time from the viewer | Covered by gap 2 | P2 | as gap 2 |
| 9 | Pinch the grid | Pinch changes density | Control only (Years · Months · All); the viewer already pinches | Pinch on the grid steps the same three rungs; control stays; zoom is remembered. No new board (same grid, same rungs) | P2 | "The member can zoom the grid" (2026-11-19) |
| 10 | Edit beyond crop | Light, colour, filters, Markup, auto enhance, revert | Crop, rotate, straighten, flip, saved as a new photo. The core also plans the rest (`photos/edit.rs`) | **Adjust** with auto-fix, **Filters** and **Draw** in one plan with crop, and Trim, Crop, Adjust and Filters for a video (target). Revert is not needed: the original is never touched | P2 | Edited photo is a new photo; photographs captured keep source |
| 11 | Select all, deselect | Select all in the title menu | "Select all" is the "…" item beside Done by the selection slot; the Photos grid has not confirmed it | Verify it exists in photos selection; no board | P3 | Selection slot |
| 12 | Albums: cover, order, sort | Key photo, reorder, sort by date | Album cover derived; no order or sort control | "Make key photo" in the viewer menu inside an album; sort in the album funnel | P3 | Funnel menu rule |
| 13 | Hidden with a lock | Hide, with Face ID to open | Archive hides without a lock | Keep Archive. A lock is a product call (question 3) | P3 | Archive hides; Locker for secrets |
| 14 | Recently Deleted | 30 days | Trash restores until the launch pass empties it, then purges | Parity already; the delete choice (#1219) covers the phone's side | none | Deleting has a model |
| 15 | Search suggestions | Suggests places, dates, categories as you type | Search by words, places, tags, earlier versions; no suggestions | Show Places, Albums, Years as chips in the empty search state | P3 | One index; no recognition |

## Excluded by ruling (not proposed)

| Built-in feature | Why |
| --- | --- |
| People and Pets, face groups, named faces, "Featured" people | No recognition plane; no faces album. Hand-tagged "People in this photo" stays |
| Search by object or scene ("dog", "beach"), Visual lookup, Live Text, subject lift, Clean Up | Recognition plane non-goal; propose separately if on-device detection is ever wanted |
| Duplicates album, merge duplicates | "No duplicate hunting" (Places ruling) |
| Map view of all photos; map thumbnail in Info | No map SDK or tile fetches until an offline basemap exists (2026-12-01) |
| Shared Albums, shared library, links to a photo, iCloud sync | Sharing non-goal; one vault, a copy leaves only through the OS share sheet |
| Auto-made Memory movies, music, featured photo curation | No generated or scored content; only date resurfacing (gap 4) |
| Photo "Hide" with biometrics as a separate store | Archive plus Locker; see question 3 |

## Product questions for the owner

1. **Live photos:** answered (#1301). The clip is kept on import and the viewer plays it.
2. **On this day:** a card row inside Photos only, or also a Home Photos-strip variant? The Home layout is fixed (R-rulings), so the proposal keeps it in Photos. Is a year-old date with no photos silent (proposed) or an empty card?
3. **Archive lock:** should Archive ask the owner check to open (the same check as Export), or stay a plain shelf?
4. **Drag-to-select and the scrub rail:** both are touch behaviours new to `behaviour.md`; approve the boards and add one line each to the Photos grid text.
5. **Adjust date and time:** may a member change a photo's moment? Proposal: yes, kept as an earlier version, and Places and Around this follow it.
6. **Send copies from a selection:** cap the count (the viewer caps one copy at `SEND_COPY_MAX_BYTES`)? Proposal: cap the total bytes and say so in the status line.
7. **Edit beyond crop** (gap 10): answered (#1301): in scope for photos and videos, as [the rulings](../.agents/skills/product/rulings/photos.md) say.
