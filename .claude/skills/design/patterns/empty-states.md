# Loading, empty states and failure

A screen's load is a skeleton (`ReadStateView` in Compose, `PageReadStateView` in SwiftUI). **A loading placeholder is the neutral surface fill (`skel`) and wears no accent or hue.** A spinner (`KitSpinner`) exists only for work with no shape to draw (a save in flight, a transfer starting). The **courtyard loader** (the rooms of the mark lighting one at a time, going round) is for long waits only: a restore (`WordsEnterState.courtyard`); Chat's model download is a plain bar; a short wait keeps the system spinner, and under reduced motion the loader is the still mark with the rooms lit so far. Work whose count is known gets a determinate bar and exact counts: a local-first product always knows how long.

- **Loading, empty and failure** go through the shared read-state view (`ReadStateView`, `PageReadStateView`); a bare spinner outside the kit is a finding, and an empty state with something to do carries its action.

Use [the empty-state copy budget](../wording.md) and [first-use rules](../../product/rulings/home.md). Separate no results from a failed read or [denied access](permissions.md). Check the [search exceptions](search.md).
