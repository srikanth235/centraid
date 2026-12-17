# Colour and state

**Colour has one job each.**

- **Four tiers, each with one job (owner, 2026-12-02).**

  | Tier | What | Where |
  | --- | --- | --- |
  | Ink | every control: the header `+`, every filled button and a sheet's Save, switches, ticks, the band's lit tab, text links | every app, the same; drawn in `--accent` with `--on-accent` words (the page's own ink in dark) |
  | Meaning | red for destructive or failed, amber for attention, green for done | only where it is true: in words and badges to say overdue, pending or done, never as decoration |
  | The member's colours | lists, calendars, tags, photos | the loudest colour on a screen |
  | App colour | an app's identity | only where another place refers to that app: its Home tile, its icon, a linked row, a mention, a search result, a card in Chat. Not inside its own app: an app's hue is not used for its controls or its headings |

- An app colour is chosen so it never collides with a state that appears inside the app (Calendar red is out of Calendar because overdue is red, so Calendar keeps the logo blue; Reminders is a pine teal clear of every state colour; Money is not green because income is). A chart's data marks are content, not controls: inside Health every metric wears the Health colour (owner, 2026-12-02). Anything shown from another app, a linked row's icon among them, uses that app's colour. Rust hands a shell an app hue only for such a reference (a mention, a linked or search row, a Chat card, a Home widget) and never for a control or a heading inside the app's own rooms; a smart-list tile is a white card with its icon in a list colour (`reminders_smart.rs`), so red does not mean Scheduled.
- The shell has no colour of its own (Welcome, Home, Chat, Backup): its accent is the native ink, the same ink every app's controls wear; its tonal ground (a tinted key, an icon tile) is `accentTint`, the boards' lichen. **The brand colours are the one exception, and only as the mark or one room of it** (owner, 2026-12-09): A teal Apps, B violet Backups, C gold Chat, D rose Data, clockwise from the top. A room may mark a Welcome row, a Home setup step, a restore stage or a recovery-key group; an unlit room is `--surface-fill` with a dashed `--surface-border` outline. A brand colour never colours a control, a heading or a chip ([courtyard](../../product/rulings/courtyard.md)).

- Lists, calendars and categories draw from one shared palette, only as dots, bars, tiles and big titles. A Month cell names its events (owner, 2026-12-04, replacing D12's single dot): short titles, each after a thin bar in its calendar's colour, as many as fit (three; past three, two and "+N", `MONTH_CELL_LINES`). From `xxxLarge` text on iOS and a 1.3 font scale on Android the cell is too small for names, and a day with anything on it carries one neutral dot in the meta ink instead. There are no red, amber or green lists; an imported red list becomes raspberry.
- Colour is never the only channel: every app mark is told apart by silhouette alone.
- A badge reads as written, in sentence case ("Overdue", "Starred", "About · Ana Díaz"), never in capitals (owner, 2026-12-04): `[type.badge]` in `design/tokens.toml` has no `caps`.

The values are in `design/tokens.toml`; the reasoning per app is on the rules board `design/mockups/DesignRules.dc.html`.
