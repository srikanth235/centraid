# Android audit follow-up on LeEco

This is a working retest with public demo data. The optimized comparison shows lower search latency and faster Photos Info toggles. Search rows were visible in the saved LeEco captures, but the detail timing harness initially failed to reach a destination in all four apps; on a later repeat Docs opened, while Calendar, Notes and People still timed out. The final focused LeEco run after the backup invalidation fix is pending. Timing tables include successful samples only, and the unsuccessful taps remain explicit gaps.

## What changed

| Finding | Change | Verification |
| --- | --- | --- |
| P1 LOC-02 · Locker | Mask private rooms as the user leaves and process lifecycle events in order. | **Pending**. The disposable emulator check is recorded; focused LeEco confirmation is pending. |
| P1 MON-04 · Money | Reject malformed amounts before posting. Preserve the original input for correction. | **Checked**. Entering 12.3.4 kept the typed amount in the form and showed a correction. |
| P1 HEA-01 · Health | Name the measurement and unit beside the input, including both blood pressure values. | **Checked**. A saved 70 lb reading displayed as 31.8 kg after switching units. |
| P1 REM-02 · Reminders | Keep the inline title and parsed due date above the action strip, Undo and keyboard. | **Checked**. With the LeEco keyboard open, the parsed date and Notes stayed above the action strip. Return saved the first title. Done saved the second. Details opened the saved reminder and More opened Edit. |
| P1 PERF-03 · Photos | Defer hidden Info work and reduce search work for unlinked mentions. | **Improved**. Median Info latency fell from 7,165 to 602 ms in the first matched comparison. The single initial viewer tap also improved. See the final package repeat below. |
| P1 PERF-05 · Search | Use direct text candidates for unlinked mentions when opening a record. | **Pending**. The LeEco search-result open test is pending after the backup invalidation fix. |
| P2 PERF-01 · Photos | Reuse bounded decoded thumbnails while scrolling and precompute scrubber row totals. | **Pending**. The captured scroll measurements do not yet establish the requested repeated grid comparison; focused run is pending. |
| P2 PERF-02 · Notes | Check time from setting a query to observing the expected result. | **Improved**. Median Notes search fell from 1,475 to 360 ms across seven queries per optimized build. The other three search paths also improved. |
| P2 PERF-04 · Lists | Measure scrolling separately for each list. | **Pending**. The captured list measurements do not yet establish the requested per-list comparison; focused run is pending. |
| P2 PEO-01 · People | Expose each alphabet jump as a named accessibility action. | **Checked**. The rail exposed individual letters. Tapping near the bottom moved to later names. |
| P2 QA-01 · Maestro | Update stale navigation and search selectors and support an isolated Android package. | **Partial**. Agenda Day and Home Search passed in the isolated Android emulator. Home Search used the required starter note. Other changed selectors received static review. |
| P2 CAL-02 · Calendar | Give crowded Week events more space and turn narrow titles along the slot. | **Improved**. Overlapping titles run along narrow lanes. Short slots can still truncate text. Open the day for more space. |
| P2 MON-02 · Money | Expose previous and next chart points with spoken labels. | **Checked**. The chart test steps through points using accessibility actions and checks the month, series and value. The LeEco responded to a tap on October. |
| P2 HEA-03 · Health | Offer manual Vitals when the Health Connect provider is unavailable. | **Checked**. Android 10 showed a persistent explanation and offered Open Vitals after the connection attempt. |
| P2 REM-03 · Reminders | Name completion controls after their tasks and expose state. | **Checked**. The Inbox exposed the reminder title on each check control. Completion and Undo worked. |
| P2 CAL-05 · Calendar | Name Week slots by date and time and describe the create action. | **Checked**. The LeEco exposed the day and hour on the slot. The Compose test also invoked its named long press and checked the exact day and minute. Actual TalkBack speech was not recorded. |
| P2 PHO-02 · Photos | Enlarge filmstrip targets. | **Checked**. The LeEco accessibility bounds are 126 physical pixels, equivalent to 48 dp at 420 dpi. |
| P2 NAV-01 · Navigation | Route Back to Home from app roots and clear photo selection first. | **Pending**. Hardware Back behavior still needs the focused LeEco check. |
| P2 QA-02 · Reminders | Exercise keyboard visibility with prior rows, the toolbar, Undo and a second title. | **Checked**. The Compose test uses a populated Inbox, the real footer, Undo and a constrained viewport. It checks visibility again after the keyboard action. The LeEco showed both saved titles. |
| P2 PHO-03 · Photos | Shade only the pixels outside the crop. | **Checked**. The retained part of the photo stayed bright through full, square and rotated previews. |
| P3 DOC-01 · Docs | Allow card metadata to wrap. | **Checked**. The Trip plan card showed its date and byte count. |
| P3 REM-01 · Reminders | Use circular list marks and separate Add List from existing lists. | **Checked**. List marks are circular. Add List follows the list group and may require scrolling on short displays. |
| P3 CAL-01 · Calendar | Identify birthdays supplied by People so the two sources remain distinguishable. | **Checked**. The LeEco Day view showed two birthday entries with the People source named on the imported entry. |
| P3 DOC-02 · Docs | Reserve space for the badge below a text preview. | **Checked**. The badge had its own space below the preview text. |
| P3 CAL-03 · Calendar | For today, suggest the next whole hour from 9 am onward. Respect explicit times and draft values. | **Checked**. At 18:17 on the LeEco, a new event suggested 19:00. Rust checks cover explicit times and rollover. |
| P3 NOT-01 · Notes | Align the Android menu reference with the shared bottom sheet behavior. | **Checked**. The Android reference and the app use a bottom sheet for More. |
| P3 PEO-02 · People | Confirm whether a person was added or saved while preserving Undo. | **Checked**. The new person showed Person added with Undo. |
| P2 MON-01 · Money | Name the selected month and series and move the breakdown to that month. | **Checked**. Choosing October showed its income and changed the month and net below the chart. |
| P3 CAL-04 · Calendar | Put the year between the arrows and remove the empty header. | **Checked**. The year sits between the arrows without the former empty header. |
| P3 PHO-01 · Photos | Leave room for the floating controls below the newest row. | **Checked**. Tapping the bottom-left photo on first entry opened the viewer. |
| P3 DOC-03 · Docs | Give the embedded text editor a document-specific field label. | **Checked**. The New text document form and its editable control both expose Text. The Notes app keeps its own wording. |
| P3 HEA-02 · Health | Put measurement types in a full-width menu. | **Pending**. Existing capture is insufficient to confirm the full LeEco interaction; focused device check is pending. |
| P3 DES-01 · Design | Use the contrasting foreground token for Add on six Android boards. | **Checked**. Regenerated dark boards use the contrasting foreground on the Add buttons. The design generator checks that the committed outputs match. |
| P3 DES-02 · Design | Keep the native round header actions and align the Android references. | **Checked**. Reviewed circular header actions on the Android light boards and LeEco screenshots. iOS visual parity remains untested locally. |
| P3 LOC-01 · Locker | Remove the current-place announcement from the locked Items tab. | **Pending**. Locked-screen wording still needs the focused LeEco check. |
| P3 DOC-04 · Docs | Show type, size and date in library list rows. | **Checked**. The list retained the PDF type beside size and date. |
| P3 MON-03 · Money | Explain which totals include pending entries. | **Checked**. The saved pending income showed the explanation above the daily activity. |
| P3 NAV-02 · Navigation | Size tabs for their labels, reserve touch width and allow overflow scrolling. | **Checked**. At 360 dp and font scale 1.35 the Android 16 emulator showed all the Money and Notes tab labels. The compact reminder layout also kept Notes above Undo after Next. |
| Additional HOME · Home | Use the same surface for the shell tabs, Search and mini-app bars. Keep selected ink stronger. | **Checked**. Home, Chat and Backup use the light bar shared with Search. The selected tab keeps darker ink. Checked all three destinations on the LeEco. |

## Interaction timings

Median milliseconds, with sample counts in parentheses. Lower is faster. The first pair compares builds with optimized Rust. The next pair uses development Rust. The last column repeats selected measurements on the final optimized build. A dash means no comparable sample. Single observations show what happened in that run and cannot establish a distribution.

| Interaction | Before | After | Change | Original audit | Updated development build | Final optimized |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| launch | 2,953 (5) | 2,910 (5) | -1% | 2,847 (5) | 2,910 (5) | — |
| photo-open | 7,301 (1) | 790 (1) | -89% | 11,253 (1) | — | — |
| photo-info | 7,165 (3) | 602 (3) | -92% | 10,926 (3) | — | — |
| calendar-open | 10,266 (1) | — | — | 11,160 (1) | — | — |
| docs-open | 10,030 (1) | 616 (1) | -94% | 11,041 (1) | — | — |
| people-open | 10,515 (1) | — | — | 11,446 (1) | — | — |
| notes-open | 1,105 (1) | — | — | 1,169 (1) | — | — |
| navigation calendar | 449 (7) | 502 (7) | +12% | 513 (7) | — | — |
| navigation docs | 469 (7) | 494 (7) | +5% | 498 (7) | — | — |
| navigation health | 264 (7) | 268 (7) | +1% | 280 (7) | — | — |
| navigation locker | 260 (7) | 261 (7) | +0% | 273 (7) | — | — |
| navigation money | 438 (7) | 401 (7) | -9% | 415 (7) | — | — |
| navigation notes | 461 (7) | 430 (7) | -7% | 450 (7) | — | — |
| navigation people | 412 (7) | 414 (7) | +0% | 430 (7) | — | — |
| navigation photos | 423 (7) | 447 (7) | +6% | 432 (7) | — | — |
| navigation reminders | 388 (7) | 374 (7) | -4% | 414 (7) | — | — |
| search docs | 1,072 (7) | 356 (7) | -67% | 1,048 (7) | — | — |
| search notes | 1,475 (7) | 360 (7) | -76% | 1,420 (7) | — | — |
| search people | 1,015 (7) | 416 (7) | -59% | 918 (7) | — | — |
| search reminders | 879 (7) | 259 (7) | -71% | 882 (7) | — | — |
| touch-navigation docs | — | 621 (7) | — | 600 (7) | — | — |
| touch-navigation notes | 551 (6) | 554 (7) | +1% | 558 (7) | — | — |
| touch-navigation people | 568 (7) | 571 (7) | +0% | 537 (7) | — | — |
| touch-navigation reminders | 508 (7) | 504 (7) | -1% | 493 (7) | — | — |

## Scrolling

Android graphics counters after warmup. The Photos grid uses three runs of six alternating swipes. Each list below uses a separate run of six swipes. Frame duration and missed deadlines measure different symptoms.

| Photos grid | Frames Android flagged as janky and frame p95 |
| --- | --- |
| before | 353/674 (52.4%), 104 missed deadlines, p95 73–77 ms |
| after | 417/685 (60.9%), 96 missed deadlines, p95 61–77 ms |
| audit | 405/776 (52.2%), 102 missed deadlines, p95 57–77 ms |
| debug | — |
| focused | — |

| List | Before | After | Original audit | Updated development build | Final optimized |
| --- | --- | --- | --- | --- | --- |
| photos | 48 ms p95, 45/541 deadlines missed, 406 flagged | 48 ms p95, 42/539 deadlines missed, 393 flagged | 61 ms p95, 58/532 deadlines missed, 296 flagged | — | — |
| docs | 27 ms p95, 6/540 deadlines missed, 445 flagged | 32 ms p95, 6/647 deadlines missed, 564 flagged | 31 ms p95, 7/599 deadlines missed, 540 flagged | — | — |
| reminders | 34 ms p95, 20/575 deadlines missed, 544 flagged | 40 ms p95, 22/555 deadlines missed, 548 flagged | 34 ms p95, 21/594 deadlines missed, 545 flagged | — | — |
| notes | 27 ms p95, 11/542 deadlines missed, 383 flagged | 32 ms p95, 10/565 deadlines missed, 466 flagged | 26 ms p95, 10/535 deadlines missed, 355 flagged | — | — |
| people | 38 ms p95, 0/535 deadlines missed, 361 flagged | 38 ms p95, 29/535 deadlines missed, 411 flagged | 46 ms p95, 34/527 deadlines missed, 402 flagged | — | — |
| money | 40 ms p95, 38/536 deadlines missed, 469 flagged | 30 ms p95, 21/583 deadlines missed, 431 flagged | 36 ms p95, 34/571 deadlines missed, 453 flagged | — | — |

## Test coverage

The comparison covers all nine mini-apps with seeded records. The most important repeat checks cover opening a photo and its Info panel, finding and opening a record, creating two reminders without closing the keyboard, Locker on return, invalid amounts and measurement units.

Device checks do not establish the quality of spoken TalkBack output, Health Connect synchronization on a supported newer phone, or behavior for every font, locale and library size. The emulator uses a disposable credential. It avoids changing the LeEco’s personal lock settings.


## Method and limits

The LeEco runs Android 10. A separately installed QA package used a copy of the public demo vault. The original audit used 69907977c. The fixes started at 71b13e9fa. Both comparison builds use the same QA packaging, display settings and synthetic content. These are observations on one phone, with no CI timing thresholds.

Cold launch uses Android’s force-stop and activity launch timing. Navigation measures the accessibility action through observation of the destination. Touch navigation uses a screen tap. Search starts when the harness sets the query and ends when the expected result appears. Detail timings end when the destination control appears or the photo stage changes size. They include rendering and accessibility observation. Search results and device graphics counters can vary with scheduling, warmth and background activity.

The original optimized baseline collected six of seven Notes touch samples and no Docs touch samples after a harness timeout. The Android 16 emulator supplied the credential-protected Locker checks and compact layout checks. The LeEco’s real device credential and personal vault were left alone.

The two optimized packages use Android’s QA application ID, the same shrinker settings and Rust development builds with opt-level 2. The development comparison keeps Rust unoptimized. These measurements include accessibility polling and process startup where indicated. They should not be read as Play Store release benchmarks.

To repeat the comparison, use the same synthetic vault on both revisions. Force-stop and launch five times. Open each app from Home seven times. Alternate a known miss with the same seeded match for seven searches per app. For detail timing, start at the tap on a visible matching row and stop when the detail control appears. Record misses separately. For the photo grid, warm up with six swipes, reset Android graphics counters and repeat the same swipes. Keep the display at 1080 × 1920, 420 dpi and font scale 1.0.
