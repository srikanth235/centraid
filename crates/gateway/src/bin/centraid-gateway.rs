#![forbid(unsafe_code)]
//! `centraid-gateway` — the gateway a member runs (#1080, #1212).
//!
//! ```text
//! centraid-gateway serve    [--data-dir ~/centraid-gateway] [--bind 0.0.0.0:8443] [--relay <url|off>] [--name NAME] [--announce HOST:PORT]... [--no-mdns]
//! centraid-gateway pair     [--data-dir ~/centraid-gateway] [--port 8443] [--relay <url|off>] [--name NAME] [--announce HOST:PORT]...
//! centraid-gateway pairings --data-dir ~/centraid-gateway [revoke <token id>]
//! centraid-gateway vault    <id8> freeze|unfreeze|undo|purge-now --yes|delete-vault --yes --data-dir ~/centraid-gateway
//! centraid-gateway scrub    --data-dir ~/centraid-gateway
//! centraid-gateway health   --data-dir ~/centraid-gateway [--addr 127.0.0.1:8443] [--gateway-id <hex>] [--relay <url|off>]
//! centraid-gateway install  --data-dir ~/centraid-gateway [--bind 0.0.0.0:8443] [--relay <url|off>] [--name NAME] [--announce HOST:PORT]... [--dry-run]
//! ```

use std::io::IsTerminal as _;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use centraid_gateway::client::pkarr::{gateway_pkarr_client, publish_short_code};
use centraid_gateway::client::{Client, Destination};
use centraid_gateway::mark;
use centraid_gateway::rules::ids::GatewayId;
use centraid_gateway::rules::payload::PairPayload;
use centraid_gateway::rules::short_code::ShortCode;
use centraid_gateway::server::bonjour::{self, Announcement};
use centraid_gateway::server::identity::Identity;
use centraid_gateway::server::operator::{self, Verb};
use centraid_gateway::server::serve::{Advertisement, Cable, GatewayEndpoint, RelayConfig};
use centraid_gateway::server::service::{DEFAULT_LABEL, Platform, UnitSpec};
use centraid_gateway::server::sweeps::{Schedule, scrub_once};
use centraid_gateway::server::{
    DEFAULT_PORT, OpenError, Shared, addrs, last_bound, last_served, record_served_relay_policy,
    report, serve, service, sweeps, system_clock,
};
use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "centraid-gateway",
    version,
    about = "A Centraid gateway: a blind store a phone backs its vaults up to over iroh QUIC"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Listen, serve the protocol over iroh QUIC, and run the sweeps.
    Serve {
        /// Where the gateway keeps its data; `~/centraid-gateway` when not given.
        #[arg(long, env = "CENTRAID_GATEWAY_DATA_DIR")]
        data_dir: Option<PathBuf>,
        /// Where to listen for direct UDP/QUIC traffic.
        #[arg(long, env = "CENTRAID_GATEWAY_BIND", default_value = "0.0.0.0:8443")]
        bind: String,
        /// Relay configuration: `default` (public iroh relay + Pkarr), an `https://` / `http://` URL, or `off` (LAN direct only).
        #[arg(long, env = "CENTRAID_GATEWAY_RELAY", default_value = "default")]
        relay: String,
        /// Human-readable name for this gateway; defaults to this host's clean name.
        #[arg(long, env = "CENTRAID_GATEWAY_NAME")]
        name: Option<String>,
        /// Additional `host:port` or `ip:port` addresses to advertise (repeatable or comma-separated).
        #[arg(long, env = "CENTRAID_GATEWAY_ANNOUNCE", value_delimiter = ',')]
        announce: Vec<String>,
        /// Do not advertise `_centraid-gateway._tcp` on the LAN.
        #[arg(long)]
        no_mdns: bool,
    },
    /// Print a pairing QR and 8-character code (`XXXX-XXXX`) for one use within an hour.
    Pair {
        /// The directory `serve` uses; `~/centraid-gateway` when not given.
        #[arg(long, env = "CENTRAID_GATEWAY_DATA_DIR")]
        data_dir: Option<PathBuf>,
        /// The port phones dial, when `serve` has not run here to say.
        #[arg(long)]
        port: Option<u16>,
        /// Relay configuration override (`default`, `off`, or a custom relay URL).
        #[arg(long, env = "CENTRAID_GATEWAY_RELAY")]
        relay: Option<String>,
        /// Override the gateway name carried in the pairing payload.
        #[arg(long, env = "CENTRAID_GATEWAY_NAME")]
        name: Option<String>,
        /// Additional `host:port` or `ip:port` addresses to advertise (overrides persisted ones when set).
        #[arg(long, env = "CENTRAID_GATEWAY_ANNOUNCE", value_delimiter = ',')]
        announce: Vec<String>,
    },
    /// List the paired vaults, their safety numbers and their tokens; or
    /// revoke one token by the id the list prints.
    Pairings {
        #[arg(long, env = "CENTRAID_GATEWAY_DATA_DIR")]
        data_dir: PathBuf,
        #[command(subcommand)]
        action: Option<PairingsAction>,
    },
    /// The member's last word over one vault: freeze, unfreeze, undo, purge
    /// held deletes now, or delete a frozen vault.
    Vault {
        /// The first 8 hex characters of the vault's id, as `pairings` lists it.
        id: String,
        #[command(subcommand)]
        verb: VaultVerb,
        #[arg(long, env = "CENTRAID_GATEWAY_DATA_DIR", global = true)]
        data_dir: Option<PathBuf>,
    },
    /// Re-hash every stored object now. No key is involved.
    Scrub {
        #[arg(long, env = "CENTRAID_GATEWAY_DATA_DIR")]
        data_dir: PathBuf,
    },
    /// Rebuild state.db from intact packfiles and verified signed journal records.
    RebuildCatalog {
        #[arg(long, env = "CENTRAID_GATEWAY_DATA_DIR")]
        data_dir: PathBuf,
    },
    /// Ask a running gateway whether it is up, authenticating its EndpointId.
    Health {
        /// Read this gateway's EndpointId and last bound address from this data directory.
        #[arg(long, env = "CENTRAID_GATEWAY_DATA_DIR")]
        data_dir: Option<PathBuf>,
        /// Dial this direct `host:port` address instead.
        #[arg(long)]
        addr: Option<String>,
        /// Authenticate this 64-hex GatewayId (`EndpointId`) instead of reading `endpoint.key`.
        #[arg(long)]
        gateway_id: Option<GatewayId>,
        /// Optional relay URL to reach the gateway through.
        #[arg(long)]
        relay: Option<String>,
    },
    /// Write a systemd user unit or a launchd agent, and never enable it.
    Install {
        #[arg(long, env = "CENTRAID_GATEWAY_DATA_DIR")]
        data_dir: PathBuf,
        #[arg(long, default_value = "0.0.0.0:8443")]
        bind: String,
        /// Configure `--relay` in the installed service unit.
        #[arg(long, env = "CENTRAID_GATEWAY_RELAY")]
        relay: Option<String>,
        /// Configure `--name` in the installed service unit.
        #[arg(long, env = "CENTRAID_GATEWAY_NAME")]
        name: Option<String>,
        /// Configure `--announce` in the installed service unit (repeatable or comma-separated).
        #[arg(long, env = "CENTRAID_GATEWAY_ANNOUNCE", value_delimiter = ',')]
        announce: Vec<String>,
        /// Print the unit and its path, and touch nothing.
        #[arg(long)]
        dry_run: bool,
        #[arg(long, default_value = DEFAULT_LABEL)]
        label: String,
    },
}

#[derive(Subcommand, Debug)]
enum VaultVerb {
    Freeze,
    Unfreeze,
    Undo,
    PurgeNow {
        #[arg(long)]
        yes: bool,
    },
    DeleteVault {
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand, Debug)]
enum PairingsAction {
    Revoke { id: String },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Serve {
            data_dir,
            bind,
            relay,
            name,
            announce,
            no_mdns,
        } => {
            let relay_cfg = RelayConfig::parse(&relay).map_err(anyhow::Error::msg)?;
            run(
                &or_home(data_dir)?,
                &bind,
                relay_cfg,
                name.as_deref(),
                &announce,
                no_mdns,
            )
            .await
        }
        Command::Pair {
            data_dir,
            port,
            relay,
            name,
            announce,
        } => {
            let relay_cfg = relay
                .as_deref()
                .map(|raw| RelayConfig::parse(raw).map_err(anyhow::Error::msg))
                .transpose()?;
            pair(
                &or_home(data_dir)?,
                port,
                relay_cfg,
                name.as_deref(),
                &announce,
            )
            .await
        }
        Command::Pairings {
            data_dir,
            action: None,
        } => pairings(&data_dir),
        Command::Pairings {
            data_dir,
            action: Some(PairingsAction::Revoke { id }),
        } => revoke(&data_dir, &id),
        Command::Vault { id, verb, data_dir } => vault(
            &data_dir.context("give --data-dir, or set CENTRAID_GATEWAY_DATA_DIR")?,
            &id,
            &verb,
        ),
        Command::Scrub { data_dir } => scrub(&data_dir),
        Command::RebuildCatalog { data_dir } => rebuild_catalog(&data_dir),
        Command::Health {
            data_dir,
            addr,
            gateway_id,
            relay,
        } => health(data_dir.as_deref(), addr, gateway_id, relay).await,
        Command::Install {
            data_dir,
            bind,
            relay,
            name,
            announce,
            dry_run,
            label,
        } => install(
            &data_dir,
            &bind,
            relay.as_deref(),
            name.as_deref(),
            &announce,
            dry_run,
            label,
        ),
    }
}

fn or_home(data_dir: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    match data_dir {
        Some(dir) => Ok(dir),
        None => std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(|home| PathBuf::from(home).join("centraid-gateway"))
            .context("give --data-dir, or set CENTRAID_GATEWAY_DATA_DIR"),
    }
}

fn rebuild_catalog(data_dir: &Path) -> anyhow::Result<()> {
    let shared = open(data_dir)?;
    let report = centraid_gateway::server::recovery::rebuild_catalog(&shared)
        .context("rebuilding gateway catalog")?;
    println!(
        "catalog rebuilt: vaults={} packs={} objects={} damaged={} heads={} claims={} holds={}",
        report.vaults,
        report.packs_scanned,
        report.objects_indexed,
        report.objects_damaged,
        report.heads_restored,
        report.claims_restored,
        report.holds_restored
    );
    Ok(())
}

fn parse_announced(raw: &[String], default_port: u16) -> anyhow::Result<Vec<String>> {
    let mut normalized = Vec::new();
    for entry in raw {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(addr) = addrs::normalize_announce(trimmed, default_port) else {
            anyhow::bail!("invalid --announce address {trimmed:?}; expected host:port or ip:port");
        };
        if !normalized.contains(&addr) {
            normalized.push(addr);
        }
    }
    Ok(normalized)
}

fn open(data_dir: &Path) -> anyhow::Result<Shared> {
    match Shared::open(data_dir, system_clock()) {
        Err(OpenError::Refused(sentence)) => {
            eprintln!("{sentence}");
            std::process::exit(EXIT_REFUSED);
        }
        Ok(shared) => {
            if let Some(reason) = shared.recovery_reason() {
                eprintln!("WARNING: {reason}");
            }
            Ok(shared)
        }
        Err(other) => {
            Err(other).with_context(|| format!("opening the gateway in {}", data_dir.display()))
        }
    }
}

const EXIT_REFUSED: i32 = 2;

fn resolve_serve_config(
    data_dir: &Path,
    default_port: u16,
    name: Option<&str>,
    announce: &[String],
) -> anyhow::Result<(String, Vec<String>)> {
    let persisted = last_served(data_dir);
    let resolved_name = addrs::clean_gateway_name(
        name.or_else(|| persisted.as_ref().and_then(|record| record.name.as_deref())),
    );
    let normalized_announce = if announce.is_empty() {
        persisted.map(|record| record.announce).unwrap_or_default()
    } else {
        parse_announced(announce, default_port)?
    };
    Ok((resolved_name, normalized_announce))
}

async fn open_for_network(data_dir: &Path) -> anyhow::Result<Shared> {
    let path = data_dir.to_owned();
    tokio::task::spawn_blocking(move || open(&path)).await?
}

async fn mint_pairing(
    shared: Arc<Shared>,
    bound: SocketAddr,
    announced: Vec<String>,
    relay: Option<String>,
    custom: bool,
) -> anyhow::Result<(PairPayload, ShortCode)> {
    tokio::task::spawn_blocking(move || {
        let mut payload = shared.payload(addrs::advertised_with(bound, &announced), relay)?;
        payload.relay_custom = Some(custom);
        Ok((payload, shared.mint_short_code()?))
    })
    .await?
}

async fn run(
    data_dir: &Path,
    bind: &str,
    relay_cfg: RelayConfig,
    name: Option<&str>,
    announce: &[String],
    no_mdns: bool,
) -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    let opened = open_for_network(data_dir).await?;
    let gateway_id = opened.identity().gateway_id();
    let bind_addr: SocketAddr = bind
        .parse()
        .with_context(|| format!("parsing --bind {bind:?}"))?;
    let endpoint = GatewayEndpoint::bind(
        opened.identity().secret_key().clone(),
        Some(bind_addr),
        relay_cfg.clone(),
        Arc::new(Cable::default()),
    )
    .await
    .context("binding iroh gateway endpoint")?;

    let bound = endpoint.local_addrs().first().copied().unwrap_or(bind_addr);
    let (resolved_name, normalized_announce) =
        resolve_serve_config(data_dir, bound.port(), name, announce)?;
    opened.set_label(resolved_name.clone());

    let shared = Arc::new(opened.with_announcer(Arc::new(move |event| {
        for line in report::event_lines(event, &gateway_id) {
            println!("{line}");
        }
    })));
    let held = Arc::clone(&shared);
    let cleared = tokio::task::spawn_blocking(move || held.store().clear_staged()).await??;
    if cleared > 0 {
        tracing::info!(cleared, "removed uploads a stop left staged");
    }

    if !matches!(relay_cfg, RelayConfig::Off) {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), endpoint.online()).await;
    }
    let active_relay = endpoint.relay_url().or_else(|| match &relay_cfg {
        RelayConfig::Custom(url) => Some(url.clone()),
        _ => None,
    });
    record_served_relay_policy(
        data_dir,
        bound,
        Some(&resolved_name),
        &normalized_announce,
        active_relay.as_deref(),
        matches!(relay_cfg, RelayConfig::Custom(_)),
    )?;

    println!("gateway   {gateway_id}");
    println!("name      {resolved_name}");
    println!("listening {bound}");
    if let Some(relay_url) = &active_relay {
        println!("relay     {relay_url}");
    } else {
        println!("relay     off");
    }

    let held = Arc::clone(&shared);
    let (pairings, waiting) = tokio::task::spawn_blocking(move || {
        let now = held.now();
        held.rules(|gateway| {
            let pairings = gateway.pairings()?;
            let waiting = gateway.secrets()?.iter().any(|secret| secret.is_live(now));
            Ok((pairings, waiting))
        })
    })
    .await??;
    for pairing in &pairings {
        println!(
            "vault     {}  writer epoch {}",
            report::short(&pairing.vault.vault),
            pairing.vault.writer_epoch
        );
        println!("{}", report::safety_line(&pairing.vault.vault, &gateway_id));
    }
    let mut short_code_mdns = None;
    if pairings.is_empty() && !waiting {
        let (payload, code) = mint_pairing(
            Arc::clone(&shared),
            bound,
            normalized_announce,
            active_relay,
            matches!(relay_cfg, RelayConfig::Custom(_)),
        )
        .await?;
        if !matches!(relay_cfg, RelayConfig::Off)
            && let Ok(pkarr) = gateway_pkarr_client()
            && let Err(error) = publish_short_code(&code, &payload, &pkarr).await
        {
            tracing::warn!(%error, "could not publish short pairing code to Pkarr");
        }
        if !no_mdns && let Some(host) = addrs::host_name() {
            let sealed =
                code.seal_pair_payload(&payload, centraid_gateway::client::pkarr::current_hour());
            short_code_mdns =
                Advertisement::start_short_code(&code, &sealed, &host, bound.port()).ok();
        }
        for line in report::payload_lines(&payload, &code) {
            println!("{line}");
        }
    } else if pairings.is_empty() {
        println!("A pairing code is waiting to be used. `centraid-gateway pair` prints another.");
    }

    let advertisement = if no_mdns {
        None
    } else {
        advertise(gateway_id, bound, &resolved_name).await
    };
    tokio::spawn(sweeps::run_with_relay(
        Arc::clone(&shared),
        Schedule::default(),
        relay_cfg.clone(),
    ));
    serve::run(endpoint, shared, shutdown()).await?;
    drop(short_code_mdns);
    drop(advertisement);
    Ok(())
}

async fn advertise(
    gateway_id: GatewayId,
    bound: SocketAddr,
    resolved_name: &str,
) -> Option<Announcement> {
    let Some(host) = addrs::host_name().or_else(|| addrs::bonjour_host_label(resolved_name)) else {
        tracing::warn!("this host's name is not one Bonjour can carry; not advertising");
        return None;
    };
    bonjour::announce_with_label(gateway_id, &host, bound.port(), Some(resolved_name)).await
}

async fn shutdown() {
    #[cfg(unix)]
    {
        let terminate = async {
            if let Ok(mut signal) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            {
                signal.recv().await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            () = terminate => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn pair(
    data_dir: &Path,
    port: Option<u16>,
    relay_override: Option<RelayConfig>,
    name: Option<&str>,
    announce: &[String],
) -> anyhow::Result<()> {
    let shared = open_for_network(data_dir).await?;
    let persisted = last_served(data_dir);
    let mut bound = persisted
        .as_ref()
        .and_then(|record| record.bind.parse().ok())
        .unwrap_or_else(|| SocketAddr::from((Ipv4Addr::UNSPECIFIED, DEFAULT_PORT)));
    if let Some(port) = port {
        bound.set_port(port);
    }
    let effective_name = match name {
        Some(explicit) => addrs::clean_gateway_name(Some(explicit)),
        None => {
            addrs::clean_gateway_name(persisted.as_ref().and_then(|record| record.name.as_deref()))
        }
    };
    shared.set_label(effective_name);
    let effective_announce = if !announce.is_empty() {
        parse_announced(announce, bound.port())?
    } else {
        persisted
            .as_ref()
            .map(|record| record.announce.clone())
            .unwrap_or_default()
    };
    let relay_custom = match &relay_override {
        Some(RelayConfig::Custom(_)) => true,
        Some(_) => false,
        None => persisted.as_ref().is_some_and(|record| record.relay_custom),
    };
    let (relay_url, publish_pkarr) = match relay_override {
        Some(RelayConfig::Off) => (None, false),
        Some(RelayConfig::Custom(url)) => (Some(url), true),
        Some(RelayConfig::Default) => (persisted.and_then(|record| record.relay), true),
        None => {
            let saved = persisted.and_then(|record| record.relay);
            let should_publish = saved.is_some();
            (saved, should_publish)
        }
    };
    let (payload, code) = mint_pairing(
        Arc::new(shared),
        bound,
        effective_announce,
        relay_url,
        relay_custom,
    )
    .await?;
    if publish_pkarr
        && let Ok(pkarr) = gateway_pkarr_client()
        && let Err(error) = publish_short_code(&code, &payload, &pkarr).await
    {
        eprintln!("warning: could not publish short code to Pkarr: {error}");
    }
    let is_color = mark::color_enabled(
        std::io::stdout().is_terminal(),
        std::env::var_os("NO_COLOR").as_deref(),
    );
    for line in mark::lines(is_color) {
        println!("{line}");
    }
    for line in report::payload_lines(&payload, &code) {
        println!("{line}");
    }
    Ok(())
}

fn pairings(data_dir: &Path) -> anyhow::Result<()> {
    let shared = open(data_dir)?;
    let gateway_id = shared.identity().gateway_id();
    println!("gateway   {gateway_id}");
    println!("name      {}", shared.label());
    let pairings = shared.rules(|gateway| gateway.pairings())?;
    if pairings.is_empty() {
        println!("No phone has paired here yet. `centraid-gateway pair` prints a QR and code.");
    }
    for pairing in &pairings {
        for line in report::pairing_lines(pairing, &gateway_id) {
            println!("{line}");
        }
    }
    let now = shared.now();
    let secrets = shared.rules(|gateway| gateway.secrets())?;
    let waiting = secrets.iter().filter(|secret| secret.is_live(now)).count();
    let spent = secrets
        .iter()
        .filter(|secret| secret.used_at_ms.is_some())
        .count();
    let expired = secrets.len() - waiting - spent;
    println!("secrets   {waiting} waiting, {spent} spent, {expired} expired");
    Ok(())
}

fn revoke(data_dir: &Path, id: &str) -> anyhow::Result<()> {
    let id = id.trim().to_ascii_lowercase();
    anyhow::ensure!(
        id.len() >= 8 && id.chars().all(|c| c.is_ascii_hexdigit()),
        "a token id is at least 8 hex characters, as `pairings` lists it"
    );
    let shared = open(data_dir)?;
    let pairings = shared.rules(|gateway| gateway.pairings())?;
    let matches: Vec<_> = pairings
        .iter()
        .flat_map(|pairing| {
            pairing
                .tokens
                .iter()
                .map(move |token| (pairing.vault.vault, token))
        })
        .filter(|(_, token)| token.hash.hex().starts_with(&id))
        .collect();
    let [(vault, token)] = matches.as_slice() else {
        anyhow::bail!(
            "{} tokens start with {id}; `pairings` lists each token's id",
            matches.len()
        );
    };
    let hash = token.hash;
    let removed = shared.rules(|gateway| gateway.revoke_hash(&hash))?;
    anyhow::ensure!(removed, "token {id} was revoked while this ran");
    println!(
        "revoked   token {}  epoch {}  {:?}  of vault {}",
        report::token_id(&hash),
        token.epoch,
        token.label,
        report::short(vault)
    );
    println!("The phone holding it is refused on every route from now on.");
    Ok(())
}

fn vault(data_dir: &Path, id: &str, verb: &VaultVerb) -> anyhow::Result<()> {
    let shared = open(data_dir)?;
    let (verb, yes) = match verb {
        VaultVerb::Freeze => (Verb::Freeze, false),
        VaultVerb::Unfreeze => (Verb::Unfreeze, false),
        VaultVerb::Undo => (Verb::Undo, false),
        VaultVerb::PurgeNow { yes } => (Verb::PurgeNow, *yes),
        VaultVerb::DeleteVault { yes } => (Verb::DeleteVault, *yes),
    };
    let outcome =
        operator::resolve(&shared, id).and_then(|vault| operator::run(&shared, &vault, verb, yes));
    match outcome {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            Ok(())
        }
        Err(refused) => {
            eprintln!("{refused}");
            std::process::exit(EXIT_REFUSED_VERB);
        }
    }
}

const EXIT_REFUSED_VERB: i32 = 3;

fn scrub(data_dir: &Path) -> anyhow::Result<()> {
    let shared = open(data_dir)?;
    let counts = scrub_once(&shared)?;
    println!(
        "scrub     {} read, {} corrupt, {} missing",
        counts.read, counts.corrupt, counts.missing
    );
    if counts.corrupt + counts.missing > 0 {
        println!("Damaged objects now read as missing, so their phones send them again.");
    }
    Ok(())
}

async fn health(
    data_dir: Option<&Path>,
    addr: Option<String>,
    gateway_id: Option<GatewayId>,
    relay: Option<String>,
) -> anyhow::Result<()> {
    let gateway_id = match (gateway_id, data_dir) {
        (Some(id), _) => id,
        (None, Some(dir)) => {
            Identity::read_gateway_id(dir).context("reading this gateway's endpoint.key")?
        }
        (None, None) => {
            anyhow::bail!("give --data-dir to read this gateway's EndpointId, or --gateway-id")
        }
    };
    let persisted = data_dir.and_then(last_served);
    let addr = addr
        .or_else(|| {
            data_dir
                .and_then(last_bound)
                .map(|bound| dialable(bound).to_string())
        })
        .unwrap_or_else(|| SocketAddr::from((Ipv4Addr::LOCALHOST, DEFAULT_PORT)).to_string());
    let relay_url = match relay.as_deref() {
        Some(raw) if raw.eq_ignore_ascii_case("off") || raw.eq_ignore_ascii_case("none") => None,
        Some(url) => Some(url.to_owned()),
        None => persisted.and_then(|record| record.relay),
    };
    let destination = Destination {
        gateway_id,
        relay_url,
        addrs: vec![addr],
        custom_relay: false,
    };
    let client = Client::first_contact(&destination);
    let info = client.info().await.context("asking the gateway")?;
    println!("{}", serde_json::to_string(&info)?);
    Ok(())
}

fn dialable(bound: SocketAddr) -> SocketAddr {
    match bound {
        SocketAddr::V4(v4) if v4.ip().is_unspecified() => {
            SocketAddr::from((Ipv4Addr::LOCALHOST, v4.port()))
        }
        SocketAddr::V6(v6) if v6.ip().is_unspecified() => {
            SocketAddr::from((Ipv6Addr::LOCALHOST, v6.port()))
        }
        other => other,
    }
}

fn private_dir(dir: &Path) -> anyhow::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("restricting {}", dir.display()))?;
    }
    Ok(())
}

fn install(
    data_dir: &Path,
    bind: &str,
    relay: Option<&str>,
    name: Option<&str>,
    announce: &[String],
    dry_run: bool,
    label: String,
) -> anyhow::Result<()> {
    let platform = Platform::host().context(
        "neither systemd nor launchd is available here; run the container image instead",
    )?;
    let default_port = bind
        .parse::<SocketAddr>()
        .map_or(DEFAULT_PORT, |addr| addr.port());
    let normalized_announce = parse_announced(announce, default_port)?;
    let data_dir = std::path::absolute(data_dir).context("resolving the data directory")?;
    let mut arguments = vec![
        "serve".to_owned(),
        "--data-dir".to_owned(),
        data_dir.display().to_string(),
        "--bind".to_owned(),
        bind.to_owned(),
    ];
    if let Some(relay) = relay {
        let parsed = RelayConfig::parse(relay).map_err(anyhow::Error::msg)?;
        arguments.push("--relay".to_owned());
        arguments.push(parsed.as_arg().to_owned());
    }
    if let Some(name) = name {
        let cleaned = addrs::clean_gateway_name(Some(name));
        arguments.push("--name".to_owned());
        arguments.push(cleaned);
    }
    for addr in normalized_announce {
        arguments.push("--announce".to_owned());
        arguments.push(addr);
    }
    let spec = UnitSpec {
        label,
        program: std::env::current_exe().context("resolving this binary")?,
        arguments,
        log_dir: data_dir.join("logs"),
        data_dir,
    };
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set, and a user unit goes under it")?;
    if dry_run {
        let (path, text) = service::render(platform, &spec, &home);
        println!("# {}", path.display());
        print!("{text}");
        return Ok(());
    }
    private_dir(&spec.data_dir)?;
    if platform == Platform::Launchd {
        private_dir(&spec.log_dir)?;
    }
    let path = service::install(platform, &spec, &home)?;
    println!("{}", path.display());
    match platform {
        Platform::Systemd => println!(
            "Written, not enabled. To run it: systemctl --user enable --now {}",
            spec.label
        ),
        Platform::Launchd => println!(
            "Written, not loaded. To run it: launchctl load {}",
            path.display()
        ),
    }
    Ok(())
}

#[cfg(test)]
mod cli_tests {
    use super::{Cli, Command, PairingsAction};
    use clap::{CommandFactory, Parser};

    #[test]
    fn the_cli_definition_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn revoke_accepts_the_documented_data_directory_before_the_action() {
        let cli = Cli::try_parse_from([
            "centraid-gateway",
            "pairings",
            "--data-dir",
            "test-gateway",
            "revoke",
            "abcdef12",
        ])
        .expect("the documented revoke invocation parses");
        let Command::Pairings {
            data_dir,
            action: Some(PairingsAction::Revoke { id }),
        } = cli.command
        else {
            panic!("the revoke action is selected");
        };
        assert_eq!(data_dir, std::path::PathBuf::from("test-gateway"));
        assert_eq!(id, "abcdef12");
    }

    #[test]
    fn serve_and_pair_accept_relay_name_and_announce() {
        let cli = Cli::try_parse_from([
            "centraid-gateway",
            "serve",
            "--data-dir",
            "gw",
            "--relay",
            "off",
            "--name",
            "Home NAS",
            "--announce",
            "100.101.102.103:8443",
            "--announce",
            "nas.tailnet.ts.net:8443,203.0.113.1:8443",
        ])
        .expect("serve parses");
        let Command::Serve {
            relay,
            name,
            announce,
            ..
        } = cli.command
        else {
            panic!("serve selected");
        };
        assert_eq!(relay, "off");
        assert_eq!(name.as_deref(), Some("Home NAS"));
        assert_eq!(
            announce,
            vec![
                "100.101.102.103:8443",
                "nas.tailnet.ts.net:8443",
                "203.0.113.1:8443"
            ]
        );

        let pair_cli = Cli::try_parse_from([
            "centraid-gateway",
            "pair",
            "--data-dir",
            "gw",
            "--relay",
            "https://relay.example.com/",
            "--name",
            "Studio Mac",
            "--announce",
            "studio.ts.net:9443",
        ])
        .expect("pair parses");
        let Command::Pair {
            relay,
            name,
            announce,
            ..
        } = pair_cli.command
        else {
            panic!("pair selected");
        };
        assert_eq!(relay.as_deref(), Some("https://relay.example.com/"));
        assert_eq!(name.as_deref(), Some("Studio Mac"));
        assert_eq!(announce, vec!["studio.ts.net:9443"]);
    }

    #[test]
    fn serve_restart_without_flags_preserves_persisted_name_and_announce() {
        let dir = tempfile::tempdir().expect("temp dir");
        let bound: std::net::SocketAddr = "0.0.0.0:8443".parse().expect("socket addr");
        centraid_gateway::server::record_served(
            dir.path(),
            bound,
            Some("Persisted NAS"),
            &["nas.tail1234.ts.net:8443".to_owned()],
        )
        .expect("writes serve.json");

        let (resolved_name, resolved_announce) =
            super::resolve_serve_config(dir.path(), bound.port(), None, &[])
                .expect("resolves persisted config");
        assert_eq!(resolved_name, "Persisted NAS");
        assert_eq!(
            resolved_announce,
            vec!["nas.tail1234.ts.net:8443".to_owned()]
        );

        let (override_name, override_announce) = super::resolve_serve_config(
            dir.path(),
            9443,
            Some("New Name"),
            &["new.ts.net".to_owned()],
        )
        .expect("overrides persisted config");
        assert_eq!(override_name, "New Name");
        assert_eq!(override_announce, vec!["new.ts.net:9443".to_owned()]);
    }
}
