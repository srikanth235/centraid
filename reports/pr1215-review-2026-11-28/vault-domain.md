# Vault, Domain and Search review ledger

Review source: `/tmp/centraid-pr1215-review/full-review.md`, SHA-256 `956be09094a05fdae451bce529d4b6e56e3974ebaeea726e112154068717f1f2`.

This lane owns Vault, Domain, Search, and the transferred Notes/Docs production findings listed in [vault-dispositions.json](vault-dispositions.json). The exact-ID file is authoritative for statuses and remaining scope. Appendices 08/09 are test-only work reassigned to Docs and tracked in [vault-tests-dispositions.json](vault-tests-dispositions.json); they are not counted as Vault production fixes.

## Verified checkpoints

- `cargo test -p centraid-domain --test read_registry` — **36/36 passed**. This includes populated typed cursor tests, every declared read's authorizer and plan gate, title substring search after 260 nonmatches, category/pending/uncategorized Money filters before pagination, and the current Year3 read walk. Durable output: `validation/domain-search-money-filtered.txt`.
- The isolated populated production-read walk also passes **1/1** (`populated_hot_reads_walk_complete_pages_across_every_domain_app`, `validation/domain-populated-pages-current.txt`). This exercises seeded, paged production reads across every app domain; it complements rather than replaces the declared-read registry/plan gate above.
- `cargo clippy -p centraid-vault -p centraid-domain -p centraid-search --all-targets -- -D warnings` — **passed** at the current source checkpoint (`/tmp/centraid-pr1215-review/vault-domain-search-clippy-current.log`).
- After the attached-store missing-bytes guard landed, the assigned Vault fixture targets pass with real stored bytes for valid claims: `docs_photos` **22/22**, `history` **35/35**, `merges` **8/8**, and `photo_portable` **5/5** (`validation/vault-blob-claim-fixtures-current.txt`). The missing-on-device archive case now removes bytes only after a valid claim.
- `ActionDecl` now retains `.names()`, `.fixed()`, and `.filled()` metadata when those builder calls precede `.say()`, `.say_q()`, or `.card()`. The full action registry is **16/16**, including the order regression; Domain Clippy passes (`validation/domain-action-builder-order-current.txt`, `validation/domain-action-builder-clippy-current.txt`).
- `Vault::content_location` now resolves Note attachment IDs through `note_asset` metadata. Its attached-store regression verifies both attachment-ID and bare-hash lookups return the PDF MIME type and file path (**1/1**, `validation/vault-note-content-location-current.txt`).
- `cargo test -p centraid-vault --test person_save` — **5/5 passed** for atomic person save and parent revision guard. Durable output: `validation/vault-person-save-current.txt`.
- `cargo test -p centraid-vault --test note_import_counts` — **1/1 passed**, including duplicate owner keys with an asset and preview/commit counts.
- `cargo test -p centraid-vault --test blob_release` — **17/17 passed** after the nested-commit cleanup change; `shared_verbs_edges` 4/4, `deferred_blob_release` 3/3, `edge_noop` 2/2, and the bare-relative index-path unit 1/1 also passed. Combined receipt: `validation/vault-guard-edge-current.txt`.
- `event.export_ics` URI values now percent-encode ASCII controls; `event_portable` **8/8** and the unusual-input Calendar export regression **1/1** passed (`validation/vault-ics-url-current.txt`).
- Unsequenced `history.undo` now applies the same statement-line guard as a named undo; the imported-statement regression and existing history undo case passed 1/1 each (`validation/vault-statement-undo-current.txt`).
- The historical 99cc release fixture checks byte-preserving refusal against a committed historical DDL fixture. The regenerated v0 schema digest and ladder evidence are in `validation/schema-current-note-seed.txt`; M1 remains pending owner approval.
- Earlier focused Notes/Docs tests proved stale Notes saves are refused and title-only document edits preserve bytes. Additional Notes/Docs regressions are in progress; no full Screens pass is inferred from the Domain test result.

## Current changes awaiting Screen verification

- Notes/Docs linked and attachment rows use entity routes; exact linked-row tap coverage is pending.
- Draft writes now use the Core-owned trusted device bridge. The real form persistence test is present, but its current focused receipt is pending.
- Notes list ordering merges named titles and bounded body-first-line titles, with the fallback derived at read time and capped to 200 characters. The two baseline indexes were regenerated into the consolidated DDL. Notes 600-row and mixed-stream page tests exist; Docs-specific paging/title-sort coverage remains open.
- Note mention insertion replaces the typed trigger/query at its original position; its focused test passed 1/1 (`/tmp/centraid-note-mention-inplace.log`). Empty-title Notes remain empty in storage and use the read-time display fallback.
- A deterministic SQLite Unicode-folded substring UDF backs two registered PagedList reads. The iOS caller now uses them instead of walking every title page. The 10k no-match single-call Screens regression remains pending.
- `money::TXN_ACTIVITY_FILTERED` applies account, category, pending, and uncategorized filters before the descending date/id limit. Domain plan and populated tests pass; Screens caller coverage remains pending.
- Notes/Docs Act-backed statuses now use the actual `Done.undo`. Vault `document.edit` reports `changed`, and a no-op Docs save pops without replacing the parent status. The regression now uses the parent's real Undo and checks the saved document remains. Its latest run was blocked before execution by missing `tracing` imports in another Screens file; see `vault-dispositions.json`.

## Remaining production scope

The exact pending IDs are in `vault-dispositions.json`. In brief, remaining source dispositions include Appendix 06 command findings, Appendix 07 schema/core findings, money parsing (10a #5), 10b documentation/action-order items, and Screen integration for transferred Notes/Docs/Search/Money findings. M1 remains unapproved; no schema/ledger allowance was added for the title-search reads.

## Schema checkpoint

Current consolidated schema digest: `793ddf44dbbd68cfe02d95ea1e86fb959dd79d683806f16dc49f3a6bb7ed9355`.

Current baseline SHA: `5dfd265a4c148f99e8a096ed6b7f48b9bf6548cf2f46392c90b996f816627050`; exported DDL SHA: `0fe6d5af95a09a64e1db107f6e86e0e0fb4b85274cec79fcb1a103754221b8cd`. The `rule.pattern` NULL/type predicates were regenerated and validated (schema digest 1/1, ladder 3/3, commitments 13/13, schema_rules 50/50). The historical release pin remains separate and unchanged.
