//! The page-tunnel items the Hub uses, imported here and nowhere else, so a change of the
//! codec's names touches one file.

pub use page_tunnel::{CloseCode, CloseReason, Credit, DecodeError, Frame, FrameType, OpenRequest, ResponseHead, StreamId, HEADER_BYTES};
