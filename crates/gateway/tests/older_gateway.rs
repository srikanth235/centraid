//! A GATEWAY BELOW PROTOCOL 1 IS REFUSED, OVER THE WIRE (#1191, B1, E13).
//!
//! A stub over real iroh QUIC answers `Info` with protocol 0. The real client
//! must return `GatewayTooOld { found: 0, required: 1 }` and must not send a
//! second request.

use std::sync::{Arc, Mutex};

use centraid_gateway::client::{Client, ClientError, Destination};
use centraid_gateway::rules::code::RefusalBody;
use centraid_gateway::rules::limits::REQUIRED_PROTOCOL;
use centraid_gateway::rules::wire::{Info, RpcOp, RpcResponse};
use centraid_gateway::server::identity::Identity;
use centraid_gateway::server::rpc::{read_request_header, write_response_header};
use centraid_gateway::server::serve::{Cable, GatewayEndpoint, RelayConfig, run_custom};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gateway_below_required_protocol_is_refused() {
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
    let gw_id = identity.gateway_id();

    let ops: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&ops);
    let handler_cable = Arc::clone(&cable);
    let handler = Arc::new(move |mut send, mut recv| {
        let seen = Arc::clone(&seen);
        let cable = Arc::clone(&handler_cable);
        async move {
            let Ok(req) = read_request_header(&mut recv, &cable).await else {
                return;
            };
            let label = match req.op {
                RpcOp::Info => "info",
                _ => "other",
            };
            seen.lock().expect("ops").push(label.to_owned());
            let resp = if matches!(req.op, RpcOp::Info) {
                RpcResponse::Ok {
                    body: Some(
                        serde_json::to_value(Info {
                            gateway_id: gw_id,
                            protocol: 0,
                            time_ms: 1,
                            label: None,
                        })
                        .expect("json"),
                    ),
                }
            } else {
                RpcResponse::Refused {
                    refusal: Box::new(RefusalBody::bare(
                        centraid_gateway::rules::code::Code::NotFound,
                        1,
                    )),
                }
            };
            let _ = write_response_header(&mut send, &cable, &resp).await;
            let _ = send.finish();
        }
    });
    let server = tokio::spawn(run_custom(endpoint, handler, std::future::pending()));

    let phone = Client::first_contact(&Destination {
        gateway_id: gw_id,
        relay_url: None,
        addrs,
        custom_relay: false,
    });
    match phone.info().await {
        Err(ClientError::GatewayTooOld { found, required }) => {
            assert_eq!((found, required), (0, REQUIRED_PROTOCOL));
        }
        other => panic!("an older gateway was not refused as too old: {other:?}"),
    }
    assert_eq!(
        *ops.lock().expect("ops"),
        vec!["info".to_owned()],
        "it asked info once and stopped"
    );
    server.abort();
}
