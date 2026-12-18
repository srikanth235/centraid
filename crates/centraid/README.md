# Centraid operator CLI

Use `centraid doctor` to check a restored vault copy. Use [centraid-gateway](../gateway/README.md) to run or inspect a backup gateway.

## Subcommands

```sh
centraid doctor --data-dir /path/to/restored-data --json
centraid --version --json
```

The [directory lookup](src/cmd/mod.rs) expects exactly one vault at `<data-dir>/vault/<vaultId>/vault.db`. Supply the parent data directory containing the `vault` folder. The gateway’s encrypted storage directory cannot be checked this way.

[Doctor](src/cmd/doctor.rs) checks SQLite page integrity and foreign keys read-only. A clean result exits with 0. A missing, ambiguous or unreadable vault, or a failed integrity check, exits with 1. Argument parsing errors exit with 2. Diagnostics go to stderr. Use `--json` for a report on stdout even when the check succeeds.

The version command prints the binary’s build identity. See [argument handling](src/main.rs) for logging and version options.
