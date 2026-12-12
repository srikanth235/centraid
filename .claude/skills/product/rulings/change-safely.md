# Deletion, drafts and history

- Delete according to ownership, not every visible connection. A holder takes what it owns; an album/list is a grouping, and a person does not own the payments, events or photographs connected to them. [kind_behaviour](../../../../crates/domain/tests/suite/kind_behaviour.rs) and [trash_and_bytes](../../../../crates/vault/tests/suite/trash_and_bytes.rs) own the actual cascade and purge behavior.
- A new form's draft belongs in the device store, outside filing, search and backup: it is not an item before Save. An existing item's save names the revision it replaces instead of keeping a second draft. Locker has no draft because its unsealed values must not reach disk.
- Notes and text documents keep one version per editing session, not per autosave, so history describes visits rather than keystrokes. [history tests](../../../../crates/vault/tests/suite/history.rs) pin quiet-save folding and restoring/undoing without overwriting later changes.
- A failed save after the editor closes still owes the member an answer. Logging it is not delivery.
- A purge confirmation must say what destruction the app can perform; sealed backup copies age out through retention and cannot honestly be described as erased from every device now.
