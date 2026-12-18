# `centraid-demo`

[`demo-vault.sh`](../../mobile/scripts/demo-vault.sh) seeds a simulator or emulator with a demo vault. The script adds health and workout examples to [the demo world](../../mobile/scripts/demo-world.json). The [seeder](src/seed.rs) runs the dated steps as the owner through real vault commands.

To create a disposable vault locally, run from the repository root.

```sh
demo_dir=$(mktemp -d)
cargo run --locked -p centraid-demo --bin demo -- seed mobile/scripts/demo-world.json "$demo_dir/vault.db"
```

Use `--today YYYY-MM-DD` for a fixed date. Steps name the command with `run` and can supply `at`, `input`, `key`, `bind` and `id_field`. Use `@key` to refer to an earlier result. See [relative dates](src/dates.rs) and [generated files](src/blobs.rs) for supported values.

The `seed-hex` subcommand prints the **public demo seed**. The mobile script passes it to `seed` with `--locker-seed` so the debug app can open the sample Locker entries. Keep demo credentials and vaults separate from personal data. Never commit a seeded vault.
