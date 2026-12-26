//! Rust controller for the GTK3 shortcut exception configurator (`c_engine/viewer_shortcuts.c`).
//! Drives both the launcher's Settings -> Keyboard tab and standalone `uuremote-viewer shortcuts-ui`.
//! Never logs shortcut chords or key events.
use super::shortcut_prefs::{self, AddError, ChordSpec, ListKind, ShortcutPrefs};
use crate::i18n::s;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

extern "C" {
    fn uu_shortcuts_ui_set_state(grab_keys: c_int, local_lines: *const c_char, remote_lines: *const c_char);
    fn uu_shortcuts_ui_feedback(text: *const c_char, is_error: c_int);
    fn uu_shortcuts_ui_take_command(out: *mut c_char, len: usize) -> c_int;
    fn uu_shortcuts_window_start() -> c_int;
    fn uu_shortcuts_window_present();
    fn uu_shortcuts_window_closed() -> c_int;
}

fn c_str(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

fn push_state_to_gtk(prefs: &ShortcutPrefs) {
    let local = c_str(&prefs.local_shortcuts.join("\n"));
    let remote = c_str(&prefs.remote_shortcuts.join("\n"));
    unsafe {
        uu_shortcuts_ui_set_state(prefs.grab_keys.into(), local.as_ptr(), remote.as_ptr());
    }
}

fn push_feedback(text: &str, is_error: bool) {
    let msg = c_str(text);
    unsafe {
        uu_shortcuts_ui_feedback(msg.as_ptr(), is_error.into());
    }
}

fn take_command() -> Option<String> {
    let mut buf = [0 as c_char; 256];
    let has = unsafe { uu_shortcuts_ui_take_command(buf.as_mut_ptr(), buf.len()) } != 0;
    let out = has.then(|| unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned());
    buf.fill(0);
    out
}

fn parse_kind(token: &str) -> Option<ListKind> {
    match token {
        "local" => Some(ListKind::LocalBlacklist),
        "remote" => Some(ListKind::RemoteWhitelist),
        _ => None,
    }
}

pub enum CmdOutcome {
    Refresh,
    Saved(String),
    Notice(String),
    Error(String),
    Ignore,
}

/// Applies one UI command against `path`, saving atomically when `prefs` changes.
pub fn apply_command_at(path: &Path, cmd: &str) -> (Option<ShortcutPrefs>, CmdOutcome) {
    let parts: Vec<&str> = cmd.split('\t').collect();
    if parts.as_slice() == ["refresh"] {
        return (Some(shortcut_prefs::load_from_path(path)), CmdOutcome::Refresh);
    }
    let mut prefs = shortcut_prefs::load_from_path(path);
    let save_err = |e: std::io::Error| {
        log::warn!("Cannot save viewer shortcut preferences: {:?}", e.kind());
        CmdOutcome::Error(s("无法保存快捷键配置", "Could not save shortcut preferences").to_owned())
    };
    match parts.as_slice() {
        ["mode", mode @ ("local" | "remote")] => {
            let want = *mode == "remote";
            prefs.grab_keys = want;
            match shortcut_prefs::save_to_path(path, &prefs) {
                Ok(()) => {
                    let msg = if want {
                        s("已切换为远端优先（立即对远控窗口生效）", "Switched to Remote-first (active immediately)")
                    } else {
                        s("已切换为本地优先（立即对远控窗口生效）", "Switched to Local-first (active immediately)")
                    };
                    (Some(prefs), CmdOutcome::Saved(msg.to_owned()))
                }
                Err(e) => (None, save_err(e)),
            }
        }
        ["add", target, raw] => {
            let Some(kind) = parse_kind(target) else { return (None, CmdOutcome::Ignore) };
            match prefs.add_text(kind, raw) {
                Ok(canonical) => match shortcut_prefs::save_to_path(path, &prefs) {
                    Ok(()) => (Some(prefs), CmdOutcome::Saved(crate::tr!("已添加：{canonical}", "Added: {canonical}"))),
                    Err(e) => (None, save_err(e)),
                },
                Err(err) => (None, CmdOutcome::Error(err.message().to_owned())),
            }
        }
        ["record", target, hw_str, mods_str, kv_name] => {
            let Some(kind) = parse_kind(target) else { return (None, CmdOutcome::Ignore) };
            let (Ok(hw), Ok(mods)) = (hw_str.parse::<u16>(), mods_str.parse::<u8>()) else {
                return (None, CmdOutcome::Error(AddError::InvalidSyntax.message().to_owned()));
            };
            let Some(chord) = ChordSpec::from_gdk(hw, mods, kv_name) else {
                return (
                    None,
                    CmdOutcome::Error(
                        s("无法识别该按键，可在右侧输入框手动输入", "Unrecognized key; try typing it manually").to_owned(),
                    ),
                );
            };
            match prefs.add_chord(kind, chord) {
                Ok(canonical) => match shortcut_prefs::save_to_path(path, &prefs) {
                    Ok(()) => (Some(prefs), CmdOutcome::Saved(crate::tr!("已录入：{canonical}", "Recorded: {canonical}"))),
                    Err(e) => (None, save_err(e)),
                },
                Err(err) => (None, CmdOutcome::Error(err.message().to_owned())),
            }
        }
        ["remove", target, chord] => {
            let Some(kind) = parse_kind(target) else { return (None, CmdOutcome::Ignore) };
            if !prefs.remove(kind, chord) {
                return (None, CmdOutcome::Ignore);
            }
            match shortcut_prefs::save_to_path(path, &prefs) {
                Ok(()) => (Some(prefs), CmdOutcome::Saved(crate::tr!("已移除：{chord}", "Removed: {chord}"))),
                Err(e) => (None, save_err(e)),
            }
        }
        ["clear", target] => {
            let Some(kind) = parse_kind(target) else { return (None, CmdOutcome::Ignore) };
            let removed = prefs.clear(kind);
            if removed == 0 {
                return (None, CmdOutcome::Notice(s("当前列表已为空", "List is already empty").to_owned()));
            }
            match shortcut_prefs::save_to_path(path, &prefs) {
                Ok(()) => (
                    Some(prefs),
                    CmdOutcome::Saved(crate::tr!("已清空列表（移除 {removed} 项）", "Cleared list (removed {removed})")),
                ),
                Err(e) => (None, save_err(e)),
            }
        }
        ["preset", preset_id] => match prefs.apply_preset(preset_id) {
            Some((_, 0)) => (
                None,
                CmdOutcome::Notice(
                    s("预设模板中的快捷键已全部在列表中", "All shortcuts from this preset are already in the list")
                        .to_owned(),
                ),
            ),
            Some((_, added)) => match shortcut_prefs::save_to_path(path, &prefs) {
                Ok(()) => (
                    Some(prefs),
                    CmdOutcome::Saved(crate::tr!("已应用预设模板（新增 {added} 项）", "Preset applied (added {added})")),
                ),
                Err(e) => (None, save_err(e)),
            },
            None => (None, CmdOutcome::Ignore),
        },
        _ => (None, CmdOutcome::Ignore),
    }
}

pub struct Controller {
    path: PathBuf,
    last_raw: Option<String>,
    last_pushed: Option<ShortcutPrefs>,
    next_disk_poll: Instant,
}

impl Controller {
    pub fn new() -> Self {
        let mut ctl = Self {
            path: shortcut_prefs::prefs_path(),
            last_raw: None,
            last_pushed: None,
            next_disk_poll: Instant::now(),
        };
        ctl.sync_from_disk(true);
        ctl
    }

    pub fn sync_from_disk(&mut self, force: bool) {
        let raw = std::fs::read_to_string(&self.path).ok();
        if !force && raw == self.last_raw {
            return;
        }
        self.last_raw = raw;
        let prefs = shortcut_prefs::load_from_path(&self.path);
        if force || self.last_pushed.as_ref() != Some(&prefs) {
            push_state_to_gtk(&prefs);
            self.last_pushed = Some(prefs);
        }
    }

    pub fn tick(&mut self) {
        while let Some(cmd) = take_command() {
            let (updated, outcome) = apply_command_at(&self.path, &cmd);
            if let Some(prefs) = updated {
                self.last_raw = std::fs::read_to_string(&self.path).ok();
                push_state_to_gtk(&prefs);
                self.last_pushed = Some(prefs);
            }
            match outcome {
                CmdOutcome::Saved(msg) | CmdOutcome::Notice(msg) => push_feedback(&msg, false),
                CmdOutcome::Error(msg) => push_feedback(&msg, true),
                CmdOutcome::Refresh | CmdOutcome::Ignore => {}
            }
        }
        if Instant::now() >= self.next_disk_poll {
            self.sync_from_disk(false);
            self.next_disk_poll = Instant::now() + Duration::from_secs(1);
        }
    }
}

pub const IPC_ENV: &str = "UU_VIEWER_COMMANDS";

#[cfg(any(test, feature = "viewer-sdl"))]
pub struct StandaloneChild {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
}

#[cfg(any(test, feature = "viewer-sdl"))]
impl StandaloneChild {
    pub fn spawn_command(mut cmd: std::process::Command) -> std::io::Result<Self> {
        let mut child = cmd
            .env(IPC_ENV, "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take();
        if let Some(ref pipe) = stdin {
            use std::os::fd::AsRawFd;
            unsafe {
                let flags = libc::fcntl(pipe.as_raw_fd(), libc::F_GETFL);
                if flags >= 0 {
                    let _ = libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
                }
            }
        }
        Ok(Self { child, stdin })
    }

    #[cfg(feature = "viewer-sdl")]
    pub fn spawn_self() -> std::io::Result<Self> {
        let exe = std::env::current_exe()?;
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("shortcuts-ui");
        Self::spawn_command(cmd)
    }

    pub fn reap_if_exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// Requests an already-running `shortcuts-ui` child to raise its window over a non-blocking
    /// stdin pipe. Safe even before the child finishes `exec` or GTK initialization.
    pub fn try_present(&mut self) -> bool {
        if self.reap_if_exited() {
            return false;
        }
        let Some(stdin) = self.stdin.as_mut() else {
            return false;
        };
        use std::io::Write;
        match stdin.write(b"present\n") {
            Ok(_) => true,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) =>
            {
                true
            }
            Err(_) => {
                self.stdin = None;
                let _ = self.child.try_wait();
                false
            }
        }
    }
}

#[cfg(any(test, feature = "viewer-sdl"))]
impl Drop for StandaloneChild {
    fn drop(&mut self) {
        self.stdin = None;
        let _ = self.child.try_wait();
    }
}

#[cfg(feature = "viewer-sdl")]
pub fn present_or_spawn(slot: &mut Option<StandaloneChild>) {
    if slot.as_mut().is_some_and(StandaloneChild::try_present) {
        return;
    }
    *slot = None;
    match StandaloneChild::spawn_self() {
        Ok(child) => *slot = Some(child),
        Err(e) => log::warn!("Cannot open shortcut settings window: {e}"),
    }
}

pub async fn run_standalone() -> Result<(), String> {
    // Register SIGUSR1 before GTK initialization so external signals during startup never trigger
    // the default termination disposition.
    let mut usr1 = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1()).ok();
    let mut present_rx = (std::env::var(IPC_ENV).as_deref() == Ok("1")).then(|| {
        let (present_tx, present_rx) = tokio::sync::mpsc::channel::<()>(4);
        std::thread::spawn(move || {
            use std::io::Read;
            let mut input = std::io::stdin().lock();
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            while input.read(&mut byte).ok() == Some(1) {
                if byte[0] == b'\n' {
                    if line.as_slice() == b"present" {
                        let _ = present_tx.try_send(());
                    }
                    line.clear();
                } else if line.len() < 32 {
                    line.push(byte[0]);
                } else {
                    while byte[0] != b'\n' && input.read(&mut byte).ok() == Some(1) {}
                    line.clear();
                }
            }
        });
        present_rx
    });
    let mut ctl = Controller::new();
    if unsafe { uu_shortcuts_window_start() } != 0 {
        return Err("Cannot open the shortcut settings window (GTK3 and a graphical session are required)".into());
    }
    ctl.sync_from_disk(true);
    loop {
        if unsafe { uu_shortcuts_window_closed() } != 0 {
            break;
        }
        ctl.tick();
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(120)) => {}
            msg = async {
                match present_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => match msg {
                Some(()) => {
                    if let Some(rx) = present_rx.as_mut() {
                        while rx.try_recv().is_ok() {}
                    }
                    ctl.sync_from_disk(true);
                    unsafe { uu_shortcuts_window_present(); }
                }
                None => present_rx = None,
            },
            _ = async {
                match usr1.as_mut() {
                    Some(sig) => { let _ = sig.recv().await; }
                    None => std::future::pending::<()>().await,
                }
            } => {
                ctl.sync_from_disk(true);
                unsafe { uu_shortcuts_window_present(); }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_commands_update_prefs_atomically_and_report_validation_errors() {
        let dir = std::env::temp_dir().join(format!("uu-shortcut-ui-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("viewer.json");
        std::fs::write(&path, r#"{"quality":3,"volume":80}"#).unwrap();

        let (p, out) = apply_command_at(&path, "mode\tremote");
        assert!(p.unwrap().grab_keys);
        assert!(matches!(out, CmdOutcome::Saved(_)));

        // Record Alt+Super+Space via Linux evdev hardware_keycode (KEY_SPACE=57 -> 65)
        let (p, out) = apply_command_at(&path, "record\tlocal\t65\t10\tspace");
        assert_eq!(p.unwrap().local_shortcuts, vec!["Alt+Super+Space"]);
        assert!(matches!(out, CmdOutcome::Saved(_)));

        // Duplicate rejected
        let (p, out) = apply_command_at(&path, "add\tlocal\tSuper+Alt+Space");
        assert!(p.is_none());
        assert!(matches!(out, CmdOutcome::Error(_)));

        // Reserved viewer shortcut rejected
        let (p, out) = apply_command_at(&path, "add\tlocal\tCtrl+Alt+M");
        assert!(p.is_none());
        assert!(matches!(out, CmdOutcome::Error(_)));

        // Preset merge & clear
        let (p, out) = apply_command_at(&path, "preset\tomarchy-mac");
        assert_eq!(p.unwrap().local_shortcuts.len(), shortcut_prefs::PRESET_OMARCHY_MAC.len());
        assert!(matches!(out, CmdOutcome::Saved(_)));

        let (p, _) = apply_command_at(&path, "remove\tlocal\tSuper+1");
        assert!(!p.unwrap().local_shortcuts.contains(&"Super+1".to_owned()));

        let (p, _) = apply_command_at(&path, "clear\tlocal");
        assert!(p.unwrap().local_shortcuts.is_empty());

        // Unrelated viewer preferences survived every mutation
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["quality"], 3);
        assert_eq!(v["volume"], 80);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn present_during_child_startup_queues_over_stdin_without_killing_child() {
        // Simulates `shortcuts-ui` still inside startup / GTK init (default SIGUSR1 disposition
        // would terminate it) when the user clicks "Configure shortcut lists…" a second time.
        let mut cmd = std::process::Command::new("sh");
        cmd.args([
            "-c",
            "test \"$UU_VIEWER_COMMANDS\" = 1 && sleep 0.12 && IFS= read -r line && test \"$line\" = present",
        ]);
        let mut handle = StandaloneChild::spawn_command(cmd).unwrap();
        assert!(handle.try_present(), "present must succeed while child is still starting");
        let status = handle.child.wait().unwrap();
        assert!(status.success(), "child should receive present command and exit cleanly: {status:?}");
        assert!(handle.reap_if_exited());
        assert!(!handle.try_present(), "exited child must report not-running so caller respawns");
    }
}
