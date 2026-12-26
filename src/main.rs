use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::Duration;
use tuxhub_push_to_mute::config::{Config, Mode, parse_conditions, parse_key};
use tuxhub_push_to_mute::{TOOL, admin, daemon};

/// Mutes voice chat applications such as Discord, TeamSpeak or Mumble while
/// an in-game push-to-talk key is held. Without a command, the window opens.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the background service in the foreground
    Daemon,
    /// Show the current state
    Status,
    /// List the applications that are recording from a microphone
    Streams,
    /// Wait for a key press and add that key as push-to-talk key
    Learn,
    /// Replace the push-to-talk keys, for example BTN_EXTRA or KEY_V
    Keys {
        #[arg(required = true)]
        keys: Vec<String>,
    },
    /// Replace the applications to mute; each term is matched against the
    /// application name, the process name and the Flatpak app id
    Apps {
        #[arg(required = true)]
        apps: Vec<String>,
    },
    /// Mute only while one of these applications runs or is in the
    /// foreground: `cs2` or `running:cs2` while it runs, `focused:cs2` while
    /// it is in the foreground. Without arguments, muting works everywhere
    Only { apps: Vec<String> },
    /// List the open windows, as candidates for `only focused:...`
    Windows,
    /// Mute while the key is held, or switch with each press
    Mode {
        #[arg(value_enum)]
        mode: Mode,
    },
    /// Resume muting
    Enable,
    /// Pause muting
    Disable,
    /// Back up or restore the settings and applications
    Backup {
        #[command(subcommand)]
        action: BackupAction,
    },
    /// Install for the current user from the extracted release folder
    Install {
        /// Install even if tuxhub already manages an installation
        #[arg(long)]
        force: bool,
    },
    /// Remove the installation, the launcher and the login entry
    Uninstall {
        /// Also remove the settings
        #[arg(long)]
        purge: bool,
    },
}

#[derive(Subcommand)]
enum BackupAction {
    /// Write the chosen groups into a new or an empty private folder
    Export {
        dir: PathBuf,
        /// Comma-separated groups: settings, apps (default: all)
        #[arg(long, value_delimiter = ',')]
        groups: Option<Vec<String>>,
    },
    /// Replace the chosen groups with those of a backup folder
    Import {
        dir: PathBuf,
        /// Comma-separated groups: settings, apps (default: all)
        #[arg(long, value_delimiter = ',')]
        groups: Option<Vec<String>>,
    },
}

fn main() {
    let cli = Cli::parse();
    let result = match cli.command {
        None => TOOL.run_window(),
        Some(cmd) => run(cmd),
    };
    if let Err(e) = result {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

fn run(cmd: Command) -> io::Result<()> {
    match cmd {
        Command::Daemon => {
            if !daemon::run()? {
                eprintln!("The service is already running.");
            }
            Ok(())
        }
        Command::Status => print_status(&TOOL.request("status", Value::Null)?),
        Command::Streams => {
            let list = TOOL.request("streams", Value::Null)?;
            let list = list.as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                println!("No application is recording from a microphone.");
            }
            for s in list {
                println!("{}", stream_line(&s));
            }
            Ok(())
        }
        Command::Learn => learn(),
        Command::Keys { keys } => {
            let keys: Vec<String> = keys.iter().map(|k| k.trim().to_uppercase()).collect();
            if let Some(bad) = keys.iter().find(|k| parse_key(k).is_none()) {
                return Err(io::Error::other(format!(
                    "unknown or unsupported key {bad:?}"
                )));
            }
            set(json!({ "keys": keys }))
        }
        Command::Apps { apps } => set(json!({ "apps": apps })),
        Command::Only { apps } => {
            let conditions = parse_conditions(&apps).map_err(io::Error::other)?;
            set(json!({ "only_when": conditions }))
        }
        Command::Windows => {
            let status = TOOL.request("status", Value::Null)?;
            let list = TOOL.request("windows", Value::Null)?;
            let list = list.as_array().cloned().unwrap_or_default();
            if status["focus_available"] != json!(true) {
                println!("Open windows are only detected on KDE Plasma.");
            } else if list.is_empty() {
                println!("No window is open.");
            }
            for w in list {
                let text = |k: &str| shown(w[k].as_str().unwrap_or_default());
                let marks: Vec<&str> = [("active", "in foreground"), ("matched", "selected")]
                    .into_iter()
                    .filter(|(k, _)| w[*k] == json!(true))
                    .map(|(_, mark)| mark)
                    .collect();
                println!(
                    "{:<28} {:<36} {}",
                    text("term"),
                    text("class"),
                    marks.join(", ")
                );
            }
            Ok(())
        }
        Command::Mode { mode } => set(json!({ "mode": mode })),
        Command::Enable => set(json!({ "enabled": true })),
        Command::Disable => set(json!({ "enabled": false })),
        Command::Backup { action } => run_backup(action),
        Command::Install { force } => {
            let dir = TOOL.install(force)?;
            TOOL.refresh_at(&dir, Config::load().start_at_login)?;
            TOOL.start_service_in(&dir)?;
            println!("Installed to {}.", dir.display());
            println!("Push-to-Mute is in the application menu and starts at login.");
            println!("tuxhub detects this installation automatically.");
            Ok(())
        }
        Command::Uninstall { purge } => {
            for path in TOOL.uninstall(purge, &[])? {
                println!("Removed {}", path.display());
            }
            remove_system_files()
        }
    }
}

/// Removes the udev rule, the helper and the polkit policy that the setup of
/// the input access wrote, which needs the administrator password once more.
fn remove_system_files() -> io::Result<()> {
    let installed: Vec<&str> = [
        admin::UDEV_RULE_PATH,
        admin::HELPER_PATH,
        admin::POLICY_PATH,
    ]
    .into_iter()
    .filter(|p| std::path::Path::new(p).exists())
    .collect();
    if installed.is_empty() {
        return Ok(());
    }
    let files = installed.join(", ");
    eprintln!(
        "Your system will ask for your password to remove the system files of Push-to-Mute \
         ({files})."
    );
    match admin::remove_system_files()? {
        admin::Outcome::Done => {
            for path in &installed {
                println!("Removed {path}");
            }
            if installed.contains(&admin::UDEV_RULE_PATH) {
                println!(
                    "Restart the computer to close the input devices for your programs again."
                );
            }
        }
        admin::Outcome::Cancelled => {
            println!("Kept {files}: the password dialog was cancelled.")
        }
    }
    Ok(())
}

fn run_backup(action: BackupAction) -> io::Result<()> {
    let (method, dir, groups) = match action {
        BackupAction::Export { dir, groups } => ("backup.export", dir, groups),
        BackupAction::Import { dir, groups } => ("backup.import", dir, groups),
    };
    TOOL.backup_command(method, &dir, groups, daemon::backup_offline)
}

fn set(patch: Value) -> io::Result<()> {
    TOOL.request("config.set", patch)?;
    print_status(&TOOL.request("status", Value::Null)?)
}

fn stream_line(s: &Value) -> String {
    let text = |k: &str| shown(s[k].as_str().unwrap_or_default());
    let mark = if s["matched"] == json!(true) {
        "muted on key"
    } else {
        ""
    };
    format!(
        "{:<28} {:<28} {:<28} {mark}",
        text("name"),
        text("binary"),
        text("app_id")
    )
}

/// A name as it is safe to print: other programs choose the names of their
/// streams and windows, so characters that control the terminal or reorder
/// the text are replaced.
fn shown(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{61c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => char::REPLACEMENT_CHARACTER,
            c if c.is_control() => char::REPLACEMENT_CHARACTER,
            c => c,
        })
        .collect()
}

fn print_status(s: &Value) -> io::Result<()> {
    let cfg = TOOL.request("config.get", Value::Null)?;
    let list = |v: &Value| {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(shown)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    println!(
        "State:     {}",
        shown(s.get("text").and_then(Value::as_str).unwrap_or("unknown"))
    );
    println!(
        "Keys:      {}",
        Some(list(&cfg["keys"]))
            .filter(|s| !s.is_empty())
            .unwrap_or("none".into())
    );
    println!("Mode:      {}", cfg["mode"].as_str().unwrap_or_default());
    println!("Apps:      {}", list(&cfg["apps"]));
    let met = &s["met"].as_array().cloned().unwrap_or_default();
    let only: Vec<String> = cfg["only_when"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let mark = if met.contains(&c["app"]) { ", met" } else { "" };
            format!(
                "{} ({}{mark})",
                shown(c["app"].as_str().unwrap_or_default()),
                c["when"].as_str().unwrap_or_default()
            )
        })
        .collect();
    if only.is_empty() {
        println!("Only when: always");
    } else {
        println!("Only when: {}", only.join(", "));
        println!(
            "Windows:   {}",
            if s["focus_available"] == json!(true) {
                "detected through KWin"
            } else {
                "not detected; focused entries count while the application runs"
            }
        );
    }
    println!("Devices:   {}", s["devices"]);
    Ok(())
}

fn learn() -> io::Result<()> {
    let stream = TOOL.connect_or_start()?;
    tuxhub_tool_kit::request_on(&stream, "learn.start", Value::Null)?;
    eprintln!("Press the push-to-talk key (Esc cancels) ...");
    stream.set_read_timeout(Some(Duration::from_secs(20)))?;
    for line in BufReader::new(&stream).lines() {
        let msg: Value = serde_json::from_str(&line?).map_err(io::Error::other)?;
        if msg.get("method").and_then(Value::as_str) != Some("learned") {
            continue;
        }
        let Some(key) = msg["params"]["key"].as_str() else {
            eprintln!("Cancelled.");
            return Ok(());
        };
        let cfg = tuxhub_tool_kit::request_on(&stream, "config.get", Value::Null)?;
        let mut keys: Vec<Value> = cfg["keys"].as_array().cloned().unwrap_or_default();
        if !keys.contains(&json!(key)) {
            keys.push(json!(key));
        }
        tuxhub_tool_kit::request_on(&stream, "config.set", json!({ "keys": keys }))?;
        let mut out = io::stdout();
        writeln!(out, "Added {key}.")?;
        return Ok(());
    }
    Err(io::Error::other("no key was pressed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_applications_cannot_control_the_terminal() {
        let line = stream_line(&json!({
            "name": "Disc\u{1b}]52;c;AAAA\u{7}ord\nroot",
            "binary": "a\u{9b}2Jb\r",
            "app_id": "x\u{202e}y\u{2066}",
            "matched": true,
        }));
        assert!(!line.chars().any(char::is_control), "{line:?}");
        assert!(!line.contains(['\u{202e}', '\u{2066}']), "{line:?}");
        assert!(line.contains("muted on key"));
        assert_eq!(
            shown("TeamSpeak 3 – Gäste 日本"),
            "TeamSpeak 3 – Gäste 日本"
        );
    }
}
