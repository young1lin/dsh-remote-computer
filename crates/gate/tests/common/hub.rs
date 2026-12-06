//! A fake Hub for the gate's tunnel tests: it speaks page-tunnel/0 on `/tunnel`, admits the
//! hello the way the real one does (`parse_hello` and the Ed25519 verification of `auth`),
//! answers `welcome`, expects the machine announcement, sends `tunnel-ready`, then hands the
//! frames of that tunnel to the test.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use drc_client_core::hello_auth;
use drc_protocol::parse_hello;
use futures_util::{SinkExt, StreamExt};
use page_tunnel::{CAPABILITY, ConnectionMessage, Frame, decode, encode};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

/// What the fake announces in `tunnel-ready`, and what it does right after.
#[derive(Clone, Debug)]
pub struct Options {
    pub heartbeat_ms: u32,
    pub max_streams: u32,
    pub max_header_bytes: u32,
    pub max_data_bytes: u32,
    /// Announce `maxMessageBytes` in tunnel-ready: the Hub joins `data-more` pieces. `None`
    /// (the default) is a Hub that predates the pieces, which a gate must never send one to.
    pub max_message_bytes: Option<u32>,
    /// Close the tunnel right after tunnel-ready on the first so many connections (the gate
    /// must reconnect; later connections are served).
    pub close_after_ready: u32,
    /// Send a text frame of a type the gate does not know after tunnel-ready (the gate must ignore it).
    pub broadcast: bool,
    /// Close the first tunnel with 1008 `machine_revoked` right after tunnel-ready (the gate
    /// must treat that as terminal and never reconnect).
    pub revoke_after_ready: bool,
    /// Close the first so many connections with 1013 `store_unavailable` right after the hello,
    /// with no frame before it (the Hub's account store did not answer; the gate must try again).
    pub store_unavailable_first: u32,
}

impl Default for Options {
    fn default() -> Self {
        Options { heartbeat_ms: 15_000, max_streams: 256, max_header_bytes: 64 * 1024, max_data_bytes: 1 << 20, max_message_bytes: None, close_after_ready: 0, broadcast: false, revoke_after_ready: false, store_unavailable_first: 0 }
    }
}

/// What the gate sent on a tunnel.
#[derive(Debug)]
pub enum FromGate {
    Frame(Frame),
    Text(String),
    /// Raw bytes the codec refused.
    Raw(Vec<u8>),
    Closed(Option<(u16, String)>),
}

/// A tunnel the Hub opened with the gate, handed to the test after tunnel-ready.
pub struct Tunnel {
    /// The hello the gate sent (with its auth: the nonce proves a fresh hello per connection).
    pub hello: Value,
    /// The machine announcement the gate sent.
    pub machine: ConnectionMessage,
    /// The limits the Hub announced.
    pub announced: ConnectionMessage,
    to_gate: mpsc::UnboundedSender<Message>,
    from_gate: Mutex<mpsc::UnboundedReceiver<FromGate>>,
}

impl Tunnel {
    /// The Hub sends a frame.
    pub async fn send(&self, frame: Frame) {
        self.to_gate.send(Message::Binary(encode(&frame))).expect("the tunnel is open");
    }

    /// The Hub sends bytes the codec may refuse.
    pub async fn send_raw(&self, bytes: Vec<u8>) {
        self.to_gate.send(Message::Binary(bytes.into())).expect("the tunnel is open");
    }

    /// The Hub sends a text frame (a connection-phase frame or op).
    pub async fn send_text(&self, text: String) {
        self.to_gate.send(Message::text(text)).expect("the tunnel is open");
    }

    /// The Hub closes the tunnel.
    pub fn close(&self, code: u16, reason: &str) {
        let _ = self.to_gate.send(Message::Close(Some(CloseFrame { code: CloseCode::from(code), reason: reason.into() })));
    }

    /// The next frame the gate sent, within the limit; text frames and closures are failures
    /// here (a closed tunnel surfaces as a panic with the reason).
    pub async fn recv(&self) -> Frame {
        loop {
            match self.next().await {
                // The heartbeat is the Hub's business too: a ping is answered, not reported.
                FromGate::Frame(Frame::Ping) => {
                    self.send(Frame::Pong).await;
                }
                FromGate::Frame(frame) => return frame,
                FromGate::Text(text) => panic!("the gate sent text after tunnel-ready: {text}"),
                FromGate::Raw(bytes) => panic!("the gate sent a frame the codec refused: {bytes:02x?}"),
                FromGate::Closed(reason) => panic!("the gate closed the tunnel: {reason:?}"),
            }
        }
    }

    /// The next thing the gate sent, answering a ping on the way.
    pub async fn next_answering_pings(&self) -> FromGate {
        loop {
            match self.next().await {
                FromGate::Frame(Frame::Ping) => {
                    self.send(Frame::Pong).await;
                }
                other => return other,
            }
        }
    }

    pub async fn next(&self) -> FromGate {
        tokio::time::timeout(Duration::from_secs(5), self.from_gate.lock().await.recv()).await.expect("the gate sent a frame within 5 s").expect("the tunnel task is alive")
    }

    /// Wait until the gate closes the tunnel.
    pub async fn expect_closed(&self) {
        loop {
            match self.next().await {
                FromGate::Closed(_) => return,
                other => panic!("expected the gate to close, got {other:?}"),
            }
        }
    }
}

/// The running fake.
pub struct FakeHub {
    pub addr: SocketAddr,
    tunnels: std::sync::Mutex<mpsc::UnboundedReceiver<Tunnel>>,
    connections: Arc<Mutex<u32>>,
    nonces: Arc<Mutex<Vec<String>>>,
}

impl FakeHub {
    /// Start the fake on a free loopback port.
    pub async fn start(options: Options) -> FakeHub {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a loopback listener");
        let addr = listener.local_addr().expect("the bound address");
        let (tunnels_tx, tunnels) = mpsc::unbounded_channel::<Tunnel>();
        let connections = Arc::new(Mutex::new(0u32));
        let counter = connections.clone();
        let nonces = Arc::new(Mutex::new(Vec::new()));
        let nonces_counter = nonces.clone();
        tokio::spawn(async move {
            // Every accepted connection is served in its own task: the gate reconnects.
            let mut set = tokio::task::JoinSet::new();
            loop {
                let Ok((io, _)) = listener.accept().await else { break };
                let tunnels_tx = tunnels_tx.clone();
                let options = options.clone();
                let counter = counter.clone();
                let nonces = nonces_counter.clone();
                set.spawn(async move {
                    if let Err(e) = serve_connection(io, tunnels_tx, options, counter, nonces).await {
                        eprintln!("fake hub: connection ended: {e}");
                    }
                });
            }
        });
        FakeHub { addr, tunnels: std::sync::Mutex::new(tunnels), connections, nonces }
    }

    /// The nonce of every hello that reached the Hub, in order.
    pub async fn hello_nonces(&self) -> Vec<String> {
        self.nonces.lock().await.clone()
    }

    /// The tunnel url of the fake.
    pub fn url(&self) -> String {
        format!("ws://{}/", self.addr)
    }

    /// The next tunnel the gate opened (after tunnel-ready).
    pub async fn next_tunnel(&self) -> Tunnel {
        tokio::time::timeout(Duration::from_secs(10), self.tunnels.lock().unwrap().recv()).await.expect("the gate opened a tunnel within 10 s").expect("the hub is alive")
    }

    pub async fn connections(&self) -> u32 {
        *self.connections.lock().await
    }
}

async fn serve_connection(io: TcpStream, tunnels: mpsc::UnboundedSender<Tunnel>, options: Options, counter: Arc<Mutex<u32>>, nonces: Arc<Mutex<Vec<String>>>) -> Result<(), String> {
    let mut socket = tokio_tungstenite::accept_async(io).await.map_err(|e| format!("the upgrade failed: {e}"))?;
    let conn_id = { let mut c = counter.lock().await; *c += 1; *c };

    // The hello: parsed and verified exactly as the Hub admits a Host.
    let hello = next_json(&mut socket).await?;
    if hello.get("t").and_then(Value::as_str) != Some("hello") {
        return Err(format!("the first frame is not a hello: {hello}"));
    }
    let parsed = parse_hello(&hello).map_err(|e| format!("the hello is malformed: {e:?}"))?;
    let auth = parsed.auth.clone().ok_or("the hello carried no auth")?;
    hello_auth::verify(&parsed, &auth, hello_auth::now_ms()).map_err(|e| format!("the hello credential was refused: {}", e.reason()))?;
    nonces.lock().await.push(auth.nonce.clone());
    if conn_id <= options.store_unavailable_first {
        let _ = socket.close(Some(CloseFrame { code: CloseCode::Again, reason: "store_unavailable".into() })).await;
        return Ok(());
    }
    if parsed.caps.iter().any(|cap| cap == CAPABILITY) {
        // The gate advertises the tunnel capability.
    } else {
        return Err(format!("the hello does not advertise {CAPABILITY}: {:?}", parsed.caps));
    }
    socket.send(Message::text(json!({"t": "welcome", "connId": conn_id}).to_string())).await.map_err(|e| e.to_string())?;

    // The machine announcement, then tunnel-ready.
    let machine_value = next_json(&mut socket).await?;
    let machine: ConnectionMessage = serde_json::from_value(machine_value.clone()).map_err(|e| format!("not a machine announcement: {e}"))?;
    let ConnectionMessage::Machine { id, .. } = &machine else {
        return Err(format!("expected a machine announcement and got: {machine_value}"));
    };
    if id != &parsed.device_id {
        return Err(format!("the machine id {id} is not the hello's device {}", parsed.device_id));
    }
    let announced = ConnectionMessage::TunnelReady {
        heartbeat_ms: options.heartbeat_ms,
        max_streams: options.max_streams,
        max_header_bytes: options.max_header_bytes,
        max_data_bytes: options.max_data_bytes,
        max_message_bytes: options.max_message_bytes,
    };
    socket.send(Message::text(serde_json::to_string(&announced).expect("tunnel-ready serializes"))).await.map_err(|e| e.to_string())?;
    if options.broadcast {
        socket.send(Message::text(json!({"t": "future.frame", "note": "a type this gate does not know"}).to_string())).await.map_err(|e| e.to_string())?;
    }
    if conn_id <= options.close_after_ready {
        let _ = socket.close(Some(CloseFrame { code: CloseCode::Away, reason: "fake Hub restarts".into() })).await;
        return Ok(());
    }
    if options.revoke_after_ready && conn_id == 1 {
        let _ = socket.close(Some(CloseFrame { code: CloseCode::Policy, reason: "machine_revoked: the Hub revoked this machine".into() })).await;
        return Ok(());
    }

    let (to_gate_tx, mut to_gate_rx) = mpsc::unbounded_channel::<Message>();
    let (from_gate_tx, from_gate_rx) = mpsc::unbounded_channel::<FromGate>();
    let _ = tunnels.send(Tunnel { hello, machine, announced, to_gate: to_gate_tx, from_gate: Mutex::new(from_gate_rx) });

    let (mut sink, mut stream) = socket.split();
    let writer = tokio::spawn(async move {
        while let Some(message) = to_gate_rx.recv().await {
            if sink.send(message).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    loop {
        match stream.next().await {
            Some(Ok(Message::Binary(bytes))) => {
                let from = match decode(&bytes) {
                    Ok(frame) => FromGate::Frame(frame),
                    Err(_) => FromGate::Raw(bytes.to_vec()),
                };
                if from_gate_tx.send(from).is_err() {
                    break;
                }
            }
            Some(Ok(Message::Text(text))) => {
                if from_gate_tx.send(FromGate::Text(text.to_string())).is_err() {
                    break;
                }
            }
            Some(Ok(Message::Close(_))) | None => {
                let _ = from_gate_tx.send(FromGate::Closed(None));
                break;
            }
            Some(Ok(_)) => {}
            Some(Err(e)) => {
                if !matches!(e, WsError::ConnectionClosed | WsError::AlreadyClosed) {
                    eprintln!("fake hub: read error: {e}");
                }
                let _ = from_gate_tx.send(FromGate::Closed(None));
                break;
            }
        }
    }
    let _ = writer.await;
    Ok(())
}

/// The next JSON text frame.
async fn next_json(socket: &mut tokio_tungstenite::WebSocketStream<TcpStream>) -> Result<Value, String> {
    match tokio::time::timeout(Duration::from_secs(5), socket.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => serde_json::from_str(text.as_str()).map_err(|e| format!("not JSON: {e}")),
        Ok(Some(Ok(other))) => Err(format!("expected text and got {other:?}")),
        Ok(Some(Err(e))) => Err(format!("the socket failed: {e}")),
        Ok(None) => Err("the gate closed the connection".to_owned()),
        Err(_) => Err("nothing came within 5 s".to_owned()),
    }
}

