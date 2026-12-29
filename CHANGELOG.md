# Changelog

All notable changes are documented in this file. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [0.7.1] - 2026-12-29

### Changed

- The service socket, the window, the installation and the backup come from
  the crate that all tuxhub tools share, instead of a copy in this repository.

### Security

- Updated crates with known vulnerabilities. The build uses GitHub Actions
  pinned to commits.
- The setup of the access to input devices says that it opens keyboard and
  mouse input to every program you run, not only to Push-to-Mute.
- `uninstall` also removes the udev rule of that setup.
- `streams`, `windows` and `status` replace control characters in the names
  of other programs.

## [0.7.0] - 2026-12-12

### Changed

- Password dialogs say what they are for. Setting up the access to the
  push-to-talk key runs a fixed helper through its own polkit action, so the
  dialog reads "Allow Push-to-Mute to read your push-to-talk key" instead of
  a raw `sh -c` command. The first setup installs the helper
  (`/usr/local/libexec/tuxhub-push-to-mute/helper`) and the policy
  (`/usr/share/polkit-1/actions/io.github.sirsnolte.tuxhub.push-to-mute.policy`);
  until then the dialog shows the system's default text.
- Before the system asks, the page shows what the password is for, in its
  own window and inside tuxhub.
- Closing the password dialog is no longer reported as a failed setup; the
  page returns to where it was.
- `uninstall` removes the helper and the policy again, which asks for the
  password once more.

## [0.6.0] - 2026-12-12

### Changed

- The page uses the same layout as the other tuxhub tools: the tabs sit in a
  top bar that stays in place while the page scrolls, and the content is a
  centred column up to 960 px wide, in its own window and inside tuxhub. The
  access warning is shown below the tabs.

## [0.5.0] - 2026-12-08

### Added

- Backup and restore with tuxhub 0.15.0 or newer (`backup.describe`,
  `backup.export` and `backup.import` on the live interface). The groups
  `settings` (keys, mode, release delay, start at login) and `apps`
  (applications to mute and where muting is active) can be restored
  separately; a group that is left out stays as it is.
- `tuxhub-push-to-mute backup export <dir>` and `backup import <dir>` do the
  same without tuxhub, with `--groups` for a selection. A restore is checked
  completely before anything changes and takes effect at once in the running
  service.

## [0.4.0] - 2026-10-25

Requires tuxhub 0.7.0 or newer.

### Changed

- tuxhub talks to the service over its live interface, the socket
  `$XDG_RUNTIME_DIR/tuxhub/push-to-mute.sock`, and starts the service when
  needed. The window and the command line use the same socket.
- The service offers its basic settings (enabled, mode, release delay, start
  at login) and the action `toggle` to every live client; changes reach all
  of them at once. Keys, applications and conditions stay in the tool's own
  interface.
- A file that is not a socket in place of the socket is never removed; the
  service refuses to start instead. A line over 1 MiB, or one that is not a
  JSON object, closes only that connection.

### Removed

- tuxhub mode (`--tuxhub`) and the `configure` request, used by tuxhub 0.5
  and older.

## [0.3.1] - 2026-10-24

### Fixed

- The taskbar matches the window to its launcher and icon: the window reports
  its app id to the compositor.
- The page inside tuxhub no longer shows a stray pixel at the top left.

## [0.3.0] - 2026-10-23

### Added

- Muting can be limited to certain applications: while one of them is
  running, or while its window is in the foreground. Without entries,
  Push-to-Mute stays active everywhere. The status shows when it is waiting
  for an application.
- List of open windows with a switch each, on KDE Plasma 6. Other desktops
  treat entries for the foreground like running applications.
- Commands `only` and `windows`; `status` shows the conditions.

## [0.2.0] - 2026-10-23

### Changed

- Interface rebuilt with Web Awesome and the tuxhub theme, so the window and
  the page inside tuxhub match tuxhub.
- Keys and applications can be removed with the keyboard; each remove button
  is named after its entry.
- Each recording application is a row with a switch; the whole row toggles it.

## [0.1.0] - 2026-10-22

First release.

### Added

- Mutes selected voice chat applications while a push-to-talk key is held,
  or switches on each press. The key still reaches the game.
- Any keyboard key or extra mouse button as trigger, set by pressing it;
  several keys at once.
- Live list of the applications recording from a microphone; presets for
  Discord, Vesktop, WebCord, TeamSpeak and Mumble.
- Adjustable release delay, pause and resume, start at login.
- Background service shared by the window, tuxhub and the command line.
- Installation without tuxhub, with launcher and login entry. tuxhub detects
  such an installation automatically.

[0.7.0]: https://github.com/SirSnolte/tuxhub-push-to-mute/releases/tag/v0.7.0
[0.6.0]: https://github.com/SirSnolte/tuxhub-push-to-mute/releases/tag/v0.6.0
[0.5.0]: https://github.com/SirSnolte/tuxhub-push-to-mute/releases/tag/v0.5.0
[0.4.0]: https://github.com/SirSnolte/tuxhub-push-to-mute/releases/tag/v0.4.0
[0.3.1]: https://github.com/SirSnolte/tuxhub-push-to-mute/releases/tag/v0.3.1
[0.3.0]: https://github.com/SirSnolte/tuxhub-push-to-mute/releases/tag/v0.3.0
[0.2.0]: https://github.com/SirSnolte/tuxhub-push-to-mute/releases/tag/v0.2.0
[0.1.0]: https://github.com/SirSnolte/tuxhub-push-to-mute/releases/tag/v0.1.0
