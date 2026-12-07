use std::path::{Path, PathBuf};

use serde_json::{Value, json};

fn fixture_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/crypto/blake3-vectors.json")
}

const KEY: [u8; 32] = [
    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f,
    0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f,
];

const VAULT_ID: &str = "00000000-0000-7000-8000-000000000456";

fn generated() -> Value {
    let derived: Vec<Value> = [
        (format!("centraid-backup:data:{VAULT_ID}"), 32_usize),
        (format!("centraid-backup:dedup:{VAULT_ID}"), 32),
        (
            "centraid-backup:wal-nonce:vault:0123456789abcdef0123456789abcdef:7:32:67:1721280000456"
                .to_owned(),
            12,
        ),
    ]
    .into_iter()
    .map(|(context, length)| {
        let mut out = vec![0_u8; length];
        blake3::Hasher::new_derive_key(&context)
            .update(&KEY)
            .finalize_xof()
            .fill(&mut out);
        json!({ "context": context, "length": length, "outHex": hex::encode(&out) })
    })
    .collect();

    let keyed: Vec<Value> = [
        (
            "chunkId",
            b"the same bytes in two vaults are two addresses".to_vec(),
        ),
        ("empty", Vec::new()),
        ("pastOneChunk", vec![0x5a; 1025]),
    ]
    .into_iter()
    .map(|(name, message)| {
        json!({
            "name": name,
            "messageLen": message.len(),
            "tagHex": hex::encode(blake3::keyed_hash(&KEY, &message).as_bytes()),
        })
    })
    .collect();

    json!({
        "schema": "centraid-blake3-vectors/1",
        "why": "The keyed MAC and the KDF are format decisions (#1025 S4, D-1025-S4-2/-3). A round trip cannot see a changed derivation; these bytes can.",
        "keyHex": hex::encode(KEY),
        "deriveKey": derived,
        "keyedHash": keyed,
    })
}

#[test]
fn the_committed_vectors_are_what_this_build_computes() {
    let path = fixture_path();
    let expected = generated();

    if std::env::var_os("CENTRAID_UPDATE_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("create contracts/crypto");
        std::fs::write(
            &path,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&expected).expect("serialise")
            ),
        )
        .expect("write the vectors");
        eprintln!("regenerated {} — run `bun run format`", path.display());
    }

    let committed: Value = serde_json::from_str(
        &std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{} is unreadable: {error}", path.display())),
    )
    .expect("the vectors are JSON");

    assert_eq!(
        committed, expected,
        "contracts/crypto/blake3-vectors.json is not what this build computes. \
         A keyed MAC or a derived key MOVED, which re-keys every vault that ever \
         opened — regenerate with CENTRAID_UPDATE_FIXTURES=1 only when that is \
         what you meant."
    );
}

#[test]
fn one_key_and_two_contexts_are_two_independent_keys() {
    let data = blake3::derive_key(&format!("centraid-backup:data:{VAULT_ID}"), &KEY);
    let dedup = blake3::derive_key(&format!("centraid-backup:dedup:{VAULT_ID}"), &KEY);
    assert_ne!(data, dedup);
    assert_ne!(
        data,
        blake3::derive_key("centraid-backup:data:another-vault", &KEY)
    );
}
