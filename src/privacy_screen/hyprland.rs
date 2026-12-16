//! Hyprland / Omarchy privacy screen: a real session lock (ext-session-lock through the Omarchy
//! lock plugin), disabling the local physical input devices, and zeroing every output's gamma LUT
//! through `wlr-gamma-control-unstable-v1`, so the seat cannot be used or seen while the desktop is
//! remote-controlled. The gamma blackout turns the physical scanout black while the compositor keeps
//! rendering, so screencopy capture and remote input keep working, and DPMS stays on (turning DPMS
//! off stops Hyprland rendering and makes capture return black or stall). Both picture and
//! screen-off modes black the screen: the lock only hides the desktop until the viewer's
//! saved-password auto-unlock releases it, so the gamma blackout is what keeps the local screen
//! hidden for the whole privacy session.
//!
//! The lock is Quickshell's: it outlives this process, and unlocking needs the user's password
//! (typed locally, or by the viewer's auto-unlock into the lock screen's password field). Leaving
//! the privacy mode re-enables the local input devices and restores gamma but does not unlock, so
//! a crash never leaves an unlocked, unattended desktop. Input devices are re-enabled with
//! `hyprctl`, which works from the guard process too, so a killed host cannot strand a disabled
//! keyboard behind a lock screen.
use super::{
    backend::{Backend, Entered},
    record::Journal,
    tool, Mode,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

pub const NAME: &str = "hyprland";

#[derive(serde::Serialize, serde::Deserialize)]
struct Data {
    wayland_display: String,
    #[serde(default)]
    devices: Vec<String>,
}

pub struct Hyprland;

// ---- Omarchy lock screen -------------------------------------------------

fn omarchy_status() -> Result<serde_json::Value, String> {
    let text = tool::run("omarchy-shell", &["lock".into(), "status".into()])?;
    serde_json::from_str(text.trim()).map_err(|_| "unparsable omarchy lock status".into())
}

fn omarchy_locked() -> Option<bool> {
    omarchy_status().ok()?.get("locked")?.as_bool()
}

/// Lock through the Omarchy system entry point (also resets the keyboard layout, locks 1Password
/// and stops the screensaver), then wait for the session lock to actually become active.
fn omarchy_lock_now() -> Result<(), String> {
    tool::run("omarchy-system-lock", &[])?;
    for _ in 0..40 {
        if omarchy_locked() == Some(true) { return Ok(()); }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("Omarchy lock screen did not engage".into())
}

// ---- Local input blocking through `hl.device` -----------------------------

/// Devices that must stay enabled: the host's own remote virtual keyboard/pointer and the
/// hardware switches/buttons that still have to work on a locked, remote-controlled seat.
///
/// Hyprland names the virtual keyboard `hl-virtual-keyboard-<appid>` but the virtual pointer has
/// no name in `zwlr_virtual_pointer_v1`, so Hyprland falls back to `unknown-device` (see
/// `CInputManager::getNameForNewDevice`). Both must survive local-input blocking, or the phone
/// loses its pointer.
fn keep_device(name: &str) -> bool {
    name.contains("uuremote")
        || name.starts_with("hl-virtual-")
        || name.starts_with("unknown-device")
        || matches!(name, "power-button" | "power-button-1" | "sleep-button" | "video-bus")
}

/// Every local keyboard, pointer, tablet and touch device `hyprctl` lists, except the kept ones.
fn local_input_devices() -> Result<Vec<String>, String> {
    let text = tool::run("hyprctl", &["devices".into(), "-j".into()])?;
    let json: serde_json::Value = serde_json::from_str(text.trim()).map_err(|_| "unparsable hyprctl devices output".to_string())?;
    let mut devices = Vec::new();
    for section in ["mice", "keyboards", "tablets", "touch"] {
        if let Some(items) = json.get(section).and_then(serde_json::Value::as_array) {
            for item in items {
                if let Some(name) = item.get("name").and_then(serde_json::Value::as_str) {
                    if !keep_device(name) { devices.push(name.to_owned()); }
                }
            }
        }
    }
    Ok(devices)
}

fn lua_string(name: &str) -> String {
    name.replace('\\', "\\\\").replace('"', "\\\"")
}

fn set_device(name: &str, enabled: bool) -> Result<(), String> {
    let script = format!("hl.device({{ name = \"{}\", enabled = {} }})", lua_string(name), enabled);
    tool::run("hyprctl", &["eval".into(), script])?;
    Ok(())
}

fn restore_input(devices: &[String]) -> Result<(), String> {
    for name in devices { set_device(name, true).map_err(|e| format!("enable input device: {e}"))?; }
    Ok(())
}

// ---- Keep-awake while locked ---------------------------------------------
//
// Omarchy's lock blanks the displays after a few seconds of no input, which turns DPMS off and
// stops Hyprland rendering (black capture). While a viewer is connected the host pokes the output
// power back on, so the lock screen and the stream stay visible. The same loop re-applies the zero
// gamma table: at enter time the compositor may have only its headless fallback output (monitor
// DPMS-off or disconnected, which cannot take a gamma table); once a physical output shows up
// (monitor wake, replug, unlock wake) it must be blacked out too.

struct KeepAwake { cancel: Arc<AtomicBool>, handle: Option<std::thread::JoinHandle<()>> }
static KEEP_AWAKE: Mutex<Option<KeepAwake>> = Mutex::new(None);

fn start_keep_awake() {
    stop_keep_awake();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let handle = std::thread::spawn(move || {
        let mut tick = 0u32;
        let mut gamma_error_logged = false;
        loop {
            for _ in 0..10 {
                if flag.load(Ordering::SeqCst) { return; }
                std::thread::sleep(Duration::from_millis(100));
            }
            if flag.load(Ordering::SeqCst) { return; }
            tick += 1;
            if tick % 2 == 0 {
                if let Err(e) = crate::capture::keep_display_awake() {
                    log::warn!("Privacy Hyprland keep-awake: {e}");
                }
            }
            match crate::wayland::gamma_black() {
                Ok(()) => gamma_error_logged = false,
                Err(e) => if !gamma_error_logged {
                    log::warn!("Privacy Hyprland gamma blackout re-apply failed: {e}");
                    gamma_error_logged = true;
                }
            }
        }
    });
    let mut slot = KEEP_AWAKE.lock().unwrap_or_else(|e| e.into_inner());
    *slot = Some(KeepAwake { cancel, handle: Some(handle) });
}

fn stop_keep_awake() {
    // Join before the caller restores gamma, so a tick already in flight cannot re-black the
    // outputs after the restore. The loop checks the cancellation flag every 100 ms.
    let entry = KEEP_AWAKE.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(mut entry) = entry {
        entry.cancel.store(true, Ordering::SeqCst);
        if let Some(handle) = entry.handle.take() { let _ = handle.join(); }
    }
}

// ---- Detection and backend ----------------------------------------------

fn hyprland_markers(desktop: Option<&str>, signature: Option<&str>) -> bool {
    let desktop = desktop.unwrap_or_default();
    let named = desktop.split(':').any(|entry| entry.eq_ignore_ascii_case("Hyprland"));
    let signature = signature.is_some_and(|value| !value.is_empty());
    named || signature
}

pub fn detected() -> bool {
    cfg!(all(target_os = "linux", feature = "wayland"))
        && crate::desktop_backend::detect().ok() == Some(crate::desktop_backend::DesktopBackend::Wayland)
        && std::env::var("WAYLAND_DISPLAY").is_ok_and(|value| !value.is_empty())
        && hyprland_markers(
            std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
            std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok().as_deref(),
        )
        && crate::wayland::gamma_available()
}

impl Backend for Hyprland {
    fn name(&self) -> &'static str {
        NAME
    }

    fn unavailable(&self, _mode: Mode) -> Option<String> {
        if !tool::available("hyprctl") { return Some("privacy screen needs hyprctl".into()); }
        if !tool::available("omarchy-shell") { return Some("privacy screen needs the Omarchy shell".into()); }
        if std::env::var_os("OMARCHY_PATH").is_none() { return Some("privacy screen needs OMARCHY_PATH".into()); }
        if !crate::wayland::gamma_available() {
            return Some("Hyprland privacy screen needs wlr-gamma-control on the Wayland connection".into());
        }
        None
    }

    fn enter(&self, mode: Mode, journal: &mut Journal) -> Result<Entered, String> {
        // Lock first: without the lock there is nothing protecting the local seat.
        omarchy_lock_now()?;
        let devices = local_input_devices().map_err(|e| format!("enumerate input devices: {e}"))?;
        let data = Data {
            wayland_display: std::env::var("WAYLAND_DISPLAY").unwrap_or_default(),
            devices,
        };
        journal.save(&data)?;
        for name in &data.devices { set_device(name, false).map_err(|e| format!("block input device: {e}"))?; }
        // Black the physical scanout for both modes. The session lock only hides the desktop until
        // the viewer's saved-password auto-unlock releases it; the gamma blackout is what keeps the
        // local screen hidden for the whole privacy session, however the lock ends up.
        if let Err(e) = crate::wayland::gamma_black() {
            for name in &data.devices { let _ = set_device(name, true); }
            return Err(e);
        }
        start_keep_awake();
        log::info!(
            "Privacy Hyprland: session locked, input_devices={}, outputs blacked out (mode={mode:?})",
            data.devices.len()
        );
        Ok(Entered::default())
    }

    fn leave(&self, data: &serde_json::Value) -> Result<(), String> {
        let data: Data = serde_json::from_value(data.clone()).map_err(|_| "invalid Hyprland recovery data")?;
        stop_keep_awake();
        // Re-enable the local input first: a crash leaves the session locked, and the local user
        // must still be able to type their password. hyprctl works without the engine, so the
        // guard can run it after the host dies.
        let input = restore_input(&data.devices).map_err(|e| format!("enable input devices: {e}"));
        // Gamma resets itself when the engine connection closes; a guard process has no engine, so
        // this is best-effort here and the compositor still restores the LUT on connection loss.
        if let Err(e) = crate::wayland::gamma_restore() { log::warn!("Privacy Hyprland gamma restore: {e}"); }
        let _ = crate::capture::keep_display_awake();
        // Deliberately no unlock: the lock is Quickshell's and needs the user's password.
        input?;
        log::info!(
            "Privacy Hyprland restored: input devices re-enabled (display {})",
            if data.wayland_display.is_empty() { "?" } else { &data.wayland_display }
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{keep_device, lua_string, Data, hyprland_markers};

    #[test]
    fn recognizes_hyprland_session_markers() {
        assert!(hyprland_markers(Some("Hyprland"), None));
        assert!(hyprland_markers(Some("ubuntu:Hyprland"), None));
        assert!(hyprland_markers(None, Some("11cbc6c5_1797357617_937899998")));
        assert!(!hyprland_markers(Some("GNOME"), Some("")));
        assert!(!hyprland_markers(None, None));
    }

    #[test]
    fn recovery_data_round_trips() {
        let saved = serde_json::to_value(Data { wayland_display: "wayland-1".into(), devices: vec!["--usb-keyboard".into()] }).unwrap();
        let restored: Data = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.wayland_display, "wayland-1");
        assert_eq!(restored.devices, vec!["--usb-keyboard"]);
        // Legacy records (before local input blocking) have no `devices` field.
        let legacy: Data = serde_json::from_value(serde_json::json!({"wayland_display": "wayland-1"})).unwrap();
        assert!(legacy.devices.is_empty());
        assert!(serde_json::from_value::<Data>(serde_json::json!({"unexpected": 1})).is_err());
    }

    #[test]
    fn keeps_remote_and_power_devices_enabled() {
        assert!(keep_device("hl-virtual-keyboard-uuremote-server"));
        assert!(keep_device("hl-virtual-pointer-uuremote-server"));
        // The virtual pointer is unnamed in the protocol, so Hyprland calls it this.
        assert!(keep_device("unknown-device"));
        assert!(keep_device("unknown-device-1"));
        assert!(keep_device("power-button"));
        assert!(keep_device("power-button-1"));
        assert!(keep_device("sleep-button"));
        assert!(keep_device("video-bus"));
        assert!(!keep_device("--usb-keyboard"));
        assert!(!keep_device("sigmachip-usb-mouse"));
    }

    #[test]
    fn escapes_device_names_for_lua() {
        assert_eq!(lua_string("--usb-keyboard"), "--usb-keyboard");
        assert_eq!(lua_string("a\"b"), "a\\\"b");
        assert_eq!(lua_string("a\\b"), "a\\\\b");
    }
}
