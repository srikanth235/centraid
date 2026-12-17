# Centraid principles

## Governing principles

Most rulings are one of these applied to a domain.

1. **The phone is the sole vault and sole writer.** Keep every edit on the phone. A second writer would put the member’s records at risk of unresolved conflicts.
2. **The gateway is blind.** It stores ciphertext under opaque names. Protect the contents, schema and links between vaults. Never rely on it to understand or distribute a record.
3. **Work offline.** Creating, editing and searching local data must work without a connection. Explain when recovering a remote original requires the backup device.
4. **One shell, many first-party apps, one trust boundary.** Every app is reviewed code in the release, drawn natively. Apps are not principals, hold no credentials, and cannot be granted or revoked.
5. **One owner, one id space, one mechanism per job.** One supertype for every entity, one revision history, one search index, one recurrence engine, one hash (BLAKE3), one trash model. Two mechanisms for one job is how the quieter one goes stale.
6. **Never store what you can derive.** Balances, counts, typicals, recurring charges, "backed up" are folded at read time from the real rows. A stored figure is a second truth that drifts.
7. **Failure is never shown as emptiness, and absence is never shown as health.** A read that failed, a permission that was refused, a check that was not run and a backup that was not acknowledged each say so in a sentence. An invented all-clear is the worst failure a security or backup screen can have.
8. **The member's data is theirs and survives us.** A vault outlives any build. Nothing erases a vault that holds real data to make a schema change easier. Deleting means deleting, and the UI never promises a destruction that does not exist or hides one that does.
9. **Calm, honest, concrete.** Short sentences, no exclamation, no apology, no jargon, no exception strings. The product says what happened and what to do, once, where the member first meets it.
10. **A control that does nothing is a lie.** No setting without a consumer, no tab that opens onto nothing, no tile that is always loading, no field that nothing reads. Delete it.

[Scope limits](non-goals.md) · [Apply the principles](SKILL.md)
