use centraid_media::sealed::{
    self, BackupKeys, BlobManifest, Class, EncodingProfile, PlaintextHash, REF_BYTES, Ref,
};
use serde_json::{Value, json};

fn root() -> [u8; 32] {
    std::array::from_fn(|index| u8::try_from(index).expect("under 32"))
}

fn keys() -> BackupKeys {
    BackupKeys::from_root(&root(), &[42; 32])
}

fn path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/crypto/sealed5-vectors.json")
}

fn samples() -> Vec<(&'static str, Class, Vec<u8>)> {
    vec![
        ("an empty chunk", Class::Records, Vec::new()),
        (
            "an original's bytes, not compressed",
            Class::Originals,
            b"\xff\xd8\xff\xe0 a photograph's first bytes".to_vec(),
        ),
        (
            "a database range, compressed",
            Class::Records,
            b"SQLite format 3\0 page after page of core_party rows. ".repeat(40),
        ),
        (
            "a compressible thumbnail, never compressed",
            Class::Thumbnails,
            b"thumbnail thumbnail thumbnail thumbnail thumbnail".to_vec(),
        ),
        (
            "padme bucket 80, 67-byte original (74-byte inner)",
            Class::Originals,
            vec![0xa1; 67],
        ),
        (
            "padme bucket 80, 72-byte original (79-byte inner)",
            Class::Originals,
            vec![0xb2; 72],
        ),
    ]
}

fn generate() -> Value {
    let keys = keys();
    let cases: Vec<Value> = samples()
        .into_iter()
        .map(|(what, class, plain)| {
            let sealed = sealed::seal(&keys, class, &plain).expect("seals");
            let padded_len = sealed.object.len() - sealed::OUTER_HEADER_BYTES - sealed::TAG_BYTES;
            json!({
                "input": what,
                "class": class.byte(),
                "kind": sealed.kind.byte(),
                "profile": sealed.profile.byte(),
                "plaintextHex": hex::encode(&plain),
                "name": sealed.name.to_hex(),
                "flags": sealed.flags,
                "paddedLen": padded_len,
                "objectLen": sealed.object.len(),
                "nonce": hex::encode(&sealed.object[5..29]),
                "objectHex": hex::encode(&sealed.object),
                "digest": sealed.digest.to_hex(),
                "ref": hex::encode(sealed.reference().encode()),
            })
        })
        .collect();
    let manifest = BlobManifest {
        blob_hash: PlaintextHash::of(b"the whole blob"),
        total_size: sealed::CHUNK_BYTES as u64 + 123,
        chunk_hashes: vec![
            PlaintextHash::of(b"first chunk"),
            PlaintextHash::of(b"last chunk"),
        ],
    };
    let object = sealed::seal_blob_manifest(&keys, &manifest).expect("seals");
    json!({
        "format": sealed::FORMAT_NAME,
        "root": hex::encode(root()),
        "kBackup": hex::encode(keys.k_backup()),
        "kName": hex::encode(keys.k_name()),
        "kObj": hex::encode(keys.k_obj()),
        "kNonce": hex::encode(keys.k_nonce()),
        "vaultId": hex::encode(keys.vault_id()),
        "manifest": {
            "blobHash": manifest.blob_hash.to_hex(),
            "totalSize": manifest.total_size,
            "plaintextHex": hex::encode(manifest.encode().expect("encodes")),
            "name": object.name.to_hex(),
            "kind": object.kind.byte(),
            "nonce": hex::encode(&object.object[5..29]),
            "objectHex": hex::encode(&object.object),
            "digest": object.digest.to_hex(),
        },
        "cases": cases,
    })
}

#[test]
fn the_committed_vectors_are_what_this_build_derives_and_open() {
    let now = generate();
    if std::env::var_os("CENTRAID_UPDATE_FIXTURES").is_some() {
        std::fs::write(
            path(),
            serde_json::to_string_pretty(&now).expect("json") + "\n",
        )
        .expect("write");
    }
    let committed: Value =
        serde_json::from_str(&std::fs::read_to_string(path()).expect("read")).expect("parses");
    assert_eq!(committed, now, "the sealed format moved");

    for case in committed["cases"].as_array().expect("cases") {
        let object = hex::decode(case["objectHex"].as_str().expect("hex")).expect("hex");
        let plain = hex::decode(case["plaintextHex"].as_str().expect("hex")).expect("hex");
        let ref_bytes = hex::decode(case["ref"].as_str().expect("ref")).expect("hex");
        assert_eq!(ref_bytes.len(), REF_BYTES);
        let reference = Ref::decode(&ref_bytes).expect("ref");
        assert_eq!(
            u64::from(reference.profile.byte()),
            case["profile"].as_u64().expect("profile")
        );
        assert_eq!(
            sealed::open(&keys(), &reference, &object).expect("opens"),
            plain
        );
    }
    let case = &committed["manifest"];
    let hash = PlaintextHash::from_hex(case["blobHash"].as_str().expect("hash")).expect("hash");
    let size = case["totalSize"].as_u64().expect("size");
    let bytes = hex::decode(case["objectHex"].as_str().expect("object")).expect("hex");
    let manifest = sealed::open_blob_manifest(&keys(), &hash, size, &bytes).expect("opens");
    assert_eq!(
        hex::encode(manifest.encode().expect("encodes")),
        case["plaintextHex"].as_str().expect("plaintext")
    );
}

#[test]
fn both_compressed_and_plain_objects_are_among_the_vectors_and_media_stays_plain() {
    let generated = generate();
    let cases = generated["cases"].as_array().expect("cases");
    let flags: Vec<u64> = cases
        .iter()
        .map(|case| case["flags"].as_u64().expect("flags"))
        .collect();
    assert!(flags.contains(&0));
    assert!(flags.contains(&u64::from(sealed::FLAG_ZSTD)));

    for case in cases {
        let class = case["class"].as_u64().expect("class");
        let case_flags = case["flags"].as_u64().expect("flags");
        if class != u64::from(Class::Records.byte()) {
            assert_eq!(case_flags, 0, "media vector compressed");
        }
    }

    let thumb_bytes = b"thumbnail thumbnail thumbnail thumbnail thumbnail";
    let as_records = sealed::seal(&keys(), Class::Records, thumb_bytes).expect("seals");
    let as_thumb = sealed::seal(&keys(), Class::Thumbnails, thumb_bytes).expect("seals");
    assert_eq!(as_records.flags, sealed::FLAG_ZSTD);
    assert_eq!(as_thumb.flags, 0);
}

#[test]
fn nearby_sizes_share_a_padme_bucket() {
    let generated = generate();
    let cases = generated["cases"].as_array().expect("cases");
    let bucket_cases: Vec<&Value> = cases
        .iter()
        .filter(|case| {
            case["input"]
                .as_str()
                .expect("input")
                .starts_with("padme bucket 80")
        })
        .collect();
    assert_eq!(bucket_cases.len(), 2);
    let len_a = bucket_cases[0]["objectLen"].as_u64().expect("objectLen");
    let len_b = bucket_cases[1]["objectLen"].as_u64().expect("objectLen");
    assert_eq!(bucket_cases[0]["paddedLen"].as_u64(), Some(80));
    assert_eq!(bucket_cases[1]["paddedLen"].as_u64(), Some(80));
    assert_eq!(len_a, len_b, "74B and 79B inner frames share a bucket");
    assert_eq!(len_a, 125);
    assert_ne!(bucket_cases[0]["name"], bucket_cases[1]["name"]);
    assert_ne!(bucket_cases[0]["digest"], bucket_cases[1]["digest"]);
}

#[test]
fn zstd157l3_and_raw_objects_repair_byte_for_byte_from_ref_profile() {
    let keys = keys();
    let compressible = b"SQLite format 3\0 page after page of core_party rows. ".repeat(40);
    let media_bytes = b"\xff\xd8\xff\xe0 a photograph's first bytes".to_vec();

    let zstd_obj = sealed::seal_with_profile(
        &keys,
        Class::Records,
        EncodingProfile::Zstd157L3,
        &compressible,
    )
    .expect("seals zstd");
    let raw_records_obj =
        sealed::seal_with_profile(&keys, Class::Records, EncodingProfile::Raw, &compressible)
            .expect("seals raw records");
    let raw_media_obj =
        sealed::seal_with_profile(&keys, Class::Originals, EncodingProfile::Raw, &media_bytes)
            .expect("seals raw original");

    assert_eq!(zstd_obj.profile, EncodingProfile::Zstd157L3);
    assert_eq!(zstd_obj.flags, sealed::FLAG_ZSTD);
    assert_eq!(raw_records_obj.profile, EncodingProfile::Raw);
    assert_eq!(raw_records_obj.flags, 0);
    assert_ne!(zstd_obj.name, raw_records_obj.name);
    assert_ne!(zstd_obj.digest, raw_records_obj.digest);
    assert!(
        sealed::seal_with_profile(
            &keys,
            Class::Originals,
            EncodingProfile::Zstd157L3,
            &media_bytes
        )
        .is_err(),
        "media classes refuse zstd encoding profiles"
    );

    for (original, plain) in [
        (&zstd_obj, compressible.as_slice()),
        (&raw_records_obj, compressible.as_slice()),
        (&raw_media_obj, media_bytes.as_slice()),
    ] {
        let encoded_ref = original.reference().encode();
        assert_eq!(encoded_ref.len(), REF_BYTES);
        let decoded_ref = Ref::decode(&encoded_ref).expect("decodes 70-byte ref");
        let repaired =
            sealed::seal_with_profile(&keys, decoded_ref.class, decoded_ref.profile, plain)
                .expect("repairs from ref profile");
        assert_eq!(repaired.object, original.object);
        assert_eq!(repaired.name, decoded_ref.name);
        assert_eq!(repaired.digest, decoded_ref.digest);
        assert_eq!(repaired.reference(), decoded_ref);
        assert_eq!(
            sealed::open(&keys, &decoded_ref, &repaired.object).expect("opens repaired"),
            plain
        );
    }
}
