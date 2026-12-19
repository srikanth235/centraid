# Proving a backup claim

Pick a failure that would make the proposed claim false. Start with a disposable vault. Use the [gateway harness](../../../crates/gateway/examples/backup_fake.rs) through [xtask](../../../crates/xtask/README.md) to exercise the real protocol. Read the condition names and options there. Keep fault injection out of member builds.

- For status changes, compare the [screen cases](../../../crates/screens/tests/suite/backup_fake.rs) with the [approved boards](../../../design/mockups/). Check the member's next action as well as the words. A gateway refusing a file, a full phone and an unreachable device need different remedies.
- For recovery, interrupt a restore and resume it. Check what opens before media arrives, what survives a failed takeover and what the previous phone can still do.
- For protocol or storage changes, follow the [trust and durability tests](../../../contracts/backup/tests.md) in memory and over the wire. Include a normal restart and a lost or damaged history. Confirm that an incomplete copy never authorizes releasing the last local original.
