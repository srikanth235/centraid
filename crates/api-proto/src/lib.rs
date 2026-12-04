#![forbid(unsafe_code)]
pub mod core_v1 {
    include!(concat!(env!("OUT_DIR"), "/centraid.core.v1.rs"));
}
