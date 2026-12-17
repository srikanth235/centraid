# Candidate and release evidence

Verify the candidate SHA and [nightly workflow](../../../.github/workflows/nightly.yml) against [release.yml](../../../.github/workflows/release.yml). Separate generation, verification and publication in the report. A generic archive proves a build, not a signed installation.

Read the nightly job list for current triggers, platforms and artifact names. The nightly gate, JVM, engine, iOS app, Android emulator and prebuilt jobs feed `promote-candidate`. The owner made `ios-a11y` a backlog on 2026-12-06. It runs on the seeded demo vault and does not block v0 promotion. The release tag must point at `refs/candidates/latest`. An extra push can change the candidate, so verify the SHA before classifying the release.

`lane-prebuilt-core.yml` builds six CLI binary triples and gateway binaries on Linux and macOS, with required triples and identity/checksum verification. The mobile release lane is an explicitly dispatched, unsigned iOS device archive. It uploads `release-ios-archive`, receives no signing secrets, and does not submit to a store.
