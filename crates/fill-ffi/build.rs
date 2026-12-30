fn main() {
    println!("cargo:rerun-if-changed=src/lib.rs");
    println!("cargo:rerun-if-changed=cbindgen.toml");
    println!("cargo:rerun-if-env-changed=CENTRAID_WRITE_HEADER");
    if std::env::var("CENTRAID_WRITE_HEADER").as_deref() != Ok("1") {
        return;
    }
    let root = std::path::PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets the manifest directory"),
    );
    match cbindgen::generate(&root) {
        Ok(bindings) => {
            bindings.write_to_file(root.join("include/centraid_fill.h"));
        }
        Err(error) => println!("cargo:warning=cbindgen did not run: {error}"),
    }
}
