//! THE CLIENT'S IROH QUIC TRANSPORT, AGAINST REAL SOCKETS AND A LOCAL RELAY (#1209, spec §4, G4).
//!
//! Direct UDP/QUIC and relayed QUIC via a real local `iroh-relay` server;
//! connection reuse across requests; retries bounded by count for idempotent
//! calls; `BUSY` honoured with its `retry_after_ms`; typed `Reach`; and
//! `ConnectionPath::Direct` vs `ConnectionPath::Relayed`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use centraid_gateway::client::{
    Client, ClientError, ConnectionPath, Destination, Limits, Reach, SelectedPath,
};
use centraid_gateway::rules::bundle::Frame;
use centraid_gateway::rules::code::{Refusal, RefusalBody};
use centraid_gateway::rules::ids::{GatewayId, Name, Token, VaultId};
use centraid_gateway::rules::wire::{Info, Missing, RpcOp, RpcResponse};
use centraid_gateway::server::harness::{Spawned, pair_secret, spawn, spawn_relayed};
use centraid_gateway::server::identity::Identity;
use centraid_gateway::server::rpc::{read_request_header, write_response_header};
use centraid_gateway::server::serve::{Cable, GatewayEndpoint, RelayConfig, run_custom};

async fn paired(gateway: &Spawned) -> (VaultId, Client, Token) {
    let key = ed25519_dalek::SigningKey::from_bytes(&[61; 32]);
    let paired = pair_secret(
        &gateway.first_contact(),
        &key,
        "a phone",
        gateway.mint_pairing_secret(),
    )
    .await
    .expect("pairs");
    (
        VaultId::from_bytes(key.verifying_key().to_bytes()),
        gateway.client(paired.token),
        paired.token,
    )
}

fn frame(label: &str) -> Frame {
    let name = Name::from_bytes(blake3::derive_key("transport name", label.as_bytes()));
    Frame::of(name, blake3::hash(label.as_bytes()).as_bytes().repeat(8))
}

/// An address nothing listens on.
fn dead_address() -> String {
    let sock = std::net::UdpSocket::bind("127.0.0.1:0").expect("binds");
    sock.local_addr().expect("addr").to_string()
}

/// DIRECT QUIC PATH: many calls ride one QUIC connection and report
/// `ConnectionPath::Direct`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_quic_reuses_one_connection_and_reports_direct_path() {
    let dir = tempfile::tempdir().expect("temp dir");
    let gateway = spawn(dir.path()).await.expect("spawned");
    let (vault, phone, _) = paired(&gateway).await;
    let accepted_before = gateway.cable().connections();

    let one = frame("over direct iroh quic");
    assert_eq!(
        phone
            .bundle(&vault, std::slice::from_ref(&one))
            .await
            .expect("stores")
            .stored(),
        1
    );
    assert_eq!(
        phone.get(&vault, &one.name, None).await.expect("reads"),
        one.bytes
    );
    assert_eq!(
        phone.fetch(&vault, &[one.name]).await.expect("fetches")[0].bytes,
        one.bytes
    );
    assert!(
        phone
            .exists(&vault, &[one.name])
            .await
            .expect("exists")
            .is_empty()
    );
    assert_eq!(phone.dials(), 1, "one QUIC connection for all RPCs");
    assert_eq!(gateway.cable().connections() - accepted_before, 1);
    assert_eq!(phone.connection_path(), Some(ConnectionPath::Direct));
    assert_eq!(phone.selected_path(), SelectedPath::Direct);

    gateway.shutdown().await;
}

/// REAL RELAYED QUIC PATH: a gateway and a phone with IP transports cleared
/// communicate end-to-end through a real local `iroh-relay` server and report
/// `ConnectionPath::Relayed`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn relayed_quic_works_through_local_iroh_relay_and_reports_relayed_path() {
    let mut relay_cfg = iroh_relay::server::testing::server_config();
    if let Some(relay) = relay_cfg.relay.as_mut() {
        relay.tls = None;
    }
    relay_cfg.quic = None;
    let relay_server = iroh_relay::server::Server::spawn(relay_cfg)
        .await
        .expect("spawn local iroh-relay");
    let relay_addr = relay_server.http_addr().expect("relay http addr");
    let relay_url = format!("http://{relay_addr}");

    let dir = tempfile::tempdir().expect("temp dir");
    let gateway = spawn_relayed(dir.path(), relay_url.clone())
        .await
        .expect("spawned relayed gateway");

    let dest = Destination {
        gateway_id: gateway.endpoint_id,
        relay_url: Some(relay_url),
        addrs: Vec::new(),
        custom_relay: true,
    };
    let first = Client::first_contact(&dest);
    assert_eq!(first.selected_path(), SelectedPath::Unknown);
    first.set_relay_only(true);
    let info = first.info().await.expect("info over relay");
    assert_eq!(info.gateway_id, gateway.endpoint_id);
    assert_eq!(first.connection_path(), Some(ConnectionPath::Relayed));
    assert_eq!(first.selected_path(), SelectedPath::CustomRelay);

    let key = ed25519_dalek::SigningKey::from_bytes(&[77; 32]);
    let vault = VaultId::from_bytes(key.verifying_key().to_bytes());
    let paired = pair_secret(&first, &key, "Relayed phone", gateway.mint_pairing_secret())
        .await
        .expect("pairs over relay");

    let phone = Client::new(&dest, paired.token);
    phone.set_relay_only(true);
    let f = frame("through local relay");
    assert_eq!(
        phone
            .bundle(&vault, std::slice::from_ref(&f))
            .await
            .expect("bundle over relay")
            .stored(),
        1
    );
    assert_eq!(
        phone
            .get(&vault, &f.name, None)
            .await
            .expect("get over relay"),
        f.bytes
    );
    assert_eq!(phone.connection_path(), Some(ConnectionPath::Relayed));
    assert_eq!(phone.selected_path(), SelectedPath::CustomRelay);

    gateway.shutdown().await;
    let _ = relay_server.shutdown().await;
}

/// A gateway whose stream resets immediately after reading the request header:
/// simulates a dropped link under a request.
async fn flaky() -> (Destination, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let dir = tempfile::tempdir().expect("temp dir");
    let identity = Identity::load_or_mint(dir.path()).expect("identity");
    let cable = Arc::new(Cable::default());
    let endpoint = GatewayEndpoint::bind(
        identity.secret_key().clone(),
        Some("127.0.0.1:0".parse().expect("addr")),
        RelayConfig::Off,
        Arc::clone(&cable),
    )
    .await
    .expect("binds");
    let addrs: Vec<String> = endpoint
        .local_addrs()
        .iter()
        .map(ToString::to_string)
        .collect();
    let dest = Destination {
        gateway_id: identity.gateway_id(),
        relay_url: None,
        addrs,
        custom_relay: false,
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let handler_cable = Arc::clone(&cable);
    let handler = Arc::new(move |mut send: iroh::endpoint::SendStream, mut recv| {
        let seen = Arc::clone(&seen);
        let cable = Arc::clone(&handler_cable);
        async move {
            if read_request_header(&mut recv, &cable).await.is_ok() {
                seen.fetch_add(1, Ordering::SeqCst);
                let _ = send.reset(iroh::endpoint::VarInt::from_u32(1));
            }
        }
    });
    let task = tokio::spawn(async move {
        let _keep = dir;
        let _ = run_custom(endpoint, handler, std::future::pending()).await;
    });
    (dest, calls, task)
}

/// A DROPPED CONNECTION ON AN IDEMPOTENT CALL RETRIES AT MOST THREE TIMES:
/// four calls for `exists` (the call and its three repeats) and then
/// `Unreachable`; a non-idempotent call (`revoke`) is sent once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_connection_retries_an_idempotent_call_three_times_and_no_more() {
    let (dest, calls, task) = flaky().await;
    let vault = VaultId::from_bytes([3; 32]);
    let name = Name::from_bytes([4; 32]);
    let phone = Client::new(&dest, Token::from_bytes([5; 32]));
    let outcome = phone.exists(&vault, &[name]).await;
    assert!(
        matches!(outcome, Err(ClientError::Unreachable(_))),
        "{outcome:?}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        4,
        "the call and three repeats"
    );
    assert_eq!(phone.retries(), 3);

    let before = calls.load(Ordering::SeqCst);
    let outcome = phone.revoke(&vault).await;
    assert!(
        matches!(outcome, Err(ClientError::Unreachable(_))),
        "{outcome:?}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst) - before,
        1,
        "a revoke may have reached the gateway, so it is sent once"
    );
    assert_eq!(phone.retries(), 3, "no retry was spent on it");
    task.abort();
}

/// A gateway that answers `BUSY` for the first `busy` calls of `exists`.
async fn busy_gateway(
    busy: usize,
    retry_after_ms: u64,
) -> (Destination, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let dir = tempfile::tempdir().expect("temp dir");
    let identity = Identity::load_or_mint(dir.path()).expect("identity");
    let cable = Arc::new(Cable::default());
    let endpoint = GatewayEndpoint::bind(
        identity.secret_key().clone(),
        Some("127.0.0.1:0".parse().expect("addr")),
        RelayConfig::Off,
        Arc::clone(&cable),
    )
    .await
    .expect("binds");
    let addrs: Vec<String> = endpoint
        .local_addrs()
        .iter()
        .map(ToString::to_string)
        .collect();
    let dest = Destination {
        gateway_id: identity.gateway_id(),
        relay_url: None,
        addrs,
        custom_relay: false,
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let handler_cable = Arc::clone(&cable);
    let handler = Arc::new(move |mut send, mut recv| {
        let seen = Arc::clone(&seen);
        let cable = Arc::clone(&handler_cable);
        async move {
            if read_request_header(&mut recv, &cable).await.is_err() {
                return;
            }
            let resp = if seen.fetch_add(1, Ordering::SeqCst) < busy {
                RpcResponse::Refused {
                    refusal: Box::new(RefusalBody::of(&Refusal::Busy { retry_after_ms }, 1)),
                }
            } else {
                RpcResponse::Ok {
                    body: Some(serde_json::to_value(Missing { missing: vec![] }).expect("json")),
                }
            };
            let _ = write_response_header(&mut send, &cable, &resp).await;
            let _ = send.finish();
        }
    });
    let task = tokio::spawn(async move {
        let _keep = dir;
        let _ = run_custom(endpoint, handler, std::future::pending()).await;
    });
    (dest, calls, task)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn busy_is_honoured_with_its_retry_after_and_counted() {
    let (dest, calls, task) = busy_gateway(2, 1_234).await;
    let phone = Client::new(&dest, Token::from_bytes([5; 32]));
    phone.set_limits(Limits {
        busy_cap: Duration::ZERO,
        ..Limits::default()
    });
    let vault = VaultId::from_bytes([3; 32]);
    let missing = phone
        .exists(&vault, &[Name::from_bytes([4; 32])])
        .await
        .expect("served after two BUSY answers");
    assert!(missing.is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(phone.busy_waits(), vec![1_234, 1_234]);
    assert_eq!(phone.retries(), 2);
    task.abort();

    let (dest, calls, task) = busy_gateway(usize::MAX, 50).await;
    let phone = Client::new(&dest, Token::from_bytes([5; 32]));
    phone.set_limits(Limits {
        busy_cap: Duration::ZERO,
        ..Limits::default()
    });
    let outcome = phone.exists(&vault, &[Name::from_bytes([4; 32])]).await;
    let error = outcome.expect_err("busy to the end");
    assert_eq!(error.reach(), Reach::Busy, "{error:?}");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        4,
        "the call and three retries"
    );
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reach_is_typed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let gateway = spawn(dir.path()).await.expect("spawned");
    let (vault, phone, token) = paired(&gateway).await;
    assert_eq!(
        phone.reach(Some(&vault)).await,
        Reach::Ok,
        "paired, no head yet"
    );

    let stranger = Client::new(&gateway.destination(), Token::from_bytes([0xee; 32]));
    assert_eq!(stranger.reach(Some(&vault)).await, Reach::PairAgain);

    let wrong_key = iroh::SecretKey::from_bytes(&[0x11; 32]);
    let wrong_id = GatewayId::from_bytes(*wrong_key.public().as_bytes());
    let wrong_peer = Client::first_contact(&Destination {
        gateway_id: wrong_id,
        relay_url: None,
        addrs: vec![gateway.addr.to_string()],
        custom_relay: false,
    });
    assert_eq!(wrong_peer.reach(None).await, Reach::Untrusted);

    let nowhere = Client::new(
        &Destination {
            gateway_id: gateway.endpoint_id,
            relay_url: None,
            addrs: vec![dead_address()],
            custom_relay: false,
        },
        token,
    );
    nowhere.set_limits(Limits {
        header: Duration::from_millis(300),
        ..Limits::default()
    });
    assert_eq!(nowhere.reach(Some(&vault)).await, Reach::Unreachable);
    gateway.shutdown().await;

    // An older gateway, played by a stub.
    let dir = tempfile::tempdir().expect("temp dir");
    let identity = Identity::load_or_mint(dir.path()).expect("identity");
    let cable = Arc::new(Cable::default());
    let endpoint = GatewayEndpoint::bind(
        identity.secret_key().clone(),
        Some("127.0.0.1:0".parse().expect("addr")),
        RelayConfig::Off,
        Arc::clone(&cable),
    )
    .await
    .expect("binds");
    let addrs: Vec<String> = endpoint
        .local_addrs()
        .iter()
        .map(ToString::to_string)
        .collect();
    let gw_id = identity.gateway_id();
    let handler_cable = Arc::clone(&cable);
    let handler = Arc::new(move |mut send, mut recv| {
        let cable = Arc::clone(&handler_cable);
        async move {
            if let Ok(req) = read_request_header(&mut recv, &cable).await
                && matches!(req.op, RpcOp::Info)
            {
                let resp = RpcResponse::Ok {
                    body: Some(
                        serde_json::to_value(Info {
                            gateway_id: gw_id,
                            incarnation: centraid_gateway::rules::ids::Incarnation::from_bytes(
                                [9; 16],
                            ),
                            protocol: 0,
                            time_ms: 1,
                            label: None,
                        })
                        .expect("json"),
                    ),
                };
                let _ = write_response_header(&mut send, &cable, &resp).await;
                let _ = send.finish();
            }
        }
    });
    let server = tokio::spawn(run_custom(endpoint, handler, std::future::pending()));
    let old = Client::first_contact(&Destination {
        gateway_id: gw_id,
        relay_url: None,
        addrs,
        custom_relay: false,
    });
    assert_eq!(old.reach(None).await, Reach::TooOld);
    server.abort();

    for (error, reach) in [
        (ClientError::Unreachable(String::new()), Reach::Unreachable),
        (ClientError::Untrusted, Reach::Untrusted),
        (ClientError::Unverified("the head"), Reach::Untrusted),
        (
            ClientError::GatewayTooOld {
                found: 0,
                required: 1,
            },
            Reach::TooOld,
        ),
        (ClientError::NoToken, Reach::PairAgain),
        (
            ClientError::Refused(Refusal::Unauthorized),
            Reach::PairAgain,
        ),
        (
            ClientError::Refused(Refusal::Frozen { since_ms: 1 }),
            Reach::Frozen,
        ),
        (
            ClientError::Refused(Refusal::Busy { retry_after_ms: 1 }),
            Reach::Busy,
        ),
        (
            ClientError::Refused(Refusal::NotFound { name: None }),
            Reach::Ok,
        ),
        (ClientError::Damaged(String::new()), Reach::Ok),
    ] {
        assert_eq!(error.reach(), reach, "{error:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bounded_get_rejects_the_header_before_reading_an_absent_body() {
    let dir = tempfile::tempdir().expect("gateway directory");
    let identity = Identity::load_or_mint(dir.path()).expect("identity");
    let cable = Arc::new(Cable::default());
    let endpoint = GatewayEndpoint::bind(
        identity.secret_key().clone(),
        Some("127.0.0.1:0".parse().expect("address")),
        RelayConfig::Off,
        Arc::clone(&cable),
    )
    .await
    .expect("endpoint");
    let destination = Destination {
        gateway_id: identity.gateway_id(),
        relay_url: None,
        addrs: endpoint
            .local_addrs()
            .iter()
            .map(ToString::to_string)
            .collect(),
        custom_relay: false,
    };
    let attempts = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&attempts);
    let handler = Arc::new(move |mut send, mut recv| {
        let cable = Arc::clone(&cable);
        let observed = Arc::clone(&observed);
        async move {
            let request = read_request_header(&mut recv, &cable)
                .await
                .expect("request");
            assert!(matches!(request.op, RpcOp::Get { .. }));
            observed.fetch_add(1, Ordering::Relaxed);
            write_response_header(
                &mut send,
                &cable,
                &RpcResponse::Object {
                    size: 4 * 1024 * 1024,
                    total_size: 4 * 1024 * 1024,
                    digest: None,
                    partial: false,
                },
            )
            .await
            .expect("oversize header");
            send.finish().expect("no object body");
        }
    });
    let server = tokio::spawn(run_custom(endpoint, handler, std::future::pending()));
    let phone = Client::new(&destination, Token::from_bytes([0x73; 32]));
    assert!(matches!(
        phone.get_bounded(&VaultId::from_bytes([0x74; 32]), &Name::from_bytes([0x75; 32]), 128 * 1024).await,
        Err(ClientError::Protocol(message)) if message.contains("read limit")
    ));
    assert_eq!(attempts.load(Ordering::Relaxed), 1);
    server.abort();
}
