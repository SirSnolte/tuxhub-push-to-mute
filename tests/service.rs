//! The background service and its live interface, run as separate processes
//! with their own XDG directories, so nothing touches the real session.

mod common;

use common::Env;
use serde_json::{Value, json};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::time::Duration;

#[test]
fn answers_the_live_protocol() {
    let env = Env::new("protocol");
    let _service = env.daemon();
    let mut c = env.connect();
    let hello = c.hello();
    assert_eq!(hello["protocol"], json!(1));
    assert_eq!(hello["name"], json!("Push-to-Mute"));
    assert_eq!(hello["version"], json!(env!("CARGO_PKG_VERSION")));
    assert!(c.call("hello", json!({ "protocol": 2 })).is_err());

    let de = c.call("schema", json!({ "locale": "de" })).unwrap();
    assert_eq!(de["sections"][0]["label"], json!("Allgemein"));
    let fr = c.call("schema", json!({ "locale": "fr" })).unwrap();
    assert_eq!(fr["sections"][0]["label"], json!("General"));

    let values = c.call("get", json!({})).unwrap();
    assert_eq!(
        values,
        json!({ "values": { "enabled": true, "mode": "hold", "release_delay_ms": 150, "start_at_login": true } })
    );
    // The tool's own methods are unchanged; `configure` is gone.
    assert_eq!(
        c.call("config.get", json!({})).unwrap()["mode"],
        json!("hold")
    );
    assert!(c.call("configure", json!({})).is_err());
}

#[test]
fn socket_and_folder_are_private() {
    let env = Env::new("modes");
    let _service = env.daemon();
    let dir = std::fs::metadata(env.socket().parent().unwrap()).unwrap();
    let sock = std::fs::metadata(env.socket()).unwrap();
    assert_eq!(dir.permissions().mode() & 0o777, 0o700);
    assert_eq!(sock.permissions().mode() & 0o777, 0o600);
}

/// Edge case 1: a second service ends at once and leaves the socket alone.
#[test]
fn a_second_service_ends_and_keeps_the_socket() {
    let env = Env::new("second");
    let _service = env.daemon();
    let mut second = env.spawn_daemon();
    assert!(second.exits_within(Duration::from_secs(5)).is_some());
    let mut c = env.connect();
    assert_eq!(c.hello()["protocol"], json!(1));
}

/// Edge case 2: a socket file that nobody listens on is replaced.
#[test]
fn a_dead_socket_is_replaced() {
    let env = Env::new("dead");
    std::fs::create_dir_all(env.socket().parent().unwrap()).unwrap();
    drop(UnixListener::bind(env.socket()).unwrap());
    assert!(env.socket().exists());
    let _service = env.daemon();
    assert_eq!(env.connect().hello()["protocol"], json!(1));
}

/// Edge case 3: a regular file or a symbolic link in place of the socket is
/// never removed; the service refuses to start.
#[test]
fn foreign_files_at_the_socket_path_are_kept() {
    for kind in ["file", "symlink"] {
        let env = Env::new(kind);
        std::fs::create_dir_all(env.socket().parent().unwrap()).unwrap();
        let target = env.root.join("target");
        std::fs::write(&target, "keep").unwrap();
        if kind == "file" {
            std::fs::write(env.socket(), "keep").unwrap();
        } else {
            std::os::unix::fs::symlink(&target, env.socket()).unwrap();
        }
        let mut service = env.spawn_daemon();
        let status = service
            .exits_within(Duration::from_secs(5))
            .expect("still running");
        assert!(!status.success(), "{kind}");
        let meta = std::fs::symlink_metadata(env.socket()).unwrap();
        assert_eq!(meta.file_type().is_symlink(), kind == "symlink");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
    }
}

/// Edge case 4: refused values name the field and change nothing.
#[test]
fn set_refuses_invalid_values() {
    let env = Env::new("refuse");
    let _service = env.daemon();
    let mut c = env.connect();
    c.hello();
    let before = c.call("config.get", json!({})).unwrap();
    for (key, value) in [
        ("keys", json!([])),
        ("enabled", json!("yes")),
        ("release_delay_ms", json!(99999)),
    ] {
        let e = c
            .call("set", json!({ "key": key, "value": value }))
            .unwrap_err();
        assert_eq!(e["field"], json!(key), "{e}");
        assert!(e["message"].as_str().is_some_and(|m| !m.is_empty()));
    }
    assert_eq!(c.call("config.get", json!({})).unwrap(), before);
    assert!(!env.config_file().exists());
}

/// Edge case 5: the connection that sets a value gets no `changed`, the
/// others do; the value is saved.
#[test]
fn set_notifies_the_other_connections() {
    let env = Env::new("set");
    let _service = env.daemon();
    let (mut a, mut b) = (env.connect(), env.connect());
    a.hello();
    b.hello();
    let applied = a
        .call("set", json!({ "key": "release_delay_ms", "value": 400 }))
        .unwrap();
    assert_eq!(applied, json!({ "value": 400 }));
    let changed = b.notes("changed", Duration::from_millis(500));
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0]["values"]["release_delay_ms"], json!(400));
    assert_eq!(b.notes("config", Duration::from_millis(10)).len(), 1);
    assert!(a.notes("changed", Duration::from_millis(300)).is_empty());
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(env.config_file()).unwrap()).unwrap();
    assert_eq!(saved["release_delay_ms"], json!(400));
}

/// Edge case 6: a change from the window reaches every live connection.
#[test]
fn config_set_notifies_every_connection() {
    let env = Env::new("window");
    let _service = env.daemon();
    let (mut window, mut hub) = (env.connect(), env.connect());
    hub.hello();
    window
        .call("config.set", json!({ "enabled": false }))
        .unwrap();
    let changed = hub.notes("changed", Duration::from_millis(500));
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0]["values"]["enabled"], json!(false));
    assert_eq!(window.notes("changed", Duration::from_millis(300)).len(), 1);
    // The action changes `enabled` as well.
    window.call("action", json!({ "id": "toggle" })).unwrap();
    let changed = hub.notes("changed", Duration::from_millis(500));
    assert_eq!(changed.last().unwrap()["values"]["enabled"], json!(true));
    // A change outside the schema sends no `changed`.
    let count = hub.notes("changed", Duration::from_millis(10)).len();
    window
        .call("config.set", json!({ "apps": ["discord"] }))
        .unwrap();
    assert_eq!(
        hub.notes("changed", Duration::from_millis(300)).len(),
        count
    );
}

/// Edge case 8: `quit` answers, ends the service and removes the socket.
#[test]
fn quit_removes_the_socket() {
    let env = Env::new("quit");
    let mut service = env.daemon();
    let mut c = env.connect();
    c.hello();
    assert_eq!(c.call("quit", json!({})).unwrap(), json!(true));
    assert!(service.exits_within(Duration::from_secs(5)).is_some());
    assert!(!env.socket().exists());
}

/// Edge case 9: a line over 1 MiB, or one that is not a JSON object, closes
/// only that connection.
#[test]
fn invalid_lines_close_only_their_connection() {
    let env = Env::new("invalid");
    let _service = env.daemon();
    let mut other = env.connect();
    other.hello();
    for line in [
        format!(
            "{{\"id\":1,\"method\":\"status\",\"params\":\"{}\"}}",
            "x".repeat(1 << 20)
        ),
        "[1, 2]".to_string(),
        "not json".to_string(),
    ] {
        let mut bad = env.connect();
        let _ = bad.stream.write_all(format!("{line}\n").as_bytes());
        assert!(
            bad.read().is_none(),
            "{} kept open",
            &line[..line.len().min(20)]
        );
    }
    assert_eq!(
        other.call("get", json!({})).unwrap()["values"]["mode"],
        json!("hold")
    );
}
