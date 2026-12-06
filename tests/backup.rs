//! Backup contract (`backup.describe/export/import` and the command line),
//! with isolated profiles.

mod common;

use common::Env;
use serde_json::{Value, json};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

/// A configuration without any default value.
fn custom() -> Value {
    json!({
        "enabled": false,
        "keys": ["BTN_EXTRA", "KEY_V"],
        "apps": ["mumble", "my voice chat"],
        "mode": "toggle",
        "release_delay_ms": 420,
        "start_at_login": false,
        "only_when": [
            { "app": "cs2", "when": "running" },
            { "app": "eldenring.exe", "when": "focused" },
        ],
    })
}

fn defaults() -> Value {
    json!(tuxhub_push_to_mute::config::Config::default())
}

/// `base` with the values of `from` for `keys`.
fn with(base: Value, from: &Value, keys: &[&str]) -> Value {
    let mut out = base;
    for k in keys {
        out[*k] = from[*k].clone();
    }
    out
}

const APPS_KEYS: &[&str] = &["apps", "only_when"];

fn write_config(env: &Env, cfg: &Value) {
    let file = env.config_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, serde_json::to_string_pretty(cfg).unwrap() + "\n").unwrap();
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn private_dir(path: PathBuf) -> PathBuf {
    std::fs::create_dir(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path
}

/// A backup of [`custom`] as a tool of this version writes it.
fn backup(env: &Env, name: &str) -> PathBuf {
    let dir = private_dir(env.runtime.join(name));
    let cfg = custom();
    for (group, file, keys) in [
        (
            "settings",
            "config.json",
            &[
                "enabled",
                "keys",
                "mode",
                "release_delay_ms",
                "start_at_login",
            ][..],
        ),
        ("apps", "apps.json", APPS_KEYS),
    ] {
        std::fs::create_dir(dir.join(group)).unwrap();
        std::fs::write(
            dir.join(group).join("format.json"),
            r#"{"format":1,"version":"0.5.0","os":"linux"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join(group).join(file),
            with(json!({}), &cfg, keys).to_string(),
        )
        .unwrap();
    }
    dir
}

/// Runs the command line; returns success, stdout and stderr.
fn run(env: &Env, args: &[&str]) -> (bool, String, String) {
    let out = env
        .command()
        .args(args)
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// Export and import into an empty profile without a running service: the
/// configuration files are identical, also after a second import.
#[test]
fn round_trip_into_an_empty_profile() {
    for (name, cfg) in [("custom", custom()), ("defaults", defaults())] {
        let (a, b) = (Env::new("bk-a"), Env::new("bk-b"));
        write_config(&a, &cfg);
        let dir = a.runtime.join("export");
        let dir = dir.to_str().unwrap();
        let (ok, out, err) = run(&a, &["backup", "export", dir]);
        assert!(ok, "{err}");
        assert!(out.contains("Exported to"), "{out}");
        let mode = std::fs::metadata(dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);

        for _ in 0..2 {
            let (ok, out, err) = run(&b, &["backup", "import", dir]);
            assert!(ok, "{err}");
            assert!(out.contains("Restored: settings, apps"), "{out}");
            assert_eq!(read_json(&b.config_file()), cfg, "{name}");
        }
        assert!(!b.socket().exists(), "no service was started");
        let files = std::fs::read_dir(b.config_file().parent().unwrap()).unwrap();
        assert_eq!(files.count(), 1, "nothing is left over");
    }
}

#[test]
fn describe_and_export_write_only_the_requested_groups() {
    let env = Env::new("bk-export");
    write_config(&env, &custom());
    let _service = env.daemon();
    let mut c = env.connect();
    let d = c
        .call("backup.describe", json!({ "locale": "de" }))
        .unwrap();
    assert_eq!(d["groups"][0]["id"], json!("settings"));
    assert_eq!(d["groups"][0]["label"], json!("Einstellungen"));
    assert_eq!(d["groups"][1]["id"], json!("apps"));

    let dir = private_dir(env.runtime.join("out"));
    let r = c
        .call("backup.export", json!({ "dir": dir, "groups": ["apps"] }))
        .unwrap();
    assert_eq!(r["version"], json!(env!("CARGO_PKG_VERSION")));
    assert_eq!(r["groups"].as_array().unwrap().len(), 1);
    assert_eq!(r["groups"][0]["id"], json!("apps"));
    assert_eq!(r["groups"][0]["files"], json!(2));
    let bytes: u64 = std::fs::read_dir(dir.join("apps"))
        .unwrap()
        .map(|e| e.unwrap().metadata().unwrap().len())
        .sum();
    assert_eq!(r["groups"][0]["bytes"], json!(bytes));
    let top: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(top, ["apps"]);
    assert_eq!(
        read_json(&dir.join("apps/apps.json")),
        with(json!({}), &custom(), APPS_KEYS)
    );
}

#[test]
fn unusable_folders_are_refused() {
    let env = Env::new("bk-dirs");
    let _service = env.daemon();
    let mut c = env.connect();
    let full = private_dir(env.runtime.join("full"));
    std::fs::write(full.join("x"), "").unwrap();
    let open = backup(&env, "open");
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
    let link = env.runtime.join("link");
    symlink(backup(&env, "real"), &link).unwrap();
    let file = env.runtime.join("file");
    std::fs::write(&file, "").unwrap();
    let unusable = [
        json!("relative/dir"),
        json!(env.runtime.join("missing")),
        json!(open),
        json!(link),
        json!(file),
        json!(null),
    ];
    for dir in &unusable {
        for method in ["backup.export", "backup.import"] {
            let e = c.call(method, json!({ "dir": dir })).unwrap_err();
            assert_eq!(e["message"], json!("backup.bad-dir"), "{method} {dir}");
        }
    }
    let e = c.call("backup.export", json!({ "dir": full })).unwrap_err();
    assert_eq!(e["message"], json!("backup.bad-dir"));
    assert!(!env.config_file().exists());
}

/// A group that is not chosen keeps its values, on a new PC the defaults,
/// even if the backup has it or its folder is damaged.
#[test]
fn skipped_groups_stay_as_they_are() {
    let env = Env::new("bk-skip");
    let dir = backup(&env, "in");
    std::fs::write(dir.join("settings/config.json"), "{").unwrap();
    let path = dir.to_str().unwrap();
    let (ok, _, err) = run(&env, &["backup", "import", path, "--groups", "apps"]);
    assert!(ok, "{err}");
    assert_eq!(
        read_json(&env.config_file()),
        with(defaults(), &custom(), APPS_KEYS)
    );

    let other = Env::new("bk-skip2");
    let dir = backup(&other, "in");
    std::fs::remove_dir_all(dir.join("apps")).unwrap();
    let path = dir.to_str().unwrap();
    let (ok, _, err) = run(&other, &["backup", "import", path, "--groups", "settings"]);
    assert!(ok, "{err}");
    assert_eq!(
        read_json(&other.config_file()),
        with(custom(), &defaults(), APPS_KEYS)
    );
}

/// Every damaged backup is refused as a whole: the valid group `settings`
/// is not applied either, and no client is notified.
#[test]
fn damaged_backups_change_nothing() {
    let env = Env::new("bk-damaged");
    write_config(&env, &defaults());
    let before = std::fs::read(env.config_file()).unwrap();
    let _service = env.daemon();
    let mut c = env.connect();

    type Damage = fn(&Path);
    let write = |file: &'static str, text: &'static str| (file, text);
    let texts = [
        write("format.json", "{"),
        write("format.json", "[]"),
        write("format.json", "{}"),
        write("format.json", r#"{"format":0}"#),
        write("format.json", r#"{"format":"1"}"#),
        write("apps.json", ""),
        write("apps.json", "{\"apps\": [\"disc"),
        write("apps.json", "[]"),
        write("apps.json", r#"{"apps":"discord"}"#),
        write("apps.json", r#"{"apps":[1]}"#),
        write("apps.json", r#"{"apps":[" "]}"#),
        write("apps.json", r#"{"only_when":[{"app":"x","when":"never"}]}"#),
        write(
            "apps.json",
            r#"{"only_when":[{"app":"  ","when":"running"}]}"#,
        ),
    ];
    let mut n = 0;
    let refused = |c: &mut common::Conn, dir: &Path, code: &str, what: &str| {
        let e = c
            .call(
                "backup.import",
                json!({ "dir": dir, "groups": ["settings", "apps"], "source_os": "linux" }),
            )
            .expect_err(what);
        assert_eq!(e["message"], json!(code), "{what}");
        assert_eq!(std::fs::read(env.config_file()).unwrap(), before, "{what}");
    };
    let mut next = || {
        n += 1;
        backup(&env, &format!("in{n}"))
    };
    for (file, text) in texts {
        let dir = next();
        std::fs::write(dir.join("apps").join(file), text).unwrap();
        refused(&mut c, &dir, "backup.invalid:apps", text);
    }
    let damages: [(&str, Damage); 6] = [
        ("missing group", |d| {
            std::fs::remove_dir_all(d.join("apps")).unwrap()
        }),
        ("missing format", |d| {
            std::fs::remove_file(d.join("apps/format.json")).unwrap()
        }),
        ("missing contents", |d| {
            std::fs::remove_file(d.join("apps/apps.json")).unwrap()
        }),
        ("linked group", |d| {
            std::fs::rename(d.join("apps"), d.join("elsewhere")).unwrap();
            symlink("elsewhere", d.join("apps")).unwrap();
        }),
        ("linked file", |d| {
            std::fs::rename(d.join("apps/apps.json"), d.join("outside.json")).unwrap();
            symlink("../outside.json", d.join("apps/apps.json")).unwrap();
        }),
        ("huge file", |d| {
            let text = format!("{{}}{}", " ".repeat(2 << 20));
            std::fs::write(d.join("apps/apps.json"), text).unwrap()
        }),
    ];
    for (what, damage) in damages {
        let dir = next();
        damage(&dir);
        refused(&mut c, &dir, "backup.invalid:apps", what);
    }
    // Written by a newer tool, whatever else is in there.
    let dir = next();
    std::fs::write(dir.join("apps/format.json"), r#"{"format":2}"#).unwrap();
    std::fs::write(dir.join("apps/apps.json"), "something new").unwrap();
    refused(&mut c, &dir, "backup.too-new", "newer format");

    let dir = next();
    std::fs::write(dir.join("settings/config.json"), r#"{"keys":["BTN_LEFT"]}"#).unwrap();
    refused(&mut c, &dir, "backup.invalid:settings", "unusable key");
    assert!(c.notes("config", Duration::from_millis(200)).is_empty());
}

/// Group names never become paths unless they are known.
#[test]
fn invalid_parameters_are_refused() {
    let env = Env::new("bk-params");
    let dir = backup(&env, "in");
    let empty = private_dir(env.runtime.join("empty"));
    let _service = env.daemon();
    let mut c = env.connect();
    for groups in [
        json!(["../in/settings"]),
        json!(["/etc"]),
        json!([".."]),
        json!(["settings", "nope"]),
        json!([1]),
        json!("settings"),
    ] {
        for (method, dir) in [("backup.export", &empty), ("backup.import", &dir)] {
            let e = c
                .call(method, json!({ "dir": dir, "groups": groups }))
                .unwrap_err();
            assert_eq!(e["field"], json!("groups"), "{method} {groups}");
        }
    }
    let e = c
        .call("backup.import", json!({ "dir": dir, "source_os": "beos" }))
        .unwrap_err();
    assert_eq!(e["field"], json!("source_os"));
    assert_eq!(std::fs::read_dir(&empty).unwrap().count(), 0);
    assert!(!env.config_file().exists());
}

/// Settings a later version adds are ignored, settings an older version did
/// not have get their default.
#[test]
fn unknown_settings_are_ignored_and_missing_ones_get_the_default() {
    let env = Env::new("bk-keys");
    write_config(&env, &custom());
    let dir = backup(&env, "in");
    std::fs::write(
        dir.join("settings/config.json"),
        r#"{"mode":"toggle","new_setting":{"a":1},"apps":["not from this group"]}"#,
    )
    .unwrap();
    let path = dir.to_str().unwrap();
    let (ok, _, err) = run(&env, &["backup", "import", path, "--groups", "settings"]);
    assert!(ok, "{err}");
    let mut expected = with(defaults(), &custom(), APPS_KEYS);
    expected["mode"] = json!("toggle");
    assert_eq!(read_json(&env.config_file()), expected);
}

/// With a running service, the command line goes through it: it uses the
/// new settings at once and tells every client.
#[test]
fn import_into_a_running_service_notifies_every_client() {
    let env = Env::new("bk-live");
    let dir = backup(&env, "in");
    let _service = env.daemon();
    let (mut a, mut b) = (env.connect(), env.connect());
    a.hello();
    b.hello();
    let (ok, _, err) = run(&env, &["backup", "import", dir.to_str().unwrap()]);
    assert!(ok, "{err}");
    for c in [&mut a, &mut b] {
        assert_eq!(c.call("config.get", json!({})).unwrap(), custom());
        assert_eq!(
            c.call("status", json!({})).unwrap()["state"],
            json!("paused")
        );
        let config = c.notes("config", Duration::from_millis(200));
        assert_eq!(config, [custom()]);
        let changed = c.notes("changed", Duration::from_millis(50));
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0]["values"]["release_delay_ms"], json!(420));
    }
    assert_eq!(read_json(&env.config_file()), custom());

    // The caller is told as well.
    let r = a
        .call(
            "backup.import",
            json!({ "dir": dir, "groups": ["apps"], "source_os": "linux" }),
        )
        .unwrap();
    assert_eq!(
        r,
        json!({ "applied": ["apps"], "skipped": [], "warnings": [] })
    );
    assert_eq!(a.notes("config", Duration::from_millis(200)).len(), 2);
}
