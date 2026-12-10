# Android audit follow-up on LeEco

The draft PR contains fixes across all nine audited mini-apps, including inline Add Reminder and the full editor. Final LeEco checks passed both reminder flows, hardware Back, manual Vitals and opening search results in Calendar, Docs, People and Notes. Search and Photos Info improved in the recorded comparisons. Photo scrolling improved but remains uneven, and shared-list scrolling is still mixed. The report marks those performance limits as partial. The Notes follow-up also corrects the Starred heading and badges, reduces excess section spacing, and aligns the editor background, floating toolbar and icons with the design. These changes passed physical LeEco checks.

## What changed

| Finding | Change | Verification |
| --- | --- | --- |
| P1 LOC-02 · Locker | Mask private rooms as the user leaves and process lifecycle events in order. | **Checked**. Eight emulator returns, with 0.6 to 4 second absences, showed the locked wall and no editable item. The LeEco personal credential was left alone. |
| P1 MON-04 · Money | Reject malformed amounts before posting. Preserve the original input for correction. | **Checked**. Entering 12.3.4 kept the typed amount in the form and showed a correction. |
| P1 HEA-01 · Health | Name the measurement and unit beside the input, including both blood pressure values. | **Checked**. A saved 70 lb reading displayed as 31.8 kg after switching units. |
| P1 REM-02 · Reminders | Keep the inline title and parsed due date above the action strip, Undo and keyboard. | **Checked**. The final LeEco package passed physical taps through inline entry, Details and More to Edit. The editor matches the grouped fields in TaskEditor. The keyboard Next key saved the first title, kept entry open, and Done saved the second. |
| P1 PERF-03 · Photos | Defer hidden Info work and reduce search work for unlinked mentions. | **Improved**. Median Info latency fell from 7,165 to 602 ms in the first matched comparison. The single initial viewer tap also improved. See the final package repeat below. |
| P1 PERF-05 · Search | Use direct text candidates for unlinked mentions when opening a record. | **Improved**. After the backup invalidation fix, all four result destinations opened successfully in the LeEco development run. One observation per app ranged from 586 to 1,239 ms. All four also passed on the final optimized build, ranging from 578 to 1,259 ms. The initial failures remain in the report. |
| P2 PERF-01 · Photos | Reuse bounded decoded thumbnails while scrolling and precompute scrubber row totals. | **Partial**. The final optimized grid measured 48–53 ms frame p95 across three runs, versus 73–77 ms before. Android still flagged about half its frames as janky. Scrolling is improved but remains uneven. |
| P2 PERF-02 · Notes | Check time from setting a query to observing the expected result. | **Improved**. Median Notes search fell from 1,475 to 360 ms across seven queries per optimized build. The other three search paths also improved. |
| P2 PERF-04 · Lists | Measure scrolling separately for each list. | **Partial**. The six lists were measured separately. Some improved and others regressed. These single runs do not establish consistently smoother scrolling. |
| P2 PEO-01 · People | Expose each alphabet jump as a named accessibility action. | **Checked**. The rail exposed individual letters. Tapping near the bottom moved to later names. |
| P2 QA-01 · Maestro | Update stale navigation and search selectors and support an isolated Android package. | **Partial**. Agenda Day and Home Search passed in the isolated Android emulator. Home Search used the required starter note. Other changed selectors received static review. |
| P2 CAL-02 · Calendar | Give crowded Week events more space and turn narrow titles along the slot. | **Improved**. Overlapping titles run along narrow lanes. Short slots can still truncate text. Open the day for more space. |
| P2 MON-02 · Money | Expose previous and next chart points with spoken labels. | **Checked**. The chart test steps through points using accessibility actions and checks the month, series and value. The LeEco responded to a tap on October. |
| P2 HEA-03 · Health | Offer manual Vitals when the Health Connect provider is unavailable. | **Checked**. Android 10 showed a persistent explanation and offered Open Vitals after the connection attempt. |
| P2 REM-03 · Reminders | Name completion controls after their tasks and expose state. | **Checked**. The Inbox exposed the reminder title on each check control. Completion and Undo worked. |
| P2 CAL-05 · Calendar | Name Week slots by date and time and describe the create action. | **Checked**. The LeEco exposed the day and hour on the slot. The Compose test also invoked its named long press and checked the exact day and minute. Actual TalkBack speech was not recorded. |
| P2 PHO-02 · Photos | Enlarge filmstrip targets. | **Checked**. The LeEco accessibility bounds are 126 physical pixels, equivalent to 48 dp at 420 dpi. |
| P2 NAV-01 · Navigation | Route Back to Home from app roots and clear photo selection first. | **Checked**. The final LeEco returned Home from Calendar, Docs, Money and Photos. The Android 16 emulator also passed hardware and edge-swipe checks. |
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
| P3 HEA-02 · Health | Put measurement types in a full-width menu. | **Checked**. The final LeEco selected Body temperature from the menu and showed its full label. Open Vitals led to manual entry on Android 10. |
| P3 DES-01 · Design | Use the contrasting foreground token for Add on six Android boards. | **Checked**. Regenerated dark boards use the contrasting foreground on the Add buttons. The design generator checks that the committed outputs match. |
| P3 DES-02 · Design | Keep the native round header actions and align the Android references. | **Checked**. Reviewed circular header actions on the Android light boards and LeEco screenshots. iOS visual parity remains untested locally. |
| P3 LOC-01 · Locker | Remove the current-place announcement from the locked Items tab. | **Checked**. The final locked LeEco screen exposes Items without announcing current place. Its secure screenshot is deliberately blocked. |
| P3 DOC-04 · Docs | Show type, size and date in library list rows. | **Checked**. The list retained the PDF type beside size and date. |
| P3 MON-03 · Money | Explain which totals include pending entries. | **Checked**. The saved pending income showed the explanation above the daily activity. |
| P3 NAV-02 · Navigation | Size tabs for their labels, reserve touch width and allow overflow scrolling. | **Checked**. At 360 dp and font scale 1.35 the Android 16 emulator showed all the Money and Notes tab labels. The compact reminder layout also kept Notes above Undo after Next. |
| Additional HOME · Home | Use the same surface for the shell tabs, Search and mini-app bars. Keep selected ink stronger. | **Checked**. Home, Chat and Backup use the light bar shared with Search. The selected tab keeps darker ink. Checked all three destinations on the LeEco. |
| P2 NOT-02 · Notes | Use the light editor surface, floating rounded formatting bar, hash tag key and keyboard-hide icon. | **Checked**. LeEco screenshots show the light writing surface and rounded toolbar above the keyboard and at the foot of the saved editor. Tag and hide-keyboard icons match the reference. |
| P2 NOT-03 · Notes | Align section icons and headings, use compact heading spacing and align badges with titles. | **Checked**. The Starred icon and label are vertically centred together. Section headings use compact spacing. Checklist counts and tag badges align with each note title. |

## Interaction timings

Median milliseconds, with sample counts in parentheses. Lower is faster. The first pair compares builds with optimized Rust. The next pair uses development Rust. The last column repeats selected measurements on the final optimized build. A dash means no comparable sample. Single observations show what happened in that run and cannot establish a distribution.

| Interaction | Before | After | Change | Original audit | Updated development build | Final optimized |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| launch | 2,953 (5) | 2,910 (5) | -1% | 2,847 (5) | 2,910 (5) | — |
| photo-open | 7,301 (1) | 790 (1) | -89% | 11,253 (1) | 863 (1) | 898 (1) |
| photo-info | 7,165 (3) | 602 (3) | -92% | 10,926 (3) | 605 (3) | 611 (3) |
| calendar-open | 10,266 (1) | — | — | 11,160 (1) | 1,239 (1) | 1,259 (1) |
| docs-open | 10,030 (1) | 616 (1) | -94% | 11,041 (1) | 1,191 (1) | 652 (1) |
| people-open | 10,515 (1) | — | — | 11,446 (1) | 707 (1) | 1,149 (1) |
| notes-open | 1,105 (1) | — | — | 1,169 (1) | 586 (1) | 578 (1) |
| navigation calendar | 449 (7) | 502 (7) | +12% | 513 (7) | 527 (7) | — |
| navigation docs | 469 (7) | 494 (7) | +5% | 498 (7) | 492 (7) | — |
| navigation health | 264 (7) | 268 (7) | +1% | 280 (7) | 279 (7) | — |
| navigation locker | 260 (7) | 261 (7) | +0% | 273 (7) | 257 (7) | — |
| navigation money | 438 (7) | 401 (7) | -9% | 415 (7) | 443 (7) | — |
| navigation notes | 461 (7) | 430 (7) | -7% | 450 (7) | 456 (7) | — |
| navigation people | 412 (7) | 414 (7) | +0% | 430 (7) | 456 (7) | — |
| navigation photos | 423 (7) | 447 (7) | +6% | 432 (7) | 478 (7) | — |
| navigation reminders | 388 (7) | 374 (7) | -4% | 414 (7) | 409 (7) | — |
| search docs | 1,072 (7) | 356 (7) | -67% | 1,048 (7) | 442 (7) | — |
| search notes | 1,475 (7) | 360 (7) | -76% | 1,420 (7) | 414 (7) | — |
| search people | 1,015 (7) | 416 (7) | -59% | 918 (7) | 439 (7) | — |
| search reminders | 879 (7) | 259 (7) | -71% | 882 (7) | 263 (7) | — |
| touch-navigation docs | — | 621 (7) | — | 600 (7) | 644 (7) | — |
| touch-navigation notes | 551 (6) | 554 (7) | +1% | 558 (7) | 583 (7) | — |
| touch-navigation people | 568 (7) | 571 (7) | +0% | 537 (7) | 538 (7) | — |
| touch-navigation reminders | 508 (7) | 504 (7) | -1% | 493 (7) | 500 (7) | — |

## Scrolling

Android graphics counters after warmup. The Photos grid uses three runs of six alternating swipes. Each list below uses a separate run of six swipes. Frame duration and missed deadlines measure different symptoms.

| Photos grid | Frames Android flagged as janky and frame p95 |
| --- | --- |
| before | 353/674 (52.4%), 104 missed deadlines, p95 73–77 ms |
| after | 417/685 (60.9%), 96 missed deadlines, p95 61–77 ms |
| audit | 405/776 (52.2%), 102 missed deadlines, p95 57–77 ms |
| debug | 400/774 (51.7%), 102 missed deadlines, p95 53–77 ms |
| focused | 445/834 (53.4%), 109 missed deadlines, p95 48–53 ms |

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

Search result opening failed in all four initial detail attempts on the first optimized candidate. A later retry opened Docs and timed out in Calendar, People and Notes. These failed attempts have no successful elapsed time in the table. After the backup-progress fix, the development build opened all four destinations in one attempt per app. The successful timings therefore describe completed interactions and should be read together with these outcomes.

The final package passed physical LeEco actions through both reminder flows, the keyboard Next action, hardware Back from four app roots, selection dismissal, the measurement menu and manual Vitals. Locker deliberately refuses screen capture. Its wording was checked in the accessibility tree, while privacy on return was checked with a disposable emulator credential.

The local PR gate passed. Android, iOS and mobile-jvm CI passed. The repository CI gate failed only in cargo-deny, which reports the inherited Cargo.lock versions serde 1.0.229 and serde_core 1.0.229 as yanked. This PR does not change Cargo.lock. The local toolchain lacked cargo-deny and actionlint, so those checks were skipped locally. The CI policy check itself passed.

The Notes follow-up compares blank and saved editors and Notes Home against the light boards. It checks the light writing surface, floating formatting bar above and below the keyboard, tag and keyboard icons, Starred heading alignment, section spacing and right-hand checklist counts.


## Method and limits

The LeEco runs Android 10. A separately installed QA package used a copy of the public demo vault. The original audit used 69907977c. The fixes started at 71b13e9fa. Both comparison builds use the same QA packaging, display settings and synthetic content. These are observations on one phone, with no CI timing thresholds.

Cold launch uses Android’s force-stop and activity launch timing. Navigation measures the accessibility action through observation of the destination. Touch navigation uses a screen tap. Search starts when the harness sets the query and ends when the expected result appears. Detail timings end when the destination control appears or the photo stage changes size. They include rendering and accessibility observation. Search results and device graphics counters can vary with scheduling, warmth and background activity.

The original optimized baseline collected six of seven Notes touch samples and no Docs touch samples after a harness timeout. The Android 16 emulator supplied the credential-protected Locker checks and compact layout checks. The LeEco’s real device credential and personal vault were left alone.

The two optimized packages use Android’s QA application ID, the same shrinker settings and Rust development builds with opt-level 2. The development comparison keeps Rust unoptimized. These measurements include accessibility polling and process startup where indicated. They should not be read as Play Store release benchmarks.

To repeat the comparison, use the same synthetic vault on both revisions. Force-stop and launch five times. Open each app from Home seven times. Alternate a known miss with the same seeded match for seven searches per app. For detail timing, start at the tap on a visible matching row and stop when the detail control appears. Record misses separately. For the photo grid, warm up with six swipes, reset Android graphics counters and repeat the same swipes. Keep the display at 1080 × 1920, 420 dpi and font scale 1.0.

The final QA package remains separately installed on the LeEco at the owner’s request. The Add Reminder changes include both inline capture and the full details editor. The short-screen layout moves the Inbox title into the top row when entry, Notes and Undo need the height. This behavior is documented in the committed design guidance.
