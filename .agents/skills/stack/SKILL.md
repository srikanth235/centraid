---
name: stack
description: Use before writing or reviewing Rust, SQL or SQLite, Python, SwiftUI, Kotlin, Compose, JavaScript, shell scripts, dependencies or security-sensitive code in Centraid.
---

# Stack

Before editing, read the [shared conventions](conventions.md) and the guide for each language you will touch. Apply the [complexity](conventions.md#when-extra-complexity-is-justified) and [comment](conventions.md#comments) rules across the stack. **Apply the linked best practices for the task** when writing and reviewing code. Check the nearest implementation and tests for the local API, supported versions and product constraints.

| Work | Start here |
| --- | --- |
| Rust, including FFI | [Rust practices, errors and ownership](rust/centraid.md) |
| SQL in any language | [SQLite schema, queries and transactions](sqlite/centraid.md) |
| Python | [Google Python style and trainer conventions](python/centraid.md) |
| Swift and SwiftUI | [SwiftUI state, isolation and accessibility](swift/centraid.md) |
| Kotlin and Compose | [Android state, cancellation and testing](kotlin/centraid.md) |
| Node and browser scripts | [JavaScript and static sites](javascript/centraid.md) |
| Bash scripts and POSIX hooks | [Shell practices](shell.md) |
| Dependencies, workflows and trust boundaries | [Security review](security/centraid.md) |

For a Rust query, apply both Rust and SQLite guidance. Where a general recommendation conflicts with a Centraid decision, follow the documented project rule. Use language and SDK documentation for runtime behavior and the project’s version pins for availability. Treat general style advice as a default. A nearby shortcut alone does not establish an exception. Use [Land](../land/SKILL.md) to verify the result.

## Dependencies and sources

Check the [workspace](../../../Cargo.toml), [Android catalogue](../../../mobile/gradle/libs.versions.toml) and [Apple project](../../../mobile/iosApp/project.yml) before adding tools. New dependencies need an owner ruling covering need, alternatives, licences, lockfiles and platform impact.

Use the reviewed local references for everyday work. When refreshing them, compare the linked revision with the latest upstream source, carry over applicable changes and update the attribution. Keep each distinct notice in [licenses](licenses/) and link to it from each attribution. Preserve Centraid-specific exceptions. Use the [security sync](security/sync.py) for verbatim copies.
