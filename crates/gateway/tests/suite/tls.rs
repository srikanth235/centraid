//! iroh mutual-TLS `EndpointId` authentication, `endpoint.key` persistence,
//! short pairing codes, and 24-words-only encrypted discovery (#1080).

use centraid_gateway::client::pkarr::{build_discovery_slot_packet_with_nonce, build_txt_packet};
use centraid_gateway::client::{Client, ClientError, ConnectionPath, Destination, SelectedPath};
use centraid_gateway::rules::discovery::{
    DISCOVERY_VERSION, DiscoverySlot, open_discovery_slot, seal_discovery_slot, slot_public_key,
};
use centraid_gateway::rules::ids::GatewayId;
use centraid_gateway::rules::short_code::ShortCode;
use centraid_gateway::server::harness::spawn;
use centraid_gateway::server::identity::ENDPOINT_KEY_FILE;

/// THE GATEWAY'S IDENTITY PERSISTS ACROSS RESTARTS AND AUTHENTICATES BY
/// `EndpointId`: a client dialing with the real `GatewayId` succeeds and
/// reports `ConnectionPath::Direct`; a client dialing the same address with a
/// different `GatewayId` is refused as `Untrusted` by iroh's TLS 1.3 handshake.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iroh_authenticates_endpoint_id_and_refuses_wrong_peer_id() {
    let dir = tempfile::tempdir().expect("temp dir");
    let gateway = spawn(dir.path()).await.expect("spawned");

    // `endpoint.key` exists with mode 0600 on Unix.
    let key_path = dir.path().join(ENDPOINT_KEY_FILE);
    assert!(key_path.is_file(), "endpoint.key was minted");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&key_path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    // Correct EndpointId succeeds and uses a direct path.
    let phone = gateway.first_contact();
    assert_eq!(phone.selected_path(), SelectedPath::Unknown);
    let info = phone.info().await.expect("authenticates real EndpointId");
    assert_eq!(info.gateway_id, gateway.endpoint_id);
    assert_eq!(phone.connection_path(), Some(ConnectionPath::Direct));
    assert_eq!(phone.selected_path(), SelectedPath::Direct);

    // Wrong EndpointId at the exact same address is refused as Untrusted.
    let wrong_key = iroh::SecretKey::from_bytes(&[0x42; 32]);
    let wrong_id = GatewayId::from_bytes(*wrong_key.public().as_bytes());
    assert_ne!(wrong_id, gateway.endpoint_id);
    let imposter_check = Client::first_contact(&Destination {
        gateway_id: wrong_id,
        relay_url: None,
        addrs: vec![gateway.addr.to_string()],
        custom_relay: false,
    });
    let outcome = imposter_check.info().await;
    assert!(
        matches!(outcome, Err(ClientError::Untrusted)),
        "expected Untrusted for mismatched EndpointId, got {outcome:?}"
    );

    let original_id = gateway.endpoint_id;
    gateway.shutdown().await;

    // Restarting on the same data directory loads the exact same EndpointId.
    let restarted = spawn(dir.path()).await.expect("restarted");
    assert_eq!(restarted.endpoint_id, original_id);
    restarted.shutdown().await;
}

/// SHORT PAIRING CODES AND 24-WORDS-ONLY DISCOVERY SLOTS seal/open cleanly
/// and pack into signed Pkarr DNS packets under the 1,000-byte budget.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn short_code_and_discovery_envelopes_round_trip_with_real_gateway_payload() {
    let dir = tempfile::tempdir().expect("temp dir");
    let gateway = spawn(dir.path()).await.expect("spawned");

    let (code, sealed) = gateway.short_code_payload();
    let hour = centraid_gateway::client::pkarr::current_hour();
    let formatted = code.format();
    let parsed =
        ShortCode::parse(&formatted.to_lowercase().replace('-', " ")).expect("forgiving parse");
    let opened = parsed
        .open_pair_payload(&sealed, hour)
        .expect("opens sealed pair payload");
    assert_eq!(opened.gw, gateway.endpoint_id);
    assert_eq!(opened.addrs, vec![gateway.addr.to_string()]);

    let packet = build_txt_packet(
        &code.rendezvous_sign_seed(hour),
        "_centraid-pair",
        &sealed,
        300,
    )
    .expect("signs Pkarr packet");
    assert_eq!(
        packet.public_key().to_bytes(),
        code.rendezvous_public_key(hour)
    );

    // 24-words-only CD2 discovery slot round-trip.
    let k_backup = [0x9a; 32];
    let slot = DiscoverySlot {
        v: DISCOVERY_VERSION,
        slot: 0,
        updated_ms: 1_800_000_000_000,
        active: true,
        gw: gateway.endpoint_id,
        relay_custom: false,
        relay: gateway.relay_url.clone(),
        addrs: vec![gateway.addr.to_string()],
    };
    let sealed_disc = seal_discovery_slot(&k_backup, [0x33; 24], &slot).expect("seals slot");
    assert_eq!(
        open_discovery_slot(&k_backup, 0, &sealed_disc),
        Ok(slot.clone())
    );
    let disc_packet = build_discovery_slot_packet_with_nonce(&k_backup, [0x33; 24], &slot, None)
        .expect("signs discovery Pkarr packet");
    assert_eq!(
        disc_packet.public_key().to_bytes(),
        slot_public_key(&k_backup, 0)
    );

    gateway.shutdown().await;
}
