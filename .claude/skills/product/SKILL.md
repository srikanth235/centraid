---
name: product
description: Owner decisions for scope, privacy and product tradeoffs; read before adding an app, account, client, sharing path, permission or data mechanism.
---

# Product decisions

Centraid serves one person with years of data on one phone, offline and after losing that phone. The phone is the sole vault writer: two writers would create conflicts the member must resolve. A member-controlled gateway holds sealed backups; it must not learn content, schema or which vaults belong together.

## Deliberate non-goals

Ask the owner before reversing any of these decisions:

- No app builder, third-party app installation, app grants or revocable app permissions. First-party apps are the member's own screens, not principals.
- No hosted tier, account, subscription, hosted adapter, mailbox or S3-compatible store.
- No sharing grants, public links, bearer-token views, shared expenses, group balances or debts. The OS share sheet hands out a copy of a visible item.
- No desktop/browser client or remote query surface. A later desktop would be read-only, never another writer.
- No listening phone or gateway push credentials. A third party's delivery path does not belong inside the member's machine.
- No recognition plane: faces, objects, scene enrichment, duplicate hunting or scoring. Date-only “On this day” is allowed. Hand-tagging people is allowed.
- No map SDK or tile requests until an offline basemap exists: a tile URL reveals where the member photographs (owner, 2026-12-01).
- No Locker breach service, strength verdict or invented all-clear. Exact password reuse is not strength scoring.
- One vault per phone at v0; keep internal identities vault-scoped so adding another later needs no migration (#1209).
- No sample vault or sample notice in a member's data. Notes' teaching starters are the deliberate exception.
- No compatibility with the earlier seat/pair-ticket/npm generation. Compatibility between releases of this generation remains required.
- No second visual language for marketing/docs; iOS stays SwiftUI, Android stays Compose. Device farms and per-PR device minutes need an owner spend decision.

## Decisions to read

| Change or pitfall | Read |
| --- | --- |
| Identity versus content hash; `VACUUM`; Locker wall, attachments and clipboard | [keep-protect](rulings/keep-protect.md) |
| Phone-store writeback, Health overrides, OS share/export boundary | [arrive-take-out](rulings/arrive-take-out.md) |
| Holder deletion, drafts, autosave history | [change-safely](rulings/change-safely.md) |
| Locker search privacy; `@` versus hand links; correction ranking | [connect-find](rulings/connect-find.md) |
| Unknown versus empty; units, performance evidence | [see-truthfully](rulings/see-truthfully.md) |
| Local-notification firing day, imported alerts, Snooze versus Done | [be-told-glance](rulings/be-told-glance.md) |
| App scope and north stars; Home's backup seat | [home](rulings/home.md) |
| ABCD brand meaning, setup and motion rationale | [courtyard](rulings/courtyard.md) |
| Screen taste and member wording | [design](../design/SKILL.md) |
| Cloud training/GPU spend, uploads and credential handling | [trainer runbook](../../../experiments/adapter-train/RUNBOOK.md) |

The executable member charter is [KindDecl](../../../crates/domain/src/kind.rs), [kind_action_registry tests](../../../crates/domain/tests/suite/kind_action_registry.rs), [kind_behaviour tests](../../../crates/domain/tests/suite/kind_behaviour.rs) and [read_registry tests](../../../crates/domain/tests/suite/read_registry.rs). They own declarations and behavior; native interactions still need platform evidence.

A new setting, app, outside system or reversal that these decisions do not settle is a product call. Ask the owner with options, a recommendation and their costs; do not settle it by implementing one answer. Prefer deriving a fact to storing a second truth, and an existing mechanism to a second one that can drift.

Assistant training data is English-only and fully synthetic. A training-data author must not inspect validation/test gold or evaluator outputs: a held-out score stops being evidence once it guides the examples. Every cloud job, GPU scoring run, VM start and bucket/dataset upload needs the owner's go-ahead for that concrete run. Credentials stay in the environment or platform secret store, never config files, artifacts or logs.
