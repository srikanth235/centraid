# See truthfully

Page states, permissions, units and performance at scale.

## Page states

A screen's state is `Loading`, `Ready` or `Failed`, and nothing else: there is no `Denied`, because apps are not principals (Locker's wall is Locker's own state). A read that failed, a refusal by the phone, a partial read and a check not run each say so inside the state they belong to, in a sentence ([principle 7](../SKILL.md#governing-principles)); emptiness is never the word for a failure, and 0 is never the word for unknown. The states and their words are the kit's: [status line and controls](../../design/behaviour.md#status-line), [how a screen reads](../../change/app-plane.md#2-the-read-registry-m1).

## What the source said

A figure or line that came from a source and was corrected by the member shows both. A followed Health day or reading says "Phone says X"; a statement line says "Statement says X". One tap takes the source's value back. The line appears on the detail screen only, is worked out each time it is shown, and clearing the correction brings the source's figure back without a new read.

## Units and amounts

Every number is a quantity with its unit, in the member's one units choice (metric or imperial) ([promises](../promises.md)).

- **Preferences stay with their vault in v0.** Appearance, units and lock-screen detail preferences are separate per-vault settings, not a shared device-wide preference (owner ruling, 2026-11-28).

- **A bank's own words are monospace (owner, 2026-12-02).** The amount on a transaction and its "Bank wrote" line, the raw text the statement carried, are drawn in the monospace face. The member's own title stays in the normal face.

- **Money keeps its currency.** An amount has no meaning without one. A base-currency total is an explicit valuation with a rate and a source, and says "unavailable" when the rate is missing.

## Permissions

- **Ask for permissions at the moment of need, never at launch,** and leave an actionable path to Settings after a denial. Quick add routes unambiguous input deterministically; ambiguous input shows a preview and commits nothing until confirmed.

## Performance and scale

- **Declare year-3 volume and measure at it.** A feature is fast on an empty vault by accident. Reads page by keyset, never offset; bounds must be exercised by their scale profile or they are unproven. Search is bounded by construction at year-3 scale (200 identity and 300 prose candidates, with keyset continuation); its plans and VM-step counts are checked, not its seconds. While the index is behind, search says “Still indexing. Some items may not show yet.” (#1244).
- **A performance design is adopted only on evidence** from the journey ledger at the owner's volume on the owner's hardware. An emulator number never becomes a ceiling.
- **A cap never names a size it cannot reach,** and a page never silently drops rows (undated photographs, nullable sort keys). If it cannot fit in a commit, it is owed and done when idle.
