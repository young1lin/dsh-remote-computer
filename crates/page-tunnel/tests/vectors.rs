//! Every case of `vectors/v0.json` runs as it says: a valid case decodes to the frame it names
//! and re-encodes byte for byte, an invalid case is refused with its error code; the file is
//! what the generator writes and covers what the contract lists (contract: "Vectors").

use std::collections::BTreeSet;

use page_tunnel::vectors;
use page_tunnel::{CloseCode, DecodeError, Frame, FrameType, Limits, VERSION};

#[test]
fn every_case_of_the_vectors_file_holds() {
    let loaded = vectors::load_v0().unwrap();
    assert_eq!(loaded.protocol, VERSION);
    assert!(loaded.cases.len() >= 35, "only {} cases", loaded.cases.len());
    let valid = loaded.valid().count();
    let invalid = loaded.invalid().count();
    assert!(valid >= 16, "only {valid} valid cases");
    assert!(invalid >= 18, "only {invalid} invalid cases");
    for case in &loaded.cases {
        case.verify().unwrap_or_else(|error| panic!("{error}"));
    }
    // The file on disk is the generator's output, so a hand edit cannot drift silently.
    vectors::check(&vectors::v0_path()).unwrap();
}

#[test]
fn the_vectors_cover_what_the_contract_lists() {
    let loaded = vectors::load_v0().unwrap();
    let mut types = BTreeSet::new();
    let mut text_data = 0;
    let mut binary_data = 0;
    let mut stream_above_255 = 0;
    let mut close_codes = BTreeSet::new();
    for case in loaded.valid() {
        let frame = case.verify().unwrap().expect("a valid case");
        types.insert(frame.ty());
        if matches!(frame, Frame::Data { text: true, .. }) {
            text_data += 1;
        } else if matches!(frame, Frame::Data { text: false, .. }) {
            binary_data += 1;
        }
        if let Frame::Close { reason, .. } = &frame {
            close_codes.insert(reason.code);
        }
        if frame.stream().map_or(0, |id| id.get()) > 255 {
            stream_above_255 += 1;
        }
    }
    assert_eq!(types, BTreeSet::from_iter(FrameType::ALL), "every frame type has a golden frame");
    assert!(text_data >= 1 && binary_data >= 1, "a text and a binary data frame");
    assert!(stream_above_255 >= 2, "stream ids above 255 (big-endian check)");
    assert_eq!(close_codes, BTreeSet::from_iter(CloseCode::ALL), "a close with each code");
    let errors: BTreeSet<String> = loaded.invalid().map(|case| case.error.clone().expect("an error code")).collect();
    let every = ["too_short", "unknown_type", "stream_id", "payload_length", "invalid_utf8", "invalid_json", "limit"];
    for code in every {
        assert!(errors.contains(code), "no case refuses with {code}");
    }
    assert!(loaded.invalid().any(|case| case.limits == Some(Limits::new(16, 8))), "a case runs under limits");
    // The vector file's path is absolute and inside this crate, so other crates' tests find it.
    let path = vectors::v0_path();
    assert!(path.is_absolute(), "{}", path.display());
    assert!(path.ends_with("crates/page-tunnel/vectors/v0.json"), "{}", path.display());
}

#[test]
fn the_hub_and_gate_reuse_the_frames_by_bytes() {
    // The way a consumer in another crate feeds its own demux: take the case's bytes and the
    // frame the codec makes of them.
    let loaded = vectors::load_v0().unwrap();
    let open = loaded.cases.iter().find(|case| case.name == "open get with ordered headers").expect("the open case");
    let bytes = open.bytes().unwrap();
    assert_eq!(bytes.len(), open.hex.len() / 2);
    let frame = page_tunnel::decode(&bytes).unwrap();
    assert_eq!(frame.ty(), FrameType::Open);
    assert_eq!(open.ty, Some(FrameType::Open));
    assert_eq!(open.stream, Some(7));
    let ping = loaded.cases.iter().find(|case| case.name == "ping with a stream id").expect("the bad ping case");
    assert_eq!(ping.decode(&ping.bytes().unwrap()), Err(DecodeError::StreamId { ty: FrameType::Ping, stream: 1 }));
    assert_eq!(vectors::hex_decode("0A0b0C").unwrap(), [0x0a, 0x0b, 0x0c]);
    assert_eq!(vectors::hex_encode(&[0x0a, 0x0b, 0x0c]), "0a0b0c");
    assert!(vectors::hex_decode("abc").is_err());
    assert!(vectors::hex_decode("zz").is_err());
    assert_eq!(vectors::raw(7, 1, b""), [0x07, 0, 0, 0, 1]);
}
