//! Random input never panics the decoder, and a random frame round-trips byte for byte
//! (contract: "Binary frame format"). The generator is a fixed-seed xorshift64*, so a failure
//! reproduces from the seed printed with it.

use bytes::Bytes;
use page_tunnel::{CloseCode, CloseReason, Frame, Headers, Limits, OpenRequest, ResponseHead, StreamId, decode, decode_with_limits, encode, peek};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }

    fn byte(&mut self) -> u8 {
        self.next() as u8
    }

    fn bytes(&mut self, max: usize) -> Vec<u8> {
        (0..self.below(max + 1)).map(|_| self.byte()).collect()
    }

    /// Text over an alphabet that exercises JSON escaping and UTF-8: quotes, backslashes,
    /// control characters and multi-byte characters.
    fn text(&mut self, max: usize) -> String {
        const ALPHABET: &[char] = &['a', 'B', '7', ' ', '/', '?', '=', '&', '-', '_', ':', ';', ',', '"', '\\', '\n', '\t', '\u{1}', '\u{0}', '\u{e9}', '\u{4e2d}'];
        (0..self.below(max + 1)).map(|_| ALPHABET[self.below(ALPHABET.len())]).collect()
    }

    fn headers(&mut self) -> Headers {
        (0..self.below(4)).map(|_| (self.text(12), self.text(24))).collect()
    }

    fn stream(&mut self) -> StreamId {
        StreamId::new(self.next() as u32 | 1).expect("non-zero by construction")
    }

    fn frame(&mut self) -> Frame {
        let stream = self.stream();
        match self.below(8) {
            0 => Frame::Open { stream, request: OpenRequest { method: self.text(8), path: self.text(40), headers: self.headers() } },
            1 => Frame::Head { stream, head: ResponseHead { status: self.next() as u16, headers: self.headers() } },
            2 | 3 => Frame::Data { stream, text: self.bool(), payload: Bytes::from(self.bytes(300)) },
            4 => Frame::End { stream },
            5 => Frame::Close {
                stream,
                reason: CloseReason::new(
                    match self.below(4) {
                        0 => CloseCode::Revoked,
                        1 => CloseCode::Aborted,
                        2 => CloseCode::Limit,
                        _ => CloseCode::UpstreamError,
                    },
                    self.text(60),
                ),
            },
            6 => Frame::Credit { stream, bytes: self.next() as u32 },
            _ if self.bool() => Frame::Ping,
            _ => Frame::Pong,
        }
    }
}

const SEED: u64 = 0x9e37_79b9_7f4a_7c15;

#[test]
fn random_bytes_never_panic_the_decoder() {
    let mut rng = Rng(SEED);
    let limits = Limits::DEFAULT;
    let mut decoded = 0;
    for round in 0..40_000u64 {
        // Mostly short inputs, sometimes a longer one; every fourth round starts with a valid
        // type byte so the body of decode is reached, and not only its type check.
        const TYPES: [u8; 9] = [0x01, 0x02, 0x03, 0x83, 0x04, 0x05, 0x06, 0x07, 0x08];
        let mut bytes = if round % 4 == 0 { vec![TYPES[rng.below(TYPES.len())], rng.byte(), rng.byte(), rng.byte(), rng.byte()] } else { Vec::new() };
        bytes.extend(rng.bytes(if round % 50 == 0 { 2048 } else { 48 }));
        let plain = decode(&bytes);
        let limited = decode_with_limits(&bytes, &limits);
        let header = peek(&bytes);
        if let Ok(frame) = &plain {
            decoded += 1;
            assert_eq!(decode(&encode(frame)), Ok(frame.clone()), "seed {SEED} round {round}: decode(encode(frame)) is not the frame");
            assert_eq!(header.as_ref().map(|(ty, _, _)| ty), Ok(&frame.ty()), "seed {SEED} round {round}");
        }
        if let Err(error) = &plain {
            let _ = error.to_string();
            let _ = error.kind();
        }
        if let (Ok(a), Ok(b)) = (&plain, &limited) {
            assert_eq!(a, b);
        }
    }
    assert!(decoded >= 1_000, "random bytes decoded {decoded} frames; every fourth round has a valid type byte, so data frames must decode often");
}

#[test]
fn a_random_valid_frame_round_trips_byte_for_byte() {
    let mut rng = Rng(SEED ^ 0xdead_beef);
    for round in 0..5_000u64 {
        let frame = rng.frame();
        let bytes = encode(&frame);
        assert_eq!(decode(&bytes).as_ref(), Ok(&frame), "seed {} round {round}", SEED ^ 0xdead_beef);
        assert_eq!(encode(&decode(&bytes).unwrap()), bytes, "seed {} round {round}: re-encoding differs", SEED ^ 0xdead_beef);
        assert_eq!(decode_with_limits(&bytes, &Limits::DEFAULT).as_ref(), Ok(&frame));
        assert_eq!(peek(&bytes).unwrap().0, frame.ty());
        let text_bit_set = bytes[0] & 0x80 != 0;
        assert_eq!(text_bit_set, matches!(frame, Frame::Data { text: true, .. }));
        // The stream id is big-endian in bytes 1..5, and 0 exactly on ping and pong.
        let id = u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
        assert_eq!(id, frame.stream().map_or(0, |id| id.get()));
        assert!(bytes.len() >= 5);
    }
}

#[test]
fn mutations_of_valid_frames_never_panic_the_decoder() {
    let mut rng = Rng(SEED ^ 0x1234_5678);
    for round in 0..40_000u64 {
        let mut bytes = encode(&rng.frame()).to_vec();
        let len_before = bytes.len();
        match rng.below(4) {
            // Flip one bit.
            0 => {
                let at = rng.below(bytes.len());
                bytes[at] ^= 1 << rng.below(8);
            }
            // Truncate anywhere, including inside the header.
            1 => bytes.truncate(rng.below(bytes.len() + 1)),
            // Append a few bytes.
            2 => bytes.extend(rng.bytes(8)),
            // Overwrite one byte.
            _ => {
                let at = rng.below(bytes.len());
                bytes[at] = rng.byte();
            }
        }
        let result = decode(&bytes);
        let limited = decode_with_limits(&bytes, &Limits::new(64, 256));
        let _ = peek(&bytes);
        if let Ok(frame) = &result {
            // Whatever decodes decodes stably. The fixed-payload and data types re-encode to
            // the same bytes; a JSON payload only does when the input was canonical (a
            // \uXXXX escape of a character serde_json writes raw decodes to the same frame
            // and re-encodes differently), so byte identity is asserted for the other types.
            assert_eq!(decode(&encode(frame)), Ok(frame.clone()), "seed {} round {round}", SEED ^ 0x1234_5678);
            if !matches!(frame, Frame::Open { .. } | Frame::Head { .. } | Frame::Close { .. }) {
                assert_eq!(encode(frame).as_ref(), bytes, "seed {} round {round} (len {len_before})", SEED ^ 0x1234_5678);
            }
        }
        if let Err(error) = &limited {
            let _ = error.to_string();
        }
    }
}
