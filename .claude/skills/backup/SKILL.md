---
name: backup
description: >-
  How do backup and the gateway work, and how do I change them? Use for the vault snapshot and tree, device state, bounded streaming, the engine and its scheduler, retention, restore and the drill, the phone's driver, the gateway crate and its protocol, and the Backup screens (the line, reasons, notices, restore entry).
---

# Backup

The phone is the vault; the gateway is a blind store for its sealed backup. "Backed up" says only what a gateway acknowledged.

The plane is specified by [`contracts/backup/spec.md`](../../../contracts/backup/spec.md) ([#1243](https://github.com/srikanth235/centraid/issues/1243)): one vault ↔ one gateway, CSB5, Root v7, CBS3, CGW5 and independent records/blob planes. The pages below say what to keep true when you change the code; the enduring rules for keys, signed records, takeover, held deletes, sampling, token storage and housekeeping live in [gateway.md](gateway.md) and [phone.md](phone.md). Unbuilt changes carry `(target)` until their code and tests land.

| If you are doing | Read |
| --- | --- |
| Deciding what backup may claim or do | [product.md](product.md) |
| The snapshot, the tree, device state, streaming, the engine, retention, restore, drill, the phone's driver | [phone.md](phone.md) |
| The gateway crate, its protocol or its store | [gateway.md](gateway.md) |
| The Backup screens, the line, notices, restore entry | [screens.md](screens.md) |
| Seeing a Backup screen state on a phone, emulator or simulator (a gateway that answers a named condition) | [harness.md](harness.md) |
| Changing the vault schema the backup census reads | [change/vault-model.md](../change/vault-model.md) |
