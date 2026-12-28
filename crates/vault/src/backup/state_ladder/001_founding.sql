
CREATE TABLE gateway (
  catalog_id BLOB CHECK(catalog_id IS NULL OR length(catalog_id)=16),
  catalog_sequence INTEGER NOT NULL DEFAULT 0 CHECK(catalog_sequence>=0),
  catalog_hash BLOB CHECK(catalog_hash IS NULL OR length(catalog_hash)=32),
  gateway_id      TEXT PRIMARY KEY CHECK (length(gateway_id) BETWEEN 1 AND 64),
  addrs           TEXT NOT NULL,
  relay_url       TEXT CHECK (relay_url IS NULL OR length(relay_url) > 0),
  relay_custom    INTEGER NOT NULL DEFAULT 0 CHECK (relay_custom IN (0, 1) AND (relay_custom = 0 OR relay_url IS NOT NULL)),
  label           TEXT NOT NULL,
  epoch           INTEGER NOT NULL CHECK (epoch >= 1),
  generation      INTEGER NOT NULL DEFAULT 0 CHECK (generation >= 0),
  acked_writes    INTEGER NOT NULL DEFAULT 0 CHECK (acked_writes >= 0),
  incarnation BLOB CHECK(incarnation IS NULL OR length(incarnation)=16),
  incarnation_conf BLOB CHECK(incarnation_conf IS NULL OR length(incarnation_conf)=32),
  conf            BLOB CHECK (conf IS NULL OR length(conf) = 32),
  conf_ms         INTEGER,
  reach           TEXT NOT NULL DEFAULT 'ok' CHECK (reach IN
                    ('ok', 'unreachable', 'untrusted', 'too_old', 'pair_again', 'moved', 'frozen', 'busy')),
  moved_epoch     INTEGER CHECK ((reach = 'moved') = (moved_epoch IS NOT NULL)),
  reach_ms        INTEGER,
  paired_ms       INTEGER NOT NULL,
  sample_counter  INTEGER NOT NULL DEFAULT 0 CHECK (sample_counter >= 0),
  scrub_cursor    BLOB CHECK (scrub_cursor IS NULL OR length(scrub_cursor) = 32),
  regressed           INTEGER NOT NULL DEFAULT 0 CHECK (regressed IN (0, 1)),
  collected_ms        INTEGER NOT NULL DEFAULT 0 CHECK (collected_ms >= 0),
  held_count          INTEGER NOT NULL DEFAULT 0 CHECK (held_count >= 0),
  held_purge_at_ms    INTEGER CHECK (held_purge_at_ms IS NULL OR held_purge_at_ms >= 0),
  refusal_code        INTEGER,
  damaged_flag        INTEGER NOT NULL DEFAULT 0 CHECK (damaged_flag IN (0, 1)),
  sample_checked      INTEGER NOT NULL DEFAULT 0 CHECK (sample_checked >= 0),
  sample_of           INTEGER NOT NULL DEFAULT 0 CHECK (sample_of >= 0),
  manifest_unreadable INTEGER NOT NULL DEFAULT 0 CHECK (manifest_unreadable IN (0, 1)),
  discovery_slot      INTEGER CHECK (discovery_slot IS NULL OR discovery_slot = 0),
  discovery_dirty     INTEGER NOT NULL DEFAULT 1 CHECK (discovery_dirty IN (0, 1)),
  discovery_published_ms INTEGER CHECK (discovery_published_ms IS NULL OR discovery_published_ms >= 0),
  claim_owed          INTEGER NOT NULL DEFAULT 0 CHECK (claim_owed IN (0, 1)),
  claim_sent          INTEGER NOT NULL DEFAULT 0 CHECK (claim_sent IN (0, 1)),
  writer_token        BLOB CHECK (writer_token IS NULL OR length(writer_token) = 32),
  checked_ms          INTEGER CHECK (checked_ms IS NULL OR checked_ms >= 0),
  checked_head        BLOB CHECK (checked_head IS NULL OR length(checked_head) = 32),
  checked_bytes       INTEGER NOT NULL DEFAULT 0 CHECK (checked_bytes >= 0),
  readback_ms INTEGER NOT NULL DEFAULT 0 CHECK(readback_ms>=0),
  verdict_ms          INTEGER NOT NULL DEFAULT 0 CHECK (verdict_ms >= 0),
  verdict_damaged     INTEGER NOT NULL DEFAULT 0 CHECK (verdict_damaged IN (0, 1)),
  CHECK ((conf IS NULL) = (conf_ms IS NULL))
) STRICT;
CREATE UNIQUE INDEX gateway_singleton ON gateway((1));
CREATE UNIQUE INDEX gateway_discovery_slot ON gateway(discovery_slot) WHERE discovery_slot IS NOT NULL;

CREATE TABLE node (
  name      BLOB PRIMARY KEY CHECK (length(name) = 32),
  plaintext BLOB NOT NULL CHECK (length(plaintext) BETWEEN 1 AND 131072)
) STRICT, WITHOUT ROWID;



CREATE TABLE local_bytes (
  seq    INTEGER PRIMARY KEY AUTOINCREMENT,
  hash   BLOB NOT NULL CHECK (length(hash) = 32),
  source TEXT NOT NULL CHECK (source IN ('os', 'store')),
  ref    TEXT NOT NULL DEFAULT '' CHECK ((source = 'os') = (ref <> '')),
  edited INTEGER NOT NULL DEFAULT 0 CHECK (edited IN (0, 1) AND (edited = 0 OR source = 'os')),
  UNIQUE (hash, source, ref)
) STRICT;
CREATE INDEX local_bytes_by_hash ON local_bytes(hash, seq DESC);



CREATE TABLE dirty_range (
  range_index INTEGER PRIMARY KEY CHECK (range_index >= 0),
  noted_ms    INTEGER NOT NULL CHECK (noted_ms >= 0)
) STRICT;




CREATE TABLE undone (
  gateway_id TEXT NOT NULL REFERENCES gateway (gateway_id) ON DELETE CASCADE,
  name       BLOB NOT NULL CHECK (length(name) = 32),
  until_ms   INTEGER NOT NULL,
  PRIMARY KEY (gateway_id, name)
) STRICT, WITHOUT ROWID;

CREATE TABLE pinned_checkpoint (
  gateway_id TEXT NOT NULL REFERENCES gateway (gateway_id) ON DELETE CASCADE,
  root_name  BLOB NOT NULL CHECK (length(root_name) = 32),
  noted_ms   INTEGER NOT NULL CHECK (noted_ms >= 0),
  PRIMARY KEY (gateway_id, root_name)
) STRICT, WITHOUT ROWID;

CREATE TABLE forgotten_gateway (
  slot        INTEGER PRIMARY KEY CHECK (slot = 0),
  label       TEXT NOT NULL,
  last_ack_ms INTEGER CHECK (last_ack_ms IS NULL OR last_ack_ms >= 0)
) STRICT;

CREATE TABLE discovery_removal (
  slot INTEGER PRIMARY KEY CHECK (slot = 0),
  gateway_id TEXT NOT NULL
) STRICT;





CREATE TABLE sync_meta (
 id INTEGER PRIMARY KEY CHECK (id = 1),
 applied_vault_writes INTEGER NOT NULL DEFAULT 0 CHECK (applied_vault_writes >= 0),
 reconciled_writes_floor INTEGER NOT NULL DEFAULT 0 CHECK (reconciled_writes_floor >= 0),
 db_accumulator BLOB NOT NULL DEFAULT (zeroblob(32)) CHECK (length(db_accumulator) = 32),
 saved_disk_mark BLOB CHECK (saved_disk_mark IS NULL OR length(saved_disk_mark) = 32),
 wal_salt1 INTEGER,
 wal_salt2 INTEGER,
 wal_consumed_frames INTEGER NOT NULL DEFAULT 0 CHECK (wal_consumed_frames >= 0),
 newest_root BLOB CHECK (newest_root IS NULL OR length(newest_root) = 32),
 newest_writes INTEGER NOT NULL DEFAULT 0 CHECK (newest_writes >= 0),
 newest_taken_at_ms INTEGER NOT NULL DEFAULT 0 CHECK (newest_taken_at_ms >= 0),
 exclude_videos INTEGER NOT NULL DEFAULT 0 CHECK (exclude_videos IN (0,1)),
 discovery_pending INTEGER NOT NULL DEFAULT 0 CHECK (discovery_pending >= 0),
 discovery_video_pending INTEGER NOT NULL DEFAULT 0 CHECK(discovery_video_pending>=0),
 policy_manual INTEGER CHECK(policy_manual IS NULL OR policy_manual IN(0,1)),
 policy_asked INTEGER CHECK(policy_asked IS NULL OR policy_asked IN(0,1)),
 policy_metered INTEGER CHECK(policy_metered IS NULL OR policy_metered IN(0,1)),
 policy_photos_cellular INTEGER CHECK(policy_photos_cellular IS NULL OR policy_photos_cellular IN(0,1)),
 policy_public_relay INTEGER CHECK(policy_public_relay IS NULL OR policy_public_relay IN(0,1)),
 library_oldest INTEGER NOT NULL DEFAULT 0 CHECK(library_oldest IN(0,1)),
 library_read INTEGER NOT NULL DEFAULT 0 CHECK(library_read IN(0,1,2)),
 library_newest_credit INTEGER NOT NULL DEFAULT 67108864 CHECK(library_newest_credit<=67108864),
 library_oldest_credit INTEGER NOT NULL DEFAULT 16777216 CHECK(library_oldest_credit<=16777216)
) STRICT;
INSERT INTO sync_meta(id) VALUES (1);

CREATE TABLE blob_owner (
 owner_id BLOB NOT NULL CHECK (length(owner_id) = 16),
 slot TEXT NOT NULL CHECK (length(slot) > 0),
 hash BLOB NOT NULL CHECK (length(hash) = 32),
 owner_kind INTEGER NOT NULL CHECK (owner_kind BETWEEN 0 AND 7),
 media_type TEXT NOT NULL,
 is_video INTEGER NOT NULL CHECK (is_video IN (0,1)),
 is_sealed INTEGER NOT NULL CHECK (is_sealed IN (0,1) AND (is_sealed = 0 OR is_video = 0)),
 priority_ts_ms INTEGER NOT NULL,
 PRIMARY KEY(owner_id,slot,hash)
) STRICT, WITHOUT ROWID;
CREATE INDEX blob_owner_by_hash ON blob_owner(hash);
CREATE INDEX blob_owner_photo_parts ON blob_owner(owner_id,hash)
 WHERE owner_kind=2 AND slot IN ('motion','companion');

CREATE TABLE blob_state (
 hash BLOB PRIMARY KEY CHECK (length(hash) = 32),
 size INTEGER NOT NULL CHECK (size >= 0),
 tier INTEGER NOT NULL CHECK (tier IN (0,1,2)),
 must_backup INTEGER NOT NULL CHECK (must_backup IN (0,1)),
 forbid_metered INTEGER NOT NULL CHECK (forbid_metered IN (0,1)),
 photos INTEGER NOT NULL DEFAULT 0 CHECK (photos >= 0),
 priority_ts_ms INTEGER NOT NULL,
 gateway_confirmed INTEGER NOT NULL DEFAULT 0 CHECK (gateway_confirmed IN (0,1)),
 restore_pending INTEGER NOT NULL DEFAULT 0 CHECK(restore_pending IN(0,1)),
 source_kind INTEGER NOT NULL DEFAULT 2 CHECK (source_kind IN (0,1,2)),
 os_locator TEXT,
 wait_reason INTEGER NOT NULL DEFAULT 0 CHECK (wait_reason >= 0),
 retry_after_ms INTEGER NOT NULL DEFAULT 0 CHECK (retry_after_ms >= 0),
 attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0)
) STRICT, WITHOUT ROWID;
CREATE INDEX idx_blob_ready ON blob_state(tier ASC,priority_ts_ms DESC,hash)
 WHERE gateway_confirmed = 0 AND must_backup = 1 AND wait_reason = 0;
CREATE INDEX idx_blob_retry ON blob_state(retry_after_ms ASC)
 WHERE gateway_confirmed = 0 AND must_backup = 1 AND retry_after_ms > 0;
CREATE INDEX idx_blob_oldest ON blob_state(tier,priority_ts_ms,hash)
 WHERE gateway_confirmed = 0 AND must_backup = 1;
CREATE INDEX idx_blob_absent ON blob_state(tier,hash)
 WHERE gateway_confirmed = 0 AND source_kind = 2 AND wait_reason = 5;
CREATE INDEX idx_blob_ready_small ON blob_state(tier,priority_ts_ms DESC,hash)
 WHERE gateway_confirmed = 0 AND must_backup = 1 AND wait_reason = 0 AND size<=4194304;

CREATE TABLE sync_stats (
 tier INTEGER PRIMARY KEY CHECK (tier IN (0,1,2)),
 total INTEGER NOT NULL DEFAULT 0 CHECK (total >= 0),
 held INTEGER NOT NULL DEFAULT 0 CHECK (held >= 0),
 total_bytes INTEGER NOT NULL DEFAULT 0 CHECK (total_bytes >= 0),
 held_bytes INTEGER NOT NULL DEFAULT 0 CHECK (held_bytes >= 0),
 photos INTEGER NOT NULL DEFAULT 0 CHECK (photos >= 0),
 photos_held INTEGER NOT NULL DEFAULT 0 CHECK (photos_held >= 0),
 forbid_metered INTEGER NOT NULL DEFAULT 0 CHECK (forbid_metered >= 0),
 os_pending INTEGER NOT NULL DEFAULT 0 CHECK (os_pending >= 0),
 local_count INTEGER NOT NULL DEFAULT 0 CHECK(local_count>=0),
 waiting_wifi INTEGER NOT NULL DEFAULT 0 CHECK(waiting_wifi>=0),
 waiting_direct INTEGER NOT NULL DEFAULT 0 CHECK(waiting_direct>=0),
 waiting_cloud INTEGER NOT NULL DEFAULT 0 CHECK(waiting_cloud>=0),
 waiting_unreadable INTEGER NOT NULL DEFAULT 0 CHECK(waiting_unreadable>=0),
 excluded_count INTEGER NOT NULL DEFAULT 0 CHECK (excluded_count >= 0),
 excluded_bytes INTEGER NOT NULL DEFAULT 0 CHECK (excluded_bytes >= 0)
) STRICT;
INSERT INTO sync_stats(tier) VALUES(0),(1),(2);
CREATE TRIGGER blob_state_stats_insert AFTER INSERT ON blob_state BEGIN
 UPDATE sync_stats SET total=total+new.must_backup,
 held=held+new.must_backup*new.gateway_confirmed,
 total_bytes=total_bytes+new.size*new.must_backup,
 held_bytes=held_bytes+new.size*new.must_backup*new.gateway_confirmed,
 photos=photos+new.must_backup*new.photos,
 photos_held=photos_held+new.must_backup*new.photos*new.gateway_confirmed,
 forbid_metered=forbid_metered+new.must_backup*new.forbid_metered*(1-new.gateway_confirmed),
 os_pending=os_pending+new.must_backup*(1-new.gateway_confirmed)*(new.source_kind=1 AND new.wait_reason IN(0,4)),
 waiting_wifi=waiting_wifi+new.must_backup*(1-new.gateway_confirmed)*(new.wait_reason=10),
 waiting_direct=waiting_direct+new.must_backup*(1-new.gateway_confirmed)*(new.wait_reason=11),
 waiting_cloud=waiting_cloud+new.must_backup*(1-new.gateway_confirmed)*(new.wait_reason=2),
 waiting_unreadable=waiting_unreadable+new.must_backup*(1-new.gateway_confirmed)*(new.wait_reason=1),
 local_count=local_count+new.must_backup*(new.source_kind<>2),
 excluded_count=excluded_count+(1-new.must_backup),
 excluded_bytes=excluded_bytes+new.size*(1-new.must_backup) WHERE tier=new.tier;
END;
CREATE TRIGGER blob_state_stats_delete AFTER DELETE ON blob_state BEGIN
 UPDATE sync_stats SET total=total-old.must_backup,
 held=held-old.must_backup*old.gateway_confirmed,
 total_bytes=total_bytes-old.size*old.must_backup,
 held_bytes=held_bytes-old.size*old.must_backup*old.gateway_confirmed,
 photos=photos-old.must_backup*old.photos,
 photos_held=photos_held-old.must_backup*old.photos*old.gateway_confirmed,
 forbid_metered=forbid_metered-old.must_backup*old.forbid_metered*(1-old.gateway_confirmed),
 os_pending=os_pending-old.must_backup*(1-old.gateway_confirmed)*(old.source_kind=1 AND old.wait_reason IN(0,4)),
 waiting_wifi=waiting_wifi-old.must_backup*(1-old.gateway_confirmed)*(old.wait_reason=10),
 waiting_direct=waiting_direct-old.must_backup*(1-old.gateway_confirmed)*(old.wait_reason=11),
 waiting_cloud=waiting_cloud-old.must_backup*(1-old.gateway_confirmed)*(old.wait_reason=2),
 waiting_unreadable=waiting_unreadable-old.must_backup*(1-old.gateway_confirmed)*(old.wait_reason=1),
 local_count=local_count-old.must_backup*(old.source_kind<>2),
 excluded_count=excluded_count-(1-old.must_backup),
 excluded_bytes=excluded_bytes-old.size*(1-old.must_backup) WHERE tier=old.tier;
END;
CREATE TRIGGER blob_state_stats_update AFTER UPDATE ON blob_state BEGIN
 UPDATE sync_stats SET total=total-old.must_backup,
 held=held-old.must_backup*old.gateway_confirmed,
 total_bytes=total_bytes-old.size*old.must_backup,
 held_bytes=held_bytes-old.size*old.must_backup*old.gateway_confirmed,
 photos=photos-old.must_backup*old.photos,
 photos_held=photos_held-old.must_backup*old.photos*old.gateway_confirmed,
 forbid_metered=forbid_metered-old.must_backup*old.forbid_metered*(1-old.gateway_confirmed),
 os_pending=os_pending-old.must_backup*(1-old.gateway_confirmed)*(old.source_kind=1 AND old.wait_reason IN(0,4)),
 waiting_wifi=waiting_wifi-old.must_backup*(1-old.gateway_confirmed)*(old.wait_reason=10),
 waiting_direct=waiting_direct-old.must_backup*(1-old.gateway_confirmed)*(old.wait_reason=11),
 waiting_cloud=waiting_cloud-old.must_backup*(1-old.gateway_confirmed)*(old.wait_reason=2),
 waiting_unreadable=waiting_unreadable-old.must_backup*(1-old.gateway_confirmed)*(old.wait_reason=1),
 local_count=local_count-old.must_backup*(old.source_kind<>2),
 excluded_count=excluded_count-(1-old.must_backup),
 excluded_bytes=excluded_bytes-old.size*(1-old.must_backup) WHERE tier=old.tier;
 UPDATE sync_stats SET total=total+new.must_backup,
 held=held+new.must_backup*new.gateway_confirmed,
 total_bytes=total_bytes+new.size*new.must_backup,
 held_bytes=held_bytes+new.size*new.must_backup*new.gateway_confirmed,
 photos=photos+new.must_backup*new.photos,
 photos_held=photos_held+new.must_backup*new.photos*new.gateway_confirmed,
 forbid_metered=forbid_metered+new.must_backup*new.forbid_metered*(1-new.gateway_confirmed),
 os_pending=os_pending+new.must_backup*(1-new.gateway_confirmed)*(new.source_kind=1 AND new.wait_reason IN(0,4)),
 waiting_wifi=waiting_wifi+new.must_backup*(1-new.gateway_confirmed)*(new.wait_reason=10),
 waiting_direct=waiting_direct+new.must_backup*(1-new.gateway_confirmed)*(new.wait_reason=11),
 waiting_cloud=waiting_cloud+new.must_backup*(1-new.gateway_confirmed)*(new.wait_reason=2),
 waiting_unreadable=waiting_unreadable+new.must_backup*(1-new.gateway_confirmed)*(new.wait_reason=1),
 local_count=local_count+new.must_backup*(new.source_kind<>2),
 excluded_count=excluded_count+(1-new.must_backup),
 excluded_bytes=excluded_bytes+new.size*(1-new.must_backup) WHERE tier=new.tier;
END;

CREATE TABLE blob_set_delta (
 hash BLOB PRIMARY KEY CHECK(length(hash)=32),
 size INTEGER CHECK(size IS NULL OR size>=0),
 writes INTEGER NOT NULL CHECK(writes>=0)
) STRICT, WITHOUT ROWID;
CREATE TABLE entity_backup_edit (
 owner_id BLOB PRIMARY KEY CHECK(length(owner_id)=16),
 writes INTEGER NOT NULL CHECK(writes>=0)
) STRICT, WITHOUT ROWID;
CREATE INDEX entity_backup_edit_by_writes ON entity_backup_edit(writes);
CREATE TABLE range_state (
 range_index INTEGER PRIMARY KEY CHECK(range_index>=0),
 range_ref BLOB CHECK(range_ref IS NULL OR length(range_ref)=70),
 range_tag BLOB CHECK(range_tag IS NULL OR length(range_tag)=32)
) STRICT;
CREATE TABLE blob_manifest_cache (
 integrity_name BLOB CHECK(integrity_name IS NULL OR length(integrity_name)=32),
 hash BLOB PRIMARY KEY CHECK(length(hash)=32),
 total_size INTEGER NOT NULL CHECK(total_size>4194304),
 chunk_hashes BLOB NOT NULL CHECK(length(chunk_hashes)>32 AND length(chunk_hashes)%32=0 AND length(chunk_hashes)<=4194240)
) STRICT;
CREATE TABLE partial_ingest (
 source_key TEXT PRIMARY KEY,
 version_token TEXT NOT NULL,
 declared_size INTEGER NOT NULL CHECK(declared_size>=0),
 confirmed_chunks INTEGER NOT NULL CHECK(confirmed_chunks>=0 AND confirmed_chunks<=length(chunk_hashes)/32 AND confirmed_chunks<=(declared_size+4194303)/4194304),
 chunk_hashes BLOB NOT NULL CHECK(length(chunk_hashes)%32=0 AND length(chunk_hashes)<=4194240),
 first_64k_hash BLOB CHECK(first_64k_hash IS NULL OR length(first_64k_hash)=32),
 boundary_64k_hash BLOB CHECK(boundary_64k_hash IS NULL OR length(boundary_64k_hash)=32),
 blake3_frontier BLOB NOT NULL CHECK(length(blake3_frontier)<=4096),
 updated_at_ms INTEGER NOT NULL
) STRICT;
CREATE INDEX partial_ingest_lru ON partial_ingest(updated_at_ms,source_key);
CREATE TABLE discovery_candidate (
 origin_id BLOB NOT NULL CHECK(length(origin_id)=16),
 external_id TEXT NOT NULL,
 version_token TEXT NOT NULL,
 media_type TEXT NOT NULL,
 is_video INTEGER NOT NULL CHECK(is_video IN(0,1)),
 size_hint INTEGER CHECK(size_hint IS NULL OR size_hint>=0),
 taken_at_ms INTEGER NOT NULL,
 cloud_only INTEGER NOT NULL CHECK(cloud_only IN(0,1)),
 paired_roles TEXT NOT NULL,
 metadata_json TEXT NOT NULL,
 state INTEGER NOT NULL DEFAULT 0 CHECK(state>=0),
 wait_reason INTEGER NOT NULL DEFAULT 0 CHECK(wait_reason>=0),
 retry_after_ms INTEGER NOT NULL DEFAULT 0 CHECK(retry_after_ms>=0),
 attempts INTEGER NOT NULL DEFAULT 0 CHECK(attempts>=0),
 PRIMARY KEY(origin_id,external_id)
) STRICT;
CREATE INDEX idx_discovery_pending ON discovery_candidate(origin_id,external_id)
 WHERE state=0;
CREATE INDEX idx_discovery_ready ON discovery_candidate(taken_at_ms DESC,origin_id,external_id)
 WHERE state=0 AND wait_reason=0;
CREATE TRIGGER discovery_stats_insert AFTER INSERT ON discovery_candidate WHEN new.state=0 BEGIN
 UPDATE sync_meta SET discovery_pending=discovery_pending+1,discovery_video_pending=discovery_video_pending+new.is_video WHERE id=1;
END;
CREATE TRIGGER discovery_stats_delete AFTER DELETE ON discovery_candidate WHEN old.state=0 BEGIN
 UPDATE sync_meta SET discovery_pending=discovery_pending-1,discovery_video_pending=discovery_video_pending-old.is_video WHERE id=1;
END;
CREATE TRIGGER discovery_stats_update AFTER UPDATE OF state,is_video ON discovery_candidate BEGIN
 UPDATE sync_meta SET discovery_pending=discovery_pending+(new.state=0)-(old.state=0),discovery_video_pending=discovery_video_pending+(new.state=0)*new.is_video-(old.state=0)*old.is_video WHERE id=1;
END;
CREATE INDEX idx_discovery_retry ON discovery_candidate(retry_after_ms)
 WHERE state=0 AND retry_after_ms>0;
CREATE INDEX idx_discovery_cloud ON discovery_candidate(origin_id,external_id)
 WHERE state=0 AND wait_reason=2;
CREATE TABLE discovery_wait_counts (
 is_video INTEGER NOT NULL CHECK(is_video IN(0,1)),
 wait_reason INTEGER NOT NULL CHECK(wait_reason IN(1,2)),
 count INTEGER NOT NULL DEFAULT 0 CHECK(count>=0),
 PRIMARY KEY(is_video,wait_reason)
) STRICT, WITHOUT ROWID;
INSERT INTO discovery_wait_counts(is_video,wait_reason) VALUES(0,1),(0,2),(1,1),(1,2);
CREATE TRIGGER discovery_wait_insert AFTER INSERT ON discovery_candidate WHEN new.state=0 BEGIN
 UPDATE discovery_wait_counts SET count=count+1 WHERE is_video=new.is_video AND wait_reason=new.wait_reason;
END;
CREATE TRIGGER discovery_wait_delete AFTER DELETE ON discovery_candidate WHEN old.state=0 BEGIN
 UPDATE discovery_wait_counts SET count=count-1 WHERE is_video=old.is_video AND wait_reason=old.wait_reason;
END;
CREATE TRIGGER discovery_wait_update AFTER UPDATE OF state,is_video,wait_reason ON discovery_candidate
 WHEN (old.state,old.is_video,old.wait_reason)<>(new.state,new.is_video,new.wait_reason) BEGIN
 UPDATE discovery_wait_counts SET count=count-1 WHERE old.state=0 AND is_video=old.is_video AND wait_reason=old.wait_reason;
 UPDATE discovery_wait_counts SET count=count+1 WHERE new.state=0 AND is_video=new.is_video AND wait_reason=new.wait_reason;
END;
CREATE INDEX idx_restore_ready ON blob_state(tier,-priority_ts_ms,hash)
 WHERE source_kind=2 AND must_backup=1 AND restore_pending=1;
CREATE INDEX idx_restore_cellular ON blob_state(tier,-priority_ts_ms,hash)
 WHERE source_kind=2 AND must_backup=1 AND restore_pending=1 AND (tier=0 OR forbid_metered=0);
CREATE INDEX idx_restore_pending ON blob_state(hash)
 WHERE source_kind=2 AND restore_pending=1;
CREATE TABLE checked_blob (
 hash BLOB PRIMARY KEY CHECK(length(hash)=32)
) STRICT, WITHOUT ROWID;
CREATE TABLE discovery_part (
 source_key TEXT NOT NULL,
 version_token TEXT NOT NULL,
 role TEXT NOT NULL,
 hash BLOB NOT NULL CHECK(length(hash)=32),
 size INTEGER NOT NULL CHECK(size>=0),
 PRIMARY KEY(source_key,version_token,role)
) STRICT, WITHOUT ROWID;
CREATE INDEX discovery_part_by_hash ON discovery_part(hash,source_key,version_token);
CREATE TABLE snapshot_range (
 range_index INTEGER PRIMARY KEY CHECK(range_index>=0),
 range_ref BLOB NOT NULL CHECK(length(range_ref)=69),
 range_tag BLOB NOT NULL CHECK(length(range_tag)=32)
) STRICT;
CREATE TABLE snapshot_blob_set (
 hash BLOB PRIMARY KEY CHECK(length(hash)=32),
 size INTEGER NOT NULL CHECK(size>=0)
) STRICT, WITHOUT ROWID;
CREATE TABLE snapshot_blob_delta (
 hash BLOB PRIMARY KEY CHECK(length(hash)=32),
 size INTEGER CHECK(size IS NULL OR size>=0),
 prior_size INTEGER CHECK(prior_size IS NULL OR prior_size>=0)
) STRICT, WITHOUT ROWID;
CREATE TABLE snapshot_blob_baseline (
 id INTEGER PRIMARY KEY CHECK(id=1),
 root BLOB NOT NULL CHECK(length(root)=32)
) STRICT;
CREATE TABLE gc_meta (
 id INTEGER PRIMARY KEY CHECK(id=1),
 target BLOB NOT NULL CHECK(length(target)=32),
 phase INTEGER NOT NULL CHECK(phase IN(0,1,2)),
 object_cursor BLOB CHECK(object_cursor IS NULL OR length(object_cursor)=32),
 listed INTEGER NOT NULL DEFAULT 0 CHECK(listed>=0),
 deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted>=0)
) STRICT;
CREATE TABLE gc_keep(name BLOB PRIMARY KEY CHECK(length(name)=32)) STRICT, WITHOUT ROWID;
CREATE TABLE gc_queue (
 name BLOB PRIMARY KEY CHECK(length(name)=32),
 reference BLOB CHECK(reference IS NULL OR length(reference)=69),
 blob_hash BLOB CHECK(blob_hash IS NULL OR length(blob_hash)=32),
 blob_size INTEGER CHECK(blob_size IS NULL OR blob_size>4194304),
 local_frontier BLOB,
 done INTEGER NOT NULL DEFAULT 0 CHECK(done IN(0,1)),
 CHECK((reference IS NOT NULL) <> (blob_hash IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX gc_queue_ready ON gc_queue(name) WHERE done=0;
CREATE INDEX range_state_by_name ON range_state(substr(range_ref,1,32)) WHERE range_ref IS NOT NULL;
CREATE INDEX idx_blob_os_ready ON blob_state(tier,priority_ts_ms DESC,hash)
 WHERE gateway_confirmed=0 AND must_backup=1 AND wait_reason IN(0,4) AND source_kind=1;
CREATE INDEX idx_blob_confirmed ON blob_state(hash) WHERE gateway_confirmed=1;
CREATE INDEX local_os_item ON local_bytes(substr(ref,1,instr(ref||'#','#')-1),edited,hash)
 WHERE source='os';

CREATE INDEX local_os_ref ON local_bytes(ref,seq DESC) WHERE source='os';
CREATE TABLE ingest_pending_name (
 name BLOB NOT NULL CHECK(length(name)=32),
 source_key TEXT NOT NULL,
 updated_at_ms INTEGER NOT NULL,
 vault_writes INTEGER CHECK(vault_writes IS NULL OR vault_writes>=0),
 PRIMARY KEY(name,source_key)
) STRICT, WITHOUT ROWID;
CREATE INDEX ingest_pending_by_source ON ingest_pending_name(source_key,name);

CREATE INDEX idx_blob_policy_wait ON blob_state(wait_reason,hash) WHERE wait_reason IN(10,11);
CREATE INDEX blob_owner_by_media ON blob_owner(hash,is_sealed,owner_kind);

CREATE TABLE snapshot_dirty (
 range_index INTEGER PRIMARY KEY CHECK(range_index>=0 AND range_index<1048576),
 noted_ms INTEGER NOT NULL CHECK(noted_ms>=0)
) STRICT;
CREATE INDEX idx_blob_os_oldest ON blob_state(tier,priority_ts_ms ASC,hash DESC)
 WHERE gateway_confirmed=0 AND must_backup=1 AND wait_reason IN(0,4) AND source_kind=1;
CREATE TABLE native_pause (
 source_key TEXT NOT NULL,
 version_token TEXT NOT NULL,
 chunk_hashes BLOB NOT NULL CHECK(length(chunk_hashes)%32=0 AND length(chunk_hashes)<=4194240),
 touched_at_ms INTEGER NOT NULL,
 PRIMARY KEY(source_key,version_token)
) STRICT;
CREATE INDEX native_pause_lru ON native_pause(touched_at_ms,source_key,version_token);
