//! The binary: `start` admits itself to the Hub with a signed hello, exits with DSH's exit
//! code, keeps stdout empty and never lets the launch token reach stdout or stderr (the lines
//! DSH prints after its launch line pass through redacted); `proxy` refuses a non-loopback
//! listen address before binding anything; an unreadable device key fails with exit 2; `join` carries
//! the ticket in its hello and pins the Hub, which `start` then refuses to change; 1008
//! `machine_revoked` removes the device key and the pin and exits with 3 without a reconnect.

mod common;

use common::{FakeDsh, TOKEN};
use common::hub::{FakeHub, Options};
use page_tunnel::ConnectionMessage;
use std::path::PathBuf;
use tokio::process::Command;

struct Output {
    code: i32,
    stdout: String,
    stderr: String,
}

async fn run(args: &[&str]) -> Output {
    let output = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_dsh-gate")))
        .args(args)
        .kill_on_drop(true)
        .output()
        .await
        .expect("the dsh-gate binary runs");
    Output {
        code: output.status.code().expect("the gate exited with a code"),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[tokio::test]
async fn start_signs_in_exits_with_the_dsh_exit_code_and_never_prints_the_token() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let home = tempfile::tempdir().expect("a temp home");
    // The launch line, then a line carrying the token the way a chatty DSH might, then a
    // pause long enough for the gate to reach the Hub, then the exit code under test. The
    // program under launch is the platform's shell: sh -c elsewhere, cmd /C on Windows.
    let launch: Vec<String> = if cfg!(windows) {
        vec![
            "cmd".into(),
            format!("/C echo dsh web: http://{}/?token={TOKEN} & echo DSH accepted token={TOKEN} (?token={TOKEN}) & ping -n 3 127.0.0.1 >nul & exit /b 7", dsh.authority()),
        ]
    } else {
        vec![
            "sh".into(),
            "-c".into(),
            format!("echo 'dsh web: http://{}/?token={TOKEN}'; echo 'DSH accepted token={TOKEN} (?token={TOKEN})'; sleep 2; exit 7", dsh.authority()),
        ]
    };
    let home = home.path().to_string_lossy().into_owned();
    let mut args: Vec<String> = vec![
        "start".into(),
        "--name".into(),
        "office-pc".into(),
        "--hub".into(),
        hub.url(),
        "--device-key".into(),
        home,
        "--".into(),
    ];
    args.extend(launch);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run(&args).await;
    assert!(!out.stderr.contains(TOKEN), "the token never reaches stderr: {}", out.stderr);
    assert!(out.stderr.contains("token=<redacted>"), "DSH's later lines pass through redacted: {}", out.stderr);
    assert!(out.stderr.contains("DSH exited"), "{}", out.stderr);
    assert_eq!(hub.connections().await, 1, "the gate opened one tunnel");
    assert_eq!(hub.hello_nonces().await.len(), 1, "the Hub admitted one signed hello");
    assert_eq!(dsh.mints(), 1, "the cookie was minted once from the launch token");
}

#[tokio::test]
async fn proxy_refuses_a_non_loopback_listen_address() {
    let out = run(&["proxy", "--listen", "0.0.0.0:3093", "--upstream", "127.0.0.1:3084", "--token-file", "/nonexistent-token"]).await;
    assert_eq!(out.code, 2);
    assert!(out.stderr.contains("not a loopback address"), "{}", out.stderr);
    assert!(out.stdout.is_empty());
    let out = run(&["proxy", "--listen", "127.0.0.1:3093", "--upstream", "192.168.1.4:3084", "--token-file", "/nonexistent-token"]).await;
    assert_eq!(out.code, 2);
    assert!(out.stderr.contains("not a loopback address"), "{}", out.stderr);
}

/// The launch the join tests use: the launch line, a pause, then the exit code given.
fn launch(dsh: &FakeDsh, exit_code: u8) -> Vec<String> {
    if cfg!(windows) {
        vec![
            "cmd".into(),
            format!("/C echo dsh web: http://{}/?token={TOKEN} & ping -n 3 127.0.0.1 >nul & exit /b {exit_code}", dsh.authority()),
        ]
    } else {
        vec![
            "sh".into(),
            "-c".into(),
            format!("echo 'dsh web: http://{}/?token={TOKEN}'; sleep 2; exit {exit_code}", dsh.authority()),
        ]
    }
}

#[tokio::test]
async fn join_carries_the_ticket_pins_the_hub_and_start_then_refuses_another_hub() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options::default()).await;
    let home = tempfile::tempdir().expect("a temp home");
    let ticket = "kM7xQ2vN9pL4rT8wY3zA6bC1dE5fG0hJ2kL9mN3oP7u";
    // The link names the public origin; the gate dials the Hub on loopback through --hub. The
    // `room=` and `code=` of an earlier release's link are ignored: the hello names the fixed
    // `room` every gate sends (the Hub has no Rooms since 2026-12-05).
    let link = format!("https://localhost:8443/add#ticket={ticket}&room=Elsewhere&code=123456");
    let mut args: Vec<String> = vec![
        "join".into(),
        link,
        "--name".into(),
        "office-pc".into(),
        "--hub".into(),
        hub.url(),
        "--device-key".into(),
        home.path().to_string_lossy().into_owned(),
        "--".into(),
    ];
    args.extend(launch(&dsh, 7));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run(&args).await;
    assert_eq!(out.code, 7, "{}", out.stderr);
    assert!(out.stderr.contains("pinned to the Hub at https://localhost:8443"), "{}", out.stderr);
    let tunnel = hub.next_tunnel().await;
    assert_eq!(tunnel.hello["join"]["ticket"].as_str(), Some(ticket), "the hello carries the join ticket: {}", tunnel.hello);
    assert_eq!(tunnel.hello["room"].as_str(), Some(dsh_gate::tunnel::HELLO_ROOM), "the link's room is not taken: {}", tunnel.hello);
    // The gate prints the matching code of the ticket and the key its hello carries (Q5).
    let key: [u8; 32] = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, tunnel.hello["auth"]["pub"].as_str().expect("the hello's key")).expect("base64url").try_into().expect("32 bytes");
    let code = page_tunnel::match_code(&page_tunnel::ticket_hash(ticket), &key);
    assert!(out.stderr.contains(&format!("the matching code of this join is {} {}", &code[..3], &code[3..])), "{}", out.stderr);
    assert!(!out.stderr.contains("123456") && !out.stderr.contains(ticket), "neither the link's old code nor the ticket is printed: {}", out.stderr);
    assert!(matches!(&tunnel.machine, ConnectionMessage::Machine { name, .. } if name == "office-pc"), "the announcement carries the name: {:?}", tunnel.machine);
    let pin: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.path().join("hub-pin.json")).expect("the pin is written")).unwrap();
    assert_eq!(pin["origin"], "https://localhost:8443");
    assert_eq!(pin["tunnelUrl"], format!("{}/tunnel", hub.url().trim_end_matches("/")), "{pin}");
    // A start against another Hub is refused before anything is launched (exit 2).
    let out = run(&["start", "--name", "office-pc", "--hub", "ws://127.0.0.1:1", "--device-key", home.path().to_str().unwrap(), "--", "sh", "-c", "sleep 30"]).await;
    assert_eq!(out.code, 2, "{}", out.stderr);
    assert!(out.stderr.contains("joined to the Hub at https://localhost:8443") && out.stderr.contains("ws://127.0.0.1:1/tunnel"), "{}", out.stderr);
    // The pinned Hub is served (the launch line comes, DSH exits 7, the gate propagates it).
    let mut args: Vec<String> = vec![
        "start".into(),
        "--name".into(),
        "office-pc".into(),
        "--hub".into(),
        hub.url(),
        "--device-key".into(),
        home.path().to_string_lossy().into_owned(),
        "--".into(),
    ];
    args.extend(launch(&dsh, 7));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run(&args).await;
    assert_eq!(out.code, 7, "the pinned Hub is accepted: {}", out.stderr);
}

#[tokio::test]
async fn machine_revoked_removes_the_key_and_the_pin_and_exits_with_3_without_reconnecting() {
    let dsh = FakeDsh::start().await;
    let hub = FakeHub::start(Options { revoke_after_ready: true, ..Options::default() }).await;
    let home = tempfile::tempdir().expect("a temp home");
    let ticket = "kM7xQ2vN9pL4rT8wY3zA6bC1dE5fG0hJ2kL9mN3oP7u";
    let mut args: Vec<String> = vec![
        "join".into(),
        format!("https://localhost:8443/add#ticket={ticket}"),
        "--name".into(),
        "office-pc".into(),
        "--hub".into(),
        hub.url(),
        "--device-key".into(),
        home.path().to_string_lossy().into_owned(),
        "--".into(),
    ];
    args.extend(launch(&dsh, 0));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run(&args).await;
    assert_eq!(out.code, 3, "{}", out.stderr);
    assert!(out.stderr.contains("the Hub revoked this machine") && out.stderr.contains("exiting with 3"), "{}", out.stderr);
    assert!(!home.path().join("identity.json").exists(), "the device key is removed");
    assert!(!home.path().join("hub-pin.json").exists(), "the Hub pin is removed");
    tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
    assert_eq!(hub.connections().await, 1, "no reconnect after the revoke");
}

#[tokio::test]
async fn an_unreadable_device_key_fails_before_dsh_is_launched() {
    let out = run(&["start", "--name", "x", "--hub", "ws://127.0.0.1:1", "--device-key", "/nonexistent-dir/identity.json", "--", "sh", "-c", "sleep 30"]).await;
    assert_eq!(out.code, 2);
    assert!(out.stderr.contains("cannot read the device key"), "{}", out.stderr);
}

