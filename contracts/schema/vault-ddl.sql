-- GENERATED — do not edit. THE SCHEMA A NEW VAULT GETS: the `sqlite_master` of
-- a file founded at the ladder head, one statement per block.
--
--   cargo run -p centraid-vault --bin export-ladder-ddl \
--     > contracts/schema/vault-ddl.sql
--
-- Ordered by type then name, for READING; the runnable ordering is
-- `contracts/migrations/001_baseline.sql`.
--
-- Source: sqlite_master (type, name, tbl_name, sql) where sql is not null.
-- `sqlite_stat*` is excluded: it is the planner's own statistics, so it says
-- how much data a file holds and nothing about its shape.
-- `crates/vault/tests/ladder_ddl.rs` founds a vault and diffs this file
-- against its live schema on every run.

-- index account_by_currency on account
CREATE UNIQUE INDEX account_by_currency ON account(currency, id);

-- index account_by_type on account
CREATE INDEX account_by_type ON account(type, id);

-- index action_key_by_at on action_key
CREATE INDEX action_key_by_at ON action_key(at);

-- index activity_by_place on activity
CREATE INDEX activity_by_place ON activity(place_id, kind, starts DESC, id DESC) WHERE place_id IS NOT NULL;

-- index activity_by_start on activity
CREATE UNIQUE INDEX activity_by_start ON activity(kind, starts, id);

-- index activity_by_type on activity
CREATE INDEX activity_by_type ON activity(type_id, kind);

-- index arrival_via_kind_by_kind on arrival_via_kind
CREATE INDEX arrival_via_kind_by_kind ON arrival_via_kind(entity_kind, via);

-- index blob_by_size on blob
CREATE UNIQUE INDEX blob_by_size ON blob(size, hash);

-- index budget_by_month on budget
CREATE INDEX budget_by_month ON budget(month, category_id, currency);

-- index contact_point_by_person on contact_point
CREATE INDEX contact_point_by_person ON contact_point(person_id, kind, normalized, id);

-- index contact_point_by_value on contact_point
CREATE INDEX contact_point_by_value ON contact_point(kind, normalized, person_id);

-- index contact_point_preferred on contact_point
CREATE UNIQUE INDEX contact_point_preferred ON contact_point(person_id, kind) WHERE preferred = 1;

-- index contact_point_unique on contact_point
CREATE UNIQUE INDEX contact_point_unique ON contact_point(person_id, kind, normalized, coalesce(label, ''));

-- index cycle_bleeding on cycle_day
CREATE INDEX cycle_bleeding ON cycle_day(ordinal) WHERE bleeding <> 'none';

-- index cycle_by_bleeding on cycle_day
CREATE INDEX cycle_by_bleeding ON cycle_day(bleeding, bleeding_domain);

-- index derivative_by_out on derivative
CREATE INDEX derivative_by_out ON derivative(out) WHERE out IS NOT NULL;

-- index derivative_by_variant on derivative
CREATE INDEX derivative_by_variant ON derivative(variant, blob);

-- index document_by_blob on document
CREATE INDEX document_by_blob ON document(blob, id);

-- index document_by_expires_on on document
CREATE INDEX document_by_expires_on ON document(expires_on, id) WHERE expires_on IS NOT NULL;

-- index document_by_media_type on document
CREATE INDEX document_by_media_type ON document(media_type, id);

-- index dose_by_status on medicine_dose
CREATE INDEX dose_by_status ON medicine_dose(status, status_domain);

-- index doses_taken on medicine_dose
CREATE INDEX doses_taken ON medicine_dose(medicine_id, day) WHERE status = 'taken';

-- index edge_label on edge
CREATE INDEX edge_label   ON edge(label_id) WHERE label_id IS NOT NULL;

-- index edge_order on edge
CREATE INDEX edge_order   ON edge(from_id, rel, position) WHERE position IS NOT NULL;

-- index edge_reverse on edge
CREATE INDEX edge_reverse ON edge(to_id, rel, from_id);

-- index entity_archived on entity
CREATE INDEX entity_archived   ON entity(kind, archived_at, id) WHERE archived_at IS NOT NULL;

-- index entity_by_arrival on entity
CREATE INDEX entity_by_arrival ON entity(arrived_via, kind) WHERE arrived_via IS NOT NULL;

-- index entity_by_created on entity
CREATE INDEX entity_by_created ON entity(kind, created_at, id);

-- index entity_by_home on entity
CREATE INDEX entity_by_home    ON entity(parent_id, kind, updated_at, id) WHERE parent_id IS NOT NULL;

-- index entity_by_title on entity
CREATE INDEX entity_by_title   ON entity(kind, deleted_at, title, id);

-- index entity_by_title_nocase on entity
CREATE INDEX entity_by_title_nocase ON entity(kind, title COLLATE NOCASE, created_at, id) WHERE deleted_at IS NULL;

-- index entity_by_trashed_by on entity
CREATE INDEX entity_by_trashed_by ON entity(trashed_by) WHERE trashed_by IS NOT NULL;

-- index entity_by_updated on entity
CREATE INDEX entity_by_updated ON entity(kind, deleted_at, updated_at, id);

-- index entity_live_kind on entity
CREATE INDEX entity_live_kind  ON entity(kind, parent_id) WHERE deleted_at IS NULL;

-- index entity_purge on entity
CREATE INDEX entity_purge      ON entity(purge_at) WHERE purge_at IS NOT NULL;

-- index entity_root_docs on entity
CREATE INDEX entity_root_docs ON entity(kind, updated_at, id)
  WHERE kind = 'document' AND deleted_at IS NULL AND parent_id IS NULL;

-- index entity_starred on entity
CREATE INDEX entity_starred    ON entity(kind, starred_at, id)  WHERE starred_at IS NOT NULL;

-- index entity_trashed on entity
CREATE INDEX entity_trashed    ON entity(deleted_at, n) WHERE deleted_at IS NOT NULL;

-- index entity_trashed_title on entity
CREATE INDEX entity_trashed_title ON entity(title COLLATE NOCASE, deleted_at DESC, n) WHERE deleted_at IS NOT NULL;

-- index event_attachment_by_event on event_attachment
CREATE INDEX event_attachment_by_event ON event_attachment(event_id, position, id);

-- index event_by_availability on event
CREATE INDEX event_by_availability ON event(availability, id);

-- index event_by_location on event
CREATE INDEX event_by_location ON event(location, lat, lon, id) WHERE lat IS NOT NULL AND location IS NOT NULL;

-- index event_by_place on event
CREATE INDEX event_by_place        ON event(place_id, starts DESC, id DESC) WHERE place_id IS NOT NULL;

-- index event_by_rule on event
CREATE INDEX event_by_rule         ON event(starts, id) WHERE rule IS NOT NULL;

-- index event_by_start on event
CREATE INDEX event_by_start        ON event(starts, id);

-- index event_by_status on event
CREATE INDEX event_by_status       ON event(status, id);

-- index event_by_zone on event
CREATE INDEX event_by_zone         ON event(zone, starts DESC) WHERE zone IS NOT NULL;

-- index event_guest_by_event on event_guest
CREATE INDEX event_guest_by_event ON event_guest(event_id, id);

-- index event_guest_by_person on event_guest
CREATE INDEX event_guest_by_person ON event_guest(person_id, event_id) WHERE person_id IS NOT NULL;

-- index event_guest_by_role on event_guest
CREATE INDEX event_guest_by_role   ON event_guest(role, id);

-- index event_guest_by_status on event_guest
CREATE INDEX event_guest_by_status ON event_guest(status, id);

-- index event_guest_one_organizer on event_guest
CREATE UNIQUE INDEX event_guest_one_organizer ON event_guest(event_id) WHERE organizer = 1;

-- index event_guest_one_per_address on event_guest
CREATE UNIQUE INDEX event_guest_one_per_address ON event_guest(event_id, address COLLATE NOCASE) WHERE address IS NOT NULL;

-- index event_guest_one_per_person on event_guest
CREATE UNIQUE INDEX event_guest_one_per_person  ON event_guest(event_id, person_id) WHERE person_id IS NOT NULL;

-- index event_long on event
CREATE INDEX event_long            ON event(starts, id) WHERE long = 1;

-- index exercise_by_muscle on workout_exercise
CREATE INDEX exercise_by_muscle ON workout_exercise(muscle_key, muscle_domain);

-- index exercise_by_name on workout_exercise
CREATE INDEX exercise_by_name ON workout_exercise(name, muscle, workout_id);

-- index field_code_items on locker_item_field
CREATE INDEX field_code_items ON locker_item_field(kind, item_id) WHERE kind = 'otp';

-- index food_by_day on food_entry
CREATE INDEX food_by_day ON food_entry(day, id);

-- index food_by_meal on food_entry
CREATE INDEX food_by_meal ON food_entry(day, meal_order, id);

-- index food_meal_code on food_entry
CREATE INDEX food_meal_code ON food_entry(meal, meal_domain);

-- index goal_entry_by_day on goal_entry
CREATE INDEX goal_entry_by_day ON goal_entry(goal_id, day, entry_id);

-- index grouping_by_color on grouping
CREATE INDEX grouping_by_color ON grouping(color) WHERE color IS NOT NULL;

-- index grouping_by_cover_photo on grouping
CREATE INDEX grouping_by_cover_photo ON grouping(cover_photo_id) WHERE cover_photo_id IS NOT NULL;

-- index grouping_by_kind on grouping
CREATE INDEX grouping_by_kind ON grouping(kind, id);

-- index grouping_collections on grouping
CREATE INDEX grouping_collections ON grouping(collection_type) WHERE collection_type IS NOT NULL;

-- index grouping_labels on grouping
CREATE INDEX grouping_labels ON grouping(label_type) WHERE label_type IS NOT NULL;

-- index home_shape_by_home on home_shape
CREATE INDEX home_shape_by_home ON home_shape(home_kind, kind);

-- index loan_by_paying_account on account
CREATE INDEX loan_by_paying_account ON account(loan_paying_id, id) WHERE loan_paying_id IS NOT NULL;

-- index locker_item_by_type on locker_item
CREATE INDEX locker_item_by_type ON locker_item(type, id);

-- index locker_item_by_used on locker_item
CREATE INDEX locker_item_by_used ON locker_item(last_used_at, id) WHERE last_used_at IS NOT NULL;

-- index locker_item_field_by_blob on locker_item_field
CREATE INDEX locker_item_field_by_blob ON locker_item_field(value_blob) WHERE value_blob IS NOT NULL;

-- index locker_item_field_by_item on locker_item_field
CREATE INDEX locker_item_field_by_item ON locker_item_field(item_id, position, id);

-- index locker_item_field_by_key on locker_item_field
CREATE INDEX locker_item_field_by_key  ON locker_item_field(key_id) WHERE key_id IS NOT NULL;

-- index locker_item_field_by_type_key on locker_item_field
CREATE INDEX locker_item_field_by_type_key ON locker_item_field(item_type, field_key);

-- index locker_item_field_claimed on locker_item_field
CREATE UNIQUE INDEX locker_item_field_claimed ON locker_item_field(value_text COLLATE NOCASE) WHERE claimed = 1;

-- index locker_item_field_single on locker_item_field
CREATE UNIQUE INDEX locker_item_field_single ON locker_item_field(item_id, field_key) WHERE single = 1;

-- index locker_item_field_urls on locker_item_field
CREATE INDEX locker_item_field_urls ON locker_item_field(kind, item_id) WHERE kind = 'url';

-- index locker_item_passkey_by_item on locker_item_passkey
CREATE INDEX locker_item_passkey_by_item ON locker_item_passkey(item_id, id);

-- index locker_item_passkey_by_key on locker_item_passkey
CREATE INDEX locker_item_passkey_by_key  ON locker_item_passkey(key_id) WHERE key_id IS NOT NULL;

-- index locker_item_passkey_by_rp on locker_item_passkey
CREATE INDEX locker_item_passkey_by_rp   ON locker_item_passkey(rp_id, item_id);

-- index locker_item_passkey_by_rp_cred on locker_item_passkey
CREATE UNIQUE INDEX locker_item_passkey_by_rp_cred ON locker_item_passkey(rp_id, credential_id) WHERE credential_id IS NOT NULL;

-- index match_by_target on mention_match
CREATE INDEX match_by_target ON mention_match(target_id, source_id, token_id);

-- index measurement_by_metric on measurement
CREATE INDEX measurement_by_metric ON measurement(metric, person_id, day);

-- index measurement_by_origin on measurement
CREATE INDEX measurement_by_origin ON measurement(origin_id) WHERE origin_id IS NOT NULL;

-- index medicine_stock on medicine_plan
CREATE INDEX medicine_stock ON medicine_plan(medicine_id, starts_on) WHERE supply IS NOT NULL;

-- index mention_by_words on mention
CREATE INDEX mention_by_words ON mention(wikilink COLLATE NOCASE, source_id) WHERE token_index IS NOT NULL;

-- index message_by_notice on message
CREATE INDEX message_by_notice  ON message(notice, thread_id)  WHERE notice  IS NOT NULL;

-- index message_by_refusal on message
CREATE INDEX message_by_refusal ON message(refusal, thread_id) WHERE refusal IS NOT NULL;

-- index message_by_version_group on message
CREATE INDEX message_by_version_group ON message(thread_id, version_group, ordinal) WHERE role = 'user';

-- index message_one_proposal_waiting on message
CREATE UNIQUE INDEX message_one_proposal_waiting ON message(thread_id) WHERE outcome = 'proposed';

-- index message_part_by_entity on message_part
CREATE INDEX message_part_by_entity ON message_part(entity_id) WHERE entity_id IS NOT NULL;

-- index message_part_by_thumb on message_part
CREATE INDEX message_part_by_thumb ON message_part(thumb) WHERE thumb IS NOT NULL;

-- index money_repeat_by_account on money_repeat
CREATE INDEX money_repeat_by_account ON money_repeat(account_id, id);

-- index money_repeat_by_destination on money_repeat
CREATE INDEX money_repeat_by_destination ON money_repeat(to_account_id, id) WHERE to_account_id IS NOT NULL;

-- index money_repeat_by_source on money_repeat
CREATE INDEX money_repeat_by_source ON money_repeat(source_id) WHERE source_id IS NOT NULL;

-- index money_repeat_day_by_auto on money_repeat_day
CREATE INDEX money_repeat_day_by_auto ON money_repeat_day(repeat_id, day) WHERE decision = 'auto';

-- index money_repeat_day_by_decision on money_repeat_day
CREATE INDEX money_repeat_day_by_decision ON money_repeat_day(decision, decision_domain);

-- index money_repeat_day_by_revision on money_repeat_day
CREATE INDEX money_repeat_day_by_revision ON money_repeat_day(repeat_id, revision, day);

-- index money_repeat_terms_by_category on money_repeat_term
CREATE INDEX money_repeat_terms_by_category ON money_repeat_term(category_id) WHERE category_id IS NOT NULL;

-- index money_repeat_terms_by_mode on money_repeat_term
CREATE INDEX money_repeat_terms_by_mode ON money_repeat_term(mode, mode_domain);

-- index money_repeat_terms_by_revision on money_repeat_term
CREATE INDEX money_repeat_terms_by_revision ON money_repeat_term(repeat_id, revision);

-- index money_repeat_terms_by_window on money_repeat_term
CREATE INDEX money_repeat_terms_by_window ON money_repeat_term(effective_on || ':' || revision, repeat_id);

-- index note_asset_by_blob on note_asset
CREATE INDEX note_asset_by_blob ON note_asset(blob);

-- index note_asset_by_note on note_asset
CREATE INDEX note_asset_by_note ON note_asset(note_id, position, id);

-- index note_by_format on note
CREATE INDEX note_by_format ON note(format, id);

-- index note_by_import_key on note
CREATE UNIQUE INDEX note_by_import_key ON note(import_key) WHERE import_key IS NOT NULL;

-- index note_by_journal on note
CREATE INDEX note_by_journal    ON note(journal_on, id) WHERE journal_on IS NOT NULL;

-- index note_by_sort_title on note
CREATE INDEX note_by_sort_title ON note(sort_title COLLATE NOCASE, id);

-- index occurrence_by_moved on occurrence
CREATE INDEX occurrence_by_moved ON occurrence(starts, series_id, original_start) WHERE starts IS NOT NULL;

-- index occurrence_by_place on occurrence
CREATE INDEX occurrence_by_place ON occurrence(place_id) WHERE place_id IS NOT NULL;

-- index origin_one_per_home on origin
CREATE UNIQUE INDEX origin_one_per_home ON origin(fills) WHERE fills IS NOT NULL;

-- index origin_system_by_fills on origin_system
CREATE INDEX origin_system_by_fills ON origin_system(fills_kind) WHERE fills_kind IS NOT NULL;

-- index period_days on cycle_day
CREATE INDEX period_days ON cycle_day(day) WHERE bleeding <> 'none';

-- index person_by_avatar on person
CREATE INDEX person_by_avatar ON person(avatar) WHERE avatar IS NOT NULL;

-- index person_by_cadence on person
CREATE INDEX person_by_cadence ON person(cadence_days, id) WHERE cadence_days IS NOT NULL;

-- index person_by_form on person
CREATE INDEX person_by_form ON person(form, id);

-- index person_date_by_day on person_date
CREATE INDEX person_date_by_day ON person_date(substr(date, -5), person_id);

-- index person_date_by_kind on person_date
CREATE INDEX person_date_by_kind ON person_date(kind, person_id);

-- index person_date_by_person on person_date
CREATE INDEX person_date_by_person ON person_date(person_id, position, id);

-- index person_org_by_person on person_org
CREATE INDEX person_org_by_person ON person_org(person_id, position, id);

-- index photo_by_blob on photo
CREATE INDEX photo_by_blob        ON photo(blob);

-- index photo_by_burst on photo
CREATE INDEX photo_by_burst       ON photo(burst, effective_at, id) WHERE burst IS NOT NULL;

-- index photo_by_companion on photo
CREATE INDEX photo_by_companion   ON photo(companion_blob) WHERE companion_blob IS NOT NULL;

-- index photo_by_edited_from on photo
CREATE INDEX photo_by_edited_from ON photo(edited_from) WHERE edited_from IS NOT NULL;

-- index photo_by_effective on photo
CREATE INDEX photo_by_effective   ON photo(effective_at, id);

-- index photo_by_form on photo
CREATE INDEX photo_by_form        ON photo(form, effective_at, id);

-- index photo_by_motion on photo
CREATE INDEX photo_by_motion      ON photo(motion_blob) WHERE motion_blob IS NOT NULL;

-- index photo_by_place on photo
CREATE INDEX photo_by_place       ON photo(place_id, effective_at DESC, id DESC) WHERE place_id IS NOT NULL;

-- index photo_by_taken_dims on photo
CREATE INDEX photo_by_taken_dims  ON photo(taken_at, width, height) WHERE taken_at IS NOT NULL AND width IS NOT NULL AND height IS NOT NULL;

-- index reading_by_metric on reading
CREATE INDEX reading_by_metric ON reading(metric, person_id, at, id);

-- index reading_by_person on reading
CREATE INDEX reading_by_person ON reading(person_id, metric, at, id);

-- index reminder_by_cadence on reminder
CREATE INDEX reminder_by_cadence ON reminder(entity_id) WHERE cadence_from IS NOT NULL;

-- index reminder_by_date on reminder
CREATE INDEX reminder_by_date  ON reminder(date_id)  WHERE date_id  IS NOT NULL;

-- index reminder_by_field on reminder
CREATE INDEX reminder_by_field ON reminder(field_id) WHERE field_id IS NOT NULL;

-- index reminder_by_kind on reminder
CREATE INDEX reminder_by_kind ON reminder(entity_kind, entity_id);

-- index reminder_key on reminder
CREATE UNIQUE INDEX reminder_key ON reminder(entity_id, ifnull(date_id, x''), ifnull(field_id, x''), offset_min);

-- index revision_blob_by_blob on revision_blob
CREATE INDEX revision_blob_by_blob ON revision_blob(blob);

-- index revision_by_origin on revision
CREATE INDEX revision_by_origin ON revision(origin_id) WHERE origin_id IS NOT NULL;

-- index rule_by_account on rule
CREATE INDEX rule_by_account    ON rule(account_id) WHERE account_id IS NOT NULL;

-- index rule_by_category on rule
CREATE INDEX rule_by_category   ON rule(category_id) WHERE category_id IS NOT NULL;

-- index rule_by_created on rule
CREATE INDEX rule_by_created    ON rule(created_at, id);

-- index rule_by_match_mode on rule
CREATE INDEX rule_by_match_mode ON rule(match_mode, id);

-- index rule_by_scope on rule
CREATE INDEX rule_by_scope      ON rule(scope, id);

-- index source_by_entity on source
CREATE INDEX source_by_entity ON source(entity_id) WHERE entity_id IS NOT NULL;

-- index source_by_seen on source
CREATE INDEX source_by_seen ON source(system, seen_at, id);

-- index source_fingerprint_by_fp on source_fingerprint
CREATE INDEX source_fingerprint_by_fp ON source_fingerprint(fingerprint, origin_id, device_id, source_id)
  WHERE device_id IS NOT NULL;

-- index source_gone on source
CREATE INDEX source_gone ON source(gone_at, id) WHERE gone_at IS NOT NULL;

-- index source_key on source
CREATE UNIQUE INDEX source_key    ON source(origin_id, external_id, ifnull(device_id, ''));

-- index source_shape_by_kind on source_shape
CREATE INDEX source_shape_by_kind ON source_shape(entity_kind, system);

-- index split_by_txn_category on txn_split
CREATE INDEX split_by_txn_category ON txn_split(txn_id, category_id);

-- index task_by_anchor on task
CREATE INDEX task_by_anchor    ON task(anchor, id);

-- index task_by_done on task
CREATE INDEX task_by_done      ON task(status, done_at, id);

-- index task_by_due on task
CREATE INDEX task_by_due       ON task(status, due, id);

-- index task_by_location on task
CREATE INDEX task_by_location  ON task(location_name, location_lat, location_lon, id, status)
  WHERE location_lat IS NOT NULL AND location_name IS NOT NULL;

-- index task_by_scheduled on task
CREATE INDEX task_by_scheduled ON task(scheduled_on, id) WHERE scheduled_on IS NOT NULL;

-- index task_by_section on task
CREATE INDEX task_by_section   ON task(section_id, position, id) WHERE section_id IS NOT NULL;

-- index task_by_series on task
CREATE INDEX task_by_series    ON task(series_id, due, id) WHERE series_id IS NOT NULL;

-- index task_filter_by_due on task_filter
CREATE INDEX task_filter_by_due ON task_filter(due);

-- index task_filter_by_sort on task_filter
CREATE INDEX task_filter_by_sort ON task_filter(sort);

-- index task_filter_pick_by_pick on task_filter_pick
CREATE INDEX task_filter_pick_by_pick ON task_filter_pick(pick_id, pick_kind);

-- index task_open_by_date on task
CREATE INDEX task_open_by_date ON task(due_order, id) WHERE status = 'open';

-- index task_open_by_priority on task
CREATE INDEX task_open_by_priority ON task(priority_order, due_order, id) WHERE status = 'open';

-- index task_open_rules on task
CREATE INDEX task_open_rules ON task(due, id)
  WHERE status = 'open' AND rule IS NOT NULL AND due IS NOT NULL;

-- index task_rings_at_a_place on task
CREATE INDEX task_rings_at_a_place ON task(due IS NULL, due, id DESC)
  WHERE status = 'open' AND location_proximity IS NOT NULL;

-- index task_section_by_list on task_section
CREATE INDEX task_section_by_list ON task_section(list_id, position, id);

-- index transfer_by_inflow on transfer
CREATE INDEX transfer_by_inflow ON transfer(inflow_id);

-- index txn_by_account_day on txn
CREATE INDEX txn_by_account_day  ON txn(account_id, posted_on, id);

-- index txn_by_day on txn
CREATE UNIQUE INDEX txn_by_day          ON txn(posted_on, id);

-- index txn_by_status on txn
CREATE INDEX txn_by_status       ON txn(status, id);

-- index txn_hand_by_account on txn
CREATE INDEX txn_hand_by_account ON txn(account_id, posted_on, id) WHERE entered = 'hand';

-- index txn_match_dismissal_by_statement on txn_match_dismissal
CREATE INDEX txn_match_dismissal_by_statement ON txn_match_dismissal(statement_id, hand_id);

-- index txn_split_by_category on txn_split
CREATE INDEX txn_split_by_category ON txn_split(category_id, txn_id);

-- index water_by_day on reading
CREATE INDEX water_by_day ON reading(person_id, water_day, at, id) WHERE metric = 'water_ml';

-- index water_by_size on reading
CREATE INDEX water_by_size ON reading(person_id, context, at, id) WHERE metric = 'water_ml';

-- index widget_by_layout on widget
CREATE INDEX widget_by_layout ON widget(layout);

-- index widget_by_size on widget
CREATE INDEX widget_by_size ON widget(size);

-- index workout_running on activity
CREATE INDEX workout_running ON activity(kind, starts DESC, id DESC) WHERE ends IS NULL;

-- table account on account
CREATE TABLE account (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind          TEXT GENERATED ALWAYS AS ('account') VIRTUAL,
  type          TEXT NOT NULL,
  type_domain   TEXT GENERATED ALWAYS AS (CASE WHEN loan_first_minor IS NULL THEN 'account_type' ELSE 'loan_type' END) VIRTUAL,
  currency      TEXT NOT NULL CHECK (length(currency) = 3 AND currency GLOB '[A-Z][A-Z][A-Z]'),
  -- Where the account stood on `opening_on`, SIGNED (a card owes: negative). The balance on any day is
  -- this plus the posted lines AFTER `opening_on`, derived at read time.
  opening_minor INTEGER NOT NULL DEFAULT 0,
  opening_on    TEXT CHECK (date(opening_on) IS opening_on),
  on_budget     INTEGER NOT NULL DEFAULT 1 CHECK (on_budget IN (0,1)),
  loan_first_minor INTEGER,
  loan_rate_bps INTEGER,
  loan_payment_minor INTEGER,
  loan_payment_day INTEGER,
  loan_paying_id BLOB REFERENCES account(id) ON DELETE SET NULL CHECK (loan_paying_id IS NULL OR length(loan_paying_id) = 16),
  CHECK (loan_paying_id IS NULL OR loan_paying_id <> id),
  CHECK ((loan_first_minor IS NULL AND loan_rate_bps IS NULL AND loan_payment_minor IS NULL
           AND loan_payment_day IS NULL AND loan_paying_id IS NULL)
      OR (coalesce(loan_first_minor,0) > 0 AND coalesce(loan_rate_bps,-1) >= 0
          AND coalesce(loan_payment_minor,0) > 0 AND coalesce(loan_payment_day,0) BETWEEN 1 AND 31)),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  -- An opening balance that is not nothing is as of a day: without it no one can say which lines it already holds.
  CHECK (opening_minor = 0 OR opening_on IS NOT NULL),
  FOREIGN KEY (type, type_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;

-- table action_key on action_key
CREATE TABLE action_key (
  key   TEXT PRIMARY KEY,
  asked TEXT NOT NULL,
  at    INTEGER NOT NULL CHECK (at >= 0)
) STRICT, WITHOUT ROWID;

-- table activity on activity
CREATE TABLE activity (
  id               BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind             TEXT NOT NULL,
  type_id          BLOB NOT NULL CHECK (length(type_id) = 16),
  type_kind        TEXT GENERATED ALWAYS AS (kind || '_kind') VIRTUAL,
  is_exercise      INTEGER NOT NULL DEFAULT 0 CHECK (is_exercise IN (0, 1)),
  activity_domain  TEXT GENERATED ALWAYS AS (
    CASE WHEN is_exercise = 1 THEN 'exercise_kind' ELSE 'activity_kind' END
  ) VIRTUAL,
  starts           INTEGER NOT NULL,
  ends             INTEGER CHECK (ends IS NULL OR ends >= starts),
  offset_min       INTEGER CHECK (offset_min IS NULL OR offset_min BETWEEN -1080 AND 1080),
  place_id         BLOB REFERENCES place(id) ON DELETE NO ACTION CHECK (place_id IS NULL OR length(place_id) = 16),
  recorded_by TEXT,
  moving_s         INTEGER CHECK (moving_s IS NULL OR moving_s > 0),
  distance_m       REAL CHECK (distance_m IS NULL OR distance_m >= 0),
  energy_kcal      REAL CHECK (energy_kcal IS NULL OR energy_kcal >= 0),
  heart_bpm        INTEGER CHECK (heart_bpm IS NULL OR heart_bpm > 0),
  climb_m          REAL CHECK (climb_m IS NULL OR climb_m >= 0),
  notes       TEXT,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  CHECK (is_exercise = 1 OR (recorded_by IS NULL AND moving_s IS NULL AND distance_m IS NULL
                             AND energy_kcal IS NULL AND heart_bpm IS NULL AND climb_m IS NULL)),
  FOREIGN KEY (kind, activity_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (type_id, type_kind) REFERENCES entity(id, kind) ON DELETE NO ACTION
) STRICT;

-- table arrival_via_kind on arrival_via_kind
CREATE TABLE arrival_via_kind (
  via         TEXT NOT NULL,
  via_domain  TEXT GENERATED ALWAYS AS ('arrival_via') VIRTUAL,
  entity_kind TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  PRIMARY KEY (via, entity_kind),
  FOREIGN KEY (via, via_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT, WITHOUT ROWID;

-- table birthday_alert on birthday_alert
CREATE TABLE birthday_alert (
  id          INTEGER PRIMARY KEY CHECK (id = 1),
  is_on       INTEGER NOT NULL CHECK (is_on IN (0,1)),
  minute      INTEGER NOT NULL CHECK (minute BETWEEN 0 AND 1439),
  before_days INTEGER CHECK (before_days IN (1,3,7,14))
) STRICT, WITHOUT ROWID;

-- table birthday_alert_off on birthday_alert_off
CREATE TABLE birthday_alert_off (
  person_id BLOB PRIMARY KEY REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16)
) STRICT, WITHOUT ROWID;

-- table birthday_snooze on birthday_snooze
CREATE TABLE birthday_snooze (
  person_id BLOB PRIMARY KEY REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16),
  until     INTEGER NOT NULL CHECK (until >= 0)
) STRICT, WITHOUT ROWID;

-- table blob on blob
CREATE TABLE blob (
  hash BLOB PRIMARY KEY CHECK (length(hash) = 32),
  size INTEGER NOT NULL CHECK (size >= 0)
) STRICT, WITHOUT ROWID;

-- table budget on budget
CREATE TABLE budget (
  category_id   BLOB NOT NULL CHECK (length(category_id) = 16),
  category_kind TEXT GENERATED ALWAYS AS ('category') VIRTUAL,
  month         TEXT NOT NULL CHECK (date(month || '-01') IS month || '-01'),
  currency      TEXT NOT NULL DEFAULT 'USD' CHECK (length(currency) = 3 AND currency GLOB '[A-Z][A-Z][A-Z]'),
  amount_minor  INTEGER NOT NULL CHECK (amount_minor >= 0),
  carry         INTEGER NOT NULL DEFAULT 0 CHECK (carry IN (0,1)),
  PRIMARY KEY (category_id, month, currency),
  FOREIGN KEY (category_id, category_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- table calendar_alert on calendar_alert
CREATE TABLE calendar_alert (
  calendar_id   BLOB PRIMARY KEY CHECK (length(calendar_id) = 16),
  calendar_kind TEXT GENERATED ALWAYS AS ('calendar') VIRTUAL,
  offset_min    INTEGER,
  FOREIGN KEY (calendar_id, calendar_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- table checkpoint on checkpoint
CREATE TABLE checkpoint (
  account_id    BLOB NOT NULL REFERENCES account(id) ON DELETE CASCADE CHECK (length(account_id) = 16),
  day           TEXT NOT NULL CHECK (date(day) IS day),
  balance_minor INTEGER NOT NULL,
  PRIMARY KEY (account_id, day)
) STRICT, WITHOUT ROWID;

-- table concept_kind on concept_kind
CREATE TABLE concept_kind (
  code        TEXT PRIMARY KEY REFERENCES entity_kind(code) ON DELETE NO ACTION
) STRICT, WITHOUT ROWID;

-- table contact_point on contact_point
CREATE TABLE contact_point (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  person_id  BLOB NOT NULL REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16),
  kind       TEXT NOT NULL,
  kind_domain TEXT GENERATED ALWAYS AS ('contact_point_kind') VIRTUAL,
  value      TEXT NOT NULL CHECK (length(trim(value)) > 0),
  normalized TEXT NOT NULL,
  label      TEXT,
  preferred  INTEGER NOT NULL DEFAULT 0 CHECK (preferred IN (0,1)),
  position   REAL NOT NULL,
  FOREIGN KEY (kind, kind_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;

-- table creation_place on creation_place
CREATE TABLE creation_place (
  entity_id    BLOB PRIMARY KEY CHECK (length(entity_id) = 16),
  entity_kind  TEXT NOT NULL,
  lat_e2       INTEGER NOT NULL CHECK (lat_e2 BETWEEN -9000 AND 9000),
  lon_e2       INTEGER NOT NULL CHECK (lon_e2 BETWEEN -18000 AND 18000),
  FOREIGN KEY (entity_id, entity_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- table cycle_day on cycle_day
CREATE TABLE cycle_day (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind       TEXT GENERATED ALWAYS AS ('cycle_day') VIRTUAL,
  day        TEXT NOT NULL UNIQUE CHECK (date(day) IS day),
  ordinal    INTEGER GENERATED ALWAYS AS (CAST(strftime('%s',day) AS INTEGER) / 86400) VIRTUAL,
  bleeding   TEXT NOT NULL,
  bleeding_domain TEXT GENERATED ALWAYS AS ('cycle_bleeding') VIRTUAL,
  feelings   TEXT NOT NULL CHECK (json_valid(feelings) AND json_type(feelings) = 'array' AND json_array_length(feelings) <= 8),
  note       TEXT CHECK (note IS NULL OR length(note) <= 4096),
  FOREIGN KEY (bleeding, bleeding_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- table derivative on derivative
CREATE TABLE derivative (
  blob       BLOB NOT NULL REFERENCES blob(hash) ON DELETE CASCADE CHECK (length(blob) = 32),
  variant    TEXT NOT NULL,
  out        BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (out IS NULL OR length(out) = 32),
  media_type TEXT,
  text       TEXT,
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  has_out    INTEGER GENERATED ALWAYS AS (out IS NOT NULL) VIRTUAL,
  PRIMARY KEY (blob, variant),
  FOREIGN KEY (variant, has_out) REFERENCES derivative_variant(code, has_out) ON DELETE NO ACTION,
  CHECK ((out IS NULL) = (media_type IS NULL)),
  CHECK ((out IS NULL) = (text IS NOT NULL))
) STRICT;

-- table derivative_variant on derivative_variant
CREATE TABLE derivative_variant (
  code    TEXT PRIMARY KEY CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z]*'),
  has_out INTEGER NOT NULL CHECK (has_out IN (0,1)),
  UNIQUE (code, has_out)
) STRICT, WITHOUT ROWID;

-- table document on document
CREATE TABLE document (
  id             BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind           TEXT GENERATED ALWAYS AS ('document') VIRTUAL,
  blob           BLOB NOT NULL REFERENCES blob(hash) ON DELETE NO ACTION CHECK (length(blob) = 32),
  media_type      TEXT NOT NULL CHECK (length(trim(media_type)) > 0),
  original_name   TEXT,
  file_created_at INTEGER CHECK (file_created_at IS NULL OR file_created_at >= 0),
  expires_on      TEXT CHECK (expires_on IS NULL OR date(expires_on) IS expires_on),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- table edge on edge
CREATE TABLE edge (
  from_id     BLOB NOT NULL REFERENCES entity(id) ON DELETE CASCADE CHECK (length(from_id) = 16),
  rel         TEXT NOT NULL,
  to_id       BLOB NOT NULL REFERENCES entity(id) ON DELETE CASCADE CHECK (length(to_id) = 16),
  label_key   BLOB NOT NULL DEFAULT x'' CHECK (length(label_key) IN (0, 16)),
  label_id    BLOB GENERATED ALWAYS AS (nullif(label_key, x'')) VIRTUAL REFERENCES entity(id) ON DELETE CASCADE,
  from_filing INTEGER NOT NULL DEFAULT 0 CHECK (from_filing = 0 OR (from_filing = 1 AND rel = 'attached')),
  from_text   INTEGER NOT NULL DEFAULT 0 CHECK (from_text = 0 OR (from_text = 1 AND rel = 'tagged')),
  position    REAL,
  anchor      TEXT CHECK (anchor IS NULL OR (json_valid(anchor) AND json_type(anchor) IS 'object' AND json_type(anchor, '$.v') IS 'integer' AND coalesce(json_extract(anchor, '$.v'), 0) >= 1)),
  created_at  INTEGER NOT NULL CHECK (created_at >= 0),
  PRIMARY KEY (from_id, rel, to_id, label_key),
  CHECK (from_id <> to_id)
) STRICT, WITHOUT ROWID;

-- table edge_shape on edge_shape
CREATE TABLE edge_shape (
  rel        TEXT NOT NULL CHECK (rel GLOB '[a-z]*' AND rel NOT GLOB '*[^a-z_]*'),
  from_kind  TEXT NOT NULL,
  to_kind    TEXT NOT NULL,
  label_kind TEXT,
  ordered    INTEGER NOT NULL DEFAULT 0 CHECK (ordered IN (0,1)),
  anchored   INTEGER NOT NULL DEFAULT 0 CHECK (anchored IN (0,1)),
  PRIMARY KEY (rel, from_kind, to_kind)
) STRICT, WITHOUT ROWID;

-- table entity on entity
CREATE TABLE entity (
  -- A18: AUTOINCREMENT, so a row number is never reused. Both search indexes (a separate file, A15)
  -- and the spatial index use it as their row id; a reused number would show a purged item's words
  -- under a new item.
  n          INTEGER PRIMARY KEY AUTOINCREMENT,
  id         BLOB NOT NULL UNIQUE CHECK (length(id) = 16),
  kind       TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  title      TEXT NOT NULL,
  -- ONE home column for every kind; `home_shape` says which kind may sit in which and `parent_kind` is the
  -- home's kind. A holder trashes what it holds. A photo or document captured inside an item takes it as its home.
  parent_id   BLOB CHECK (parent_id IS NULL OR length(parent_id) = 16),
  parent_kind TEXT,
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
  -- Monotonic concurrency version bumped on every committed mutation (including folded autosaves,
  -- child edits, and undo) so stale editors never overwrite newer work.
  edit_version INTEGER NOT NULL DEFAULT 0 CHECK (edit_version >= 0),
  deleted_at INTEGER CHECK (deleted_at IS NULL OR deleted_at >= 0),
  purge_at   INTEGER CHECK (purge_at IS NULL OR purge_at >= 0),
  -- A13: the holder whose trash took this row with it; NULL when it was trashed on its own. A restore
  -- of the holder brings back exactly the rows naming it, and no timestamp is compared.
  trashed_by BLOB REFERENCES entity(id) ON DELETE SET NULL CHECK (trashed_by IS NULL OR length(trashed_by) = 16),
  starred_at  INTEGER CHECK (starred_at IS NULL OR starred_at >= 0),
  archived_at INTEGER CHECK (archived_at IS NULL OR archived_at >= 0),
  arrived_via   TEXT,
  arrived_label TEXT CHECK (arrived_label IS NULL OR length(trim(arrived_label)) > 0),
  CHECK (parent_id IS NULL OR parent_id <> id),
  CHECK ((parent_id IS NULL) = (parent_kind IS NULL)),
  CHECK ((deleted_at IS NULL) = (purge_at IS NULL)),
  CHECK (trashed_by IS NULL OR deleted_at IS NOT NULL),
  CHECK (trashed_by IS NULL OR trashed_by <> id),
  CHECK ((arrived_via IS NULL) = (arrived_label IS NULL)),
  UNIQUE (id, kind),
  FOREIGN KEY (arrived_via, kind) REFERENCES arrival_via_kind(via, entity_kind) ON DELETE NO ACTION,
  FOREIGN KEY (parent_id, parent_kind) REFERENCES entity(id, kind) ON DELETE NO ACTION,
  FOREIGN KEY (kind, parent_kind) REFERENCES home_shape(kind, home_kind) ON DELETE NO ACTION
) STRICT;

-- table entity_kind on entity_kind
CREATE TABLE entity_kind (
  code         TEXT PRIMARY KEY CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z_]*'),
  linkable     INTEGER NOT NULL CHECK (linkable IN (0,1)),
  may_be_top   INTEGER NOT NULL CHECK (may_be_top IN (0,1)),
  may_be_named INTEGER NOT NULL CHECK (may_be_named IN (0,1)),
  may_be_unnamed INTEGER NOT NULL CHECK (may_be_unnamed IN (0,1))
) STRICT, WITHOUT ROWID;

-- table event on event
CREATE TABLE event (
  id                  BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind                TEXT GENERATED ALWAYS AS ('event') VIRTUAL,
  starts              TEXT NOT NULL,
  ends                TEXT,
  timing              TEXT NOT NULL CHECK (timing IN ('zoned','floating','all-day')),
  zone                TEXT CHECK (zone IS NULL OR length(trim(zone)) > 0),
  rule                TEXT,
  rule_supported      INTEGER NOT NULL DEFAULT 1 CHECK (rule_supported IN (0,1)),
  status              TEXT NOT NULL DEFAULT 'confirmed',
  status_domain       TEXT GENERATED ALWAYS AS ('event_status') VIRTUAL,
  availability        TEXT NOT NULL DEFAULT 'busy',
  availability_domain TEXT GENERATED ALWAYS AS ('event_availability') VIRTUAL,
  busy                INTEGER GENERATED ALWAYS AS (CASE WHEN availability = 'free' THEN 0 ELSE 1 END) VIRTUAL,
  location            TEXT CHECK (location IS NULL OR length(trim(location)) > 0),
  lat                 REAL CHECK (lat IS NULL OR lat BETWEEN -90 AND 90),
  lon                 REAL CHECK (lon IS NULL OR lon BETWEEN -180 AND 180),
  place_id            BLOB REFERENCES place(id) ON DELETE NO ACTION CHECK (place_id IS NULL OR length(place_id) = 16),
  url                 TEXT,
  conference_url      TEXT CHECK (conference_url IS NULL OR length(trim(conference_url)) > 0),
  travel_min          INTEGER CHECK (travel_min IS NULL OR travel_min >= 0),
  description         TEXT,
  -- 1 when the event runs past a week (any of the three timings parses in `date()`); a calendar read
  -- looks for a long event on its own index and for a short one only a week back, so a day, a week or
  -- a month is a bounded walk however long a trip or a semester runs. Plain date arithmetic, no clock.
  long                INTEGER GENERATED ALWAYS AS (CASE WHEN ends IS NOT NULL AND date(ends) > date(starts, '+7 days') THEN 1 END) VIRTUAL,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (status, status_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (availability, availability_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  CHECK ((timing = 'zoned') = (zone IS NOT NULL)),
  CHECK ((lat IS NULL) = (lon IS NULL)),
  CHECK (ends IS NULL OR ends >= starts),
  CHECK (CASE timing WHEN 'zoned' THEN strftime('%Y-%m-%dT%H:%M:%fZ', starts) IS starts WHEN 'floating' THEN strftime('%Y-%m-%dT%H:%M', starts) IS starts ELSE date(starts) IS starts END),
  CHECK (ends IS NULL OR CASE timing WHEN 'zoned' THEN strftime('%Y-%m-%dT%H:%M:%fZ', ends) IS ends WHEN 'floating' THEN strftime('%Y-%m-%dT%H:%M', ends) IS ends ELSE date(ends) IS ends END)
) STRICT;

-- table event_alert on event_alert
CREATE TABLE event_alert (
  all_day    INTEGER PRIMARY KEY CHECK (all_day IN (0,1)),
  offset_min INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- table event_attachment on event_attachment
CREATE TABLE event_attachment (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  event_id   BLOB NOT NULL REFERENCES event(id) ON DELETE CASCADE CHECK (length(event_id) = 16),
  url        TEXT NOT NULL CHECK (length(trim(url)) > 0),
  title      TEXT CHECK (title IS NULL OR length(trim(title)) > 0),
  media_type TEXT CHECK (media_type IS NULL OR length(trim(media_type)) > 0),
  position   REAL NOT NULL DEFAULT 0
) STRICT;

-- table event_guest on event_guest
CREATE TABLE event_guest (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  event_id      BLOB NOT NULL REFERENCES event(id) ON DELETE CASCADE CHECK (length(event_id) = 16),
  address       TEXT CHECK (address IS NULL OR length(trim(address)) > 0),
  person_id     BLOB REFERENCES person(id) ON DELETE SET NULL CHECK (person_id IS NULL OR length(person_id) = 16),
  name          TEXT CHECK (name IS NULL OR length(trim(name)) > 0),
  role          TEXT NOT NULL DEFAULT 'required',
  role_domain   TEXT GENERATED ALWAYS AS ('event_guest_role') VIRTUAL,
  status        TEXT NOT NULL DEFAULT 'needs-action',
  status_domain TEXT GENERATED ALWAYS AS ('event_guest_status') VIRTUAL,
  organizer     INTEGER NOT NULL DEFAULT 0 CHECK (organizer IN (0,1)),
  FOREIGN KEY (role, role_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (status, status_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  CHECK (address IS NOT NULL OR person_id IS NOT NULL)
) STRICT;

-- table food_entry on food_entry
CREATE TABLE food_entry (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind       TEXT GENERATED ALWAYS AS ('food_entry') VIRTUAL,
  day        TEXT NOT NULL CHECK (date(day) IS day),
  meal       TEXT NOT NULL,
  meal_domain TEXT GENERATED ALWAYS AS ('meal') VIRTUAL,
  meal_order INTEGER GENERATED ALWAYS AS (CASE meal WHEN 'breakfast' THEN 1 WHEN 'lunch' THEN 2 WHEN 'dinner' THEN 3 ELSE 4 END) VIRTUAL,
  amount     TEXT CHECK (amount IS NULL OR length(trim(amount)) BETWEEN 1 AND 200),
  kcal       REAL CHECK (kcal BETWEEN 0 AND 1000000),
  protein_g  REAL CHECK (protein_g BETWEEN 0 AND 1000000),
  carbs_g    REAL CHECK (carbs_g BETWEEN 0 AND 1000000),
  fat_g      REAL CHECK (fat_g BETWEEN 0 AND 1000000),
  FOREIGN KEY (meal, meal_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- table goal on goal
CREATE TABLE goal (
  id             BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind           TEXT GENERATED ALWAYS AS ('goal') VIRTUAL,
  target_minor   INTEGER NOT NULL CHECK (target_minor > 0),
  by_day         TEXT CHECK (date(by_day) IS by_day),
  starting_minor INTEGER NOT NULL CHECK (starting_minor >= 0),
  monthly_minor  INTEGER CHECK (monthly_minor > 0),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- table goal_entry on goal_entry
CREATE TABLE goal_entry (
  goal_id       BLOB NOT NULL REFERENCES goal(id) ON DELETE CASCADE,
  entry_id      BLOB NOT NULL CHECK (length(entry_id) = 16),
  day           TEXT NOT NULL CHECK (date(day) IS day),
  amount_minor  INTEGER NOT NULL CHECK (amount_minor <> 0),
  PRIMARY KEY (goal_id, entry_id)
) STRICT;

-- table grouping on grouping
CREATE TABLE grouping (
  id               BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind             TEXT NOT NULL,
  is_label         INTEGER NOT NULL DEFAULT 0 CHECK (is_label IN (0, 1)),
  key            TEXT,
  color          TEXT,
  icon             TEXT CHECK (icon IS NULL OR length(trim(icon)) > 0),
  cover_photo_id   BLOB REFERENCES photo(id) ON DELETE SET NULL CHECK (cover_photo_id IS NULL OR length(cover_photo_id) = 16),
  position         REAL NOT NULL DEFAULT 0,
  label_type       TEXT GENERATED ALWAYS AS (CASE WHEN is_label = 1 THEN kind END) VIRTUAL,
  collection_type  TEXT GENERATED ALWAYS AS (CASE WHEN is_label = 0 THEN kind END) VIRTUAL,
  kind_domain      TEXT GENERATED ALWAYS AS ('container_kind') VIRTUAL,
  color_domain     TEXT GENERATED ALWAYS AS ('palette') VIRTUAL,
  UNIQUE (kind, key),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (label_type) REFERENCES concept_kind(code) ON DELETE NO ACTION,
  FOREIGN KEY (collection_type, kind_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (color, color_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  CHECK ((key IS NOT NULL) = is_label),
  CHECK (is_label = 0 OR (color IS NULL AND icon IS NULL AND position = 0 AND cover_photo_id IS NULL)),
  CHECK (cover_photo_id IS NULL OR kind = 'album')
) STRICT;

-- table health_metric on health_metric
CREATE TABLE health_metric (
  code       TEXT PRIMARY KEY CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z_0-9]*'),
  cadence    TEXT NOT NULL CHECK (cadence IN ('total','reading')),
  has_value2 INTEGER NOT NULL CHECK (has_value2 IN (0,1)),
  unit       TEXT NOT NULL CHECK (length(trim(unit)) > 0),
  min_value  REAL,
  max_value  REAL,
  CHECK (cadence = 'reading' OR has_value2 = 0),
  CHECK (min_value IS NULL OR max_value IS NULL OR min_value <= max_value),
  UNIQUE (code, cadence),
  UNIQUE (code, cadence, has_value2)
) STRICT, WITHOUT ROWID;

-- table home_shape on home_shape
CREATE TABLE home_shape (
  kind      TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  home_kind TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  -- 1: a row in this home is one level deep; it holds no row that sits in such a home itself.
  shallow   INTEGER NOT NULL DEFAULT 0 CHECK (shallow IN (0,1)),
  PRIMARY KEY (kind, home_kind)
) STRICT, WITHOUT ROWID;

-- table loan_payment on loan_payment
CREATE TABLE loan_payment (
  loan_id BLOB NOT NULL REFERENCES account(id) ON DELETE CASCADE CHECK (length(loan_id) = 16),
  month TEXT NOT NULL CHECK (length(month) = 7 AND date(month || '-01') IS month || '-01'),
  outflow_id BLOB NOT NULL UNIQUE REFERENCES txn(id) ON DELETE CASCADE CHECK (length(outflow_id) = 16),
  inflow_id BLOB NOT NULL UNIQUE REFERENCES txn(id) ON DELETE CASCADE CHECK (length(inflow_id) = 16),
  interest_id BLOB NOT NULL UNIQUE REFERENCES txn(id) ON DELETE CASCADE CHECK (length(interest_id) = 16),
  created_here INTEGER NOT NULL CHECK (created_here IN (0, 1)),
  PRIMARY KEY (loan_id, month),
  CHECK (outflow_id <> inflow_id AND interest_id NOT IN (outflow_id, inflow_id))
) STRICT, WITHOUT ROWID;

-- table locker_builtin_field on locker_builtin_field
CREATE TABLE locker_builtin_field (
  item_type        TEXT NOT NULL,
  item_type_domain TEXT GENERATED ALWAYS AS ('locker_type') VIRTUAL,
  field_key        TEXT NOT NULL CHECK (length(field_key) > 0),
  kind             TEXT NOT NULL CHECK (kind IN ('text','sealed','url','date','otp','file')),
  single           INTEGER NOT NULL CHECK (single IN (0, 1)),
  PRIMARY KEY (item_type, field_key),
  UNIQUE (item_type, field_key, kind, single),
  FOREIGN KEY (item_type, item_type_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT, WITHOUT ROWID;

-- table locker_item on locker_item
CREATE TABLE locker_item (
  id          BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind        TEXT GENERATED ALWAYS AS ('locker_item') VIRTUAL,
  type        TEXT NOT NULL,
  type_domain TEXT GENERATED ALWAYS AS ('locker_type') VIRTUAL,
  compromised INTEGER NOT NULL DEFAULT 0 CHECK (compromised IN (0,1)),
  reprompt    INTEGER NOT NULL DEFAULT 0 CHECK (reprompt IN (0,1)),
  -- When the core last opened one of this item's sealed cells (#1146). A use is not an edit: stamping
  -- it does not move the entity's `updated_at` and makes no revision. (I3: `password_set_at` and
  -- `memo` are gone: a secret's age is `locker_item_field.value_set_at`, the memo is the `notes` field.)
  last_used_at INTEGER CHECK (last_used_at IS NULL OR last_used_at >= 0),
  UNIQUE (id, type),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (type, type_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;

-- table locker_item_field on locker_item_field
CREATE TABLE locker_item_field (
  id           BLOB PRIMARY KEY CHECK (length(id) = 16),
  item_id      BLOB NOT NULL CHECK (length(item_id) = 16),
  item_type    TEXT NOT NULL,
  field_key    TEXT CHECK (field_key IS NULL OR length(field_key) > 0),
  single       INTEGER NOT NULL DEFAULT 0 CHECK (single IN (0,1)),
  claimed      INTEGER NOT NULL DEFAULT 0 CHECK (claimed IN (0,1)),
  section      TEXT NOT NULL DEFAULT '',
  label        TEXT NOT NULL,
  kind         TEXT NOT NULL CHECK (kind IN ('text','sealed','url','date','otp','file')),
  value_text   TEXT,
  match_mode   TEXT CHECK (match_mode IS NULL OR match_mode IN ('domain', 'host', 'starts_with', 'exact', 'regex', 'never')),
  value_sealed TEXT,
  value_blob   BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (value_blob IS NULL OR length(value_blob) = 32),
  key_id       TEXT REFERENCES locker_key(key_id) ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED,
  value_set_at INTEGER CHECK (value_set_at IS NULL OR value_set_at >= 0),
  position     REAL NOT NULL DEFAULT 0,
  created_at   INTEGER NOT NULL CHECK (created_at >= 0),
  updated_at   INTEGER NOT NULL CHECK (updated_at >= 0),
  dated        INTEGER GENERATED ALWAYS AS (CASE WHEN kind = 'date' THEN 1 END) VIRTUAL,
  UNIQUE (id, item_id),
  UNIQUE (id, dated),
  FOREIGN KEY (item_id, item_type) REFERENCES locker_item(id, type) ON DELETE CASCADE ON UPDATE CASCADE,
  FOREIGN KEY (item_type, field_key) REFERENCES locker_builtin_field(item_type, field_key) ON DELETE NO ACTION,
  CHECK ((kind IN ('sealed','otp','file')) = (value_sealed IS NOT NULL)),
  CHECK ((kind IN ('sealed','otp','file')) = (key_id IS NOT NULL)),
  CHECK ((kind IN ('sealed','otp','file')) = (value_set_at IS NOT NULL)),
  CHECK ((kind = 'file') = (value_blob IS NOT NULL)),
  CHECK (kind NOT IN ('sealed','otp','file') OR value_text IS NULL),
  CHECK (match_mode IS NULL OR kind = 'url'),
  CHECK (
    kind <> 'date'
    OR date(value_text) IS value_text
    OR (length(value_text) = 7 AND date(value_text || '-01') IS value_text || '-01')
  ),
  CHECK (single = 0 OR field_key IS NOT NULL),
  CHECK (claimed = 0 OR (kind = 'text' AND value_text IS NOT NULL))
) STRICT;

-- table locker_item_passkey on locker_item_passkey
CREATE TABLE locker_item_passkey (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  item_id       BLOB NOT NULL REFERENCES locker_item(id) ON DELETE CASCADE CHECK (length(item_id) = 16),
  rp_id         TEXT NOT NULL CHECK (length(trim(rp_id)) > 0),
  rp_name       TEXT,
  user_handle   TEXT,
  user_name     TEXT,
  display_name  TEXT,
  credential_id TEXT,
  algorithm     TEXT,
  private_key   TEXT,
  last_used_at  INTEGER CHECK (last_used_at IS NULL OR last_used_at >= 0),
  created_at    INTEGER NOT NULL CHECK (created_at >= 0),
  updated_at    INTEGER NOT NULL CHECK (updated_at >= 0),
  key_id        TEXT REFERENCES locker_key(key_id) ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED,
  CHECK ((private_key IS NULL) = (key_id IS NULL))
) STRICT;

-- table locker_key on locker_key
CREATE TABLE locker_key (
  key_id     TEXT PRIMARY KEY,
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  generation INTEGER NOT NULL DEFAULT 0 CHECK (generation >= 0),
  retired_at INTEGER CHECK (retired_at IS NULL OR retired_at >= 0)
) STRICT;

-- table measurement on measurement
CREATE TABLE measurement (
  person_id    BLOB NOT NULL REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16),
  day          TEXT NOT NULL CHECK (date(day) IS day),
  metric       TEXT NOT NULL,
  cadence      TEXT GENERATED ALWAYS AS ('total') VIRTUAL,
  manual_value REAL,
  stated_value REAL,
  value        REAL GENERATED ALWAYS AS (COALESCE(manual_value, stated_value)) VIRTUAL,
  origin_id    BLOB REFERENCES origin(id) ON DELETE NO ACTION CHECK (origin_id IS NULL OR length(origin_id) = 16),
  PRIMARY KEY (person_id, day, metric),
  CHECK (manual_value IS NOT NULL OR stated_value IS NOT NULL),
  CHECK ((origin_id IS NULL) = (stated_value IS NULL)),
  FOREIGN KEY (metric, cadence) REFERENCES health_metric(code, cadence) ON DELETE NO ACTION
) STRICT, WITHOUT ROWID;

-- table medicine on medicine
CREATE TABLE medicine (
  id       BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind     TEXT GENERATED ALWAYS AS ('medicine') VIRTUAL,
  low_at   INTEGER CHECK (low_at >= 0 AND low_at <= 1000000),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- table medicine_dose on medicine_dose
CREATE TABLE medicine_dose (
  medicine_id BLOB NOT NULL REFERENCES medicine(id) ON DELETE CASCADE,
  day         TEXT NOT NULL CHECK (date(day) IS day),
  slot        TEXT NOT NULL CHECK (slot GLOB '[0-2][0-9]:[0-5][0-9]' AND slot < '24:00'),
  status      TEXT NOT NULL,
  status_domain TEXT GENERATED ALWAYS AS ('dose_status') VIRTUAL,
  at          INTEGER NOT NULL CHECK (at >= 0),
  FOREIGN KEY (status, status_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  PRIMARY KEY (medicine_id, day, slot)
) STRICT;

-- table medicine_plan on medicine_plan
CREATE TABLE medicine_plan (
  medicine_id BLOB NOT NULL REFERENCES medicine(id) ON DELETE CASCADE,
  starts_on   TEXT NOT NULL CHECK (date(starts_on) IS starts_on),
  dose        TEXT NOT NULL CHECK (length(trim(dose)) BETWEEN 1 AND 200),
  note        TEXT CHECK (note IS NULL OR length(note) <= 4096),
  rule        TEXT NOT NULL CHECK (length(rule) BETWEEN 1 AND 300),
  times       TEXT NOT NULL CHECK (json_valid(times) AND json_type(times) = 'array' AND json_array_length(times) BETWEEN 1 AND 24),
  supply      INTEGER CHECK (supply BETWEEN 0 AND 1000000),
  PRIMARY KEY (medicine_id, starts_on)
) STRICT;

-- table mention on mention
CREATE TABLE mention (
  token_id    BLOB PRIMARY KEY CHECK (length(token_id) = 16),
  source_id   BLOB NOT NULL REFERENCES entity(id) ON DELETE CASCADE CHECK (length(source_id) = 16),
  slot        TEXT NOT NULL DEFAULT '',
  token_index INTEGER CHECK (token_index >= 0),
  wikilink    TEXT NOT NULL CHECK (length(trim(wikilink)) > 0),
  UNIQUE (source_id, slot, token_index),
  UNIQUE (token_id, source_id)
) STRICT;

-- table mention_match on mention_match
CREATE TABLE mention_match (
  token_id  BLOB NOT NULL,
  source_id BLOB NOT NULL,
  target_id BLOB NOT NULL REFERENCES entity(id) ON DELETE CASCADE,
  -- 0 resolves by title, 1 is a single explicit pick, 2 retains a target after a rename.
  binding   INTEGER NOT NULL CHECK (binding IN (0, 1, 2)),
  PRIMARY KEY (token_id, target_id),
  FOREIGN KEY (token_id, source_id) REFERENCES mention(token_id, source_id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- table message on message
CREATE TABLE message (
  thread_id      BLOB NOT NULL REFERENCES thread(id) ON DELETE CASCADE CHECK (length(thread_id) = 16),
  ordinal        INTEGER NOT NULL CHECK (ordinal >= 0),
  role           TEXT NOT NULL CHECK (role IN ('user','assistant')),
  text           TEXT NOT NULL,
  outcome        TEXT NOT NULL CHECK (outcome IN ('sent','answered','stopped','refused','proposed','applied','dismissed','stale','failed')),
  refusal        TEXT,
  refusal_domain TEXT GENERATED ALWAYS AS ('message_refusal') VIRTUAL,
  notice         TEXT,
  notice_domain  TEXT GENERATED ALWAYS AS ('message_notice') VIRTUAL,
  -- What kind of answer this is and the days it is about, as Chat's core wrote it. The items it
  -- names are its cards, so no word of an item is here.
  reply          TEXT CHECK (reply IS NULL OR json_valid(reply)),
  -- A question asked again (an edit, a Try again): the ordinal of the first version's question. The
  -- first version has none, so a group of versions is named by its first question.
  revises        INTEGER CHECK (revises IS NULL OR revises >= 0),
  version_group  INTEGER GENERATED ALWAYS AS (CASE WHEN role = 'user' THEN coalesce(revises, ordinal) END) VIRTUAL,
  created_at     INTEGER NOT NULL CHECK (created_at >= 0),
  updated_at     INTEGER NOT NULL CHECK (updated_at >= 0),
  PRIMARY KEY (thread_id, ordinal),
  CHECK ((role = 'user') = (outcome = 'sent')),
  CHECK (revises IS NULL OR (role = 'user' AND revises < ordinal)),
  CHECK ((outcome = 'refused') = (refusal IS NOT NULL)),
  CHECK (role = 'assistant' OR (notice IS NULL AND reply IS NULL)),
  FOREIGN KEY (refusal, refusal_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (notice, notice_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;

-- table message_part on message_part
CREATE TABLE message_part (
  thread_id BLOB NOT NULL CHECK (length(thread_id) = 16),
  ordinal   INTEGER NOT NULL,
  part      TEXT NOT NULL CHECK (part IN ('card', 'attachment', 'step')),
  position  REAL NOT NULL CHECK (position >= 0),
  entity_id BLOB REFERENCES entity(id) ON DELETE SET NULL CHECK (entity_id IS NULL OR length(entity_id) = 16),
  form      TEXT CHECK (form IN ('photo', 'document', 'image')),
  label     TEXT,
  thumb     BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (thumb IS NULL OR length(thumb) = 32),
  qualifier TEXT CHECK (qualifier IS NULL OR (length(qualifier) <= 24 AND qualifier GLOB '[a-z]*' AND qualifier NOT GLOB '*[^a-z_]*')),
  PRIMARY KEY (thread_id, ordinal, position, part),
  FOREIGN KEY (thread_id, ordinal) REFERENCES message(thread_id, ordinal) ON DELETE CASCADE,
  CHECK ((part = 'attachment') = (form IS NOT NULL)),
  CHECK (qualifier IS NULL OR part IN ('card', 'step')),
  CHECK (part <> 'step' OR qualifier IS NOT NULL),
  CHECK ((form IS 'image') = (thumb IS NOT NULL)),
  CHECK ((form IS 'image') = (label IS NOT NULL)),
  CHECK (form IS NOT 'image' OR entity_id IS NULL)
) STRICT;

-- table money_repeat on money_repeat
CREATE TABLE money_repeat (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  account_id BLOB NOT NULL REFERENCES account(id) ON DELETE CASCADE CHECK (length(account_id) = 16),
  to_account_id BLOB REFERENCES account(id) ON DELETE CASCADE CHECK (to_account_id IS NULL OR length(to_account_id) = 16),
  source_id BLOB REFERENCES txn(id) ON DELETE SET NULL CHECK (source_id IS NULL OR length(source_id) = 16),
  revision INTEGER NOT NULL CHECK (revision > 0),
  stopped_on TEXT CHECK (date(stopped_on) IS stopped_on),
  snoozed_day TEXT CHECK (date(snoozed_day) IS snoozed_day),
  snoozed_until INTEGER CHECK (snoozed_until >= 0),
  CHECK (account_id <> to_account_id),
  CHECK ((snoozed_day IS NULL) = (snoozed_until IS NULL))
) STRICT;

-- table money_repeat_day on money_repeat_day
CREATE TABLE money_repeat_day (
  repeat_id BLOB NOT NULL REFERENCES money_repeat(id) ON DELETE CASCADE CHECK (length(repeat_id) = 16),
  day TEXT NOT NULL CHECK (date(day) IS day),
  revision INTEGER NOT NULL CHECK (revision >= 0),
  decision TEXT,
  decision_domain TEXT GENERATED ALWAYS AS ('repeat_decision') VIRTUAL,
  txn_id BLOB UNIQUE REFERENCES txn(id) ON DELETE SET NULL CHECK (txn_id IS NULL OR length(txn_id) = 16),
  other_id BLOB UNIQUE REFERENCES txn(id) ON DELETE SET NULL CHECK (other_id IS NULL OR length(other_id) = 16),
  CHECK (txn_id <> other_id),
  CHECK (decision IS NOT NULL OR (txn_id IS NULL AND other_id IS NULL)),
  FOREIGN KEY (decision, decision_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  PRIMARY KEY (repeat_id, day)
) STRICT, WITHOUT ROWID;

-- table money_repeat_term on money_repeat_term
CREATE TABLE money_repeat_term (
  repeat_id BLOB NOT NULL REFERENCES money_repeat(id) ON DELETE CASCADE CHECK (length(repeat_id) = 16),
  revision INTEGER NOT NULL CHECK (revision > 0),
  effective_on TEXT NOT NULL CHECK (date(effective_on) IS effective_on),
  starts_on TEXT NOT NULL CHECK (date(starts_on) IS starts_on),
  rrule TEXT NOT NULL CHECK (length(rrule) BETWEEN 1 AND 512),
  mode TEXT NOT NULL,
  mode_domain TEXT GENERATED ALWAYS AS ('repeat_mode') VIRTUAL,
  title TEXT NOT NULL CHECK (length(trim(title)) BETWEEN 1 AND 200),
  memo TEXT CHECK (length(memo) <= 2000),
  amount_minor INTEGER NOT NULL CHECK (amount_minor <> 0 AND amount_minor > -9223372036854775808),
  to_amount_minor INTEGER CHECK (to_amount_minor IS NULL OR (to_amount_minor > 0 AND amount_minor < 0 AND category_id IS NULL)),
  category_id BLOB REFERENCES grouping(id) ON DELETE SET NULL CHECK (category_id IS NULL OR length(category_id) = 16),
  FOREIGN KEY (mode, mode_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  PRIMARY KEY (repeat_id, effective_on, revision)
) STRICT, WITHOUT ROWID;

-- table note on note
CREATE TABLE note (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind          TEXT GENERATED ALWAYS AS ('note') VIRTUAL,
  -- K11: the size budget of the words (64 KiB today) is the command's on purpose: a budget the
  -- product may tune is not an integrity rule, and a CHECK would freeze it behind a rebuild of `note`.
  body          TEXT NOT NULL DEFAULT '',
  format        TEXT NOT NULL DEFAULT 'markdown',
  format_domain TEXT GENERATED ALWAYS AS ('note_format') VIRTUAL,
  -- A trusted Core-foundation marker; ordinary command input cannot set it. Saved edits clear it.
  teaching_starter INTEGER NOT NULL DEFAULT 0 CHECK (teaching_starter IN (0,1)),
  journal_on    TEXT CHECK (date(journal_on) IS journal_on),
  sort_title    TEXT NOT NULL DEFAULT 'Untitled',
  -- O-18: a journal entry's mood, the member's own word; only an entry has one.
  mood          TEXT CHECK (mood IS NULL OR (length(trim(mood)) > 0 AND journal_on IS NOT NULL)),
  properties    TEXT CHECK (properties IS NULL OR (json_valid(properties) AND json_type(properties) IS 'object')),
  import_key    TEXT CHECK (import_key IS NULL OR length(trim(import_key)) > 0),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (format, format_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;

-- table note_asset on note_asset
CREATE TABLE note_asset (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  note_id    BLOB NOT NULL REFERENCES note(id) ON DELETE CASCADE CHECK (length(note_id) = 16),
  blob       BLOB NOT NULL REFERENCES blob(hash) ON DELETE NO ACTION CHECK (length(blob) = 32),
  name       TEXT NOT NULL CHECK (length(trim(name)) > 0),
  media_type TEXT NOT NULL CHECK (length(trim(media_type)) > 0),
  position   REAL NOT NULL DEFAULT 0
) STRICT;

-- table occurrence on occurrence
CREATE TABLE occurrence (
  series_id      BLOB NOT NULL REFERENCES event(id) ON DELETE CASCADE CHECK (length(series_id) = 16),
  original_start TEXT NOT NULL,
  cancelled      INTEGER NOT NULL DEFAULT 0 CHECK (cancelled IN (0,1)),
  starts         TEXT,
  ends           TEXT,
  timing         TEXT CHECK (timing IS NULL OR timing IN ('zoned','floating','all-day')),
  zone           TEXT CHECK (zone IS NULL OR length(trim(zone)) > 0),
  title          TEXT,
  description    TEXT,
  url            TEXT,
  conference_url TEXT CHECK (conference_url IS NULL OR length(trim(conference_url)) > 0),
  location       TEXT,
  lat            REAL CHECK (lat IS NULL OR lat BETWEEN -90 AND 90),
  lon            REAL CHECK (lon IS NULL OR lon BETWEEN -180 AND 180),
  place_id       BLOB REFERENCES place(id) ON DELETE NO ACTION CHECK (place_id IS NULL OR length(place_id) = 16),
  PRIMARY KEY (series_id, original_start),
  CHECK ((timing IS 'zoned') = (zone IS NOT NULL)),
  CHECK ((lat IS NULL) = (lon IS NULL)),
  CHECK (strftime('%Y-%m-%dT%H:%M:%S', original_start) IS original_start
      OR strftime('%Y-%m-%dT%H:%M', original_start) IS original_start
      OR date(original_start) IS original_start),
  CHECK (starts IS NULL OR CASE WHEN timing IS NOT NULL THEN
           CASE timing WHEN 'zoned' THEN strftime('%Y-%m-%dT%H:%M:%fZ', starts) IS starts WHEN 'floating' THEN strftime('%Y-%m-%dT%H:%M', starts) IS starts ELSE date(starts) IS starts END
         ELSE strftime('%Y-%m-%dT%H:%M:%fZ', starts) IS starts OR strftime('%Y-%m-%dT%H:%M', starts) IS starts OR date(starts) IS starts END),
  CHECK (ends IS NULL OR CASE WHEN timing IS NOT NULL THEN
           CASE timing WHEN 'zoned' THEN strftime('%Y-%m-%dT%H:%M:%fZ', ends) IS ends WHEN 'floating' THEN strftime('%Y-%m-%dT%H:%M', ends) IS ends ELSE date(ends) IS ends END
         ELSE strftime('%Y-%m-%dT%H:%M:%fZ', ends) IS ends OR strftime('%Y-%m-%dT%H:%M', ends) IS ends OR date(ends) IS ends END)
) STRICT;

-- table origin on origin
CREATE TABLE origin (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  system     TEXT NOT NULL REFERENCES origin_system(code) ON DELETE NO ACTION,
  ref        TEXT NOT NULL CHECK (length(trim(ref)) > 0),
  label      TEXT NOT NULL CHECK (length(trim(label)) > 0),
  device_id  TEXT CHECK (device_id IS NULL OR length(trim(device_id)) > 0),
  fills      BLOB CHECK (fills IS NULL OR length(fills) = 16),
  fills_kind TEXT,
  cursor     TEXT,
  config     TEXT CHECK (config IS NULL OR (json_valid(config) AND json_type(config) IS 'object' AND json_type(config, '$.v') IS 'integer' AND coalesce(json_extract(config, '$.v'), 0) >= 1)),
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  -- Stop following RETIRES an origin instead of deleting it: it keeps its `fills` and its sources,
  -- so following the same `ref` again finds them. A retired origin is followed by nobody.
  retired_at INTEGER CHECK (retired_at IS NULL OR retired_at >= 0),
  -- When the last pass over the store finished: a moment, never a claim the store is followed
  -- all the time. A retired origin has none, so a store followed again says nothing until read.
  read_at    INTEGER CHECK (read_at IS NULL OR read_at >= 0),
  retired INTEGER GENERATED ALWAYS AS (CASE WHEN retired_at IS NOT NULL THEN 1 END) VIRTUAL,
  bound   INTEGER GENERATED ALWAYS AS (CASE WHEN device_id  IS NOT NULL THEN 1 END) VIRTUAL,
  UNIQUE (system, ref),
  UNIQUE (id, system),
  CHECK ((fills IS NULL) = (fills_kind IS NULL)),
  CHECK (cursor IS NULL OR device_id IS NOT NULL),
  CHECK (cursor IS NULL OR retired_at IS NULL),
  CHECK (read_at IS NULL OR retired_at IS NULL),
  FOREIGN KEY (system, fills_kind) REFERENCES origin_system(code, fills_kind) ON DELETE NO ACTION,
  FOREIGN KEY (system, retired)    REFERENCES origin_system(code, can_retire) ON DELETE NO ACTION,
  FOREIGN KEY (system, bound)      REFERENCES origin_system(code, on_device)  ON DELETE NO ACTION,
  FOREIGN KEY (fills, fills_kind)  REFERENCES entity(id, kind) ON DELETE NO ACTION
) STRICT;

-- table origin_system on origin_system
CREATE TABLE origin_system (
  code       TEXT PRIMARY KEY CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z_]*'),
  fills_kind TEXT REFERENCES entity_kind(code) ON DELETE NO ACTION,
  can_retire INTEGER NOT NULL CHECK (can_retire IN (0,1)),
  on_device  INTEGER NOT NULL CHECK (on_device IN (0,1)),
  UNIQUE (code, fills_kind),
  UNIQUE (code, can_retire),
  UNIQUE (code, on_device)
) STRICT, WITHOUT ROWID;

-- table pdf_signature on pdf_signature
CREATE TABLE pdf_signature (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  rev INTEGER NOT NULL CHECK (rev > 0),
  sealed TEXT CHECK (sealed IS NULL OR
    (length(sealed) BETWEEN 60 AND 524288 AND substr(sealed, 1, 4) = 'lk1:'
     AND (length(sealed) - 4) % 4 = 0 AND substr(sealed, 5) NOT GLOB '*[^A-Za-z0-9+/=]*'))
) STRICT;

-- table person on person
CREATE TABLE person (
  id           BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind         TEXT GENERATED ALWAYS AS ('person') VIRTUAL,
  form         TEXT NOT NULL DEFAULT 'person',
  form_domain  TEXT GENERATED ALWAYS AS ('person_form') VIRTUAL,
  sort_name    TEXT,
  given        TEXT,
  family       TEXT,
  phonetic     TEXT,
  nickname     TEXT,
  role         TEXT,
  org          TEXT,
  met          TEXT,
  prefix       TEXT,
  middle       TEXT,
  suffix       TEXT,
  department   TEXT,
  notes        TEXT,
  avatar       BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (avatar IS NULL OR length(avatar) = 32),
  cadence_days INTEGER CHECK (cadence_days IS NULL OR cadence_days > 0),
  last_touch_at INTEGER CHECK (last_touch_at IS NULL OR last_touch_at >= 0),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (form, form_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;

-- table person_date on person_date
CREATE TABLE person_date (
  id        BLOB PRIMARY KEY CHECK (length(id) = 16),
  person_id BLOB NOT NULL REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16),
  kind      TEXT NOT NULL REFERENCES person_date_kind(code) ON DELETE NO ACTION,
  label     TEXT CHECK (label IS NULL OR length(trim(label)) > 0),
  date      TEXT NOT NULL CHECK (
              date(date) IS date
              OR (length(date) = 7 AND substr(date, 1, 2) = '--'
                  AND date('2000-' || substr(date, 3)) IS '2000-' || substr(date, 3))),
  position  REAL NOT NULL DEFAULT 0,
  UNIQUE (id, person_id)
) STRICT;

-- table person_date_kind on person_date_kind
CREATE TABLE person_date_kind (
  code   TEXT PRIMARY KEY CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z]*'),
  single INTEGER NOT NULL CHECK (single IN (0,1))
) STRICT, WITHOUT ROWID;

-- table person_org on person_org
CREATE TABLE person_org (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  person_id  BLOB NOT NULL REFERENCES person(id) ON DELETE CASCADE CHECK (length(person_id) = 16),
  org        TEXT NOT NULL CHECK (length(trim(org)) > 0),
  role       TEXT CHECK (role IS NULL OR length(trim(role)) > 0),
  department TEXT CHECK (department IS NULL OR length(trim(department)) > 0),
  position   REAL NOT NULL DEFAULT 0
) STRICT;

-- table photo on photo
CREATE TABLE photo (
  id          BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind        TEXT GENERATED ALWAYS AS ('photo') VIRTUAL,
  blob        BLOB NOT NULL REFERENCES blob(hash) ON DELETE NO ACTION CHECK (length(blob) = 32),
  media_type  TEXT NOT NULL CHECK (length(trim(media_type)) > 0 AND lower(media_type) NOT GLOB 'audio/*'),
  form        TEXT NOT NULL,
  form_domain TEXT GENERATED ALWAYS AS ('photo_form') VIRTUAL,
  taken_at    INTEGER,
  effective_at INTEGER NOT NULL,
  offset_min  INTEGER CHECK (offset_min IS NULL OR offset_min BETWEEN -1080 AND 1080),
  width       INTEGER CHECK (width IS NULL OR width > 0),
  height      INTEGER CHECK (height IS NULL OR height > 0),
  duration_s  REAL CHECK (duration_s IS NULL OR duration_s >= 0),
  lat         REAL CHECK (lat IS NULL OR lat BETWEEN -90 AND 90),
  lon         REAL CHECK (lon IS NULL OR lon BETWEEN -180 AND 180),
  motion_blob BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (motion_blob IS NULL OR length(motion_blob) = 32),
  motion_duration_s REAL CHECK (motion_duration_s IS NULL OR motion_duration_s >= 0),
  companion_blob BLOB REFERENCES blob(hash) ON DELETE NO ACTION CHECK (companion_blob IS NULL OR length(companion_blob) = 32),
  companion_media_type TEXT CHECK (companion_media_type IS NULL OR length(trim(companion_media_type)) > 0),
  exif        TEXT CHECK (exif IS NULL OR json_valid(exif)),
  edit_params TEXT CHECK (edit_params IS NULL OR json_valid(edit_params)),
  burst       TEXT,
  edited_from BLOB REFERENCES photo(id) ON DELETE NO ACTION CHECK (edited_from IS NULL OR length(edited_from) = 16),
  place_id    BLOB REFERENCES place(id) ON DELETE NO ACTION CHECK (place_id IS NULL OR length(place_id) = 16),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  CHECK ((lat IS NULL) = (lon IS NULL)),
  CHECK (motion_duration_s IS NULL OR motion_blob IS NOT NULL),
  CHECK ((companion_blob IS NULL) = (companion_media_type IS NULL)),
  CHECK (edited_from IS NULL OR edited_from <> id),
  FOREIGN KEY (form, form_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;

-- table place on place
CREATE TABLE place (
  id       BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind     TEXT GENERATED ALWAYS AS ('place') VIRTUAL,
  lat      REAL CHECK (lat IS NULL OR lat BETWEEN -90 AND 90),
  lon      REAL CHECK (lon IS NULL OR lon BETWEEN -180 AND 180),
  address  TEXT,
  locality TEXT,
  zone     TEXT,
  CHECK ((lat IS NULL) = (lon IS NULL)),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- table reading on reading
CREATE TABLE reading (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind       TEXT GENERATED ALWAYS AS ('reading') VIRTUAL,
  person_id  BLOB NOT NULL REFERENCES person(id) ON DELETE NO ACTION CHECK (length(person_id) = 16),
  metric     TEXT NOT NULL,
  cadence    TEXT GENERATED ALWAYS AS ('reading') VIRTUAL,
  at         INTEGER NOT NULL,
  offset_min INTEGER CHECK (offset_min IS NULL OR offset_min BETWEEN -1080 AND 1080),
  water_day  TEXT GENERATED ALWAYS AS (CASE WHEN metric = 'water_ml' THEN date(at / 1000.0 + offset_min * 60, 'unixepoch') END) VIRTUAL,
  sleep_on   TEXT CHECK (sleep_on IS NULL OR date(sleep_on) IS sleep_on),
  value      REAL NOT NULL,
  value2     REAL,
  has_value2 INTEGER GENERATED ALWAYS AS (value2 IS NOT NULL) VIRTUAL,
  context    TEXT CHECK (context IS NULL OR length(trim(context)) > 0),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (metric, cadence, has_value2) REFERENCES health_metric(code, cadence, has_value2) ON DELETE NO ACTION
) STRICT;

-- table reminder on reminder
CREATE TABLE reminder (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  entity_id     BLOB NOT NULL CHECK (length(entity_id) = 16),
  entity_kind   TEXT NOT NULL,
  date_id       BLOB CHECK (date_id IS NULL OR length(date_id) = 16),
  field_id      BLOB CHECK (field_id IS NULL OR length(field_id) = 16),
  offset_min    INTEGER NOT NULL,
  snoozed_until INTEGER CHECK (snoozed_until IS NULL OR snoozed_until >= 0),
  -- The day of the medicine dose a snooze moves: one dose time rings on many days.
  snoozed_day   TEXT CHECK (snoozed_day IS NULL OR date(snoozed_day) IS snoozed_day),
  cadence_from  INTEGER CHECK (cadence_from IS NULL OR (cadence_from >= 0
                  AND offset_min = 0 AND date_id IS NULL AND field_id IS NULL)),
  via_child     INTEGER GENERATED ALWAYS AS (date_id IS NOT NULL OR field_id IS NOT NULL OR cadence_from IS NOT NULL) VIRTUAL,
  dated_field   INTEGER GENERATED ALWAYS AS (CASE WHEN field_id IS NOT NULL THEN 1 END) VIRTUAL,
  CHECK (date_id IS NULL OR field_id IS NULL),
  FOREIGN KEY (entity_id, entity_kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (entity_kind, via_child) REFERENCES reminder_target(kind, via_child) ON DELETE NO ACTION,
  FOREIGN KEY (date_id, entity_id)  REFERENCES person_date(id, person_id)    ON DELETE CASCADE,
  FOREIGN KEY (field_id, entity_id) REFERENCES locker_item_field(id, item_id) ON DELETE CASCADE,
  FOREIGN KEY (field_id, dated_field) REFERENCES locker_item_field(id, dated) ON DELETE CASCADE
) STRICT;

-- table reminder_target on reminder_target
CREATE TABLE reminder_target (
  kind      TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  via_child INTEGER NOT NULL CHECK (via_child IN (0,1)),
  PRIMARY KEY (kind, via_child)
) STRICT, WITHOUT ROWID;

-- table revision on revision
CREATE TABLE revision (
  entity_id  BLOB NOT NULL REFERENCES entity(id) ON DELETE CASCADE CHECK (length(entity_id) = 16),
  seq        INTEGER NOT NULL CHECK (seq >= 1),
  at         INTEGER NOT NULL CHECK (at >= 0),
  actor      TEXT NOT NULL CHECK (actor IN ('member','assistant','store')),
  origin_id  BLOB REFERENCES origin(id) ON DELETE NO ACTION CHECK (origin_id IS NULL OR length(origin_id) = 16),
  operation_id BLOB CHECK (operation_id IS NULL OR length(operation_id) = 16),
  cause      TEXT NOT NULL DEFAULT '',
  shape      INTEGER NOT NULL CHECK (shape >= 1),
  state      TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(state)),
  body       TEXT,
  -- Whether a quiet save (an editor's autosave) made this version, and when its session last folded
  -- another in (NULL: never). A quiet save of the same command by the same actor within ten idle
  -- minutes, and within an hour of `at`, writes no version.
  autosave   INTEGER NOT NULL DEFAULT 0 CHECK (autosave IN (0, 1)),
  touched_at INTEGER CHECK (touched_at IS NULL OR touched_at >= 0),
  CHECK ((actor = 'store') = (origin_id IS NOT NULL)),
  PRIMARY KEY (entity_id, seq)
) STRICT;

-- table revision_blob on revision_blob
CREATE TABLE revision_blob (
  entity_id  BLOB NOT NULL CHECK (length(entity_id) = 16),
  seq        INTEGER NOT NULL,
  slot       TEXT NOT NULL CHECK (length(trim(slot)) > 0),
  blob       BLOB NOT NULL REFERENCES blob(hash) ON DELETE NO ACTION CHECK (length(blob) = 32),
  media_type TEXT CHECK (media_type IS NULL OR length(trim(media_type)) > 0),
  PRIMARY KEY (entity_id, seq, slot),
  FOREIGN KEY (entity_id, seq) REFERENCES revision(entity_id, seq) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- table rule on rule
CREATE TABLE rule (
  id                BLOB PRIMARY KEY CHECK (length(id) = 16),
  scope             TEXT NOT NULL DEFAULT 'transaction',
  scope_domain      TEXT GENERATED ALWAYS AS (
    CASE WHEN account_id IS NULL AND amount_currency IS NULL AND category_id IS NULL
    THEN 'rule_scope' ELSE 'money_rule_scope' END
  ) VIRTUAL,
  enabled           INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
  amount_currency   TEXT CHECK (amount_currency IS NULL OR amount_currency GLOB '[A-Z][A-Z][A-Z]'),
  match_mode        TEXT NOT NULL,
  match_mode_domain TEXT GENERATED ALWAYS AS ('rule_match_mode') VIRTUAL,
  account_id        BLOB REFERENCES account(id) ON DELETE CASCADE CHECK (account_id IS NULL OR length(account_id) = 16),
  match_text        TEXT NOT NULL CHECK (length(trim(match_text)) > 0),
  min_minor         INTEGER CHECK (min_minor IS NULL OR min_minor >= 0),
  max_minor         INTEGER CHECK (max_minor IS NULL OR max_minor >= 0),
  -- The name the line shows once the rule has run: the payee, not the bank's words (which stay in
  -- `source.stated`). NULL leaves the line's name alone.
  display_name      TEXT CHECK (display_name IS NULL OR length(trim(display_name)) > 0),
  category_id       BLOB CHECK (category_id IS NULL OR length(category_id) = 16),
  category_kind     TEXT GENERATED ALWAYS AS ('category') VIRTUAL,
  action_json       TEXT CHECK (action_json IS NULL OR (json_valid(action_json) AND json_type(action_json) IS 'object')),
  position          REAL NOT NULL,
  created_at        INTEGER NOT NULL CHECK (created_at >= 0),
  FOREIGN KEY (account_id, amount_currency) REFERENCES account(id, currency) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
  CHECK ((min_minor IS NOT NULL OR max_minor IS NOT NULL) = (amount_currency IS NOT NULL)),

  CHECK (min_minor IS NULL OR max_minor IS NULL OR min_minor <= max_minor),
  CHECK (category_id IS NOT NULL OR action_json IS NOT NULL),
  FOREIGN KEY (scope, scope_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (match_mode, match_mode_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (category_id, category_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- table search_owed on search_owed
CREATE TABLE search_owed (
  n     INTEGER PRIMARY KEY,
  after BLOB CHECK (after IS NULL OR length(after) = 16)
) STRICT;

-- table source on source
CREATE TABLE source (
  id          BLOB PRIMARY KEY CHECK (length(id) = 16),
  origin_id   BLOB NOT NULL CHECK (length(origin_id) = 16),
  system      TEXT NOT NULL,
  external_id TEXT NOT NULL CHECK (length(trim(external_id)) > 0),
  device_id   TEXT CHECK (device_id IS NULL OR length(trim(device_id)) > 0),
  entity_id   BLOB CHECK (entity_id IS NULL OR length(entity_id) = 16),
  entity_kind TEXT,
  stated_shape INTEGER CHECK (stated_shape IS NULL OR stated_shape > 0),
  stated      TEXT CHECK (stated IS NULL OR (json_valid(stated) AND json_type(stated) = 'object')),
  stated_title TEXT,
  seen_at     INTEGER NOT NULL CHECK (seen_at >= 0),
  -- When the follower trashed the row because its record left a complete read: the trash it may
  -- undo if the record returns and the member has not touched the row since (#1146).
  gone_at     INTEGER CHECK (gone_at IS NULL OR gone_at >= 0),
  bound       INTEGER GENERATED ALWAYS AS (CASE WHEN device_id IS NOT NULL THEN 1 END) VIRTUAL,
  FOREIGN KEY (origin_id, system) REFERENCES origin(id, system) ON DELETE NO ACTION,
  FOREIGN KEY (system, bound)     REFERENCES origin_system(code, on_device) ON DELETE NO ACTION,
  FOREIGN KEY (system, entity_kind) REFERENCES source_shape(system, entity_kind) ON DELETE NO ACTION,
  FOREIGN KEY (entity_id, entity_kind) REFERENCES entity(id, kind) ON DELETE NO ACTION,
  CHECK ((entity_id IS NULL) = (entity_kind IS NULL)),
  CHECK ((entity_id IS NULL) = (stated IS NULL)),
  CHECK ((stated IS NULL) = (stated_shape IS NULL)),
  CHECK (entity_id IS NOT NULL OR (stated_title IS NULL AND gone_at IS NULL))
) STRICT;

-- table source_fingerprint on source_fingerprint
CREATE TABLE source_fingerprint (
  source_id   BLOB NOT NULL REFERENCES source(id) ON DELETE CASCADE CHECK (length(source_id) = 16),
  fingerprint BLOB NOT NULL CHECK (length(fingerprint) = 32),
  origin_id   BLOB CHECK (origin_id IS NULL OR length(origin_id) = 16),
  device_id   TEXT,
  PRIMARY KEY (source_id, fingerprint)
) STRICT, WITHOUT ROWID;

-- table source_shape on source_shape
CREATE TABLE source_shape (
  system      TEXT NOT NULL REFERENCES origin_system(code) ON DELETE NO ACTION,
  entity_kind TEXT NOT NULL REFERENCES entity_kind(code) ON DELETE NO ACTION,
  PRIMARY KEY (system, entity_kind)
) STRICT, WITHOUT ROWID;

-- table sqlite_sequence on sqlite_sequence
CREATE TABLE sqlite_sequence(name,seq);

-- table task on task
CREATE TABLE task (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind          TEXT GENERATED ALWAYS AS ('task') VIRTUAL,
  status        TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open','done','cancelled')),
  priority      INTEGER NOT NULL DEFAULT 0 CHECK (priority BETWEEN 0 AND 9),
  due           TEXT,
  due_timing    TEXT CHECK (due_timing IS NULL OR due_timing IN ('zoned','floating','all-day')),
  zone          TEXT CHECK (zone IS NULL OR length(trim(zone)) > 0),
  scheduled_on  TEXT CHECK (date(scheduled_on) IS scheduled_on),
  done_at       INTEGER CHECK (done_at IS NULL OR done_at >= 0),
  cancelled_at  INTEGER CHECK ((status = 'cancelled') = (cancelled_at IS NOT NULL) AND (cancelled_at IS NULL OR cancelled_at >= 0)),
  rule          TEXT,
  anchor        TEXT NOT NULL DEFAULT 'scheduled',
  anchor_domain TEXT GENERATED ALWAYS AS ('task_anchor') VIRTUAL,
  series_id          BLOB CHECK (series_id IS NULL OR length(series_id) = 16),
  url                TEXT CHECK (url IS NULL OR length(trim(url)) > 0),
  location_name      TEXT CHECK (location_name IS NULL OR length(trim(location_name)) > 0),
  location_lat       REAL CHECK (location_lat IS NULL OR location_lat BETWEEN -90 AND 90),
  location_lon       REAL CHECK (location_lon IS NULL OR location_lon BETWEEN -180 AND 180),
  location_radius_m  REAL CHECK (location_radius_m IS NULL OR location_radius_m > 0),
  location_proximity TEXT CHECK (location_proximity IS NULL OR location_proximity IN ('enter','leave')),
  place_snoozed_until INTEGER CHECK (place_snoozed_until IS NULL OR place_snoozed_until >= 0),
  description        TEXT,
  position           REAL NOT NULL DEFAULT 0,
  section_id         BLOB REFERENCES task_section(id) ON DELETE SET NULL CHECK (section_id IS NULL OR length(section_id) = 16),
  -- What a filter sorts by: no date and no priority come last.
  due_order          TEXT GENERATED ALWAYS AS (ifnull(due, '~')) VIRTUAL,
  priority_order     INTEGER GENERATED ALWAYS AS ((priority + 9) % 10) VIRTUAL,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (anchor, anchor_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  CHECK (status <> 'done' OR done_at IS NOT NULL),
  CHECK ((due IS NULL) = (due_timing IS NULL)),
  CHECK ((due_timing IS 'zoned') = (zone IS NOT NULL)),
  CHECK (due IS NULL OR CASE due_timing WHEN 'zoned' THEN strftime('%Y-%m-%dT%H:%M:%fZ', due) IS due WHEN 'floating' THEN strftime('%Y-%m-%dT%H:%M', due) IS due ELSE date(due) IS due END),
  CHECK (rule IS NULL OR due IS NOT NULL),
  CHECK ((location_lat IS NULL) = (location_lon IS NULL)),
  CHECK (location_proximity IS NULL OR location_lat IS NOT NULL),
  CHECK (location_radius_m IS NULL OR location_lat IS NOT NULL)
) STRICT;

-- table task_filter on task_filter
CREATE TABLE task_filter (
  id      BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind    TEXT GENERATED ALWAYS AS ('task_filter') VIRTUAL,
  inbox   INTEGER NOT NULL DEFAULT 0 CHECK (inbox IN (0,1)),
  due     TEXT NOT NULL DEFAULT 'any',
  due_domain TEXT GENERATED ALWAYS AS ('task_filter_due') VIRTUAL,
  starred INTEGER NOT NULL DEFAULT 0 CHECK (starred IN (0,1)),
  placed  INTEGER NOT NULL DEFAULT 0 CHECK (placed IN (0,1)),
  sort    TEXT NOT NULL DEFAULT 'date',
  sort_domain TEXT GENERATED ALWAYS AS ('task_filter_sort') VIRTUAL,
  lists   INTEGER NOT NULL DEFAULT 0 CHECK (lists >= 0),
  tags    INTEGER NOT NULL DEFAULT 0 CHECK (tags >= 0),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (due, due_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (sort, sort_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;

-- table task_filter_pick on task_filter_pick
CREATE TABLE task_filter_pick (
  filter_id BLOB NOT NULL REFERENCES task_filter(id) ON DELETE CASCADE CHECK (length(filter_id) = 16),
  pick_id   BLOB NOT NULL CHECK (length(pick_id) = 16),
  pick_kind TEXT NOT NULL,
  PRIMARY KEY (filter_id, pick_id),
  FOREIGN KEY (pick_id, pick_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

-- table task_section on task_section
CREATE TABLE task_section (
  id         BLOB PRIMARY KEY CHECK (length(id) = 16),
  list_id    BLOB NOT NULL CHECK (length(list_id) = 16),
  list_kind  TEXT GENERATED ALWAYS AS ('task_list') VIRTUAL,
  title      TEXT NOT NULL CHECK (length(trim(title)) > 0),
  position   REAL NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
  FOREIGN KEY (list_id, list_kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- table thread on thread
CREATE TABLE thread (
  id           BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind         TEXT GENERATED ALWAYS AS ('thread') VIRTUAL,
  scope        TEXT,
  turn_context BLOB,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- table transfer on transfer
CREATE TABLE transfer (
  outflow_id BLOB NOT NULL UNIQUE REFERENCES txn(id) ON DELETE CASCADE CHECK (length(outflow_id) = 16),
  inflow_id  BLOB NOT NULL UNIQUE REFERENCES txn(id) ON DELETE CASCADE CHECK (length(inflow_id) = 16),
  made_together INTEGER NOT NULL DEFAULT 0 CHECK (made_together IN (0,1)),
  PRIMARY KEY (outflow_id, inflow_id),
  CHECK (outflow_id <> inflow_id)
) STRICT, WITHOUT ROWID;

-- table txn on txn
CREATE TABLE txn (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind          TEXT GENERATED ALWAYS AS ('transaction') VIRTUAL,
  account_id    BLOB NOT NULL REFERENCES account(id) ON DELETE NO ACTION CHECK (length(account_id) = 16),
  posted_on     TEXT NOT NULL CHECK (date(posted_on) IS posted_on),
  amount_minor  INTEGER NOT NULL,
  status        TEXT NOT NULL DEFAULT 'posted',
  status_domain TEXT GENERATED ALWAYS AS ('txn_status') VIRTUAL,
  entered       TEXT NOT NULL DEFAULT 'statement' CHECK (entered IN ('statement','hand')),
  memo          TEXT,
  check_number  TEXT CHECK (check_number IS NULL OR length(trim(check_number)) > 0),
  value_date    TEXT CHECK (value_date IS NULL OR date(value_date) IS value_date),
  original_amount_minor INTEGER,
  original_currency     TEXT CHECK (original_currency IS NULL OR (length(original_currency) = 3 AND original_currency GLOB '[A-Z][A-Z][A-Z]')),
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (status, status_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  CHECK ((original_amount_minor IS NULL) = (original_currency IS NULL))
) STRICT;

-- table txn_match_dismissal on txn_match_dismissal
CREATE TABLE txn_match_dismissal (
  hand_id      BLOB NOT NULL REFERENCES txn(id) ON DELETE CASCADE CHECK (length(hand_id) = 16),
  statement_id BLOB NOT NULL REFERENCES txn(id) ON DELETE CASCADE CHECK (length(statement_id) = 16),
  PRIMARY KEY (hand_id, statement_id),
  CHECK (hand_id <> statement_id)
) STRICT, WITHOUT ROWID;

-- table txn_split on txn_split
CREATE TABLE txn_split (
  txn_id        BLOB NOT NULL REFERENCES txn(id) ON DELETE CASCADE CHECK (length(txn_id) = 16),
  position      REAL NOT NULL,
  category_id   BLOB NOT NULL CHECK (length(category_id) = 16),
  category_kind TEXT GENERATED ALWAYS AS ('category') VIRTUAL,
  amount_minor  INTEGER NOT NULL,
  memo          TEXT,
  PRIMARY KEY (txn_id, position),
  FOREIGN KEY (category_id, category_kind) REFERENCES entity(id, kind) ON DELETE NO ACTION
) STRICT;

-- table vault on vault
CREATE TABLE vault (
  id         INTEGER PRIMARY KEY CHECK (id = 1),
  name       TEXT NOT NULL CHECK (length(trim(name)) > 0),
  self_id    BLOB NOT NULL CHECK (length(self_id) = 16),
  self_kind  TEXT GENERATED ALWAYS AS ('person') VIRTUAL,
  currency   TEXT NOT NULL CHECK (length(currency) = 3 AND currency GLOB '[A-Z][A-Z][A-Z]'),
  zone       TEXT CHECK (zone IS NULL OR length(trim(zone)) > 0),
  created_at INTEGER NOT NULL CHECK (created_at >= 0),
  -- How many commits changed something a screen reads, and when the last did, on the vault's
  -- clock: a takeover compares the counter to tell which copy is ahead (#1146). Bumped by the
  -- commit guard, once per such commit; nothing else writes them.
  writes     INTEGER NOT NULL DEFAULT 0 CHECK (writes >= 0),
  written_at INTEGER CHECK (written_at IS NULL OR written_at >= 0),
  -- Stamped once on the first non-starter member write so first-item checks are O(1).
  first_member_item_at INTEGER CHECK (first_member_item_at IS NULL OR first_member_item_at >= 0),
  -- Vault-local random key for keyed tombstone suppression fingerprints (`source_fingerprint`).
  match_secret BLOB NOT NULL CHECK (length(match_secret) = 32),
  FOREIGN KEY (self_id, self_kind) REFERENCES entity(id, kind) ON DELETE NO ACTION DEFERRABLE INITIALLY DEFERRED
) STRICT;

-- table vocab on vocab
CREATE TABLE vocab (
  domain TEXT NOT NULL CHECK (domain GLOB '[a-z]*' AND domain NOT GLOB '*[^a-z_]*'),
  code   TEXT NOT NULL CHECK (code GLOB '[a-z]*' AND code NOT GLOB '*[^a-z0-9_-]*'),
  PRIMARY KEY (domain, code)
) STRICT, WITHOUT ROWID;

-- table widget on widget
CREATE TABLE widget (
  id     BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind   TEXT GENERATED ALWAYS AS ('widget') VIRTUAL,
  recipe TEXT NOT NULL CHECK (length(recipe) <= 4096 AND json_valid(recipe)
      AND json_type(recipe,'$.parts') IS 'array' AND json_array_length(recipe,'$.parts') BETWEEN 1 AND 6),
  size   TEXT GENERATED ALWAYS AS (json_extract(recipe,'$.size')) STORED NOT NULL,
  size_domain TEXT GENERATED ALWAYS AS ('widget_size') VIRTUAL,
  layout TEXT GENERATED ALWAYS AS (json_extract(recipe,'$.layout')) STORED NOT NULL,
  layout_domain TEXT GENERATED ALWAYS AS ('widget_layout') VIRTUAL,
  FOREIGN KEY (id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE,
  FOREIGN KEY (size, size_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (layout, layout_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION
) STRICT;

-- table workout_exercise on workout_exercise
CREATE TABLE workout_exercise (
  workout_id BLOB NOT NULL CHECK (length(workout_id) = 16),
  kind       TEXT GENERATED ALWAYS AS ('workout') VIRTUAL,
  position   INTEGER NOT NULL CHECK (position BETWEEN 0 AND 31),
  name       TEXT NOT NULL COLLATE NOCASE CHECK (length(trim(name)) BETWEEN 1 AND 100 AND name = trim(name)),
  muscle     TEXT NOT NULL,
  muscle_key TEXT GENERATED ALWAYS AS (lower(replace(muscle, ' ', '_'))) VIRTUAL,
  muscle_domain TEXT GENERATED ALWAYS AS ('exercise_muscle') VIRTUAL,
  rest_s     INTEGER NOT NULL CHECK (rest_s BETWEEN 0 AND 3600),
  sets       TEXT NOT NULL CHECK (json_valid(sets) AND json_type(sets) = 'array' AND json_array_length(sets) BETWEEN 1 AND 50),
  PRIMARY KEY (workout_id, position),
  UNIQUE (workout_id, name, muscle),
  FOREIGN KEY (muscle_key, muscle_domain) REFERENCES vocab(code, domain) ON DELETE NO ACTION,
  FOREIGN KEY (workout_id, kind) REFERENCES entity(id, kind) ON DELETE CASCADE
) STRICT;

-- trigger container_cover_is_album_member_on_insert on grouping
CREATE TRIGGER container_cover_is_album_member_on_insert BEFORE INSERT ON grouping
  WHEN new.cover_photo_id IS NOT NULL
   AND NOT EXISTS (SELECT 1 FROM edge WHERE from_id = new.id AND rel = 'contains' AND to_id = new.cover_photo_id)
  BEGIN SELECT RAISE(ABORT, 'an album cover must be a photograph in that album'); END;

-- trigger container_cover_is_album_member_on_update on grouping
CREATE TRIGGER container_cover_is_album_member_on_update BEFORE UPDATE OF cover_photo_id ON grouping
  WHEN new.cover_photo_id IS NOT NULL
   AND NOT EXISTS (SELECT 1 FROM edge WHERE from_id = new.id AND rel = 'contains' AND to_id = new.cover_photo_id)
  BEGIN SELECT RAISE(ABORT, 'an album cover must be a photograph in that album'); END;

-- trigger document_edit_clears_its_snooze on document
CREATE TRIGGER document_edit_clears_its_snooze AFTER UPDATE OF expires_on ON document
  WHEN new.expires_on IS NOT old.expires_on
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.id AND snoozed_until IS NOT NULL; END;

-- trigger document_without_an_expiry_has_no_reminders on document
CREATE TRIGGER document_without_an_expiry_has_no_reminders AFTER UPDATE OF expires_on ON document
  WHEN new.expires_on IS NULL
  BEGIN DELETE FROM reminder WHERE entity_id = new.id; END;

-- trigger edge_anchor_needs_an_anchored_shape on edge
CREATE TRIGGER edge_anchor_needs_an_anchored_shape BEFORE UPDATE OF anchor ON edge
  WHEN new.anchor IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM edge_shape s
      JOIN entity f ON f.id = new.from_id JOIN entity_kind fk ON fk.code = f.kind
      JOIN entity t ON t.id = new.to_id   JOIN entity_kind tk ON tk.code = t.kind
     WHERE s.rel = new.rel AND s.anchored = 1
       AND (s.from_kind = f.kind OR (s.from_kind = '*' AND fk.linkable = 1))
       AND (s.to_kind   = t.kind OR (s.to_kind   = '*' AND tk.linkable = 1)))
  BEGIN SELECT RAISE(ABORT, 'this edge cannot carry an anchor'); END;

-- trigger edge_ends_are_fixed on edge
CREATE TRIGGER edge_ends_are_fixed BEFORE UPDATE OF from_id, rel, to_id, label_key ON edge
  BEGIN SELECT RAISE(ABORT, 'an edge''s ends never change; remove it and add another'); END;

-- trigger edge_has_a_shape on edge
CREATE TRIGGER edge_has_a_shape BEFORE INSERT ON edge
  WHEN NOT EXISTS (
    SELECT 1 FROM edge_shape s
      JOIN entity f ON f.id = new.from_id JOIN entity_kind fk ON fk.code = f.kind
      JOIN entity t ON t.id = new.to_id   JOIN entity_kind tk ON tk.code = t.kind
      LEFT JOIN entity l ON new.label_id IS NOT NULL AND l.id = new.label_id
     WHERE s.rel = new.rel
       AND (s.from_kind = f.kind OR (s.from_kind = '*' AND fk.linkable = 1))
       AND (s.to_kind   = t.kind OR (s.to_kind   = '*' AND tk.linkable = 1))
       AND ((new.label_id IS NULL AND s.label_kind IS NULL) OR (new.label_id IS NOT NULL AND l.kind = s.label_kind))
       AND (new.position IS NULL OR s.ordered = 1)
       AND (new.anchor IS NULL OR s.anchored = 1))
  BEGIN SELECT RAISE(ABORT, 'no edge of this relation joins these kinds, or it cannot carry this'); END;

-- trigger edge_position_needs_an_ordered_shape on edge
CREATE TRIGGER edge_position_needs_an_ordered_shape BEFORE UPDATE OF position ON edge
  WHEN new.position IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM edge_shape s
      JOIN entity f ON f.id = new.from_id JOIN entity_kind fk ON fk.code = f.kind
      JOIN entity t ON t.id = new.to_id   JOIN entity_kind tk ON tk.code = t.kind
     WHERE s.rel = new.rel AND s.ordered = 1
       AND (s.from_kind = f.kind OR (s.from_kind = '*' AND fk.linkable = 1))
       AND (s.to_kind   = t.kind OR (s.to_kind   = '*' AND tk.linkable = 1)))
  BEGIN SELECT RAISE(ABORT, 'this edge cannot keep a place in a list'); END;

-- trigger edge_remove_clears_album_cover on edge
CREATE TRIGGER edge_remove_clears_album_cover AFTER DELETE ON edge
  WHEN old.rel = 'contains'
  BEGIN UPDATE grouping SET cover_photo_id = NULL WHERE id = old.from_id AND cover_photo_id = old.to_id; END;

-- trigger entity_home_is_acyclic on entity
CREATE TRIGGER entity_home_is_acyclic BEFORE UPDATE OF parent_id ON entity
  WHEN new.parent_id IS NOT NULL
  BEGIN
    SELECT RAISE(ABORT, 'that home is already inside this item: a home has no loops')
     WHERE EXISTS (
       WITH RECURSIVE ancestors(id) AS (
         SELECT new.parent_id
         UNION
         SELECT e.parent_id FROM entity e JOIN ancestors a ON e.id = a.id WHERE e.parent_id IS NOT NULL)
       SELECT 1 FROM ancestors WHERE id = new.id);
  END;

-- trigger entity_kind_is_fixed on entity
CREATE TRIGGER entity_kind_is_fixed BEFORE UPDATE OF id, kind ON entity
  BEGIN SELECT RAISE(ABORT, 'an entity''s id and kind never change'); END;

-- trigger entity_kind_rules_on_insert on entity
CREATE TRIGGER entity_kind_rules_on_insert BEFORE INSERT ON entity
  BEGIN
    SELECT RAISE(ABORT, 'this kind needs a home')
     WHERE new.parent_id IS NULL
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_top = 0);
    SELECT RAISE(ABORT, 'this kind carries no name')
     WHERE length(trim(new.title)) > 0
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_named = 0);
    SELECT RAISE(ABORT, 'this kind needs a name')
     WHERE length(trim(new.title)) = 0
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_unnamed = 0);
  END;

-- trigger entity_kind_rules_on_update on entity
CREATE TRIGGER entity_kind_rules_on_update BEFORE UPDATE OF title, parent_id ON entity
  BEGIN
    SELECT RAISE(ABORT, 'this kind needs a home')
     WHERE new.parent_id IS NULL
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_top = 0);
    SELECT RAISE(ABORT, 'this kind carries no name')
     WHERE length(trim(new.title)) > 0
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_named = 0);
    SELECT RAISE(ABORT, 'this kind needs a name')
     WHERE length(trim(new.title)) = 0
       AND EXISTS (SELECT 1 FROM entity_kind WHERE code = new.kind AND may_be_unnamed = 0);
  END;

-- trigger entity_not_born_in_a_trash on entity
CREATE TRIGGER entity_not_born_in_a_trash BEFORE INSERT ON entity
  WHEN new.deleted_at IS NULL AND new.parent_id IS NOT NULL
   AND EXISTS (SELECT 1 FROM entity h WHERE h.id = new.parent_id AND h.deleted_at IS NOT NULL)
  BEGIN SELECT RAISE(ABORT, 'that home is in the trash: restore it first'); END;

-- trigger entity_not_moved_into_a_trash on entity
CREATE TRIGGER entity_not_moved_into_a_trash BEFORE UPDATE OF parent_id ON entity
  WHEN new.deleted_at IS NULL AND new.parent_id IS NOT NULL
   AND EXISTS (SELECT 1 FROM entity h WHERE h.id = new.parent_id AND h.deleted_at IS NOT NULL)
  BEGIN SELECT RAISE(ABORT, 'that home is in the trash: restore it first'); END;

-- trigger entity_not_restored_into_a_trash on entity
CREATE TRIGGER entity_not_restored_into_a_trash BEFORE UPDATE OF deleted_at ON entity
  WHEN old.deleted_at IS NOT NULL AND new.deleted_at IS NULL
   AND EXISTS (SELECT 1 FROM entity h WHERE h.deleted_at IS NOT NULL AND h.id = new.parent_id)
  BEGIN SELECT RAISE(ABORT, 'that home is in the trash: restore it first'); END;

-- trigger event_edit_clears_its_snooze on event
CREATE TRIGGER event_edit_clears_its_snooze AFTER UPDATE OF starts, ends, timing, zone, rule ON event
  WHEN new.starts IS NOT old.starts OR new.ends IS NOT old.ends OR new.timing IS NOT old.timing
    OR new.zone IS NOT old.zone OR new.rule IS NOT old.rule
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.id AND snoozed_until IS NOT NULL; END;

-- trigger event_with_occurrences_keeps_rule_and_timing on event
CREATE TRIGGER event_with_occurrences_keeps_rule_and_timing BEFORE UPDATE OF rule, timing ON event
  WHEN (new.rule IS NULL OR new.timing IS NOT old.timing)
   AND EXISTS (SELECT 1 FROM occurrence WHERE series_id = old.id)
  BEGIN SELECT RAISE(ABORT, 'an event with occurrence exceptions cannot drop its repeat rule or change timing'); END;

-- trigger exercise_sets_insert on workout_exercise
CREATE TRIGGER exercise_sets_insert BEFORE INSERT ON workout_exercise
WHEN EXISTS (
  SELECT 1 FROM json_each(new.sets) s WHERE s.type <> 'object'
    OR json_type(s.value,'$.done') IS NULL OR json_type(s.value,'$.done') NOT IN ('true','false')
    OR coalesce(json_type(s.value,'$.kg'),'null') NOT IN ('null','integer','real')
    OR json_extract(s.value,'$.kg') NOT BETWEEN 0 AND 100000
    OR coalesce(json_type(s.value,'$.reps'),'null') NOT IN ('null','integer')
    OR json_extract(s.value,'$.reps') NOT BETWEEN 1 AND 100000
    OR (json_extract(s.value,'$.done') AND json_extract(s.value,'$.reps') IS NULL)
)
BEGIN SELECT RAISE(ABORT, 'Check the weight and repetitions in each set.'); END;

-- trigger exercise_sets_update on workout_exercise
CREATE TRIGGER exercise_sets_update BEFORE UPDATE OF sets ON workout_exercise
WHEN EXISTS (
  SELECT 1 FROM json_each(new.sets) s WHERE s.type <> 'object'
    OR json_type(s.value,'$.done') IS NULL OR json_type(s.value,'$.done') NOT IN ('true','false')
    OR coalesce(json_type(s.value,'$.kg'),'null') NOT IN ('null','integer','real')
    OR json_extract(s.value,'$.kg') NOT BETWEEN 0 AND 100000
    OR coalesce(json_type(s.value,'$.reps'),'null') NOT IN ('null','integer')
    OR json_extract(s.value,'$.reps') NOT BETWEEN 1 AND 100000
    OR (json_extract(s.value,'$.done') AND json_extract(s.value,'$.reps') IS NULL)
)
BEGIN SELECT RAISE(ABORT, 'Check the weight and repetitions in each set.'); END;

-- trigger fingerprint_follows_source on source
CREATE TRIGGER fingerprint_follows_source AFTER UPDATE OF entity_id, origin_id, device_id ON source
  WHEN new.entity_id IS NULL
  BEGIN
    UPDATE source_fingerprint SET origin_id = new.origin_id, device_id = new.device_id
     WHERE source_id = new.id;
  END;

-- trigger fingerprint_from_source on source_fingerprint
CREATE TRIGGER fingerprint_from_source AFTER INSERT ON source_fingerprint
  BEGIN
    UPDATE source_fingerprint
       SET (origin_id, device_id) = (SELECT origin_id, device_id FROM source
                                    WHERE id = new.source_id AND entity_id IS NULL)
     WHERE source_id = new.source_id AND fingerprint = new.fingerprint;
  END;

-- trigger fingerprint_matches_source on source_fingerprint
CREATE TRIGGER fingerprint_matches_source BEFORE UPDATE OF source_id, origin_id, device_id ON source_fingerprint
  WHEN (new.origin_id, new.device_id) IS NOT
       (SELECT origin_id, device_id FROM source WHERE id = new.source_id AND entity_id IS NULL)
  BEGIN SELECT RAISE(ABORT, 'fingerprint must match its tombstone'); END;

-- trigger locker_date_edit_clears_its_snooze on locker_item_field
CREATE TRIGGER locker_date_edit_clears_its_snooze AFTER UPDATE OF value_text ON locker_item_field
  WHEN new.kind = 'date' AND new.value_text IS NOT old.value_text
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE field_id = new.id AND snoozed_until IS NOT NULL; END;

-- trigger locker_item_field_matches_builtin_on_insert on locker_item_field
CREATE TRIGGER locker_item_field_matches_builtin_on_insert BEFORE INSERT ON locker_item_field
  WHEN new.field_key IS NOT NULL
   AND NOT EXISTS (
     SELECT 1 FROM locker_builtin_field b
      WHERE b.item_type = new.item_type AND b.field_key = new.field_key
        AND b.kind = new.kind AND b.single = new.single
   )
  BEGIN SELECT RAISE(ABORT, 'a built-in Locker field must match its type''s storage kind and cardinality'); END;

-- trigger locker_item_field_matches_builtin_on_update on locker_item_field
CREATE TRIGGER locker_item_field_matches_builtin_on_update BEFORE UPDATE OF item_type, field_key, kind, single ON locker_item_field
  WHEN new.field_key IS NOT NULL
   AND NOT EXISTS (
     SELECT 1 FROM locker_builtin_field b
      WHERE b.item_type = new.item_type AND b.field_key = new.field_key
        AND b.kind = new.kind AND b.single = new.single
   )
  BEGIN SELECT RAISE(ABORT, 'a built-in Locker field must match its type''s storage kind and cardinality'); END;

-- trigger match_fixed on mention_match
CREATE TRIGGER match_fixed BEFORE UPDATE ON mention_match
  WHEN old.source_id <> new.source_id OR old.token_id <> new.token_id
    OR (old.binding <> new.binding AND NOT (old.binding = 0 AND new.binding = 2))
    OR (old.target_id <> new.target_id AND NOT EXISTS (
      SELECT 1 FROM entity e JOIN entity_kind k ON e.kind = k.code
       WHERE e.id = new.target_id AND k.linkable = 1 AND e.id <> new.source_id))
  BEGIN SELECT RAISE(ABORT, 'replace changed mention bindings together'); END;

-- trigger match_insert on mention_match
CREATE TRIGGER match_insert BEFORE INSERT ON mention_match
  WHEN NOT EXISTS (
    SELECT 1 FROM entity e JOIN mention m ON m.token_id = new.token_id
     WHERE e.id = new.target_id AND e.id <> m.source_id
       AND e.kind IN (SELECT code FROM entity_kind WHERE linkable = 1))
    OR EXISTS (
    SELECT 1 FROM mention_match WHERE token_id = new.token_id AND (new.binding = 1 OR binding = 1))
  BEGIN SELECT RAISE(ABORT, 'cannot mention this item or mix a pick with other targets'); END;

-- trigger measurement_bounds_on_insert on measurement
CREATE TRIGGER measurement_bounds_on_insert BEFORE INSERT ON measurement
  WHEN EXISTS (
    SELECT 1 FROM health_metric m
     WHERE m.code = new.metric
       AND ((m.min_value IS NOT NULL AND (new.manual_value < m.min_value OR new.stated_value < m.min_value))
         OR (m.max_value IS NOT NULL AND (new.manual_value > m.max_value OR new.stated_value > m.max_value)))
  )
  BEGIN SELECT RAISE(ABORT, 'a daily total is outside its metric bounds'); END;

-- trigger measurement_bounds_on_update on measurement
CREATE TRIGGER measurement_bounds_on_update BEFORE UPDATE OF metric, manual_value, stated_value ON measurement
  WHEN EXISTS (
    SELECT 1 FROM health_metric m
     WHERE m.code = new.metric
       AND ((m.min_value IS NOT NULL AND (new.manual_value < m.min_value OR new.stated_value < m.min_value))
         OR (m.max_value IS NOT NULL AND (new.manual_value > m.max_value OR new.stated_value > m.max_value)))
  )
  BEGIN SELECT RAISE(ABORT, 'a daily total is outside its metric bounds'); END;

-- trigger message_forgets_a_deleted_item on message_part
CREATE TRIGGER message_forgets_a_deleted_item AFTER UPDATE OF entity_id ON message_part
  WHEN new.entity_id IS NULL AND old.entity_id IS NOT NULL AND new.part = 'card'
  BEGIN
    UPDATE message SET text = ''
     WHERE thread_id = new.thread_id AND ordinal = new.ordinal AND reply IS NOT NULL;
  END;

-- trigger message_is_not_born_settled on message
CREATE TRIGGER message_is_not_born_settled BEFORE INSERT ON message
  WHEN new.outcome IN ('applied','dismissed','stale','failed')
  BEGIN SELECT RAISE(ABORT, 'a message is proposed before it is settled: it is not born applied, dismissed, stale or failed'); END;

-- trigger message_outcome_settles_once on message
CREATE TRIGGER message_outcome_settles_once BEFORE UPDATE OF outcome ON message
  WHEN new.outcome IS NOT old.outcome
  BEGIN
    SELECT RAISE(ABORT, 'a told answer does not change: only a proposal settles, and once')
     WHERE old.outcome <> 'proposed';
    SELECT RAISE(ABORT, 'a proposal settles as applied, dismissed, stale or failed')
     WHERE new.outcome NOT IN ('applied','dismissed','stale','failed');
  END;

-- trigger occurrence_series_and_interval_on_insert on occurrence
CREATE TRIGGER occurrence_series_and_interval_on_insert BEFORE INSERT ON occurrence
  BEGIN
    SELECT RAISE(ABORT, 'an occurrence exception belongs to a repeating event')
     WHERE NOT EXISTS (SELECT 1 FROM event e WHERE e.id = new.series_id AND e.rule IS NOT NULL);
    SELECT RAISE(ABORT, 'original_start must match the series timing')
     WHERE EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (e.timing = 'zoned' AND (strftime('%Y-%m-%dT%H:%M:%S', new.original_start) IS new.original_start
                                  OR strftime('%Y-%m-%dT%H:%M', new.original_start) IS new.original_start))
         OR (e.timing = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.original_start) IS new.original_start)
         OR (e.timing = 'all-day' AND date(new.original_start) IS new.original_start)
       ));
    SELECT RAISE(ABORT, 'occurrence starts must match its effective timing')
     WHERE new.starts IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (COALESCE(new.timing, e.timing) = 'zoned' AND strftime('%Y-%m-%dT%H:%M:%fZ', new.starts) IS new.starts)
         OR (COALESCE(new.timing, e.timing) = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.starts) IS new.starts)
         OR (COALESCE(new.timing, e.timing) = 'all-day' AND date(new.starts) IS new.starts)
       ));
    SELECT RAISE(ABORT, 'occurrence ends must match its effective timing')
     WHERE new.ends IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (COALESCE(new.timing, e.timing) = 'zoned' AND strftime('%Y-%m-%dT%H:%M:%fZ', new.ends) IS new.ends)
         OR (COALESCE(new.timing, e.timing) = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.ends) IS new.ends)
         OR (COALESCE(new.timing, e.timing) = 'all-day' AND date(new.ends) IS new.ends)
       ));
    SELECT RAISE(ABORT, 'occurrence ends cannot precede its effective start')
     WHERE new.ends IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id
         AND (new.starts IS NOT NULL OR (e.timing <> 'zoned' AND (new.timing IS NULL OR new.timing = e.timing)))
         AND new.ends < COALESCE(new.starts, new.original_start));
  END;

-- trigger occurrence_series_and_interval_on_update on occurrence
CREATE TRIGGER occurrence_series_and_interval_on_update BEFORE UPDATE ON occurrence
  BEGIN
    SELECT RAISE(ABORT, 'an occurrence exception belongs to a repeating event')
     WHERE NOT EXISTS (SELECT 1 FROM event e WHERE e.id = new.series_id AND e.rule IS NOT NULL);
    SELECT RAISE(ABORT, 'original_start must match the series timing')
     WHERE EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (e.timing = 'zoned' AND (strftime('%Y-%m-%dT%H:%M:%S', new.original_start) IS new.original_start
                                  OR strftime('%Y-%m-%dT%H:%M', new.original_start) IS new.original_start))
         OR (e.timing = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.original_start) IS new.original_start)
         OR (e.timing = 'all-day' AND date(new.original_start) IS new.original_start)
       ));
    SELECT RAISE(ABORT, 'occurrence starts must match its effective timing')
     WHERE new.starts IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (COALESCE(new.timing, e.timing) = 'zoned' AND strftime('%Y-%m-%dT%H:%M:%fZ', new.starts) IS new.starts)
         OR (COALESCE(new.timing, e.timing) = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.starts) IS new.starts)
         OR (COALESCE(new.timing, e.timing) = 'all-day' AND date(new.starts) IS new.starts)
       ));
    SELECT RAISE(ABORT, 'occurrence ends must match its effective timing')
     WHERE new.ends IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id AND NOT (
         (COALESCE(new.timing, e.timing) = 'zoned' AND strftime('%Y-%m-%dT%H:%M:%fZ', new.ends) IS new.ends)
         OR (COALESCE(new.timing, e.timing) = 'floating' AND strftime('%Y-%m-%dT%H:%M', new.ends) IS new.ends)
         OR (COALESCE(new.timing, e.timing) = 'all-day' AND date(new.ends) IS new.ends)
       ));
    SELECT RAISE(ABORT, 'occurrence ends cannot precede its effective start')
     WHERE new.ends IS NOT NULL AND EXISTS (
       SELECT 1 FROM event e WHERE e.id = new.series_id
         AND (new.starts IS NOT NULL OR (e.timing <> 'zoned' AND (new.timing IS NULL OR new.timing = e.timing)))
         AND new.ends < COALESCE(new.starts, new.original_start));
  END;

-- trigger person_cadence_edit_clears_its_snooze on person
CREATE TRIGGER person_cadence_edit_clears_its_snooze AFTER UPDATE OF cadence_days, last_touch_at ON person
  WHEN new.cadence_days IS NOT old.cadence_days OR new.last_touch_at IS NOT old.last_touch_at
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.id AND cadence_from IS NOT NULL AND snoozed_until IS NOT NULL; END;

-- trigger person_date_edit_clears_its_snooze on person_date
CREATE TRIGGER person_date_edit_clears_its_snooze AFTER UPDATE OF date ON person_date
  WHEN new.date IS NOT old.date
  BEGIN
    UPDATE reminder SET snoozed_until = NULL WHERE date_id = new.id AND snoozed_until IS NOT NULL;
    DELETE FROM birthday_snooze WHERE person_id = new.person_id
      AND EXISTS (SELECT 1 FROM person_date_kind WHERE code = new.kind AND single = 1);
  END;

-- trigger person_date_single_kind_once on person_date
CREATE TRIGGER person_date_single_kind_once BEFORE INSERT ON person_date
  WHEN EXISTS (SELECT 1 FROM person_date_kind WHERE code = new.kind AND single = 1)
   AND EXISTS (SELECT 1 FROM person_date WHERE person_id = new.person_id AND kind = new.kind)
  BEGIN SELECT RAISE(ABORT, 'a person holds at most one date of this kind'); END;

-- trigger person_date_single_kind_once_on_update on person_date
CREATE TRIGGER person_date_single_kind_once_on_update BEFORE UPDATE OF person_id, kind ON person_date
  WHEN (new.person_id IS NOT old.person_id OR new.kind IS NOT old.kind)
   AND EXISTS (SELECT 1 FROM person_date_kind WHERE code = new.kind AND single = 1)
   AND EXISTS (SELECT 1 FROM person_date WHERE person_id = new.person_id AND kind = new.kind AND id <> old.id)
  BEGIN SELECT RAISE(ABORT, 'a person holds at most one date of this kind'); END;

-- trigger person_without_a_cadence_has_no_cadence_reminder on person
CREATE TRIGGER person_without_a_cadence_has_no_cadence_reminder AFTER UPDATE OF cadence_days ON person
  WHEN new.cadence_days IS NULL AND old.cadence_days IS NOT NULL
  BEGIN DELETE FROM reminder WHERE entity_id = new.id AND cadence_from IS NOT NULL; END;

-- trigger photo_lineage_is_acyclic on photo
CREATE TRIGGER photo_lineage_is_acyclic BEFORE UPDATE OF edited_from ON photo
  WHEN new.edited_from IS NOT NULL
  BEGIN
    SELECT RAISE(ABORT, 'that photograph is already an edit of this one: lineage has no loops')
     WHERE EXISTS (
       WITH RECURSIVE ancestors(id) AS (
         SELECT new.edited_from
         UNION
         SELECT p.edited_from FROM photo p JOIN ancestors a ON p.id = a.id WHERE p.edited_from IS NOT NULL)
       SELECT 1 FROM ancestors WHERE id = new.id);
  END;

-- trigger reading_bounds_insert on reading
CREATE TRIGGER reading_bounds_insert BEFORE INSERT ON reading
  WHEN EXISTS (
    SELECT 1 FROM health_metric WHERE code = new.metric
       AND (new.value < min_value OR new.value > max_value))
  BEGIN SELECT RAISE(ABORT, 'reading outside declared bounds'); END;

-- trigger reading_bounds_update on reading
CREATE TRIGGER reading_bounds_update BEFORE UPDATE OF metric, value ON reading
  WHEN EXISTS (
    SELECT 1 FROM health_metric WHERE code = new.metric
       AND (new.value < min_value OR new.value > max_value))
  BEGIN SELECT RAISE(ABORT, 'reading outside declared bounds'); END;

-- trigger reminder_edit_needs_a_cadence on reminder
CREATE TRIGGER reminder_edit_needs_a_cadence BEFORE UPDATE OF entity_id, cadence_from ON reminder
  WHEN new.cadence_from IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM person WHERE id = new.entity_id AND cadence_days IS NOT NULL AND id IS NOT (SELECT self_id FROM vault))
  BEGIN SELECT RAISE(ABORT, 'Choose how often to keep in touch first.'); END;

-- trigger reminder_lead_change_clears_the_snooze on reminder
CREATE TRIGGER reminder_lead_change_clears_the_snooze AFTER UPDATE OF offset_min ON reminder
  WHEN new.offset_min <> old.offset_min
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.entity_id AND ifnull(date_id, x'') = ifnull(new.date_id, x'') AND ifnull(field_id, x'') = ifnull(new.field_id, x'') AND snoozed_until IS NOT NULL; END;

-- trigger reminder_lead_edit_clears_the_snooze on reminder
CREATE TRIGGER reminder_lead_edit_clears_the_snooze AFTER INSERT ON reminder
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.entity_id AND ifnull(date_id, x'') = ifnull(new.date_id, x'') AND ifnull(field_id, x'') = ifnull(new.field_id, x'') AND snoozed_until IS NOT NULL; END;

-- trigger reminder_lead_removal_clears_the_snooze on reminder
CREATE TRIGGER reminder_lead_removal_clears_the_snooze AFTER DELETE ON reminder
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = old.entity_id AND ifnull(date_id, x'') = ifnull(old.date_id, x'') AND ifnull(field_id, x'') = ifnull(old.field_id, x'') AND snoozed_until IS NOT NULL; END;

-- trigger reminder_needs_a_cadence on reminder
CREATE TRIGGER reminder_needs_a_cadence BEFORE INSERT ON reminder
  WHEN new.cadence_from IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM person WHERE id = new.entity_id AND cadence_days IS NOT NULL AND id IS NOT (SELECT self_id FROM vault))
  BEGIN SELECT RAISE(ABORT, 'Choose how often to keep in touch first.'); END;

-- trigger reminder_needs_a_due on reminder
CREATE TRIGGER reminder_needs_a_due BEFORE INSERT ON reminder
  WHEN EXISTS (SELECT 1 FROM task WHERE id = new.entity_id AND due IS NULL)
  BEGIN SELECT RAISE(ABORT, 'a reminder counts back from a due date: this task has none'); END;

-- trigger reminder_needs_an_expiry on reminder
CREATE TRIGGER reminder_needs_an_expiry BEFORE INSERT ON reminder
  WHEN EXISTS (SELECT 1 FROM document WHERE id = new.entity_id AND expires_on IS NULL)
  BEGIN SELECT RAISE(ABORT, 'a reminder counts back from an expiry date: this document has none'); END;

-- trigger retain_renamed_match on entity
CREATE TRIGGER retain_renamed_match AFTER UPDATE OF title ON entity WHEN old.title <> new.title
  BEGIN UPDATE mention_match SET binding = 2 WHERE target_id = new.id AND binding = 0; END;

-- trigger revision_blob_is_history on revision_blob
CREATE TRIGGER revision_blob_is_history BEFORE UPDATE ON revision_blob
  BEGIN SELECT RAISE(ABORT, 'a revision is history'); END;

-- trigger revision_is_history on revision
CREATE TRIGGER revision_is_history
  BEFORE UPDATE OF entity_id, seq, at, actor, origin_id, operation_id, cause, shape, state, body, autosave ON revision
  BEGIN SELECT RAISE(ABORT, 'a revision is history'); END;

-- trigger source_never_moves_to_the_owner on source
CREATE TRIGGER source_never_moves_to_the_owner BEFORE UPDATE OF entity_id ON source
  WHEN new.entity_id IS NOT NULL AND new.entity_id IS (SELECT self_id FROM vault)
  BEGIN SELECT RAISE(ABORT, 'a source never names the vault''s owner'); END;

-- trigger source_never_names_the_owner on source
CREATE TRIGGER source_never_names_the_owner BEFORE INSERT ON source
  WHEN new.entity_id IS NOT NULL AND new.entity_id IS (SELECT self_id FROM vault)
  BEGIN SELECT RAISE(ABORT, 'a source never names the vault''s owner'); END;

-- trigger source_tombstone_is_final on source
CREATE TRIGGER source_tombstone_is_final BEFORE UPDATE OF entity_id ON source
  WHEN old.entity_id IS NULL AND new.entity_id IS NOT NULL
  BEGIN SELECT RAISE(ABORT, 'a purged row''s source never takes a row again'); END;

-- trigger task_edit_clears_its_snooze on task
CREATE TRIGGER task_edit_clears_its_snooze AFTER UPDATE OF due, rule, status ON task
  WHEN new.due IS NOT old.due OR new.rule IS NOT old.rule OR (new.status IS NOT old.status AND new.status <> 'open')
  BEGIN UPDATE reminder SET snoozed_until = NULL WHERE entity_id = new.id AND snoozed_until IS NOT NULL; END;

-- trigger task_leaves_its_section_with_its_list on entity
CREATE TRIGGER task_leaves_its_section_with_its_list AFTER UPDATE OF parent_id ON entity
  WHEN new.parent_id IS NOT old.parent_id
  BEGIN UPDATE task SET section_id = NULL WHERE id = new.id AND section_id IS NOT NULL; END;

-- trigger task_one_level_of_subtasks on entity
CREATE TRIGGER task_one_level_of_subtasks BEFORE INSERT ON entity
  WHEN new.parent_id IS NOT NULL
   AND EXISTS (SELECT 1 FROM home_shape WHERE kind = new.kind AND home_kind = new.parent_kind AND shallow = 1)
   AND EXISTS (SELECT 1 FROM entity p JOIN home_shape h ON h.kind = p.kind AND h.home_kind = p.parent_kind AND h.shallow = 1
                WHERE p.id = new.parent_id)
  BEGIN SELECT RAISE(ABORT, 'a subtask cannot have subtasks of its own'); END;

-- trigger task_one_level_of_subtasks_on_update on entity
CREATE TRIGGER task_one_level_of_subtasks_on_update BEFORE UPDATE OF parent_id ON entity
  WHEN new.parent_id IS NOT NULL
   AND EXISTS (SELECT 1 FROM home_shape WHERE kind = new.kind AND home_kind = new.parent_kind AND shallow = 1)
   AND (EXISTS (SELECT 1 FROM entity p JOIN home_shape h ON h.kind = p.kind AND h.home_kind = p.parent_kind AND h.shallow = 1
                 WHERE p.id = new.parent_id)
        OR EXISTS (SELECT 1 FROM entity c JOIN home_shape h ON h.kind = c.kind AND h.home_kind = c.parent_kind AND h.shallow = 1
                    WHERE c.parent_id = new.id))
  BEGIN SELECT RAISE(ABORT, 'a subtask cannot have subtasks of its own'); END;

-- trigger task_place_edit_clears_its_snooze on task
CREATE TRIGGER task_place_edit_clears_its_snooze
  AFTER UPDATE OF location_lat, location_lon, location_radius_m, location_proximity, status ON task
  WHEN old.place_snoozed_until IS NOT NULL AND (new.status <> 'open'
    OR new.location_lat IS NOT old.location_lat OR new.location_lon IS NOT old.location_lon
    OR new.location_radius_m IS NOT old.location_radius_m OR new.location_proximity IS NOT old.location_proximity)
  BEGIN UPDATE task SET place_snoozed_until = NULL WHERE id = new.id; END;

-- trigger task_section_is_its_lists on task
CREATE TRIGGER task_section_is_its_lists BEFORE INSERT ON task
  WHEN new.section_id IS NOT NULL AND NOT EXISTS (
    SELECT 1 FROM task_section s JOIN entity e ON e.id = new.id
     WHERE s.id = new.section_id AND s.list_id IS e.parent_id)
  BEGIN SELECT RAISE(ABORT, 'that section is not in the list this task is in'); END;

-- trigger task_section_is_its_lists_on_update on task
CREATE TRIGGER task_section_is_its_lists_on_update BEFORE UPDATE OF section_id ON task
  WHEN new.section_id IS NOT NULL AND new.section_id IS NOT old.section_id AND NOT EXISTS (
    SELECT 1 FROM task_section s JOIN entity e ON e.id = new.id
     WHERE s.id = new.section_id AND s.list_id IS e.parent_id)
  BEGIN SELECT RAISE(ABORT, 'that section is not in the list this task is in'); END;

-- trigger task_without_a_due_has_no_reminders on task
CREATE TRIGGER task_without_a_due_has_no_reminders AFTER UPDATE OF due ON task
  WHEN new.due IS NULL
  BEGIN DELETE FROM reminder WHERE entity_id = new.id; END;

-- trigger transfer_legs_are_valid_on_insert on transfer
CREATE TRIGGER transfer_legs_are_valid_on_insert BEFORE INSERT ON transfer
  BEGIN
    SELECT RAISE(ABORT, 'a transaction can belong to at most one transfer')
     WHERE EXISTS (SELECT 1 FROM transfer WHERE outflow_id = new.inflow_id OR inflow_id = new.outflow_id);
    SELECT RAISE(ABORT, 'a transfer joins a negative outflow and a positive inflow on distinct accounts')
     WHERE NOT EXISTS (
       SELECT 1 FROM txn o JOIN txn i ON i.id = new.inflow_id
        WHERE o.id = new.outflow_id
          AND o.amount_minor < 0
          AND i.amount_minor > 0
          AND o.account_id <> i.account_id);
  END;

-- trigger transfer_legs_are_valid_on_update on transfer
CREATE TRIGGER transfer_legs_are_valid_on_update BEFORE UPDATE ON transfer
  BEGIN
    SELECT RAISE(ABORT, 'a transaction can belong to at most one transfer')
     WHERE EXISTS (
       SELECT 1 FROM transfer
        WHERE (outflow_id = new.inflow_id OR inflow_id = new.outflow_id)
          AND NOT (outflow_id = old.outflow_id AND inflow_id = old.inflow_id));
    SELECT RAISE(ABORT, 'a transfer joins a negative outflow and a positive inflow on distinct accounts')
     WHERE NOT EXISTS (
       SELECT 1 FROM txn o JOIN txn i ON i.id = new.inflow_id
        WHERE o.id = new.outflow_id
          AND o.amount_minor < 0
          AND i.amount_minor > 0
          AND o.account_id <> i.account_id);
  END;

-- trigger txn_entered_only_becomes_a_statement on txn
CREATE TRIGGER txn_entered_only_becomes_a_statement BEFORE UPDATE OF entered ON txn
  WHEN new.entered <> old.entered AND NOT (old.entered = 'hand' AND new.entered = 'statement')
  BEGIN SELECT RAISE(ABORT, 'a line''s origin never changes but a hand line confirmed as a statement line'); END;

-- trigger txn_in_a_transfer_keeps_its_account_and_direction on txn
CREATE TRIGGER txn_in_a_transfer_keeps_its_account_and_direction BEFORE UPDATE OF account_id, amount_minor ON txn
  WHEN EXISTS (SELECT 1 FROM transfer WHERE outflow_id = old.id OR inflow_id = old.id)
   AND (new.account_id IS NOT old.account_id
        OR (new.amount_minor < 0) IS NOT (old.amount_minor < 0)
        OR new.amount_minor = 0)
  BEGIN SELECT RAISE(ABORT, 'a line in a transfer keeps its account and its direction: unlink the transfer first'); END;

-- trigger txn_match_dismissal_is_a_hand_line_against_a_statement_line on txn_match_dismissal
CREATE TRIGGER txn_match_dismissal_is_a_hand_line_against_a_statement_line BEFORE INSERT ON txn_match_dismissal
  WHEN NOT EXISTS (SELECT 1 FROM txn h JOIN txn s ON s.account_id = h.account_id
                    WHERE h.id = new.hand_id AND h.entered = 'hand'
                      AND s.id = new.statement_id AND s.entered = 'statement')
  BEGIN SELECT RAISE(ABORT, 'a dismissal is a hand line against a statement line of one account'); END;

-- view container on container
CREATE VIEW container AS
  SELECT id, kind, kind_domain, color, color_domain, icon, cover_photo_id, position
    FROM grouping WHERE is_label = 0;
