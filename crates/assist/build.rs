use std::env;
use std::fs;
use std::path::PathBuf;

// The exact same rendered schema is hashed at build time and for runtime schema mutations.
mod catalogue_build;
mod hashes {
    pub const CATALOG_JSON: &[u8] = b"";
    pub const PROTOCOL_HASH: &str = "";
    pub const CATALOG_HASH: &str = "";
}
#[allow(dead_code)]
#[path = "src/manifest.rs"]
mod manifest;

// Invariant v0 meta-protocol descriptor: strictly decoupled from CATALOG_HASH.
const PROTOCOL_SPEC: &str = "centraid-assist/v0|ir:act,query,guide,chat|handles:@d,@m,@n,@p,@em,@e,@?,@s,@p0,@u0,@reply1,@d_focus,$1,$2|escape:zwsp-after-first-char/v2-doubled-own";

fn main() {
    let protocol_hash = blake3::hash(PROTOCOL_SPEC.as_bytes()).to_hex().to_string();

    let mut catalog = catalogue_build::from_domain();
    let catalog_hash = catalog.compute_catalog_hash();

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    catalog.catalog_hash.clone_from(&catalog_hash);
    catalog.protocol_hash.clone_from(&protocol_hash);
    fs::write(
        out_dir.join("assist_catalog.json"),
        serde_json::to_vec(&catalog).expect("encode generated catalog"),
    )
    .expect("write generated catalog");
    let generated = format!(
        "pub const PROTOCOL_HASH: &str = {protocol_hash:?};\n\
         pub const CATALOG_HASH: &str = {catalog_hash:?};\n\
         pub const CATALOG_JSON: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/assist_catalog.json\"));\n"
    );
    fs::write(out_dir.join("assist_hashes.rs"), generated).expect("write assist_hashes.rs");
}
