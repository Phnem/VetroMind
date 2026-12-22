//! The one program of a silent install that stays put. It starts the version `current.json` points at, switches
//! to a staged one when the app asks for a restart, and goes back if the new one cannot come up.
//!
//! Layout next to this file: `current.json`, `versions/<version>/Vetro Mind.exe`, and in each version a
//! `healthy` file that the app writes once its window is up. The app stages; only this program switches.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// The app exits with this to be started again, on the staged version if there is one.
const RESTART_CODE: i32 = 75;
/// How long a version that never came up before is given to say that it has.
const PATIENCE: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_millis(200);
const APP: &str = if cfg!(windows) { "Vetro Mind.exe" } else { "Vetro Mind" };

#[derive(Default, Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
struct Pointer {
    current: Option<String>,
    previous: Option<String>,
    pending: Option<String>,
    /// Versions that did not come up. The app does not stage them again.
    failed: Vec<String>,
    /// The program installed before the first silent update, for when nothing here starts.
    fallback: Option<String>,
    /// The next start stays in the tray.
    hidden: bool,
}

impl Pointer {
    fn read(root: &Path) -> Self {
        fs::read(root.join("current.json")).ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Written beside and renamed over, so that a power cut leaves the old pointer or the new one.
    fn write(&self, root: &Path) {
        let temp = root.join("current.json.launcher");
        if fs::write(&temp, serde_json::to_vec_pretty(self).unwrap_or_default()).is_ok() {
            let _ = fs::rename(&temp, root.join("current.json"));
        }
    }

    fn switch_to_pending(&mut self, root: &Path) {
        if let Some(next) = self.pending.take() {
            if installed(root, &next) && self.current.as_ref() != Some(&next) {
                self.previous = self.current.take();
                self.current = Some(next);
            }
        }
    }

    fn give_up_on(&mut self, root: &Path, version: &str) {
        self.failed.retain(|v| v != version);
        self.failed.push(version.to_string());
        self.pending = None;
        self.current = self.previous.take().filter(|v| installed(root, v));
    }
}

/// A version is a directory name and nothing more: the file is user-writable and never steers out of `versions`.
fn plain(version: &str) -> bool {
    !version.is_empty() && !version.starts_with('.')
        && version.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
}

fn dir(root: &Path, version: &str) -> PathBuf {
    root.join("versions").join(version)
}

fn installed(root: &Path, version: &str) -> bool {
    plain(version) && dir(root, version).join(APP).is_file()
}

/// Removes what neither runs now nor could be gone back to. A directory the app is still unpacking stays.
fn clean(root: &Path, pointer: &Pointer) {
    let keep = [&pointer.current, &pointer.previous, &pointer.pending];
    let Ok(entries) = fs::read_dir(root.join("versions")) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let unpacking = name.to_str().is_some_and(|n| n.ends_with(".tmp"));
        if !unpacking && !keep.iter().any(|v| v.as_deref() == name.to_str()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

trait Running {
    /// The exit code, once it has exited.
    fn exit(&mut self) -> Option<i32>;
    fn kill(&mut self);
}

impl Running for Child {
    fn exit(&mut self) -> Option<i32> {
        match self.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
            Ok(None) => None,
            Err(_) => Some(-1),
        }
    }

    fn kill(&mut self) {
        let _ = Child::kill(self);
        let _ = self.wait();
    }
}

#[derive(Debug, PartialEq)]
enum End {
    Closed,
    Restart,
    Broken,
}

fn watch(app: &mut dyn Running, marker: Option<&Path>, patience: Duration, poll: Duration, mut proven: impl FnMut()) -> End {
    let started = Instant::now();
    let mut waiting = marker.filter(|m| !m.is_file());
    if waiting.is_none() {
        proven();
    }
    loop {
        if waiting.is_some_and(Path::is_file) {
            waiting = None;
            proven();
        }
        if let Some(code) = app.exit() {
            return match code {
                RESTART_CODE => End::Restart,
                // Closed by the user before it reported is not a failure; an error before that is.
                0 => End::Closed,
                _ if waiting.is_some_and(|m| !m.is_file()) => End::Broken,
                _ => End::Closed,
            };
        }
        if waiting.is_some() && started.elapsed() > patience {
            app.kill();
            return End::Broken;
        }
        std::thread::sleep(poll);
    }
}

/// Runs the app until it is closed for good.
fn supervise(
    root: &Path,
    patience: Duration,
    poll: Duration,
    start: &mut dyn FnMut(&Path, bool) -> Option<Box<dyn Running>>,
) {
    let mut first = Pointer::read(root);
    first.switch_to_pending(root);
    first.write(root);
    loop {
        let mut pointer = Pointer::read(root);
        let version = pointer.current.clone().filter(|v| installed(root, v));
        let exe = match &version {
            Some(v) => dir(root, v).join(APP),
            None => match pointer.fallback.as_ref().map(PathBuf::from).filter(|f| f.is_file()) {
                Some(exe) => exe,
                None => return,
            },
        };
        let hidden = std::mem::take(&mut pointer.hidden);
        if hidden {
            pointer.write(root);
        }
        let marker = version.as_ref().map(|v| dir(root, v).join("healthy"));
        let end = match start(&exe, hidden) {
            Some(mut app) => watch(app.as_mut(), marker.as_deref(), patience, poll, || {
                if version.is_some() {
                    clean(root, &Pointer::read(root));
                }
            }),
            None => End::Broken,
        };
        match end {
            End::Closed => return,
            End::Restart => {
                let mut pointer = Pointer::read(root);
                pointer.switch_to_pending(root);
                pointer.write(root);
            }
            End::Broken => {
                // The installed program failing is nothing this can repair.
                let Some(version) = version else { return };
                let mut pointer = Pointer::read(root);
                pointer.give_up_on(root, &version);
                pointer.write(root);
            }
        }
    }
}

/// Held for as long as this launcher supervises, so that a second click does not switch versions under it.
fn lock(root: &Path) -> Option<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    options.open(root.join("launcher.lock")).ok()
}

fn main() {
    let Ok(me) = std::env::current_exe() else { return };
    let Some(root) = me.parent() else { return };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = |exe: &Path| {
        let mut command = Command::new(exe);
        command.args(&args);
        if let Some(parent) = exe.parent() {
            command.current_dir(parent);
        }
        command
    };
    let Some(_held) = lock(root) else {
        // Another launcher is in charge: open one more window of what it runs, as a second click always did.
        if let Some(version) = Pointer::read(root).current.filter(|v| installed(root, v)) {
            let _ = command(&dir(root, &version).join(APP)).spawn();
        }
        return;
    };
    supervise(root, PATIENCE, POLL, &mut |exe, hidden| {
        let mut command = command(exe);
        if hidden {
            command.arg("--hidden");
        }
        command.env("VETRO_LAUNCHER", &me);
        command.spawn().ok().map(|child| Box::new(child) as Box<dyn Running>)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Fake(Option<i32>);

    impl Running for Fake {
        fn exit(&mut self) -> Option<i32> {
            self.0
        }
        fn kill(&mut self) {
            self.0 = Some(-9);
        }
    }

    fn install(root: &Path, version: &str) {
        fs::create_dir_all(dir(root, version)).unwrap();
        fs::write(dir(root, version).join(APP), b"app").unwrap();
    }

    /// Runs the launcher over scripted starts: for each, whether it reports healthy and how it ends.
    fn run(root: &Path, script: &[(bool, Option<i32>)]) -> Vec<String> {
        let started = RefCell::new(Vec::new());
        let mut script = script.iter();
        supervise(root, Duration::from_millis(30), Duration::from_millis(1), &mut |exe, _| {
            let version = exe.parent()?.file_name()?.to_str()?.to_string();
            let &(healthy, end) = script.next()?;
            if healthy {
                fs::write(exe.parent()?.join("healthy"), b"").unwrap();
            }
            started.borrow_mut().push(version);
            Some(Box::new(Fake(end)) as Box<dyn Running>)
        });
        started.into_inner()
    }

    fn setup(pointer: Pointer, versions: &[&str]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for version in versions {
            install(root.path(), version);
        }
        pointer.write(root.path());
        root
    }

    fn on(current: &str, pending: Option<&str>) -> Pointer {
        Pointer { current: Some(current.into()), pending: pending.map(Into::into), ..Default::default() }
    }

    #[test]
    fn a_staged_version_is_switched_to_and_the_oldest_is_dropped() {
        let root = setup(on("2", Some("3")), &["1", "2", "3", "4.tmp"]);
        assert_eq!(run(root.path(), &[(true, Some(0))]), ["3"]);
        let pointer = Pointer::read(root.path());
        assert_eq!((pointer.current.as_deref(), pointer.previous.as_deref(), pointer.pending), (Some("3"), Some("2"), None));
        assert!(!dir(root.path(), "1").exists());
        assert!(dir(root.path(), "2").exists());
        assert!(dir(root.path(), "4.tmp").exists());
    }

    #[test]
    fn a_restart_request_applies_what_was_staged_while_running() {
        let root = setup(on("1", None), &["1", "2"]);
        let started = RefCell::new(Vec::new());
        supervise(root.path(), Duration::from_millis(30), Duration::from_millis(1), &mut |exe, _| {
            let version = exe.parent()?.file_name()?.to_str()?.to_string();
            let first = started.borrow().is_empty();
            started.borrow_mut().push(version);
            fs::write(exe.parent()?.join("healthy"), b"").unwrap();
            if first {
                // The app stages the next one and asks to be restarted.
                let mut pointer = Pointer::read(root.path());
                pointer.pending = Some("2".into());
                pointer.write(root.path());
            }
            Some(Box::new(Fake(Some(if first { RESTART_CODE } else { 0 }))) as Box<dyn Running>)
        });
        assert_eq!(started.into_inner(), ["1", "2"]);
    }

    #[test]
    fn a_version_that_crashes_or_hangs_is_rolled_back() {
        for end in [Some(1), None] {
            let root = setup(on("1", Some("2")), &["1", "2"]);
            fs::write(dir(root.path(), "1").join("healthy"), b"").unwrap();
            assert_eq!(run(root.path(), &[(false, end), (false, Some(0))]), ["2", "1"]);
            let pointer = Pointer::read(root.path());
            assert_eq!(pointer.current.as_deref(), Some("1"));
            assert_eq!(pointer.failed, ["2"]);
        }
    }

    #[test]
    fn a_crash_after_it_came_up_is_not_a_bad_version() {
        let root = setup(on("1", Some("2")), &["1", "2"]);
        assert_eq!(run(root.path(), &[(true, Some(1))]), ["2"]);
        assert_eq!(Pointer::read(root.path()).current.as_deref(), Some("2"));
    }

    #[test]
    fn the_first_silent_version_falls_back_to_the_installed_program() {
        let root = tempfile::tempdir().unwrap();
        install(root.path(), "2");
        let original = root.path().join("original.exe");
        fs::write(&original, b"app").unwrap();
        Pointer { pending: Some("2".into()), fallback: Some(original.to_string_lossy().into()), ..Default::default() }
            .write(root.path());
        let started = RefCell::new(Vec::new());
        supervise(root.path(), Duration::from_millis(30), Duration::from_millis(1), &mut |exe, _| {
            started.borrow_mut().push(exe.to_path_buf());
            let code = if started.borrow().len() == 1 { 1 } else { 0 };
            Some(Box::new(Fake(Some(code))) as Box<dyn Running>)
        });
        assert_eq!(started.into_inner(), [dir(root.path(), "2").join(APP), original]);
    }

    #[test]
    fn a_pointer_cannot_lead_outside_the_versions() {
        let root = setup(on("..", None), &[]);
        assert!(run(root.path(), &[(true, Some(0))]).is_empty());
    }
}
