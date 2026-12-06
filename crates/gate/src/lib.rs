//! dsh-gate: the machine side of page-tunnel/0 (see protocol/page-tunnel-v0.md).
//!
//! The Hub relays the official DSH web page to a browser over one outbound WebSocket per
//! machine. This crate is the gate at the machine's end of that tunnel: it launches DSH on
//! loopback (or is pointed at a running one), mints the official cookie from the process
//! launch token, and turns the Hub's streams back into HTTP and WebSocket requests against the
//! official listener. The browser never holds the official cookie or the token.
//!
//! - [`token`]: the launch token and the listener it opens (parsed, never logged).
//! - [`cookie`]: the official cookie, minted once and re-minted on a 401 or 403.
//! - [`headers`]: the rewrite rules between the browser side and DSH.
//! - [`upstream`]: requests and WebSocket upgrades towards DSH with the cookie.
//! - [`proxy`]: the loopback reverse proxy (HTTP and WebSocket).
//! - [`launch`]: the DSH child and its launch line.
//! - [`pin`]: the Hub this machine joined (`hub-pin.json` beside the device key).
//! - [`tunnel`]: the tunnel client (hello, machine, tunnel-ready, streams, heartbeat, the
//!   connection phase's revocation frames, the terminal ends).
//!
//! Diagnostics go to stderr with the program's name; nothing is written to stdout, and the
//! launch token never reaches either.

/// A diagnostic line on stderr.
#[macro_export]
macro_rules! info {
    ($($arg:tt)*) => {
        eprintln!("dsh-gate: {}", format!($($arg)*))
    };
}

/// A diagnostic line on stderr for something that went wrong but is handled.
#[macro_export]
macro_rules! warn {
    ($($arg:tt)*) => {
        eprintln!("dsh-gate: {}", format!($($arg)*))
    };
}

pub mod cookie;
pub mod headers;
pub mod launch;
pub mod pin;
pub mod proxy;
pub mod token;
pub mod tunnel;
pub mod upstream;
