//! A phone pairs from a v3 QR payload or short pairing code, keeps its
//! [`Destination`], and hears pairing events with safety lines (#1080).

use centraid_gateway::client::{Client, ClientError, Destination};
use centraid_gateway::rules::code::Refusal;
use centraid_gateway::rules::ids::{Name, VaultId};
use centraid_gateway::rules::payload::PairPayload;
use centraid_gateway::rules::wire::PairKind;
use centraid_gateway::server::harness::{pair_secret, put, spawn};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_pairs_from_the_text_of_a_v3_qr_and_short_code() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let gateway = spawn(dir.path()).await.expect("spawned");
    gateway.shared().set_label("Backups Box".to_owned());

    // What `pair` prints, and what the camera reads back.
    let printed = gateway.pair_payload().to_json();
    let payload = PairPayload::parse(&printed).expect("the QR's text parses");
    assert_eq!(payload.v, 3);
    assert_eq!(payload.gw, gateway.gateway_id);
    assert_eq!(payload.label.as_deref(), Some("Backups Box"));

    let phone = Client::from_payload(&payload);
    let info = phone.info().await.expect("the gateway answers");
    assert_eq!(info.gateway_id, payload.gw, "the QR and the gateway agree");
    assert_eq!(info.label.as_deref(), Some("Backups Box"));

    let identity = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
    let vault = VaultId::from_bytes(identity.verifying_key().to_bytes());
    let paired = pair_secret(&phone, &identity, "Ada's phone", payload.secret)
        .await
        .expect("pairs");
    assert_eq!((paired.epoch, paired.gateway_id), (1, payload.gw));

    // What the ledger keeps, and a later contact authenticating the same EndpointId.
    let destination = Destination::from_payload(&payload);
    assert_eq!(destination.gateway_id, gateway.endpoint_id);
    let later = Client::new(&destination, paired.token);
    let state = later.head_state(&vault, &payload.gw).await.expect("reads");
    assert_eq!((state.epoch, state.head), (1, None));

    // The same secret, again: spent.
    assert!(matches!(
        pair_secret(
            &Client::from_payload(&payload),
            &ed25519_dalek::SigningKey::from_bytes(&[4; 32]),
            "",
            payload.secret
        )
        .await,
        Err(ClientError::Refused(Refusal::Unauthorized))
    ));

    // Upload and read back over the paired iroh QUIC client.
    let sealed = b"a sealed part uploaded over iroh QUIC".to_vec();
    let name = Name::from_bytes([0x42; 32]);
    let digest = centraid_gateway::rules::ids::Digest::of(&sealed);
    let result = put(&later, &vault, &name, &digest, sealed.clone())
        .await
        .expect("stores");
    assert_eq!(
        result,
        centraid_gateway::rules::wire::FrameResult::Stored { name }
    );
    let stored = later.get(&vault, &name, None).await.expect("reads back");
    assert_eq!(stored, sealed);
    assert!(
        later
            .exists(&vault, &[name])
            .await
            .expect("exists")
            .is_empty()
    );

    // Pair a second vault via short code envelope.
    let (code, sealed_payload) = gateway.short_code_payload();
    let opened = code
        .open_pair_payload(
            &sealed_payload,
            centraid_gateway::client::pkarr::current_hour(),
        )
        .expect("opens");
    let second_key = ed25519_dalek::SigningKey::from_bytes(&[6; 32]);
    let second_paired = pair_secret(
        &Client::from_payload(&opened),
        &second_key,
        "Second phone",
        opened.secret,
    )
    .await
    .expect("pairs via short code");
    assert_eq!(second_paired.epoch, 1);

    gateway.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_landed_pairing_is_announced_with_its_safety_line() {
    use std::sync::{Arc, Mutex};

    use centraid_gateway::server::harness::spawn_with;
    use centraid_gateway::server::{Event, report};

    let heard: Arc<Mutex<Vec<Event>>> = Arc::default();
    let ear = Arc::clone(&heard);
    let dir = tempfile::tempdir().expect("a temp dir");
    let gateway = spawn_with(
        dir.path(),
        Some(Arc::new(move |event: &Event| {
            ear.lock().expect("the ear").push(event.clone());
        })),
    )
    .await
    .expect("spawned");
    let payload = gateway.pair_payload();
    let identity = ed25519_dalek::SigningKey::from_bytes(&[5; 32]);
    let vault = VaultId::from_bytes(identity.verifying_key().to_bytes());
    pair_secret(
        &Client::from_payload(&payload),
        &identity,
        "Ada's phone",
        payload.secret,
    )
    .await
    .expect("pairs");
    let events = heard.lock().expect("the ear").clone();
    assert_eq!(
        events,
        vec![Event::Paired {
            vault,
            kind: PairKind::Secret,
            epoch: 1,
            label: "Ada's phone".to_owned(),
        }]
    );
    let lines = report::event_lines(&events[0], &gateway.gateway_id);
    assert_eq!(lines[1], report::safety_line(&vault, &gateway.gateway_id));
    gateway.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_photographer_pairing_their_own_vault_is_visible() {
    use std::sync::{Arc, Mutex};

    use centraid_gateway::server::harness::spawn_with;
    use centraid_gateway::server::{Event, report};

    let heard: Arc<Mutex<Vec<Event>>> = Arc::default();
    let ear = Arc::clone(&heard);
    let dir = tempfile::tempdir().expect("a temp dir");
    let gateway = spawn_with(
        dir.path(),
        Some(Arc::new(move |event: &Event| {
            ear.lock().expect("the ear").push(event.clone());
        })),
    )
    .await
    .expect("spawned");
    let payload = gateway.pair_payload();
    let phone = || Client::from_payload(&payload);
    let photographer = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
    let member = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);

    pair_secret(&phone(), &photographer, "photographer", payload.secret)
        .await
        .expect("the photographer pairs their own vault");
    assert!(
        matches!(
            pair_secret(&phone(), &member, "member", payload.secret).await,
            Err(ClientError::Refused(Refusal::Unauthorized))
        ),
        "the member's own pairing is refused: the code is spent"
    );

    let strangers_vault = VaultId::from_bytes(photographer.verifying_key().to_bytes());
    let events = heard.lock().expect("the ear").clone();
    assert_eq!(
        events,
        vec![Event::Paired {
            vault: strangers_vault,
            kind: PairKind::Secret,
            epoch: 1,
            label: "photographer".to_owned(),
        }],
        "the console heard the stranger pair"
    );
    let lines = report::event_lines(&events[0], &gateway.gateway_id);
    assert!(lines[1].starts_with("safety    "), "{lines:?}");
    gateway.shutdown().await;
}
