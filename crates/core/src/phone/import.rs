use centraid_api_proto::core_v1 as wire;
use centraid_media::sealed::{BlobManifest, CHUNK_BYTES, PlaintextHash};
use centraid_vault::backup::content::MemoryBudget;
use centraid_vault::backup::state::{DeviceState, DiscoveryCandidate, LocalBytes, LocalSource};
use centraid_vault::blob::{NeededBytes, StagedDerivative};
use serde_json::{Value, json};

use super::{plane_error, read_only};
use crate::error::{CoreError, Result};
use crate::handle::HandleState;
use crate::stage::GatewayProof;

pub(crate) const GROUP_ITEMS: usize = 8;
const SETTLE_ALONE_BYTES: u64 = 16 * 1024 * 1024;
const TIERS: [&str; 2] = ["thumb", "preview"];

pub struct Original {
    pub hash: PlaintextHash,
    pub len: u64,
    pub os_ref: String,
    pub edited: bool,
    pub source_key: String,
    pub version_token: String,
    pub role: String,
    pub offset_min: Option<i32>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub manifest: Option<BlobManifest>,
    pub proof: Option<GatewayProof>,
    pub memory: Option<MemoryBudget>,
}

impl Original {
    fn partial_key(&self) -> String {
        if self.source_key.is_empty() {
            format!("os:{}", self.os_ref)
        } else {
            format!("{}#{}", self.source_key, self.role)
        }
    }
}

#[derive(Default)]
pub(crate) struct Group {
    originals: Vec<Pending>,
    derivatives: Vec<StagedDerivative>,
}

struct Pending {
    original: Original,
    held: Vec<String>,
}

impl Group {
    fn holds(&self, hash: &str) -> bool {
        self.originals
            .iter()
            .any(|pending| pending.original.hash.to_hex() == hash)
    }

    fn tiers_of(&self, hash: &str) -> impl Iterator<Item = &str> {
        self.derivatives
            .iter()
            .filter(move |derivative| derivative.variant_of == hash)
            .map(|derivative| derivative.variant.as_str())
    }

    fn whole(&self) -> bool {
        self.originals.iter().all(|pending| {
            if pending.original.role != "original" {
                return true;
            }
            let hash = pending.original.hash.to_hex();
            TIERS.iter().all(|tier| {
                pending.held.iter().any(|held| held == tier)
                    || self.tiers_of(&hash).any(|held| held == *tier)
            })
        })
    }
}

struct Published {
    candidate: DiscoveryCandidate,
    origin: Value,
    records: Vec<Value>,
    key: String,
}

impl HandleState {
    fn imports(&self) -> std::sync::MutexGuard<'_, Group> {
        self.imports
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn camera(&self) -> std::sync::MutexGuard<'_, ()> {
        self.camera_follow
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn forget_imports(&self) {
        *self.imports() = Group::default();
    }

    pub(crate) fn settle_imports(&self) -> Result<()> {
        {
            let _camera = self.camera();
            self.settle_held()?;
        }
        self.charge_native_work()
    }

    /// Record a finished library original. A photograph the camera roll offered waits in memory
    /// for its previews and for the rest of its group, so a kill costs reading one group again.
    pub(crate) fn record_original(&self, mut original: Original) -> Result<wire::StageHandle> {
        let camera = !original.source_key.is_empty();
        let _camera = camera.then(|| self.camera());
        if camera {
            self.require_camera_candidate(&original.source_key, &original.version_token)?;
        }
        let hash = original.hash.to_hex();
        let already_held = self.bytes().is_some_and(|door| {
            door.store()
                .is_complete(centraid_blobs::ContentHash::from_bytes(
                    *original.hash.as_bytes(),
                ))
                .unwrap_or(false)
        }) || centraid_blobs::ContentBytes::library_reference(
            &*self.plane().state()?,
            &original.hash,
        )
        .map_err(plane_error)?
        .is_some();
        let mut held = self.tiers_held(self.with_vault(|vault| Ok(vault.derivatives_of(&hash)?))?);
        {
            let imports = self.imports();
            for tier in imports.tiers_of(&hash) {
                if !held.iter().any(|held| held == tier) {
                    held.push(tier.to_owned());
                }
            }
        }
        let handle = wire::StageHandle {
            content_hash: hash,
            byte_size: original.len,
            already_held,
            derivatives_held: held.clone(),
            export_disposition: 0,
            export_stage_id: String::new(),
        };
        if !camera || original.len > SETTLE_ALONE_BYTES {
            self.commit_group(std::slice::from_ref(&original), &[])?;
            return Ok(handle);
        }
        if self.imports().originals.len() >= GROUP_ITEMS {
            self.settle_held()?;
        }
        original.memory = None;
        self.imports().originals.push(Pending { original, held });
        self.settle_if_whole()?;
        Ok(handle)
    }

    pub(crate) fn record_derivative(&self, derivative: StagedDerivative) -> Result<()> {
        let _camera = self.camera();
        let mut imports = self.imports();
        if imports.holds(&derivative.variant_of) {
            imports.derivatives.push(derivative);
            drop(imports);
            return self.settle_if_whole();
        }
        drop(imports);
        let parent = derivative
            .variant_of
            .parse::<PlaintextHash>()
            .map_err(|_| CoreError::InvalidRequest {
                detail: "a derivative names a content hash".to_owned(),
            })?;
        self.with_vault(|vault| Ok(vault.stage_derivative(&derivative)?))?;
        let published = self.plane().state().and_then(|ledger| {
            let sources = ledger
                .discovery_sources_for_hash(&parent)
                .map_err(plane_error)?;
            self.publish_camera_candidates(&ledger, &sources)
        });
        match published {
            Err(error) if self.plane().blames_the_record(&error) => Ok(()),
            published => published,
        }
    }

    fn settle_if_whole(&self) -> Result<()> {
        if self.library_planned() || !self.imports().whole() {
            return Ok(());
        }
        self.settle_held()
    }

    fn settle_held(&self) -> Result<()> {
        let group = std::mem::take(&mut *self.imports());
        if group.originals.is_empty() {
            return Ok(());
        }
        let ledger = self.plane().state()?;
        let mut originals = Vec::with_capacity(group.originals.len());
        for Pending { original, .. } in group.originals {
            if ledger
                .candidate_by_source_key(&original.source_key)
                .map_err(plane_error)?
                .is_some_and(|row| row.state == 0 && row.version_token == original.version_token)
            {
                originals.push(original);
            }
        }
        drop(ledger);
        let of = |originals: &[Original]| -> Vec<StagedDerivative> {
            group
                .derivatives
                .iter()
                .filter(|derivative| {
                    originals
                        .iter()
                        .any(|original| original.hash.to_hex() == derivative.variant_of)
                })
                .cloned()
                .collect()
        };
        if originals.is_empty() {
            return Ok(());
        }
        let Err(error) = self.commit_group(&originals, &of(&originals)) else {
            return Ok(());
        };
        if originals.len() == 1 || error.code() == wire::ErrorCode::DiskFull {
            for original in &originals {
                self.defer(original);
            }
            return Err(error);
        }
        tracing::warn!(%error, "an import group did not commit; its photos are tried one by one");
        let mut landed = 0;
        for original in &originals {
            let alone = std::slice::from_ref(original);
            match self.commit_group(alone, &of(alone)) {
                Ok(()) => landed += 1,
                Err(error) => {
                    tracing::warn!(%error, "one photo waits to be tried again");
                    self.defer(original);
                }
            }
        }
        if landed == 0 { Err(error) } else { Ok(()) }
    }

    fn defer(&self, original: &Original) {
        let deferred = self.plane().state().and_then(|ledger| {
            match ledger
                .candidate_by_source_key(&original.source_key)
                .map_err(plane_error)?
            {
                Some(candidate) if candidate.version_token == original.version_token => {
                    self.wait_candidate(&ledger, &candidate, 1)
                }
                _ => Ok(()),
            }
        });
        if let Err(error) = deferred {
            tracing::warn!(%error, "a photo that did not import could not be put off");
        }
    }

    pub(crate) fn wait_candidate(
        &self,
        ledger: &DeviceState,
        candidate: &DiscoveryCandidate,
        reason: u8,
    ) -> Result<()> {
        if candidate.state != 0 {
            return Ok(());
        }
        let now =
            self.with_vault(|vault| Ok(u64::try_from(vault.clock().now_ms()).unwrap_or(0)))?;
        let retry =
            now.saturating_add(60_000_u64.saturating_mul(1_u64 << candidate.attempts.min(8)));
        ledger
            .wait_discovery_candidate(&candidate.origin_id, &candidate.external_id, reason, retry)
            .map_err(plane_error)?;
        self.backup_moved();
        Ok(())
    }

    // The order recovery relies on: the bytes are claimed, the ledger learns where they are, the
    // photos are added, and only then are the candidates done.
    fn commit_group(&self, originals: &[Original], derivatives: &[StagedDerivative]) -> Result<()> {
        let staged: Vec<NeededBytes> = originals
            .iter()
            .map(|original| NeededBytes {
                hash: original.hash.to_hex(),
                byte_size: i64::try_from(original.len).unwrap_or(i64::MAX),
            })
            .collect();
        self.with_vault(|vault| Ok(vault.stage_import(&staged, derivatives)?))?;
        let ledger = self.plane().state()?;
        ledger.grouped(plane_error, || -> Result<()> {
            Self::record_charges(&ledger, self.take_charges())?;
            for original in originals {
                self.place_original(&ledger, original)?;
            }
            Ok(())
        })?;
        let sources: Vec<(String, String)> = originals
            .iter()
            .filter(|original| !original.source_key.is_empty())
            .map(|original| (original.source_key.clone(), original.version_token.clone()))
            .collect();
        self.publish_camera_candidates(&ledger, &sources)?;
        if originals
            .iter()
            .any(|original| original.source_key.is_empty())
        {
            let writes = self.with_vault(Self::writes)?;
            for original in originals
                .iter()
                .filter(|original| original.source_key.is_empty())
            {
                ledger
                    .commit_pending_ingest(&original.partial_key(), writes)
                    .map_err(plane_error)?;
            }
        }
        Ok(())
    }

    fn writes(vault: &centraid_vault::Vault) -> Result<u64> {
        Ok(u64::try_from(vault.read(centraid_vault::clock::writes_and_written_at)?.0).unwrap_or(0))
    }

    fn place_original(&self, ledger: &DeviceState, original: &Original) -> Result<()> {
        ledger
            .put_local(&LocalBytes {
                hash: original.hash,
                source: LocalSource::Os,
                os_ref: Some(original.os_ref.clone()),
                edited: original.edited
                    || ledger
                        .discovery_is_edited(&original.source_key, &original.version_token)
                        .map_err(plane_error)?,
            })
            .map_err(plane_error)?;
        if let Some(manifest) = &original.manifest
            && original.len > CHUNK_BYTES as u64
        {
            let keys = self.keyring()?;
            ledger
                .put_verified_blob_manifest(&keys.backup, manifest)
                .map_err(plane_error)?;
        }
        if let Some(proof) = &original.proof
            && ledger
                .mark_blob_uploaded_at_incarnation(
                    &proof.gateway_id,
                    &proof.incarnation,
                    &original.hash,
                    original.len,
                )
                .map_err(plane_error)?
        {
            ledger
                .remove_partial_ingest(&original.partial_key())
                .map_err(plane_error)?;
        }
        if original.source_key.is_empty() {
            return Ok(());
        }
        self.keep_capture_facts(ledger, original)?;
        ledger
            .finish_discovery_part(
                &original.source_key,
                &original.version_token,
                &original.role,
                &original.hash,
                original.len,
            )
            .map_err(plane_error)
    }

    fn keep_capture_facts(&self, ledger: &DeviceState, original: &Original) -> Result<()> {
        let latitude = original
            .latitude
            .filter(|lat| lat.is_finite() && (-90.0..=90.0).contains(lat));
        let longitude = original
            .longitude
            .filter(|lon| lon.is_finite() && (-180.0..=180.0).contains(lon));
        if original.role != "original"
            || (original.offset_min.is_none() && latitude.is_none() && longitude.is_none())
        {
            return Ok(());
        }
        let Some(candidate) = ledger
            .candidate_by_source_key(&original.source_key)
            .map_err(plane_error)?
            .filter(|row| row.state == 0 && row.version_token == original.version_token)
        else {
            return Ok(());
        };
        let mut metadata = metadata_of(&candidate)?;
        let fields = &mut metadata["record"]["fields"];
        if let Some(offset) = original.offset_min {
            fields["offset_min"] = json!(offset);
        }
        if let Some(latitude) = latitude {
            fields["lat"] = json!(latitude);
        }
        if let Some(longitude) = longitude {
            fields["lon"] = json!(longitude);
        }
        ledger
            .set_discovery_metadata(
                &candidate.origin_id,
                &candidate.external_id,
                &original.version_token,
                &metadata.to_string(),
            )
            .map_err(plane_error)?;
        Ok(())
    }

    pub(crate) fn finish_camera_candidate(
        &self,
        ledger: &DeviceState,
        source_key: &str,
        version_token: &str,
    ) -> Result<()> {
        let _camera = self.camera();
        self.publish_camera_candidates(ledger, &[(source_key.to_owned(), version_token.to_owned())])
    }

    fn publish_camera_candidates(
        &self,
        ledger: &DeviceState,
        sources: &[(String, String)],
    ) -> Result<()> {
        let mut batches: Vec<Vec<Published>> = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for source in sources {
            if !seen.insert(source) {
                continue;
            }
            let Some(ready) = self.published(ledger, &source.0, &source.1)? else {
                continue;
            };
            match batches
                .iter_mut()
                .find(|batch| batch[0].origin == ready.origin)
            {
                Some(batch) => batch.push(ready),
                None => batches.push(vec![ready]),
            }
        }
        if batches.is_empty() || read_only(ledger)?.is_some() {
            return Ok(());
        }
        for mut batch in batches {
            let records: Vec<Value> = batch
                .iter_mut()
                .flat_map(|ready| std::mem::take(&mut ready.records))
                .collect();
            let input = json!({"origin": batch[0].origin, "records": records, "complete": false});
            let key = if batch.len() == 1 {
                batch[0].key.clone()
            } else {
                let mut named = blake3::Hasher::new();
                for ready in &batch {
                    named.update(ready.key.as_bytes());
                    named.update(b"\0");
                }
                format!("camera-ingest-group:{}", named.finalize().to_hex())
            };
            // Status readers take the vault lock. Keep it until the new photos leave the pending count.
            self.command_then(
                "follow.camera_roll",
                &input,
                &key,
                false,
                |vault, outcome| {
                    if outcome.status != centraid_vault::CommandStatus::Executed {
                        return Err(CoreError::Unavailable {
                            reason: "the photo could not be added to the vault".to_owned(),
                        });
                    }
                    let writes = Self::writes(vault)?;
                    ledger.grouped(plane_error, || -> Result<()> {
                        for ready in &batch {
                            ledger
                                .commit_discovery_candidate(
                                    &ready.candidate.origin_id,
                                    &ready.candidate.external_id,
                                    &ready.candidate.version_token,
                                    writes,
                                )
                                .map_err(plane_error)?;
                        }
                        Ok(())
                    })
                },
            )?;
            self.backup_moved();
        }
        Ok(())
    }

    fn published(
        &self,
        ledger: &DeviceState,
        source_key: &str,
        version_token: &str,
    ) -> Result<Option<Published>> {
        let Some(candidate) = ledger
            .candidate_by_source_key(source_key)
            .map_err(plane_error)?
        else {
            return Ok(None);
        };
        if candidate.state != 0 || candidate.version_token != version_token {
            return Ok(None);
        }
        let parts = ledger
            .discovery_parts(source_key, version_token)
            .map_err(plane_error)?;
        let Some((_, original, size)) = parts.iter().find(|(role, _, _)| role == "original") else {
            return Ok(None);
        };
        let roles: Value = serde_json::from_str(&candidate.paired_roles).map_err(|_| {
            CoreError::InvalidRequest {
                detail: "the discovered photo roles are invalid".to_owned(),
            }
        })?;
        for role in roles.as_array().into_iter().flatten() {
            let required = role
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("original");
            if !parts.iter().any(|(role, _, _)| role == required) {
                return Ok(None);
            }
        }
        if self
            .with_vault(|vault| Ok(vault.derivatives_of(&original.to_hex())?))?
            .is_empty()
        {
            return Ok(None);
        }
        let metadata = metadata_of(&candidate)?;
        let mut record = metadata["record"].clone();
        let fields = record
            .get_mut("fields")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| CoreError::InvalidRequest {
                detail: "a discovered photo has fields".to_owned(),
            })?;
        for key in ["size_hint", "cloud_only", "paired_roles"] {
            fields.remove(key);
        }
        if fields.get("form").and_then(Value::as_str) == Some("image") {
            fields.insert("form".to_owned(), json!("photo"));
        }
        fields.insert("blob".to_owned(), json!(original.to_hex()));
        if let Some((_, motion, size)) = parts.iter().find(|(role, _, _)| role == "motion") {
            fields.insert("motion_blob".to_owned(), json!(motion.to_hex()));
            fields.insert("motion_size".to_owned(), json!(size));
        }
        if let Some((_, companion, size)) = parts.iter().find(|(role, _, _)| role == "companion") {
            fields.insert("companion_blob".to_owned(), json!(companion.to_hex()));
            fields.insert("companion_size".to_owned(), json!(size));
            let media_type = roles
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| r["role"] == "companion")
                .and_then(|r| r.get("media_type"))
                .and_then(Value::as_str)
                .filter(|m| !m.trim().is_empty())
                .unwrap_or("image/jpeg");
            fields.insert("companion_media_type".to_owned(), json!(media_type));
        }
        record["size"] = json!(size);
        record["device_id"] = json!(self.follow_install());
        if let Some(object) = record.as_object_mut() {
            object.remove("version_token");
        }
        let mut origin = metadata["origin"].clone();
        if let Some(object) = origin.as_object_mut() {
            object.remove("cursor");
            object.insert("device_id".to_owned(), json!(self.follow_install()));
        }
        let mut records = vec![record];
        if let Some((_, hash, size)) = parts.iter().find(|(role, _, _)| role == "camera_original")
            && let Some(role) = roles
                .as_array()
                .into_iter()
                .flatten()
                .find(|role| role["role"] == "camera_original")
            && let Some(reference) = role.get("os_ref").and_then(Value::as_str)
        {
            let mut camera = records[0].clone();
            camera["external_id"] = json!(reference);
            camera["size"] = json!(size);
            if let Some(fields) = camera.get_mut("fields").and_then(Value::as_object_mut) {
                fields.insert("blob".to_owned(), json!(hash.to_hex()));
                fields.insert(
                    "media_type".to_owned(),
                    json!(
                        role.get("media_type")
                            .and_then(Value::as_str)
                            .unwrap_or(&candidate.media_type)
                    ),
                );
                fields.remove("motion_blob");
                fields.remove("motion_size");
                fields.remove("motion_duration_s");
                fields.remove("companion_blob");
                fields.remove("companion_size");
                fields.remove("companion_media_type");
            }
            records.insert(0, camera);
        }
        Ok(Some(Published {
            key: format!("camera-ingest:{source_key}:{version_token}:{original}"),
            candidate,
            origin,
            records,
        }))
    }
}

fn metadata_of(candidate: &DiscoveryCandidate) -> Result<Value> {
    serde_json::from_str(&candidate.metadata_json).map_err(|_| CoreError::InvalidRequest {
        detail: "the discovered photo metadata is invalid".to_owned(),
    })
}
