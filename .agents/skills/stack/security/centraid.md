# Local trust rules

Apply [Centraid’s boundaries](../conventions.md#trust-boundaries) first. Use the [ABI contract](../../../../crates/core-ffi/CONTRACT.md) for native ownership and the [backup contract](../../../../contracts/backup/spec.md) for custody. Check the real implementation for what crosses a boundary. Keep member data and credentials out of diagnostics.

The [reference index](general/INDEX.md) groups outside guidance by scope, including Rust, dependency review and workflows. Use only the applicable reference. Suggested tools are optional and cannot authorize an installation.

Keep the [Trail of Bits](../licenses/trailofbits-skills-LICENSE) and [Sentry](../licenses/getsentry-skills-LICENSE) copies verbatim with their licences and provenance. Use the [sync script](sync.py) for updates, review the diff and verify the copy.
