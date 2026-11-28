# Domain populated PagedList coverage map

This is a source-derived inventory of production `Shape::PagedList` declarations in `crates/domain/src/apps`. Every row is also prepared under the authorizer and checked against the query-plan gate by `every_declared_read_passes_its_authorizer_and_its_plan_gate`. The populated coverage column is deliberately narrower: only listed reads have a real row walk or a populated read regression. The cursor-engine property test (`populated_keyset_walks_match_sqlite_order_for_text_integer_ties_and_both_directions`) uses four synthetic declarations; it is not a claim that every production read was populated.

| Registered read | Populated coverage |
| --- | --- |
| `calendar.moved_occurrences` (crates/domain/src/apps/calendar.rs) | moved_calendar_exceptions_page_same_series_same_start_without_skipping |
| `calendar.occurrences_by_series` (crates/domain/src/apps/calendar.rs) | Plan gate only; no populated page walk currently recorded. |
| `calendar.range_long` (crates/domain/src/apps/calendar.rs) | Plan gate only; no populated page walk currently recorded. |
| `calendar.range_short` (crates/domain/src/apps/calendar.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `calendar.recurring` (crates/domain/src/apps/calendar.rs) | Plan gate only; no populated page walk currently recorded. |
| `calendar.today_long` (crates/domain/src/apps/calendar.rs) | Plan gate only; no populated page walk currently recorded. |
| `calendar.today_short` (crates/domain/src/apps/calendar.rs) | Plan gate only; no populated page walk currently recorded. |
| `chat.threads` (crates/domain/src/apps/chat.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `docs.in_folder` (crates/domain/src/apps/docs.rs) | Plan gate only; no populated page walk currently recorded. |
| `docs.starred` (crates/domain/src/apps/docs.rs) | Plan gate only; no populated page walk currently recorded. |
| `docs.starred_by_title` (crates/domain/src/apps/docs.rs) | Plan gate only; no populated page walk currently recorded. |
| `docs.top_level` (crates/domain/src/apps/docs.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `docs.top_level_by_title` (crates/domain/src/apps/docs.rs) | Plan gate only; no populated page walk currently recorded. |
| `entity.by_kind_recent` (crates/domain/src/apps/entity.rs) | Plan gate only; no populated page walk currently recorded. |
| `entity.container_matches_by_kind_page` (crates/domain/src/apps/entity.rs) | filtered_title_reads_find_unicode_substrings_before_the_page_limit |
| `entity.containers_by_kind_page` (crates/domain/src/apps/entity.rs) | home_search_finds_unindexed_containers_past_a_page_with_unicode_folding (Screens) |
| `entity.file_source_ids` (crates/domain/src/apps/entity.rs) | file_source_ids_are_unique_keyset_pages_over_the_origin_device |
| `entity.in_home` (crates/domain/src/apps/entity.rs) | a_page_walk_serves_each_row_once_newest_first_and_the_extra_row_only_decides_next |
| `entity.title_matches_by_kind_page` (crates/domain/src/apps/entity.rs) | filtered_title_reads_find_unicode_substrings_before_the_page_limit |
| `entity.titles_by_kind_page` (crates/domain/src/apps/entity.rs) | first_ascending_text_page_includes_low_lexical_titles; title_sort_merges_named_and_body_titles_across_the_page_boundary (Screens) |
| `health.readings_by_metric` (crates/domain/src/apps/health.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `health.workouts` (crates/domain/src/apps/health.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `locker.items` (crates/domain/src/apps/locker.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `locker.items_by_type` (crates/domain/src/apps/locker.rs) | Plan gate only; no populated page walk currently recorded. |
| `locker.starred` (crates/domain/src/apps/locker.rs) | Plan gate only; no populated page walk currently recorded. |
| `money.account_import_refs` (crates/domain/src/apps/money.rs) | account_import_refs_page_without_exposing_the_fallback_as_a_bank_number |
| `money.accounts` (crates/domain/src/apps/money.rs) | Plan gate only; no populated page walk currently recorded. |
| `money.accounts_archived` (crates/domain/src/apps/money.rs) | Plan gate only; no populated page walk currently recorded. |
| `money.budget_conflicts` (crates/domain/src/apps/money.rs) | Plan gate only; no populated page walk currently recorded. |
| `money.cashflow_window` (crates/domain/src/apps/money.rs) | money_window_aggregates_are_posted_only_and_separate_by_currency |
| `money.categories` (crates/domain/src/apps/money.rs) | Plan gate only; no populated page walk currently recorded. |
| `money.currencies` (crates/domain/src/apps/money.rs) | currency_catalogue_pages_every_live_account_currency_once |
| `money.match_candidates` (crates/domain/src/apps/money.rs) | money_match_hands_and_candidates_are_paged_without_dropping_dense_matches |
| `money.match_dismissals` (crates/domain/src/apps/money.rs) | Plan gate only; no populated page walk currently recorded. |
| `money.match_proposals` (crates/domain/src/apps/money.rs) | money_match_hands_and_candidates_are_paged_without_dropping_dense_matches |
| `money.recurring_observations` (crates/domain/src/apps/money.rs) | Plan gate only; no populated page walk currently recorded. |
| `money.spending_by_category` (crates/domain/src/apps/money.rs) | money_window_aggregates_are_posted_only_and_separate_by_currency |
| `money.spending_uncategorized` (crates/domain/src/apps/money.rs) | money_window_aggregates_are_posted_only_and_separate_by_currency |
| `money.transfers` (crates/domain/src/apps/money.rs) | Plan gate only; no populated page walk currently recorded. |
| `money.txn_activity` (crates/domain/src/apps/money.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `money.txn_activity_filtered` (crates/domain/src/apps/money.rs) | money_activity_filters_apply_before_the_posted_date_page |
| `money.txn_by_account` (crates/domain/src/apps/money.rs) | Plan gate only; no populated page walk currently recorded. |
| `money.txn_by_category` (crates/domain/src/apps/money.rs) | txn_category_groups_same_category_splits_and_pages_unique_transactions |
| `notes.by_tag` (crates/domain/src/apps/notes.rs) | Plan gate only; no populated page walk currently recorded. |
| `notes.in_notebook` (crates/domain/src/apps/notes.rs) | Plan gate only; no populated page walk currently recorded. |
| `notes.journal` (crates/domain/src/apps/notes.rs) | Plan gate only; no populated page walk currently recorded. |
| `notes.journal_by_body_title` (crates/domain/src/apps/notes.rs) | Plan gate only; no populated page walk currently recorded. |
| `notes.journal_by_title` (crates/domain/src/apps/notes.rs) | Plan gate only; no populated page walk currently recorded. |
| `notes.list` (crates/domain/src/apps/notes.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app; notes_show_more_reaches_past_five_hundred_rows is a Screens integration |
| `notes.list_by_body_title` (crates/domain/src/apps/notes.rs) | Plan gate only; no populated page walk currently recorded. |
| `notes.list_by_title` (crates/domain/src/apps/notes.rs) | Plan gate only; no populated page walk currently recorded. |
| `notes.pinned` (crates/domain/src/apps/notes.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `notes.pinned_by_body_title` (crates/domain/src/apps/notes.rs) | Plan gate only; no populated page walk currently recorded. |
| `notes.pinned_by_title` (crates/domain/src/apps/notes.rs) | Plan gate only; no populated page walk currently recorded. |
| `notes.tags_page` (crates/domain/src/apps/notes.rs) | Plan gate only; no populated page walk currently recorded. |
| `people.contact_points` (crates/domain/src/apps/people.rs) | people_child_reads_page_the_complete_contact_and_date_state; named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `people.date_reminders` (crates/domain/src/apps/people.rs) | people_child_reads_page_the_complete_contact_and_date_state |
| `people.dates` (crates/domain/src/apps/people.rs) | people_child_reads_page_the_complete_contact_and_date_state |
| `people.list` (crates/domain/src/apps/people.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `people.list_members` (crates/domain/src/apps/people.rs) | Plan gate only; no populated page walk currently recorded. |
| `people.list_recent` (crates/domain/src/apps/people.rs) | Plan gate only; no populated page walk currently recorded. |
| `people.list_starred` (crates/domain/src/apps/people.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `people.lists` (crates/domain/src/apps/people.rs) | Plan gate only; no populated page walk currently recorded. |
| `people.with_events` (crates/domain/src/apps/people.rs) | Plan gate only; no populated page walk currently recorded. |
| `people.with_notes` (crates/domain/src/apps/people.rs) | Plan gate only; no populated page walk currently recorded. |
| `photos.album_members` (crates/domain/src/apps/photos.rs) | Plan gate only; no populated page walk currently recorded. |
| `photos.by_form` (crates/domain/src/apps/photos.rs) | Plan gate only; no populated page walk currently recorded. |
| `photos.by_taken` (crates/domain/src/apps/photos.rs) | Plan gate only; no populated page walk currently recorded. |
| `photos.library` (crates/domain/src/apps/photos.rs) | Plan gate only; no populated page walk currently recorded. |
| `photos.library_grid` (crates/domain/src/apps/photos.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `photos.places` (crates/domain/src/apps/photos.rs) | Plan gate only; no populated page walk currently recorded. |
| `photos.starred` (crates/domain/src/apps/photos.rs) | Plan gate only; no populated page walk currently recorded. |
| `reminders.completed` (crates/domain/src/apps/reminders.rs) | Plan gate only; no populated page walk currently recorded. |
| `reminders.in_list` (crates/domain/src/apps/reminders.rs) | Plan gate only; no populated page walk currently recorded. |
| `reminders.inbox` (crates/domain/src/apps/reminders.rs) | named_year3_shape_walks_bounded_hot_reads_for_every_domain_app |
| `reminders.lists` (crates/domain/src/apps/reminders.rs) | Plan gate only; no populated page walk currently recorded. |
| `reminders.open_by_due` (crates/domain/src/apps/reminders.rs) | Plan gate only; no populated page walk currently recorded. |
| `reminders.open_undated` (crates/domain/src/apps/reminders.rs) | Plan gate only; no populated page walk currently recorded. |
| `reminders.starred` (crates/domain/src/apps/reminders.rs) | Plan gate only; no populated page walk currently recorded. |
| `reminders.today_due` (crates/domain/src/apps/reminders.rs) | Plan gate only; no populated page walk currently recorded. |
| `reminders.today_scheduled` (crates/domain/src/apps/reminders.rs) | Plan gate only; no populated page walk currently recorded. |

Total registered production PagedList reads: **81**. Populated walk/specific test coverage: **32**. The remaining rows have plan/authorizer coverage only and remain an explicit gap for a future all-read property harness.
