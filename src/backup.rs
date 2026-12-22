//! Groups of a backup: the settings and the applications.
//!
//! Each group is a part of the [`Config`]. An import checks every chosen group
//! strictly before anything changes; all groups live in one configuration
//! file, so saving it applies all of them or none.

use crate::TOOL;
use crate::config::Config;
use serde_json::{Map, Value};
use tuxhub_tool_kit::backup::{self, Group};
use tuxhub_tool_kit::{Failure, Text};

const SETTINGS: Group = Group {
    id: "settings",
    file: "config.json",
    label: Text {
        en: "Settings",
        de: "Einstellungen",
    },
    description: Text {
        en: "Push-to-talk keys, mode, release delay and start at login",
        de: "Push-to-Talk-Tasten, Modus, Verzögerung und Start bei der Anmeldung",
    },
    max_bytes: 1 << 20,
};
const APPS: Group = Group {
    id: "apps",
    file: "apps.json",
    label: Text {
        en: "Applications",
        de: "Anwendungen",
    },
    description: Text {
        en: "Applications to mute and where muting is active",
        de: "Stummzuschaltende Anwendungen und wo das Stummschalten aktiv ist",
    },
    max_bytes: 1 << 20,
};
pub const GROUPS: [Group; 2] = [SETTINGS, APPS];

/// The fields of [`Config`] that belong to a group.
fn keys(group: &Group) -> &'static [&'static str] {
    if *group == APPS {
        &["apps", "only_when"]
    } else {
        &[
            "enabled",
            "keys",
            "mode",
            "release_delay_ms",
            "start_at_login",
        ]
    }
}

/// Answer to `backup.export {dir, groups}`.
pub fn export(cfg: &Config, params: &Value) -> Result<Value, Failure> {
    let all = serde_json::json!(cfg);
    backup::export(&TOOL, &GROUPS, params, |g| {
        let values: Map<String, Value> = keys(g)
            .iter()
            .map(|k| (k.to_string(), all[*k].clone()))
            .collect();
        values.into()
    })
}

/// Checks `backup.import {dir, groups, source_os}`. Returns the configuration
/// with the chosen groups replaced, for the caller to save and apply, and the
/// answer to send after that.
pub fn import(cfg: &Config, params: &Value) -> Result<(Config, Value), Failure> {
    let restored = backup::read(&GROUPS, params)?;
    let mut next = cfg.clone();
    for (g, values) in &restored {
        next = next.restored(keys(g), values).map_err(|_| g.invalid())?;
    }
    Ok((next, backup::applied(&restored)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A new setting has to be added to a group, or backups would lose it.
    #[test]
    fn every_setting_belongs_to_exactly_one_group() {
        let mut grouped: Vec<&str> = GROUPS.iter().flat_map(keys).copied().collect();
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
        let describe = |locale| backup::describe(&GROUPS, locale);
        let (en, de) = (describe("en"), describe("de"));
        for (i, g) in GROUPS.iter().enumerate() {
            let (e, d) = (&en["groups"][i], &de["groups"][i]);
            assert_eq!((&e["id"], &d["id"]), (&json!(g.id), &json!(g.id)));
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
