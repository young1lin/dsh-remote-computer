//! Binary entry: binds the listener, mounts the router of `dsh_remote_hub::router` (`GET /healthz`,
//! `GET /tunnel`, the account API and the embedded web app), and shuts down
//! gracefully on SIGINT/SIGTERM. `dsh-remote-hub account ...` manages Hub accounts on the Hub
//! host (the only way accounts are created: `account add` asks for no password but
//! prints a one-time invitation URL at which the browser registers a passkey, or at which the
//! person sets the account's password (`account add <name> password`, the way in where the Hub
//! has an IP address for its origin); `account
//! password` sets a password; `account delete` and `account admin` are the command line's half
//! of the administrators of 2026-12-05, whose web half is the Users page);
//! `dsh-remote-hub device allow|list|revoke`
//! keeps the device allowlist (the SSH-like path, beside a machine's join);
//! `dsh-remote-hub machine list|grant|revoke` keeps the grants that let an account open a
//! machine's page through its gate (page-tunnel/0, record
//! docs/implement/hub-tunnel-v0-2026-12-03.md).
//! The setting HUB_ADMISSION=open|closed (default closed) decides whether a hello must prove
//! an allowlisted key. Passkeys need a public origin whose host is a
//! domain name (browsers refuse an IP literal as the relying party id): DSH_HUB_PUBLIC_ORIGIN.

use std::io::IsTerminal;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use dsh_remote_hub::{
    accounts::{AccountError, AccountSummary, Accounts, PasswordPolicy},
    allowlist,
    audit::{self, kind, Actor, Event},
    conn::ConnConfig,
    dotenv,
    hub::{system_clock, Admission, Hub},
    hub_events,
    log_info,
    log_warn,
    logging,
    passkeys::{Invitation, InvitationMethod, PasskeyError},
    machine_grants,
    router::{AppState, PublicOrigin},
    store::{describe, Store, StoreError},
    traffic_sampler,
    traffic_store,
    tunnel::TunnelState,
    webauthn::{PasskeyPolicy, RelyingParty},
};

const USAGE: &str = "dsh-remote-hub [--bind ADDR:PORT] [--public-origin URL]
dsh-remote-hub --version
dsh-remote-hub account add <name> [passkey|password]
dsh-remote-hub account invite <name> [passkey|password]
dsh-remote-hub account password <name>
dsh-remote-hub account totp <name> [--clear]
dsh-remote-hub account list
dsh-remote-hub account admin <name> [--off]
dsh-remote-hub account delete <name>
dsh-remote-hub account disable <name> | enable <name>
dsh-remote-hub account sessions <name>
dsh-remote-hub account revoke-session <session-id>
dsh-remote-hub device allow <deviceId> --key <base64url ed25519 public key> [--label TEXT] [--by NAME]
dsh-remote-hub device list
dsh-remote-hub device revoke <deviceId>
dsh-remote-hub machine list
dsh-remote-hub machine grant <machine-id> <account>
dsh-remote-hub machine revoke <machine-id> <account>

DSH Remote Computer Hub: the web client, the account login and admission
(allowlisted devices only, HUB_ADMISSION=closed by default).
  --bind ADDR:PORT      listen address (default 0.0.0.0:50590; env DSH_HUB_BIND overrides)
  --public-origin URL   the origin browsers reach the Hub at: the scope of the session cookie,
                        the Origin boundary, the CSP and the WebAuthn relying party (default
                        http://127.0.0.1:50590; env DSH_HUB_PUBLIC_ORIGIN overrides). Cookies are
                        Secure only for https. Passkeys need a host name: browsers refuse an IP
                        literal as the relying party id, so use http://localhost:<port> for them.
  DSH_HUB_PING_MS       heartbeat interval in milliseconds (default 20000, protocol value)
  (page-tunnel/0)         a machine's page lives under /m/<machine-id>/ on the Hub's own
                        origin (no domain name needed): such a request is relayed to that
                        machine's gate; the signed-in account needs an access to the machine
                        (machine grant, or a confirmed join).
  HUB_ADMISSION         open | closed (default closed): closed admits a hello only under an
                        allowlisted device key; open lets every hello join without a proof and
                        logs a start-up warning. Closed needs DRC_PG_URL. A hello that carries an
                        account session is refused in both.
  DRC_PG_URL            postgresql:// URL (env or .env in the working directory): enables
                        PostgreSQL persistence and accounts; unset = in-memory only and the
                        login answers 503. Never printed.
  DRC_SECRETS_KEY_FILE  the file with the key each authenticator secret is sealed under (env or
                        .env; needed with DRC_PG_URL): 32 bytes as base64. The Hub creates it
                        with 32 random bytes, readable by its user only, when it does not
                        exist. Keep it beside the database's backups: without it no sealed
                        secret opens and every account sets its authenticator up again.
  account ...           manages Hub accounts on this host (needs DRC_PG_URL); JSON on stdout.
                        `account add` creates the account and prints a one-time invitation URL
                        (DSH_HUB_PUBLIC_ORIGIN + /register#invitation=...) valid 15 minutes: at it
                        the browser registers a passkey, or the person sets the account's password
                        (a password link, the way in on an IP origin where no browser makes a
                        passkey). The word is optional: a passkey where the Hub has them (its
                        JSON says \"passkeys\": true), else a password; `account invite` prints a new
                        link of either kind. A password piped in (one line on stdin) is set too
                        and reported as \"passwordSet\". `account password` sets one (prompted twice,
                        not echoed). The first account is an administrator (\"admin\": true in
                        the list): it manages accounts on the web's Users page; `account admin`
                        makes another one (--off unmakes it; the last one stays). `account
                        delete` removes an account with its sessions, and the machines only it
                        could reach. Passwords are read from the terminal or stdin, never from
                        argv. A running Hub on the same database hears of a deleted or
                        disabled account and of a revoked session at once (it ends their
                        pages and the removed machines' tunnels).
  device ...            the device allowlist (needs DRC_PG_URL); JSON on stdout. Read the
                         device id and public key of a plugin from its config (hub card, \"Device
                         identity\"); a hello of that device under that key joins without an account.
  machine ...           the machine grants (needs DRC_PG_URL); JSON on stdout. The machine id is
                         the gate's deviceId; a grant is an access with an expiry (there
                         are no permission levels). No grant means no access, and a revoke keeps the row.
";

/// The admission setting; closed by default (owner decision 2026-12-02).
const ADMISSION_ENV: &str = "HUB_ADMISSION";

#[tokio::main]
async fn main() -> ExitCode {
    if std::env::args().nth(1).is_some_and(|arg| arg == "--version" || arg == "-V") {
        println!("dsh-remote-hub {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let command = match parse_args() {
        Ok(command) => command,
        Err(ConfigError::Usage(text)) => {
            println!("{text}");
            return ExitCode::SUCCESS;
        }
        Err(ConfigError::Invalid(text)) => {
            eprintln!("config error: {text}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match command {
        Command::Serve(config) => serve(config).await,
        Command::Account(command) => account_command(command).await,
        Command::Device(command) => device_command(command).await,
        Command::Machine(command) => machine_command(command).await,
    }
}

/// `dsh-remote-hub` without a subcommand: the Hub.
async fn serve(cfg: Config) -> ExitCode {
    let listener = match tokio::net::TcpListener::bind(cfg.bind).await {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("cannot bind {}: {e}", cfg.bind);
            return ExitCode::from(1);
        }
    };
    let admission = cfg.admission;
    // One clock for the peer table and the account store (tests inject theirs).
    let clock = system_clock();
    // PostgreSQL persistence is opt-in through DRC_PG_URL (environment, then .env in the
    // working directory). The URL is never logged; only its host and database are.
    let (hub, sealer) = match open_store(clock.clone()).await {
        Ok(opened) => opened,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    // Accounts live in PostgreSQL; without it the login routes answer 503 and the
    // web app still loads (the page shows why it cannot sign in).
    let accounts = match (hub.store().pool(), sealer) {
        (Some(pool), Some(sealer)) => {
            let policy = PasswordPolicy::PAIRING;
            log_info!("accounts enabled hash=argon2id m_kib={} t={} p={} attempts_per_minute={}", policy.m_cost_kib, policy.t_cost, policy.p_cost, dsh_remote_hub::accounts::LOGIN_ATTEMPTS_PER_MINUTE);
            // The Hub as a WebAuthn relying party for its public origin. The origin's
            // host must be a domain name (browsers refuse an IP literal): without it the passkey
            // routes answer 503 and the web shows why; the rest of the Hub runs on.
            let relying_party = match RelyingParty::new(&cfg.public_origin.url(), PasskeyPolicy::PRODUCTION, clock.clone()) {
                Ok(rp) => {
                    log_info!("passkeys enabled rp_id={} resident_key=required user_verification=required algorithms=ES256,ES384,RS256,EdDSA", rp.rp_id());
                    Some(rp)
                }
                Err(error) => {
                    log_warn!("passkeys disabled: {}", error.message());
                    None
                }
            };
            Some(Arc::new(Accounts::new(pool.clone(), policy, clock.clone()).with_passkeys(relying_party).with_secrets(sealer)))
        }
        _ => {
            log_warn!("accounts disabled (DRC_PG_URL unset): the web login answers 503");
            None
        }
    };
    // A session the account store ends (logout, a disabled account, a revoked
    // session) also closes the connections the Hub admitted with it (1008 "session ended").
    if let Some(accounts) = &accounts {
        accounts.end_sessions_through(hub.clone());
    }
    let state = AppState { hub: hub.clone(), conn: cfg.conn, origin: cfg.public_origin.clone(), accounts, tunnel: cfg.tunnel };
    hub.set_admission(admission);
    match (admission, hub.store().enabled()) {
        (Admission::Open, _) => log_warn!("admission=open: every hello joins without a proof (set {ADMISSION_ENV}=closed once the machines are allowlisted)"),
        (Admission::Closed, false) => log_warn!("admission=closed without PostgreSQL (DRC_PG_URL unset): nothing can be proved, so every hello is refused"),
        (Admission::Closed, true) => log_info!("admission=closed: a hello must prove an allowlisted device key"),
    }
    if let Some(pool) = hub.store().pool().cloned() {
        // page-tunnel/0: a `machine revoke` of the command line NOTIFYs, and the live pages of
        // that account on that machine close at once (the next request reads the table anyway).
        let grants_hub = hub.clone();
        tokio::spawn(machine_grants::listen(pool.clone(), move |change| {
            let closed = grants_hub.tunnels().on_grant_change(change);
            if closed > 0 {
                log_info!("machine grant change ended streams machine={} account={} revoked={} streams={closed}", change.machine_id, change.account_id, change.revoked);
            }
            // The presence tap: a command-line revoke ends the account's presence of the machine
            // (a web/machine revoke publishes at its own call site); a grant tells the account to
            // refetch its machines list.
            let now = grants_hub.now_ms();
            if change.revoked {
                if !matches!(change.by.as_deref(), Some("web") | Some("machine")) {
                    grants_hub.tunnels().revoke_presence(&change.machine_id, change.account_id, now);
                }
            } else {
                grants_hub.tunnels().bus().publish_text(change.account_id, serde_json::json!({ "t": "presence.invalidate", "machineId": change.machine_id, "at": now }));
            }
        }));
        // Traffic: seed the cumulative per-account x machine totals from the table so they
        // continue across a restart, then flush counter deltas every few seconds
        // (docs/designs/hub-traffic-2026-12-07.md).
        let traffic = hub.tunnels().traffic();
        match traffic_store::load_all(&pool).await {
            Ok(rows) => {
                let count = rows.len();
                for row in rows {
                    traffic.seed(row.account_id, &row.machine_id, row.values);
                }
                log_info!("traffic seeded rows={count}");
            }
            Err(e) => log_warn!("traffic not seeded error=\"{e}\""),
        }
        // The live sampler starts AFTER the seed: its first tick baselines the restored
        // totals (no seed spike), then it publishes per-account rates to the bus every second
        // (docs/designs/hub-event-bus-2026-12-07.md, section 5.1).
        let sampler_hub = hub.clone();
        tokio::spawn(traffic_sampler::run(hub.tunnels().sampler(), hub.tunnels().bus(), move || sampler_hub.now_ms()));
        tokio::spawn(flush_traffic(hub.clone()));
        // What the command line ends in its own process (a deleted or disabled account, a
        // revoked session, the machines a deletion removed) it NOTIFYs; this Hub ends their
        // streams, machine cookies and tunnels as its own store would have.
        let events_hub = hub.clone();
        tokio::spawn(hub_events::listen(pool, move |event| hub_events::apply(&events_hub, event)));
        // The account session rows (expired or revoked) are pruned every ten minutes
        // after the retention (DRC_PG_RETENTION_DAYS, default 30).
        let retention_days: i32 = dotenv::lookup("DRC_PG_RETENTION_DAYS").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(30);
        log_info!("session retention enabled retention_days={retention_days}");
        // The audit trail keeps a year unless DRC_AUDIT_RETENTION_DAYS says otherwise (0 keeps
        // every record); the same ten-minute sweep prunes it.
        let audit_days: i64 = dotenv::lookup("DRC_AUDIT_RETENTION_DAYS").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(audit::DEFAULT_RETENTION_DAYS);
        log_info!("audit retention retention_days={audit_days}{}", if audit_days <= 0 { " (kept)" } else { "" });
        tokio::spawn(sweep_sessions(state.hub.clone(), retention_days, audit_days));
        tokio::spawn(record_expired_accesses(state.hub.clone()));
    }
    // A live stream ends when the sign-in or the access that admitted it ends.
    tokio::spawn(dsh_remote_hub::bus_ws::expiry_sweep(state.hub.clone(), state.accounts.clone()));
    log_info!("page tunnel routing=/m/<machine-id>/ heartbeat_ms={} max_streams={}", state.tunnel.config.heartbeat.as_millis(), state.tunnel.config.max_streams);
    log_info!(
        "hub listening addr={} public_origin={} tunnel=/tunnel ping_interval_ms={} max_missed_pongs={} admission={} web_app={}",
        cfg.bind,
        cfg.public_origin,
        cfg.conn.ping_interval.as_millis(),
        cfg.conn.max_missed_pongs,
        admission.as_str(),
        if dsh_remote_hub::web::BUILT { "embedded" } else { "placeholder (apps/web/dist missing)" }
    );

    let app = dsh_remote_hub::router::router(state.clone());
    let shutdown_hub = state.hub.clone();
    let server = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(async move {
        shutdown_signal().await;
        let peers = shutdown_hub.shutdown();
        log_info!("shutting down; closing {peers} peer(s)");
    });
    let served = server.await;
    if let Err(e) = &served {
        eprintln!("server error: {e}");
    }
    // Connection tasks flush their Close frames and exit; bound the wait so a dead
    // peer cannot keep the process alive.
    let drained = state.hub.wait_idle(Duration::from_secs(5)).await;
    // Flush what the closing connections recorded, then release the LISTEN task.
    state.hub.flush_writes();
    state.hub.store().flush().await;
    log_info!("hub stopped connections_drained={drained}");
    if served.is_err() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// Connect to PostgreSQL when DRC_PG_URL is set (environment or `.env`), apply the migrations,
/// load the key the authenticator secrets are sealed under (sealing what an earlier Hub left
/// in clear) and build the Hub on the store, seeded with the device keys pinned so far (reading
/// them is as fatal as connecting: serving without them would let the next hello pin a
/// different key for a device). Without the URL the Hub stays in memory, with no key.
async fn open_store(clock: dsh_remote_hub::hub::Clock) -> Result<(Arc<Hub>, Option<dsh_remote_hub::sealed::Sealer>), String> {
    let Some(url) = dotenv::lookup("DRC_PG_URL").map_err(|e| e.to_string())? else {
        log_info!("postgres disabled (DRC_PG_URL unset): in-memory only");
        return Ok((Arc::new(Hub::with_clock(clock)), None));
    };
    let store = Store::connect(&url).await.map_err(|e| {
        log_warn!("{} target={}", e, describe(&url));
        e.to_string()
    })?;
    log_info!("postgres enabled target={}", describe(&url));
    // The authenticator secrets are sealed under a key outside the database (2026-12-06): it is
    // loaded before anything reads a secret, and what an earlier Hub left in clear is sealed now.
    let sealer = dsh_remote_hub::sealed::load().map_err(|error| {
        eprintln!("cannot load the secrets key: {error}");
        error.to_string()
    })?;
    let pool = store.pool().expect("a connected store has a pool");
    let sealed = dsh_remote_hub::sealed::seal_clear_totp(pool, &sealer, None).await.map_err(|e| {
        eprintln!("cannot seal the authenticator secrets held in clear: {e}");
        e.to_string()
    })?;
    // The start also counts the sealed rows this key does not open (a key file replaced, a row
    // from another Hub's backup) and says so: those accounts cannot sign in with a code until an
    // administrator resets the factor, and none of their codes is ever checked against clear.
    let survey = dsh_remote_hub::sealed::survey(pool, &sealer, None).await.map_err(|e| e.to_string())?;
    log_info!("authenticator secrets sealed at rest key={} in_clear_sealed={sealed} sealed_rows={} unopenable={}", dsh_remote_hub::sealed::KEY_FILE_VARIABLE, survey.sealed, survey.unopenable);
    if survey.unopenable > 0 {
        log_warn!("{} sealed authenticator secrets do not open under this key: those accounts cannot sign in with a code until an administrator resets the factor (account totp <name> --clear)", survey.unopenable);
    }
    let keys = match store.device_keys().await {
        Ok(keys) => keys,
        Err(e) => {
            eprintln!("cannot read device_keys: {e}");
            return Err(e.to_string());
        }
    };
    log_info!("device keys loaded count={}", keys.len());
    Ok((Arc::new(Hub::with_clock_store_and_keys(clock, store, keys)), Some(sealer)))
}

/// The account session rows (expired or revoked) are pruned every ten minutes after
/// the retention, and the audit records after theirs; the task ends when the Hub is dropped.
async fn sweep_sessions(hub: Arc<Hub>, retention_days: i32, audit_days: i64) {
    let mut ticker = tokio::time::interval(Duration::from_secs(600));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        hub.store().prune_sessions(retention_days).await;
        if let Some(pool) = hub.store().pool() {
            match audit::prune(pool, audit_days, hub.now_ms()).await {
                Ok(0) => {}
                Ok(deleted) => log_info!("audit records pruned deleted={deleted} retention_days={audit_days}"),
                Err(e) => log_warn!("audit prune failed error=\"{e}\""),
            }
            // The hourly traffic buckets keep 90 days (the event-bus design, section 5.2).
            match traffic_store::prune_buckets(pool, hub.now_ms()).await {
                Ok(0) => {}
                Ok(deleted) => log_info!("traffic buckets pruned deleted={deleted} retention_days={}", traffic_store::BUCKET_RETENTION_DAYS),
                Err(e) => log_warn!("traffic bucket prune failed error=\"{e}\""),
            }
        }
    }
}

/// How often the Hub writes the audit record of an access whose end passed: the record carries
/// the end itself as its time, so the delay shows nowhere but in when it appears.
const ACCESS_EXPIRY_RECORD_EVERY: Duration = Duration::from_secs(60);

/// The sweep of [`audit::record_expired_accesses`], for the life of the process.
async fn record_expired_accesses(hub: Arc<Hub>) {
    let mut ticker = tokio::time::interval(ACCESS_EXPIRY_RECORD_EVERY);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let Some(pool) = hub.store().pool() else { return };
        match audit::record_expired_accesses(pool, hub.now_ms()).await {
            Ok(0) => {}
            Ok(written) => log_info!("audit recorded expired accesses count={written}"),
            Err(e) => log_warn!("audit expiry records failed error=\"{e}\""),
        }
    }
}

/// How often the Hub flushes traffic counter deltas to PostgreSQL.
const TRAFFIC_FLUSH_EVERY: Duration = Duration::from_secs(5);

/// Drain the per-account x machine traffic deltas and add them to the stored totals, for the
/// life of the process. A flush that fails puts its deltas back so the next tick retries them.
async fn flush_traffic(hub: Arc<Hub>) {
    let mut ticker = tokio::time::interval(TRAFFIC_FLUSH_EVERY);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        let Some(pool) = hub.store().pool() else { return };
        let traffic = hub.tunnels().traffic();
        let deltas = traffic.drain_deltas();
        if deltas.is_empty() {
            continue;
        }
        // Both tables in one transaction: the cumulative totals and the current hour bucket
        // (docs/designs/hub-event-bus-2026-12-07.md, section 5.2).
        if let Err(e) = traffic_store::flush_deltas(pool, &deltas, hub.now_ms()).await {
            log_warn!("traffic flush failed error=\"{e}\"");
            traffic.restore_deltas(&deltas);
        }
    }
}

/// The wall clock of the machine and device commands' audit records.
fn now_ms() -> u64 {
    system_clock()()
}

/// Write the audit record of a command-line action that succeeded, at `at_ms`.
async fn cli_record(pool: &sqlx::PgPool, at_ms: u64, event: Event) {
    // The command line runs in its own process with no bus: its records appear on the next resync.
    audit::record(pool, at_ms, event, None).await;
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigint = signal(SignalKind::interrupt()).expect("install SIGINT handler");
        let mut sigterm = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! {
            _ = sigint.recv() => log_info!("signal SIGINT"),
            _ = sigterm.recv() => log_info!("signal SIGTERM"),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        log_info!("signal ctrl_c");
    }
}

struct Config {
    bind: SocketAddr,
    public_origin: PublicOrigin,
    conn: ConnConfig,
    /// HUB_ADMISSION, closed by default.
    admission: Admission,
    /// The machine Host suffix and the tunnel's limits.
    tunnel: TunnelState,
}

enum Command {
    Serve(Config),
    Account(AccountCommand),
    Device(DeviceCommand),
    Machine(MachineCommand),
}

enum MachineCommand {
    List,
    Grant { machine_id: String, account: String },
    Revoke { machine_id: String, account: String },
}

enum DeviceCommand {
    Allow { device_id: String, key: String, label: String, by: Option<String> },
    List,
    Revoke { device_id: String },
}

enum AccountCommand {
    /// The invitation's method when the word was given; none is the one this Hub can use.
    Add { name: String, method: Option<InvitationMethod> },
    Invite { name: String, method: Option<InvitationMethod> },
    Password(String),
    /// The second factor: its state, or --clear to reset it (never its secret).
    Totp { name: String, clear: bool },
    List,
    /// Make the account an administrator (`on`) or not.
    Admin { name: String, on: bool },
    Delete(String),
    Disable(String),
    Enable(String),
    Sessions(String),
    RevokeSession(String),
}

enum ConfigError {
    Usage(String),
    Invalid(String),
}

fn parse_args() -> Result<Command, ConfigError> {
    let mut args = std::env::args().skip(1);
    let mut bind: Option<String> = None;
    let mut public_origin: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => {
                bind = Some(args.next().ok_or_else(|| ConfigError::Invalid("--bind requires an ADDR:PORT value".into()))?);
            }
            "--public-origin" => {
                public_origin = Some(args.next().ok_or_else(|| ConfigError::Invalid("--public-origin requires a URL value".into()))?);
            }
            "--help" | "-h" => return Err(ConfigError::Usage(USAGE.into())),
            "account" => return parse_account(&mut args),
            "device" => return parse_device(&mut args),
            "machine" => return parse_machine(&mut args),
            other => {
                return Err(ConfigError::Invalid(format!("unknown argument {other:?}")));
            }
        }
    }
    let bind = bind
        .or_else(|| std::env::var("DSH_HUB_BIND").ok())
        .unwrap_or_else(|| "0.0.0.0:50590".to_owned());
    let bind: SocketAddr = bind
        .parse()
        .map_err(|_| ConfigError::Invalid(format!("invalid bind address {bind:?}")))?;
    let public_origin_text = public_origin
        .or_else(|| std::env::var("DSH_HUB_PUBLIC_ORIGIN").ok())
        .unwrap_or_else(|| "http://127.0.0.1:50590".to_owned());
    let public_origin = PublicOrigin::parse(&public_origin_text).map_err(ConfigError::Invalid)?;
    let ping_ms: u64 = match std::env::var("DSH_HUB_PING_MS") {
        Ok(raw) => raw
            .parse()
            .map_err(|_| ConfigError::Invalid(format!("invalid DSH_HUB_PING_MS {raw:?}")))?,
        Err(_) => 20_000,
    };
    let ping_ms = ping_ms.max(1);
    let admission = match dotenv::lookup(ADMISSION_ENV) {
        Ok(None) => Admission::Closed,
        Ok(Some(text)) => Admission::parse(&text).map_err(ConfigError::Invalid)?,
        Err(e) => return Err(ConfigError::Invalid(format!("{ADMISSION_ENV}: {e}"))),
    };
    let tunnel = TunnelState::default();
    Ok(Command::Serve(Config {
        bind,
        public_origin,
        conn: ConnConfig {
            ping_interval: Duration::from_millis(ping_ms),
            max_missed_pongs: 2,
        },
        admission,
        tunnel,
    }))
}

/// The word after an account command's name: the invitation's method, when given (`passkey` or
/// `password`). Anything else is a usage error, and so is a second word: the command takes a
/// name and at most one method.
fn invitation_method(args: &mut impl Iterator<Item = String>) -> Result<Option<InvitationMethod>, ConfigError> {
    let method = match args.next().as_deref() {
        None => None,
        Some("passkey") => Some(InvitationMethod::Passkey),
        Some("password") => Some(InvitationMethod::Password),
        Some(other) => return Err(ConfigError::Invalid(format!("account: {other} is not an invitation's method: passkey or password"))),
    };
    match args.next() {
        None => Ok(method),
        Some(extra) => Err(ConfigError::Invalid(format!("account: {extra} is not an invitation's method: passkey or password"))),
    }
}

fn parse_account(args: &mut impl Iterator<Item = String>) -> Result<Command, ConfigError> {
    let invalid = |m: &str| ConfigError::Invalid(format!("account: {m}"));
    let mut subcommand = args.next();
    // `dsh-remote-hub account` (nothing after it) is a usage error naming the subcommands.
    if subcommand.as_deref() == Some("--help") || subcommand.as_deref() == Some("-h") {
        subcommand = None;
    }
    match subcommand.as_deref() {
        Some("add") => {
            let name = args.next().ok_or_else(|| invalid("add needs a name"))?;
            let method = invitation_method(args)?;
            Ok(Command::Account(AccountCommand::Add { name, method }))
        }
        Some("invite") => {
            let name = args.next().ok_or_else(|| invalid("invite needs a name"))?;
            let method = invitation_method(args)?;
            Ok(Command::Account(AccountCommand::Invite { name, method }))
        }
        Some("password") => Ok(Command::Account(AccountCommand::Password(args.next().ok_or_else(|| invalid("password needs a name"))?))),
        Some("admin") => {
            let name = args.next().ok_or_else(|| invalid("admin needs a name"))?;
            let mut on = true;
            for arg in args.by_ref() {
                match arg.as_str() {
                    "--off" => on = false,
                    other => return Err(invalid(&format!("unknown argument {other:?}"))),
                }
            }
            Ok(Command::Account(AccountCommand::Admin { name, on }))
        }
        Some("delete") => Ok(Command::Account(AccountCommand::Delete(args.next().ok_or_else(|| invalid("delete needs a name"))?))),
        Some("totp") => {
            let name = args.next().ok_or_else(|| invalid("totp needs a name"))?;
            let mut clear = false;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--clear" => clear = true,
                    other => return Err(invalid(&format!("unknown argument {other:?}"))),
                }
            }
            Ok(Command::Account(AccountCommand::Totp { name, clear }))
        }
        Some("list") => Ok(Command::Account(AccountCommand::List)),
        Some("disable") => Ok(Command::Account(AccountCommand::Disable(args.next().ok_or_else(|| invalid("disable needs a name"))?))),
        Some("enable") => Ok(Command::Account(AccountCommand::Enable(args.next().ok_or_else(|| invalid("enable needs a name"))?))),
        Some("sessions") => Ok(Command::Account(AccountCommand::Sessions(args.next().ok_or_else(|| invalid("sessions needs a name"))?))),
        Some("revoke-session") => Ok(Command::Account(AccountCommand::RevokeSession(args.next().ok_or_else(|| invalid("revoke-session needs a session id"))?))),
        _ => Err(ConfigError::Usage(USAGE.into())),
    }
}

/// The options every `device` subcommand takes after its positional argument.
struct DeviceArgs {
    key: Option<String>,
    label: String,
    by: Option<String>,
}

impl DeviceArgs {
    fn parse(args: &mut impl Iterator<Item = String>) -> Result<Self, ConfigError> {
        let invalid = |m: &str| ConfigError::Invalid(format!("device: {m}"));
        let mut parsed = DeviceArgs { key: None, label: String::new(), by: None };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--key" => parsed.key = Some(args.next().ok_or_else(|| invalid("--key requires a value"))?),
                "--label" => parsed.label = args.next().ok_or_else(|| invalid("--label requires a value"))?,
                "--by" => parsed.by = Some(args.next().ok_or_else(|| invalid("--by requires a value"))?),
                other => return Err(invalid(&format!("unknown argument {other:?}"))),
            }
        }
        Ok(parsed)
    }
}

fn parse_device(args: &mut impl Iterator<Item = String>) -> Result<Command, ConfigError> {
    let invalid = |m: &str| ConfigError::Invalid(format!("device: {m}"));
    let mut subcommand = args.next();
    if subcommand.as_deref() == Some("--help") || subcommand.as_deref() == Some("-h") {
        subcommand = None;
    }
    match subcommand.as_deref() {
        Some("allow") => {
            let device_id = args.next().ok_or_else(|| invalid("allow needs a device id"))?;
            let mut common = DeviceArgs::parse(args)?;
            let key = common.key.take().ok_or_else(|| invalid("allow needs --key <base64url ed25519 public key>"))?;
            Ok(Command::Device(DeviceCommand::Allow { device_id, key, label: common.label, by: common.by }))
        }
        Some("list") => {
            DeviceArgs::parse(args)?;
            Ok(Command::Device(DeviceCommand::List))
        }
        Some("revoke") => {
            let device_id = args.next().ok_or_else(|| invalid("revoke needs a device id"))?;
            DeviceArgs::parse(args)?;
            Ok(Command::Device(DeviceCommand::Revoke { device_id }))
        }
        _ => Err(ConfigError::Usage(USAGE.into())),
    }
}

fn parse_machine(args: &mut impl Iterator<Item = String>) -> Result<Command, ConfigError> {
    let invalid = |m: &str| ConfigError::Invalid(format!("machine: {m}"));
    let mut subcommand = args.next();
    if subcommand.as_deref() == Some("--help") || subcommand.as_deref() == Some("-h") {
        subcommand = None;
    }
    match subcommand.as_deref() {
        Some("list") => Ok(Command::Machine(MachineCommand::List)),
        Some("grant") => {
            let machine_id = args.next().ok_or_else(|| invalid("grant needs a machine id"))?;
            let account = args.next().ok_or_else(|| invalid("grant needs an account name"))?;
            // There are no permission levels (the owner's decision of 2026-12-03): a third word is
            // refused rather than ignored, so a stale habit of `... <read|operate|admin>` fails
            // loudly instead of granting something else than it meant.
            if args.next().is_some() {
                return Err(invalid("machine grant takes a machine id and an account name only; there is no level"));
            }
            Ok(Command::Machine(MachineCommand::Grant { machine_id, account }))
        }
        Some("revoke") => {
            let machine_id = args.next().ok_or_else(|| invalid("revoke needs a machine id"))?;
            let account = args.next().ok_or_else(|| invalid("revoke needs an account name"))?;
            Ok(Command::Machine(MachineCommand::Revoke { machine_id, account }))
        }
        _ => Err(ConfigError::Usage(USAGE.into())),
    }
}

/// `dsh-remote-hub machine ...`: the operator's machine grants (page-tunnel/0), JSON on
/// stdout, diagnostics on stderr. Exit 0 on success, 2 for a refused request, 1 for a store
/// that cannot be reached.
async fn machine_command(command: MachineCommand) -> ExitCode {
    logging::to_stderr();
    let Some(url) = dotenv::lookup("DRC_PG_URL").ok().flatten() else {
        eprintln!("machine: DRC_PG_URL is not set (environment or .env in the working directory); machine grants need PostgreSQL");
        return ExitCode::from(1);
    };
    let store = match Store::connect(&url).await {
        Ok(store) => store,
        Err(e) => {
            eprintln!("machine: {e} target={}", describe(&url));
            return ExitCode::from(1);
        }
    };
    let pool = store.pool().expect("a connected store has a pool").clone();
    let store_error = |e: StoreError| (e.to_string(), 1u8);
    let outcome: Result<String, (String, u8)> = match command {
        MachineCommand::List => machine_grants::list(&pool)
            .await
            .map_err(store_error)
            .and_then(|rows| rows.iter().map(serde_json::to_string).collect::<Result<Vec<String>, _>>().map(|lines| lines.join("\n")).map_err(|e| (e.to_string(), 1u8))),
        MachineCommand::Grant { machine_id, account } => {
            if let Err(problem) = machine_grants::check_machine_id(&machine_id) {
                Err((problem, 2))
            } else {
                match machine_grants::account_id(&pool, &account).await {
                    Err(e) => Err(store_error(e)),
                    Ok(None) => Err((format!("no account named {account:?}"), 2)),
                    Ok(Some(account_id)) => match machine_grants::grant(&pool, &machine_id, account_id, Some("hub-command"), None).await {
                        Err(e) => Err(store_error(e)),
                        Ok(row) => {
                            cli_record(&pool, now_ms(), Event::new(kind::ACCESS_GRANTED, Actor::CommandLine).subject(account_id).machine(&machine_id)).await;
                            serde_json::to_string(&row).map_err(|e| (e.to_string(), 1u8))
                        }
                    },
                }
            }
        }
        MachineCommand::Revoke { machine_id, account } => match machine_grants::account_id(&pool, &account).await {
            Err(e) => Err(store_error(e)),
            Ok(None) => Err((format!("no account named {account:?}"), 2)),
            Ok(Some(account_id)) => match machine_grants::revoke(&pool, &machine_id, account_id, Some("hub-command")).await {
                Err(e) => Err(store_error(e)),
                Ok(None) => Err((format!("no live grant for account {account:?} on machine {machine_id:?}"), 2)),
                Ok(Some(row)) => {
                    cli_record(&pool, now_ms(), Event::new(kind::ACCESS_REVOKED, Actor::CommandLine).subject(account_id).machine(&machine_id)).await;
                    serde_json::to_string(&row).map_err(|e| (e.to_string(), 1u8))
                }
            },
        },
    };
    match outcome {
        Ok(text) => {
            if !text.is_empty() {
                println!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err((problem, code)) => {
            eprintln!("machine: {problem}");
            ExitCode::from(code)
        }
    }
}

/// `dsh-remote-hub device ...`: the operator's allowlist commands, JSON on stdout, diagnostics
/// on stderr. Exit 0 on success, 2 for a refused request, 1 for a store that cannot be reached.
async fn device_command(command: DeviceCommand) -> ExitCode {
    logging::to_stderr();
    let Some(url) = dotenv::lookup("DRC_PG_URL").ok().flatten() else {
        eprintln!("device: DRC_PG_URL is not set (environment or .env in the working directory); the allowlist needs PostgreSQL");
        return ExitCode::from(1);
    };
    let store = match Store::connect(&url).await {
        Ok(store) => store,
        Err(e) => {
            eprintln!("device: {e} target={}", describe(&url));
            return ExitCode::from(1);
        }
    };
    let pool = store.pool().expect("a connected store has a pool").clone();
    let store_error = |e: StoreError| (e.to_string(), 1u8);
    let to_json = |rows: Vec<allowlist::AllowlistRow>| rows.iter().map(serde_json::to_string).collect::<Result<Vec<String>, _>>().map(|lines| lines.join("\n")).map_err(|e| (e.to_string(), 1u8));
    let outcome: Result<String, (String, u8)> = match command {
        DeviceCommand::Allow { device_id, key, label, by } => match allowlist::check(&device_id, &label, &key) {
            Err(problem) => Err((problem, 2)),
            Ok(key) => match allowlist::allow(&pool, &device_id, &key, &label, by.as_deref()).await {
                Err(e) => Err(store_error(e)),
                Ok(row) => {
                    cli_record(&pool, now_ms(), Event::new(kind::MACHINE_ALLOWED, Actor::CommandLine).machine(&device_id)).await;
                    serde_json::to_string(&row).map_err(|e| (e.to_string(), 1))
                }
            },
        },
        DeviceCommand::List => allowlist::list(&pool).await.map_err(store_error).and_then(to_json),
        DeviceCommand::Revoke { device_id } => match (audit::machine_label(&pool, &device_id).await, allowlist::revoke(&pool, &device_id).await) {
            (label, Ok(true)) => {
                cli_record(&pool, now_ms(), Event::new(kind::MACHINE_REMOVED, Actor::CommandLine).machine_labelled(&device_id, label.as_deref())).await;
                Ok(serde_json::json!({ "revoked": true, "deviceId": device_id }).to_string())
            }
            (_, Ok(false)) => Err((format!("no live allowlist row for device {device_id:?}"), 2)),
            (_, Err(e)) => Err(store_error(e)),
        },
    };
    match outcome {
        Ok(text) => {
            if !text.is_empty() {
                println!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err((problem, code)) => {
            eprintln!("device: {problem}");
            ExitCode::from(code)
        }
    }
}

/// `dsh-remote-hub account ...`: the administrator's account commands, JSON on stdout,
/// diagnostics and logs on stderr. Exit 0 on success, 2 for a refused request, 1 for a store
/// that cannot be reached.
async fn account_command(command: AccountCommand) -> ExitCode {
    logging::to_stderr();
    let Some(url) = dotenv::lookup("DRC_PG_URL").ok().flatten() else {
        eprintln!("account: DRC_PG_URL is not set (environment or .env in the working directory); accounts need PostgreSQL");
        return ExitCode::from(1);
    };
    let store = match Store::connect(&url).await {
        Ok(store) => store,
        Err(e) => {
            eprintln!("account: {e} target={}", describe(&url));
            return ExitCode::from(1);
        }
    };
    let pool = store.pool().expect("a connected store has a pool").clone();
    let accounts = Accounts::new(pool, PasswordPolicy::PAIRING, system_clock());
    // The authenticator secrets are sealed (2026-12-06): a command that only resets the factor
    // loads the key as well, so none of them runs without the Hub's key file.
    let accounts = match dsh_remote_hub::sealed::load() {
        Ok(sealer) => accounts.with_secrets(sealer),
        Err(error) => {
            eprintln!("account: {error}");
            return ExitCode::from(1);
        }
    };
    // The invitation URL carries the public origin the browser opens. Passkeys are on only where the
    // Hub can be a WebAuthn relying party for that origin, the check the server runs at start-up: on
    // an IP origin an invitation cannot register one, so there the invitation is a password one, at
    // which the person sets the password (R12 of the 2026-12-04 flow review; the method of
    // 2026-12-06), and the command says so.
    let public_origin = dotenv::lookup("DSH_HUB_PUBLIC_ORIGIN").ok().flatten().unwrap_or_else(|| "http://127.0.0.1:50590".to_owned());
    let passkeys = RelyingParty::new(&public_origin, PasskeyPolicy::PRODUCTION, system_clock()).is_ok();
    if !passkeys {
        eprintln!("account: passkeys are off on {public_origin} (browsers refuse an IP literal as the WebAuthn relying party id): an invitation is a password one here, at which the person sets the password; `account password <name>` sets one from this host");
    }
    let outcome = account_outcome(&accounts, command, &public_origin, passkeys).await;
    match outcome {
        Ok(text) => {
            if !text.is_empty() {
                println!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err(error @ (AccountError::Invalid(_) | AccountError::Exists | AccountError::NotFound | AccountError::LastAdmin | AccountError::Passkey(PasskeyError::Unavailable))) => {
            eprintln!("account: {}", error.message());
            ExitCode::from(2)
        }
        Err(error) => {
            eprintln!("account: {}", error.message());
            ExitCode::from(1)
        }
    }
}

/// The account subcommands' fallible part: the JSON line to print (empty for none). `passkeys` says
/// whether the invitation URL can register a passkey on this public origin; the JSON of `add` and
/// `invite` carries it.
async fn account_outcome(accounts: &Accounts, command: AccountCommand, public_origin: &str, passkeys: bool) -> Result<String, AccountError> {
    let invitation_json = |account: &AccountSummary, invitation: &Invitation, password_set: Option<bool>| {
        let mut value = serde_json::json!({
            "account": account,
            "invitation": { "url": format!("{}/register#invitation={}&account={}", public_origin.trim_end_matches('/'), invitation.token, account.name), "expiresAt": invitation.expires_at_ms, "method": invitation.method },
            "passkeys": passkeys
        });
        if let Some(set) = password_set {
            value["passwordSet"] = serde_json::Value::Bool(set);
        }
        serde_json::to_string(&value).map_err(|e| AccountError::Database(e.to_string()))
    };
    // The audit record of a change the command line made: actor `command_line`, at the store's clock.
    let record = |event: Event| cli_record(accounts.pool(), accounts.now_ms(), event);
    let to_line = |summary: &AccountSummary| serde_json::to_string(summary).map_err(|e| AccountError::Database(e.to_string()));
    let outcome: Result<String, AccountError> = match command {
        AccountCommand::Add { name, method } => {
            // A passkey link where the browsers make them, else a password link: the person sets
            // the password there, so a terminal is not asked for one. A password piped in (stdin
            // is not a terminal and carries a line) is set too.
            let method = InvitationMethod::or_default(method, passkeys);
            if method == InvitationMethod::Passkey && !passkeys {
                return Err(AccountError::Passkey(PasskeyError::Unavailable));
            }
            match read_new_password_optionally() {
                Err(problem) => Err(AccountError::Invalid(problem)),
                Ok(password) => {
                    let created = accounts.add_with(&name, "hub-command", method).await?;
                    let password_set = password.is_some();
                    if let Some(password) = password {
                        accounts.set_password(&name, &password).await?;
                    }
                    let id = created.account.id;
                    record(Event::new(kind::ACCOUNT_CREATED, Actor::CommandLine).subject(id).detail(serde_json::json!({ "admin": created.account.admin, "passwordSet": password_set }))).await;
                    record(Event::new(kind::INVITATION_ISSUED, Actor::CommandLine).subject(id).detail(serde_json::json!({ "expiresAtMs": created.invitation.expires_at_ms, "method": method }))).await;
                    if method == InvitationMethod::Password && !password_set {
                        eprintln!("account: hand {name} the invitation link to set a password (it answers once, within 15 minutes), or set one with `dsh-remote-hub account password {name}`");
                    }
                    invitation_json(&created.account, &created.invitation, Some(password_set))
                }
            }
        }
        AccountCommand::Invite { name, method } => {
            let method = InvitationMethod::or_default(method, passkeys);
            if method == InvitationMethod::Passkey && !passkeys {
                return Err(AccountError::Passkey(PasskeyError::Unavailable));
            }
            let issued = accounts.invite_with(&name, "hub-command", method).await?;
            record(Event::new(kind::INVITATION_ISSUED, Actor::CommandLine).subject(issued.account.id).detail(serde_json::json!({ "expiresAtMs": issued.invitation.expires_at_ms, "method": method }))).await;
            invitation_json(&issued.account, &issued.invitation, None)
        }
        AccountCommand::Password(name) => {
            let password = match read_new_password() {
                Ok(password) => password,
                Err(problem) => return Err(AccountError::Invalid(problem)),
            };
            let summary = accounts.set_password(&name, &password).await?;
            record(Event::new(kind::ACCOUNT_PASSWORD, Actor::CommandLine).subject(summary.id).detail(serde_json::json!({ "by": "command_line" }))).await;
            to_line(&summary)
        }
        AccountCommand::Totp { name, clear } => {
            // The secret is nobody's here: it is its account's alone (2026-12-06). The command
            // shows the state of the factor, or resets it; a reset of a factor that was on is
            // recorded, a look is not.
            let before = accounts.summary_of(&name).await?;
            let after = if clear { accounts.totp_disable_for(&name).await? } else { accounts.totp_status_of(&name).await? };
            if clear && before.totp_enabled {
                record(Event::new(kind::TOTP_DISABLED, Actor::CommandLine).subject(before.id)).await;
            }
            let value = serde_json::json!({ "account": name, "enabled": after.enabled, "pending": after.pending });
            serde_json::to_string(&value).map_err(|e| AccountError::Database(e.to_string()))
        }
        AccountCommand::List => accounts
            .list()
            .await
            .and_then(|rows| rows.iter().map(|row| serde_json::to_string(row).map_err(|e| AccountError::Database(e.to_string()))).collect::<Result<Vec<String>, _>>().map(|lines| lines.join("\n"))),
        AccountCommand::Admin { name, on } => {
            let summary = accounts.set_admin(&name, on).await?;
            record(Event::new(kind::ACCOUNT_ADMIN, Actor::CommandLine).subject(summary.id).detail(serde_json::json!({ "admin": on }))).await;
            to_line(&summary)
        }
        AccountCommand::Delete(name) => {
            let deleted = accounts.delete(&name).await?;
            let detail = serde_json::json!({ "machinesRemoved": deleted.machines, "sessionsEnded": deleted.sessions });
            record(Event::new(kind::ACCOUNT_DELETED, Actor::CommandLine).subject_named(Some(deleted.account_id), &name).detail(detail)).await;
            serde_json::to_string(&serde_json::json!({ "deleted": name, "accountId": deleted.account_id, "machinesRemoved": deleted.machines, "sessionsEnded": deleted.sessions })).map_err(|e| AccountError::Database(e.to_string()))
        }
        AccountCommand::Disable(name) => {
            let summary = accounts.set_disabled(&name, true).await?;
            record(Event::new(kind::ACCOUNT_DISABLED, Actor::CommandLine).subject(summary.id)).await;
            to_line(&summary)
        }
        AccountCommand::Enable(name) => {
            let summary = accounts.set_disabled(&name, false).await?;
            record(Event::new(kind::ACCOUNT_ENABLED, Actor::CommandLine).subject(summary.id)).await;
            to_line(&summary)
        }
        AccountCommand::Sessions(name) => accounts
            .sessions_of(&name)
            .await
            .and_then(|rows| rows.iter().map(|row| serde_json::to_string(row).map_err(|e| AccountError::Database(e.to_string()))).collect::<Result<Vec<String>, _>>().map(|lines| lines.join("\n"))),
        AccountCommand::RevokeSession(id) => accounts.revoke_session(&id).await.map(|revoked| format!("{{\"revoked\":{revoked}}}")),
    };
    outcome
}

/// `account add` asks for no password. When a password
/// is piped in (stdin is not a terminal and carries a line), it is set as the Hub command line's
/// fallback at once; a terminal is never prompted.
fn read_new_password_optionally() -> Result<Option<String>, String> {
    if std::io::stdin().is_terminal() {
        return Ok(None);
    }
    let mut line = String::new();
    let read = std::io::stdin().read_line(&mut line).map_err(|e| format!("cannot read stdin: {e}"))?;
    let password = line.trim_end_matches(['\r', '\n']).to_owned();
    Ok((read > 0 && !password.is_empty()).then_some(password))
}

/// The password of `account password`: prompted twice without echo when stdin is a terminal,
/// else one line from stdin (a pipe or a file). Never from argv.
fn read_new_password() -> Result<String, String> {
    let unreadable = |e: std::io::Error| format!("cannot read the password: {e}");
    if std::io::stdin().is_terminal() {
        let first = rpassword::prompt_password("Password (at least 12 characters): ").map_err(unreadable)?;
        let second = rpassword::prompt_password("Password again: ").map_err(unreadable)?;
        if first != second {
            return Err("the two passwords differ".into());
        }
        Ok(first.trim_end_matches(['\r', '\n']).to_owned())
    } else {
        let mut line = String::new();
        let read = std::io::stdin().read_line(&mut line).map_err(unreadable)?;
        if read == 0 {
            return Err("no password on stdin (a terminal prompts for it)".into());
        }
        Ok(line.trim_end_matches(['\r', '\n']).to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `account add <name>` takes the name and, optionally, the invitation's method; anything
    /// else is a usage error.
    #[test]
    fn account_add_takes_a_name_and_the_invitation_method() {
        let parse = |args: &[&str]| parse_account(&mut args.iter().copied().map(str::to_owned));
        let Ok(Command::Account(AccountCommand::Add { name, method })) = parse(&["add", "liam"]) else { panic!("account add parses") };
        assert_eq!((name, method), ("liam".to_owned(), None));
        let Ok(Command::Account(AccountCommand::Add { name, method })) = parse(&["add", "liam", "password"]) else { panic!("account add parses its method") };
        assert_eq!((name, method), ("liam".to_owned(), Some(InvitationMethod::Password)));
        let Ok(Command::Account(AccountCommand::Invite { name, method })) = parse(&["invite", "liam", "passkey"]) else { panic!("account invite parses its method") };
        assert_eq!((name, method), ("liam".to_owned(), Some(InvitationMethod::Passkey)));
        assert!(parse(&["add", "liam", "passcode"]).is_err(), "the method is passkey or password");
        assert!(parse(&["add", "liam", "password", "extra"]).is_err(), "a name and at most one method");
        assert!(parse(&["add", "liam", "--other", "Office"]).is_err(), "an unknown option is a usage error");
    }

    /// `account totp <name>` shows the state of the factor and `--clear` resets it. There is no
    /// way to have a secret printed: it is its account's alone (2026-12-06).
    #[test]
    fn account_totp_parses_its_two_forms() {
        let totp = |args: &[&str]| match parse_account(&mut args.iter().copied().map(str::to_owned)) {
            Ok(Command::Account(AccountCommand::Totp { name, clear })) => (name, clear),
            _ => panic!("not an account totp: {args:?}"),
        };
        assert_eq!(totp(&["totp", "liam"]), ("liam".to_owned(), false));
        assert_eq!(totp(&["totp", "liam", "--clear"]), ("liam".to_owned(), true));
        assert!(parse_account(&mut ["totp".to_owned()].into_iter()).is_err(), "a name is needed");
        assert!(parse_account(&mut ["totp".to_owned(), "liam".to_owned(), "--code".to_owned(), "123456".to_owned()].into_iter()).is_err(), "the command line neither shows nor verifies a secret");
    }

    /// `device allow` and `device revoke` name a device id only; an unknown option is a usage error.
    #[test]
    fn device_commands_name_the_device_only() {
        let parsed = parse_device(&mut ["allow".to_owned(), "dsh-a".to_owned(), "--key".to_owned(), "k".to_owned()].into_iter());
        let Ok(Command::Device(DeviceCommand::Allow { device_id, .. })) = parsed else { panic!("device allow parses") };
        assert_eq!(device_id, "dsh-a");
        let parsed = parse_device(&mut ["revoke".to_owned(), "dsh-a".to_owned()].into_iter());
        let Ok(Command::Device(DeviceCommand::Revoke { device_id })) = parsed else { panic!("device revoke parses") };
        assert_eq!(device_id, "dsh-a");
        for args in [&["revoke", "dsh-a", "--other", "Home"][..], &["list", "--other", "Home"][..]] {
            match parse_device(&mut args.iter().copied().map(str::to_owned)) {
                Err(ConfigError::Invalid(message)) => assert!(message.contains("unknown argument"), "{message}"),
                _ => panic!("an unknown option is a usage error: {args:?}"),
            }
        }
    }

    /// `machine grant <id> <account>` takes no level (the evening decision of 2026-12-03); a
    /// third word is refused.
    #[test]
    fn machine_grant_and_revoke_parse_their_arguments() {
        let parsed = parse_machine(&mut ["grant".to_owned(), "lead-1".to_owned(), "liam".to_owned()].into_iter());
        let Ok(Command::Machine(MachineCommand::Grant { machine_id, account })) = parsed else { panic!("machine grant parses") };
        assert_eq!((machine_id.as_str(), account.as_str()), ("lead-1", "liam"));
        let parsed = parse_machine(&mut ["revoke".to_owned(), "lead-1".to_owned(), "liam".to_owned()].into_iter());
        let Ok(Command::Machine(MachineCommand::Revoke { .. })) = parsed else { panic!("machine revoke parses") };
        let parsed = parse_machine(&mut ["grant".to_owned(), "lead-1".to_owned(), "liam".to_owned(), "operate".to_owned()].into_iter());
        assert!(parsed.is_err(), "there is no level");
        let parsed = parse_machine(&mut ["grant".to_owned(), "lead-1".to_owned()].into_iter());
        assert!(parsed.is_err(), "an account is required");
        let parsed = parse_machine(&mut ["list".to_owned()].into_iter());
        assert!(matches!(parsed, Ok(Command::Machine(MachineCommand::List))));
    }
}
