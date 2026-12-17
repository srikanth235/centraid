# Scope limits

## Deliberate non-goals

These are decided. Do not build them, propose them in passing, or leave a hook "for later". Raising one means asking the owner to reverse a ruling, not slipping it into a change.

- **An app builder or platform.** No authoring surface, scaffolder, code store, third-party or generated app, install-from-elsewhere. The catalogue is the apps in this repo.
- **A hosted tier.** No hosted adapter, mailbox, account, plan, purchase, or S3-compatible store. The blob store is the local filesystem.
- **Sharing.** No grants, audiences, commons, subscriptions, public links or bearer-token views, and no origin that projects rows to a party the vault cannot name. A photograph leaves only as a copy handed to the operating system.
- **A second client.** No desktop shell, browser extension, paired client or remote query surface. A later desktop would be a read-only replica, never a writer.
- **A listening phone, or push.** The phone dials and never accepts. No gateway holds a push credential, because that puts a third party's delivery path inside the member's own machine. A backgrounded phone backs up in the next window the platform grants.
- **A recognition plane.** Date-based resurfacing ("On this day") is allowed. Recognising faces, objects or scenes, an enrichment queue and engine profiles are not, nor are "prioritise" controls. If on-device detection is ever wanted, it is proposed separately.
- **Map SDKs and tile fetches.** A tile URL is a bounding box and tells a server roughly where a member photographs. Places are named-place cover cards; a map comes back only with an offline basemap (owner, 2026-12-01).
- **Breach checking and anything else that sends Locker data off the phone.** No weak-password or reuse score. The [exact match row](rulings/locker.md) compares values locally while unlocked. An absent row makes no claim about safety.
- **A second vault on the phone (v0)** (owner, 2026-11-23, #1209). One vault per phone. Everything stays vault-scoped (keys, state files, tokens, gateway namespaces) so a second vault later is a feature, not a migration.
- **Shared expenses.** No Tally, group balances, debts or settle verbs. Money is one person's own imported statements.
- **Sample data in a member's vault.** No example vault, no sample mark, no "See an example". Only the two private `teaching_starter` notes in Notes are seeded at founding (`crates/core/src/starters.rs`), excluded from Home counts until edited.
- **Sharing-era vocabulary on the phone.** No copy says "gateway", "queued for the vault" or "owner" to a member who is looking at their own data.
- **Support for unreleased formats.** Keep one current format. Exclude seat files, pair tickets, an npm gateway and over-the-air JavaScript updates. The compatibility commitment starts with the first release. See the [schema policy](../change/vault-model.md).
- **A second design language.** No separate palette, face or type scale for marketing, docs or tooling. Compose Multiplatform on iOS is also out: SwiftUI draws iOS, Compose draws Android.
- **Device farms and per-PR device minutes.** Real-device evidence is a release-cadence spend decision.

Only the [owner](decisions.md) can reverse one of these rulings.
