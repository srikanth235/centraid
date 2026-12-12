# Search and connection privacy

- Search may find Locker's plain metadata while its wall is closed; a search term itself can be secret. Locker therefore has no Ask row or stored recent-search term, including Home queries scoped to it.
- Assistant prose is not the member's evidence and must not feed the search index. Ciphertext is not searchable text. Earlier words disappear with a purge, rather than living in an activity journal.
- Ranking has no “opened it” feedback signal: a strong old match must remain ahead of a weak new one. Corrections may use words the vault actually holds, never invent a replacement, and announce only when they add results in scope (#1244).
- A picked mention pins an id because names collide and change. Typed `[[Title]]` remains a title lookup for portable text. Hand links may offer Locker; the docked `@`/`[[` picker deliberately offers only people, notes and events (owner, 2026-12-09), so do not infer its scope from the hand-link picker.
- Around this is a same-day observation, not an automatic relationship. Likewise an unlinked mention becomes a connection only after a tap; names that happen to match are not consent.
- Search reason wording and precedence belong to [search_rows tests](../../../../crates/screens/tests/suite/search_rows.rs), including `a_label_or_a_notes_own_words_is_one_reason_and_an_earlier_version_is_the_line_alone`; do not reconstruct a second reason in a native view.
