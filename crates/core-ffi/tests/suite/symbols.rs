use std::path::Path;
#[cfg(unix)]
use std::process::Command;

/// The five names, in the order `CONTRACT.md` lists them.
const EXPECTED: [&str; 5] = [
    "centraid_call",
    "centraid_close",
    "centraid_free",
    "centraid_next_event",
    "centraid_open",
];

#[cfg(unix)]
#[test]
fn exactly_five_symbols_are_exported() {
    let library = super::cdylib();
    // `nm`'S FLAGS ARE NOT PORTABLE, AND MACH-O HAS NO `-D` (#1020).
    //
    // `-D` asks for an ELF dynamic symbol table. A Mach-O dylib has none, so
    // Apple's `nm` exits non-zero with "File format has no dynamic symbol
    // table" and this test could only ever pass on Linux — which is where it
    // had only ever run. A Mach-O's exported symbols ARE its global defined
    // symbols, which is what `-g -U` asks for.
    let dynamic_flags: &[&str] = if cfg!(target_os = "macos") {
        &["-g", "-U", "--defined-only", "--format=posix"]
    } else {
        &["-D", "--defined-only", "--format=posix"]
    };
    let output = Command::new("nm")
        .args(dynamic_flags)
        .arg(&library)
        .output()
        .expect("nm must inspect the built exports");
    assert!(
        output.status.success(),
        "nm failed on {}: {}",
        library.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let listing = String::from_utf8_lossy(&output.stdout);
    let mut exported: Vec<String> = listing
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let name = fields.next()?;
            // Mach-O prefixes every C symbol with an underscore; ELF does not.
            let name = name.strip_prefix('_').unwrap_or(name);
            let kind = fields.next()?;
            // `T` is a defined function in the text section. A `B`, `D` or `R`
            // named `centraid_*` would be a data export, which this ABI has
            // none of and must not grow one by accident.
            (kind == "T" && name.starts_with("centraid_")).then(|| name.to_owned())
        })
        .collect();
    exported.sort();
    exported.dedup();
    assert_eq!(
        exported,
        EXPECTED,
        "the ABI is open/call/next_event/free/close and nothing else (#1020). \
         {} exports {} `centraid_*` text symbol(s)",
        library.display(),
        exported.len()
    );
}

/// The names a shell writes in its `dlsym`, `@_silgen_name` or JNA interface
/// are the names in the artifact.
///
/// Loading the library and resolving each symbol is the only test that proves
/// this: a Rust `extern "C"` call in the same crate resolves through the `rlib`
/// and would pass even if `#[unsafe(no_mangle)]` were missing.
#[test]
fn the_exported_names_are_what_a_shell_links() {
    let library = super::cdylib();
    // SAFETY: only this build's own library runs initializers.
    let loaded = unsafe { libloading::Library::new(&library) }
        .unwrap_or_else(|error| panic!("cannot load {}: {error}", library.display()));
    for name in EXPECTED {
        // SAFETY: the symbol's real signature is not used — only its address —
        // so the declared type is irrelevant to soundness here.
        let found: Result<libloading::Symbol<'_, unsafe extern "C" fn()>, _> =
            unsafe { loaded.get(name.as_bytes()) };
        assert!(
            found.is_ok(),
            "`{name}` is in CONTRACT.md and not in {}",
            library.display()
        );
    }

    // And a symbol that is NOT in the contract is not there either, so the
    // count above cannot be met by a rename.
    // SAFETY: as above.
    let absent: Result<libloading::Symbol<'_, unsafe extern "C" fn()>, _> =
        unsafe { loaded.get(b"centraid_invoke") };
    assert!(
        absent.is_err(),
        "`centraid_invoke` is exported and is not one of the five"
    );
}

/// The header is committed and regenerating it is a no-op.
///
/// The header is the one artifact a shell author reads, and a stale one is a
/// shell that compiles against a signature the library does not have.
#[test]
fn the_committed_header_is_what_cbindgen_generates() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let committed = manifest.join("include/centraid.h");
    let text = std::fs::read_to_string(&committed)
        .unwrap_or_else(|error| panic!("{} is committed: {error}", committed.display()));

    // Every one of the five is declared, with its `Handle` opaquely.
    for name in EXPECTED {
        assert!(
            text.contains(name),
            "`{name}` is not declared in the committed header"
        );
    }
    assert!(
        text.contains("CENTRAID_H"),
        "the header has no include guard"
    );

    // THE OPAQUE HANDLE IS DECLARED, NOT MERELY REFERENCED (#1020).
    //
    // Four of the five signatures take a `Handle *`, and `Handle` is
    // `centraid_core`'s, which `parse_deps = false` keeps cbindgen from
    // reading. Before this assertion the header USED the name and declared
    // nothing, so every consumer that actually compiles it — `cinterop` on the
    // first real iOS build — failed with "unknown type name 'Handle'" while
    // this test stayed green on the five names above.
    assert!(
        text.contains("typedef struct Handle Handle;"),
        "the header references `Handle` but never declares it opaquely; \
         `cbindgen.toml`'s `after_includes` is what emits the typedef"
    );

    let generated = cbindgen_output(manifest);
    assert_eq!(
        normalise(&generated),
        normalise(&text),
        "the committed header is stale. Regenerate it:\n  \
         CENTRAID_WRITE_HEADER=1 cargo build -p centraid-core-ffi"
    );
}

fn cbindgen_output(manifest: &Path) -> String {
    let config = cbindgen::Config::from_root_or_default(manifest);
    let bindings = cbindgen::Builder::new()
        .with_crate(manifest)
        .with_config(config)
        .generate()
        .expect("cbindgen must regenerate the committed header");
    let mut out = Vec::new();
    bindings.write(&mut out);
    String::from_utf8(out).expect("the generated header is UTF-8")
}

/// Trailing whitespace and line endings are not part of the contract.
fn normalise(text: &str) -> String {
    text.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_owned()
}
