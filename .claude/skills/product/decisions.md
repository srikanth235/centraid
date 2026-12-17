# Deciding a product question

Apply the [principles](principles.md) and [domain rulings](SKILL.md) first. Record new rulings with their source and scope in the owning page. Keep exceptions, rationale and evidence. An implementation gap alone cannot reverse an owner decision. Mark unbuilt behaviour (target) and point to the current limit.

## Decision process

Ask these in order. The first one that bites usually settles it.

1. **Is it a [deliberate non-goal](non-goals.md)?** If it is a shaped version of one (a "lightweight share", a "just this once" public link, a hosted helper), it is still the non-goal.
2. **Does it hold for a member with years of data on one phone, offline, after losing the phone?** Check the year-3 volume, the empty vault, the restored vault and the first launch.
3. **Does it leak anything to the gateway or off the phone?** Content, names, schema, coordinates, tile requests, push payloads, a listing that links vaults. If yes, the design is wrong, not the leak.
4. **Does it make the UI lie?** Emptiness for failure, health for not-checked, "backed up" for imported, zero for no data, a time the member did not choose, a destruction the app cannot perform.
5. **Does it add a second mechanism, a second truth or a second writer?** Prefer the existing door, the existing index, the existing command. Prefer deriving to storing.
6. **Does it have a producer and a consumer today?** Build for what the phone does now; delete what nothing reads.
7. **Is the member surprised?** An action says the state it wants. A copy names the thing in the member's words. A permission is asked at the moment it is needed. A guess never writes.
8. **Would the owner want this to be a bar to maintain?** A new app, setting, tab or wire number is a permanent cost. Reserve numbers rather than reusing them. Fewer places is better.

When a question survives all of these, it is a genuine product call: what the product is, who it is for, what to give up, a new surface, a change to a non-goal, anything that reverses an instinct here. Stop, write the options with a recommendation and what each costs, and put it to the owner. Do not decide it by implementing one answer. Rulings are judged on their merits for the product as it is now; if one here no longer holds, say so to the owner rather than working around it.

## Final checklist

- [ ] Not a non-goal, and not a shaped version of one.
- [ ] The phone stays the only writer; nothing queues for, relays through, or is readable by the gateway.
- [ ] Works offline, and at year-3 volume on a mid-range phone, and after a restore.
- [ ] No secret in an index, log, queue, backup in the clear, or the assistant's reach; Locker reads nothing while locked and a relock wipes.
- [ ] Every claim on screen is true: failure, partial, unchecked and unacknowledged are each said, never drawn as empty or healthy.
- [ ] Derived, not stored; one mechanism, one writer, one door.
- [ ] Time and money carry their zone and currency; no invented time or amount.
- [ ] Deleting goes through trash, with a restore path and an honest purge; backups are described as they are.
- [ ] Copy is calm, concrete, sentence case, one noun per destination, no exception text, no host or transport word.
- [ ] Every control and field has a consumer; nothing opens onto nothing.
- [ ] [Assistant writes](../assistant/product.md) always wait for a tap. An ambiguous import requires a preview or a decision by the member.
- [ ] A genuine product call was put to the owner with options and a recommendation, not guessed.
