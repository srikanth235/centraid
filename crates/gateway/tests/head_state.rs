//! `head_state` TRUSTS NOTHING A GATEWAY SAYS ABOUT THE EPOCH (#1191, C6).
//!
//! The client verifies the head's signature and the standing claim's against
//! the vault's key and the gateway id the phone learned at pairing, and only
//! then takes the greater epoch. A stub gateway answers `Head` with a genuine
//! signed head and claim, and then with each field lied about in turn, and the
//! wrong gateway's id, and the wrong vault: every lie is a typed `Unverified`,
//! the genuine answer is believed.

use std::sync::{Arc, Mutex};

use centraid_gateway::client::{Client, ClientError, Destination};
use centraid_gateway::rules::ids::{GatewayId, Name, Nonce, Signature, Token, TokenHash, VaultId};
use centraid_gateway::rules::signing::{HeadFields, sign_claim, sign_head};
use centraid_gateway::rules::wire::{ClaimView, HeadView, RpcResponse};
use centraid_gateway::server::identity::Identity;
use centraid_gateway::server::rpc::{read_request_header, write_response_header};
use centraid_gateway::server::serve::{Cable, GatewayEndpoint, RelayConfig, run_custom};

fn genuine(key: &ed25519_dalek::SigningKey, gateway: &GatewayId) -> HeadView {
    let manifest = Name::from_bytes([3; 32]);
    let fields = HeadFields {
        epoch: 2,
        generation: 5,
        writes: 9,
        taken_at_ms: 1_000,
        manifest,
        prev: Some(Name::from_bytes([4; 32])),
    };
    let nonce = Nonce::from_bytes([6; 40]);
    let token_hash = TokenHash::from_bytes([8; 32]);
    HeadView {
        name: manifest,
        prev: fields.prev,
        taken_at_ms: 1_000,
        epoch: 2,
        generation: 5,
        writes: 9,
        set_at_ms: 77,
        signature: sign_head(key, gateway, &fields),
        claim: Some(ClaimView {
            epoch: 3,
            head_seen: Some(manifest),
            nonce,
            token_hash,
            signature: sign_claim(key, gateway, 3, Some(&manifest), &nonce, &token_hash),
        }),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gateway_that_lies_in_any_field_is_not_believed() {
    let key = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
    let vault = VaultId::from_bytes(key.verifying_key().to_bytes());
    let gateway = GatewayId::from_bytes([5; 32]);
    let head = genuine(&key, &gateway);

    let dir = tempfile::tempdir().expect("a temp dir");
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
    let serving: Arc<Mutex<HeadView>> = Arc::new(Mutex::new(head));
    let answer = Arc::clone(&serving);
    let handler_cable = Arc::clone(&cable);
    let handler = Arc::new(move |mut send, mut recv| {
        let answer = Arc::clone(&answer);
        let cable = Arc::clone(&handler_cable);
        async move {
            if read_request_header(&mut recv, &cable).await.is_err() {
                return;
            }
            let current = *answer.lock().expect("answer");
            let resp = RpcResponse::Ok {
                body: Some(serde_json::to_value(current).expect("json")),
            };
            let _ = write_response_header(&mut send, &cable, &resp).await;
            let _ = send.finish();
        }
    });
    let server = tokio::spawn(run_custom(endpoint, handler, std::future::pending()));
    let phone = Client::new(
        &Destination {
            gateway_id: identity.gateway_id(),
            relay_url: None,
            addrs,
            custom_relay: false,
        },
        Token::from_bytes([7; 32]),
    );

    // The truth is believed, and the epoch is the greater verified one.
    let state = phone.head_state(&vault, &gateway).await.expect("believed");
    assert_eq!(state.epoch, 3, "the claim's epoch is above the head's");

    let flip = |signature: Signature| {
        let mut bytes = *signature.as_bytes();
        bytes[0] ^= 1;
        Signature::from_bytes(bytes)
    };
    type Lie = (&'static str, Box<dyn Fn(&mut HeadView)>);
    let lies: Vec<Lie> = vec![
        ("name", Box::new(|h| h.name = Name::from_bytes([8; 32]))),
        ("prev", Box::new(|h| h.prev = None)),
        ("taken_at_ms", Box::new(|h| h.taken_at_ms += 1)),
        ("epoch", Box::new(|h| h.epoch = 99)),
        ("generation", Box::new(|h| h.generation += 1)),
        ("writes", Box::new(|h| h.writes += 1)),
        (
            "signature",
            Box::new(move |h| h.signature = flip(h.signature)),
        ),
        (
            "claim epoch",
            Box::new(|h| {
                if let Some(c) = h.claim.as_mut() {
                    c.epoch = 99
                }
            }),
        ),
        (
            "claim head_seen",
            Box::new(|h| {
                if let Some(c) = h.claim.as_mut() {
                    c.head_seen = None
                }
            }),
        ),
        (
            "claim nonce",
            Box::new(|h| {
                if let Some(c) = h.claim.as_mut() {
                    c.nonce = Nonce::from_bytes([0; 40])
                }
            }),
        ),
        (
            "claim signature",
            Box::new(move |h| {
                if let Some(c) = h.claim.as_mut() {
                    c.signature = flip(c.signature)
                }
            }),
        ),
    ];
    for (field, lie) in &lies {
        let mut lied = head;
        lie(&mut lied);
        *serving.lock().expect("answer") = lied;
        match phone.head_state(&vault, &gateway).await {
            Err(ClientError::Unverified(_)) => {}
            other => panic!("a lie in {field} was believed: {other:?}"),
        }
    }

    // The right answer for another gateway, or another vault, is a lie here.
    *serving.lock().expect("answer") = head;
    let other_gateway = GatewayId::from_bytes([6; 32]);
    assert!(matches!(
        phone.head_state(&vault, &other_gateway).await,
        Err(ClientError::Unverified(_))
    ));
    let other_vault = VaultId::from_bytes(
        ed25519_dalek::SigningKey::from_bytes(&[10; 32])
            .verifying_key()
            .to_bytes(),
    );
    assert!(matches!(
        phone.head_state(&other_vault, &gateway).await,
        Err(ClientError::Unverified(_))
    ));
    server.abort();
}
