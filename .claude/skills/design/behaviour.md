# Screen taste and exceptions

Values belong to [tokens](../../../design/tokens.toml) and the [rules board](../../../design/mockups/DesignRules.dc.html). Existing room/block types and [room tests](../../../crates/screens/tests/suite/rooms.rs) own behavior. Both shells share behavior, words and selector ids; they use their own platform chrome, not identical pixels.

## Rooms and app roots

- Shared rooms own header, back, search, read states, feedback and selection. A screen-specific imitation creates a second design grammar. A pushed page's hero can be its title; do not add a second large title. The Photos viewer is deliberately chrome-owning; its slideshow is a stage.
- A pushed back key names a short parent because it tells the member where Back goes; its spoken name still matters when the visual label is too long. An app root has one way home through the band/system back gesture, not a fake pushed-page header.
- Keep scope and count under the title once. Do not repeat the month, app name or count as another content heading. The filter is one native menu; a one-shot tool is not a band tab. Photos deliberately has Library/Collections with Utilities instead of More.
- Long-press is a shortcut, never the only discoverable home for a verb. Preserve its visible page/header/menu route. A selection's destructive verb sits apart from verbs that keep data, so reaching across the bar does not land on Trash.
- Prose autosaves; a form with a meaningful commit has Cancel/Save. The keyboard must not cover the active field or turn the completion controls into a second floating toolbar. Android's compact reminder title can move into the top row to leave room for Notes and Undo.
- Photos follows iOS 26 Photos where not overruled: newest at the foot, visual density as All/Months/Years, native selection toolbar and a light viewer whose chrome hides onto black. It still uses Star, the shared Undo grammar and no recognition or shared albums.
- Wide prose pages need a readable column; the photo and calendar grids need their area. Home's grid and its capped band therefore need not have the same width. Platform sheets choose their own tablet width.

## Status line

Use one feedback seat, updated in place, with at most one action. Never stack toasts, overlay a second error, or repeat a backup verdict in a badge. An outcome with Undo may fade; a failure/progress/refusal must not disappear before the member deals with it. Hold a fading line while a screen reader needs it.

A loading skeleton expresses the content's shape. A spinner is for work with no shape yet; known work gets counts and a determinate bar. Long restore/model work may use the courtyard loader. Do not infer an elapsed-time promise from a count.

## Trash

The confirm says what is actually destroyed, in concrete nouns. A holder's count explains what goes with it; an album is not an owner. “Delete forever” cannot claim instant deletion from retained backups. A photo whose original is not backed up gets an honest warning, without forbidding the member's decision. [kind_behaviour](../../../crates/domain/tests/suite/kind_behaviour.rs) and [trash strings](../../../crates/screens/src/strings/shared.rs) own verbs and wording.

## Controls and native surfaces

- Chrome and floating controls use the platform's material; content remains paper. iOS 26 sheets use system glass, with opaque fallback under Reduce Transparency/Increase Contrast. Android uses its own modal sheet and source-backed blur only where supported; it has no Reduce Transparency setting to mirror.
- A compact option sheet is one surface with hairline groups, not cards laid on another card. Destructive confirms are the shared confirm sheet. A disabled verb remains discoverable; disable the leaf, not an entire faded container.
- Controls have a job: filled ink for the primary action, an outline for the secondary action, words for a link. Width belongs to the control rather than a per-call preference. Pressed feedback stays on the control's own rung; no ripple, scale or faded container.
- Haptics and motion explain outcomes rather than decorate taps. Never buzz on scroll or typing, add a launch wait, or animate confetti/streaks. Reduced motion is the plain state change.

## Colour

- Ink is every app's controls and headings. Red/amber/green express destruction, attention and completion only when true. The member's list/calendar/tag colors are the loudest content.
- An app hue identifies a reference *to* that app: Home tile, mention, search row, chat card. Inside its own app it does not paint controls or headings. A chart's data marks are content, so Health's metric color is deliberate.
- Choose identities clear of semantic colors: Calendar blue does not compete with overdue red, Reminders' pine teal is not a verdict, Money's identity is not income green. Brand colors only compose the mark or one meaningful room ([courtyard rationale](../product/rulings/courtyard.md)).
- Color cannot be the sole channel. App silhouettes remain distinguishable; a badge is sentence case and text stays legible over the actual underlying content in both appearances.

## Accessibility judgement

Large text must reflow meaning, not merely fit a captured English example. Figures, titles and choice values must remain whole; a small badge/axis cap is not permission to shrink the main value. Test the maximum system size, reduced motion, both appearances, RTL and screen-reader order on the actual surface.

Touch bounds and visible bounds differ: Android can widen a 44-dp drawing to its 48-dp hit area. A static image cannot prove that target or a spoken label. Glass must turn opaque when required; an exemption for one proved-legible element is not a whole-screen exemption. Decorative glyphs should stay silent and icon-only controls need meaningful labels.
