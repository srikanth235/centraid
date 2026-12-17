---
name: stack
description: >-
  Use for Rust, SwiftUI, Kotlin and Compose, Gradle, SQLite, Python, static sites, dependencies, tooling and repository coding conventions. Start with local constraints for the language.
---

# Stack

Read the relevant Centraid page before writing code. Its decisions take precedence over outside advice in `general/`. Consult that material only for the question at hand. Keep source attribution and adjacent licences with imported guidance.

| Working on | Repository rules |
| --- | --- |
| Rust and Cargo | [Rust](rust/centraid.md) |
| Schema, indexes and queries | [SQLite](sqlite/centraid.md) and [model changes](../change/vault-model.md) |
| Apple shell | [Swift and SwiftUI](swift/centraid.md) |
| Android shell or JVM binding | [Kotlin and Compose](kotlin/centraid.md) |
| Python trainer | [Python](python/centraid.md) |
| Home and docs builds | [Static sites](typescript/centraid.md) |
| Dependencies, generators or checks | [Libraries](libraries.md) and [toolchain](toolchain.md) |
| Trust boundaries, property tests, dependencies and CI | [Local review rules](security/centraid.md), then the relevant [imported reference](security/general/INDEX.md) |

[Comment rules](conventions.md) apply across languages. Avoid comments by default. Keep only reasons the code cannot express. Design small intent-based APIs with invariants enforced inside. Obtain an owner ruling before adding dependencies. Use [verification by layer](../land/verification.md) and [mobile commands](../land/mobile-commands.md) for the affected platforms.
