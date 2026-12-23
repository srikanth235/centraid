---
name: design
description: Use for visual changes, interactions, member-facing words, accessibility, mockups, tokens and icons on either phone.
---

# Design

Start with the member’s task, the decision they need to make and the state they should return to. Find the [product ruling](../product/SKILL.md) and nearest [light board](mockups.md) before changing either shell. Offer a choice when members have different intentions or meaningful tradeoffs. Keep implementation tuning out of settings. Identify what consumes each choice.

## What should feel familiar?

Let the platform own navigation chrome and sheet presentation. Use the shared kit for content. Keep the same actions, words, states and accessible identifiers on both phones. Native behaviour can differ where platform conventions demand it. Rust decides what can happen. A renderer never invents business state.

- Follow the [interaction rules](behaviour.md) for navigation, editing, confirmation, feedback and exceptions. Write [member language](wording.md).
- Give one action visual priority. Use ink for controls, app identity for orientation, state colours only for real outcomes and the member’s colours for their content (2026-12-02). Keep the [courtyard](../product/rulings/courtyard.md) colours in the mark. Pair every meaningful colour with another cue.
- Every app, root and pushed page, stands on the page colour with white cards. Only Chat stands on the plain page (2026-12-21). Photos' full-bleed grid is the exception.
- Let content lead. Use neutral, still placeholders for unloaded photos. Put document tiles directly on the page (#1284). Use the shared [tokens](../../../design/tokens.toml) for all values. Keep badges in sentence case and bank figures and original bank text in monospace. Everything else, Chat included, is in Centraid’s own typeface (2026-12-23).
- Motion can explain a change once, without adding a wait. Use a tick for selection, success for completion and warning for risk. No haptics on scroll or typing.

## What would make this unusable?

Check light and dark, right-to-left layout, the largest system text, the keyboard, reduced motion and transparency, VoiceOver and TalkBack. Keep essential values readable by reflowing instead of truncating. Label actions and hide decoration. Preserve text contrast of 4.5:1, controls at 3:1 and hit targets of 44 points on iOS and 48 dp on Android. Make secure and high-contrast surfaces opaque where required.

[Compare actual screens](../land/mobile.md) against the approved states. Include refusal, empty, interrupted and restored paths where relevant. Follow a failed save through correction, retry and Back. Check entered work, selection, scroll and accessibility focus while respecting [draft and privacy rules](../product/rulings/change-safely.md#what-survives-an-interruption).
