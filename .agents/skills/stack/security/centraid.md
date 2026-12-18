# Local trust rules

Apply [Centraid’s boundaries](../conventions.md#trust-boundaries) first. Use the [ABI contract](../../../../crates/core-ffi/CONTRACT.md) for native ownership and the [backup contract](../../../../contracts/backup/spec.md) for custody. Check the real implementation for what crosses a boundary. Keep member data and credentials out of diagnostics.

Choose a focused review from the [reference index](general/INDEX.md). Use Trail of Bits for unsafe Rust, error-prone interfaces, dependency risk and property tests. Use Sentry for workflow review. Suggested tools require the usual project approval for new dependencies.

For workflows, apply [GitHub’s secure use guidance](https://docs.github.com/en/actions/reference/security/secure-use) to the [actual jobs](../../../../.github/workflows/). Minimize token permissions and secrets per job. Pin external actions to verified full commit SHAs. Keep untrusted event data out of generated shell code. Never execute untrusted pull request code in a privileged job. Check who can write caches and artifacts before trusting them across jobs or events.

Keep the [Trail of Bits](../licenses/trailofbits-skills-LICENSE) and [Sentry](../licenses/getsentry-skills-LICENSE) copies verbatim with their licences and provenance. Use the [sync script](sync.py) for updates, review the diff and verify the copy.
