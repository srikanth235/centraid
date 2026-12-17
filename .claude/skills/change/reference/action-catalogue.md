# Action catalogue

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## The action catalogue (M4)

An action is `(kind, verb, qualifier)` and wraps **one vault command** (or the same command over `ids[]`), so an action's name is the command's: `<kind>.<verb>` for a kind or a shared group (`entity`, `tag`, `flag`, `edge`, `link`, `container`, `concept`, `history`, `follow`, `alert`, `vault`, …). A screen or chat may run any kind's action: Calendar ticks a task, Notes writes a journal entry. Actions belong to kinds, not apps.

| Part | Rule |
| --- | --- |
| `kind` | An entity kind or a command group, as in `vault-commands.txt` |
| `verb` | One word of the closed list below |
| `qualifier` | Optional. Fixes the variant of one command that a separate member intent needs: the arrival route (`txn.add` / `csv`, `event.propose` / `ics`) or the one field a narrow edit sets. Two actions never share `(kind, verb, qualifier)` |
| `input` | A typed struct taken from the vault command's input type; no free-form map. A minted id is declared on the field and the core mints it |
| `target` | `One(id)` or `Set(ids[])` (below) |
| `here` | Which pre-filled scope the action accepts (below) |
| `inverse` | How Undo takes it back (below) |
| `confirm` | `none`, `outlined` or `owner` (below) |
| `chat` | `Direct(Say)`, `Handoff(reason)` or `Card(Handoff, Say)` ([Chat surfaces](chat.md)). `Say` is mapped into micro-cards by [`manifest.rs`](../../../../crates/assist/src/manifest.rs) |

The table is [`crates/domain/src/catalogue.rs`](../../../../crates/domain/src/catalogue.rs). An action is named `kind.verb`, or `kind.verb/qualifier` when its qualifier tells it from another; Undo and the census use that name. Each row's `input` is held to the command's own schema by the registry test.

**Closed verb list.** [action.rs](../../../../crates/domain/src/action.rs) owns `ACTION_VERBS`, `SYSTEM_VERBS`, and command exceptions. [Registry tests](../../../../crates/domain/tests/suite/kind_action_registry.rs) compare these with the [exported command list](../../../../contracts/schema/vault-commands.txt). Check both when adding an intent.

A system verb can still name a member's action through another command: `checkpoint.record` is an action while `measurement.record` (the health follower's day totals) is not, so the split is **per command**: the catalogue holds the commands whose verb is an action verb, minus `measurement.record`, and `follow.*` except `follow.stop` and `follow.take_stated`. Undo is the runtime's own (`history.undo`), never a catalogue row. Followers' enrolment toggles ("Follow Contacts") are the follow service's, after the OS permission effect.

**Target sets (N15).** `ids[]` (1 to 500; more is refused with a sentence) is accepted by every shared verb: `trash`, `restore`, `move`, `set` (star, pin, archive), `tag.add`/`remove`, `categorize`. The whole set runs in **one commit**, with one `invoke_key`, one status line and **one Undo**. A set action is atomic: if one id is refused, none is written and the sentence names why.

**Here scope (N16).** `+` pre-fills from where the member stands. The catalogue maps each scope to input fields:

| Scope | Where | Fills |
| --- | --- | --- |
| `Home(id)` | Inside a notebook, folder, task list, calendar, or a task (subtask) | `parent_id` |
| `Member(id)` | Inside an album or list | the `contains` edge, in the same commit |
| `Account(id)` | Inside an account | `account_id` |
| `Day(day)` | A calendar day | the start day |
| `Person(id)` | From a person's page | a `with`/`about` edge, in the same commit |

An action lists the scopes it accepts; a scope it does not accept is ignored, never an error. A `Member` or `Person` scope makes the action run the vault command plus the edge command in one commit, declared as a `with:` list on the catalogue row; Undo inverts both.

**Inverses (Undo).** Every action declares exactly one:

| Inverse | Applies to | How |
| --- | --- | --- |
| `Pair(action)` | `trash`↔`restore`; `set`/`clear` of star, archive (`flag.*`); `tag.add`↔`remove`; `edge`/`link` `add`↔`remove`; `complete`↔`reopen`; `add`, `create`, `log`, `import*` (inverse: `trash` over the ids the commit made) | The paired action over the same `ids[]` |
| `Restore` | `edit`, `retitle`, `move`, `categorize`, `set_*`, `respond`, `cancel` of an event, `snooze` | `history.restore_many` over the `(entity_id, seq)` pairs the commit wrote, returned in the action's output. Where a verb writes no revision (trash, restore, star, pin, archive, tag) the inverse is a `Pair`, never `Restore` |
| `None` | `purge`, `empty_trash`, `merge`, every `export*`, `totp_code` | Not undoable; `purge`, `empty_trash` and `merge` are `outlined` |

A currency change on an account (`account.edit` with `currency`, N2) is `outlined`; its Undo is the inverse `account.edit` carrying the old currency, which rescales the figures back. Restoring an **earlier version** of an account that changes its currency goes through the same rescale, never a bare column write. An Undo whose record changed again is refused in the core's sentence and the later change stays.

**Confirm classes.**

| Class | When | Drawn as |
| --- | --- | --- |
| `none` | Ordinary reversible actions without another confirmation requirement include trash from a swipe, a menu or a set, edit, move, star | The status line reports the outcome with Undo. Chat still needs a tap |
| `outlined` | `purge`, `empty_trash`, `merge`, a currency change, and **trashing a non-empty holder** (notebook, folder, task list, account): the body names the count, "and its 12 notes" (N11, held by one `Aggregate` read) | `confirm` block in a sheet room, destructive outlined button, never an alert |
| `owner` | Locker (reveal, edit of a sealed value, export), every `export*` verb, the recovery key, restore | The OS owner check (an effect), then the action. **A single visible, unsealed item opens the OS share sheet with no owner check (N13)**; that is an effect, not an action; a Locker item cannot be shared |
