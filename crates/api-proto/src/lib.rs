#![forbid(unsafe_code)]
pub mod core_v1 {
    include!(concat!(env!("OUT_DIR"), "/centraid.core.v1.rs"));
}

macro_rules! says_only_its_name {
    ($($message:ident),+ $(,)?) => {$(
        impl std::fmt::Debug for core_v1::$message {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($message)).finish_non_exhaustive()
            }
        }
    )+};
}

says_only_its_name!(
    LockerFillCopy,
    LockerSaveAsk,
    LockerPasskeyClient,
    ShellFillLogin,
    ShellPasskeyMade,
    ShellPasskeySigned,
    ShellShowSealedFile,
    ShellScanned,
);
