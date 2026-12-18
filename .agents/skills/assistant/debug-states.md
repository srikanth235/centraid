# Checking Chat on a phone

Distinguish a model already on disk and loading from first setup, a usable model with an optional update and an incompatible installation. Check what the member can do without connectivity or enough space. A loading or unavailable model must never imply a message was sent.

Use a disposable debug build. Read the [fixture tool](../../../crates/xtask/src/model_fake.rs) and [debug manifest](../../../crates/core/src/assist/dev_manifest.rs) for the current staging procedure. Compare the resulting screen with the [approved boards](../../../design/mockups/). Verify a genuine failed save separately.

Debug controls must stay out of releases. Check the release build in the [nightly gate](../../../crates/xtask/src/gate.rs). A passing debug test alone leaves that claim unverified.
