# Gate boundaries

`ci-pass` in [gate.yml](../../.github/workflows/gate.yml) is the required branch-protection check. That setting lives on GitHub: renaming the job also requires the repository owner to update branch protection.

A cached gate binary can have been built in another worktree. Resolving its scan root from the compile-time manifest would report the wrong tree clean; [repo_root.rs](tests/repo_root.rs) tests the runtime working-directory boundary.

Cargo resolves a package's features differently from the workspace union. Alternating `-p` and `--workspace` can rebuild dependencies; the [gate](src/gate.rs) selects focused tests within the workspace graph.

For a debugging session needing full type/variable tables, use `CARGO_PROFILE_DEV_DEBUG=2 cargo test -p centraid-vault`. The ordinary profiles omit dependency debug tables because their disk cost displaced test artifacts; [Cargo.toml](../../Cargo.toml) records the measurements.
