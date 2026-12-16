//! Host privacy screen (防窥): the viewer's RPC 7 hides the local screen and blocks local input
//! while it controls the desktop. This module is the desktop-independent controller: it counts
//! desktop sessions, switches modes, rolls back failures, keeps the recovery record and the guard,
//! and serves the protocol. Desktop work lives behind `backend::Backend` (kde, gnome, hyprland, x11).
mod backend;
mod cover;
mod guard;
mod gnome;
mod hyprland;
mod kde;
mod mode;
mod protocol;
mod record;
mod tool;
mod x11;

pub use mode::Mode;
/// Backend name of the X11 implementation, for callers that must know it does not use the portal.
pub use x11::NAME as X11_BACKEND;
/// Backend name of the Hyprland implementation, which also dims outputs without a portal.
pub use hyprland::NAME as HYPRLAND_BACKEND;
use std::sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Mutex};

struct Active { mode: Mode, record: Option<record::Record> }
struct State { sessions: usize, active: Option<Active> }
static STATE: Mutex<State> = Mutex::new(State { sessions: 0, active: None });
/// Lock-free view of `STATE.active` for capture/input paths.
static ACTIVE: AtomicBool = AtomicBool::new(false);
static PICTURE: AtomicBool = AtomicBool::new(false);
static POINTER: Mutex<Option<[f64; 4]>> = Mutex::new(None);
/// Set by any viewer RPC 7 during the current desktop sessions and cleared when the last one
/// ends. An auto-enable never overrides it, including an RPC that arrives after the connection
/// opens but before `session_started` bumps the counter.
static VIEWER_OVERRIDE: AtomicBool = AtomicBool::new(false);
/// Bumped when a new first desktop session spawns its auto-enable thread. A reconnect that beats
/// the 500 ms poll would otherwise leave the old waiter running for up to five minutes.
static AUTO_GENERATION: AtomicU64 = AtomicU64::new(0);
/// iOS viewers encode "screen off" as `enable=0, type=3`, and Windows viewers carry every request
/// in `type` with `enable=0`; see `protocol::Request::normalize_ios_screen_off` and
/// `protocol::Request::normalize_windows`.
static VIEWER_IOS: AtomicBool = AtomicBool::new(false);
static VIEWER_WINDOWS: AtomicBool = AtomicBool::new(false);

pub fn supported() -> bool { backend::detect().is_some() }
/// Record the desktop controller's platform for the RPC 7 encoder quirks.
pub fn set_viewer_controller(controller: crate::input::Controller) {
    VIEWER_IOS.store(controller == crate::input::Controller::Ios, Ordering::Relaxed);
    VIEWER_WINDOWS.store(controller == crate::input::Controller::Windows, Ordering::Relaxed);
}
pub fn active() -> bool { ACTIVE.load(Ordering::Relaxed) }
/// Whether the running privacy backend only recolors outputs (X11 gamma or Hyprland
/// wlr-gamma-control): it owns neither a portal idle inhibitor nor an input block, so idle
/// keep-alive must keep running.
pub fn gamma_only_active() -> bool {
    active()
        && backend::detect().is_some_and(|backend| {
            backend.name() == X11_BACKEND || backend.name() == HYPRLAND_BACKEND
        })
}
/// The viewer's privacy_type now in effect.
pub fn current_type() -> u8 {
    if !active() { mode::TYPE_OFF } else if PICTURE.load(Ordering::Relaxed) { Mode::Picture.wire_type() } else { Mode::ScreenOff.wire_type() }
}
/// Message 15 SystemStateChange { 5 PrivateScreenState } for the state now in effect.
pub fn state_message(seq: u64, timestamp: u64) -> Vec<u8> {
    crate::initialization::envelope(seq, timestamp, 15, &protocol::state_change(current_type()))
}
/// See `backend::Entered::pointer_region`.
pub fn pointer_region() -> Option<[f64; 4]> { *POINTER.lock().ok()? }
/// A session rebuild replaced the virtual output: refresh the region absolute input maps into.
pub fn refresh_pointer_region() {
    if !active() { return; }
    for _ in 0..10 {
        if let Some(region) = backend::detect().and_then(backend::Backend::refresh_pointer_region) {
            if let Ok(mut pointer) = POINTER.lock() { *pointer = Some(region); }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    log::warn!("Privacy pointer region not refreshed: virtual output layout did not settle");
}

fn publish(active: Option<&Active>) {
    ACTIVE.store(active.is_some(), Ordering::Relaxed);
    PICTURE.store(active.is_some_and(|a| a.mode == Mode::Picture), Ordering::Relaxed);
}
fn leave(state: &mut State) -> Result<(), String> {
    let Some(active) = state.active.as_ref() else { return Ok(()) };
    cover::hide();
    if let Ok(mut p) = POINTER.lock() { *p = None; }
    if let Some(record) = &active.record {
        let backend = backend::named(&record.backend).ok_or("unknown privacy backend in the recovery record")?;
        backend.leave(&record.data)?;
    }
    record::remove()?;
    state.active = None;
    publish(None);
    guard::stop();
    log::info!("Privacy screen restored");
    Ok(())
}
fn enter(state: &mut State, mode: Mode) -> Result<(), String> {
    record::ownership()?;
    if state.active.as_ref().is_some_and(|a| a.mode == mode) { return Ok(()); }
    // Switching mode: start over from the restored desktop.
    leave(state)?;
    let backend = backend::detect().ok_or("privacy screen is not supported on this desktop")?;
    if let Some(reason) = backend.unavailable(mode) { return Err(reason); }
    // A pending recovery must never be overwritten by a new snapshot.
    if record::pending() { return Err("previous output recovery is pending".into()); }
    guard::start()?;
    // Published before the backend runs: capture keep-awake paths must not undo its changes.
    state.active = Some(Active { mode, record: None });
    publish(state.active.as_ref());
    let mut journal = record::Journal::new(backend.name(), mode);
    let result = backend.enter(mode, &mut journal);
    if let Some(active) = state.active.as_mut() { active.record = journal.into_record(); }
    let entered = result?;
    *POINTER.lock().map_err(|_| "pointer state poisoned")? = entered.pointer_region;
    log::info!("Privacy screen enabled: backend={} mode={mode:?}", backend.name());
    Ok(())
}
/// The viewer's last choice (1 off, 2 picture, 3 screen off), replayed on the next desktop connect.
fn save_preference(privacy_type: u8) {
    // Session lifecycle takes the settings lock before STATE; never take it while holding STATE.
    if let Err(e) = crate::system_actions::merge_save(|s| s.privacy_type = Some(privacy_type)) { log::warn!("Privacy mode not saved: {e}"); }
}
/// RPC 7: `mode` is None for an unknown privacy_type.
fn set(enable: bool, mode: Option<Mode>) -> Result<(), String> { set_inner(enable, mode, true) }
/// `save` records the viewer's preference; the auto-enable path must not overwrite it.
fn set_inner(enable: bool, mode: Option<Mode>, save: bool) -> Result<(), String> {
    let mut state = STATE.lock().map_err(|_| "privacy state poisoned")?;
    if !enable {
        let result = leave(&mut state);
        drop(state);
        // "Off" is remembered too, otherwise the next connect would replay the old mode.
        if result.is_ok() && save { save_preference(mode::TYPE_OFF); }
        return result;
    }
    let mode = mode.ok_or("unsupported privacy type")?;
    if state.sessions == 0 { return Err("no active desktop session".into()); }
    let result = enter(&mut state, mode);
    // A failed rollback keeps the record and the guard: the next request, exit or start retries.
    if result.is_err() { if let Err(e) = leave(&mut state) { log::warn!("Privacy rollback failed: {e}"); } }
    drop(state);
    if result.is_ok() && save { save_preference(mode.wire_type()); }
    result
}
/// Why RPC 7 cannot be served at all; checked before answering.
fn refuse(enable: bool, mode: Option<Mode>) -> Option<String> {
    if !enable { return None; }
    let Some(mode) = mode else { return Some("unsupported privacy type".into()) };
    if STATE.lock().map_or(true, |s| s.sessions == 0) { return Some("no active desktop session".into()); }
    let Some(backend) = backend::detect() else { return Some("privacy screen is not supported on this desktop".into()) };
    backend.unavailable(mode)
}
/// A switch the RPC accepted; run it with `Accepted::apply` after sending the response.
pub struct Accepted { enable: bool, mode: Option<Mode> }
/// RPC 7 answer, sent before the switch: the Mac viewer gives up on the RPC after a few seconds
/// (error 9998 + n in its RPC failure handler) and a switch takes longer. A later failure is
/// reported as ReportError -7, which the viewer handles by resetting its privacy menu.
pub fn rpc_accept(rpc: &[crate::protocol::WireField]) -> Option<(Vec<u8>, Option<Accepted>)> {
    let (header, mut request) = protocol::parse(rpc)?;
    if request.normalize_ios_screen_off(VIEWER_IOS.load(Ordering::Relaxed)) {
        // The viewer chose a mode even if the switch is refused below; cancel a pending auto-enable
        // as an accepted request would.
        VIEWER_OVERRIDE.store(true, Ordering::Relaxed);
        log::info!("Privacy request: iOS screen-off encoding normalized (enable=0 type=3)");
    } else if request.normalize_windows(VIEWER_WINDOWS.load(Ordering::Relaxed)) {
        VIEWER_OVERRIDE.store(true, Ordering::Relaxed);
        log::info!("Privacy request: Windows encoding normalized (enable=0 mode={:?})", request.mode);
    }
    if let Some(e) = refuse(request.enable, request.mode) {
        log::warn!("Privacy request refused: enable={} mode={:?}: {e}", request.enable, request.mode);
        return Some((protocol::response(&header, &request, true, current_type()), None));
    }
    let expected = if request.enable { request.mode.map_or(mode::TYPE_OFF, Mode::wire_type) } else { mode::TYPE_OFF };
    Some((protocol::response(&header, &request, false, expected), Some(Accepted { enable: request.enable, mode: request.mode })))
}
/// Mac 4.43.0 handleForReportError: -7 resets privacy to off; -9 reports an RDP session change,
/// not privacy success. Success is carried by RpcResponse 3 and SystemMetrics.setting 7.
pub const REPORT_ERROR: i32 = -7;
impl Accepted {
    pub fn apply(self) -> Result<(), String> {
        VIEWER_OVERRIDE.store(true, Ordering::Relaxed);
        let result = set(self.enable, self.mode);
        if let Err(e) = &result { log::warn!("Privacy request failed: enable={} mode={:?}: {e}", self.enable, self.mode); }
        result
    }
}
/// `UU_PRIVACY_AUTO` accepts `picture`/`2` and `screen-off`/`3`; anything else leaves the viewer
/// in charge (and so does the viewer's own RPC 7, which cancels a pending auto-enable).
fn parse_auto(value: &str) -> Option<Mode> {
    match value.trim().to_ascii_lowercase().as_str() {
        "2" | "picture" => Some(Mode::Picture),
        "3" | "screen-off" | "screen_off" => Some(Mode::ScreenOff),
        _ => None,
    }
}
fn auto_mode() -> Option<Mode> { std::env::var("UU_PRIVACY_AUTO").ok().as_deref().and_then(parse_auto) }
/// What to enable when a desktop controller connects: `UU_PRIVACY_AUTO` wins. Replaying the
/// viewer's last choice stays off unless `UU_PRIVACY_REMEMBER=1`, so an upgrade never starts a
/// privacy mode on connect without an explicit opt-in (1 off, or nothing saved, does nothing).
fn startup_mode() -> Option<Mode> {
    auto_mode().or_else(|| {
        if std::env::var("UU_PRIVACY_REMEMBER").ok().as_deref() != Some("1") { return None; }
        Mode::from_type(u64::from(crate::system_actions::load_settings().privacy_type?))
    })
}
/// Enter the auto mode with the viewer-override check inside the STATE lock, so a request that
/// lands between the caller's check and this lock still wins. Ok(false): the viewer overrode it.
fn auto_set(mode: Mode) -> Result<bool, String> {
    let mut state = STATE.lock().map_err(|_| "privacy state poisoned")?;
    if VIEWER_OVERRIDE.load(Ordering::Relaxed) { return Ok(false); }
    if state.sessions == 0 { return Err("no active desktop session".into()); }
    let result = enter(&mut state, mode);
    if result.is_err() { if let Err(e) = leave(&mut state) { log::warn!("Privacy rollback failed: {e}"); } }
    result.map(|_| true)
}
/// The watch is authoritative while it has a value. A None (the logind monitor lost the session)
/// must not fail open: ask logind directly before covering a possibly locked desktop.
fn currently_locked() -> bool {
    let locked = crate::session_lock::watch_locked();
    let state = *locked.borrow();
    match state {
        Some(state) => state,
        None => crate::session_lock::locked_now() == Some(true),
    }
}
/// The capture session and the viewer's CONTROL state need a moment after the peer connects;
/// retry while the portal session is still missing, and let the viewer's RPC 7 win if it arrives.
/// Whether the desktop capture backing privacy is up: the portal answers, and the capture
/// session that is running now has delivered at least one fresh frame.
fn capture_ready_for_privacy(available: bool, fresh_frames: u64) -> bool { available && fresh_frames > 0 }

fn auto_enable(mode: Mode, generation: u64) {
    // A locked desktop is already covered. Switching the share to the virtual output would hide
    // the lock screen the viewer needs to unlock, so wait for the local unlock first. Bounded:
    // a viewer that never unlocks, or leaves, must not hold this thread forever.
    let current = || AUTO_GENERATION.load(Ordering::Acquire) == generation;
    // Only portal backends ride the capture's portal session and switch to a virtual output,
    // which would hide the lock screen the viewer needs to unlock. The X11 and Hyprland gamma
    // backends dim/lock on their own without touching the share, so they enable right away —
    // Hyprland's privacy itself locks the seat, so waiting for an unlock would only delay it and
    // make the viewer unlock twice.
    let portal_backend = backend::detect().is_some_and(|backend| {
        backend.name() != X11_BACKEND && backend.name() != HYPRLAND_BACKEND
    });
    if portal_backend {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
        while currently_locked() {
            if !current() { return; }
            if VIEWER_OVERRIDE.load(Ordering::Relaxed) {
                log::info!("Privacy auto: skipped, the viewer already chose a mode");
                return;
            }
            if STATE.try_lock().is_ok_and(|state| state.sessions == 0) {
                log::info!("Privacy auto: skipped, the desktop session ended");
                return;
            }
            if std::time::Instant::now() >= deadline {
                log::info!("Privacy auto: desktop stayed locked; not covering it");
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
    for attempt in 1..=10 {
        if !current() { return; }
        if VIEWER_OVERRIDE.load(Ordering::Relaxed) {
            log::info!("Privacy auto: skipped, the viewer already chose a mode");
            return;
        }
        // The X11 and Hyprland backends detect themselves through their engine connection
        // (gamma availability), which comes up with the capture a moment after the peer connects.
        // Retry rather than giving up on the first pass.
        if backend::detect().is_none() {
            log::info!("Privacy auto: desktop backend not ready (attempt {attempt})");
            std::thread::sleep(std::time::Duration::from_secs(1));
            continue;
        }
        // A live Session object alone is not proof either — a stale one from the previous peer still
        // reads available — so require a fresh frame from the capture that is running now
        // (counter reset when the installed handle changes). ScreenOff before the first real
        // frame makes GNOME fail the pending restore (display-off deadlock).
        if portal_backend && !capture_ready_for_privacy(crate::portal::available(), crate::portal::fresh_frames()) {
            log::info!("Privacy auto: waiting for the desktop capture (attempt {attempt})");
            std::thread::sleep(std::time::Duration::from_secs(1));
            continue;
        }
        match auto_set(mode) {
            Ok(true) => { log::info!("Privacy auto: enabled mode={mode:?} on attempt {attempt}"); return; }
            Ok(false) => { log::info!("Privacy auto: skipped, the viewer already chose a mode"); return; }
            Err(e) if e.contains("no active desktop session") => return,
            Err(e) if e.contains("Portal desktop unavailable") || e.contains("not supported on this desktop") => {
                log::info!("Privacy auto: desktop not ready (attempt {attempt}): {e}");
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            Err(e) => { log::warn!("Privacy auto failed: {e}"); return; }
        }
    }
    log::warn!("Privacy auto: giving up; the viewer can still enable the privacy screen");
}
pub fn session_started() {
    let auto = startup_mode();
    let first = STATE.lock().ok().is_some_and(|mut s| { s.sessions += 1; s.sessions == 1 });
    let Some(mode) = auto else { return };
    if !first { return; }
    let generation = AUTO_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        auto_enable(mode, generation);
    });
}
pub fn session_ended() {
    if let Ok(mut s) = STATE.lock() {
        s.sessions = s.sessions.saturating_sub(1);
        if s.sessions == 0 {
            VIEWER_OVERRIDE.store(false, Ordering::Relaxed);
            if let Err(e) = leave(&mut s) { log::warn!("Privacy restore failed: {e}"); }
        }
    }
}
pub fn shutdown() {
    if let Ok(mut s) = STATE.lock() {
        s.sessions = 0;
        VIEWER_OVERRIDE.store(false, Ordering::Relaxed);
        if let Err(e) = leave(&mut s) { log::warn!("Privacy restore failed: {e}"); }
    }
}
/// Undo a record left by a crash (host start, guard). Failure keeps the record for the next try.
pub fn recover() {
    if let Err(e) = record::ownership() { log::warn!("Privacy control unavailable: {e}"); return; }
    let Some(saved) = record::load() else { return };
    if let Ok(mut state) = STATE.lock() {
        state.active = Some(Active { mode: saved.mode, record: Some(saved) });
        if let Err(e) = leave(&mut state) { log::warn!("Privacy recovery failed: {e}"); }
    }
}
/// Local diagnostic: needs an existing portal session (registered by the caller).
pub fn probe(mode: Mode) -> Result<(), String> {
    recover();
    let result = {
        let mut state = STATE.lock().map_err(|_| "privacy state poisoned")?;
        state.sessions = 1;
        enter(&mut state, mode)
    };
    // The local diagnostic never changes what the next controller connection does.
    if result.is_ok() { std::thread::sleep(std::time::Duration::from_secs(5)); }
    let mut state = STATE.lock().map_err(|_| "privacy state poisoned")?;
    let restored = leave(&mut state);
    if restored.is_err() { log::warn!("Privacy probe restore failed; the next start retries"); }
    result.and(restored)
}
pub use protocol::screensaver_response;
/// The backend serving this desktop, for the probe's own requirements.
pub fn backend_name() -> Option<&'static str> { backend::detect().map(backend::Backend::name) }
pub fn guard_main() -> i32 { guard::main() }
pub fn cover_main(args: &[String]) -> i32 { cover::main(args) }

#[cfg(test)]
mod tests {
    #[test]
    fn privacy_waits_until_the_running_capture_shows_a_fresh_frame() {
        use super::capture_ready_for_privacy as ready;
        // Portal not up yet, or up but no frame delivered by this capture: keep waiting.
        assert!(!ready(false, 0));
        assert!(!ready(true, 0), "a session object alone (possibly stale) must not enable");
        // One fresh frame from the current capture is enough even if the desktop then stays
        // static and the counter never moves again.
        assert!(ready(true, 1));
    }
    #[test]
    fn parses_auto_privacy_modes() {
        use super::{parse_auto, Mode};
        assert_eq!(parse_auto("picture"), Some(Mode::Picture));
        assert_eq!(parse_auto("2"), Some(Mode::Picture));
        assert_eq!(parse_auto(" screen-off "), Some(Mode::ScreenOff));
        assert_eq!(parse_auto("3"), Some(Mode::ScreenOff));
        assert_eq!(parse_auto("0"), None);
        assert_eq!(parse_auto("off"), None);
        assert_eq!(parse_auto(""), None);
    }
    #[test]
    fn enabling_without_a_backend_is_refused_and_reports_off() {
        let bytes = [10, 2, 8, 42, 58, 4, 8, 1, 16, 3];
        let (response, accepted) = super::rpc_accept(&crate::protocol::decode_wire(&bytes).unwrap()).unwrap();
        assert_eq!(response, [10, 2, 8, 42, 26, 6, 8, 1, 16, 3, 24, 1]);
        assert!(accepted.is_none());
    }
}
