//! End-to-end tests for:
//! 1. Per-gateway blind Pkarr discovery slots (`CD2`) + `PutDiscoveryPacket` RPC +
//!    hourly gateway re-announcement of a backdated `SignedPacket` without any
//!    signing or decryption key.
//! 2. Client-generated bearer `token_hash` + status-aware exact retry for
//!    `PairKind::Secret`, `PairKind::Claim`, and `PairKind::Read`.

use centraid_gateway::client::pkarr::{
    build_discovery_slot_packet_with_nonce, pkarr_client_with_relays, resolve_all_discovery_slots,
    resolve_discovery_slot,
};
use centraid_gateway::client::{ClientError, generate_token};
use centraid_gateway::rules::code::Refusal;
use centraid_gateway::rules::discovery::{DISCOVERY_VERSION, DiscoverySlot};
use centraid_gateway::rules::ids::VaultId;
use centraid_gateway::rules::signing::{sign_claim, sign_pair, sign_read};
use centraid_gateway::rules::wire::{ClaimBody, PairKind, PairRequest, ReadBody, SecretBody};
use centraid_gateway::server::harness::{LocalPkarrRelay, pair_read, pair_secret, spawn};
use centraid_gateway::server::sweeps::republish_discovery_once;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn backdated_discovery_packet_reannounced_without_keys_is_resolved_by_fresh_reader() {
    let dir = tempfile::tempdir().expect("temp dir");
    let gateway = spawn(dir.path()).await.expect("spawned");
    let key = ed25519_dalek::SigningKey::from_bytes(&[0x31; 32]);
    let vault = VaultId::from_bytes(key.verifying_key().to_bytes());
    let paired = pair_secret(
        &gateway.first_contact(),
        &key,
        "phone-a",
        gateway.mint_pairing_secret(),
    )
    .await
    .expect("pairs");
    let writer = gateway.client(paired.token);

    // Read-only token must be refused when uploading a discovery packet.
    let read_grant = pair_read(&gateway.first_contact(), &key, "reader")
        .await
        .expect("read grant");
    let reader_client = gateway.client(read_grant.token);

    let k_backup = [0x88; 32];
    let slot = DiscoverySlot {
        v: DISCOVERY_VERSION,
        slot: 0,
        updated_ms: 1_800_000_000_000,
        active: true,
        gw: gateway.endpoint_id,
        relay_custom: true,
        relay: Some("https://relay.example.com/".to_owned()),
        addrs: vec![gateway.addr.to_string()],
    };

    // Build a backdated SignedPacket (2 hours in the past) on the phone.
    let two_hours_ago_us = pkarr::Timestamp::now()
        .as_u64()
        .saturating_sub(2 * 3_600 * 1_000_000);
    let backdated_ts = pkarr::Timestamp::from(two_hours_ago_us);
    let packet =
        build_discovery_slot_packet_with_nonce(&k_backup, [0x42; 24], &slot, Some(backdated_ts))
            .expect("builds backdated CD2 packet");
    let raw_bytes = packet.as_bytes().to_vec();

    // Read-only token is refused Unauthorized.
    assert!(matches!(
        reader_client
            .put_discovery_packet(&vault, 0, raw_bytes.clone())
            .await,
        Err(ClientError::Refused(Refusal::Unauthorized))
    ));

    // Frozen vault is refused Frozen.
    gateway
        .shared()
        .rules(|gw| gw.freeze(&vault, gateway.shared().now()))
        .expect("freezes");
    assert!(matches!(
        writer
            .put_discovery_packet(&vault, 0, raw_bytes.clone())
            .await,
        Err(ClientError::Refused(Refusal::Frozen { .. }))
    ));
    gateway
        .shared()
        .rules(|gw| gw.unfreeze(&vault, gateway.shared().now()))
        .expect("unfreezes");

    assert!(matches!(
        writer
            .put_discovery_packet(&vault, 1, raw_bytes.clone())
            .await,
        Err(ClientError::Refused(Refusal::BadRequest))
    ));

    // Writer uploads the opaque SignedPacket bytes to the gateway.
    writer
        .put_discovery_packet(&vault, 0, raw_bytes)
        .await
        .expect("stores discovery packet");

    // Spin up a fresh local Pkarr relay (simulating DHT expiry) and have the
    // gateway re-announce stored packets WITHOUT any signing or decryption key.
    let relay = tokio::task::spawn_blocking(LocalPkarrRelay::spawn)
        .await
        .expect("spawns local pkarr relay");
    let gw_pkarr = pkarr_client_with_relays(&[relay.url.as_str()]).expect("gw pkarr client");
    let count = republish_discovery_once(gateway.shared(), &gw_pkarr)
        .await
        .expect("republishes");
    assert_eq!(count, 1);

    // A brand new reader with ONLY `k_backup` resolves and decrypts the slot.
    let reader_pkarr = pkarr_client_with_relays(&[relay.url.as_str()]).expect("reader pkarr");
    let resolved = resolve_discovery_slot(&k_backup, 0, &reader_pkarr)
        .await
        .expect("resolves slot");
    assert_eq!(resolved, Some(slot.clone()));

    let all = resolve_all_discovery_slots(&k_backup, &reader_pkarr)
        .await
        .expect("resolves all slots");
    assert_eq!(all, vec![slot]);

    let _ = tokio::task::spawn_blocking(move || drop(relay)).await;
    gateway.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_aware_exact_retry_for_secret_claim_and_read() {
    let dir = tempfile::tempdir().expect("temp dir");
    let gateway = spawn(dir.path()).await.expect("spawned");
    let key = ed25519_dalek::SigningKey::from_bytes(&[0x55; 32]);
    let vault = VaultId::from_bytes(key.verifying_key().to_bytes());
    let client = gateway.first_contact();

    // 1. PairKind::Secret exact retry while active -> Paired without bumping epoch.
    let secret = gateway.mint_pairing_secret();
    let nonce1 = client.nonce().await.expect("nonce").nonce;
    let tok1 = generate_token().expect("token");
    let th1 = tok1.hash();
    let secret_req = PairRequest {
        vault_id: vault,
        label: "phone-1".to_owned(),
        kind: PairKind::Secret,
        nonce: nonce1,
        token_hash: th1,
        secret: Some(SecretBody {
            secret,
            signature: sign_pair(&key, &gateway.gateway_id, &secret, &nonce1, &th1),
        }),
        claim: None,
        read: None,
    };
    let first = client.pair(&secret_req).await.expect("first secret pair");
    assert_eq!(first.epoch, 1);
    assert_eq!(first.token_hash, th1);

    let retry = client
        .pair(&secret_req)
        .await
        .expect("exact retry of active secret pair succeeds");
    assert_eq!(retry, first);

    // 2. PairKind::Read exact retry while active -> Paired(epoch=0).
    let nonce_r = client.nonce().await.expect("nonce").nonce;
    let tok_r = generate_token().expect("token");
    let th_r = tok_r.hash();
    let read_req = PairRequest {
        vault_id: vault,
        label: "restore-reader".to_owned(),
        kind: PairKind::Read,
        nonce: nonce_r,
        token_hash: th_r,
        secret: None,
        claim: None,
        read: Some(ReadBody {
            signature: sign_read(&key, &gateway.gateway_id, &nonce_r, &th_r),
        }),
    };
    let read_first = client.pair(&read_req).await.expect("read grant");
    assert_eq!(read_first.epoch, 0);
    let read_retry = client.pair(&read_req).await.expect("read exact retry");
    assert_eq!(read_retry, read_first);

    // 3. PairKind::Claim (epoch 2) supersedes tok1 and tok_r.
    let nonce2 = client.nonce().await.expect("nonce").nonce;
    let tok2 = generate_token().expect("token");
    let th2 = tok2.hash();
    let claim_req = PairRequest {
        vault_id: vault,
        label: "phone-2".to_owned(),
        kind: PairKind::Claim,
        nonce: nonce2,
        token_hash: th2,
        secret: None,
        claim: Some(ClaimBody {
            epoch: 2,
            head_seen: None,
            signature: sign_claim(&key, &gateway.gateway_id, 2, None, &nonce2, &th2),
        }),
        read: None,
    };
    let claim_first = client.pair(&claim_req).await.expect("claim epoch 2");
    assert_eq!(claim_first.epoch, 2);
    assert_eq!(claim_first.token_hash, th2);

    // Exact retry of active claim -> Paired(epoch=2) without bumping writer_epoch.
    let claim_retry = client.pair(&claim_req).await.expect("claim exact retry");
    assert_eq!(claim_retry, claim_first);

    // Exact retry of superseded secret_req -> Refusal::Moved with standing claim (epoch 2).
    match client.pair(&secret_req).await {
        Err(ClientError::Refused(Refusal::Moved { epoch, claim })) => {
            assert_eq!(epoch, 2);
            assert_eq!(claim.epoch, 2);
            assert_eq!(claim.token_hash, th2);
        }
        other => panic!("expected Moved for superseded secret pair retry, got {other:?}"),
    }

    // Exact retry of superseded read_req -> Refusal::Moved with standing claim.
    assert!(matches!(
        client.pair(&read_req).await,
        Err(ClientError::Refused(Refusal::Moved { epoch: 2, .. }))
    ));

    // 4. Operator-revoking tok2 causes exact retry of claim_req -> Refusal::Unauthorized.
    let revoked = gateway
        .shared()
        .rules(|gw| gw.revoke_hash(&th2))
        .expect("operator revokes token");
    assert!(revoked);
    assert!(matches!(
        client.pair(&claim_req).await,
        Err(ClientError::Refused(Refusal::Unauthorized))
    ));

    gateway.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runtime_incarnation_is_stable_until_restart_even_when_the_signed_head_is_unchanged() {
    use centraid_gateway::rules::bundle::Frame;
    use centraid_gateway::rules::ids::Name;
    use centraid_gateway::rules::signing::{HeadFields, sign_head};
    use centraid_gateway::rules::wire::SetHead;

    let dir = tempfile::tempdir().expect("gateway directory");
    let gateway = spawn(dir.path()).await.expect("gateway");
    let first = gateway.first_contact().info().await.expect("initial Info");
    assert_eq!(
        gateway
            .first_contact()
            .info()
            .await
            .expect("another connection")
            .incarnation,
        first.incarnation
    );
    let key = ed25519_dalek::SigningKey::from_bytes(&[0x81; 32]);
    let vault = VaultId::from_bytes(key.verifying_key().to_bytes());
    let paired = pair_secret(
        &gateway.first_contact(),
        &key,
        "phone",
        gateway.mint_pairing_secret(),
    )
    .await
    .expect("paired");
    let phone = gateway.client(paired.token);
    let root = Name::from_bytes([0x82; 32]);
    let frame = Frame::of(root, vec![0x83; 256]);
    phone.bundle(&vault, &[frame]).await.expect("root object");
    let fields = HeadFields {
        epoch: paired.epoch,
        generation: 1,
        writes: 1,
        taken_at_ms: gateway.shared().now(),
        manifest: root,
        prev: None,
    };
    let head = phone
        .set_head(
            &vault,
            &SetHead {
                generation: fields.generation,
                writes: fields.writes,
                taken_at_ms: fields.taken_at_ms,
                name: root,
                prev: None,
                signature: sign_head(&key, &gateway.gateway_id, &fields),
            },
        )
        .await
        .expect("signed head");
    gateway.advance_clock(60_000);
    assert_eq!(
        phone.info().await.expect("Info after writes").incarnation,
        first.incarnation
    );
    drop(phone);
    gateway.shutdown().await;

    let reopened = spawn(dir.path()).await.expect("restarted gateway");
    let phone = reopened.client(paired.token);
    let next = phone.info().await.expect("restarted Info");
    assert_eq!(next.gateway_id, first.gateway_id);
    assert_ne!(next.incarnation, first.incarnation);
    assert_eq!(
        phone.head(&vault).await.expect("preserved signed head"),
        head
    );
    assert_eq!(
        reopened
            .first_contact()
            .info()
            .await
            .expect("stable restarted Info")
            .incarnation,
        next.incarnation
    );
    reopened.shutdown().await;
}
