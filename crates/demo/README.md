# centraid-demo

The demo vault seeder. It founds a vault from [`mobile/scripts/demo-world.json`](../../mobile/scripts/demo-world.json) by running the world's dated `steps` through the vault's typed commands as the owner, so the result is a real vault of the current schema. `mobile/scripts/demo-vault.sh` drives it and places the vault in a simulator or emulator.

```bash
cargo run -p centraid-demo --bin demo -- seed <world.json> <vault.db> [--today YYYY-MM-DD] [--locker-seed <128 hex>]
cargo run -p centraid-demo --bin demo -- seed-hex
```

- A step is `{run, at, input, key?, as?, bind?, id_field?}`. `at` and any string in `input` may carry `today±N[Thh:mm]`, `today±N~YYYY` (a birthday's year) or `{month±N}`. `@key` names an earlier step's id; `{"$blob": {image|pdf|text|fill}}` makes bytes in the content store.
- The world's other sections are `me`, `epoch`, `seed`, `currency`, `today`, plus `health_days` and `workouts`, which the script adds. Anything else is refused.
- `seed-hex` prints the seed of the public demo recovery words (BIP-39's all-zero entropy). `--locker-seed` seals every Locker secret under the key that seed derives, so a DEBUG build handed the same seed opens them.
- The seeded vault is never committed.
