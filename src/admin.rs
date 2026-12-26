//! Tasks that need administrator rights, run through pkexec.
//!
//! pkexec starts a fixed helper (`polkit/helper.sh`) that can do only these
//! tasks. A polkit policy gives each of them a clear text in the password
//! dialog. The tool is installed per user without a package, so the first
//! setup writes the helper and the policy along with the udev rule; until
//! then the dialog shows polkit's default text, and the app explains it
//! beforehand. `uninstall` removes all three again.

use std::ffi::OsStr;
use std::io::{self, Write};
use std::process::{Command, Stdio};

pub const HELPER_DIR: &str = "/usr/local/libexec/tuxhub-push-to-mute";
pub const HELPER_PATH: &str = "/usr/local/libexec/tuxhub-push-to-mute/helper";
pub const POLICY_PATH: &str =
    "/usr/share/polkit-1/actions/io.github.sirsnolte.tuxhub.push-to-mute.policy";
pub const ACTION_INPUT_ACCESS: &str = "io.github.sirsnolte.tuxhub.push-to-mute.input-access";
pub const ACTION_REMOVE: &str = "io.github.sirsnolte.tuxhub.push-to-mute.remove";

/// udev rule that the helper installs: it opens the input devices to every
/// program of the user at the local seat, like membership in the `input`
/// group. The interface and the dialog say so.
pub const UDEV_RULE_PATH: &str = "/etc/udev/rules.d/60-tuxhub-input.rules";
pub const UDEV_RULE: &str = "SUBSYSTEM==\"input\", KERNEL==\"event*\", TAG+=\"uaccess\"\n";

/// Subcommands of the helper; each one is a polkit action of its own.
const INPUT_ACCESS: &str = "input-access";
const REMOVE: &str = "remove";

pub const POLICY: &str = include_str!("../polkit/io.github.sirsnolte.tuxhub.push-to-mute.policy");
const HELPER_TEMPLATE: &str = include_str!("../polkit/helper.sh");

/// Writes the helper from standard input and runs it. Used while the helper
/// or the policy is missing or outdated. A fixed script: nothing from the
/// caller is put into it.
macro_rules! bootstrap {
    ($task:literal) => {
        concat!(
            "set -eu; umask 022; d=/usr/local/libexec/tuxhub-push-to-mute; ",
            "mkdir -p \"$d\"; cat >\"$d/helper.new\"; chmod 0755 \"$d/helper.new\"; ",
            "mv -f \"$d/helper.new\" \"$d/helper\"; exec \"$d/helper\" ",
            $task
        )
    };
}
const BOOTSTRAP: &str = bootstrap!("input-access");
const BOOTSTRAP_REMOVE: &str = bootstrap!("remove");

/// The helper as it is installed, with the policy it writes.
pub fn helper_script() -> String {
    HELPER_TEMPLATE.replace("@POLICY@", POLICY.trim_end())
}

/// How a task with administrator rights ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// The password dialog was closed without authenticating.
    Cancelled,
}

/// How pkexec is started for the setup.
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    /// The current helper and policy are installed: the dialog shows the
    /// text of the policy.
    Helper,
    /// The helper is written first, from standard input; the dialog still
    /// shows polkit's default text.
    Bootstrap,
}

/// Chooses the route from the installed helper and policy.
pub fn route(helper: Option<&[u8]>, policy: Option<&[u8]>) -> Route {
    let current = helper_script();
    if helper == Some(current.as_bytes()) && policy == Some(POLICY.as_bytes()) {
        Route::Helper
    } else {
        Route::Bootstrap
    }
}

fn read_installed(path: &str) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

/// Lets the user read input devices: installs the udev rule, the helper and
/// the policy.
pub fn setup_input_access() -> io::Result<Outcome> {
    let route = route(
        read_installed(HELPER_PATH).as_deref(),
        read_installed(POLICY_PATH).as_deref(),
    );
    setup_with(OsStr::new("pkexec"), &route)
}

fn setup_with(pkexec: &OsStr, route: &Route) -> io::Result<Outcome> {
    match route {
        Route::Helper => run(pkexec, &[HELPER_PATH, INPUT_ACCESS], None),
        Route::Bootstrap => run(
            pkexec,
            &["/bin/sh", "-c", BOOTSTRAP],
            Some(helper_script().as_bytes()),
        ),
    }
}

/// Removes the udev rule, the policy and the helper.
pub fn remove_system_files() -> io::Result<Outcome> {
    let route = route(
        read_installed(HELPER_PATH).as_deref(),
        read_installed(POLICY_PATH).as_deref(),
    );
    remove_with(OsStr::new("pkexec"), &route)
}

/// The helper of an earlier version leaves the udev rule behind, so an
/// outdated or missing one is replaced first.
fn remove_with(pkexec: &OsStr, route: &Route) -> io::Result<Outcome> {
    match route {
        Route::Helper => run(pkexec, &[HELPER_PATH, REMOVE], None),
        Route::Bootstrap => run(
            pkexec,
            &["/bin/sh", "-c", BOOTSTRAP_REMOVE],
            Some(helper_script().as_bytes()),
        ),
    }
}

/// Runs pkexec and maps its exit status: 126 and 127 mean that the dialog
/// was closed or the password was not accepted.
fn run(pkexec: &OsStr, args: &[&str], input: Option<&[u8]>) -> io::Result<Outcome> {
    let mut child = Command::new(pkexec)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => io::Error::other("pkexec is not installed"),
            _ => io::Error::other(format!("cannot start pkexec: {e}")),
        })?;
    if let Some(input) = input {
        let mut stdin = child.stdin.take().expect("stdin is piped");
        // Read by the helper before it runs; a closed pipe means pkexec
        // stopped early, which its exit status reports.
        let _ = stdin.write_all(input);
    }
    let status = child.wait()?;
    match status.code() {
        Some(0) => Ok(Outcome::Done),
        Some(126 | 127) => Ok(Outcome::Cancelled),
        Some(code) => Err(io::Error::other(format!(
            "the system helper failed with exit status {code}"
        ))),
        None => Err(io::Error::other(format!(
            "the system helper failed ({status})"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    /// Writes a script and waits until it can run: a test that forks at the
    /// same time may still hold the file open for writing for a moment
    /// ("Text file busy"). Scripts exit at once when called with `--probe`.
    fn write_executable(path: &Path, script: &str) {
        std::fs::write(path, script).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while let Err(e) = Command::new(path).arg("--probe").status() {
            assert!(
                e.raw_os_error() == Some(libc::ETXTBSY) && std::time::Instant::now() < deadline,
                "{e}"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// A stand-in for pkexec that records its arguments and standard input
    /// and exits with the given status.
    struct FakePkexec {
        dir: PathBuf,
    }

    impl FakePkexec {
        fn new(name: &str, status: i32) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("tuxhub-ptm-pkexec-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let script = format!(
                "#!/bin/sh\n[ \"$1\" = --probe ] && exit 0\n\
                 printf '%s\\n' \"$@\" >\"{0}/args\"\ncat >\"{0}/stdin\"\nexit {status}\n",
                dir.display()
            );
            write_executable(&dir.join("pkexec"), &script);
            Self { dir }
        }

        fn exe(&self) -> PathBuf {
            self.dir.join("pkexec")
        }

        fn args(&self) -> Vec<String> {
            std::fs::read_to_string(self.dir.join("args"))
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect()
        }

        fn stdin(&self) -> String {
            std::fs::read_to_string(self.dir.join("stdin")).unwrap()
        }
    }

    impl Drop for FakePkexec {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn uses_the_helper_once_it_and_the_policy_are_current() {
        let helper = helper_script();
        let current = (Some(helper.as_bytes()), Some(POLICY.as_bytes()));
        assert_eq!(route(current.0, current.1), Route::Helper);
    }

    #[test]
    fn bootstraps_while_helper_or_policy_is_missing_or_outdated() {
        let helper = helper_script();
        let h = Some(helper.as_bytes());
        let p = Some(POLICY.as_bytes());
        assert_eq!(route(None, None), Route::Bootstrap);
        assert_eq!(route(h, None), Route::Bootstrap);
        assert_eq!(route(None, p), Route::Bootstrap);
        assert_eq!(route(Some(b"#!/bin/sh\nold\n"), p), Route::Bootstrap);
        assert_eq!(route(h, Some(b"<policyconfig/>")), Route::Bootstrap);
    }

    #[test]
    fn runs_the_fixed_helper_with_the_clear_text_action() {
        let fake = FakePkexec::new("helper", 0);
        assert_eq!(
            setup_with(fake.exe().as_os_str(), &Route::Helper).unwrap(),
            Outcome::Done
        );
        assert_eq!(fake.args(), [HELPER_PATH, "input-access"]);
        assert_eq!(fake.stdin(), "");
    }

    #[test]
    fn bootstrap_passes_the_helper_on_standard_input() {
        let fake = FakePkexec::new("bootstrap", 0);
        assert_eq!(
            setup_with(fake.exe().as_os_str(), &Route::Bootstrap).unwrap(),
            Outcome::Done
        );
        assert_eq!(fake.args(), ["/bin/sh", "-c", BOOTSTRAP]);
        assert_eq!(fake.stdin(), helper_script());
    }

    #[test]
    fn closing_the_dialog_is_a_cancel_not_an_error() {
        for status in [126, 127] {
            let fake = FakePkexec::new(&format!("cancel-{status}"), status);
            assert_eq!(
                setup_with(fake.exe().as_os_str(), &Route::Helper).unwrap(),
                Outcome::Cancelled
            );
            assert_eq!(
                remove_with(fake.exe().as_os_str(), &Route::Helper).unwrap(),
                Outcome::Cancelled
            );
        }
    }

    #[test]
    fn a_failing_helper_is_an_error() {
        let fake = FakePkexec::new("fail", 1);
        let err = setup_with(fake.exe().as_os_str(), &Route::Bootstrap).unwrap_err();
        assert!(err.to_string().contains("exit status 1"), "{err}");
    }

    #[test]
    fn a_missing_pkexec_is_reported() {
        let err = setup_with(OsStr::new("/nonexistent/pkexec"), &Route::Helper).unwrap_err();
        assert!(err.to_string().contains("pkexec"), "{err}");
    }

    #[test]
    fn removal_runs_the_helper_with_its_own_action() {
        let fake = FakePkexec::new("remove", 0);
        assert_eq!(
            remove_with(fake.exe().as_os_str(), &Route::Helper).unwrap(),
            Outcome::Done
        );
        assert_eq!(fake.args(), [HELPER_PATH, "remove"]);

        // The helper of an earlier version would keep the udev rule.
        let fake = FakePkexec::new("remove-outdated", 0);
        assert_eq!(
            remove_with(fake.exe().as_os_str(), &Route::Bootstrap).unwrap(),
            Outcome::Done
        );
        assert_eq!(fake.args(), ["/bin/sh", "-c", BOOTSTRAP_REMOVE]);
        assert_eq!(fake.stdin(), helper_script());
    }

    fn sh(args: &[&str], script: &str) -> std::process::Output {
        Command::new("sh")
            .arg("-c")
            .arg(script)
            .arg("helper")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    #[test]
    fn helper_and_bootstrap_are_valid_shell() {
        for script in [helper_script().as_str(), BOOTSTRAP, BOOTSTRAP_REMOVE] {
            let out = Command::new("sh")
                .args(["-n", "-c", script])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    #[test]
    fn helper_refuses_anything_but_its_own_tasks() {
        // Each of these must stop before the helper touches anything.
        let helper = helper_script();
        for args in [
            &[][..],
            &["install"][..],
            &["../input-access"][..],
            &["input-access", "/etc/passwd"][..],
            &["remove", "extra"][..],
            &["--help"][..],
        ] {
            let out = sh(args, &helper);
            assert_eq!(out.status.code(), Some(2), "{args:?}");
            assert!(String::from_utf8_lossy(&out.stderr).contains("usage"));
        }
    }

    #[test]
    fn helper_embeds_the_policy_verbatim() {
        let helper = helper_script();
        assert!(!helper.contains("@POLICY@"));
        assert!(helper.contains(POLICY.trim_end()));
        // The heredoc ends at the first line that is only "POLICY".
        assert!(!POLICY.lines().any(|l| l == "POLICY"));
        assert!(helper.contains(&format!("dir={HELPER_DIR}\n")));
        assert!(helper.contains(&format!("policy={POLICY_PATH}\n")));
        assert!(helper.contains(&format!("rule={}\n", UDEV_RULE_PATH)));
        assert!(helper.contains(&format!("printf '%s\\n' '{}'", UDEV_RULE.trim_end())));
        assert!(BOOTSTRAP.contains(&format!("d={HELPER_DIR};")));
        assert!(BOOTSTRAP.ends_with(&format!("\"$d/helper\" {INPUT_ACCESS}")));
        assert!(BOOTSTRAP_REMOVE.ends_with(&format!("\"$d/helper\" {REMOVE}")));
    }

    #[test]
    fn helper_writes_rule_and_policy_and_removes_them_again() {
        // Runs the real helper with its fixed paths moved into a scratch
        // folder and a stand-in for udevadm.
        let root = std::env::temp_dir().join(format!("tuxhub-ptm-helper-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let udevadm = bin.join("udevadm");
        write_executable(
            &udevadm,
            &format!(
                "#!/bin/sh\n[ \"$1\" = --probe ] && exit 0\necho \"$*\" >>\"{}/udevadm.log\"\n",
                root.display()
            ),
        );
        let r = root.display();
        let script = helper_script()
            .replace(
                "PATH=/usr/sbin:/usr/bin:/sbin:/bin",
                &format!("PATH={}:/usr/bin:/bin", bin.display()),
            )
            .replace(
                &format!("dir={HELPER_DIR}"),
                &format!("dir={r}{HELPER_DIR}"),
            )
            .replace(
                &format!("policy={POLICY_PATH}"),
                &format!("policy={r}{POLICY_PATH}"),
            )
            .replace("/etc/udev/rules.d", &format!("{r}/etc/udev/rules.d"));
        let helper = root.join(HELPER_PATH.trim_start_matches('/'));
        std::fs::create_dir_all(helper.parent().unwrap()).unwrap();
        std::fs::write(&helper, "installed").unwrap();

        let out = sh(&[INPUT_ACCESS], &script);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let rule = root.join(UDEV_RULE_PATH.trim_start_matches('/'));
        assert_eq!(std::fs::read_to_string(&rule).unwrap(), UDEV_RULE);
        let policy = root.join(POLICY_PATH.trim_start_matches('/'));
        assert_eq!(std::fs::read_to_string(&policy).unwrap(), POLICY);
        assert_eq!(
            std::fs::read_to_string(root.join("udevadm.log")).unwrap(),
            "control --reload-rules\ntrigger --subsystem-match=input --action=change\n"
        );

        std::fs::remove_file(root.join("udevadm.log")).unwrap();
        let out = sh(&[REMOVE], &script);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!rule.exists());
        assert_eq!(
            std::fs::read_to_string(root.join("udevadm.log")).unwrap(),
            "control --reload-rules\ntrigger --subsystem-match=input --action=change\n"
        );
        assert!(!policy.exists());
        assert!(!helper.exists());
        assert!(!helper.parent().unwrap().exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn xpath(expr: &str) -> String {
        let file =
            std::env::temp_dir().join(format!("tuxhub-ptm-policy-{}.xml", std::process::id()));
        std::fs::write(&file, POLICY).unwrap();
        let out = Command::new("xmllint")
            .args(["--nonet", "--xpath", expr])
            .arg(&file)
            .output()
            .expect("xmllint is installed");
        let _ = std::fs::remove_file(&file);
        assert!(
            out.status.success(),
            "{expr}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    #[test]
    fn policy_is_well_formed_xml() {
        let file = std::env::temp_dir().join(format!("tuxhub-ptm-wf-{}.xml", std::process::id()));
        std::fs::write(&file, POLICY).unwrap();
        let out = Command::new("xmllint")
            .args(["--nonet", "--noout"])
            .arg(&file)
            .output()
            .expect("xmllint is installed");
        let _ = std::fs::remove_file(&file);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn every_action_has_english_and_german_text_and_runs_the_helper() {
        assert_eq!(xpath("count(//action)"), "2");
        for (id, argv1) in [(ACTION_INPUT_ACCESS, INPUT_ACCESS), (ACTION_REMOVE, REMOVE)] {
            let action = format!("//action[@id='{id}']");
            for part in ["message", "description"] {
                assert_eq!(
                    xpath(&format!("count({action}/{part}[not(@xml:lang)])")),
                    "1"
                );
                assert_eq!(
                    xpath(&format!("count({action}/{part}[@xml:lang='de'])")),
                    "1"
                );
            }
            assert_eq!(
                xpath(&format!(
                    "string({action}/annotate[@key='org.freedesktop.policykit.exec.path'])"
                )),
                HELPER_PATH
            );
            assert_eq!(
                xpath(&format!(
                    "string({action}/annotate[@key='org.freedesktop.policykit.exec.argv1'])"
                )),
                argv1
            );
            for key in ["allow_any", "allow_inactive", "allow_active"] {
                assert_eq!(
                    xpath(&format!("string({action}/defaults/{key})")),
                    "auth_admin"
                );
            }
        }
        assert_eq!(
            xpath(&format!(
                "string(//action[@id='{ACTION_INPUT_ACCESS}']/message[not(@xml:lang)])"
            )),
            "Allow your programs to read keyboard and mouse input, so that Push-to-Mute can detect your push-to-talk key"
        );
    }
}
