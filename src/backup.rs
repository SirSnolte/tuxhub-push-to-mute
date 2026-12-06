//! Backup contract of tuxhub tools (`backup.describe/export/import`).
//!
//! Each group is a folder `<dir>/<group>/` with a `format.json` and one file
//! with the group's part of the [`Config`]. An import checks every chosen
//! group strictly before anything changes; all groups live in one
//! configuration file, so saving it applies all of them or none.
//!
//! Errors are codes that the interfaces translate: `backup.bad-dir`,
//! `backup.too-new`, `backup.invalid:<group>`, `backup.write-failed`.

use crate::config::Config;
use crate::live::{Failure, on_field};
use serde_json::{Map, Value, json};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

/// Format of the group folders. Raised when older versions could not read
/// the data correctly; a new setting that they may ignore does not count.
const FORMAT: u64 = 1;
const FORMAT_FILE: &str = "format.json";
/// Largest file an import reads.
const MAX_FILE_BYTES: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Settings,
    Apps,
}

impl Group {
    const ALL: [Group; 2] = [Group::Settings, Group::Apps];

    fn id(self) -> &'static str {
        match self {
            Group::Settings => "settings",
            Group::Apps => "apps",
        }
    }

    fn file_name(self) -> &'static str {
        match self {
            Group::Settings => "config.json",
            Group::Apps => "apps.json",
        }
    }

    /// The fields of [`Config`] that belong to the group.
    fn keys(self) -> &'static [&'static str] {
        match self {
            Group::Settings => &[
                "enabled",
                "keys",
                "mode",
                "release_delay_ms",
                "start_at_login",
            ],
            Group::Apps => &["apps", "only_when"],
        }
    }

    fn invalid(self) -> Failure {
        format!("backup.invalid:{}", self.id()).into()
    }
}

/// Answer to `backup.describe {locale}`, in German for `de` and in English
/// otherwise.
pub fn describe(locale: &str) -> Value {
    let de = locale == "de";
    let t = |en: &'static str, de_text: &'static str| if de { de_text } else { en };
    let groups: Vec<Value> = Group::ALL
        .into_iter()
        .map(|g| {
            let (label, description) = match g {
                Group::Settings => (
                    t("Settings", "Einstellungen"),
                    t(
                        "Push-to-talk keys, mode, release delay and start at login",
                        "Push-to-Talk-Tasten, Modus, Verzögerung und Start bei der Anmeldung",
                    ),
                ),
                Group::Apps => (
                    t("Applications", "Anwendungen"),
                    t(
                        "Applications to mute and where muting is active",
                        "Stummzuschaltende Anwendungen und wo das Stummschalten aktiv ist",
                    ),
                ),
            };
            json!({
                "id": g.id(),
                "label": label,
                "description": description,
                "default": true,
                "portable": true,
            })
        })
        .collect();
    json!({ "groups": groups })
}

/// Creates `dir` as a private folder (mode 0700); the parent must exist.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().mode(0o700).create(dir)
}

/// The folder of a request: an absolute path to a private folder of the user.
fn request_dir(params: &Value) -> Result<PathBuf, Failure> {
    params
        .get("dir")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|dir| {
            dir.is_absolute()
                && std::fs::symlink_metadata(dir).is_ok_and(|m| {
                    m.is_dir()
                        // SAFETY: getuid cannot fail.
                        && m.uid() == unsafe { libc::getuid() }
                        && m.mode() & 0o777 == 0o700
                })
        })
        .ok_or_else(|| "backup.bad-dir".into())
}

/// The groups of a request; all of them when none are given.
fn request_groups(params: &Value) -> Result<Vec<Group>, Failure> {
    let list = match params.get("groups") {
        None | Some(Value::Null) => return Ok(Group::ALL.to_vec()),
        Some(Value::Array(list)) => list,
        Some(_) => return Err(on_field("groups", "expected a list of groups")),
    };
    let mut groups = Vec::new();
    for id in list {
        let group = Group::ALL
            .into_iter()
            .find(|g| id.as_str() == Some(g.id()))
            .ok_or_else(|| on_field("groups", format!("unknown group {id}")))?;
        if !groups.contains(&group) {
            groups.push(group);
        }
    }
    Ok(groups)
}

/// Answer to `backup.export {dir, groups}`.
pub fn export(cfg: &Config, params: &Value) -> Result<Value, Failure> {
    let dir = request_dir(params)?;
    if !std::fs::read_dir(&dir).is_ok_and(|mut entries| entries.next().is_none()) {
        return Err("backup.bad-dir".into());
    }
    let mut groups = Vec::new();
    for g in request_groups(params)? {
        let (files, bytes) = export_group(g, cfg, &dir.join(g.id()))
            .map_err(|e| format!("backup.write-failed: {}: {e}", g.id()))?;
        groups.push(json!({ "id": g.id(), "files": files, "bytes": bytes }));
    }
    Ok(json!({ "version": env!("CARGO_PKG_VERSION"), "groups": groups }))
}

/// Writes one group and returns the number of files and bytes.
fn export_group(g: Group, cfg: &Config, dir: &Path) -> io::Result<(usize, usize)> {
    let all = serde_json::to_value(cfg)?;
    let values: Map<String, Value> = g
        .keys()
        .iter()
        .map(|k| (k.to_string(), all[*k].clone()))
        .collect();
    let format = json!({
        "format": FORMAT,
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
    });
    let files = [
        (FORMAT_FILE, format.to_string()),
        (g.file_name(), serde_json::to_string_pretty(&values)? + "\n"),
    ];
    create_private_dir(dir)?;
    for (name, text) in &files {
        std::fs::write(dir.join(name), text)?;
    }
    Ok((files.len(), files.iter().map(|(_, text)| text.len()).sum()))
}

/// Checks `backup.import {dir, groups, source_os}`. Returns the configuration
/// with the chosen groups replaced, for the caller to save and apply, and the
/// answer to send after that.
pub fn import(cfg: &Config, params: &Value) -> Result<(Config, Value), Failure> {
    let dir = request_dir(params)?;
    let groups = request_groups(params)?;
    // Only checked: the groups are the same on every system.
    match &params["source_os"] {
        Value::Null => {}
        Value::String(os) if matches!(os.as_str(), "linux" | "windows") => {}
        _ => return Err(on_field("source_os", "expected \"linux\" or \"windows\"")),
    }
    let mut next = cfg.clone();
    for g in &groups {
        let values = read_group(*g, &dir.join(g.id()))?;
        next = next.restored(g.keys(), &values).map_err(|_| g.invalid())?;
    }
    let applied: Vec<&str> = groups.iter().map(|g| g.id()).collect();
    Ok((
        next,
        json!({ "applied": applied, "skipped": [], "warnings": [] }),
    ))
}

fn read_group(g: Group, dir: &Path) -> Result<Map<String, Value>, Failure> {
    if !std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return Err(g.invalid());
    }
    let format = read_object(&dir.join(FORMAT_FILE)).ok_or_else(|| g.invalid())?;
    match format.get("format").and_then(Value::as_u64) {
        Some(1..=FORMAT) => {}
        Some(n) if n > FORMAT => return Err("backup.too-new".into()),
        _ => return Err(g.invalid()),
    }
    read_object(&dir.join(g.file_name())).ok_or_else(|| g.invalid())
}

/// Reads a JSON object from a regular file of limited size, never a link.
fn read_object(path: &Path) -> Option<Map<String, Value>> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new setting has to be added to a group, or backups would lose it.
    #[test]
    fn every_setting_belongs_to_exactly_one_group() {
        let mut grouped: Vec<&str> = Group::ALL.iter().flat_map(|g| g.keys()).copied().collect();
        grouped.sort();
        let all = serde_json::to_value(Config::default()).unwrap();
        let mut keys: Vec<&str> = all
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort();
        assert_eq!(grouped, keys);
    }

    #[test]
    fn describe_is_complete_in_german_and_english() {
        let (en, de) = (describe("en"), describe("de"));
        for (i, g) in Group::ALL.iter().enumerate() {
            let (e, d) = (&en["groups"][i], &de["groups"][i]);
            assert_eq!((&e["id"], &d["id"]), (&json!(g.id()), &json!(g.id())));
            assert_ne!(e["label"], d["label"]);
            assert_ne!(e["description"], d["description"]);
            assert_eq!(
                (&e["default"], &e["portable"]),
                (&json!(true), &json!(true))
            );
        }
        assert_eq!(describe("fr"), en);
    }
}
