use centraid_api_proto::core_v1 as wire;

pub fn with_writer_credentials<E>(
    mut request: wire::request::Kind,
    mut call: impl FnMut(wire::request::Kind) -> Result<wire::response::Kind, E>,
) -> Result<wire::response::Kind, E> {
    let preflight = match &request {
        wire::request::Kind::PairPhone(req) => req.credentials.is_none(),
        wire::request::Kind::Restore(req) => req.credentials.is_none(),
        _ => false,
    };
    if !preflight {
        return call(request);
    }
    loop {
        let reply = call(request.clone())?;
        let grants = match &reply {
            wire::response::Kind::PairPhone(ans) => &ans.credentials_to_store,
            wire::response::Kind::Restore(ans) => &ans.credentials_to_store,
            _ => return Ok(reply),
        };
        if grants.is_empty() {
            return Ok(reply);
        }
        let credentials = match &mut request {
            wire::request::Kind::PairPhone(req) => &mut req.credentials,
            wire::request::Kind::Restore(req) => &mut req.credentials,
            _ => unreachable!(),
        };
        credentials
            .get_or_insert_default()
            .saved
            .extend_from_slice(grants);
    }
}
