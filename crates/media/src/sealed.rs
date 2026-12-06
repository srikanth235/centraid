use std::fmt;
use std::str::FromStr;

use chacha20poly1305::aead::{Aead, AeadInOut, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use zeroize::Zeroize;

pub const FORMAT_NAME: &str = "centraid-sealed/5";

pub const MAGIC: [u8; 4] = *b"CSB5";

pub const VERSION: u8 = 5;

pub const MIN_READABLE_VERSION: u8 = VERSION;

#[must_use]
pub const fn is_supported_version(version: u8) -> bool {
    version >= MIN_READABLE_VERSION && version <= VERSION
}

pub const HEADER_BYTES: usize = 4 + 1;

pub const NONCE_BYTES: usize = 24;

pub const OUTER_HEADER_BYTES: usize = HEADER_BYTES + NONCE_BYTES;

pub const INNER_HEADER_BYTES: usize = 1 + 1 + 1 + 4;

pub const TAG_BYTES: usize = 16;

pub const CHUNK_BYTES: usize = 4 * 1024 * 1024;

pub const MAX_INNER_BYTES: usize = INNER_HEADER_BYTES + CHUNK_BYTES;

pub const MIN_INNER_BYTES: usize = 64;

pub const OVERHEAD_BYTES: usize = OUTER_HEADER_BYTES + INNER_HEADER_BYTES + TAG_BYTES;

pub const MIN_OBJECT_BYTES: usize = OUTER_HEADER_BYTES + MIN_INNER_BYTES + TAG_BYTES;

pub const MAX_OBJECT_BYTES: usize = CHUNK_BYTES + OVERHEAD_BYTES;

pub const FLAG_ZSTD: u8 = 0b0000_0001;

pub const ZSTD_LEVEL: i32 = 3;

const ROOT_CONTEXT: &str = "centraid backup v5 root";
const NAME_CONTEXT: &str = "centraid backup v5 name";
const OBJECT_CONTEXT: &str = "centraid backup v5 object";
const NONCE_CONTEXT: &str = "centraid backup v5 nonce";
const AAD_BYTES: usize = HEADER_BYTES + 32 + 1 + 32;

#[must_use]
pub fn padme_len(len: usize) -> usize {
    if len <= MIN_INNER_BYTES {
        return MIN_INNER_BYTES;
    }
    let e = len.ilog2();
    let s = e.ilog2() + 1;
    let last_bits = e - s;
    let mask = (1_usize << last_bits) - 1;
    (len.saturating_add(mask) & !mask).min(MAX_INNER_BYTES)
}

#[derive(Clone)]
pub struct BackupKeys {
    k_backup: [u8; 32],
    k_name: [u8; 32],
    k_obj: [u8; 32],
    k_nonce: [u8; 32],
    vault_id: [u8; 32],
}

impl BackupKeys {
    #[must_use]
    pub fn from_root(root_key: &[u8; 32], vault_id: &[u8; 32]) -> Self {
        let k_backup = blake3::derive_key(ROOT_CONTEXT, root_key);
        Self {
            k_backup,
            k_name: blake3::derive_key(NAME_CONTEXT, &k_backup),
            k_obj: blake3::derive_key(OBJECT_CONTEXT, &k_backup),
            k_nonce: blake3::derive_key(NONCE_CONTEXT, &k_backup),
            vault_id: *vault_id,
        }
    }

    #[must_use]
    pub const fn vault_id(&self) -> &[u8; 32] {
        &self.vault_id
    }

    #[must_use]
    pub const fn k_backup(&self) -> &[u8; 32] {
        &self.k_backup
    }

    #[must_use]
    pub const fn k_name(&self) -> &[u8; 32] {
        &self.k_name
    }

    #[must_use]
    pub const fn k_obj(&self) -> &[u8; 32] {
        &self.k_obj
    }

    #[must_use]
    pub const fn k_nonce(&self) -> &[u8; 32] {
        &self.k_nonce
    }
}

impl Drop for BackupKeys {
    fn drop(&mut self) {
        self.k_backup.zeroize();
        self.k_name.zeroize();
        self.k_obj.zeroize();
        self.k_nonce.zeroize();
    }
}

impl fmt::Debug for BackupKeys {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("BackupKeys(<redacted>)")
    }
}

fn parse_hex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64
        || !text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    let mut out = [0_u8; 32];
    hex::decode_to_slice(text, &mut out).ok()?;
    Some(out)
}

macro_rules! hex32 {
    ($type:ident, $what:literal) => {
        impl $type {
            #[must_use]
            pub const fn as_bytes(&self) -> &[u8; 32] {
                &self.0
            }

            #[must_use]
            pub const fn from_bytes(bytes: [u8; 32]) -> Self {
                Self(bytes)
            }

            #[must_use]
            pub fn to_hex(&self) -> String {
                hex::encode(self.0)
            }

            pub fn from_hex(text: &str) -> Result<Self, SealedError> {
                parse_hex32(text)
                    .map(Self)
                    .ok_or(SealedError::NotHex { what: $what })
            }
        }

        impl fmt::Display for $type {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.to_hex())
            }
        }

        impl fmt::Debug for $type {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "{}({})", stringify!($type), self.to_hex())
            }
        }

        impl FromStr for $type {
            type Err = SealedError;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                Self::from_hex(text)
            }
        }

        impl serde::Serialize for $type {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.to_hex())
            }
        }

        impl<'de> serde::Deserialize<'de> for $type {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = <String as serde::Deserialize>::deserialize(deserializer)?;
                Self::from_hex(&text).map_err(serde::de::Error::custom)
            }
        }
    };
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name([u8; 32]);
hex32!(Name, "an object name");

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlaintextHash([u8; 32]);
hex32!(PlaintextHash, "a plaintext hash");

impl PlaintextHash {
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Digest([u8; 32]);
hex32!(Digest, "a digest");

impl Digest {
    #[must_use]
    pub fn of(sealed: &[u8]) -> Self {
        Self(*blake3::hash(sealed).as_bytes())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    Records,
    Thumbnails,
    Originals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum KindTag {
    RecordsNode = 1,
    BlobChunk = 2,
    BlobManifest = 3,
}

impl KindTag {
    #[must_use]
    pub const fn byte(self) -> u8 {
        self as u8
    }

    #[must_use]
    pub const fn from_byte(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::RecordsNode),
            2 => Some(Self::BlobChunk),
            3 => Some(Self::BlobManifest),
            _ => None,
        }
    }

    #[must_use]
    pub const fn for_class(class: Class) -> Self {
        match class {
            Class::Records => Self::RecordsNode,
            Class::Thumbnails | Class::Originals => Self::BlobChunk,
        }
    }
}

impl Class {
    pub const ALL: [Self; 3] = [Self::Records, Self::Thumbnails, Self::Originals];

    #[must_use]
    pub const fn byte(self) -> u8 {
        match self {
            Self::Records => 1,
            Self::Thumbnails => 2,
            Self::Originals => 3,
        }
    }

    #[must_use]
    pub const fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::Records),
            2 => Some(Self::Thumbnails),
            3 => Some(Self::Originals),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EncodingProfile {
    Raw = 0,
    Zstd157L3 = 1,
}

impl EncodingProfile {
    #[must_use]
    pub const fn byte(self) -> u8 {
        self as u8
    }

    #[must_use]
    pub const fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Raw),
            1 => Some(Self::Zstd157L3),
            _ => None,
        }
    }

    #[must_use]
    pub const fn default_for(class: Class) -> Self {
        match class {
            Class::Records => Self::Zstd157L3,
            Class::Thumbnails | Class::Originals => Self::Raw,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ref {
    pub name: Name,
    pub digest: Digest,
    pub len: u32,
    pub class: Class,
    pub profile: EncodingProfile,
}

pub const REF_BYTES: usize = 70;

pub const RECORDS_REF_BYTES: usize = 69;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordsRef {
    pub name: Name,
    pub digest: Digest,
    pub len: u32,
    pub profile: EncodingProfile,
}

impl RecordsRef {
    #[must_use]
    pub fn encode(&self) -> [u8; RECORDS_REF_BYTES] {
        let mut bytes = [0; RECORDS_REF_BYTES];
        bytes[..32].copy_from_slice(self.name.as_bytes());
        bytes[32..64].copy_from_slice(self.digest.as_bytes());
        bytes[64..68].copy_from_slice(&self.len.to_be_bytes());
        bytes[68] = self.profile.byte();
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SealedError> {
        let bytes: &[u8; RECORDS_REF_BYTES] = bytes.try_into().map_err(|_| SealedError::BadRef)?;
        let len = u32::from_be_bytes(bytes[64..68].try_into().map_err(|_| SealedError::BadRef)?);
        if !(MIN_OBJECT_BYTES..=MAX_OBJECT_BYTES).contains(&(len as usize)) {
            return Err(SealedError::BadRef);
        }
        Ok(Self {
            name: Name(bytes[..32].try_into().map_err(|_| SealedError::BadRef)?),
            digest: Digest(bytes[32..64].try_into().map_err(|_| SealedError::BadRef)?),
            len,
            profile: EncodingProfile::from_byte(bytes[68]).ok_or(SealedError::BadRef)?,
        })
    }
}

impl From<RecordsRef> for Ref {
    fn from(value: RecordsRef) -> Self {
        Self {
            name: value.name,
            digest: value.digest,
            len: value.len,
            class: Class::Records,
            profile: value.profile,
        }
    }
}

impl TryFrom<Ref> for RecordsRef {
    type Error = SealedError;

    fn try_from(value: Ref) -> Result<Self, Self::Error> {
        if value.class != Class::Records {
            return Err(SealedError::BadRef);
        }
        Ok(Self {
            name: value.name,
            digest: value.digest,
            len: value.len,
            profile: value.profile,
        })
    }
}

impl Ref {
    #[must_use]
    pub fn encode(&self) -> [u8; REF_BYTES] {
        let mut out = [0_u8; REF_BYTES];
        out[..32].copy_from_slice(self.name.as_bytes());
        out[32..64].copy_from_slice(self.digest.as_bytes());
        out[64..68].copy_from_slice(&self.len.to_be_bytes());
        out[68] = self.class.byte();
        out[69] = self.profile.byte();
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SealedError> {
        let bytes: &[u8; REF_BYTES] = bytes.try_into().map_err(|_| SealedError::BadRef)?;
        let mut name = [0_u8; 32];
        name.copy_from_slice(&bytes[..32]);
        let mut digest = [0_u8; 32];
        digest.copy_from_slice(&bytes[32..64]);
        let mut len = [0_u8; 4];
        len.copy_from_slice(&bytes[64..68]);
        let class = Class::from_byte(bytes[68]).ok_or(SealedError::BadRef)?;
        let profile = EncodingProfile::from_byte(bytes[69]).ok_or(SealedError::BadRef)?;
        if class != Class::Records && profile != EncodingProfile::Raw {
            return Err(SealedError::BadRef);
        }
        Ok(Self {
            name: Name(name),
            digest: Digest(digest),
            len: u32::from_be_bytes(len),
            class,
            profile,
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Sealed {
    pub kind: KindTag,
    pub name: Name,
    pub digest: Digest,
    pub class: Class,
    pub profile: EncodingProfile,
    pub flags: u8,
    pub object: Vec<u8>,
}

impl fmt::Debug for Sealed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Sealed")
            .field("name", &self.name)
            .field("class", &self.class)
            .field("profile", &self.profile)
            .field("flags", &self.flags)
            .field("len", &self.object.len())
            .finish()
    }
}

impl Sealed {
    pub fn records_reference(&self) -> Result<RecordsRef, SealedError> {
        if self.kind != KindTag::RecordsNode {
            return Err(SealedError::BadRef);
        }
        RecordsRef::try_from(self.reference())
    }

    #[must_use]
    pub fn reference(&self) -> Ref {
        Ref {
            name: self.name,
            digest: self.digest,
            len: u32::try_from(self.object.len()).unwrap_or(u32::MAX),
            class: self.class,
            profile: self.profile,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SealedError {
    #[error("a chunk is at most {CHUNK_BYTES} bytes; this one is {0}")]
    TooLarge(usize),
    #[error("{what} is not 64 lowercase hex characters")]
    NotHex { what: &'static str },
    #[error("the object reference is malformed")]
    BadRef,
    #[error("the object is damaged: {0}")]
    Damaged(&'static str),
    #[error("the cipher refused to seal")]
    Seal,
    #[error("the owned chunk needs {required} bytes of capacity; it has {capacity}")]
    InsufficientCapacity { required: usize, capacity: usize },
}

#[must_use]
pub fn chunk_name(keys: &BackupKeys, chunk_hash: &PlaintextHash) -> Name {
    hashed_name(keys, b"csb5-chunk", chunk_hash)
}

#[must_use]
pub fn manifest_name(keys: &BackupKeys, blob_hash: &PlaintextHash) -> Name {
    hashed_name(keys, b"csb5-manifest", blob_hash)
}

fn hashed_name(keys: &BackupKeys, domain: &[u8], hash: &PlaintextHash) -> Name {
    let mut hasher = blake3::Hasher::new_keyed(keys.k_name());
    hasher.update(domain);
    hasher.update(hash.as_bytes());
    Name(*hasher.finalize().as_bytes())
}

pub const MANIFEST_HEADER_BYTES: usize = 4 + 32 + 8 + 4;
pub const MAX_MANIFEST_CHUNKS: usize = (CHUNK_BYTES - MANIFEST_HEADER_BYTES) / 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlobManifest {
    pub blob_hash: PlaintextHash,
    pub total_size: u64,
    pub chunk_hashes: Vec<PlaintextHash>,
}

impl BlobManifest {
    pub fn validate(&self) -> Result<(), SealedError> {
        let chunk_bytes = CHUNK_BYTES as u64;
        let count = self.total_size.div_ceil(chunk_bytes);
        if self.total_size <= chunk_bytes
            || self.chunk_hashes.len() > MAX_MANIFEST_CHUNKS
            || u64::try_from(self.chunk_hashes.len()).ok() != Some(count)
        {
            return Err(SealedError::Damaged(
                "the blob manifest size and chunk count disagree",
            ));
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, SealedError> {
        self.validate()?;
        let mut bytes = Vec::with_capacity(MANIFEST_HEADER_BYTES + 32 * self.chunk_hashes.len());
        self.append_body(&mut bytes)?;
        Ok(bytes)
    }

    fn append_body(&self, bytes: &mut Vec<u8>) -> Result<(), SealedError> {
        bytes.extend_from_slice(b"CBM1");
        bytes.extend_from_slice(self.blob_hash.as_bytes());
        bytes.extend_from_slice(&self.total_size.to_be_bytes());
        bytes.extend_from_slice(
            &u32::try_from(self.chunk_hashes.len())
                .map_err(|_| SealedError::TooLarge(self.chunk_hashes.len()))?
                .to_be_bytes(),
        );
        for hash in &self.chunk_hashes {
            bytes.extend_from_slice(hash.as_bytes());
        }
        Ok(())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SealedError> {
        if bytes.len() < MANIFEST_HEADER_BYTES
            || bytes.len() > CHUNK_BYTES
            || &bytes[..4] != b"CBM1"
        {
            return Err(SealedError::Damaged("the blob manifest header is wrong"));
        }
        let count =
            u32::from_be_bytes(bytes[44..48].try_into().map_err(|_| SealedError::BadRef)?) as usize;
        if count > MAX_MANIFEST_CHUNKS || bytes.len() != MANIFEST_HEADER_BYTES + count * 32 {
            return Err(SealedError::Damaged("the blob manifest length is wrong"));
        }
        let manifest = Self {
            blob_hash: PlaintextHash(bytes[4..36].try_into().map_err(|_| SealedError::BadRef)?),
            total_size: u64::from_be_bytes(
                bytes[36..44].try_into().map_err(|_| SealedError::BadRef)?,
            ),
            chunk_hashes: bytes[48..]
                .chunks_exact(32)
                .map(|hash| {
                    hash.try_into()
                        .map(PlaintextHash)
                        .map_err(|_| SealedError::BadRef)
                })
                .collect::<Result<Vec<_>, _>>()?,
        };
        manifest.validate()?;
        Ok(manifest)
    }
}

pub fn seal_records(keys: &BackupKeys, plaintext: &[u8]) -> Result<Sealed, SealedError> {
    seal(keys, Class::Records, plaintext)
}

pub fn open_records(
    keys: &BackupKeys,
    reference: &RecordsRef,
    object: &[u8],
) -> Result<Vec<u8>, SealedError> {
    open(keys, &(*reference).into(), object)
}

pub fn open_records_named_owned(
    keys: &BackupKeys,
    name: &Name,
    object: Vec<u8>,
    max_plaintext: usize,
) -> Result<Vec<u8>, SealedError> {
    records_bound(&object, max_plaintext)?;
    open_kind_owned_bounded(
        keys,
        name,
        KindTag::RecordsNode,
        None,
        object,
        max_plaintext,
    )
}

pub fn open_records_owned_bounded(
    keys: &BackupKeys,
    reference: &RecordsRef,
    object: Vec<u8>,
    max_plaintext: usize,
) -> Result<Vec<u8>, SealedError> {
    records_bound(&object, max_plaintext)?;
    outer_nonce(&object, Some(&reference.digest), Some(reference.len))?;
    open_kind_owned_bounded(
        keys,
        &reference.name,
        KindTag::RecordsNode,
        Some(reference.profile),
        object,
        max_plaintext,
    )
}

fn records_bound(object: &[u8], max_plaintext: usize) -> Result<(), SealedError> {
    if max_plaintext > CHUNK_BYTES {
        return Err(SealedError::BadRef);
    }
    let max_object = padme_len(INNER_HEADER_BYTES + max_plaintext) + OUTER_HEADER_BYTES + TAG_BYTES;
    if object.len() > max_object {
        return Err(SealedError::Damaged(
            "its records object exceeds the node bound",
        ));
    }
    Ok(())
}

pub fn seal_blob_chunk(keys: &BackupKeys, plaintext: &[u8]) -> Result<Sealed, SealedError> {
    seal(keys, Class::Originals, plaintext)
}

pub fn seal_blob_chunk_owned(
    keys: &BackupKeys,
    mut plaintext: Vec<u8>,
) -> Result<Sealed, SealedError> {
    if plaintext.len() > CHUNK_BYTES {
        return Err(SealedError::TooLarge(plaintext.len()));
    }
    let len = plaintext.len();
    let padded_len = padme_len(INNER_HEADER_BYTES + len);
    let required = padded_len + OUTER_HEADER_BYTES + TAG_BYTES;
    if plaintext.capacity() < required {
        return Err(SealedError::InsufficientCapacity {
            required,
            capacity: plaintext.capacity(),
        });
    }
    let name = chunk_name(keys, &PlaintextHash::of(&plaintext));
    plaintext.resize(padded_len, 0);
    plaintext.copy_within(..len, INNER_HEADER_BYTES);
    plaintext[0] = 0;
    plaintext[1] = KindTag::BlobChunk.byte();
    plaintext[2] = EncodingProfile::Raw.byte();
    plaintext[3..INNER_HEADER_BYTES].copy_from_slice(&(len as u32).to_be_bytes());
    let aad = aad_of(keys, KindTag::BlobChunk.byte(), &name);
    let nonce = nonce_of(keys, &aad, &plaintext);
    let object = encrypt_padded_inner(keys, &aad, nonce, plaintext)?;
    Ok(Sealed {
        name,
        digest: Digest::of(&object),
        class: Class::Originals,
        kind: KindTag::BlobChunk,
        profile: EncodingProfile::Raw,
        flags: 0,
        object,
    })
}

pub fn open_blob_chunk(
    keys: &BackupKeys,
    expected_hash: &PlaintextHash,
    object: &[u8],
) -> Result<Vec<u8>, SealedError> {
    let plaintext = open_kind_checked(
        keys,
        &chunk_name(keys, expected_hash),
        KindTag::BlobChunk,
        Some(EncodingProfile::Raw),
        None,
        None,
        object,
    )?;
    if PlaintextHash::of(&plaintext) != *expected_hash {
        return Err(SealedError::Damaged(
            "the chunk hash is not the one asked for",
        ));
    }
    Ok(plaintext)
}

pub fn open_blob_chunk_owned(
    keys: &BackupKeys,
    expected_hash: &PlaintextHash,
    object: Vec<u8>,
) -> Result<Vec<u8>, SealedError> {
    let plaintext = open_kind_owned(
        keys,
        &chunk_name(keys, expected_hash),
        KindTag::BlobChunk,
        Some(EncodingProfile::Raw),
        object,
    )?;
    if PlaintextHash::of(&plaintext) != *expected_hash {
        return Err(SealedError::Damaged(
            "the chunk hash is not the one asked for",
        ));
    }
    Ok(plaintext)
}

pub fn seal_blob_manifest(
    keys: &BackupKeys,
    manifest: &BlobManifest,
) -> Result<Sealed, SealedError> {
    let (name, inner) = manifest_inner(keys, manifest)?;
    seal_manifest_inner(keys, name, inner)
}

pub fn seal_blob_manifest_owned(
    keys: &BackupKeys,
    manifest: BlobManifest,
) -> Result<Sealed, SealedError> {
    let (name, inner) = manifest_inner(keys, &manifest)?;
    drop(manifest);
    seal_manifest_inner(keys, name, inner)
}

fn manifest_inner(
    keys: &BackupKeys,
    manifest: &BlobManifest,
) -> Result<(Name, Vec<u8>), SealedError> {
    manifest.validate()?;
    let name = manifest_name(keys, &manifest.blob_hash);
    let body_len = MANIFEST_HEADER_BYTES + 32 * manifest.chunk_hashes.len();
    let padded_len = padme_len(INNER_HEADER_BYTES + body_len);
    let mut inner = Vec::with_capacity(padded_len + OUTER_HEADER_BYTES + TAG_BYTES);
    inner.resize(INNER_HEADER_BYTES, 0);
    inner[1] = KindTag::BlobManifest.byte();
    inner[2] = EncodingProfile::Raw.byte();
    inner[3..INNER_HEADER_BYTES].copy_from_slice(&(body_len as u32).to_be_bytes());
    manifest.append_body(&mut inner)?;
    inner.resize(padded_len, 0);
    Ok((name, inner))
}

fn seal_manifest_inner(
    keys: &BackupKeys,
    name: Name,
    inner: Vec<u8>,
) -> Result<Sealed, SealedError> {
    let aad = aad_of(keys, KindTag::BlobManifest.byte(), &name);
    let nonce = nonce_of(keys, &aad, &inner);
    let object = encrypt_padded_inner(keys, &aad, nonce, inner)?;
    Ok(Sealed {
        name,
        digest: Digest::of(&object),
        class: Class::Originals,
        kind: KindTag::BlobManifest,
        profile: EncodingProfile::Raw,
        flags: 0,
        object,
    })
}

pub fn open_blob_manifest(
    keys: &BackupKeys,
    expected_hash: &PlaintextHash,
    total_size: u64,
    object: &[u8],
) -> Result<BlobManifest, SealedError> {
    let body = open_kind_checked(
        keys,
        &manifest_name(keys, expected_hash),
        KindTag::BlobManifest,
        Some(EncodingProfile::Raw),
        None,
        None,
        object,
    )?;
    let manifest = BlobManifest::decode(&body)?;
    if manifest.blob_hash != *expected_hash || manifest.total_size != total_size {
        return Err(SealedError::Damaged(
            "the manifest is not the blob asked for",
        ));
    }
    Ok(manifest)
}

pub fn open_blob_manifest_owned(
    keys: &BackupKeys,
    expected_hash: &PlaintextHash,
    total_size: u64,
    object: Vec<u8>,
) -> Result<BlobManifest, SealedError> {
    let body = open_kind_owned(
        keys,
        &manifest_name(keys, expected_hash),
        KindTag::BlobManifest,
        Some(EncodingProfile::Raw),
        object,
    )?;
    let manifest = BlobManifest::decode(&body)?;
    if manifest.blob_hash != *expected_hash || manifest.total_size != total_size {
        return Err(SealedError::Damaged(
            "the manifest is not the blob asked for",
        ));
    }
    Ok(manifest)
}

#[must_use]
pub fn name_of_with_profile(
    keys: &BackupKeys,
    class: Class,
    profile: EncodingProfile,
    plaintext: &[u8],
) -> Name {
    let mut hasher = blake3::Hasher::new_keyed(keys.k_name());
    if class != Class::Records {
        return chunk_name(keys, &PlaintextHash::of(plaintext));
    }
    hasher.update(b"csb5-node");
    hasher.update(&[profile.byte()]);
    hasher.update(blake3::hash(plaintext).as_bytes());
    Name(*hasher.finalize().as_bytes())
}

#[must_use]
pub fn name_of(keys: &BackupKeys, class: Class, plaintext: &[u8]) -> Name {
    name_of_with_profile(keys, class, EncodingProfile::default_for(class), plaintext)
}

fn aad_of(keys: &BackupKeys, kind: u8, name: &Name) -> [u8; AAD_BYTES] {
    let mut aad = [0_u8; AAD_BYTES];
    aad[..4].copy_from_slice(&MAGIC);
    aad[4] = VERSION;
    aad[5..37].copy_from_slice(keys.vault_id());
    aad[37] = kind;
    aad[38..].copy_from_slice(name.as_bytes());
    aad
}

fn nonce_of(keys: &BackupKeys, aad: &[u8; AAD_BYTES], padded_inner: &[u8]) -> [u8; NONCE_BYTES] {
    let inner_hash = blake3::hash(padded_inner);
    let mut hasher = blake3::Hasher::new_keyed(keys.k_nonce());
    hasher.update(aad);
    hasher.update(inner_hash.as_bytes());
    let full = hasher.finalize();
    let mut nonce = [0_u8; NONCE_BYTES];
    nonce.copy_from_slice(&full.as_bytes()[..NONCE_BYTES]);
    nonce
}

fn build_padded_inner(
    flags: u8,
    inner_class: u8,
    inner_profile: u8,
    body: &[u8],
    padded_len: usize,
) -> Result<Vec<u8>, SealedError> {
    let body_len = u32::try_from(body.len()).map_err(|_| SealedError::TooLarge(body.len()))?;
    let inner_len = INNER_HEADER_BYTES
        .checked_add(body.len())
        .ok_or(SealedError::TooLarge(body.len()))?;
    if padded_len < inner_len {
        return Err(SealedError::Seal);
    }
    let mut padded_inner = Vec::with_capacity(padded_len + OUTER_HEADER_BYTES + TAG_BYTES);
    padded_inner.resize(padded_len, 0);
    padded_inner[0] = flags;
    padded_inner[1] = inner_class;
    padded_inner[2] = inner_profile;
    padded_inner[3..INNER_HEADER_BYTES].copy_from_slice(&body_len.to_be_bytes());
    padded_inner[INNER_HEADER_BYTES..inner_len].copy_from_slice(body);
    Ok(padded_inner)
}

#[cfg(test)]
fn encrypt_inner_with_nonce(
    keys: &BackupKeys,
    aad: &[u8; AAD_BYTES],
    nonce: [u8; NONCE_BYTES],
    padded_inner: &[u8],
) -> Result<Vec<u8>, SealedError> {
    let mut inner = Vec::with_capacity(padded_inner.len() + OUTER_HEADER_BYTES + TAG_BYTES);
    inner.extend_from_slice(padded_inner);
    encrypt_padded_inner(keys, aad, nonce, inner)
}

fn encrypt_padded_inner(
    keys: &BackupKeys,
    aad: &[u8; AAD_BYTES],
    nonce: [u8; NONCE_BYTES],
    mut inner: Vec<u8>,
) -> Result<Vec<u8>, SealedError> {
    let cipher = XChaCha20Poly1305::new(&Key::from(*keys.k_obj()));
    cipher
        .encrypt_in_place(&XNonce::from(nonce), aad, &mut inner)
        .map_err(|_| SealedError::Seal)?;
    let ciphertext_len = inner.len();
    inner.resize(ciphertext_len + OUTER_HEADER_BYTES, 0);
    inner.copy_within(..ciphertext_len, OUTER_HEADER_BYTES);
    inner[..4].copy_from_slice(&MAGIC);
    inner[4] = VERSION;
    inner[HEADER_BYTES..OUTER_HEADER_BYTES].copy_from_slice(&nonce);
    Ok(inner)
}

fn frame(
    keys: &BackupKeys,
    name: &Name,
    flags: u8,
    class: u8,
    profile: u8,
    body: &[u8],
) -> Result<Vec<u8>, SealedError> {
    let inner_len = INNER_HEADER_BYTES
        .checked_add(body.len())
        .ok_or(SealedError::TooLarge(body.len()))?;
    let padded_inner = build_padded_inner(flags, class, profile, body, padme_len(inner_len))?;
    let aad = aad_of(keys, class, name);
    let nonce = nonce_of(keys, &aad, &padded_inner);
    encrypt_padded_inner(keys, &aad, nonce, padded_inner)
}

pub fn seal_with_profile(
    keys: &BackupKeys,
    class: Class,
    profile: EncodingProfile,
    plaintext: &[u8],
) -> Result<Sealed, SealedError> {
    if plaintext.len() > CHUNK_BYTES {
        return Err(SealedError::TooLarge(plaintext.len()));
    }
    if class != Class::Records && profile != EncodingProfile::Raw {
        return Err(SealedError::Seal);
    }
    let name = name_of_with_profile(keys, class, profile, plaintext);
    let compressed = match (class, profile) {
        (Class::Records, EncodingProfile::Zstd157L3) => {
            let candidate =
                zstd::bulk::compress(plaintext, ZSTD_LEVEL).map_err(|_| SealedError::Seal)?;
            (candidate.len() < plaintext.len()).then_some(candidate)
        }
        (_, EncodingProfile::Raw) => None,
        _ => return Err(SealedError::Seal),
    };
    let (flags, body): (u8, &[u8]) = match compressed.as_deref() {
        Some(shorter) => (FLAG_ZSTD, shorter),
        None => (0, plaintext),
    };
    let kind = KindTag::for_class(class);
    let object = frame(keys, &name, flags, kind.byte(), profile.byte(), body)?;
    Ok(Sealed {
        name,
        digest: Digest::of(&object),
        class,
        kind,
        profile,
        flags,
        object,
    })
}

pub fn records_ref(keys: &BackupKeys, name: &Name, plaintext: &[u8]) -> Result<Ref, SealedError> {
    let profile = [EncodingProfile::Zstd157L3, EncodingProfile::Raw]
        .into_iter()
        .find(|&profile| name_of_with_profile(keys, Class::Records, profile, plaintext) == *name)
        .ok_or(SealedError::Damaged(
            "records name does not match its plaintext",
        ))?;
    Ok(seal_with_profile(keys, Class::Records, profile, plaintext)?.reference())
}

pub fn seal(keys: &BackupKeys, class: Class, plaintext: &[u8]) -> Result<Sealed, SealedError> {
    seal_with_profile(keys, class, EncodingProfile::default_for(class), plaintext)
}

fn outer_nonce(
    object: &[u8],
    digest: Option<&Digest>,
    len: Option<u32>,
) -> Result<[u8; NONCE_BYTES], SealedError> {
    if let Some(len) = len
        && usize::try_from(len).ok() != Some(object.len())
    {
        return Err(SealedError::Damaged("its length is not the reference's"));
    }
    if let Some(digest) = digest
        && Digest::of(object) != *digest
    {
        return Err(SealedError::Damaged("its digest is not the reference's"));
    }
    if object.len() < MIN_OBJECT_BYTES || object.len() > MAX_OBJECT_BYTES {
        return Err(SealedError::Damaged("its length cannot be an object"));
    }
    if object[..4] != MAGIC {
        return Err(SealedError::Damaged("the magic is wrong"));
    }
    match object[4] {
        VERSION => {
            let nonce: [u8; NONCE_BYTES] = object[HEADER_BYTES..OUTER_HEADER_BYTES]
                .try_into()
                .map_err(|_| SealedError::Damaged("its nonce is cut short"))?;
            Ok(nonce)
        }
        _ => Err(SealedError::Damaged("unsupported sealed version")),
    }
}

fn open_kind_checked(
    keys: &BackupKeys,
    name: &Name,
    kind: KindTag,
    expected_profile: Option<EncodingProfile>,
    digest: Option<&Digest>,
    len: Option<u32>,
    object: &[u8],
) -> Result<Vec<u8>, SealedError> {
    let nonce = outer_nonce(object, digest, len)?;
    let aad = aad_of(keys, kind.byte(), name);
    let cipher = XChaCha20Poly1305::new(&Key::from(*keys.k_obj()));
    let padded_inner = cipher
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &object[OUTER_HEADER_BYTES..],
                aad: &aad,
            },
        )
        .map_err(|_| SealedError::Damaged("it does not open"))?;
    open_inner(
        keys,
        name,
        kind,
        expected_profile,
        nonce,
        padded_inner,
        CHUNK_BYTES,
    )
}

fn open_kind_owned(
    keys: &BackupKeys,
    name: &Name,
    kind: KindTag,
    expected_profile: Option<EncodingProfile>,
    object: Vec<u8>,
) -> Result<Vec<u8>, SealedError> {
    open_kind_owned_bounded(keys, name, kind, expected_profile, object, CHUNK_BYTES)
}

fn open_kind_owned_bounded(
    keys: &BackupKeys,
    name: &Name,
    kind: KindTag,
    expected_profile: Option<EncodingProfile>,
    mut object: Vec<u8>,
    max_plaintext: usize,
) -> Result<Vec<u8>, SealedError> {
    let nonce = outer_nonce(&object, None, None)?;
    let aad = aad_of(keys, kind.byte(), name);
    let ciphertext_len = object.len() - OUTER_HEADER_BYTES;
    object.copy_within(OUTER_HEADER_BYTES.., 0);
    object.truncate(ciphertext_len);
    XChaCha20Poly1305::new(&Key::from(*keys.k_obj()))
        .decrypt_in_place(&XNonce::from(nonce), &aad, &mut object)
        .map_err(|_| SealedError::Damaged("it does not open"))?;
    open_inner(
        keys,
        name,
        kind,
        expected_profile,
        nonce,
        object,
        max_plaintext,
    )
}

fn open_inner(
    keys: &BackupKeys,
    name: &Name,
    kind: KindTag,
    expected_profile: Option<EncodingProfile>,
    nonce: [u8; NONCE_BYTES],
    mut padded_inner: Vec<u8>,
    max_plaintext: usize,
) -> Result<Vec<u8>, SealedError> {
    if padded_inner.len() < MIN_INNER_BYTES || padded_inner.len() > MAX_INNER_BYTES {
        return Err(SealedError::Damaged("its inner length is out of bounds"));
    }
    let flags = padded_inner[0];
    let inner_class = padded_inner[1];
    let inner_profile = EncodingProfile::from_byte(padded_inner[2])
        .ok_or(SealedError::Damaged("its encoding profile is unknown"))?;
    let body_len_bytes: [u8; 4] = padded_inner[3..INNER_HEADER_BYTES]
        .try_into()
        .map_err(|_| SealedError::Damaged("its inner header is cut short"))?;
    let body_len = usize::try_from(u32::from_be_bytes(body_len_bytes))
        .map_err(|_| SealedError::Damaged("its body length overflows"))?;
    if flags & !FLAG_ZSTD != 0 {
        return Err(SealedError::Damaged("it sets an unknown flag"));
    }
    if inner_class != kind.byte() {
        return Err(SealedError::Damaged("its class is not the one asked for"));
    }
    if let Some(expected) = expected_profile
        && inner_profile != expected
    {
        return Err(SealedError::Damaged(
            "its encoding profile is not the reference's",
        ));
    }
    if kind != KindTag::RecordsNode
        && (flags & FLAG_ZSTD != 0 || inner_profile != EncodingProfile::Raw)
    {
        return Err(SealedError::Damaged("media classes are never compressed"));
    }
    if inner_profile == EncodingProfile::Raw && (flags & FLAG_ZSTD != 0) {
        return Err(SealedError::Damaged(
            "raw encoding profile cannot set compression flag",
        ));
    }
    let inner_len = INNER_HEADER_BYTES
        .checked_add(body_len)
        .ok_or(SealedError::Damaged("its body length overflows"))?;
    if body_len > CHUNK_BYTES || inner_len > padded_inner.len() {
        return Err(SealedError::Damaged("its body length cannot fit"));
    }
    if flags & FLAG_ZSTD == 0 && body_len > max_plaintext {
        return Err(SealedError::Damaged("its plaintext exceeds the node bound"));
    }
    if padded_inner.len() != padme_len(inner_len) {
        return Err(SealedError::Damaged("its padding length is not canonical"));
    }
    if !padded_inner[inner_len..].iter().all(|&byte| byte == 0) {
        return Err(SealedError::Damaged("its padding is not zero"));
    }
    let aad = aad_of(keys, kind.byte(), name);
    if nonce != nonce_of(keys, &aad, &padded_inner) {
        return Err(SealedError::Damaged("its nonce is not the derived one"));
    }
    let plaintext = if flags & FLAG_ZSTD == 0 {
        if kind == KindTag::RecordsNode && inner_profile == EncodingProfile::Zstd157L3 {
            let canonical =
                zstd::bulk::compress(&padded_inner[INNER_HEADER_BYTES..inner_len], ZSTD_LEVEL)
                    .map_err(|_| {
                        SealedError::Damaged("its records encoding could not be checked")
                    })?;
            if canonical.len() < body_len {
                return Err(SealedError::Damaged(
                    "its records compression is not canonical",
                ));
            }
        }
        padded_inner.copy_within(INNER_HEADER_BYTES..inner_len, 0);
        padded_inner.truncate(body_len);
        padded_inner
    } else {
        let body = &padded_inner[INNER_HEADER_BYTES..inner_len];
        let mut plain = zstd::bulk::decompress(body, max_plaintext)
            .map_err(|_| SealedError::Damaged("its body does not decompress within a chunk"))?;
        if body.len() >= plain.len() {
            return Err(SealedError::Damaged(
                "it is flagged compressed but is not shorter",
            ));
        }
        let canonical = zstd::bulk::compress(&plain, ZSTD_LEVEL)
            .map_err(|_| SealedError::Damaged("its records encoding could not be checked"))?;
        if canonical != body {
            return Err(SealedError::Damaged(
                "its records compression is not canonical",
            ));
        }
        plain.shrink_to_fit();
        plain
    };
    if plaintext.len() > CHUNK_BYTES {
        return Err(SealedError::Damaged("it is larger than a chunk"));
    }
    let expected_name = match kind {
        KindTag::RecordsNode => {
            name_of_with_profile(keys, Class::Records, inner_profile, &plaintext)
        }
        KindTag::BlobChunk => chunk_name(keys, &PlaintextHash::of(&plaintext)),
        KindTag::BlobManifest => manifest_name(keys, &BlobManifest::decode(&plaintext)?.blob_hash),
    };
    if expected_name != *name {
        return Err(SealedError::Damaged("its plaintext is not the one named"));
    }
    Ok(plaintext)
}

pub fn open_checked_with_profile(
    keys: &BackupKeys,
    name: &Name,
    class: Class,
    expected_profile: Option<EncodingProfile>,
    digest: Option<&Digest>,
    len: Option<u32>,
    object: &[u8],
) -> Result<Vec<u8>, SealedError> {
    open_kind_checked(
        keys,
        name,
        KindTag::for_class(class),
        expected_profile,
        digest,
        len,
        object,
    )
}

pub fn open_checked(
    keys: &BackupKeys,
    name: &Name,
    class: Class,
    digest: Option<&Digest>,
    len: Option<u32>,
    object: &[u8],
) -> Result<Vec<u8>, SealedError> {
    open_checked_with_profile(keys, name, class, None, digest, len, object)
}

pub fn open(keys: &BackupKeys, reference: &Ref, object: &[u8]) -> Result<Vec<u8>, SealedError> {
    open_checked_with_profile(
        keys,
        &reference.name,
        reference.class,
        Some(reference.profile),
        Some(&reference.digest),
        Some(reference.len),
        object,
    )
}

#[cfg(test)]
#[doc(hidden)]
pub fn forge(
    keys: &BackupKeys,
    name: &Name,
    flags: u8,
    class: u8,
    body: &[u8],
) -> Result<Vec<u8>, SealedError> {
    let profile = if class == KindTag::RecordsNode.byte() {
        EncodingProfile::Zstd157L3
    } else {
        EncodingProfile::Raw
    }
    .byte();
    frame(keys, name, flags, class, profile, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> BackupKeys {
        BackupKeys::from_root(&[7; 32], &[42; 32])
    }

    fn compressible(len: usize) -> Vec<u8> {
        b"SQLite format 3\0 rows, rows. "
            .iter()
            .copied()
            .cycle()
            .take(len)
            .collect()
    }

    fn incompressible(len: usize) -> Vec<u8> {
        let mut out = vec![0_u8; len];
        blake3::Hasher::new()
            .update(b"incompressible")
            .finalize_xof()
            .fill(&mut out);
        out
    }

    fn seal_raw_inner(
        keys: &BackupKeys,
        aad_class: u8,
        name: &Name,
        padded_inner: &[u8],
    ) -> Vec<u8> {
        let aad = aad_of(keys, aad_class, name);
        let nonce = nonce_of(keys, &aad, padded_inner);
        encrypt_inner_with_nonce(keys, &aad, nonce, padded_inner).expect("encrypts")
    }

    #[test]
    fn constants_match_the_csb5_wire_budget() {
        assert_eq!(FORMAT_NAME, "centraid-sealed/5");
        assert_eq!(MAGIC, *b"CSB5");
        assert_eq!(VERSION, 5);
        assert_eq!(HEADER_BYTES, 5);
        assert_eq!(NONCE_BYTES, 24);
        assert_eq!(OUTER_HEADER_BYTES, 29);
        assert_eq!(INNER_HEADER_BYTES, 7);
        assert_eq!(TAG_BYTES, 16);
        assert_eq!(CHUNK_BYTES, 4_194_304);
        assert_eq!(MAX_INNER_BYTES, 4_194_311);
        assert_eq!(MIN_INNER_BYTES, 64);
        assert_eq!(OVERHEAD_BYTES, 52);
        assert_eq!(MIN_OBJECT_BYTES, 109);
        assert_eq!(MAX_OBJECT_BYTES, 4_194_356);
        assert_eq!(
            OUTER_HEADER_BYTES + MAX_INNER_BYTES + TAG_BYTES,
            MAX_OBJECT_BYTES
        );
    }

    #[test]
    fn padme_is_monotonic_idempotent_and_within_overhead_bounds() {
        assert_eq!(padme_len(0), MIN_INNER_BYTES);
        assert_eq!(padme_len(MIN_INNER_BYTES), MIN_INNER_BYTES);
        assert_eq!(padme_len(65), 72);
        assert_eq!(padme_len(73), 80);
        assert_eq!(padme_len(78), 80);
        assert_eq!(padme_len(MAX_INNER_BYTES), MAX_INNER_BYTES);
        assert_eq!(padme_len(MAX_INNER_BYTES + 100), MAX_INNER_BYTES);

        let mut prev = MIN_INNER_BYTES;
        for len in 0..=MAX_INNER_BYTES {
            let padded = padme_len(len);
            assert!(padded >= len.max(MIN_INNER_BYTES), "underflow at {len}");
            assert!(padded <= MAX_INNER_BYTES, "overflow at {len}");
            assert!(padded >= prev, "non-monotonic at {len}: {padded} < {prev}");
            assert_eq!(padme_len(padded), padded, "not idempotent at {len}");
            if len > MIN_INNER_BYTES {
                let e = len.ilog2();
                let s = e.ilog2() + 1;
                assert!(
                    (padded - len) * (1_usize << s) < len,
                    "exceeded 1/2^{s} bound at {len}: {padded}"
                );
                if len >= 65_536 {
                    assert!((padded - len) * 32 < len, "exceeded ~3% bound at {len}");
                }
            }
            prev = padded;
        }
    }

    #[test]
    fn the_same_plaintext_gives_the_same_object_and_only_records_compress() {
        let plain = compressible(5000);
        let one = seal(&keys(), Class::Records, &plain).expect("seals");
        let two = seal(&keys(), Class::Records, &plain).expect("seals");
        assert_eq!(one, two);
        assert!(one.object.len() < plain.len(), "records shrink");
        assert_eq!(one.flags, FLAG_ZSTD);
        assert_eq!(&one.object[..4], b"CSB5");
        assert_eq!(one.object[4], VERSION);

        let orig = seal(&keys(), Class::Originals, &plain).expect("seals");
        assert_eq!(orig.flags, 0, "originals never run zstd");
        assert!(orig.object.len() > plain.len());
        assert_ne!(one.name, orig.name);
        assert_ne!(one.digest, orig.digest);

        let thumb = seal(&keys(), Class::Thumbnails, &plain).expect("seals");
        assert_eq!(thumb.flags, 0, "thumbnails never run zstd");
        assert!(thumb.object.len() > plain.len());

        let elsewhere = seal(
            &BackupKeys::from_root(&[8; 32], &[42; 32]),
            Class::Records,
            &plain,
        )
        .unwrap();
        assert_ne!(one.name, elsewhere.name, "names are per vault");
        assert_ne!(one.object, elsewhere.object);
    }

    #[test]
    fn a_chunk_opens_to_its_plaintext_whatever_its_size() {
        for plain in [
            Vec::new(),
            vec![1],
            compressible(100),
            incompressible(100),
            compressible(CHUNK_BYTES),
            incompressible(CHUNK_BYTES),
        ] {
            for class in Class::ALL {
                let sealed = seal(&keys(), class, &plain).expect("seals");
                assert_eq!(
                    open(&keys(), &sealed.reference(), &sealed.object).unwrap(),
                    plain
                );
                assert!(sealed.object.len() >= MIN_OBJECT_BYTES);
                assert!(sealed.object.len() <= MAX_OBJECT_BYTES);
            }
        }
        let full_media = seal(&keys(), Class::Originals, &incompressible(CHUNK_BYTES)).unwrap();
        assert_eq!(full_media.object.len(), MAX_OBJECT_BYTES);

        assert!(matches!(
            seal(&keys(), Class::Records, &vec![0; CHUNK_BYTES + 1]),
            Err(SealedError::TooLarge(_))
        ));
    }

    #[test]
    fn a_ref_round_trips() {
        let sealed = seal(&keys(), Class::Originals, b"photo").unwrap();
        let reference = sealed.reference();
        assert_eq!(Ref::decode(&reference.encode()).unwrap(), reference);
        assert!(Ref::decode(&reference.encode()[1..]).is_err());
        let mut bad = reference.encode();
        bad[68] = 9;
        assert!(Ref::decode(&bad).is_err());
    }

    fn damaged(result: Result<Vec<u8>, SealedError>) -> &'static str {
        match result {
            Err(SealedError::Damaged(why)) => why,
            other => panic!("expected damaged, got {other:?}"),
        }
    }

    #[test]
    fn every_tamper_opens_as_damaged() {
        let plain = compressible(3000);
        let sealed = seal(&keys(), Class::Records, &plain).unwrap();
        let reference = sealed.reference();

        let mut flipped = sealed.object.clone();
        *flipped.last_mut().unwrap() ^= 1;
        assert!(damaged(open(&keys(), &reference, &flipped)).contains("digest"));

        let mut wrong = reference;
        wrong.digest = Digest::of(b"other");
        assert!(damaged(open(&keys(), &wrong, &sealed.object)).contains("digest"));
        let mut wrong = reference;
        wrong.len += 1;
        assert!(damaged(open(&keys(), &wrong, &sealed.object)).contains("length"));
        let cut = &sealed.object[..sealed.object.len() - 1];
        assert!(damaged(open(&keys(), &reference, cut)).contains("length"));

        let too_short = vec![0_u8; MIN_OBJECT_BYTES - 1];
        assert!(
            damaged(open_checked(
                &keys(),
                &sealed.name,
                Class::Records,
                None,
                None,
                &too_short,
            ))
            .contains("cannot be an object")
        );
        let too_long = vec![0_u8; MAX_OBJECT_BYTES + 1];
        assert!(
            damaged(open_checked(
                &keys(),
                &sealed.name,
                Class::Records,
                None,
                None,
                &too_long,
            ))
            .contains("cannot be an object")
        );

        let retarget = |mutate: &dyn Fn(&mut Vec<u8>)| {
            let mut object = sealed.object.clone();
            mutate(&mut object);
            let mut reference = reference;
            reference.digest = Digest::of(&object);
            damaged(open(&keys(), &reference, &object))
        };
        assert!(retarget(&|o| o[0] = b'X').contains("magic"));
        assert!(retarget(&|o| o[4] = 3).contains("version"));
        assert!(
            retarget(&|o| o[HEADER_BYTES] ^= 1).contains("open"),
            "a flipped outer nonce fails AEAD before the post-decrypt nonce check"
        );

        let mut wrong_class_ref = reference;
        wrong_class_ref.class = Class::Originals;
        assert!(
            damaged(open(&keys(), &wrong_class_ref, &sealed.object)).contains("open"),
            "class is bound in AAD"
        );

        let mut other = reference;
        other.name = Name::from_bytes([9; 32]);
        assert!(
            damaged(open(&keys(), &other, &sealed.object)).contains("open"),
            "the name is in the AAD"
        );

        let bad_flag = forge(&keys(), &sealed.name, 0b10, Class::Records.byte(), b"hi").unwrap();
        assert!(
            damaged(open_checked(
                &keys(),
                &sealed.name,
                Class::Records,
                None,
                None,
                &bad_flag,
            ))
            .contains("unknown flag")
        );

        let mismatched_inner = build_padded_inner(
            0,
            Class::Originals.byte(),
            EncodingProfile::Raw.byte(),
            b"hi",
            MIN_INNER_BYTES,
        )
        .unwrap();
        let mismatched_obj = seal_raw_inner(
            &keys(),
            Class::Records.byte(),
            &sealed.name,
            &mismatched_inner,
        );
        assert!(
            damaged(open_checked(
                &keys(),
                &sealed.name,
                Class::Records,
                None,
                None,
                &mismatched_obj,
            ))
            .contains("class is not the one asked for")
        );

        let mut bad_len_inner = vec![0_u8; MIN_INNER_BYTES];
        bad_len_inner[1] = Class::Records.byte();
        bad_len_inner[2] = EncodingProfile::Zstd157L3.byte();
        bad_len_inner[3..INNER_HEADER_BYTES].copy_from_slice(&100_u32.to_be_bytes());
        let bad_len_obj =
            seal_raw_inner(&keys(), Class::Records.byte(), &sealed.name, &bad_len_inner);
        assert!(
            damaged(open_checked(
                &keys(),
                &sealed.name,
                Class::Records,
                None,
                None,
                &bad_len_obj,
            ))
            .contains("body length cannot fit")
        );

        let forged = forge(&keys(), &sealed.name, 0, Class::Records.byte(), b"not it").unwrap();
        let mut wrong = reference;
        wrong.digest = Digest::of(&forged);
        wrong.len = u32::try_from(forged.len()).unwrap();
        assert!(damaged(open(&keys(), &wrong, &forged)).contains("not the one named"));

        assert!(
            damaged(open(
                &BackupKeys::from_root(&[1; 32], &[42; 32]),
                &reference,
                &sealed.object
            ))
            .contains("open")
        );
    }

    #[test]
    fn non_canonical_padding_length_is_refused() {
        let plain = b"ten bytes!";
        let name = name_of(&keys(), Class::Records, plain);
        let non_canonical = build_padded_inner(
            0,
            Class::Records.byte(),
            EncodingProfile::Zstd157L3.byte(),
            plain,
            72,
        )
        .unwrap();
        let forged = seal_raw_inner(&keys(), Class::Records.byte(), &name, &non_canonical);
        let why = damaged(open_checked(
            &keys(),
            &name,
            Class::Records,
            Some(&Digest::of(&forged)),
            Some(u32::try_from(forged.len()).unwrap()),
            &forged,
        ));
        assert!(why.contains("padding length is not canonical"), "{why}");
    }

    #[test]
    fn non_zero_padding_byte_is_refused() {
        let plain = b"ten bytes!";
        let name = name_of(&keys(), Class::Records, plain);
        for dirty_index in [INNER_HEADER_BYTES + plain.len(), MIN_INNER_BYTES - 1] {
            let mut inner = build_padded_inner(
                0,
                Class::Records.byte(),
                EncodingProfile::Zstd157L3.byte(),
                plain,
                MIN_INNER_BYTES,
            )
            .unwrap();
            inner[dirty_index] = 1;
            let forged = seal_raw_inner(&keys(), Class::Records.byte(), &name, &inner);
            let why = damaged(open_checked(
                &keys(),
                &name,
                Class::Records,
                Some(&Digest::of(&forged)),
                Some(u32::try_from(forged.len()).unwrap()),
                &forged,
            ));
            assert!(why.contains("padding is not zero"), "{why}");
        }
    }

    #[test]
    fn compressed_media_classes_are_refused() {
        let plain = compressible(512);
        let compressed = zstd::bulk::compress(&plain, ZSTD_LEVEL).unwrap();
        assert!(compressed.len() < plain.len());
        for class in [Class::Thumbnails, Class::Originals] {
            let name = name_of(&keys(), class, &plain);
            let forged = forge(
                &keys(),
                &name,
                FLAG_ZSTD,
                KindTag::for_class(class).byte(),
                &compressed,
            )
            .unwrap();
            let why = damaged(open_checked(
                &keys(),
                &name,
                class,
                Some(&Digest::of(&forged)),
                Some(u32::try_from(forged.len()).unwrap()),
                &forged,
            ));
            assert!(why.contains("media classes are never compressed"), "{why}");
        }
    }

    #[test]
    fn nonce_depends_on_padded_inner_and_aad() {
        let k = keys();
        let name = name_of(&k, Class::Records, b"same name");
        let aad_records = aad_of(&k, KindTag::RecordsNode.byte(), &name);
        let aad_originals = aad_of(&k, KindTag::BlobChunk.byte(), &name);
        let inner_a = build_padded_inner(
            0,
            Class::Records.byte(),
            EncodingProfile::Zstd157L3.byte(),
            b"body A",
            MIN_INNER_BYTES,
        )
        .unwrap();
        let inner_b = build_padded_inner(
            0,
            Class::Records.byte(),
            EncodingProfile::Zstd157L3.byte(),
            b"body B",
            MIN_INNER_BYTES,
        )
        .unwrap();
        let inner_flagged = build_padded_inner(
            FLAG_ZSTD,
            Class::Records.byte(),
            EncodingProfile::Zstd157L3.byte(),
            b"body A",
            MIN_INNER_BYTES,
        )
        .unwrap();

        let n_a = nonce_of(&k, &aad_records, &inner_a);
        let n_b = nonce_of(&k, &aad_records, &inner_b);
        let n_flagged = nonce_of(&k, &aad_records, &inner_flagged);
        let n_other_class = nonce_of(&k, &aad_originals, &inner_a);
        assert_ne!(
            n_a, n_b,
            "different bodies under the same name never share a nonce"
        );
        assert_ne!(n_a, n_flagged, "different inner flags never share a nonce");
        assert_ne!(
            n_a, n_other_class,
            "different AAD classes never share a nonce"
        );
    }

    #[test]
    fn a_valid_aead_object_with_a_non_derived_nonce_is_refused() {
        let k = keys();
        let plain = b"valid plaintext";
        let name = name_of(&k, Class::Records, plain);
        let aad = aad_of(&k, KindTag::RecordsNode.byte(), &name);
        let padded_inner = build_padded_inner(
            0,
            Class::Records.byte(),
            EncodingProfile::Zstd157L3.byte(),
            plain,
            MIN_INNER_BYTES,
        )
        .unwrap();
        let mut wrong_nonce = nonce_of(&k, &aad, &padded_inner);
        wrong_nonce[0] ^= 1;

        let forged = encrypt_inner_with_nonce(&k, &aad, wrong_nonce, &padded_inner).unwrap();
        let why = damaged(open_checked(
            &k,
            &name,
            Class::Records,
            Some(&Digest::of(&forged)),
            Some(u32::try_from(forged.len()).unwrap()),
            &forged,
        ));
        assert!(why.contains("nonce"), "{why}");
    }

    #[test]
    fn encoding_profiles_isolate_names_and_support_byte_exact_repair() {
        let k = keys();
        let plain = compressible(2048);
        let raw = seal_with_profile(&k, Class::Records, EncodingProfile::Raw, &plain).unwrap();
        let zstd =
            seal_with_profile(&k, Class::Records, EncodingProfile::Zstd157L3, &plain).unwrap();
        assert_ne!(
            raw.name, zstd.name,
            "distinct encoding profiles must occupy disjoint object names"
        );
        assert_eq!(raw.flags, 0);
        assert_eq!(zstd.flags, FLAG_ZSTD);

        let raw_ref = raw.reference();
        let zstd_ref = zstd.reference();
        assert_eq!(open(&k, &raw_ref, &raw.object).unwrap(), plain);
        assert_eq!(open(&k, &zstd_ref, &zstd.object).unwrap(), plain);

        let repaired_raw = seal_with_profile(&k, raw_ref.class, raw_ref.profile, &plain).unwrap();
        let repaired_zstd =
            seal_with_profile(&k, zstd_ref.class, zstd_ref.profile, &plain).unwrap();
        assert_eq!(repaired_raw.object, raw.object);
        assert_eq!(repaired_raw.digest, raw_ref.digest);
        assert_eq!(repaired_zstd.object, zstd.object);
        assert_eq!(repaired_zstd.digest, zstd_ref.digest);
    }

    #[test]
    fn a_body_that_decompresses_past_a_chunk_is_refused() {
        let big = vec![0_u8; CHUNK_BYTES + 1000];
        let body = zstd::bulk::compress(&big, ZSTD_LEVEL).unwrap();
        let name = name_of(&keys(), Class::Records, &big);
        let object = forge(&keys(), &name, FLAG_ZSTD, Class::Records.byte(), &body).unwrap();
        let why = damaged(open_checked(
            &keys(),
            &name,
            Class::Records,
            None,
            None,
            &object,
        ));
        assert!(why.contains("decompress"), "{why}");
    }

    #[test]
    fn a_body_flagged_compressed_that_is_not_shorter_is_refused() {
        let plain = incompressible(64);
        let body = zstd::bulk::compress(&plain, ZSTD_LEVEL).unwrap();
        assert!(body.len() >= plain.len());
        let name = name_of(&keys(), Class::Records, &plain);
        let object = forge(&keys(), &name, FLAG_ZSTD, Class::Records.byte(), &body).unwrap();
        let why = damaged(open_checked(
            &keys(),
            &name,
            Class::Records,
            None,
            None,
            &object,
        ));
        assert!(why.contains("not shorter"), "{why}");
    }

    #[test]
    fn a_name_alone_opens_a_root() {
        let sealed = seal(&keys(), Class::Records, b"root").unwrap();
        assert_eq!(
            open_checked(
                &keys(),
                &sealed.name,
                Class::Records,
                None,
                None,
                &sealed.object
            )
            .unwrap(),
            b"root"
        );
    }
    #[test]
    fn blob_names_are_derived_from_hashes_and_shared_across_owners() {
        let k = keys();
        let plain = b"one attachment, document, and preview";
        let hash = PlaintextHash::of(plain);
        let thumbnail = seal(&k, Class::Thumbnails, plain).expect("seals");
        let original = seal_blob_chunk(&k, plain).expect("seals");
        assert_eq!(original.name, chunk_name(&k, &hash));
        assert_eq!(thumbnail.name, original.name);
        assert_eq!(thumbnail.object, original.object);
        assert_eq!(original.kind, KindTag::BlobChunk);
        assert_eq!(
            open_blob_chunk(&k, &hash, &original.object).expect("opens"),
            plain
        );
        assert!(open_blob_chunk(&k, &PlaintextHash::of(b"wrong"), &original.object).is_err());
        assert!(original.records_reference().is_err());
    }

    #[test]
    fn vault_identity_is_bound_even_when_root_keys_are_equal() {
        let first = BackupKeys::from_root(&[7; 32], &[1; 32]);
        let second = BackupKeys::from_root(&[7; 32], &[2; 32]);
        let a = seal_blob_chunk(&first, b"same bytes").expect("seals");
        let b = seal_blob_chunk(&second, b"same bytes").expect("seals");
        assert_eq!(a.name, b.name);
        assert_ne!(a.object, b.object);
        assert_ne!(a.digest, b.digest);
        assert!(open_blob_chunk(&second, &PlaintextHash::of(b"same bytes"), &a.object).is_err());
        let aad = aad_of(&first, KindTag::BlobChunk.byte(), &a.name);
        assert_eq!(aad.len(), 70);
        assert_eq!(&aad[..5], b"CSB5\x05");
        assert_eq!(&aad[5..37], first.vault_id());
        assert_eq!(aad[37], 2);
        assert_eq!(&aad[38..], a.name.as_bytes());
    }

    fn manifest() -> BlobManifest {
        BlobManifest {
            blob_hash: PlaintextHash::of(b"whole file"),
            total_size: CHUNK_BYTES as u64 + 17,
            chunk_hashes: vec![
                PlaintextHash::of(b"first chunk"),
                PlaintextHash::of(b"tail"),
            ],
        }
    }

    #[test]
    fn large_blob_manifest_is_small_strict_and_in_its_own_namespace() {
        let k = keys();
        let manifest = manifest();
        let encoded = manifest.encode().expect("encodes");
        assert_eq!(encoded.len(), 112);
        assert_eq!(&encoded[..4], b"CBM1");
        assert_eq!(BlobManifest::decode(&encoded).expect("decodes"), manifest);
        let object = seal_blob_manifest(&k, &manifest).expect("seals");
        assert_eq!(object.kind, KindTag::BlobManifest);
        assert_eq!(object.name, manifest_name(&k, &manifest.blob_hash));
        assert_ne!(object.name, chunk_name(&k, &manifest.blob_hash));
        assert_eq!(object.flags, 0);
        assert_eq!(object.profile, EncodingProfile::Raw);
        assert_eq!(
            open_blob_manifest(&k, &manifest.blob_hash, manifest.total_size, &object.object)
                .expect("opens"),
            manifest
        );
        assert!(
            open_blob_manifest(
                &k,
                &manifest.blob_hash,
                manifest.total_size + 1,
                &object.object
            )
            .is_err()
        );
        assert!(
            open_blob_manifest(
                &k,
                &PlaintextHash::of(b"different"),
                manifest.total_size,
                &object.object
            )
            .is_err()
        );
        assert!(open_blob_chunk(&k, &manifest.blob_hash, &object.object).is_err());
        let gib = BlobManifest {
            blob_hash: manifest.blob_hash,
            total_size: 1 << 30,
            chunk_hashes: vec![manifest.blob_hash; 256],
        };
        assert_eq!(gib.encode().expect("encodes").len(), 8_240);
    }

    #[test]
    fn malformed_manifest_lengths_sizes_counts_and_padding_are_refused() {
        let valid = manifest();
        let encoded = valid.encode().expect("encodes");
        for length in [0, 4, 47, 48, encoded.len() - 1] {
            assert!(BlobManifest::decode(&encoded[..length]).is_err());
        }
        let mut extra = encoded.clone();
        extra.push(0);
        assert!(BlobManifest::decode(&extra).is_err());
        for count in [0, 1, 3, u32::MAX] {
            let mut bad = encoded.clone();
            bad[44..48].copy_from_slice(&count.to_be_bytes());
            assert!(BlobManifest::decode(&bad).is_err());
        }
        for size in [0, CHUNK_BYTES as u64, 2 * CHUNK_BYTES as u64 + 1, u64::MAX] {
            let bad = BlobManifest {
                total_size: size,
                ..valid.clone()
            };
            assert!(bad.encode().is_err());
            let mut bad_bytes = encoded.clone();
            bad_bytes[36..44].copy_from_slice(&size.to_be_bytes());
            assert!(BlobManifest::decode(&bad_bytes).is_err());
        }
        let mut bad_magic = encoded;
        bad_magic[0] = b'X';
        assert!(BlobManifest::decode(&bad_magic).is_err());
        let too_many = BlobManifest {
            total_size: (MAX_MANIFEST_CHUNKS as u64 + 1) * CHUNK_BYTES as u64,
            chunk_hashes: vec![valid.blob_hash; MAX_MANIFEST_CHUNKS + 1],
            ..valid
        };
        assert!(too_many.encode().is_err());
    }

    #[test]
    fn records_references_do_not_contain_policy_class() {
        let k = keys();
        let object = seal_records(&k, b"SQLite range").expect("seals");
        let reference = object.records_reference().expect("records reference");
        assert_eq!(reference.encode().len(), 69);
        assert_eq!(
            RecordsRef::decode(&reference.encode()).expect("decodes"),
            reference
        );
        assert_eq!(
            open_records(&k, &reference, &object.object).expect("opens"),
            b"SQLite range"
        );
        let mut bad = reference.encode();
        bad[68] = 2;
        assert!(RecordsRef::decode(&bad).is_err());
        let mut bad = reference.encode();
        bad[64..68].copy_from_slice(&0_u32.to_be_bytes());
        assert!(RecordsRef::decode(&bad).is_err());
    }

    #[test]
    fn owned_blob_sealing_reuses_its_buffer_and_matches_every_borrowed_byte() {
        let k = keys();
        for len in [0, 1, 57, 58, 67, 72, 1_024, 65_536, CHUNK_BYTES] {
            let mut plain = Vec::with_capacity(MAX_OBJECT_BYTES);
            plain.extend_from_slice(&incompressible(len));
            let pointer = plain.as_ptr();
            let borrowed = seal_blob_chunk(&k, &plain).expect("borrowed seals");
            let owned = seal_blob_chunk_owned(&k, plain).expect("owned seals");
            assert_eq!(owned.object.as_ptr(), pointer, "allocation moved at {len}");
            assert_eq!(owned, borrowed, "framing moved at {len}");
            assert_eq!(
                open_blob_chunk(&k, &PlaintextHash::of(&incompressible(len)), &owned.object)
                    .expect("opens")
                    .len(),
                len
            );
        }
        assert!(seal_blob_chunk_owned(&k, vec![0; CHUNK_BYTES + 1]).is_err());
        assert!(matches!(
            seal_blob_chunk_owned(&k, vec![1; CHUNK_BYTES]),
            Err(SealedError::InsufficientCapacity { .. })
        ));
    }

    #[test]
    fn records_encoding_requires_the_pinned_compression_decision() {
        let plain = compressible(8_192);
        let name = name_of(&keys(), Class::Records, &plain);
        let forged =
            forge(&keys(), &name, 0, KindTag::RecordsNode.byte(), &plain).expect("authentic frame");
        assert!(
            damaged(open_checked(
                &keys(),
                &name,
                Class::Records,
                None,
                None,
                &forged
            ))
            .contains("not canonical")
        );
    }
    #[test]
    fn owned_manifest_opening_preserves_strict_checks_and_reuses_ciphertext() {
        let k = keys();
        let manifest = manifest();
        let sealed = seal_blob_manifest(&k, &manifest).expect("seals");
        let expected =
            open_blob_manifest(&k, &manifest.blob_hash, manifest.total_size, &sealed.object)
                .expect("borrowed opens");
        let object = sealed.object.clone();
        let pointer = object.as_ptr();
        let body = open_kind_owned(
            &k,
            &sealed.name,
            KindTag::BlobManifest,
            Some(EncodingProfile::Raw),
            object,
        )
        .expect("owned body");
        assert_eq!(body.as_ptr(), pointer);
        assert_eq!(BlobManifest::decode(&body).expect("manifest"), expected);
        assert_eq!(
            open_blob_manifest_owned(
                &k,
                &manifest.blob_hash,
                manifest.total_size,
                sealed.object.clone()
            )
            .expect("owned opens"),
            manifest
        );
        let mut broken = sealed.object.clone();
        *broken.last_mut().expect("tag") ^= 1;
        assert!(
            open_blob_manifest_owned(&k, &manifest.blob_hash, manifest.total_size, broken).is_err()
        );
        assert!(
            open_blob_manifest_owned(
                &k,
                &manifest.blob_hash,
                manifest.total_size + 1,
                sealed.object.clone()
            )
            .is_err()
        );
        assert!(
            open_blob_manifest_owned(
                &BackupKeys::from_root(&[7; 32], &[99; 32]),
                &manifest.blob_hash,
                manifest.total_size,
                sealed.object
            )
            .is_err()
        );
    }

    #[test]
    fn owned_chunk_opening_reuses_ciphertext_and_checks_its_expected_identity() {
        let k = keys();
        for len in [0, 1, 1_024, 65_536, CHUNK_BYTES] {
            let plain = incompressible(len);
            let hash = PlaintextHash::of(&plain);
            let sealed = seal_blob_chunk(&k, &plain).expect("seals");
            let object = sealed.object.clone();
            let pointer = object.as_ptr();
            let opened = open_blob_chunk_owned(&k, &hash, object).expect("owned opens");
            assert_eq!(opened.as_ptr(), pointer);
            assert_eq!(opened, plain);
            assert_eq!(
                open_blob_chunk(&k, &hash, &sealed.object).expect("borrowed opens"),
                opened
            );
            assert!(
                open_blob_chunk_owned(
                    &k,
                    &PlaintextHash::of(b"another chunk"),
                    sealed.object.clone()
                )
                .is_err()
            );
            assert!(
                open_blob_chunk_owned(
                    &BackupKeys::from_root(&[7; 32], &[99; 32]),
                    &hash,
                    sealed.object.clone()
                )
                .is_err()
            );
            let mut broken = sealed.object;
            *broken.last_mut().expect("tag") ^= 1;
            assert!(open_blob_chunk_owned(&k, &hash, broken).is_err());
        }
    }

    #[test]
    fn owned_manifest_sealing_matches_borrowed_bytes_through_the_format_limit() {
        let k = keys();
        for count in [2, 3, 256, MAX_MANIFEST_CHUNKS] {
            let manifest = BlobManifest {
                blob_hash: PlaintextHash::of(b"whole large file"),
                total_size: count as u64 * CHUNK_BYTES as u64 - 17,
                chunk_hashes: vec![PlaintextHash::of(b"repeated chunk"); count],
            };
            let borrowed = seal_blob_manifest(&k, &manifest).expect("borrowed seals");
            let hash = manifest.blob_hash;
            let size = manifest.total_size;
            let owned = seal_blob_manifest_owned(&k, manifest).expect("owned seals");
            assert_eq!(owned, borrowed, "{count} chunks");
            assert_eq!(
                open_blob_manifest_owned(&k, &hash, size, owned.object)
                    .expect("strictly opens")
                    .chunk_hashes
                    .len(),
                count
            );
        }
        let mut invalid = manifest();
        invalid.total_size = 0;
        assert!(seal_blob_manifest_owned(&k, invalid).is_err());
    }

    #[test]
    fn named_records_opening_bounds_raw_and_compressed_plaintext() {
        let k = keys();
        let bound = 128 * 1024;
        for plain in [incompressible(bound), compressible(bound)] {
            let object = seal_records(&k, &plain).expect("node seals");
            let reference = object.records_reference().expect("typed reference");
            assert_eq!(
                open_records_named_owned(&k, &object.name, object.object.clone(), bound)
                    .expect("bounded node opens"),
                plain
            );
            assert_eq!(
                open_records_owned_bounded(&k, &reference, object.object.clone(), bound)
                    .expect("bounded typed node opens"),
                plain
            );
            let mut wrong = reference;
            wrong.len -= 1;
            assert!(open_records_owned_bounded(&k, &wrong, object.object.clone(), bound).is_err());
            let mut wrong = reference;
            wrong.digest = Digest::of(b"another object");
            assert!(open_records_owned_bounded(&k, &wrong, object.object.clone(), bound).is_err());
            assert!(
                open_records_named_owned(&k, &object.name, object.object.clone(), bound - 1)
                    .is_err()
            );
            assert!(
                open_records_named_owned(
                    &BackupKeys::from_root(&[7; 32], &[99; 32]),
                    &object.name,
                    object.object,
                    bound,
                )
                .is_err()
            );
        }
        let plain = compressible(CHUNK_BYTES);
        let compressed = seal_records(&k, &plain).expect("large range seals");
        assert!(compressed.object.len() < bound);
        assert!(open_records_named_owned(&k, &compressed.name, compressed.object, bound).is_err());
        let raw = seal_with_profile(&k, Class::Records, EncodingProfile::Raw, &plain)
            .expect("raw range seals");
        assert!(open_records_named_owned(&k, &raw.name, raw.object, bound).is_err());
    }

    #[test]
    fn reader_dispatches_supported_sealed_version_and_refuses_others() {
        assert!(is_supported_version(VERSION));
        assert!(!is_supported_version(VERSION - 1));
        assert!(!is_supported_version(VERSION + 1));

        let k = keys();
        let sealed = seal_records(&k, b"versioned payload").expect("seals");
        let reference = sealed.records_reference().expect("reference");
        assert_eq!(
            open_records(&k, &reference, &sealed.object).expect("reads current version"),
            b"versioned payload"
        );

        for bad_version in [VERSION - 1, VERSION + 1] {
            let mut bad = sealed.object.clone();
            bad[4] = bad_version;
            assert!(open_records(&k, &reference, &bad).is_err());
        }
    }
}
