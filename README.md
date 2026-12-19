<img align="right" src="design/icon/centraid-mark.svg" alt="" width="76" height="76">

# Centraid

**Nine personal apps share one private vault on your phone.**

Centraid is a local-first app for iOS and Android. Create, edit and search your records offline, without an account or subscription. You choose which phone apps to connect and where to keep an encrypted backup. You can export your data in open formats.

[Build for iOS](mobile/README.md#the-ios-hand-off) · [Build for Android](mobile/README.md#building-the-android-app) · [Set up backup](#back-up-to-a-device-you-control) · [Contribute](CONTRIBUTING.md)

## How the apps fit together

Open a friend’s page in **People** to find the photos you tagged them in, events they attended and payments you linked to them. Each item opens in its own app.

| App | What you can do |
| --- | --- |
| Calendar and Reminders | See tasks alongside events and check them off from either app. |
| Notes and Docs | Link a packing list to a trip on your calendar, or scan and file a travel document. |
| Photos and People | Tag friends by hand and revisit photos by date or place. |
| Money | Import statements, attach receipts and keep your corrections when you import again. |
| Health | Track workouts and compare daily measurements with your usual range. |
| Locker | Protect passwords and private files behind your phone’s unlock check. |

**Chat runs on your phone.** After downloading the model, you can ask about your records and open the items behind an answer. Chat previews proposed changes and waits for your confirmation. Stored Locker secrets stay out of the model.

## Build from source

Centraid is **pre-v0**. Start with the [pinned Rust toolchain](rust-toolchain.toml) and the [mobile prerequisites](mobile/README.md#the-toolchain). Both platforms use the same Rust core. Build it for your target before building the native app.

- **[iOS](mobile/README.md#the-ios-hand-off)** uses SwiftUI. Follow the macOS and Xcode instructions to generate the project and run it in Simulator.
- **[Android](mobile/README.md#building-the-android-app)** uses Jetpack Compose. Follow the Android SDK and Gradle instructions to [install a debug build](mobile/README.md#android-end-to-end).

## Back up to a device you control

Your phone is the only device that writes to the vault. For an optional backup, pair it with one **gateway** running on a laptop, NAS or VPS you control. The phone encrypts your records and files before sending them, so the gateway can store the backup without reading it.

From a checkout on the backup device, start the gateway with a persistent data directory.

```sh
cargo run --locked -p centraid-gateway --bin centraid-gateway -- \
  serve --data-dir "$HOME/centraid-gateway"
```

1. On your phone, open **Backup → Add backup device**. Enter the pairing code or scan the QR code printed on first startup.
2. Check that the safety numbers on your phone and in the terminal match.
3. Review the status on your phone. Records can be backed up while photos and files are still waiting to transfer. Use **Check my backup** to verify the copy.

**To recover after losing your phone, you need your 24-word recovery key and access to the gateway holding your backup.** Keep the key somewhere safe outside your phone. For a LAN-only gateway, keep the recovery QR code too. On a new phone, your records open first, followed by photo previews and original files.

See the [gateway guide](crates/gateway/README.md#the-cli) for pairing again, network options and service installation.

## Working on Centraid

Start with the [contributing guide](CONTRIBUTING.md) and [project decisions](AGENTS.md#skills). Run the [local checks](crates/xtask/README.md) from the repository root.

```sh
cargo xtask gate --profile local
```

[Vault](crates/vault/README.md) · [On-device assistant](crates/assist/README.md) · [Shared contracts](contracts/README.md) · [Design boards](design/mockups/README.md)

[Report a bug](https://github.com/srikanth235/centraid/issues/new?template=bug.yml) · [Propose a feature](https://github.com/srikanth235/centraid/issues/new?template=proposal.yml) · [Report a security issue privately](CONTRIBUTING.md#security) · [MIT license](LICENSE)
