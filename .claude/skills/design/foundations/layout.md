# Typography and spacing

Use the native type roles, spacings, radii and readable width in [tokens](../../../../design/tokens.toml). Follow the [board flow](../mockups.md) for a value change and check [large text](../accessibility.md).

**Wide screens get a readable column (ruling 27).** On an Android tablet, a foldable's inner screen and an iPad, the page's content and the floating band cap at `CentraidGeometry.readableWidth` (720 dp/pt, `design/tokens.toml`) and centre, with the page colour either side; a phone is narrower than the cap and unchanged. The cap lives once in each shell's room scaffold (`AppPlace`, `PushedPage`, `EditorRoom` and the band), never per screen; on both platforms the shell band caps itself wherever it is drawn (Home, Chat, Backup), and Backup's page is in the column while Home's widget grid keeps the full width (ruling 30). Photos (its square grid) and the Calendar's Day, Week, Month and Year grids opt out and keep the full width; the band stays capped there too. Sheets are left to the platform (Material caps at 640 dp, iOS sizes them on iPad). Board: `ReadableColumn.dc.html`.

- **Section headings are one style.** The small-caps heading ("STARRED", "APPEARANCE", "APP ICON", "UNITS", "LOCKER") is the app's only section heading over a card. A list whose second card only continues the first has no heading for it: Notes' list is "STARRED" and then its own card, no "Notes" repeating the page title.

- **Radii and values** come from the generated tokens; a literal radius or colour is a finding.

**Section headings.**

- **One small-caps style** for every group heading (`RoomSectionStyle` unspecified or eyebrow); the page's own big titles (Photos' months, Collections' shelves, Money's days) are content, not group headings.
- **A heading never repeats the page title** (the title is in the header or is the hero): a section named like its page is not drawn. A screens test (`no_section_heading_repeats_its_page_title`) walks the screens.
- **An empty line inside a section** ("No notes", "No attachments") is one quiet style, the same on every page: the section's words in the muted meta ink, no card, no icon, no action.
