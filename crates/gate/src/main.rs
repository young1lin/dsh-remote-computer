//! `dsh-gate`: the machine side of page-tunnel/0 (see protocol/page-tunnel-v0.md and
//! crates/gate/src/lib.rs). Three commands: `start` launches DSH, mints the official cookie from
//! its launch line and serves the Hub's tunnel; `join` is `start` with a join ticket (the link
//! the Hub printed, or the ticket alone) and pins the Hub it joined; `proxy` serves the loopback
//! reverse proxy alone against a running DSH. Nothing is written to stdout; diagnostics go to
//! stderr, and the launch token never reaches either.
//!
//! The control channel is stdin, one command per line, while a tunnel is served: `revoke-access
//! <account id>` ends that account's access to this machine (the Hub answers
//! `access-revoked`), `leave` takes this machine off the Hub for good (`machine-leave`; the
//! Hub closes with `machine_left`). A line asked while the tunnel is down goes out first at the
//! next tunnel-ready; the end of stdin changes nothing.
//!
//! Exit codes: 0 a clean stop (a signal); 1 DSH exited on its own or the tunnel failed; 2 a usage
//! or setup error; 3 the Hub revoked this machine (1008 `machine_revoked`: the gate removed its
//! Hub pin and device key and did not reconnect); 4 the machine left the Hub on its own `leave`
//! (1008 `machine_left`, the same removal). The exit is `std::process::exit` with that code, so a
//! control channel whose stdin stays open (a supervisor's pipe) cannot hold the process alive.

use std::ffi::OsString;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use drc_client_core::identity::{Identity, IdentityStore};
use dsh_gate::cookie::{CookieMinter, TokenSource};
use dsh_gate::launch::{self, LaunchError};
use dsh_gate::proxy::Proxy;
use dsh_gate::token::{Listener, read_token_file, redact};
use dsh_gate::{info, warn};
use dsh_gate::tunnel::{TunnelClient, TunnelConfig, TunnelStop};
use dsh_gate::upstream::Upstream;
use page_tunnel::{CAPABILITY, ConnectionMessage};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::io::AsyncBufReadExt;
use tokio::sync::{mpsc, watch};

/// How long DSH may take to accept its first connection after its launch line.
const MINT_TIMEOUT: Duration = Duration::from_secs(10);
const MINT_RETRY: Duration = Duration::from_millis(250);

#[derive(Parser)]
#[command(
    name = "dsh-gate",
    version,
    about = "The machine side of page-tunnel/0: the official DSH page served through the Hub's tunnel"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Launch DSH, mint the official cookie and serve the Hub's tunnel until DSH exits.
    Start(StartArgs),
    /// The same, with a join ticket: the Hub registers this device under the ticket's account
    /// (the account confirms the matching code), and the Hub joined is pinned beside the device
    /// key.
    Join(JoinArgs),
    /// Serve the loopback reverse proxy against a running DSH (no auth: loopback only).
    Proxy(ProxyArgs),
}

#[derive(Args)]
struct JoinArgs {
    /// The join link the Hub printed (`https://<hub>/add#ticket=<ticket>`), or the ticket value
    /// alone (then --hub names the Hub). The account that issued the ticket confirms the
    /// machine. The gate prints the matching code of the ticket and its own key; the Hub's
    /// machine list shows the same code.
    ticket: String,
    #[command(flatten)]
    start: StartArgs,
}

#[derive(Args)]
struct StartArgs {
    /// The display name of this machine in the Hub.
    #[arg(long)]
    name: String,
    /// The Hub's url, with or without the tunnel path (ws://127.0.0.1:50590). `start` needs it;
    /// `join` takes the Hub from the link unless this is given (a gate that dials the Hub on
    /// loopback while the link names the public origin).
    #[arg(long)]
    hub: Option<String>,
    /// The device key store: the drc home directory (it holds identity.json) or that file itself.
    #[arg(long)]
    device_key: PathBuf,
    /// The capabilities JSON of the machine announcement (the page may show it).
    #[arg(long, default_value = r#"{"page-tunnel":"0"}"#)]
    capabilities: String,
    /// Seconds DSH may take to print its launch line.
    #[arg(long, default_value_t = 30.0)]
    launch_timeout: f64,
    /// The DSH command and its arguments, after `--`; it runs with the current environment.
    /// Omitted when the gate attaches to a DSH that is already running (`--upstream`).
    #[arg(last = true)]
    dsh: Vec<OsString>,
    /// Attach to a DSH that is already running: its loopback listener (127.0.0.1:3084), with
    /// `--token-file`. The gate then launches nothing and serves the tunnel until it is stopped.
    #[arg(long, conflicts_with = "dsh")]
    upstream: Option<String>,
    /// With `--upstream`: a file holding the running DSH's launch token (or its launch line),
    /// read again at every re-mint so a restarted DSH needs only an updated file.
    #[arg(long, requires = "upstream")]
    token_file: Option<PathBuf>,
}

#[derive(Args)]
struct ProxyArgs {
    /// The loopback address to serve (127.0.0.1:3093).
    #[arg(long)]
    listen: SocketAddr,
    /// DSH's loopback listener (127.0.0.1:3084).
    #[arg(long)]
    upstream: String,
    /// A file holding the launch token, or the launch url line DSH printed.
    #[arg(long)]
    token_file: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_join_link_yields_its_ticket_and_hub_and_a_bare_ticket_needs_the_flags() {
        let link = parse_join_link("https://localhost:8443/add#ticket=kM7xQ2vN9pL4rT8wY3zA6bC1dE5fG0hJ2kL9mN3oP7u").unwrap();
        assert_eq!(link.ticket, "kM7xQ2vN9pL4rT8wY3zA6bC1dE5fG0hJ2kL9mN3oP7u");
        assert_eq!(link.hub.as_deref(), Some("wss://localhost:8443"));
        assert_eq!(link.origin.as_deref(), Some("https://localhost:8443"));
        // A link of an earlier release: its `room=` and `code=` are ignored.
        let link = parse_join_link("https://localhost:8443/add#ticket=kM7xQ2vN9pL4rT8wY3zA6bC1dE5fG0hJ2kL9mN3oP7u&room=Home&code=123456").unwrap();
        assert_eq!(link.ticket, "kM7xQ2vN9pL4rT8wY3zA6bC1dE5fG0hJ2kL9mN3oP7u");
        // A plain query, an http Hub.
        let link = parse_join_link("http://127.0.0.1:50590/add?ticket=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA").unwrap();
        assert_eq!(link.hub.as_deref(), Some("ws://127.0.0.1:50590"));
        // The ticket alone.
        let link = parse_join_link(" kM7xQ2vN9pL4rT8wY3zA6bC1dE5fG0hJ2kL9mN3oP7u ").unwrap();
        assert_eq!(link.ticket, "kM7xQ2vN9pL4rT8wY3zA6bC1dE5fG0hJ2kL9mN3oP7u");
        assert_eq!((link.hub, link.origin), (None, None));
        assert!(parse_join_link("short").is_err());
        assert!(parse_join_link("ftp://hub/add#ticket=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA").is_err());
        assert!(parse_join_link("https://hub/add#room=Home").is_err(), "no ticket");
    }

    #[test]
    fn an_http_join_link_of_a_hub_on_another_machine_is_refused_without_the_ticket() {
        const TICKET: &str = "kM7xQ2vN9pL4rT8wY3zA6bC1dE5fG0hJ2kL9mN3oP7u";
        let error = parse_join_link(&format!("http://hub.example:8080/add#ticket={TICKET}")).err().expect("refused");
        assert!(error.contains("hub.example:8080") && error.contains("TLS"), "{error}");
        assert!(!error.contains(TICKET), "the refusal never carries the ticket: {error}");
        for local in ["http://localhost:50590", "http://127.0.0.2:50590", "http://[::1]:50590"] {
            assert!(parse_join_link(&format!("{local}/add#ticket={TICKET}")).is_ok(), "{local}");
        }
    }
}

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("the tokio runtime");
    let code = runtime.block_on(async {
        let cli = Cli::parse();
        match cli.cmd {
            Cmd::Start(args) => start(args, None).await,
            Cmd::Join(args) => {
                let link = match parse_join_link(&args.ticket) {
                    Ok(link) => link,
                    Err(message) => return failed(message),
                };
                start(args.start, Some(link)).await
            }
            Cmd::Proxy(args) => proxy(args).await,
        }
        .unwrap_or_else(|message| failed(message))
    });
    // The exit is immediate and the runtime is never dropped: its shutdown would wait for the
    // stdin reader of the control channel, a blocking thread parked on an open pipe, and a
    // gate whose stdin was a supervisor's pipe stayed alive after its exit code was decided
    // (the simulation of 2026-12-03 saw it on a revoked gate).
    std::process::exit(i32::from(code));
}

/// A usage or setup error: the message on stderr, exit 2.
fn failed(message: String) -> u8 {
    eprintln!("dsh-gate: error: {message}");
    2
}

/// What a join argument named: the ticket, and what the link said besides it.
struct JoinLink {
    ticket: String,
    /// The Hub of the link as a WebSocket url (`wss://<authority>`), when it was a link.
    hub: Option<String>,
    /// The Hub's web origin as the link named it, for the pin.
    origin: Option<String>,
}

/// A join argument is the link the Hub printed (`https://<hub>/add#ticket=<ticket>`), or the
/// ticket value alone (43 characters of base64url). Other fields are ignored (links of earlier
/// releases also carried `&room=`, gone with the Hub's Rooms on 2026-12-05, and `&code=`).
fn parse_join_link(argument: &str) -> Result<JoinLink, String> {
    let argument = argument.trim();
    let Some((scheme, rest)) = argument.split_once("://") else {
        if argument.len() < 20 || !argument.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err("--ticket is the join link the Hub printed, or the ticket value alone".to_owned());
        }
        return Ok(JoinLink { ticket: argument.to_owned(), hub: None, origin: None });
    };
    if !matches!(scheme, "http" | "https") {
        return Err(format!("the join link {argument:?} is not an http(s) url"));
    }
    let (authority, tail) = rest.split_once(['/', '#', '?']).unwrap_or((rest, ""));
    if authority.is_empty() {
        return Err(format!("the join link {argument:?} names no Hub"));
    }
    // The ticket rides the fragment's query (the web client's route), a plain query is taken too.
    let query = tail.rsplit_once('#').map(|(_, fragment)| fragment).unwrap_or(tail);
    let query = query.split_once('?').map(|(_, query)| query).unwrap_or(query);
    let mut ticket = None;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        if let Some(("ticket", value)) = pair.split_once('=') {
            ticket = Some(value.to_owned());
        }
    }
    let Some(ticket) = ticket else {
        return Err(format!("the join link {argument:?} carries no ticket"));
    };
    // The link's host only, never the link: it carries the ticket.
    if let Some(refusal) = dsh_gate::tunnel::plain_text_refusal("the join link", scheme, authority) {
        return Err(refusal);
    }
    let ws = if scheme == "https" { "wss" } else { "ws" };
    Ok(JoinLink { ticket, hub: Some(format!("{ws}://{authority}")), origin: Some(format!("{scheme}://{authority}")) })
}

/// The gate's exit code when the Hub revoked this machine (1008 `machine_revoked`).
const EXIT_MACHINE_REVOKED: u8 = 3;
/// The gate's exit code when the machine left the Hub on its own `leave` (1008 `machine_left`).
const EXIT_MACHINE_LEFT: u8 = 4;

/// Remove what makes this machine known to its Hub: the device key and the Hub pin. The
/// two terminal ends of a tunnel (the Hub revoked the machine; the machine left).
fn forget(device_key: &Path) -> Result<(), String> {
    let key = if device_key.is_dir() { device_key.join("identity.json") } else { device_key.to_path_buf() };
    match std::fs::remove_file(&key) {
        Ok(()) => info!("the device key {} is removed", key.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => warn!("no device key at {} to remove", key.display()),
        Err(e) => return Err(format!("cannot remove the device key {}: {e}", key.display())),
    }
    let pin = dsh_gate::pin::pin_path(device_key);
    if dsh_gate::pin::remove(&pin)? {
        info!("the Hub pin {} is removed", pin.display());
    }
    Ok(())
}

/// The control channel: stdin, one command per line. `revoke-access <account id>` and `leave`
/// become the connection phase's text frames; anything else is refused on stderr. The end of
/// stdin ends the reading and nothing else.
async fn control(mut lines: tokio::io::Lines<tokio::io::BufReader<tokio::io::Stdin>>, out: mpsc::UnboundedSender<String>) {
    loop {
        let line = match lines.next_line().await {
            Ok(Some(line)) => line,
            Ok(None) => return,
            Err(e) => {
                warn!("the control channel stopped: {e}");
                return;
            },
        };
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let frame = match line.split_once(' ').map(|(word, rest)| (word, rest.trim())) {
            Some(("revoke-access", account)) if !account.is_empty() && account.bytes().all(|b| b.is_ascii_digit()) => {
                Some(ConnectionMessage::RevokeAccess { account: account.to_owned() })
            },
            Some(("revoke-access", _)) => {
                warn!("revoke-access needs the account's id (a number); the line is ignored");
                None
            },
            Some(("leave", "")) | None if line == "leave" => Some(ConnectionMessage::MachineLeave),
            _ => {
                warn!("unknown control line {line:?}: `revoke-access <account id>` or `leave`");
                None
            },
        };
        if let Some(frame) = frame {
            let text = serde_json::to_string(&frame).expect("a connection message serializes");
            if out.send(text).is_err() {
                return;
            }
        }
    }
}

/// Serve the Hub's tunnel for `args`; with `join`, the hello carries the join ticket and the
/// Hub joined is pinned beside the device key. Without one, a pin for another Hub refuses.
async fn start(args: StartArgs, join: Option<JoinLink>) -> Result<u8, String> {
    let hub = match (&args.hub, &join) {
        (Some(hub), _) => hub.clone(),
        (None, Some(link)) => link.hub.clone().ok_or_else(|| "--hub names the Hub (the ticket alone does not)".to_owned())?,
        (None, None) => return Err("--hub names the Hub (ws://127.0.0.1:50590)".to_owned()),
    };
    let hub_url = TunnelConfig::tunnel_url(&hub)?;
    let identity = load_device_key(&args.device_key)?;
    let capabilities: Value =
        serde_json::from_str(&args.capabilities).map_err(|e| format!("--capabilities is not JSON: {e}"))?;
    let device = dsh_gate::tunnel::device_from_identity(&identity, &args.name)?;
    // The Hub pin (protocol, "Hub pinning", step 1): a join writes it, a start must agree with it.
    let pin_file = dsh_gate::pin::pin_path(&args.device_key);
    let pinned = dsh_gate::pin::read(&pin_file)?;
    let join = match (&join, &pinned) {
        (Some(link), _) => {
            let pin = dsh_gate::pin::HubPin { origin: link.origin.clone().unwrap_or_else(|| hub.clone()), tunnel_url: hub_url.clone() };
            dsh_gate::pin::write(&pin_file, &pin)?;
            info!("pinned to the Hub at {} ({}); leaving or being revoked removes the pin with the device key)", pin.origin, redact(&pin.tunnel_url));
            Some(link.ticket.clone())
        },
        (None, Some(pin)) => {
            if pin.tunnel_url != hub_url {
                return Err(format!("this machine is joined to the Hub at {} ({}) and does not connect to {}; leave it first, then join again with a new link", pin.origin, redact(&pin.tunnel_url), redact(&hub_url)));
            }
            None
        },
        (None, None) => None,
    };
    // The matching code of this join (Q5 of the 2026-12-04 flow review): the ticket and this
    // device's key, so it is the one the Hub's machine list shows only if this gate took the
    // ticket. It is no secret: the person compares it on both screens.
    if let (Some(ticket), Some(signer)) = (&join, &device.hello_auth) {
        let code = page_tunnel::match_code(&page_tunnel::ticket_hash(ticket), &signer.public_key());
        info!("the matching code of this join is {} {}: confirm the machine on the Hub only if its machine list shows the same code", &code[..3], &code[3..]);
    }
    let (launched, upstream) = match (&args.upstream, &args.token_file) {
        (Some(address), Some(token_file)) => {
            // Attach to a running DSH: nothing is launched; the token comes from the file.
            let listener = Listener::parse(address)?;
            if !listener.host.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false) {
                return Err(format!("--upstream {} is not a loopback address", listener.authority()));
            }
            read_token_file(token_file)?;
            info!("attaching to the DSH on {}; minting the official cookie", listener.authority());
            let minter = Arc::new(CookieMinter::new(listener.clone(), TokenSource::File(token_file.clone())));
            mint_with_retries(&minter, MINT_TIMEOUT).await?;
            (None, Arc::new(Upstream::new(listener, minter)))
        },
        (Some(_), None) => return Err("--upstream needs --token-file (a file holding the running DSH's launch token)".to_owned()),
        (None, Some(_)) => return Err("--token-file is only for a running DSH: give --upstream too".to_owned()),
        (None, None) => {
            let (program, arguments) = args.dsh.split_first().ok_or_else(|| "no DSH command after -- (or --upstream and --token-file for a running DSH)".to_owned())?;
            let launched = launch::launch(program, arguments, Duration::from_secs_f64(args.launch_timeout))
                .await
                .map_err(|e: LaunchError| e.to_string())?;
            let listener = launched.listener().clone();
            info!("DSH listens on {}; minting the official cookie", listener.authority());
            let minter = Arc::new(CookieMinter::new(listener.clone(), TokenSource::Fixed(launched.token().to_owned())));
            mint_with_retries(&minter, MINT_TIMEOUT).await?;
            (Some(launched), Arc::new(Upstream::new(listener, minter)))
        },
    };

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let signalled = Arc::new(AtomicBool::new(false));
    tokio::spawn(install_shutdown(shutdown_tx.clone(), signalled.clone()));
    let cfg = TunnelConfig { hub_url, device, caps: vec![CAPABILITY.to_owned()], capabilities, join };
    info!("opening the tunnel to {}", redact(&cfg.hub_url));
    // The tunnel runs in its own task so this side can choose between "DSH exited" and "the
    // tunnel stopped" (run() returns only on shutdown, on an error it cannot recover from, or
    // on a terminal end).
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    tokio::spawn(control(tokio::io::BufReader::new(tokio::io::stdin()).lines(), control_tx));
    let mut tunnel = tokio::spawn(TunnelClient::new(cfg, upstream, shutdown_rx).with_control(control_rx).run());
    let Some(launched) = launched else {
        // Attached to a running DSH: the tunnel is the gate's whole life.
        let code = match (&mut tunnel).await {
            Ok(Ok(())) => 0,
            Ok(Err(TunnelStop::MachineRevoked(reason))) => return revoked(&args.device_key, &reason),
            Ok(Err(TunnelStop::MachineLeft(reason))) => return left(&args.device_key, &reason),
            Ok(Err(e)) => {
                info!("the tunnel stopped (error: {e}); exiting with 1");
                1
            },
            Err(e) => {
                info!("the tunnel task failed: {e}; exiting with 1");
                1
            },
        };
        let code = if signalled.load(Ordering::SeqCst) { 0 } else { code };
        info!("the tunnel stopped; exiting with {code}");
        return Ok(code);
    };
    let (status, code) = tokio::select! {
        status = launched.wait() => {
            // DSH's exit code is the gate's (a signalled DSH counts as 1).
            let code = status.as_ref().and_then(|s| s.code()).unwrap_or(1);
            let status = status.map(|s| s.to_string()).unwrap_or_else(|| "unknown".to_owned());
            info!("DSH exited ({status}); closing the tunnel");
            let _ = shutdown_tx.send(true);
            match (&mut tunnel).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => warn!("the tunnel ended with an error while closing: {e}"),
                Err(e) => warn!("the tunnel task failed while closing: {e}"),
            }
            (status, code)
        },
        result = &mut tunnel => {
            match result {
                Ok(Err(TunnelStop::MachineRevoked(reason))) => return revoked(&args.device_key, &reason),
                Ok(Err(TunnelStop::MachineLeft(reason))) => return left(&args.device_key, &reason),
                Ok(Ok(())) => info!("the tunnel stopped (shutdown); stopping DSH"),
                Ok(Err(e)) => info!("the tunnel stopped (error: {e}); stopping DSH"),
                Err(e) => info!("the tunnel task failed: {e}; stopping DSH"),
            }
            launched.kill().await;
            let status = launched.wait().await.map(|s| s.to_string()).unwrap_or_else(|| "unknown".to_owned());
            (status, 1)
        },
    };
    // A signal asked for the shutdown: a clean exit whatever DSH's own exit looked like.
    let code = if signalled.load(Ordering::SeqCst) { 0 } else { code };
    info!("exiting with {code} (DSH: {status})");
    Ok(u8::try_from(code).unwrap_or(1))
}

/// The Hub revoked this machine: forget the key and the pin, exit `EXIT_MACHINE_REVOKED`.
fn revoked(device_key: &Path, reason: &str) -> Result<u8, String> {
    info!("the Hub revoked this machine ({reason}); removing the device key and the Hub pin, not reconnecting");
    forget(device_key)?;
    info!("exiting with {EXIT_MACHINE_REVOKED}");
    Ok(EXIT_MACHINE_REVOKED)
}

/// The machine left the Hub on its own request: the same, exit `EXIT_MACHINE_LEFT`.
fn left(device_key: &Path, reason: &str) -> Result<u8, String> {
    info!("the machine left the Hub ({reason}); removing the device key and the Hub pin");
    forget(device_key)?;
    info!("exiting with {EXIT_MACHINE_LEFT}");
    Ok(EXIT_MACHINE_LEFT)
}

async fn proxy(args: ProxyArgs) -> Result<u8, String> {
    if !args.listen.ip().is_loopback() {
        return Err(format!("--listen {} is not a loopback address; the proxy serves loopback only", args.listen));
    }
    let listener = Listener::parse(&args.upstream)?;
    if !listener.host.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false) {
        return Err(format!("--upstream {} is not a loopback address", listener.authority()));
    }
    // Fail now on an unreadable or token-less file rather than after binding the listener.
    read_token_file(&args.token_file)?;
    let minter = Arc::new(CookieMinter::new(listener.clone(), TokenSource::File(args.token_file.clone())));
    mint_with_retries(&minter, MINT_TIMEOUT).await?;
    let upstream = Arc::new(Upstream::new(listener.clone(), minter));
    let tcp = TcpListener::bind(args.listen).await.map_err(|e| format!("cannot listen on {}: {e}", args.listen))?;
    info!("proxying {} to DSH at {}", args.listen, listener.authority());
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(install_shutdown(shutdown_tx, Arc::new(AtomicBool::new(false))));
    let stopped = async {
        let mut shutdown_rx = shutdown_rx;
        let _ = shutdown_rx.changed().await;
    };
    Proxy::new(upstream).serve(tcp, stopped).await.map_err(|e| format!("the proxy listener failed: {e}"))?;
    info!("proxy stopped");
    Ok(0)
}

/// Load the device identity from the drc home directory (`identity.json` inside it, created
/// on first use like `drc` does) or from the file itself.
fn load_device_key(path: &Path) -> Result<Identity, String> {
    if path.is_dir() {
        let store = IdentityStore::open(path).map_err(|e| format!("cannot open the device key store at {}: {e}", path.display()))?;
        store.load_or_create("dsh-gate", "", "").map_err(|e| format!("cannot load the device identity in {}: {e}", path.display()))
    } else {
        let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read the device key {}: {e}", path.display()))?;
        serde_json::from_str::<Identity>(&text).map_err(|e| format!("{} is not a drc identity.json: {e}", path.display()))
    }
}

/// Mint the official cookie, retrying while DSH is still opening its listener.
async fn mint_with_retries(minter: &Arc<CookieMinter>, limit: Duration) -> Result<(), String> {
    let started = Instant::now();
    loop {
        match minter.ensure().await {
            Ok(_) => return Ok(()),
            Err(_) if started.elapsed() < limit => tokio::time::sleep(MINT_RETRY).await,
            Err(e) => return Err(format!("cannot mint the official cookie: {e}")),
        }
    }
}

/// Ctrl-C and SIGTERM (where it exists) stop the gate: the first one to arrive wins.
async fn install_shutdown(tx: watch::Sender<bool>, signalled: Arc<AtomicBool>) {
    let (reasons, mut reason_rx) = tokio::sync::mpsc::channel::<&'static str>(1);
    let reasons_ctrl_c = reasons.clone();
    tokio::spawn(async move {
        match tokio::signal::ctrl_c().await {
            Ok(()) => {
                let _ = reasons_ctrl_c.send("Ctrl-C").await;
            }
            Err(e) => warn!("cannot listen for Ctrl-C: {e}"),
        }
    });
    #[cfg(unix)]
    let reasons_unix = reasons.clone();
    #[cfg(unix)]
    tokio::spawn(async move {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut terminate) => {
                if terminate.recv().await.is_some() {
                    let _ = reasons_unix.send("SIGTERM").await;
                }
            }
            Err(e) => warn!("cannot listen for SIGTERM: {e}"),
        }
    });
    if let Some(reason) = reason_rx.recv().await {
        info!("{reason}; shutting down");
        signalled.store(true, Ordering::SeqCst);
        let _ = tx.send(true);
    }
}
