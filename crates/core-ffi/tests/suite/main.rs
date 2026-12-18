#![allow(dead_code)]

mod marshal_miri;
mod reopen;
mod shelf_door;
mod spike;
mod symbols;

fn cdylib() -> std::path::PathBuf {
    let test = std::env::current_exe().expect("this test has a path");
    let deps = test.parent().expect("Cargo puts the test under deps");
    let name = format!(
        "{}centraid_core_ffi{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    [deps, deps.parent().expect("the profile contains deps")]
        .into_iter()
        .map(|dir| dir.join(&name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| {
            panic!(
                "missing {name} for {}. Build centraid-core-ffi for the same profile first",
                test.display()
            )
        })
}
