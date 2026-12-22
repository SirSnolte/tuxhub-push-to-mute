//! Mutes voice chat applications while an in-game push-to-talk key is held.

use tuxhub_tool_kit::{Text, Tool};

pub mod admin;
pub mod audio;
pub mod backup;
pub mod conditions;
pub mod config;
pub mod daemon;
pub mod input;
pub mod kwin;
pub mod live;

pub static TOOL: Tool = Tool {
    id: "push-to-mute",
    exe: "tuxhub-push-to-mute",
    app_id: "io.github.sirsnolte.TuxhubPushToMute",
    name: "Push-to-Mute",
    version: env!("CARGO_PKG_VERSION"),
    source_dir: env!("CARGO_MANIFEST_DIR"),
    generic_name: Text {
        en: "Voice chat muting",
        de: "Sprachchat stummschalten",
    },
    comment: Text {
        en: "Mute voice chat while talking in game with push-to-talk",
        de: "Sprachchat stummschalten, während im Spiel per Push-to-Talk gesprochen wird",
    },
    categories: "AudioVideo;Audio;Game;",
    keywords: "discord;teamspeak;mumble;microphone;push to talk;",
    install_folder: None,
};
