//! `cargo xtask model-pin`: write the v0 unified bundle manifest (`crates/assist/model.json`).
//!
//! Computes SHA-256 and byte sizes from the local GGUF files (never typed), reads the base
//! model's special tokens from its GGUF tokenizer metadata, reads `centraid.*` lineage keys
//! from an adapter's GGUF header, validates `PROTOCOL_HASH`, commit-pinned Hugging Face URLs,
//! and `AdapterLineage`, and writes `crates/assist/model.json`. Nothing is fetched or uploaded.

use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use centraid_assist::bundle::{
    AdapterEval, AdapterLineage, AssetPin, BundleSpec, GgufLineageHeader, ModelManifest,
    adapter_problems, is_pinned_hf_url, problems, validate_gguf_lineage,
};
use centraid_assist::manifest::{CATALOG_HASH, PROTOCOL_HASH};
use sha2::{Digest, Sha256};

const RECORD: &str = "crates/assist/model.json";

pub struct AssetInput<'a> {
    pub url: &'a str,
    pub file: &'a Path,
}

pub struct AdapterInput<'a> {
    pub url: &'a str,
    pub file: &'a Path,
    pub dataset_tag: Option<&'a str>,
    pub dataset_sha256: Option<&'a str>,
    pub heldout_tag: Option<&'a str>,
    pub trained_catalog_hash: Option<&'a str>,
    pub git_commit: Option<&'a str>,
    pub seed: Option<u64>,
    pub eval: Option<AdapterEval>,
}

pub struct Pin<'a> {
    pub base: Option<AssetInput<'a>>,
    pub mmproj: Option<AssetInput<'a>>,
    pub adapter: Option<AdapterInput<'a>>,
    pub no_adapter: bool,
    pub keep_compatible: bool,
}

pub fn run(root: &Path, pin: &Pin<'_>) -> Result<()> {
    if pin.base.is_none() && pin.mmproj.is_none() && pin.adapter.is_none() && !pin.no_adapter {
        bail!(
            "specify at least one of --url/--file (base), --mmproj-url/--mmproj-file, \
             --adapter-url/--adapter-file, or --no-adapter"
        );
    }

    let path = root.join(RECORD);
    let mut manifest: ModelManifest = if path.is_file() {
        let raw =
            std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display()))?
    } else {
        ModelManifest {
            current: BundleSpec {
                protocol_hash: PROTOCOL_HASH.to_owned(),
                base: AssetPin {
                    url: String::new(),
                    file_name: String::new(),
                    sha256: String::new(),
                    bytes: 0,
                    special_tokens: Vec::new(),
                    special_tokens_source: None,
                },
                mmproj: AssetPin {
                    url: String::new(),
                    file_name: String::new(),
                    sha256: String::new(),
                    bytes: 0,
                    special_tokens: Vec::new(),
                    special_tokens_source: None,
                },
                adapter: None,
            },
            compatible: Vec::new(),
        }
    };

    let standing = manifest.current.clone();
    manifest.current.protocol_hash = PROTOCOL_HASH.to_owned();

    if let Some(base) = &pin.base {
        let asset = build_base_asset(base)?;
        if pin.keep_compatible
            && !standing.base.sha256.is_empty()
            && standing.base.sha256 != asset.sha256
            && standing.protocol_hash == PROTOCOL_HASH
            && !manifest
                .compatible
                .iter()
                .any(|c| c.base.sha256 == standing.base.sha256)
        {
            manifest.compatible.push(standing);
        } else if !pin.keep_compatible {
            manifest.compatible.clear();
        }
        println!(
            "model-pin: base {}, {} bytes, sha256 {}",
            asset.file_name, asset.bytes, asset.sha256
        );
        manifest.current.base = asset;
    }

    if let Some(mmproj) = &pin.mmproj {
        let asset = build_plain_asset(mmproj)?;
        println!(
            "model-pin: mmproj {}, {} bytes, sha256 {}",
            asset.file_name, asset.bytes, asset.sha256
        );
        manifest.current.mmproj = asset;
    }

    if pin.no_adapter {
        manifest.current.adapter = None;
        println!("model-pin: cleared adapter (zero-shot base + mmproj)");
    } else if let Some(adapter) = &pin.adapter {
        let lineage = build_adapter_lineage(adapter, &manifest.current)?;
        println!(
            "model-pin: adapter {}, {} bytes, sha256 {}, dataset {}",
            lineage.asset.file_name, lineage.asset.bytes, lineage.asset.sha256, lineage.dataset_tag
        );
        manifest.current.adapter = Some(lineage);
    } else if let Some(existing) = &manifest.current.adapter
        && existing.base_sha256 != manifest.current.base.sha256
    {
        manifest.current.adapter = None;
        println!("model-pin: dropped adapter trained for prior base");
    }

    let found = problems(&manifest.current);
    if !found.is_empty() {
        bail!(
            "refusing to write invalid {RECORD}:\n- {}",
            found.join("\n- ")
        );
    }

    std::fs::write(&path, serde_json::to_string_pretty(&manifest)? + "\n")
        .with_context(|| format!("write {}", path.display()))?;
    println!("model-pin: wrote {RECORD}");
    Ok(())
}

fn file_name_from_url(url: &str) -> Result<String> {
    if !is_pinned_hf_url(url) {
        bail!("url must be a commit-pinned Hugging Face URL: {url}");
    }
    url.rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("{url} has no file name"))
}

fn build_base_asset(input: &AssetInput<'_>) -> Result<AssetPin> {
    let file_name = file_name_from_url(input.url)?;
    let (sha256, bytes) = digest(input.file)?;
    let special_tokens = gguf_specials(input.file)?;
    Ok(AssetPin {
        url: input.url.to_owned(),
        file_name,
        sha256,
        bytes,
        special_tokens,
        special_tokens_source: Some("file".to_owned()),
    })
}

fn build_plain_asset(input: &AssetInput<'_>) -> Result<AssetPin> {
    let file_name = file_name_from_url(input.url)?;
    let (sha256, bytes) = digest(input.file)?;
    Ok(AssetPin {
        url: input.url.to_owned(),
        file_name,
        sha256,
        bytes,
        special_tokens: Vec::new(),
        special_tokens_source: None,
    })
}

fn build_adapter_lineage(input: &AdapterInput<'_>, bundle: &BundleSpec) -> Result<AdapterLineage> {
    let asset = build_plain_asset(&AssetInput {
        url: input.url,
        file: input.file,
    })?;
    let hdr = gguf_lineage(input.file)?.context("adapter GGUF has no training lineage")?;
    let lineage = AdapterLineage {
        asset,
        dataset_tag: input.dataset_tag.unwrap_or(&hdr.dataset_tag).to_owned(),
        dataset_sha256: input
            .dataset_sha256
            .unwrap_or(&hdr.dataset_sha256)
            .to_owned(),
        heldout_tag: input.heldout_tag.unwrap_or(&hdr.heldout_tag).to_owned(),
        trained_catalog_hash: input
            .trained_catalog_hash
            .unwrap_or(&hdr.trained_catalog_hash)
            .to_owned(),
        protocol_hash: PROTOCOL_HASH.to_owned(),
        base_sha256: bundle.base.sha256.clone(),
        git_commit: input.git_commit.unwrap_or(&hdr.git_commit).to_owned(),
        seed: input.seed.unwrap_or(hdr.seed),
        eval: Some(input.eval.as_ref().unwrap_or(&hdr.eval).clone()),
    };
    let mismatches = validate_gguf_lineage(&hdr, &lineage);
    if !mismatches.is_empty() {
        bail!(
            "adapter GGUF header disagrees with requested pin: {}",
            mismatches.join(", ")
        );
    }

    let found = adapter_problems(bundle, &lineage);
    if !found.is_empty() {
        bail!("invalid adapter lineage:\n- {}", found.join("\n- "));
    }
    Ok(lineage)
}

/// The control and user-defined tokens of a GGUF file's tokenizer, sorted: what the engine
/// reads as special when a prompt is tokenized with special tokens parsed. Read from the file's
/// own metadata (`tokenizer.ggml.tokens` and `tokenizer.ggml.token_type`), never typed.
pub fn gguf_specials(file: &Path) -> Result<Vec<String>> {
    let mut reader = std::io::BufReader::new(
        std::fs::File::open(file).with_context(|| format!("open {}", file.display()))?,
    );
    read_specials(&mut reader).with_context(|| format!("read the tokenizer of {}", file.display()))
}

/// Reads embedded `centraid.*` lineage keys from an adapter GGUF header when present.
pub fn gguf_lineage(file: &Path) -> Result<Option<GgufLineageHeader>> {
    let mut reader = std::io::BufReader::new(
        std::fs::File::open(file).with_context(|| format!("open {}", file.display()))?,
    );
    read_lineage(&mut reader).with_context(|| format!("read lineage of {}", file.display()))
}

fn u32_of(r: &mut impl Read) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn u64_of(r: &mut impl Read) -> Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

fn string_of(r: &mut impl Read) -> Result<String> {
    let len = usize::try_from(u64_of(r)?)?;
    if len > 1 << 24 {
        bail!("a string of {len} bytes in the metadata");
    }
    let mut bytes = vec![0u8; len];
    r.read_exact(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn skip_bytes(r: &mut impl Read, n: u64) -> Result<()> {
    let copied = std::io::copy(&mut r.take(n), &mut std::io::sink())?;
    if copied != n {
        bail!("the metadata ends early");
    }
    Ok(())
}

fn skip_value(r: &mut impl Read, kind: u32) -> Result<()> {
    match kind {
        0 | 1 | 7 => skip_bytes(r, 1),
        2 | 3 => skip_bytes(r, 2),
        4..=6 => skip_bytes(r, 4),
        10..=12 => skip_bytes(r, 8),
        8 => {
            string_of(r)?;
            Ok(())
        }
        9 => {
            let item = u32_of(r)?;
            let count = u64_of(r)?;
            for _ in 0..count {
                skip_value(r, item)?;
            }
            Ok(())
        }
        other => bail!("a metadata value of kind {other}"),
    }
}

fn read_gguf_header(reader: &mut impl Read) -> Result<u64> {
    let mut magic = [0u8; 4];
    reader.read_exact(&mut magic)?;
    if &magic != b"GGUF" {
        bail!("not a GGUF file");
    }
    let version = u32_of(reader)?;
    if version < 2 {
        bail!("GGUF version {version} is not read");
    }
    let _tensors = u64_of(reader)?;
    u64_of(reader)
}

fn read_specials(reader: &mut impl Read) -> Result<Vec<String>> {
    let entries = read_gguf_header(reader)?;
    let (mut tokens, mut types) = (None, None);
    for _ in 0..entries {
        let key = string_of(reader)?;
        let kind = u32_of(reader)?;
        if kind == 9 {
            let item = u32_of(reader)?;
            let count = u64_of(reader)?;
            match (key.as_str(), item) {
                ("tokenizer.ggml.tokens", 8) => {
                    let mut all = Vec::new();
                    for _ in 0..count {
                        all.push(string_of(reader)?);
                    }
                    tokens = Some(all);
                }
                ("tokenizer.ggml.token_type", 5) => {
                    let mut all = Vec::new();
                    for _ in 0..count {
                        all.push(u32_of(reader)? as i32);
                    }
                    types = Some(all);
                }
                _ => {
                    for _ in 0..count {
                        skip_value(reader, item)?;
                    }
                }
            }
        } else {
            skip_value(reader, kind)?;
        }
    }
    let tokens = tokens.ok_or_else(|| anyhow!("the file has no tokenizer.ggml.tokens"))?;
    let types = types.ok_or_else(|| anyhow!("the file has no tokenizer.ggml.token_type"))?;
    // 3 is a control token, 4 a user-defined one: the two the engine parses out of a prompt
    let mut specials: Vec<String> = tokens
        .into_iter()
        .zip(types)
        .filter(|(token, kind)| matches!(kind, 3 | 4) && !token.is_empty())
        .map(|(token, _)| token)
        .collect();
    specials.sort();
    specials.dedup();
    Ok(specials)
}

fn read_lineage(reader: &mut impl Read) -> Result<Option<GgufLineageHeader>> {
    let entries = read_gguf_header(reader)?;
    let mut dataset_tag = None;
    let mut dataset_sha256 = None;
    let mut heldout_tag = None;
    let mut trained_catalog_hash = None;
    let mut protocol_hash = None;
    let mut base_sha256 = None;
    let mut git_commit = None;
    let mut seed = None;
    let mut eval = None;

    for _ in 0..entries {
        let key = string_of(reader)?;
        let kind = u32_of(reader)?;
        match (key.as_str(), kind) {
            ("centraid.dataset_tag", 8) => dataset_tag = Some(string_of(reader)?),
            ("centraid.dataset_sha256", 8) => dataset_sha256 = Some(string_of(reader)?),
            ("centraid.heldout_tag", 8) => heldout_tag = Some(string_of(reader)?),
            ("centraid.trained_catalog_hash", 8) => {
                trained_catalog_hash = Some(string_of(reader)?);
            }
            ("centraid.protocol_hash", 8) => protocol_hash = Some(string_of(reader)?),
            ("centraid.base_sha256", 8) => base_sha256 = Some(string_of(reader)?),
            ("centraid.git_commit", 8) => git_commit = Some(string_of(reader)?),
            ("centraid.eval", 8) => eval = Some(serde_json::from_str(&string_of(reader)?)?),
            ("centraid.seed", 10) => seed = Some(u64_of(reader)?),
            ("centraid.seed", 4) => seed = Some(u64::from(u32_of(reader)?)),
            ("centraid.seed", 8) => {
                let s = string_of(reader)?;
                seed = s.parse::<u64>().ok();
            }
            _ => skip_value(reader, kind)?,
        }
    }

    let any_present = dataset_tag.is_some()
        || dataset_sha256.is_some()
        || heldout_tag.is_some()
        || trained_catalog_hash.is_some()
        || protocol_hash.is_some()
        || base_sha256.is_some()
        || git_commit.is_some();

    if !any_present {
        return Ok(None);
    }

    Ok(Some(GgufLineageHeader {
        dataset_tag: dataset_tag.context("GGUF missing dataset_tag")?,
        dataset_sha256: dataset_sha256.context("GGUF missing dataset_sha256")?,
        heldout_tag: heldout_tag.context("GGUF missing heldout_tag")?,
        trained_catalog_hash: trained_catalog_hash.context("GGUF missing trained_catalog_hash")?,
        protocol_hash: protocol_hash.context("GGUF missing protocol_hash")?,
        base_sha256: base_sha256.context("GGUF missing base_sha256")?,
        git_commit: git_commit.context("GGUF missing git_commit")?,
        seed: seed.context("GGUF missing seed")?,
        eval: eval.context("GGUF missing eval")?,
    }))
}

/// Verify the released bytes independently of the manifest that names them.
pub fn verify_recorded_adapters() -> Result<()> {
    let manifest = centraid_assist::bundle::manifest();
    let local_dir = std::env::var_os("CENTRAID_ASSIST_ASSET_DIR").map(std::path::PathBuf::from);
    for bundle in std::iter::once(&manifest.current).chain(&manifest.compatible) {
        let Some(adapter) = &bundle.adapter else {
            continue;
        };
        let invalid = adapter_problems(bundle, adapter);
        anyhow::ensure!(
            invalid.is_empty(),
            "invalid pinned adapter: {}",
            invalid.join(", ")
        );
        if let Some(dir) = &local_dir {
            verify_adapter_bytes(adapter, &dir.join(&adapter.asset.file_name))?;
        } else {
            let tmp = tempfile::NamedTempFile::new()?;
            let status = std::process::Command::new("curl")
                .args([
                    "--fail",
                    "--silent",
                    "--show-error",
                    "--location",
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "--output",
                ])
                .arg(tmp.path())
                .arg(&adapter.asset.url)
                .status()
                .context("fetch pinned adapter GGUF")?;
            anyhow::ensure!(
                status.success(),
                "could not fetch {}",
                adapter.asset.file_name
            );
            verify_adapter_bytes(adapter, tmp.path())?;
        }
    }
    Ok(())
}

fn verify_adapter_bytes(adapter: &AdapterLineage, file: &Path) -> Result<()> {
    let (sha, bytes) = digest(file)?;
    anyhow::ensure!(
        sha == adapter.asset.sha256 && bytes == adapter.asset.bytes,
        "pinned adapter bytes or SHA-256 mismatch"
    );
    let header = gguf_lineage(file)?.context("pinned adapter has no embedded lineage")?;
    let errors = validate_gguf_lineage(&header, adapter);
    anyhow::ensure!(
        errors.is_empty(),
        "pinned adapter lineage mismatch: {}",
        errors.join(", ")
    );
    Ok(())
}

fn digest(file: &Path) -> Result<(String, u64)> {
    let mut reader =
        std::fs::File::open(file).with_context(|| format!("open {}", file.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total += read as u64;
    }
    if total == 0 {
        bail!("{} is empty", file.display());
    }
    Ok((hex(&hasher.finalize()), total))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::{read_lineage, read_specials};

    fn string(out: &mut Vec<u8>, text: &str) {
        out.extend((text.len() as u64).to_le_bytes());
        out.extend(text.as_bytes());
    }

    fn gguf_base() -> Vec<u8> {
        let mut out = b"GGUF".to_vec();
        out.extend(3u32.to_le_bytes());
        out.extend(0u64.to_le_bytes());
        out.extend(4u64.to_le_bytes());
        string(&mut out, "general.name");
        out.extend(8u32.to_le_bytes());
        string(&mut out, "tiny");
        string(&mut out, "general.alignment");
        out.extend(4u32.to_le_bytes());
        out.extend(32u32.to_le_bytes());
        string(&mut out, "tokenizer.ggml.tokens");
        out.extend(9u32.to_le_bytes());
        out.extend(8u32.to_le_bytes());
        out.extend(4u64.to_le_bytes());
        for token in ["hello", "<|im_start|>", "<think>", "x"] {
            string(&mut out, token);
        }
        string(&mut out, "tokenizer.ggml.token_type");
        out.extend(9u32.to_le_bytes());
        out.extend(5u32.to_le_bytes());
        out.extend(4u64.to_le_bytes());
        for kind in [1i32, 3, 4, 1] {
            out.extend(kind.to_le_bytes());
        }
        out
    }

    fn gguf_adapter() -> Vec<u8> {
        let mut out = b"GGUF".to_vec();
        out.extend(3u32.to_le_bytes());
        out.extend(0u64.to_le_bytes());
        out.extend(9u64.to_le_bytes());
        for (k, v) in [
            (
                "centraid.eval",
                r#"{"id_em":0.9,"unseen_em":0.8,"schema_mutation_em":0.7}"#,
            ),
            ("centraid.dataset_tag", "assist-data@v0"),
            (
                "centraid.dataset_sha256",
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            ),
            ("centraid.heldout_tag", "assist-heldout@v0"),
            (
                "centraid.trained_catalog_hash",
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            ),
            (
                "centraid.protocol_hash",
                "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            ),
            (
                "centraid.base_sha256",
                "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
            ),
            (
                "centraid.git_commit",
                "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
            ),
        ] {
            string(&mut out, k);
            out.extend(8u32.to_le_bytes());
            string(&mut out, v);
        }
        string(&mut out, "centraid.seed");
        out.extend(10u32.to_le_bytes());
        out.extend(42u64.to_le_bytes());
        out
    }

    #[test]
    fn control_and_user_defined_tokens_are_read_sorted() {
        let bytes = gguf_base();
        let specials = read_specials(&mut bytes.as_slice()).unwrap();
        assert_eq!(specials, ["<think>", "<|im_start|>"]);
    }

    #[test]
    fn adapter_lineage_keys_are_read_from_gguf_header() {
        let bytes = gguf_adapter();
        let lineage = read_lineage(&mut bytes.as_slice()).unwrap().unwrap();
        assert_eq!(lineage.dataset_tag, "assist-data@v0");
        assert_eq!(lineage.heldout_tag, "assist-heldout@v0");
        assert_eq!(lineage.seed, 42);
    }

    #[test]
    fn a_file_that_is_not_gguf_is_refused() {
        assert!(read_specials(&mut b"not a model".as_slice()).is_err());
    }
}
