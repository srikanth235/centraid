# C caller traps

The ABI signatures and status values are [centraid.h](include/centraid.h). [contract.rs](tests/contract.rs) exercises the entry points; [symbols.rs](tests/suite/symbols.rs) checks the built exports and generated header. Request behavior belongs to the [protobuf schemas](../api-proto/proto/centraid/core/v1) and core tests, not a second schema here.

- **Allocator ownership (clause 1).** A returned allocation belongs to Rust's allocator, which may even live in another DLL. Release it only through `centraid_free` with the exact returned length; C `free`, Swift no-copy deallocators and arbitrary JVM cleaners can corrupt the heap.
- **Borrowed inputs (clause 2).** Pointer validity is the caller's obligation for the whole call. A Kotlin pinned scope or Swift `withUnsafeBytes` scope cannot end while Rust is reading it. [marshal.rs](src/marshal.rs) confines the unsafe reconstruction.
- **Timeout outputs (clause 6).** A timeout leaves out-pointers untouched. An unconditional deferred free can free a previous call's allocation; initialize the locals and branch on status. `a_timeout_allocates_nothing` pins this behavior.
- **Handle lifetime (clauses 7–8).** After closing, the raw pointer is dangling even though an already-entered event read retains its own state. Null the shell's copy and order close after users of the pointer; no callee can make a concurrent C use-after-free valid. SQLite handles also cannot survive `fork`.
- **Poison (clause 9).** Continuing after a caught panic would run over an invariant the core no longer trusts. The first diagnostic id is retained because subsequent panics can be symptoms. `a_real_panic_inside_call_poisons_the_handle_through_the_abi` exercises the real fault path.

The byte envelope and five-symbol boundary avoid making every message's native struct layout and padding part of three toolchains' ABI. [Symbol tests](tests/suite/symbols.rs) and `abi-five-symbols` check different things: actual exports and source declarations.

The vault's serial mutex is below this boundary; FFI reentrancy never promised concurrent SQLite reads. [handle.rs](../core/src/handle.rs) records why a read pool belongs in vault rather than core.

Keys belong in the native secure store, not a file invented by core beside the vault it protects. The synchronized seed and device-only gateway credential have different recovery boundaries; inspect [iOS SecretStores](../../mobile/iosApp/Sources/SecretStores.swift) and the [Android stores](../../mobile/androidApp/src/main/kotlin/dev/centraid/android/session) before changing custody.

Miri cannot execute SQLite's foreign code. Its [standalone marshal harness](tests/suite/marshal_miri.rs) isolates pointer reconstruction and allocation round trips; it does not prove the rest of the core safe.
