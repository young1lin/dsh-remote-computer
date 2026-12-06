//! The byte limits the Hub announces in `tunnel-ready` (contract: "Streams", limits).

use serde::{Deserialize, Serialize};

use crate::frame::{DecodeError, FrameType};
use crate::{DEFAULT_MAX_DATA_BYTES, DEFAULT_MAX_HEADER_BYTES};

/// The two payload limits of a tunnel (contract: "Streams": header JSON at most
/// `max_header_bytes`, one `data` frame at most `max_data_bytes`; over the limit the stream
/// closes with `limit`). `max_streams` is a count, not a payload limit, and stays with the
/// Hub's stream table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    /// The most bytes an `open` or `head` payload (the header JSON) may take.
    pub max_header_bytes: u32,
    /// The most bytes one `data` or `data-more` frame may carry.
    pub max_data_bytes: u32,
}

impl Limits {
    /// The contract's defaults: 64 KiB of header JSON and 1 MiB per data frame (contract:
    /// "Streams").
    pub const DEFAULT: Limits = Limits { max_header_bytes: DEFAULT_MAX_HEADER_BYTES, max_data_bytes: DEFAULT_MAX_DATA_BYTES };

    /// Limits with explicit sizes.
    pub const fn new(max_header_bytes: u32, max_data_bytes: u32) -> Limits {
        Limits { max_header_bytes, max_data_bytes }
    }

    /// Whether a payload of `len` bytes of frame type `ty` is within the limits: `open`
    /// and `head` against `max_header_bytes`, `data` and `data-more` against `max_data_bytes`;
    /// the other types have a fixed or small payload and always pass (contract: "Streams").
    pub fn check_payload(&self, ty: FrameType, len: usize) -> Result<(), DecodeError> {
        let max = match ty {
            FrameType::Open | FrameType::Head => self.max_header_bytes,
            FrameType::Data | FrameType::DataMore => self.max_data_bytes,
            FrameType::End | FrameType::Close | FrameType::Credit | FrameType::Ping | FrameType::Pong => return Ok(()),
        };
        if len > max as usize {
            Err(DecodeError::Limit { ty, max, got: len })
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DEFAULT_MAX_DATA_BYTES, DEFAULT_MAX_HEADER_BYTES, StreamId, decode, decode_with_limits, encode, Frame};

    #[test]
    fn the_defaults_are_the_contract_numbers() {
        assert_eq!(DEFAULT_MAX_HEADER_BYTES, 65_536);
        assert_eq!(DEFAULT_MAX_DATA_BYTES, 1_048_576);
        assert_eq!(Limits::DEFAULT, Limits::new(65_536, 1_048_576));
        assert_eq!(serde_json::to_string(&Limits::DEFAULT).unwrap(), r#"{"maxHeaderBytes":65536,"maxDataBytes":1048576}"#);
        assert_eq!(serde_json::from_str::<Limits>(r#"{"maxHeaderBytes":10,"maxDataBytes":20}"#).unwrap(), Limits::new(10, 20));
    }

    #[test]
    fn only_open_head_and_data_are_limited() {
        let limits = Limits::new(10, 20);
        assert_eq!(limits.check_payload(FrameType::Open, 10), Ok(()));
        assert_eq!(limits.check_payload(FrameType::Open, 11), Err(DecodeError::Limit { ty: FrameType::Open, max: 10, got: 11 }));
        assert_eq!(limits.check_payload(FrameType::Head, 11), Err(DecodeError::Limit { ty: FrameType::Head, max: 10, got: 11 }));
        assert_eq!(limits.check_payload(FrameType::Data, 20), Ok(()));
        assert_eq!(limits.check_payload(FrameType::Data, 21), Err(DecodeError::Limit { ty: FrameType::Data, max: 20, got: 21 }));
        assert_eq!(limits.check_payload(FrameType::DataMore, 20), Ok(()));
        assert_eq!(limits.check_payload(FrameType::DataMore, 21), Err(DecodeError::Limit { ty: FrameType::DataMore, max: 20, got: 21 }));
        for ty in [FrameType::End, FrameType::Close, FrameType::Credit, FrameType::Ping, FrameType::Pong] {
            assert_eq!(limits.check_payload(ty, usize::MAX), Ok(()), "{ty}");
        }
    }

    #[test]
    fn a_default_sized_data_frame_passes_and_one_more_byte_does_not() {
        let stream = StreamId::new(1).unwrap();
        let at_limit = encode(&Frame::Data { stream, text: false, payload: vec![0u8; DEFAULT_MAX_DATA_BYTES as usize].into() });
        assert_eq!(decode_with_limits(&at_limit, &Limits::DEFAULT).unwrap().ty(), FrameType::Data);
        let over = encode(&Frame::Data { stream, text: false, payload: vec![0u8; DEFAULT_MAX_DATA_BYTES as usize + 1].into() });
        assert_eq!(decode_with_limits(&over, &Limits::DEFAULT), Err(DecodeError::Limit { ty: FrameType::Data, max: DEFAULT_MAX_DATA_BYTES, got: DEFAULT_MAX_DATA_BYTES as usize + 1 }));
        assert_eq!(decode(&over).unwrap().ty(), FrameType::Data, "plain decode does not enforce limits");
        // A piece is bounded by the same limit as a data frame.
        let piece = encode(&Frame::DataMore { stream, payload: vec![0u8; DEFAULT_MAX_DATA_BYTES as usize].into() });
        assert_eq!(decode_with_limits(&piece, &Limits::DEFAULT).unwrap().ty(), FrameType::DataMore);
        let over_piece = encode(&Frame::DataMore { stream, payload: vec![0u8; DEFAULT_MAX_DATA_BYTES as usize + 1].into() });
        assert_eq!(decode_with_limits(&over_piece, &Limits::DEFAULT), Err(DecodeError::Limit { ty: FrameType::DataMore, max: DEFAULT_MAX_DATA_BYTES, got: DEFAULT_MAX_DATA_BYTES as usize + 1 }));
    }
}
