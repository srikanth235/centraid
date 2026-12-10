//! `cargo xtask backup-fake <condition>`: the real gateway, serving one named condition so a phone,
//! an emulator or a simulator can be shown a Backup screen state it cannot reach on a healthy
//! gateway. Never part of the gateway a member runs. `.claude/skills/backup/harness.md` lists the
//! conditions and what each shows.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context as _, bail};
use centraid_gateway::rules::ids::{GatewayId, Name as GatewayName};
use centraid_gateway::server::fake::{self, Arm, Condition, Fake, Options, Reseal, Stage};
use centraid_gateway::server::{addrs, bonjour, report};
use clap::Parser;

#[derive(Parser)]
#[command(about = "A gateway that answers one named backup condition")]
struct Args {
    /// healthy, too-old, too-large, full, moved-on, failed, damaged, restore-newer, restore-none,
    /// restore-older, restore-records, restore-photos or rolled-back
    condition: String,
    /// The UDP port to listen on; 0 takes any.
    #[arg(long, default_value_t = 8443)]
    port: u16,
    /// The address to listen on.
    #[arg(long, default_value = "0.0.0.0")]
    bind: IpAddr,
    /// An address the pairing payload lists first (repeatable): `10.0.2.2` from an Android
    /// emulator.
    #[arg(long)]
    announce: Vec<String>,
    /// Where the gateway keeps its data. A fresh scratch directory when absent.
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// When the condition starts: now, paired or first-backup.
    #[arg(long)]
    arm: Option<String>,
    /// The paired vault's 24 recovery words, for `moved-on` and `restore-newer`.
    #[arg(long, conflicts_with = "seed")]
    words: Option<String>,
    /// The paired vault's dev seed (hex), for `moved-on` and `restore-newer`.
    #[arg(long)]
    seed: Option<String>,
    /// The vault's index on that seed.
    #[arg(long, default_value_t = 0)]
    vault_index: u32,
    /// For too-large, full and damaged: how long a frame must be to count as a big piece (a
    /// photo's bytes; shorter ones, which carry records, still go through). 0 means every frame.
    /// Defaults to 0, and to 100000 for damaged.
    #[arg(long)]
    over_bytes: Option<u64>,
    /// For restore-records and restore-photos: how long every slowed read waits, in milliseconds.
    #[arg(long, default_value_t = 4000)]
    delay_ms: u64,
    /// What the gateway calls itself.
    #[arg(long, default_value = "Fake gateway")]
    name: String,
    /// Do not advertise on the local network.
    #[arg(long)]
    no_mdns: bool,
}

fn vault_keys(args: &Args) -> anyhow::Result<Option<centraid_identity::derive::VaultKeys>> {
    let seed = match (&args.words, &args.seed) {
        (Some(words), _) => centraid_identity::RecoveryPhrase::parse(words)
            .map_err(|error| anyhow::anyhow!("the recovery words: {error}"))?
            .seed(),
        (None, Some(hex)) => {
            let bytes = hex::decode(hex.trim()).context("the seed is not hex")?;
            let bytes: [u8; 64] = bytes
                .try_into()
                .map_err(|_| anyhow::anyhow!("a seed is 64 bytes (128 hex characters)"))?;
            centraid_identity::Seed::from_bytes(bytes)
        }
        (None, None) => return Ok(None),
    };
    centraid_identity::derive::restore_vault_keys(&seed, args.vault_index)
        .map(Some)
        .map_err(|error| anyhow::anyhow!("the seed will not derive a vault: {error}"))
}

/// What a newer Centraid does to the root: say a newer schema, sealed under the vault's keys.
fn newer_root(keys: &centraid_identity::derive::VaultKeys) -> Reseal {
    use centraid_vault::backup::naming::{Name as Sealed, keys_from_root};
    use centraid_vault::backup::tree::{MAX_NODE_PLAINTEXT_BYTES, Node};

    let backup = keys_from_root(keys.root.as_bytes(), &keys.identity.public().to_bytes());
    Reseal(Arc::new(move |name, object| {
        let plain = centraid_media::sealed::open_records_named_owned(
            &backup,
            &Sealed::from_bytes(*name.as_bytes()),
            object.to_vec(),
            MAX_NODE_PLAINTEXT_BYTES,
        )
        .map_err(|error| error.to_string())?;
        let Node::Root(mut root) = Node::decode(&plain).map_err(|error| error.to_string())? else {
            return Err("the head names something that is not a root".to_owned());
        };
        root.user_version += 1;
        let sealed = Node::Root(root)
            .seal(&backup)
            .map_err(|error| error.to_string())?;
        Ok((
            GatewayName::from_bytes(*sealed.name.as_bytes()),
            sealed.object,
        ))
    }))
}

fn side_path(data_dir: &std::path::Path, tag: &str) -> PathBuf {
    let mut name = data_dir.as_os_str().to_owned();
    name.push(format!(".{tag}"));
    PathBuf::from(name)
}

async fn serve(
    data_dir: &std::path::Path,
    options: &Options,
    id: &Arc<OnceLock<GatewayId>>,
) -> anyhow::Result<Fake> {
    let heard = Arc::clone(id);
    Ok(Fake::start(
        data_dir,
        options.clone(),
        Some(Arc::new(move |event| {
            if let Some(gateway) = heard.get() {
                for line in report::event_lines(event, gateway) {
                    println!("{line}");
                }
            }
        })),
    )
    .await?)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let Some(condition) = Condition::parse(&args.condition) else {
        let names: Vec<&str> = Condition::ALL.iter().map(|c| c.name()).collect();
        bail!(
            "unknown condition {:?}; one of {}",
            args.condition,
            names.join(", ")
        );
    };
    let mut options = Options::new(condition);
    if let Some(word) = &args.arm {
        options.arm = Arm::parse(word).context("--arm is now, paired or first-backup")?;
    }
    options.bind = SocketAddr::new(args.bind, args.port);
    options.announce.clone_from(&args.announce);
    options.name.clone_from(&args.name);
    let keys = vault_keys(&args)?;
    options.vault_key = keys.as_ref().map(|keys| keys.identity.signing().clone());
    options.reseal = keys.as_ref().map(newer_root);
    if let Some(bytes) = args.over_bytes {
        options.big_bytes = bytes;
    }
    options.delay_ms = args.delay_ms;

    let data_dir = match &args.data_dir {
        Some(dir) => dir.clone(),
        None => {
            let dir =
                std::env::temp_dir().join(format!("centraid-backup-fake-{}", condition.name()));
            let _ = std::fs::remove_dir_all(&dir);
            dir
        }
    };
    std::fs::create_dir_all(&data_dir)?;
    let command_file = side_path(&data_dir, "command");

    let id: Arc<OnceLock<GatewayId>> = Arc::default();
    let mut fake = serve(&data_dir, &options, &id).await?;
    let gateway_id = fake.gateway().gateway_id;
    let _ = id.set(gateway_id);
    let bound = fake.gateway().addr;

    println!("gateway   {gateway_id}");
    println!("name      {}", fake.options().name);
    println!("listening {bound}");
    println!("data      {}", data_dir.display());
    println!(
        "condition {} starts {}",
        condition.name(),
        match fake.options().arm {
            Arm::Now => "now",
            Arm::Paired => "when a phone pairs",
            Arm::FirstBackup => "after a phone's first backup",
        }
    );
    let (payload, code) = fake.mint_pairing();
    for line in Fake::pairing_lines(&payload, &code) {
        println!("{line}");
    }
    let (_short_code, _gateway) = if args.no_mdns {
        (None, None)
    } else {
        match addrs::host_name() {
            Some(host) => (
                fake.advertise_short_code(&payload, &code, &host).ok(),
                bonjour::announce_with_label(
                    gateway_id,
                    &host,
                    bound.port(),
                    Some(&fake.options().name),
                )
                .await,
            ),
            None => (None, None),
        }
    };
    if condition == Condition::Healthy {
        println!("{}", fake.armed_line());
    }
    println!(
        "control   type a word and Enter, or write it to {}: {}",
        command_file.display(),
        if matches!(
            condition,
            Condition::RestoreRecords | Condition::RestorePhotos
        ) {
            "continue (stop slowing reads), slow (slow them again)"
        } else if condition == Condition::RolledBack {
            "snapshot (keep a copy of this moment), rollback (serve that copy again, refusing uploads), continue (take uploads again)"
        } else {
            "none for this condition"
        }
    );
    let (commands, mut typed) = tokio::sync::mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if commands.send(line).is_err() {
                break;
            }
        }
    });

    let yesterday = side_path(&data_dir, "yesterday");
    let mut last = Stage::Unpaired;
    let stop = tokio::signal::ctrl_c();
    tokio::pin!(stop);
    loop {
        tokio::select! {
            _ = &mut stop => break,
            () = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
        let mut words = Vec::new();
        while let Ok(line) = typed.try_recv() {
            words.push(line);
        }
        if let Ok(text) = std::fs::read_to_string(&command_file) {
            let _ = std::fs::remove_file(&command_file);
            words.extend(text.lines().map(str::to_owned));
        }
        for word in words {
            match word.trim() {
                "" => {}
                "continue" => {
                    fake.release();
                    println!("control   reads answer at once and uploads are taken again");
                }
                "slow" => {
                    fake.slow(fake.options().big_bytes, fake.options().delay_ms);
                    println!("control   reads answer {} ms late", fake.options().delay_ms);
                }
                "snapshot" => {
                    fake.shutdown().await;
                    fake::keep_copy(&data_dir, &yesterday)?;
                    fake = serve(&data_dir, &options, &id).await?;
                    println!(
                        "control   kept a copy of this moment at {}",
                        yesterday.display()
                    );
                }
                "rollback" => {
                    if !yesterday.exists() {
                        println!("control   no copy yet: type snapshot first");
                        continue;
                    }
                    fake.shutdown().await;
                    fake::put_back(&data_dir, &yesterday)?;
                    fake = serve(&data_dir, &options, &id).await?;
                    fake.refuse_uploads();
                    println!(
                        "control   serving the copy again: the head went backwards, and uploads are refused until continue"
                    );
                }
                other => println!("control   unknown word {other:?}"),
            }
        }
        let stage = fake.step().await?;
        if stage != last {
            match stage {
                Stage::Backed => println!("backup    a phone stored its first backup"),
                Stage::Armed => println!("{}", fake.armed_line()),
                Stage::Unpaired | Stage::Paired => {}
            }
            last = stage;
        }
    }
    fake.shutdown().await;
    Ok(())
}
