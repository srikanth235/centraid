use std::env;
use std::fs;
use std::path::PathBuf;

// Invariant v0 meta-protocol descriptor: strictly decoupled from CATALOG_HASH.
const PROTOCOL_SPEC: &str = "centraid-assist/v0|ir:act,query,guide,chat|handles:@d,@m,@n,@p,@em,@e,@?,@s,@p0,@u0,@reply1,@d_focus,$1,$2|escape:zwsp-after-first-char/v2-doubled-own";

fn main() {
    let protocol_hash = blake3::hash(PROTOCOL_SPEC.as_bytes()).to_hex().to_string();

    let mut catalog = blake3::Hasher::new();
    for action in centraid_domain::ACTIONS {
        catalog.update(action.kind.as_bytes());
        catalog.update(b":");
        catalog.update(action.verb.as_bytes());
        catalog.update(b":");
        if let Some(q) = action.qualifier {
            catalog.update(q.as_bytes());
        }
        catalog.update(b":");
        catalog.update(action.command.as_bytes());
        for field in action.input {
            catalog.update(b"|");
            catalog.update(field.name.as_bytes());
            catalog.update(if field.required { b":req" } else { b":opt" });
            if field.minted {
                catalog.update(b":mint");
            }
        }
        catalog.update(b"\n");
    }
    for kind in centraid_domain::chat::KINDS {
        if kind.id == "locker_item" {
            continue;
        }
        catalog.update(kind.app.as_bytes());
        catalog.update(b":");
        catalog.update(kind.id.as_bytes());
        for field in kind.fields {
            catalog.update(b"|");
            catalog.update(field.name.as_bytes());
            catalog.update(b":");
            catalog.update(field.kind.as_bytes());
        }
        catalog.update(b"\n");
    }
    for (kind, field, cues) in centraid_domain::chat::ENUM_CUES {
        catalog.update(b"cue:");
        catalog.update(kind.as_bytes());
        catalog.update(b".");
        catalog.update(field.as_bytes());
        for cue in *cues {
            catalog.update(b"|");
            catalog.update(cue.value.as_bytes());
            for word in cue.cues {
                catalog.update(b",");
                catalog.update(word.as_bytes());
            }
        }
        catalog.update(b"\n");
    }
    for (kind, siblings) in centraid_domain::chat::STRUCTURAL_SIBLINGS {
        catalog.update(b"sib:");
        catalog.update(kind.as_bytes());
        for sib in *siblings {
            catalog.update(b"|");
            catalog.update(sib.as_bytes());
        }
        catalog.update(b"\n");
    }
    let catalog_hash = catalog.finalize().to_hex().to_string();

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let generated = format!(
        "pub const PROTOCOL_HASH: &str = {protocol_hash:?};\n\
         pub const CATALOG_HASH: &str = {catalog_hash:?};\n"
    );
    fs::write(out_dir.join("assist_hashes.rs"), generated).expect("write assist_hashes.rs");
}
