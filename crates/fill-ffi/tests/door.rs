//! The four functions the fill extension calls, over a folder with no copy in it.

use std::path::Path;

use centraid_api_proto::core_v1 as wire;
use centraid_fill_ffi::{
    CENTRAID_FILL_BAD_ARGUMENT, CENTRAID_FILL_MALFORMED, CENTRAID_FILL_OK, centraid_fill_call,
    centraid_fill_close, centraid_fill_free, centraid_fill_open,
};
use centraid_screens::room::fill_host::FillHost;
use prost::Message as _;
use wire::locker_fill_answered::Kind as Answered;
use wire::locker_fill_call::Kind as Call;
use wire::locker_fill_request::Kind as Ask;

fn opened(folder: &str) -> Result<*mut FillHost, i32> {
    let mut host = std::ptr::null_mut();
    // SAFETY: the path and the slot outlive the call.
    let status = unsafe { centraid_fill_open(folder.as_ptr(), folder.len(), &raw mut host) };
    if status == CENTRAID_FILL_OK {
        Ok(host)
    } else {
        Err(status)
    }
}

fn sent(host: *mut FillHost, bytes: &[u8]) -> Result<Answered, i32> {
    let (mut buf, mut len) = (std::ptr::null_mut(), 0);
    // SAFETY: the host is open, and the request and both slots outlive the call.
    let status = unsafe {
        centraid_fill_call(
            host,
            bytes.as_ptr(),
            bytes.len(),
            &raw mut buf,
            &raw mut len,
        )
    };
    if status != CENTRAID_FILL_OK {
        return Err(status);
    }
    // SAFETY: the call wrote exactly this buffer, which is read once and then released once.
    let answer = unsafe {
        let answer = wire::LockerFillAnswered::decode(std::slice::from_raw_parts(buf, len));
        centraid_fill_free(buf, len);
        answer
    };
    Ok(answer.expect("an answer").kind.expect("says something"))
}

fn said(host: *mut FillHost, kind: Call) -> Answered {
    let call = wire::LockerFillCall {
        kind: Some(kind),
        hour_12: false,
    };
    sent(host, &call.encode_to_vec()).expect("answered")
}

#[test]
fn a_folder_with_no_copy_opens_and_its_page_asks_for_the_app() {
    let folder = tempfile::tempdir().expect("a folder");
    let host = opened(folder.path().to_str().expect("UTF-8")).expect("opens");
    let ask = Ask::Fill(wire::LockerFillAsk {
        place: Some(wire::LockerFillPlace {
            address: "https://harbour-rail.example".to_owned(),
            ..Default::default()
        }),
        boxes: vec![wire::LockerFillBox::Password as i32],
        all: false,
    });
    let Answered::Fill(started) = said(
        host,
        Call::Fill(wire::LockerFillRequest { kind: Some(ask) }),
    ) else {
        panic!("a fill is answered as one");
    };
    let open = |key: &str| {
        Call::Room(wire::RoomRequest {
            kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                key: key.to_owned(),
                ..Default::default()
            })),
        })
    };
    let Answered::Room(page) = said(host, open(&started.room)) else {
        panic!("a room is answered as one");
    };
    assert_eq!(page.shown.len(), 1);
    assert!(page.effects.is_empty());
    assert!(page.member_widgets.is_none());
    assert!(format!("{page:?}").contains("Open Centraid"));
    assert_eq!(std::fs::read_dir(folder.path()).expect("reads").count(), 0);

    let widgets = Call::Room(wire::RoomRequest {
        kind: Some(wire::room_request::Kind::MemberWidgets(
            wire::MemberWidgetRequest {
                operation: Some(wire::member_widget_request::Operation::ChoicesAfter(
                    String::new(),
                )),
                ..Default::default()
            },
        )),
    });
    for refused in [
        open("locker"),
        open("settings/locker-fill"),
        open(""),
        widgets,
    ] {
        assert!(matches!(said(host, refused), Answered::NotDone(_)));
    }
    let browsers = Ask::Browsers(wire::LockerFillBrowsers::default());
    let refused = Call::Fill(wire::LockerFillRequest {
        kind: Some(browsers),
    });
    assert!(matches!(said(host, refused), Answered::NotDone(_)));
    assert_eq!(sent(host, &[0xff]), Err(CENTRAID_FILL_MALFORMED));
    // SAFETY: the host is open and nothing else uses it.
    assert_eq!(unsafe { centraid_fill_close(host) }, CENTRAID_FILL_OK);
}

#[test]
fn what_is_not_a_folder_or_not_a_host_is_refused() {
    assert_eq!(opened("locker-fill"), Err(CENTRAID_FILL_BAD_ARGUMENT));
    assert_eq!(opened(""), Err(CENTRAID_FILL_BAD_ARGUMENT));
    assert_eq!(
        sent(std::ptr::null_mut(), &[]),
        Err(CENTRAID_FILL_BAD_ARGUMENT)
    );
    // SAFETY: null is refused before it is read.
    unsafe {
        assert_eq!(
            centraid_fill_open(std::ptr::null(), 4, std::ptr::null_mut()),
            CENTRAID_FILL_BAD_ARGUMENT
        );
        assert_eq!(
            centraid_fill_close(std::ptr::null_mut()),
            CENTRAID_FILL_BAD_ARGUMENT
        );
        centraid_fill_free(std::ptr::null_mut(), 0);
    }
}

#[test]
fn the_committed_header_is_what_cbindgen_generates() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let committed =
        std::fs::read_to_string(manifest.join("include/centraid_fill.h")).expect("committed");
    let mut generated = Vec::new();
    cbindgen::generate(manifest)
        .expect("generates")
        .write(&mut generated);
    assert_eq!(
        String::from_utf8(generated).expect("UTF-8"),
        committed,
        "regenerate it: CENTRAID_WRITE_HEADER=1 cargo build -p centraid-fill-ffi"
    );
}
