//! THE MODEL MANIFEST AGAINST THE RUNTIME.
//!
//! Ensures every pinned bundle in `crates/assist/model.json` matches the runtime `PROTOCOL_HASH`,
//! uses commit-pinned Hugging Face URLs, carries valid SHA-256 digests, and has all special tokens
//! broken by `escape::vault_text`.

use centraid_assist::bundle::{self, AdapterLineage, AssetPin, BundleSpec};
use centraid_assist::escape::vault_text;

fn bundles() -> Vec<(&'static str, BundleSpec)> {
    let manifest = bundle::manifest();
    let mut out = vec![("current", manifest.current.clone())];
    for compat in &manifest.compatible {
        out.push(("compatible", compat.clone()));
    }
    out
}

#[test]
fn every_pinned_bundle_matches_the_runtime_protocol() {
    for (which, spec) in bundles() {
        let problems = bundle::problems(&spec);
        assert!(problems.is_empty(), "{which}: {problems:#?}");
    }
}

#[test]
fn a_drifted_bundle_or_adapter_is_refused() {
    let mut drifted = bundle::manifest().current.clone();
    drifted.protocol_hash = "0".repeat(64);
    assert!(
        bundle::problems(&drifted)
            .iter()
            .any(|p| p.contains("protocol_hash"))
    );

    let mut unpinned = bundle::manifest().current.clone();
    unpinned.base.url = format!(
        "https://huggingface.co/acme/x/resolve/main/{}",
        unpinned.base.file_name
    );
    assert!(
        bundle::problems(&unpinned)
            .iter()
            .any(|p| p.contains("pinned to a commit"))
    );

    let base = &bundle::manifest().current;
    let good_adapter = AdapterLineage {
        asset: AssetPin {
            url: format!(
                "https://huggingface.co/acme/a/resolve/{}/centraid-meta-lora.gguf",
                "d".repeat(40)
            ),
            file_name: "centraid-meta-lora.gguf".to_owned(),
            sha256: "e".repeat(64),
            bytes: 16_777_216,
            special_tokens: Vec::new(),
            special_tokens_source: None,
        },
        dataset_tag: "assist-data@v0".to_owned(),
        dataset_sha256: "a".repeat(64),
        heldout_tag: "assist-heldout@v0".to_owned(),
        trained_catalog_hash: centraid_assist::manifest::compiled_manifest()
            .catalog_hash
            .clone(),
        protocol_hash: centraid_assist::manifest::PROTOCOL_HASH.to_owned(),
        base_sha256: base.base.sha256.clone(),
        git_commit: "b".repeat(40),
        seed: 42,
        eval: Some(bundle::AdapterEval {
            id_em: 1.0,
            unseen_em: 0.9,
            schema_mutation_em: 0.85,
        }),
    };
    assert!(bundle::adapter_problems(base, &good_adapter).is_empty());

    let mut wrong_base = good_adapter.clone();
    wrong_base.base_sha256 = "0".repeat(64);
    assert!(
        bundle::adapter_problems(base, &wrong_base)
            .iter()
            .any(|p| p.contains("trained on base"))
    );

    let mut wrong_proto = good_adapter;
    wrong_proto.protocol_hash = "0".repeat(64);
    assert!(
        bundle::adapter_problems(base, &wrong_proto)
            .iter()
            .any(|p| p.contains("protocol_hash"))
    );
}

#[test]
fn the_escape_breaks_every_special_token_of_every_pinned_bundle() {
    for (which, spec) in bundles() {
        assert!(
            !spec.base.special_tokens.is_empty(),
            "{which} names no special token"
        );
        for token in &spec.base.special_tokens {
            let clean = vault_text(&format!("a {token} b"));
            assert!(
                !clean.contains(token.as_str()),
                "{which}: {token:?} survives"
            );
        }
    }
}

#[test]
fn a_release_ships_no_declared_token_list() {
    if std::env::var("CENTRAID_RELEASE_RECORD").as_deref() != Ok("1") {
        return;
    }
    let manifest = bundle::manifest();
    assert_eq!(
        manifest.current.base.special_tokens_source.as_deref(),
        Some("file"),
        "the shipping model's special tokens were declared, not read from its file: run `cargo xtask model-pin`"
    );
}
