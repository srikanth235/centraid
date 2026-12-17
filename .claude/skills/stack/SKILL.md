---
name: stack
description: Use for Centraid coding conventions, Rust, SQLite, SwiftUI, Kotlin, Compose, Python, site scripts, dependencies and tool choices.
---

# Stack

Find the closest implementation and the test that defines its behaviour. Follow local constraints first. Use language references for a specific question. Keep versions, flags and dependency lists in their manifests.

## What must survive a refactor?

- **Rust.** Keep invariants in types and failures explicit. Isolate blocking work and respect the [native boundary](rust/centraid.md).
- **SQLite.** Preserve [identity, integrity and predictable work](sqlite/centraid.md). Read the founding schema before choosing representations.
- **[SwiftUI](swift/centraid.md).** Preserve binding effects, view lifetimes and actor isolation.
- **[Kotlin and Compose](kotlin/centraid.md).** Preserve cancellation, replay and delivery across lifecycle changes.
- **[Python](python/centraid.md).** Keep training reproducible and evaluation independent.
- **[Sites](typescript/centraid.md).** Keep builds static and reuse shared design roles.

## What needs approval?

Prefer capabilities already present in the [workspace](../../../Cargo.toml), [Android catalogue](../../../mobile/gradle/libs.versions.toml) and [Apple project](../../../mobile/iosApp/project.yml). Get an owner ruling before adding a dependency. Explain the need, alternatives and ongoing cost. Review licences, lockfiles and platform impact.

Apply [shared conventions](conventions.md) and [verification by risk](../land/SKILL.md). External references, including the [security guidance](security/centraid.md), remain supplementary. Preserve their attribution and licences.
