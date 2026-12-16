//! Hyprland/wlroots native backend. No XWayland fallback and no input logging.
#[path = "wayland_pacing.rs"]
pub(crate) mod pacing;
use std::sync::Arc;
#[cfg(all(target_os="linux", feature="wayland"))]
crate::engine_ffi! { crate::engine_plugin::Engine::Wayland;
    fn uu_wl_select_output(name: *const libc::c_char, width: u32, height: u32) -> i32;
    fn uu_wl_select_output_scaled(name: *const libc::c_char, width: u32, height: u32, scale: f64) -> i32;
    fn uu_wl_output_valid() -> i32;
    fn uu_wl_selected_output(name: *mut libc::c_char, len: usize) -> i32;
    fn uu_wl_init(out_w: *mut i32, out_h: *mut i32) -> i32;
    fn uu_wl_capture(buffer: *mut u8, length: usize) -> i32;
    fn uu_wl_capture_dmabuf_cancel() -> i32;
    fn uu_wl_capture_dmabuf(callback: unsafe extern "C" fn(*const crate::portal::DmaFrame, *mut libc::c_void) -> i32, context: *mut libc::c_void, damage: i32) -> i32;
    fn uu_wl_move(x: i32, y: i32, relative: i32) -> i32;
    fn uu_wl_button(button: i32, pressed: i32) -> i32;
    fn uu_wl_key(symbol: u64, pressed: i32) -> i32;
    fn uu_wl_wake() -> i32;
    fn uu_wl_gamma_available() -> i32;
    fn uu_wl_gamma_black() -> i32;
    fn uu_wl_gamma_restore() -> i32;
    fn uu_wl_release_all() -> i32;
    fn uu_wl_type_utf8(text: *const libc::c_char) -> i32;
    fn uu_wl_text_ready() -> i32;
}
/// How many characters one keymap upload can carry; 0 means this keymap has no spare keycode.
pub fn text_ready()->i32 {
    #[cfg(all(target_os="linux",feature="wayland"))]
    { return unsafe { uu_wl_text_ready() }; }
    #[cfg(not(all(target_os="linux",feature="wayland")))]
    -1
}
/// Mobile input-method text (#13/#46). Returns the number of characters typed, or a negative code
/// when this keymap has no spare keycode to carry them. Never logs the text.
pub fn type_utf8(text:&str)->i32 {
    #[cfg(all(target_os="linux",feature="wayland"))]
    {
        let Ok(c_text)=std::ffi::CString::new(text.replace('\0',"")) else { return -1 };
        return unsafe { uu_wl_type_utf8(c_text.as_ptr()) };
    }
    #[cfg(not(all(target_os="linux",feature="wayland")))]
    { let _=text; -1 }
}
pub fn release_all()->i32 {
    #[cfg(all(target_os="linux",feature="wayland"))]
    {return unsafe {uu_wl_release_all()};}
    #[cfg(not(all(target_os="linux",feature="wayland")))]
    -1
}
pub fn init() -> Result<(u32,u32),String> {
    let size=engine_init()?;
    if live_outputs() {
        match query_live() {
            Ok(outputs) => { refresh_live(outputs,||{},true); }
            Err(reason) if keep_active_output() => {
                log::warn!("Live Wayland monitor query failed ({reason}); keeping active output");
            }
            Err(reason) => return Err(reason.into()),
        }
        return source(selected()).map(|o|(o.width,o.height)).ok_or("No capturable Wayland output".into());
    }
    // The compositor registry and inventory need not enumerate outputs in the same order.
    static BINDING: std::sync::OnceLock<Result<(),String>>=std::sync::OnceLock::new();
    if !outputs().is_empty() {
        BINDING.get_or_init(||select(0)).as_ref().map_err(Clone::clone)?;
    }
    // The engine keeps the output it bound at start. A monitor that slept, was unplugged or was
    // replaced by a headless fallback leaves that geometry behind; a desktop opened afterwards
    // would start its encoder at the stale size and abort on the capture size check.
    let size=realign_geometry(size).unwrap_or(size);
    Ok(input_size(size))
}

/// One-shot compositor inventory, independent of the UU_WAYLAND_MULTISCREEN opt-in.
fn compositor_outputs()->Result<Vec<Output>,&'static str> {
    if std::env::var_os("NIRI_SOCKET").is_some_and(|v|!v.is_empty()) {return query_niri();}
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v|!v.is_empty()) {return query_hyprland();}
    Err("Wayland compositor monitor query unavailable")
}

/// Connector name the native engine captures right now; `None` when this build or an older
/// engine plugin cannot report it.
fn engine_output_name()->Option<String> {
    #[cfg(all(target_os="linux",feature="wayland"))]
    {
        let mut buffer=[0 as libc::c_char;128];
        if unsafe {uu_wl_selected_output(buffer.as_mut_ptr(),buffer.len())}!=0 {return None;}
        let name=unsafe {std::ffi::CStr::from_ptr(buffer.as_ptr())}.to_string_lossy().into_owned();
        return (!name.is_empty()).then_some(name);
    }
    #[cfg(not(all(target_os="linux",feature="wayland")))]
    None
}

/// Re-bind the native engine when the output it captures at start is gone or changed mode.
/// `UU_WAYLAND_MULTISCREEN` owns live switching and never reaches this; the one-shot query keeps
/// a plain host from starting the next encoder at a size the compositor no longer has.
fn realign_geometry(bound:(u32,u32))->Option<(u32,u32)> {
    let outputs=compositor_outputs().ok()?;
    let name=engine_output_name();
    let candidates=realign_candidates(bound,name.as_deref(),&outputs);
    log::debug!("Wayland capture geometry: engine={}x{} output={:?} compositor_outputs={} rebind={}",
        bound.0,bound.1,name,outputs.len(),candidates.first().map_or("-",|o|o.name.as_str()));
    let target=candidates.into_iter().find(|o|bind_wayland(o).is_ok())?;
    log::info!("Wayland output changed since start ({}x{} -> {}x{}); re-bound capture",bound.0,bound.1,target.width,target.height);
    Some((target.width,target.height))
}

/// Outputs worth binding, in order: the connector this engine already captures when it survives
/// with a new mode, otherwise every capturable output. Empty means "keep the current capture".
fn realign_candidates(bound:(u32,u32),bound_name:Option<&str>,outputs:&[Output])->Vec<Output> {
    if outputs.is_empty() {return Vec::new();}
    match bound_name {
        Some(name)=>match outputs.iter().find(|o|o.name==name) {
            Some(current) if (current.width,current.height)==bound=>Vec::new(),
            // Same connector, new mode: try it first, then any other capturable output.
            Some(current)=>std::iter::once(current.clone())
                .chain(outputs.iter().filter(|o|o.name!=name).cloned()).collect(),
            // The bound connector is gone (monitor sleep, unplug, headless fallback): use another.
            None=>outputs.to_vec(),
        },
        // Without a name (older engine) only a vanished geometry justifies a re-bind, so a
        // multi-monitor host that never opted into live switching keeps its output.
        None=>if geometry_missing(bound,outputs) {outputs.to_vec()} else {Vec::new()},
    }
}

fn geometry_missing(bound:(u32,u32),outputs:&[Output])->bool {
    !outputs.is_empty() && !outputs.iter().any(|o|(o.width,o.height)==bound)
}

fn engine_init() -> Result<(u32,u32),String> {
    #[cfg(all(target_os="linux", feature="wayland"))]
    {
        crate::engine_plugin::load(crate::engine_plugin::Engine::Wayland).map_err(|reason| format!("Wayland engine unavailable: {reason}"))?;
        let (mut w,mut h)=(0,0);
        let result=unsafe { uu_wl_init(&mut w,&mut h) };
        if result != 0 || w <= 0 || h <= 0 {
            return Err(format!("Wayland initialization failed ({result}); requires screencopy, virtual keyboard and virtual pointer. Check UU_WAYLAND_OUTPUT and session environment."));
        }
        return Ok((w as u32,h as u32));
    }
    #[cfg(not(all(target_os="linux", feature="wayland")))]
    Err("this build was compiled without the wayland feature; rebuild with --features wayland".into())
}
pub fn capture(buffer:&mut [u8]) -> Result<(),String> {
    #[cfg(all(target_os="linux", feature="wayland"))]
    { let result=unsafe { uu_wl_capture(buffer.as_mut_ptr(),buffer.len()) }; if result==0 { return Ok(()) } return Err(format!("Wayland capture failed ({result})")); }
    #[cfg(not(all(target_os="linux", feature="wayland")))]
    { let _=buffer; Err("Wayland capture unavailable".into()) }
}
pub fn wake()->Result<(),String> {
    #[cfg(all(target_os="linux", feature="wayland"))]
    { let result=unsafe { uu_wl_wake() }; if result==0 { return Ok(()); } return Err("Wayland output power control unavailable".into()); }
    #[cfg(not(all(target_os="linux", feature="wayland")))]
    Err("Wayland output power control unavailable".into())
}
/// Whether the connected compositor exposes wlr-gamma-control on this engine connection.
pub fn gamma_available() -> bool {
    #[cfg(all(target_os="linux", feature="wayland"))]
    { return unsafe { uu_wl_gamma_available() } == 1; }
    #[cfg(not(all(target_os="linux", feature="wayland")))]
    { false }
}
/// Zero every output's scanout gamma LUT, keeping the compositor rendering. The gamma controls
/// stay alive until `gamma_restore` or process exit (when the compositor resets the LUT).
pub fn gamma_black() -> Result<(),String> {
    #[cfg(all(target_os="linux", feature="wayland"))]
    {
        let result=unsafe { uu_wl_gamma_black() };
        if result==0 { return Ok(()); }
        return Err("Wayland gamma control failed (wlr-gamma-control unavailable or an output rejected the zero gamma table)".into());
    }
    #[cfg(not(all(target_os="linux", feature="wayland")))]
    Err("Wayland gamma control unavailable in this build".into())
}
/// Destroy the gamma controls, restoring the original output gamma tables.
pub fn gamma_restore() -> Result<(),String> {
    #[cfg(all(target_os="linux", feature="wayland"))]
    {
        let result=unsafe { uu_wl_gamma_restore() };
        if result==0 { return Ok(()); }
        return Err("Wayland gamma restore failed".into());
    }
    #[cfg(not(all(target_os="linux", feature="wayland")))]
    Err("Wayland gamma control unavailable in this build".into())
}
pub fn move_pointer(x:i32,y:i32,relative:bool)->i32 {
    #[cfg(all(target_os="linux", feature="wayland"))]
    { return unsafe { uu_wl_move(x,y,i32::from(relative)) }; }
    #[cfg(not(all(target_os="linux", feature="wayland")))]
    { let _=(x,y,relative); -1 }
}
pub fn button(button:i32,pressed:bool)->i32 {
    #[cfg(all(target_os="linux", feature="wayland"))]
    { return unsafe { uu_wl_button(button,i32::from(pressed)) }; }
    #[cfg(not(all(target_os="linux", feature="wayland")))]
    { let _=(button,pressed); -1 }
}
pub fn key(symbol:u64,pressed:bool)->i32 {
    #[cfg(all(target_os="linux", feature="wayland"))]
    { return unsafe { uu_wl_key(symbol,i32::from(pressed)) }; }
    #[cfg(not(all(target_os="linux", feature="wayland")))]
    { let _=(symbol,pressed); -1 }
}

/// A separate process owns capture; encoder cancellation closes its pipe.
/// Capture and the pipe write run on separate threads with two frame buffers, so a
/// slow encoder read no longer delays the next screencopy request.
pub fn capture_stdout() -> Result<(),String> {
    use std::io::{Read,Write};
    // The encoder provided a connector. If it disappeared, fail before emitting raw frames
    // instead of sending a different monitor's pixels into an encoder sized for this one.
    let explicit=std::env::var("UU_WAYLAND_DEMAND").as_deref()==Ok("1") && std::env::var_os("UU_WAYLAND_OUTPUT").is_some();
    let (w,h)=if explicit {engine_init()?} else {init()?};
    if let Ok(expected)=std::env::var("UU_WAYLAND_CAPTURE_SIZE") {
        if expected!=format!("{w}x{h}") {return Err("Wayland capture size changed before the encoder started".into());}
    }
    let size=(w as usize)*(h as usize)*4;
    let fps=capture_fps(std::env::var("UU_WAYLAND_FPS").ok().as_deref())?;
    let interval=std::time::Duration::from_nanos(1_000_000_000/u64::from(fps));
    // A larger pipe absorbs more of each frame per write; failure keeps the default.
    #[cfg(target_os="linux")]
    let _=unsafe { libc::fcntl(1, libc::F_SETPIPE_SZ, 1<<20) };
    let (full_tx,full_rx)=std::sync::mpsc::sync_channel::<Vec<u8>>(1);
    let (free_tx,free_rx)=std::sync::mpsc::sync_channel::<Vec<u8>>(2);
    for _ in 0..2 { free_tx.send(vec![0u8;size]).map_err(|_|"Capture buffers")?; }
    let writer=std::thread::Builder::new().name("uu-wl-write".into()).spawn(move || -> Result<(),String> {
        let mut stdout=std::io::stdout().lock();
        for frame in full_rx {
            stdout.write_all(&frame).map_err(|e|format!("Capture pipe: {e}"))?;
            stdout.flush().map_err(|e|format!("Capture pipe: {e}"))?;
            if free_tx.send(frame).is_err() { break; }
        }
        Ok(())
    }).map_err(|e|format!("Capture writer: {e}"))?;
    let demand=std::env::var("UU_WAYLAND_DEMAND").is_ok_and(|v|v=="1");
    let mut stdin=std::io::stdin().lock();
    let mut delivered=std::time::Instant::now();
    loop {
        if demand { stdin.read_exact(&mut [0]).map_err(|_|"Capture demand pipe closed")?; }
        // Time from buffer availability: a slow encoder read must not shorten the next interval.
        let Ok(mut frame)=free_rx.recv() else { break };
        let start=std::time::Instant::now();
        // The engine prefetches the next frame on delivery; after a backpressure stall that
        // prefetch is as old as the stall, so drop it and capture the current screen.
        if demand && start.duration_since(delivered)>interval*2 { capture(&mut frame)?; }
        capture(&mut frame)?;
        delivered=std::time::Instant::now();
        if full_tx.send(frame).is_err() { break; }
        if !demand {
            if let Some(left)=interval.checked_sub(start.elapsed()) { std::thread::sleep(left); }
        }
    }
    drop(full_tx);
    writer.join().map_err(|_|"Capture writer panicked")?
}

pub(crate) fn capture_fps(value:Option<&str>)->Result<u32,String> {
    match value {
        None=>Ok(crate::video::FPS as u32),
        Some(value)=>value.parse::<u32>().ok().filter(|fps|(5..=144).contains(fps))
            .ok_or_else(||"UU_WAYLAND_FPS must be between 5 and 144".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn capture_rate_accepts_viewer_range_and_rejects_invalid_values() {
        assert_eq!(super::capture_fps(None),Ok(60));
        for fps in [5,15,30,60,90,144] {assert_eq!(super::capture_fps(Some(&fps.to_string())),Ok(fps));}
        for value in ["0","4","145","-1","NaN",""] {assert!(super::capture_fps(Some(value)).is_err());}
    }
    #[test]
    fn realign_keeps_the_bound_output_and_follows_it_when_it_changes() {
        let output=|name:&str,w,h| super::Output {name:name.into(),width:w,height:h,..Default::default()};
        let fallback=output("FALLBACK",1920,1080);
        // The bound connector is still there at the same size: keep capturing it.
        assert!(super::realign_candidates((1920,1080),Some("FALLBACK"),&[fallback.clone()]).is_empty());
        // Same connector, new mode: re-bind that connector first, then other capturable outputs.
        let candidates=super::realign_candidates((3840,2160),Some("DP-1"),&[fallback.clone(),output("DP-1",2560,1440)]);
        assert_eq!(candidates.iter().map(|o|o.name.as_str()).collect::<Vec<_>>(),["DP-1","FALLBACK"]);
        // Bound connector gone after sleep/unplug: fall back to a capturable output.
        let candidates=super::realign_candidates((3840,2160),Some("DP-1"),&[fallback.clone()]);
        assert_eq!(candidates.iter().map(|o|o.name.as_str()).collect::<Vec<_>>(),["FALLBACK"]);
        // A headless fallback with the same size as the sleeping monitor still re-binds.
        let candidates=super::realign_candidates((1920,1080),Some("HDMI-A-1"),&[fallback.clone()]);
        assert_eq!(candidates.len(),1);
        // Engine without the name query: only a vanished geometry re-binds.
        assert!(super::realign_candidates((3840,2160),None,&[output("DP-1",3840,2160)]).is_empty());
        assert_eq!(super::realign_candidates((3840,2160),None,&[fallback]).len(),1);
        assert!(super::realign_candidates((3840,2160),None,&[]).is_empty());
    }
}

/// Use only in an isolated acceptance desktop; emits fixed test events, no logs.
pub fn input_probe()->Result<(),String> {
    let (w,h)=init()?;
    wake()?;
    if move_pointer((w/4) as i32,(h/4) as i32,false)!=0 { return Err("Pointer probe failed".into()); }
    std::thread::sleep(std::time::Duration::from_millis(50));
    if move_pointer((w/2) as i32,(h/2) as i32,false)!=0 { return Err("Pointer probe failed".into()); }
    std::thread::sleep(std::time::Duration::from_millis(100));
    if button(1,true)!=0 || button(1,false)!=0 { return Err("Button probe failed".into()); }
    std::thread::sleep(std::time::Duration::from_millis(100));
    if move_pointer(32,0,true)!=0 { return Err("Relative pointer probe failed".into()); }
    std::thread::sleep(std::time::Duration::from_millis(100));
    for symbol in b"uuwayland" {
        if key(u64::from(*symbol),true)!=0 || key(u64::from(*symbol),false)!=0 {
            return Err("Keyboard probe failed".into());
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(250));
    println!("Wayland test events sent; verify the native GTK acceptance report.");
    Ok(())
}

/// Local diagnostic for the mobile-text path: report the keymap's capacity for it, then type a
/// sample into the focused window. Only the built-in sample is echoed; UU_PROBE_TEXT stays private.
pub fn text_probe()->Result<(),String> {
    init()?;
    let ready=text_ready();
    if ready<=0 { return Err("this keymap has no spare keycode: mobile text input cannot be carried".into()); }
    const SAMPLE:&str="uu remote abc 你好世界";
    let (sample,builtin)=match std::env::var("UU_PROBE_TEXT") {
        Ok(value)=>(value,false), Err(_)=>(SAMPLE.to_owned(),true),
    };
    println!("Wayland text probe: spare keycodes={ready} characters={} bytes={}",sample.chars().count(),sample.len());
    if builtin { println!("Sample: {sample}"); }
    // UU_PROBE_SEQUENCE types each |-separated field as its own call - one text_input message each,
    // the way the phone's input method sends them - with UU_PROBE_STEP_MS between the calls. One
    // process means one virtual keyboard, exactly as the host has.
    let step=std::env::var("UU_PROBE_STEP_MS").ok().and_then(|v|v.parse::<u64>().ok()).unwrap_or(0);
    let sequence=std::env::var("UU_PROBE_SEQUENCE").unwrap_or_else(|_|sample.clone());
    let mut typed=0;
    for (index,message) in sequence.split('|').enumerate() {
        if index>0 && step>0 { std::thread::sleep(std::time::Duration::from_millis(step)); }
        let one=type_utf8(message);
        if one<0 { return Err(format!("Wayland text typing failed ({one})")); }
        typed+=one;
    }
    if typed<0 { return Err(format!("Wayland text typing failed ({typed})")); }
    std::thread::sleep(std::time::Duration::from_millis(100));
    println!("Typed {typed} of {} characters in {} calls; check that they match.",
        sequence.chars().filter(|character|*character!='|').count(),sequence.split('|').count());
    Ok(())
}

// Opt-in single-track monitor switching: Hyprland/niri outputs (UU_WAYLAND_MULTISCREEN) or X11
// RandR monitors (UU_X11_MULTISCREEN). The existing engines own capture/pointer binding; X11 crops
// the root to the selected monitor. No compositor layout or user credentials are modified.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub id:usize, pub name:String, pub width:u32, pub height:u32, pub fps:i32, pub x:i32, pub y:i32,
    scale:f64, transform:u8,
}
struct Inventory { outputs:Arc<[Output]>, x11:bool, portal:bool }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LiveCompositor { Hyprland, Niri }

#[derive(Default)]
struct LiveTopology {
    outputs: Arc<[Output]>,
    connectors: Vec<String>,
    revision: u64,
}

fn assign_connector_ids(connectors:&mut Vec<String>, outputs:&mut [Output]) {
    for output in outputs {
        output.id=connectors.iter().position(|name|name==&output.name).unwrap_or_else(|| {
            connectors.push(output.name.clone());
            connectors.len()-1
        });
    }
}

impl LiveTopology {
    fn assign_ids(&mut self, mut outputs:Vec<Output>)->Vec<Output> {
        assign_connector_ids(&mut self.connectors,&mut outputs);
        outputs
    }
    fn set_outputs(&mut self, outputs:Vec<Output>) {
        if *self.outputs!=outputs {
            self.outputs=outputs.into();
            self.revision+=1;
        }
    }
    fn clear_outputs(&mut self) {
        if !self.outputs.is_empty() {
            self.outputs=Arc::from([]);
            self.revision+=1;
        }
    }
}

fn selected_candidate(outputs:&[Output], id:usize)->Option<&Output> {
    outputs.iter().find(|o|o.id==id).or_else(||outputs.first())
}

fn live_topology()->&'static std::sync::RwLock<LiveTopology> {
    static TOPOLOGY: std::sync::OnceLock<std::sync::RwLock<LiveTopology>>=std::sync::OnceLock::new();
    TOPOLOGY.get_or_init(Default::default)
}

fn live_compositor()->Option<LiveCompositor> {
    static LIVE:std::sync::OnceLock<Option<LiveCompositor>>=std::sync::OnceLock::new();
    *LIVE.get_or_init(|| {
        if !cfg!(all(target_os="linux",feature="wayland"))
            || std::env::var("UU_WAYLAND_MULTISCREEN").as_deref()!=Ok("1")
            || crate::desktop_backend::detect().ok()!=Some(crate::desktop_backend::DesktopBackend::Wayland) {
            return None;
        }
        if std::env::var_os("NIRI_SOCKET").is_some_and(|v|!v.is_empty()) {Some(LiveCompositor::Niri)}
        else if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v|!v.is_empty()) {Some(LiveCompositor::Hyprland)}
        else {None}
    })
}

pub fn live_outputs()->bool { live_compositor().is_some() }

// Compositor read-only monitor query. Bounded timeouts keep an unresponsive compositor from
// stalling a connection or blocking an input lock. No output descriptions leave this call.
pub fn query_live()->Result<Vec<Output>,&'static str> {
    match live_compositor() {
        Some(LiveCompositor::Hyprland)=>query_hyprland(),
        Some(LiveCompositor::Niri)=>query_niri(),
        None=>Err("Live Wayland monitor query unavailable"),
    }
}

pub const WAYLAND_IPC_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(400);

#[cfg(unix)]
fn unix_socket_exchange(
    path:&std::path::Path,
    request:&[u8],
    stop_at_newline:bool,
    budget:std::time::Duration,
    err_connect:&'static str,
    err_write:&'static str,
    err_read:&'static str,
) -> Result<Vec<u8>,&'static str> {
    use std::os::unix::ffi::OsStrExt;
    struct Fd(libc::c_int);
    impl Drop for Fd { fn drop(&mut self) { unsafe { libc::close(self.0); } } }

    let deadline=std::time::Instant::now()+budget;
    let remaining_ms=|deadline:std::time::Instant| -> Option<libc::c_int> {
        let left=deadline.checked_duration_since(std::time::Instant::now())?;
        if left.is_zero() {return None;}
        Some((left.as_millis().max(1)).min(libc::c_int::MAX as u128) as libc::c_int)
    };
    let wait_fd=|fd:libc::c_int, events:libc::c_short, deadline:std::time::Instant| -> bool {
        loop {
            let Some(timeout)=remaining_ms(deadline) else {return false;};
            let mut pfd=libc::pollfd {fd, events, revents:0};
            let rc=unsafe {libc::poll(&mut pfd, 1, timeout)};
            if rc>0 {return true;}
            if rc==0 {return false;}
            if std::io::Error::last_os_error().kind()!=std::io::ErrorKind::Interrupted {return false;}
        }
    };

    let bytes=path.as_os_str().as_bytes();
    let mut addr:libc::sockaddr_un=unsafe {std::mem::zeroed()};
    addr.sun_family=libc::AF_UNIX as libc::sa_family_t;
    if bytes.is_empty() || bytes.contains(&0) || bytes.len()>=addr.sun_path.len() {return Err(err_connect);}
    for (dst,&src) in addr.sun_path.iter_mut().zip(bytes.iter()) { *dst=src as libc::c_char; }
    let offset=(&addr.sun_path as *const _ as usize)-(&addr as *const _ as usize);
    let addr_len=(offset+bytes.len()+1) as libc::socklen_t;

    #[cfg(target_os="linux")]
    let raw=unsafe {libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC, 0)};
    #[cfg(not(target_os="linux"))]
    let raw=unsafe {
        let fd=libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
        if fd>=0 {
            let flags=libc::fcntl(fd, libc::F_GETFL);
            if flags<0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK)<0
                || libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC)<0 {
                libc::close(fd); -1
            } else {fd}
        } else {-1}
    };
    if raw<0 {return Err(err_connect);}
    let fd=Fd(raw);

    // Non-blocking connect bounded by the shared deadline. On Linux AF_UNIX, a full
    // accept backlog returns EAGAIN immediately instead of EINPROGRESS.
    loop {
        if std::time::Instant::now()>=deadline {return Err(err_connect);}
        let rc=unsafe {libc::connect(fd.0, (&addr as *const libc::sockaddr_un).cast(), addr_len)};
        if rc==0 {break;}
        let errno=std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        if errno==libc::EINTR {continue;}
        if errno==libc::EINPROGRESS {
            if !wait_fd(fd.0, libc::POLLOUT, deadline) {return Err(err_connect);}
            let mut so_error:libc::c_int=0;
            let mut len=std::mem::size_of::<libc::c_int>() as libc::socklen_t;
            if unsafe {libc::getsockopt(fd.0, libc::SOL_SOCKET, libc::SO_ERROR, (&mut so_error as *mut libc::c_int).cast(), &mut len)}!=0 || so_error!=0 {
                return Err(err_connect);
            }
            break;
        }
        if errno==libc::EAGAIN || errno==libc::EWOULDBLOCK {
            let Some(left)=deadline.checked_duration_since(std::time::Instant::now()) else {return Err(err_connect);};
            if left.is_zero() {return Err(err_connect);}
            std::thread::sleep(left.min(std::time::Duration::from_millis(10)));
            continue;
        }
        return Err(err_connect);
    }

    let mut written=0;
    while written<request.len() {
        if std::time::Instant::now()>=deadline {return Err(err_write);}
        #[cfg(target_os="linux")]
        let rc=unsafe {libc::send(fd.0, request[written..].as_ptr().cast(), request.len()-written, libc::MSG_NOSIGNAL)};
        #[cfg(not(target_os="linux"))]
        let rc=unsafe {libc::write(fd.0, request[written..].as_ptr().cast(), request.len()-written)};
        if rc>0 {written+=rc as usize; continue;}
        if rc==0 {return Err(err_write);}
        let errno=std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        if errno==libc::EINTR {continue;}
        if errno==libc::EAGAIN || errno==libc::EWOULDBLOCK {
            if !wait_fd(fd.0, libc::POLLOUT, deadline) {return Err(err_write);}
            continue;
        }
        return Err(err_write);
    }

    const LIMIT:usize=512*1024;
    let mut out=Vec::new();
    let mut buf=[0u8;4096];
    while out.len()<LIMIT {
        if std::time::Instant::now()>=deadline {return Err(err_read);}
        let want=buf.len().min(LIMIT-out.len());
        let rc=unsafe {libc::read(fd.0, buf.as_mut_ptr().cast(), want)};
        if rc>0 {
            let chunk=&buf[..rc as usize];
            if stop_at_newline {
                if let Some(pos)=chunk.iter().position(|&b|b==b'\n') {
                    out.extend_from_slice(&chunk[..=pos]);
                    return Ok(out);
                }
            }
            out.extend_from_slice(chunk);
            continue;
        }
        if rc==0 {
            return if stop_at_newline {Err(err_read)} else {Ok(out)};
        }
        let errno=std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        if errno==libc::EINTR {continue;}
        if errno==libc::EAGAIN || errno==libc::EWOULDBLOCK {
            if !wait_fd(fd.0, libc::POLLIN, deadline) {return Err(err_read);}
            continue;
        }
        return Err(err_read);
    }
    if stop_at_newline {Err(err_read)} else {Ok(out)}
}

fn query_hyprland()->Result<Vec<Output>,&'static str> {
    #[cfg(target_os="linux")]
    {
        let runtime=std::env::var_os("XDG_RUNTIME_DIR").ok_or("Missing Hyprland runtime directory")?;
        let instance=std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").ok_or("Missing Hyprland instance")?;
        let path=std::path::PathBuf::from(runtime).join("hypr").join(instance).join(".socket.sock");
        let json=unix_socket_exchange(&path, b"j/monitors", false, WAYLAND_IPC_TIMEOUT,
            "Hyprland monitor socket unavailable", "Hyprland monitor query failed", "Hyprland monitor response unavailable")?;
        parse_outputs(&json,&std::env::var("UU_WAYLAND_OUTPUT").unwrap_or_default())
    }
    #[cfg(not(target_os="linux"))]
    Err("Hyprland monitor socket unavailable")
}

#[cfg(unix)]
fn query_niri_socket_with_timeout(path:&std::path::Path, preferred:&str, budget:std::time::Duration)->Result<Vec<Output>,&'static str> {
    // Niri keeps the IPC socket open for subsequent requests; read one newline-terminated reply.
    let line=unix_socket_exchange(path, b"\"Outputs\"\n", true, budget,
        "Niri monitor socket unavailable", "Niri monitor query failed", "Niri monitor response unavailable")?;
    parse_niri_ipc_response(&line,preferred,true)
}

#[cfg(unix)]
fn query_niri_socket(path:&std::path::Path, preferred:&str)->Result<Vec<Output>,&'static str> {
    query_niri_socket_with_timeout(path, preferred, WAYLAND_IPC_TIMEOUT)
}

fn query_niri()->Result<Vec<Output>,&'static str> {
    #[cfg(target_os="linux")]
    {
        let path=std::env::var_os("NIRI_SOCKET").filter(|v|!v.is_empty()).ok_or("Missing niri socket")?;
        query_niri_socket(std::path::Path::new(&path),&std::env::var("UU_WAYLAND_OUTPUT").unwrap_or_default())
    }
    #[cfg(not(target_os="linux"))]
    Err("Niri monitor socket unavailable")
}

pub enum LivePlan {
    Outputs { outputs:Vec<Output>, expected_revision:u64, expected_selection:(usize,u64) },
    KeepActive { expected_revision:u64, expected_selection:(usize,u64) },
}

#[derive(Debug, PartialEq, Eq)]
pub enum ActivateError {
    Stale,
    Failed(String),
}

fn live_snapshot()->(u64,(usize,u64)) {
    let state=SELECTION.lock().unwrap();
    let topology=live_topology().read().unwrap();
    (topology.revision,(state.id,state.generation))
}

/// Phase 1 (read-only): initializes/verifies the Wayland engine and queries live outputs once
/// without modifying global SELECTION, LIVE_TOPOLOGY, or any existing desktop lease.
pub fn prepare_live()->Result<LivePlan,String> {
    engine_init()?;
    let (expected_revision,expected_selection)=live_snapshot();
    match query_live() {
        Ok(outputs) if !outputs.is_empty()=>Ok(LivePlan::Outputs {outputs,expected_revision,expected_selection}),
        Ok(_)=>Err("No capturable Wayland output".into()),
        Err(reason) if output_valid_for(selected())=>{
            log::warn!("Live Wayland monitor query failed ({reason}); keeping active output");
            Ok(LivePlan::KeepActive {expected_revision,expected_selection})
        }
        Err(reason)=>Err(reason.into()),
    }
}

fn try_activate_topology(
    state:&mut Selection,
    topology:&mut LiveTopology,
    mut outputs:Vec<Output>,
    binding_valid:bool,
    expected_revision:u64,
    expected_selection:(usize,u64),
    mut bind:impl FnMut(&Output)->Result<(),String>,
)->Result<(u32,u32),ActivateError> {
    if topology.revision!=expected_revision || (state.id,state.generation)!=expected_selection {
        return Err(ActivateError::Stale);
    }
    let mut next_connectors=topology.connectors.clone();
    assign_connector_ids(&mut next_connectors,&mut outputs);
    let previous=topology.outputs.iter().find(|o|o.id==state.id);
    let candidate=selected_candidate(&outputs,state.id);
    // Reuse an already-valid unchanged binding so takeover neither forces redundant Wayland
    // roundtrips nor falls back to another monitor on a transient rebind error.
    if binding_valid && !state.unavailable && previous==candidate {
        if let Some(target)=candidate.cloned() {
            state.begin(target.id);
            topology.connectors=next_connectors;
            topology.set_outputs(outputs);
            log::info!("Wayland desktop source reused: screens={} source={}",topology.outputs.len(),state.id);
            return Ok((target.width,target.height));
        }
    }
    let target=candidate.into_iter().chain(outputs.iter().filter(|o|Some(*o)!=candidate))
        .find(|o|bind(o).is_ok())
        .cloned();
    let Some(target)=target else {
        // Leave state and topology untouched so an existing active desktop stays intact.
        return Err(ActivateError::Failed("No capturable Wayland output".into()));
    };
    state.begin(target.id);
    topology.connectors=next_connectors;
    topology.set_outputs(outputs);
    log::info!("Wayland desktop source updated: screens={} source={}",topology.outputs.len(),state.id);
    Ok((target.width,target.height))
}

/// Phase 2 (commit): run under `InputInjector::try_takeover_desktop`. Mutates global state only
/// when the snapshot is still fresh and binding succeeds; on failure leaves SELECTION,
/// LIVE_TOPOLOGY, and C state untouched.
pub fn activate_live(plan:LivePlan)->Result<(u32,u32),ActivateError> {
    match plan {
        LivePlan::Outputs {outputs,expected_revision,expected_selection}=>{
            let mut state=SELECTION.lock().unwrap();
            let mut topology=live_topology().write().unwrap();
            #[cfg(all(target_os="linux",feature="wayland"))]
            let binding_valid=unsafe {uu_wl_output_valid() > 0};
            #[cfg(not(all(target_os="linux",feature="wayland")))]
            let binding_valid=false;
            try_activate_topology(&mut state,&mut topology,outputs,binding_valid,expected_revision,expected_selection,bind_wayland)
        }
        LivePlan::KeepActive {expected_revision,expected_selection}=>{
            let mut state=SELECTION.lock().unwrap();
            let topology=live_topology().read().unwrap();
            if topology.revision!=expected_revision || (state.id,state.generation)!=expected_selection {
                return Err(ActivateError::Stale);
            }
            if state.unavailable {return Err(ActivateError::Failed("No capturable Wayland output".into()));}
            let Some(output)=topology.outputs.iter().find(|o|o.id==state.id) else {
                return Err(ActivateError::Failed("No capturable Wayland output".into()));
            };
            #[cfg(all(target_os="linux",feature="wayland"))]
            let valid=unsafe {uu_wl_output_valid() > 0};
            #[cfg(not(all(target_os="linux",feature="wayland")))]
            let valid=false;
            if !valid {return Err(ActivateError::Failed("No capturable Wayland output".into()));}
            let (id,size)=(state.id,(output.width,output.height));
            state.begin(id);
            Ok(size)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopologyChange { Unchanged, Screens, Source { reset_resolution:bool } }

pub(crate) const WAYLAND_MONITOR_POLL: std::time::Duration = std::time::Duration::from_millis(500);
const WAYLAND_CAPTURE_RETRY_BACKOFF: std::time::Duration = std::time::Duration::from_secs(2);

static OUTPUTS: std::sync::OnceLock<Inventory> = std::sync::OnceLock::new();
type SettingsSender = tokio::sync::watch::Sender<crate::capture_setting::VideoSettings>;
#[derive(Default)]
struct Selection {
    id:usize, generation:u64, presented:Option<u64>, failed:bool, failed_at:Option<std::time::Instant>,
    manual_switch:bool, unavailable:bool,
    portal_settings:Option<std::sync::Weak<SettingsSender>>
}
impl Selection {
    fn begin(&mut self,id:usize) {
        self.id=id; self.generation+=1; self.presented=None; self.failed=false;
        self.failed_at=None; self.manual_switch=false; self.unavailable=false;
    }
    fn suspend(&mut self) {
        self.begin(self.id);
        self.unavailable=true;
    }
    fn sent(&mut self,id:usize,generation:u64) {
        if !self.unavailable && (self.id,self.generation)==(id,generation) {
            self.presented=Some(generation); self.failed=false; self.failed_at=None;
        }
    }
    fn mark_failed(&mut self,id:usize,generation:u64,live:bool,now:std::time::Instant) {
        if (self.id,self.generation)==(id,generation) {
            self.failed=true;
            self.failed_at.get_or_insert(now);
            if live {self.presented=None;}
        }
    }
    fn should_retry_failed(&self,now:std::time::Instant,backoff:std::time::Duration)->bool {
        self.failed && !self.manual_switch
            && self.failed_at.is_some_and(|at|now.saturating_duration_since(at)>=backoff)
    }
    fn ready(&self)->bool {self.presented==Some(self.generation)}
    fn sync_portal(&mut self,id:usize) {
        if self.id != id {
            self.begin(id);
            self.publish_portal();
        }
    }
    fn publish_portal(&self) {
        if let Some(settings)=self.portal_settings.as_ref().and_then(std::sync::Weak::upgrade) {
            settings.send_if_modified(|s| {
                if (s.source_id,s.source_generation)==(self.id,self.generation) {return false;}
                s.source_id=self.id;s.source_generation=self.generation;s.output=None;
                true
            });
        }
    }
}
static SELECTION:std::sync::Mutex<Selection>=std::sync::Mutex::new(Selection {
    id:0,generation:0,presented:None,failed:false,failed_at:None,manual_switch:false,unavailable:false,portal_settings:None
});
fn inventory() -> &'static Inventory {
    OUTPUTS.get_or_init(|| {
        let backend=crate::desktop_backend::detect().ok();
        if backend==Some(crate::desktop_backend::DesktopBackend::X11) && !crate::desktop_backend::headless()
            && std::env::var("UU_X11_MULTISCREEN").ok().as_deref()==Some("1") {
            let outputs=x11_outputs();
            return Inventory {x11:!outputs.is_empty(),outputs:outputs.into(),portal:false};
        }
        if backend==Some(crate::desktop_backend::DesktopBackend::Portal) && !crate::desktop_backend::headless() {
            let outputs=portal_outputs();
            return Inventory {portal:!outputs.is_empty(),outputs:outputs.into(),x11:false};
        }
        if live_outputs() || !cfg!(all(target_os="linux",feature="wayland"))
            || std::env::var("UU_WAYLAND_MULTISCREEN").ok().as_deref()!=Some("1")
            || backend!=Some(crate::desktop_backend::DesktopBackend::Wayland) {return Inventory {outputs:Arc::from([]),x11:false,portal:false};}
        let output=std::process::Command::new("hyprctl").args(["monitors","-j"]).output();
        let result=output.map_err(|_|"monitor command unavailable").and_then(|output| {
            if !output.status.success() {return Err("monitor command failed");}
            let preferred=std::env::var("UU_WAYLAND_OUTPUT").unwrap_or_default();
            parse_wayland_outputs(&output.stdout,&preferred,false)
        });
        let outputs=match result {Ok(outputs)=>outputs,Err(reason)=>{log::warn!("Wayland multi-screen disabled: {}",reason);Vec::new()}};
        Inventory {outputs:outputs.into(),x11:false,portal:false}
    })
}
pub fn outputs() -> Arc<[Output]> {
    if live_outputs() {return live_topology().read().unwrap().outputs.clone();}
    inventory().outputs.clone()
}
/// GNOME portal grants one monitor per consent (multi-select is refused), so each monitor
/// gets its own saved consent and a switch opens that monitor's session. Read once.
fn portal_outputs()->Vec<Output> {
    let monitors=crate::portal::monitors();
    if monitors.len()<2 {return Vec::new();}
    let fps=crate::video::display_fps() as i32;
    let mut outputs:Vec<Output>=monitors.iter().map(|m|Output {name:m.connector.clone(),width:m.width,height:m.height,fps,x:m.x,y:m.y,..Default::default()}).collect();
    // Screen 0 is the one opened first: the monitor whose consent is already saved, else the primary.
    // Shadowed monitors (whose identity is shared with an earlier monitor) cannot be restored via tokens,
    // so they are never preferred as Screen 0.
    let dir=crate::portal::permissions_directory();
    let shadowed=|name:&str|crate::portal::lead_connector(&monitors, name).is_some();
    let granted=|name:&str|!shadowed(name) && dir.as_deref().is_some_and(|d|crate::portal::permission_exists(d,&crate::portal::monitor_key(name)));
    let primary=monitors.iter().find(|m|m.primary).map(|m|m.connector.clone()).unwrap_or_default();
    outputs.sort_by_key(|o|(!granted(&o.name),shadowed(&o.name),o.name!=primary,o.x,o.y));
    outputs.truncate(16);
    number_outputs(&mut outputs);
    log::info!("Portal multi-screen: {} monitors",outputs.len());
    outputs
}
/// Connector of the selected screen when the portal advertises several monitors.
pub fn portal_monitor()->Option<String> {
    if !inventory().portal {return None;}
    source(selected()).map(|o|o.name.clone())
}
/// Monitor at a portal stream's logical position (Mutter logical layout).
pub fn portal_monitor_at(x:i32,y:i32)->Option<String> {
    if !inventory().portal {return None;}
    outputs().iter().find(|o|(o.x,o.y)==(x,y)).map(|o|o.name.clone())
}
/// X11 monitors are advertised: the stream captures the selected monitor's region of the root.
pub fn x11_multiscreen()->bool {inventory().x11}
/// Read once, like the Hyprland inventory: a changed monitor layout needs a host restart.
fn x11_outputs()->Vec<Output> {
    let mut command=std::process::Command::new("xrandr");
    if let Some(display)=crate::capture::x11_display().or_else(||std::env::var("DISPLAY").ok()).filter(|d|!d.is_empty()) {
        command.arg("--display").arg(display);
    }
    let result=command.arg("--listmonitors").output().map_err(|_|"xrandr unavailable").and_then(|output| {
        if !output.status.success() {return Err("xrandr failed");}
        parse_x11_monitors(&String::from_utf8_lossy(&output.stdout),&std::env::var("UU_X11_OUTPUT").unwrap_or_default(),crate::video::display_fps() as i32)
    });
    match result {
        Ok(outputs) if outputs.len()>=2=>{log::info!("X11 multi-screen: {} monitors",outputs.len());outputs},
        Ok(_)=>{log::warn!("X11 multi-screen disabled: fewer than two monitors");Vec::new()},
        Err(reason)=>{log::warn!("X11 multi-screen disabled: {}",reason);Vec::new()},
    }
}
/// `xrandr --listmonitors`: ` 0: +*HDMI-0 1920/527x1080/296+1920+0  HDMI-0` (`*` = primary).
/// The preferred monitor (UU_X11_OUTPUT, else the primary) is id 0; the rest go left to right.
fn parse_x11_monitors(text:&str,preferred:&str,fps:i32)->Result<Vec<Output>,&'static str> {
    fn geometry(text:&str)->Option<(u32,u32,i32,i32)> {
        let (width,rest)=text.split_once('x')?;
        let split=rest.find('+')?;
        let (height,offsets)=rest.split_at(split);
        let mut offsets=offsets[1..].split('+');
        let size=|v:&str|v.split('/').next()?.parse::<u32>().ok();
        let (x,y)=(offsets.next()?.parse::<i32>().ok()?,offsets.next()?.parse::<i32>().ok()?);
        if offsets.next().is_some() || x<0 || y<0 {return None;}
        Some((size(width)?,size(height)?,x,y))
    }
    let mut seen=std::collections::HashSet::new();
    let mut primary=String::new();
    let mut outputs=Vec::new();
    for line in text.lines().skip(1) {
        let mut fields=line.split_whitespace();
        let (Some(_),Some(tag),Some(rect))=(fields.next(),fields.next(),fields.next()) else {continue};
        let name=tag.trim_start_matches(['+','*']);
        let Some((width,height,x,y))=geometry(rect) else {continue};
        if name.is_empty() || name.len()>127 || !seen.insert(name.to_owned())
            || width<2 || height<2 || width>16384 || height>16384 || u64::from(width)*u64::from(height)*4>256*1024*1024 {continue;}
        if tag.contains('*') {primary=name.to_owned();}
        outputs.push(Output {name:name.into(),width,height,fps,x,y,..Default::default()});
    }
    let first=if preferred.is_empty() {primary} else {preferred.to_owned()};
    outputs.sort_by_key(|m| (m.name!=first,m.x,m.y));
    outputs.truncate(16);
    if outputs.is_empty() || (!preferred.is_empty() && outputs[0].name!=preferred) {return Err("No capturable preferred output");}
    number_outputs(&mut outputs);
    Ok(outputs)
}
fn parse_niri_ipc_response(json:&[u8],preferred:&str,live:bool)->Result<Vec<Output>,&'static str> {
    let reply=serde_json::from_slice::<serde_json::Value>(json).map_err(|_|"Invalid niri response")?;
    let outputs=reply.get("Ok")
        .and_then(|ok|ok.get("Outputs"))
        .and_then(|outputs|outputs.as_object())
        .ok_or("Niri monitor query rejected")?;
    parse_niri_outputs_map(outputs,preferred,live)
}
#[cfg(test)]
fn parse_niri_outputs(json:&[u8],preferred:&str,live:bool)->Result<Vec<Output>,&'static str> {
    let inventory=serde_json::from_slice::<serde_json::Map<String,serde_json::Value>>(json).map_err(|_|"Invalid niri inventory")?;
    parse_niri_outputs_map(&inventory,preferred,live)
}
fn parse_niri_outputs_map(inventory:&serde_json::Map<String,serde_json::Value>,preferred:&str,live:bool)->Result<Vec<Output>,&'static str> {
    let mut seen=std::collections::HashSet::new();
    let mut outputs:Vec<Output>=inventory.values().filter_map(|m| {
        let logical=m["logical"].as_object()?;
        let mode=m["modes"].as_array()?.get(usize::try_from(m["current_mode"].as_u64()?).ok()?)?;
        let transform=match logical.get("transform")?.as_str()? {
            "Normal"=>0, "90"=>1, "180"=>2, "270"=>3, _=>return None,
        };
        let name=m["name"].as_str()?;
        let width=u32::try_from(mode["width"].as_u64()?).ok()?;
        let height=u32::try_from(mode["height"].as_u64()?).ok()?;
        if name.is_empty() || name.len()>127 || name.contains('\0')
            || width<2 || height<2 || width>16384 || height>16384 || u64::from(width)*u64::from(height)*4>256*1024*1024 {return None;}
        let (width,height)=if transform&1!=0 {(height,width)} else {(width,height)};
        let scale=logical.get("scale").and_then(|v|v.as_f64()).unwrap_or(1.0);
        if !(0.25..=16.0).contains(&scale) || !seen.insert(name.to_owned()) {return None;}
        let x=logical.get("x").and_then(|v|v.as_i64()).and_then(|v|i32::try_from(v).ok()).unwrap_or_default();
        let y=logical.get("y").and_then(|v|v.as_i64()).and_then(|v|i32::try_from(v).ok()).unwrap_or_default();
        let refresh=mode["refresh_rate"].as_f64()? / 1000.0;
        if !refresh.is_finite() {return None;}
        Some(Output {name:name.into(),width,height,fps:refresh.round().clamp(1.0,240.0) as i32,x,y,scale,transform,..Default::default()})
    }).collect();
    outputs.sort_by(|a,b|(a.name!=preferred,&a.name).cmp(&(b.name!=preferred,&b.name)));
    outputs.truncate(16);
    if !live && (outputs.is_empty() || (!preferred.is_empty() && outputs[0].name!=preferred)) {return Err("No capturable preferred output");}
    number_outputs(&mut outputs);
    Ok(outputs)
}
fn number_outputs(outputs:&mut [Output]) {
    for (id, output) in outputs.iter_mut().enumerate() {output.id=id;}
}
fn parse_outputs(json:&[u8],preferred:&str)->Result<Vec<Output>,&'static str> {
    parse_wayland_outputs(json,preferred,true)
}
fn parse_wayland_outputs(json:&[u8],preferred:&str,hyprland:bool)->Result<Vec<Output>,&'static str> {
    let monitors=serde_json::from_slice::<Vec<serde_json::Value>>(json).map_err(|_|"Invalid monitor inventory")?;
    let mut seen=std::collections::HashSet::new();
    let mut outputs:Vec<Output>=monitors.into_iter().filter_map(|m| {
        if m["disabled"].as_bool()==Some(true) || m["mirrorOf"].as_str().is_some_and(|name|!name.is_empty() && name!="none") {return None;}
        let transform=u8::try_from(m["transform"].as_u64()?).ok()?;
        let name=m["name"].as_str()?;
        let width=u32::try_from(m["width"].as_u64()?).ok()?;
        let height=u32::try_from(m["height"].as_u64()?).ok()?;
        if name.is_empty() || name.len()>127 || name.contains('\0')
            || width<2 || height<2 || width>16384 || height>16384 || u64::from(width)*u64::from(height)*4>256*1024*1024 {return None;}
        let (width,height)=match transform {
            0=>(width,height),
            1|3 if hyprland && width!=height=>(height,width),
            _=>return None,
        };
        let scale=m["scale"].as_f64().unwrap_or(1.0);
        if !(0.25..=16.0).contains(&scale) || !seen.insert(name.to_owned()) {return None;}
        let x=m["x"].as_i64().and_then(|v|i32::try_from(v).ok()).unwrap_or_default();
        let y=m["y"].as_i64().and_then(|v|i32::try_from(v).ok()).unwrap_or_default();
        Some(Output {name:name.into(),width,height,fps:m["refreshRate"].as_f64()?.round().clamp(1.0,240.0) as i32,
            x,y,scale,transform,..Default::default()})
    }).collect();
    outputs.sort_by(|a,b|(a.name!=preferred,&a.name).cmp(&(b.name!=preferred,&b.name)));
    outputs.truncate(16);
    if !hyprland && (outputs.is_empty() || (!preferred.is_empty() && outputs[0].name!=preferred)) {return Err("No capturable preferred output");}
    number_outputs(&mut outputs);
    Ok(outputs)
}
fn refresh_topology_at(
    state:&mut Selection,
    topology:&mut LiveTopology,
    outputs:Vec<Output>,
    binding_valid:bool,
    release_input:impl FnOnce(),
    mut bind:impl FnMut(&Output)->Result<(),String>,
    force:bool,
    now:std::time::Instant,
)->TopologyChange {
    let outputs=topology.assign_ids(outputs);
    let previous=topology.outputs.iter().find(|o|o.id==state.id);
    let candidate=selected_candidate(&outputs,state.id);
    let topology_changed=force || previous!=candidate || !binding_valid || state.unavailable;
    if !topology_changed {
        if state.should_retry_failed(now,WAYLAND_CAPTURE_RETRY_BACKOFF) {
            // Capture/encoder failure on an unchanged valid monitor retries the same source
            // without switching to another output.
            release_input();
            let id=state.id;
            state.begin(id);
            topology.set_outputs(outputs);
            log::info!("Wayland desktop capture retry: screens={} source={}",topology.outputs.len(),state.id);
            return TopologyChange::Source {reset_resolution:false};
        }
        if *topology.outputs==outputs {return TopologyChange::Unchanged;}
        topology.set_outputs(outputs);
        log::info!("Wayland monitor list updated: screens={}",topology.outputs.len());
        return TopologyChange::Screens;
    }
    if state.unavailable && candidate.is_none() {return TopologyChange::Unchanged;}
    release_input();
    let target=candidate.into_iter().chain(outputs.iter().filter(|o|Some(*o)!=candidate))
        .find(|o|bind(o).is_ok());
    let frame_size=|o:&Output|(o.id,o.width,o.height);
    let reset_resolution=previous.map(frame_size)!=target.map(frame_size);
    if let Some(target)=target {
        state.begin(target.id);
        topology.set_outputs(outputs);
        log::info!("Wayland desktop source updated: screens={} source={}",topology.outputs.len(),state.id);
    } else {
        if state.unavailable {return TopologyChange::Unchanged;}
        state.suspend();
        topology.clear_outputs();
        log::info!("Wayland desktop paused: no capturable monitor");
    }
    TopologyChange::Source {reset_resolution}
}
fn recover_or_suspend_without_query_at(
    state:&mut Selection,
    topology:&mut LiveTopology,
    binding_valid:bool,
    release_input:impl FnOnce(),
    now:std::time::Instant,
)->TopologyChange {
    if state.unavailable {return TopologyChange::Unchanged;}
    if !binding_valid {
        release_input();
        state.suspend();
        topology.clear_outputs();
        log::info!("Wayland desktop paused: active monitor lost while compositor query unavailable");
        return TopologyChange::Source {reset_resolution:true};
    }
    if state.should_retry_failed(now,WAYLAND_CAPTURE_RETRY_BACKOFF) && topology.outputs.iter().any(|o|o.id==state.id) {
        release_input();
        let id=state.id;
        state.begin(id);
        log::info!("Wayland desktop capture retry on cached output: source={}",state.id);
        return TopologyChange::Source {reset_resolution:false};
    }
    TopologyChange::Unchanged
}
pub fn refresh_live(outputs:Vec<Output>,release_input:impl FnOnce(),force:bool)->TopologyChange {
    // The caller holds the desktop input owner's lock during a live transition.
    let mut state=SELECTION.lock().unwrap();
    let mut topology=live_topology().write().unwrap();
    #[cfg(all(target_os="linux",feature="wayland"))]
    let binding_valid=unsafe {uu_wl_output_valid() > 0};
    #[cfg(not(all(target_os="linux",feature="wayland")))]
    let binding_valid=false;
    refresh_topology_at(&mut state,&mut topology,outputs,binding_valid,release_input,bind_wayland,force,std::time::Instant::now())
}
/// Called when a live compositor IPC query fails: immediately release held input and suspend if
/// the native output binding is gone; if the binding is still valid and capture failed, retry on
/// the cached output after the failure backoff.
pub fn recover_or_invalidate_live(release_input:impl FnOnce())->TopologyChange {
    let mut state=SELECTION.lock().unwrap();
    let mut topology=live_topology().write().unwrap();
    #[cfg(all(target_os="linux",feature="wayland"))]
    let binding_valid=unsafe {uu_wl_output_valid() > 0};
    #[cfg(not(all(target_os="linux",feature="wayland")))]
    let binding_valid=false;
    recover_or_suspend_without_query_at(&mut state,&mut topology,binding_valid,release_input,std::time::Instant::now())
}
pub fn output_valid_for(id:usize)->bool {
    if !live_outputs() || selected()!=id || source(id).is_none() {return false;}
    #[cfg(all(target_os="linux",feature="wayland"))]
    { unsafe {uu_wl_output_valid() > 0} }
    #[cfg(not(all(target_os="linux",feature="wayland")))]
    { false }
}
fn keep_active_output()->bool {
    let mut state=SELECTION.lock().unwrap();
    if state.unavailable || source(state.id).is_none() {return false;}
    #[cfg(all(target_os="linux",feature="wayland"))]
    let valid=unsafe {uu_wl_output_valid() > 0};
    #[cfg(not(all(target_os="linux",feature="wayland")))]
    let valid=false;
    if !valid {return false;}
    let id=state.id;
    state.begin(id);
    true
}
pub fn selection()->(usize,u64) {let s=SELECTION.lock().unwrap();(s.id,s.generation)}
pub fn selected()->usize {selection().0}
#[cfg(any(test, feature="inproc-av"))]
pub(crate) fn check_live_capture_source(expected:Option<(usize,u64)>, current:(usize,u64))->Result<(),String> {
    if expected.is_some_and(|exp|exp!=current) {
        return Err("Wayland capture source changed".into());
    }
    Ok(())
}
#[cfg(feature="inproc-av")]
pub fn ensure_live_capture_source(expected:Option<(usize,u64)>)->Result<(),String> {
    check_live_capture_source(expected, selection())
}
pub fn advertised_sources()->(Arc<[Output]>,usize) {
    if live_outputs() {
        let state=SELECTION.lock().unwrap();
        return (outputs(),state.id);
    }
    (outputs(),selected())
}
pub fn source(id:usize)->Option<Output> {outputs().iter().find(|o|o.id==id).cloned()}
pub fn input_size(fallback:(u32,u32))->(u32,u32) {source_size(selected(),fallback)}
/// Region the encoder captures for this display: the Wayland output, or the selected X11 monitor.
pub fn capture_source(display:&str,portal:bool,id:usize)->Option<Output> {
    if display.starts_with("wayland:") || (!portal && !display.starts_with("kms:") && x11_multiscreen()) {source(id)} else {None}
}
/// Offset of the selected X11 monitor in the root: absolute input is relative to that monitor.
pub fn x11_placement()->Option<(i32,i32)> {
    if !x11_multiscreen() {return None;}
    source(selected()).map(|s|(s.x,s.y))
}
/// Pixel size of one advertised output. Unknown ids keep `fallback` (connection size).
pub fn source_size(id:usize,fallback:(u32,u32))->(u32,u32) {
    #[cfg(test)]
    if let Some(outputs)=*test_outputs().lock().unwrap_or_else(|e|e.into_inner()) {
        return outputs.get(id).map_or(fallback,|s|(s.width,s.height));
    }
    outputs().iter().find(|o|o.id==id).map_or(fallback,|s|(s.width,s.height))
}
#[cfg(test)]
fn test_outputs()->&'static std::sync::Mutex<Option<&'static [Output]>> {
    static SLOT:std::sync::OnceLock<std::sync::Mutex<Option<&'static [Output]>>>=std::sync::OnceLock::new();
    SLOT.get_or_init(||std::sync::Mutex::new(None))
}
/// Native size written into CaptureSettingSync. Wayland uses the output the encoder is reading
/// (`source_id`), which can differ from the size captured when the connection opened; so does an
/// X11 monitor with UU_X11_MULTISCREEN. Otherwise X11, portal and KMS keep the connection size
/// (X11 mode changes go through `x11_resized`).
pub fn sync_native(display:&str,source_id:usize,connection:(u32,u32))->(u32,u32) {
    if display.starts_with("wayland:") || (!display.starts_with("kms:") && x11_multiscreen()) {source_size(source_id,connection)} else {connection}
}
pub fn input_ready()->bool {(!live_outputs() && outputs().is_empty()) || SELECTION.lock().unwrap().ready()}
pub fn switch_failed()->bool {SELECTION.lock().unwrap().failed}
pub fn presented(id:usize,generation:u64) {SELECTION.lock().unwrap().sent(id,generation);}
pub fn failed(id:usize,generation:u64) {
    SELECTION.lock().unwrap().mark_failed(id,generation,live_outputs(),std::time::Instant::now());
}
/// Suppresses automatic failed-capture retries while a viewer-initiated switch waits for its
/// first frame or executes rollback, preventing generation races with `switch_screen`.
pub struct ManualSwitchGuard((usize,u64));
impl Drop for ManualSwitchGuard {
    fn drop(&mut self) {
        let mut state=SELECTION.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if (state.id,state.generation)==self.0 {state.manual_switch=false;}
    }
}
pub fn hold_manual_switch(target:(usize,u64))->ManualSwitchGuard {
    let mut state=SELECTION.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if (state.id,state.generation)==target {state.manual_switch=true;}
    ManualSwitchGuard(target)
}
pub fn bind_portal_settings(settings:&std::sync::Arc<SettingsSender>) {
    let mut state=SELECTION.lock().unwrap();
    state.portal_settings=Some(std::sync::Arc::downgrade(settings));
    state.publish_portal();
}

pub fn sync_portal_monitor(connector: &str) {
    if !inventory().portal { return; }
    if let Some(output) = outputs().iter().find(|o| o.name == connector) {
        SELECTION.lock().unwrap().sync_portal(output.id);
    }
}

/// Portal consent may block; only installation and publication run under the owner lock.
pub fn select_for(id:usize, expected:(usize,u64), owner:&crate::input::DesktopInputSession,
    publish:impl FnOnce()) -> Result<(),String> {
    let output=source(id).ok_or("Unknown screen")?;
    if inventory().portal {
        return crate::portal::switch_active(&output.name, owner, expected, publish);
    }
    let mut result=Err(crate::i18n::s("切屏时桌面来源已变更", "Desktop source changed during the switch").into());
    owner.with_current(|| {
        if selection()!=expected {return;}
        owner.release_input();
        result=select(id);
        if result.is_ok() {publish();}
    });
    result
}

pub fn select(id:usize)->Result<(),String> {
    let output=source(id).ok_or("Unknown screen")?;
    if x11_multiscreen() {
        SELECTION.lock().unwrap().begin(id);
        log::info!("X11 screen selected: id={} source={}x{}+{}+{}",id,output.width,output.height,output.x,output.y);
        return Ok(());
    }
    let mut state=SELECTION.lock().unwrap();
    bind_wayland(&output)?;
    state.begin(id);
    log::info!("Wayland screen selected: id={} source={}x{}",id,output.width,output.height);
    Ok(())
}

fn bind_wayland(output:&Output)->Result<(),String> {
    #[cfg(all(target_os="linux",feature="wayland"))]
    {
        let name=std::ffi::CString::new(output.name.as_str()).map_err(|_|"Invalid output name")?;
        let status=unsafe {
            if live_outputs() {uu_wl_select_output_scaled(name.as_ptr(),output.width,output.height,output.scale)}
            else {uu_wl_select_output(name.as_ptr(),output.width,output.height)}
        };
        if status==0 {Ok(())} else {Err("Wayland output switch failed".into())}
    }
    #[cfg(not(all(target_os="linux",feature="wayland")))]
    {let _=output;Err("Wayland output switching unavailable".into())}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestedOutput {
    /// CaptureSettingRequest omitted field 4 (proto3 default 0, or legacy settings-only request).
    Omitted,
    /// Explicit screen id from CaptureSettingRequest field 4 >= 0 or SimpleAction 8 {"screen_id": id}.
    Explicit(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RejectReason {
    NoCapturableOutput,
    UnknownScreen,
}
impl RejectReason {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::NoCapturableOutput => crate::i18n::s("当前没有可采集的 Wayland 显示器", "No capturable Wayland output"),
            Self::UnknownScreen => crate::i18n::s("未知显示器", "Unknown screen"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutputTargetDecision {
    KeepCurrent,
    Switch(usize),
    Reject(RejectReason),
}

pub(crate) fn resolve_output_target(
    live:bool,
    has_outputs:bool,
    display_dependent:bool,
    current_id:usize,
    requested:Option<RequestedOutput>,
    connected:impl FnOnce(usize)->bool,
) -> OutputTargetDecision {
    if !has_outputs {
        return if live && (display_dependent || requested.is_some()) {
            OutputTargetDecision::Reject(RejectReason::NoCapturableOutput)
        } else {
            OutputTargetDecision::KeepCurrent
        };
    }
    let Some(target)=requested else {return OutputTargetDecision::KeepCurrent;};
    let id=match target {
        RequestedOutput::Omitted => 0,
        RequestedOutput::Explicit(id) => id,
    };
    if connected(id) {
        if id!=current_id {OutputTargetDecision::Switch(id)} else {OutputTargetDecision::KeepCurrent}
    } else if live && target==RequestedOutput::Omitted {
        // A legacy settings request may omit screen_id (protobuf's default is zero).
        // While connector 0 is disconnected, keep applying those requests to the live source.
        OutputTargetDecision::KeepCurrent
    } else {
        OutputTargetDecision::Reject(RejectReason::UnknownScreen)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LiveApplyRejection {
    NoCapturableOutput,
    SourceChanged,
}
impl LiveApplyRejection {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::NoCapturableOutput => RejectReason::NoCapturableOutput.message(),
            Self::SourceChanged => crate::i18n::s("切屏时桌面来源已变更", "Desktop source changed during the switch"),
        }
    }
}

/// Re-validates the active live monitor inside the desktop owner lock right before applying a
/// display-dependent capture-setting RPC, preventing concurrent hotplug from retargeting it.
pub(crate) fn validate_live_apply(
    live:bool,
    display_dependent:bool,
    expected:(usize,u64),
    current:(usize,u64),
    current_output:Option<(u32,u32)>,
) -> Result<Option<(u32,u32)>, LiveApplyRejection> {
    if !live || !display_dependent { return Ok(None); }
    let Some(size)=current_output else { return Err(LiveApplyRejection::NoCapturableOutput); };
    if current!=expected { return Err(LiveApplyRejection::SourceChanged); }
    Ok(Some(size))
}

/// CaptureSettingRequest.screen_id is field 4 (rpc_main.proto); official desktop
/// activation also uses SimpleAction 8 {"screen_id":id}. Reference: openuuyc main
/// a87b8e7, stream_control/wire.rs and publisher/displays.rs (Windows S456070).
/// https://github.com/djkcyl/openuuyc/tree/a87b8e772c238e542215ab039f1b1d2ca4a9ef46/src/features/stream_control
/// Official phone acceptance on Hyprland: field 4 selected each advertised id;
/// current-source settings used the signed value -1.
pub fn requested_output(data:&[u8]) -> Option<RequestedOutput> {
    use crate::protocol::{decode_wire,WireValue};
    let outer=decode_wire(data).ok()?;
    fn bytes<'a>(fields:&[crate::protocol::WireField<'a>],n:u32)->Option<&'a [u8]> {fields.iter().find_map(|f|match f.value {WireValue::Bytes(b) if f.number==n=>Some(b),_=>None})}
    if let Some(rpc)=bytes(&outer,21) {
        let rpc=decode_wire(rpc).ok()?;
        let request=decode_wire(bytes(&rpc,2)?).ok()?;
        let field=request.iter().find_map(|f|match f.value {WireValue::Varint(v) if f.number==4=>Some(v as i64),_=>None});
        return match field {
            None => Some(RequestedOutput::Omitted),
            Some(id) => usize::try_from(id).ok().map(RequestedOutput::Explicit),
        };
    }
    let action=decode_wire(bytes(&outer,3)?).ok()?;
    let kind=action.iter().find_map(|f|match f.value {WireValue::Varint(v) if f.number==1=>Some(v),_=>None})?;
    if kind!=8 {return None;}
    let args:serde_json::Value=serde_json::from_slice(bytes(&action,2)?).ok()?;
    usize::try_from(args["screen_id"].as_i64()?).ok().map(RequestedOutput::Explicit)
}

#[cfg(test)]
mod monitor_switch_tests {
    use super::*;
    #[test]
    fn capture_setting_screen_zero_and_signed_current_target() {
        // Message.rpc_request(21), RpcRequest.capture_setting(2), screen_id(4).
        let request=|payload:&[u8]| {let mut rpc=vec![18,payload.len() as u8];rpc.extend(payload);crate::initialization::envelope(1,2,21,&rpc)};
        assert_eq!(requested_output(&request(&[32,1])),Some(RequestedOutput::Explicit(1)));
        assert_eq!(requested_output(&request(&[32,0])),Some(RequestedOutput::Explicit(0)));
        assert_eq!(requested_output(&request(&[])),Some(RequestedOutput::Omitted));
        assert_eq!(requested_output(&request(&[32,255,255,255,255,255,255,255,255,255,1])),None);
        assert_eq!(requested_output(b"not protobuf"),None);
    }
    #[test]
    fn only_explicit_desktop_restart_selects_an_output() {
        let request=|action:u8,args:&str| {let mut sa=vec![8,action,18,args.len() as u8];sa.extend(args.bytes());crate::initialization::envelope(1,2,3,&sa)};
        assert_eq!(requested_output(&request(8,r#"{"screen_id":1}"#)),Some(RequestedOutput::Explicit(1)));
        assert_eq!(requested_output(&request(8,r#"{"screen_id":0}"#)),Some(RequestedOutput::Explicit(0)));
        assert_eq!(requested_output(&request(8,r#"{"screen_id":-1}"#)),None);
        assert_eq!(requested_output(&request(7,r#"{"screen_id":1}"#)),None);
    }
    #[test]
    fn resolve_output_target_distinguishes_omitted_explicit_and_suspended() {
        // Non-live single-screen keeps default behavior.
        assert_eq!(resolve_output_target(false,false,true,0,Some(RequestedOutput::Omitted),|_|false),OutputTargetDecision::KeepCurrent);
        // Live suspended topology rejects display-dependent and explicit-screen requests,
        // while allowing monitor-independent FPS/Quality RPCs (display_dependent=false, requested=None).
        assert_eq!(resolve_output_target(true,false,false,1,None,|_|false),OutputTargetDecision::KeepCurrent);
        for req in [None, Some(RequestedOutput::Omitted), Some(RequestedOutput::Explicit(0)), Some(RequestedOutput::Explicit(1))] {
            assert_eq!(resolve_output_target(true,false,true,1,req,|_|false),OutputTargetDecision::Reject(RejectReason::NoCapturableOutput));
        }
        assert_eq!(resolve_output_target(true,false,false,1,Some(RequestedOutput::Explicit(0)),|_|false),
            OutputTargetDecision::Reject(RejectReason::NoCapturableOutput));
        // Live with connector 0 connected: both Omitted (proto3 default 0) and Explicit(0) switch back to 0.
        assert_eq!(resolve_output_target(true,true,true,1,Some(RequestedOutput::Omitted),|id|id<=1),OutputTargetDecision::Switch(0));
        assert_eq!(resolve_output_target(true,true,true,1,Some(RequestedOutput::Explicit(0)),|id|id<=1),OutputTargetDecision::Switch(0));
        assert_eq!(resolve_output_target(true,true,true,1,None,|id|id<=1),OutputTargetDecision::KeepCurrent);
        // Live with connector 0 disconnected: Omitted stays on current screen 1, but Explicit(0) is rejected.
        assert_eq!(resolve_output_target(true,true,true,1,Some(RequestedOutput::Omitted),|id|id==1),OutputTargetDecision::KeepCurrent);
        assert_eq!(resolve_output_target(true,true,true,1,Some(RequestedOutput::Explicit(0)),|id|id==1),OutputTargetDecision::Reject(RejectReason::UnknownScreen));
        assert_eq!(resolve_output_target(true,true,true,1,Some(RequestedOutput::Explicit(2)),|id|id==1),OutputTargetDecision::Reject(RejectReason::UnknownScreen));
        // Static multi-screen rejects disconnected connector 0 regardless of field presence.
        assert_eq!(resolve_output_target(false,true,true,1,Some(RequestedOutput::Omitted),|id|id==1),OutputTargetDecision::Reject(RejectReason::UnknownScreen));
        assert_eq!(resolve_output_target(false,true,true,1,Some(RequestedOutput::Explicit(0)),|id|id==1),OutputTargetDecision::Reject(RejectReason::UnknownScreen));
    }
    #[test]
    fn suspended_capture_rpcs_always_generate_a_response() {
        let wrap_rpc=|field:u8, payload:&[u8]| {
            let mut rpc=vec![10,2,8,99]; // header { request_id: 99 }
            rpc.push((field<<3)|2);
            rpc.push(payload.len() as u8);
            rpc.extend(payload);
            crate::initialization::envelope(1,2,21,&rpc)
        };
        let (tx,rx)=tokio::sync::watch::channel(crate::capture_setting::VideoSettings::default());
        // RPC 2 (CaptureSetting) and RPC 6 (Resolution): display-dependent -> rejected with error response.
        for (field, payload) in [(2u8, &[32u8, 0][..]), (6u8, &[8u8, 128, 10, 16, 208, 5][..])] {
            let req=wrap_rpc(field, payload);
            assert!(crate::capture_setting::is_display_dependent_rpc(&req));
            let decision=resolve_output_target(true, false, true, 0, requested_output(&req), |_|false);
            let OutputTargetDecision::Reject(reason)=decision else { panic!("expected reject for RPC {field}"); };
            let response=crate::capture_setting::rejected_request(&req, reason.message());
            assert!(response.is_some(), "suspended RPC {field} must generate a response");
        }
        // RPC 3 (FPS) and RPC 4 (Quality): monitor-independent -> kept, persisted, and answered with normal response.
        for (field, payload) in [(3u8, &[8u8, 1][..]), (4u8, &[8u8, 4][..])] {
            let req=wrap_rpc(field, payload);
            assert!(!crate::capture_setting::is_display_dependent_rpc(&req));
            assert_eq!(resolve_output_target(true, false, false, 0, requested_output(&req), |_|false), OutputTargetDecision::KeepCurrent);
            let outer=crate::protocol::decode_wire(&req).unwrap();
            let rpc_bytes=outer.iter().find_map(|f| match (f.number, &f.value) { (21, crate::protocol::WireValue::Bytes(b))=>Some(*b), _=>None }).unwrap();
            let rpc_fields=crate::protocol::decode_wire(rpc_bytes).unwrap();
            let response=crate::capture_setting::handle_rpc(&rpc_fields, &tx, (1920, 1080));
            assert!(response.is_some(), "suspended RPC {field} must generate a response");
        }
        assert_eq!(rx.borrow().fps, 30);
        assert_eq!(rx.borrow().quality, 4);
    }
    #[test]
    fn explicit_screen_request_rejects_generation_change_before_apply() {
        // Matching generation returns fresh live output size.
        assert_eq!(validate_live_apply(true, true, (0, 2), (0, 2), Some((2560, 1440))), Ok(Some((2560, 1440))));
        // Concurrent hotplug changed active monitor/generation between check and apply -> rejected.
        assert_eq!(validate_live_apply(true, true, (0, 2), (1, 3), Some((1920, 1080))), Err(LiveApplyRejection::SourceChanged));
        assert_eq!(validate_live_apply(true, true, (0, 2), (0, 3), Some((2560, 1440))), Err(LiveApplyRejection::SourceChanged));
        // Topology became suspended before apply -> rejected.
        assert_eq!(validate_live_apply(true, true, (0, 2), (0, 3), None), Err(LiveApplyRejection::NoCapturableOutput));
        // Monitor-independent RPCs (FPS/quality) and non-live sessions bypass display validation.
        assert_eq!(validate_live_apply(true, false, (0, 2), (1, 3), None), Ok(None));
        assert_eq!(validate_live_apply(false, true, (0, 2), (1, 3), None), Ok(None));
    }
}

#[cfg(test)]
mod selection_regressions {
    use super::*;
    #[test]
    fn old_frames_cannot_unlock_a_return_to_the_same_screen() {
        let mut s=Selection::default();
        s.begin(0);let old=s.generation;s.sent(0,old);assert!(s.ready());
        s.begin(1);assert!(!s.ready());s.sent(0,old);assert!(!s.ready());
        s.begin(0);let current=s.generation;
        s.sent(0,old);assert!(!s.ready());
        s.sent(1,current);assert!(!s.ready());
        s.sent(0,current);assert!(s.ready());
    }
    #[test]
    fn a_suspended_output_cannot_release_input_until_a_fresh_frame() {
        let mut state=Selection::default();
        state.begin(0);
        state.sent(0,state.generation);
        assert!(state.ready());
        state.suspend();
        state.sent(0,state.generation);
        assert!(!state.ready());
        let suspended=state.generation;
        state.begin(1);
        state.sent(1,suspended);
        assert!(!state.ready());
        state.sent(1,state.generation);
        assert!(state.ready());
    }

    #[test]
    fn portal_recovery_publishes_the_new_source_before_input_resumes() {
        let mut state=Selection::default();
        state.begin(1);
        let old=state.generation;
        let (tx,rx)=tokio::sync::watch::channel(crate::capture_setting::VideoSettings {
            source_id:1, source_generation:old, output:Some((1280,720)), ..Default::default()
        });
        let tx=std::sync::Arc::new(tx);
        state.portal_settings=Some(std::sync::Arc::downgrade(&tx));
        state.sent(1,old);
        state.sync_portal(0);
        let recovered=*rx.borrow();
        assert_eq!((recovered.source_id,recovered.source_generation,recovered.output),(0,old+1,None));
        state.sent(1,old);
        assert!(!state.ready());
        state.sent(recovered.source_id,recovered.source_generation);
        assert!(state.ready());
        state.sync_portal(0);
        assert!(state.ready());
    }
    #[test]
    #[ignore = "requires an unlocked Wayland session and UU_WAYLAND_MULTISCREEN=1"]
    fn live_monitor_switch_captures_each_output() {
        init().unwrap();
        assert!(outputs().len()>1);
        for output in outputs().iter() {
            let id=output.id;
            select(id).unwrap();
            let mut frame=vec![0;(output.width as usize)*(output.height as usize)*4];
            capture(&mut frame).unwrap();
            assert_eq!(selected(),id);
        }
        select(0).unwrap();
    }
    #[test]
    fn niri_inventory_uses_active_mode_and_rotated_pixel_size() {
        let json=br#"{"one":{"name":"DP-1","modes":[{"width":2240,"height":1400,"refresh_rate":60000}],"current_mode":0,"logical":{"x":10,"y":20,"scale":1.25,"transform":"90"}},
          "upside_down":{"name":"HDMI-1","modes":[{"width":1920,"height":1080,"refresh_rate":143998}],"current_mode":0,"logical":{"transform":"180"}},
          "flipped":{"name":"DP-9","modes":[{"width":1920,"height":1080,"refresh_rate":60000}],"current_mode":0,"logical":{"transform":"Flipped"}},
          "off":{"name":"off","modes":[],"current_mode":null,"logical":null}}"#;
        let outputs=parse_niri_outputs(json,"",false).unwrap();
        assert_eq!(outputs.len(),2);
        assert_eq!((outputs[0].name.as_str(),outputs[0].width,outputs[0].height,outputs[0].fps,outputs[0].x,outputs[0].y,outputs[0].scale,outputs[0].transform),
            ("DP-1",1400,2240,60,10,20,1.25,1));
        assert_eq!((outputs[1].name.as_str(),outputs[1].width,outputs[1].height,outputs[1].fps,outputs[1].scale,outputs[1].transform),
            ("HDMI-1",1920,1080,144,1.0,2));
        assert!(parse_niri_outputs(json,"off",false).is_err());
        assert_eq!(parse_niri_outputs(json,"off",true).unwrap()[0].name,"DP-1");
        assert!(parse_niri_outputs(br#"{}"#,"",true).unwrap().is_empty());
        assert!(parse_niri_outputs(b"[]","",false).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn niri_ipc_socket_reads_single_line_and_handles_errors() {
        use std::io::{BufRead,BufReader,Write};
        use std::os::unix::net::UnixListener;
        struct TempPath(std::path::PathBuf);
        impl Drop for TempPath { fn drop(&mut self) { let _=std::fs::remove_file(&self.0); } }
        let path=TempPath(std::env::temp_dir().join(format!("uu-niri-ipc-test-{}.sock",std::process::id())));
        let _=std::fs::remove_file(&path.0);
        let listener=UnixListener::bind(&path.0).unwrap();
        let reply=br#"{"Ok":{"Outputs":{"DP-2":{"name":"DP-2","modes":[{"width":2560,"height":1440,"refresh_rate":179998}],"current_mode":0,"logical":{"x":0,"y":1067,"scale":1.2,"transform":"Normal"}},"eDP-1":{"name":"eDP-1","modes":[{"width":2560,"height":1600,"refresh_rate":240000}],"current_mode":0,"logical":{"x":0,"y":0,"scale":1.5,"transform":"Normal"}}}}}"#;
        let server=std::thread::spawn(move || {
            // 1. Valid reply kept open (real niri does not close the socket after one reply).
            let (stream,_)=listener.accept().unwrap();
            let mut reader=BufReader::new(stream.try_clone().unwrap());
            let mut req=String::new();
            reader.read_line(&mut req).unwrap();
            assert_eq!(req,"\"Outputs\"\n");
            let mut writer=stream;
            writer.write_all(reply).unwrap();
            writer.write_all(b"\n").unwrap();
            writer.flush().unwrap();
            // Hold open briefly to prove client returns on newline without waiting for EOF.
            let _kept=writer;
            // 2. Compositor error reply.
            let (mut err_stream,_)=listener.accept().unwrap();
            let mut req=String::new();
            BufReader::new(err_stream.try_clone().unwrap()).read_line(&mut req).unwrap();
            err_stream.write_all(b"{\"Err\":\"busy\"}\n").unwrap();
            // 3. Truncated EOF without newline.
            let (mut eof_stream,_)=listener.accept().unwrap();
            let mut req=String::new();
            BufReader::new(eof_stream.try_clone().unwrap()).read_line(&mut req).unwrap();
            eof_stream.write_all(b"{\"Ok\":{\"Outputs\":{}}}").unwrap();
            drop(eof_stream);
            drop(_kept);
        });
        let outputs=query_niri_socket(&path.0,"").unwrap();
        assert_eq!(outputs.len(),2);
        assert_eq!((outputs[0].name.as_str(),outputs[0].width,outputs[0].height,outputs[0].fps,outputs[0].scale),("DP-2",2560,1440,180,1.2));
        assert_eq!((outputs[1].name.as_str(),outputs[1].width,outputs[1].height,outputs[1].fps,outputs[1].scale),("eDP-1",2560,1600,240,1.5));
        assert!(query_niri_socket(&path.0,"").is_err());
        assert!(query_niri_socket(&path.0,"").is_err());
        server.join().unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn niri_ipc_socket_enforces_total_deadline_across_slow_chunks_and_full_backlog() {
        use std::io::Write;
        use std::os::unix::net::UnixListener;
        struct TempPath(std::path::PathBuf);
        impl Drop for TempPath { fn drop(&mut self) { let _=std::fs::remove_file(&self.0); } }

        // 1. Slow chunked response: each gap (120ms) is below budget (180ms), but total (240ms+) exceeds it.
        let slow_path=TempPath(std::env::temp_dir().join(format!("uu-niri-slow-{}.sock",std::process::id())));
        let _=std::fs::remove_file(&slow_path.0);
        let listener=UnixListener::bind(&slow_path.0).unwrap();
        let server=std::thread::spawn(move || {
            let (mut stream,_)=listener.accept().unwrap();
            let _=stream.write_all(b"{\"Ok\":{\"Outputs\":");
            std::thread::sleep(std::time::Duration::from_millis(120));
            let _=stream.write_all(b"{}");
            std::thread::sleep(std::time::Duration::from_millis(120));
            let _=stream.write_all(b"}}\n");
        });
        let start=std::time::Instant::now();
        let res=query_niri_socket_with_timeout(&slow_path.0,"",std::time::Duration::from_millis(180));
        let elapsed=start.elapsed();
        assert!(res.is_err(),"expected total deadline timeout on slow chunked reply");
        assert!(elapsed<std::time::Duration::from_millis(600),"slow chunk timeout took {:?}",elapsed);
        server.join().unwrap();

        // 2. Full AF_UNIX accept backlog: non-blocking connect must fail within budget rather than hang.
        #[cfg(target_os="linux")]
        {
            use std::os::unix::ffi::OsStrExt;
            struct Fd(libc::c_int);
            impl Drop for Fd { fn drop(&mut self) { unsafe { libc::close(self.0); } } }
            let backlog_path=TempPath(std::env::temp_dir().join(format!("uu-niri-backlog-{}.sock",std::process::id())));
            let _=std::fs::remove_file(&backlog_path.0);
            let bytes=backlog_path.0.as_os_str().as_bytes();
            let mut addr:libc::sockaddr_un=unsafe {std::mem::zeroed()};
            addr.sun_family=libc::AF_UNIX as libc::sa_family_t;
            for (dst,&src) in addr.sun_path.iter_mut().zip(bytes.iter()) { *dst=src as libc::c_char; }
            let offset=(&addr.sun_path as *const _ as usize)-(&addr as *const _ as usize);
            let addr_len=(offset+bytes.len()+1) as libc::socklen_t;

            let listen_fd=Fd(unsafe {libc::socket(libc::AF_UNIX,libc::SOCK_STREAM|libc::SOCK_CLOEXEC,0)});
            assert!(listen_fd.0>=0);
            assert_eq!(unsafe {libc::bind(listen_fd.0,(&addr as *const libc::sockaddr_un).cast(),addr_len)},0);
            assert_eq!(unsafe {libc::listen(listen_fd.0,1)},0);

            let mut clients=Vec::new();
            let mut backlog_full=false;
            for _ in 0..64 {
                let c=Fd(unsafe {libc::socket(libc::AF_UNIX,libc::SOCK_STREAM|libc::SOCK_NONBLOCK|libc::SOCK_CLOEXEC,0)});
                assert!(c.0>=0);
                let rc=unsafe {libc::connect(c.0,(&addr as *const libc::sockaddr_un).cast(),addr_len)};
                if rc==0 { clients.push(c); continue; }
                let errno=std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                if errno==libc::EAGAIN || errno==libc::EWOULDBLOCK || errno==libc::EINPROGRESS {
                    backlog_full=true;
                    break;
                }
                panic!("unexpected connect errno while filling backlog: {errno}");
            }
            assert!(backlog_full,"expected AF_UNIX accept backlog to fill");
            let start=std::time::Instant::now();
            let res=query_niri_socket_with_timeout(&backlog_path.0,"",std::time::Duration::from_millis(120));
            let elapsed=start.elapsed();
            assert!(res.is_err(),"expected bounded failure on full accept backlog");
            assert!(elapsed<std::time::Duration::from_millis(600),"backlog timeout took {:?}",elapsed);
            drop(clients);
            drop(listen_fd);
        }
    }
    #[test]
    fn live_topology_handles_unplug_primary_plug_primary_suspend_and_layout_changes() {
        let now=std::time::Instant::now();
        let mk=|name:&str,w:u32,h:u32,x:i32,y:i32,scale:f64,transform:u8| Output {
            name:name.into(),width:w,height:h,fps:180,x,y,scale,transform,..Default::default()
        };
        let dp2=mk("DP-2",2560,1440,0,1067,1.2,0);
        let edp1=mk("eDP-1",2560,1600,0,0,1.5,0);

        // Scenario A: Dual monitors -> unplug primary DP-2 -> automatically switches to eDP-1.
        let mut state=Selection::default();
        let mut topology=LiveTopology::default();
        let mut bound=Vec::new();
        let mut released=0usize;
        let change=refresh_topology_at(&mut state,&mut topology,vec![dp2.clone(),edp1.clone()],false,
            ||{released+=1;},|o|{bound.push(o.name.clone());Ok(())},true,now);
        assert_eq!(change,TopologyChange::Source {reset_resolution:true});
        assert_eq!((state.id,released),(0,1));
        assert_eq!(bound,vec!["DP-2"]);
        state.sent(state.id,state.generation);
        assert!(state.ready());

        let change=refresh_topology_at(&mut state,&mut topology,vec![edp1.clone()],false,
            ||{released+=1;},|o|{bound.push(o.name.clone());Ok(())},false,now);
        assert_eq!(change,TopologyChange::Source {reset_resolution:true});
        assert_eq!((state.id,released),(1,2));
        assert_eq!(bound,vec!["DP-2","eDP-1"]);
        assert!(!state.ready());
        state.sent(state.id,state.generation);
        assert!(state.ready());

        // Replugging DP-2 while eDP-1 is active advertises both screens without interrupting eDP-1.
        let change=refresh_topology_at(&mut state,&mut topology,vec![dp2.clone(),edp1.clone()],true,
            ||{released+=1;},|o|{bound.push(o.name.clone());Ok(())},false,now);
        assert_eq!(change,TopologyChange::Screens);
        assert_eq!((state.id,released),(1,2));
        assert_eq!(topology.outputs.iter().map(|o|(o.name.as_str(),o.id)).collect::<Vec<_>>(),vec![("DP-2",0),("eDP-1",1)]);

        // Scale or 180-degree rotation change on the selected monitor rebinds without resetting resolution.
        let rotated=mk("eDP-1",2560,1600,0,0,1.5,2);
        let change=refresh_topology_at(&mut state,&mut topology,vec![dp2.clone(),rotated.clone()],true,
            ||{released+=1;},|o|{bound.push(o.name.clone());Ok(())},false,now);
        assert_eq!(change,TopologyChange::Source {reset_resolution:false});
        assert_eq!((state.id,released),(1,3));

        // All monitors removed -> suspend; repeated empty poll stays Unchanged; transient bind failure retries until ready.
        let change=refresh_topology_at(&mut state,&mut topology,vec![],false,||{released+=1;},|_|Ok(()),false,now);
        assert_eq!(change,TopologyChange::Source {reset_resolution:true});
        assert!(state.unavailable && !state.ready() && topology.outputs.is_empty());
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![],false,||{released+=1;},|_|Ok(()),false,now),TopologyChange::Unchanged);
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![edp1.clone()],false,||{released+=1;},|_|Err("not ready".into()),false,now),TopologyChange::Unchanged);
        assert!(state.unavailable);
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![edp1.clone()],false,||{released+=1;},|_|Ok(()),false,now),TopologyChange::Source {reset_resolution:true});
        assert!(!state.unavailable && state.id==1);

        // Scenario B: Single monitor eDP-1 -> plug in primary DP-2 -> advertises DP-2 with stable id=1.
        let mut single_state=Selection::default();
        let mut single_topology=LiveTopology::default();
        assert_eq!(refresh_topology_at(&mut single_state,&mut single_topology,vec![edp1.clone()],false,||{},|_|Ok(()),true,now),
            TopologyChange::Source {reset_resolution:true});
        assert_eq!(single_state.id,0);
        single_state.sent(single_state.id,single_state.generation);
        let mut single_released=0;
        let change=refresh_topology_at(&mut single_state,&mut single_topology,vec![dp2,edp1],true,
            ||{single_released+=1;},|_|Ok(()),false,now);
        assert_eq!(change,TopologyChange::Screens);
        assert_eq!((single_state.id,single_released),(0,0));
        assert_eq!(single_topology.outputs.iter().map(|o|(o.name.as_str(),o.id)).collect::<Vec<_>>(),vec![("DP-2",1),("eDP-1",0)]);
    }
    #[test]
    fn live_topology_retries_failed_capture_after_backoff_and_respects_manual_switch() {
        let t0=std::time::Instant::now();
        let dp2=Output {name:"DP-2".into(),width:2560,height:1440,fps:180,scale:1.2,..Default::default()};
        let edp1=Output {name:"eDP-1".into(),width:2560,height:1600,fps:240,scale:1.5,..Default::default()};
        let mut state=Selection::default();
        let mut topology=LiveTopology::default();
        let mut binds=0usize;
        let mut releases=0usize;

        // Initial connect -> suspend -> replug DP-2: bind succeeds, first capture fails.
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2.clone()],false,||{releases+=1;},|_|{binds+=1;Ok(())},true,t0),
            TopologyChange::Source {reset_resolution:true});
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![],false,||{releases+=1;},|_|{binds+=1;Ok(())},false,t0),
            TopologyChange::Source {reset_resolution:true});
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2.clone()],false,||{releases+=1;},|_|{binds+=1;Ok(())},false,t0),
            TopologyChange::Source {reset_resolution:true});
        let failed_gen=state.generation;
        state.mark_failed(state.id,failed_gen,true,t0);
        assert!(state.failed && !state.ready());

        // Within backoff window, polls do not thrash rebind/FFmpeg.
        let before_backoff=t0+WAYLAND_CAPTURE_RETRY_BACKOFF-std::time::Duration::from_millis(1);
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2.clone()],true,||{releases+=1;},|_|{binds+=1;Ok(())},false,before_backoff),
            TopologyChange::Unchanged);
        assert_eq!(state.generation,failed_gen);

        // Once backoff elapses, watcher rebinds and bumps generation so the encoder wakes up.
        let after_backoff=t0+WAYLAND_CAPTURE_RETRY_BACKOFF;
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2.clone()],true,||{releases+=1;},|_|{binds+=1;Ok(())},false,after_backoff),
            TopologyChange::Source {reset_resolution:false});
        assert_eq!(state.generation,failed_gen+1);
        assert!(!state.failed);
        state.sent(state.id,state.generation);
        assert!(state.ready());

        // Manual switch in flight: automatic retry stays suppressed so rollback does not race generation.
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2.clone(),edp1.clone()],true,||{releases+=1;},|_|{binds+=1;Ok(())},false,after_backoff),
            TopologyChange::Screens);
        state.begin(1);
        state.manual_switch=true;
        let manual_gen=state.generation;
        state.mark_failed(1,manual_gen,true,after_backoff);
        let much_later=after_backoff+std::time::Duration::from_secs(10);
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2.clone(),edp1.clone()],true,||{releases+=1;},|_|{binds+=1;Ok(())},false,much_later),
            TopologyChange::Unchanged);
        assert_eq!(state.generation,manual_gen);

        // Once manual switch guard releases, failed capture recovers automatically.
        state.manual_switch=false;
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2.clone(),edp1.clone()],true,||{releases+=1;},|_|{binds+=1;Ok(())},false,much_later),
            TopologyChange::Source {reset_resolution:false});
        assert_eq!(state.generation,manual_gen+1);

        // Even while a manual switch is active, real monitor removal still preempts immediately.
        state.manual_switch=true;
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2],false,||{releases+=1;},|_|{binds+=1;Ok(())},false,much_later),
            TopologyChange::Source {reset_resolution:true});
        assert_eq!(state.id,0);
        assert!(binds>=3 && releases>=5);
    }
    #[test]
    fn failed_capture_retry_never_switches_valid_monitor() {
        let t0=std::time::Instant::now();
        let dp1=Output {name:"DP-1".into(),width:2560,height:1440,fps:180,scale:1.2,..Default::default()};
        let edp1=Output {name:"eDP-1".into(),width:2560,height:1600,fps:240,scale:1.5,..Default::default()};
        let mut state=Selection::default();
        let mut topology=LiveTopology::default();
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp1.clone(),edp1.clone()],false,||{},|_|Ok(()),true,t0),
            TopologyChange::Source {reset_resolution:true});
        assert_eq!(state.id,0);
        let gen0=state.generation;
        state.sent(0,gen0);
        state.mark_failed(0,gen0,true,t0);

        // Even if rebinding DP-1 would fail while eDP-1 would succeed, a capture failure on an
        // unchanged valid monitor must retry DP-1 (id 0) and NEVER switch to eDP-1 (id 1).
        let after_backoff=t0+WAYLAND_CAPTURE_RETRY_BACKOFF;
        let mut bind_attempts=Vec::new();
        let change=refresh_topology_at(&mut state,&mut topology,vec![dp1,edp1],true,||{},
            |o|{bind_attempts.push(o.name.clone()); if o.name=="DP-1" {Err("transient".into())} else {Ok(())}},false,after_backoff);
        assert_eq!(change,TopologyChange::Source {reset_resolution:false});
        assert_eq!(state.id,0,"capture retry must keep original valid monitor");
        assert_eq!(state.generation,gen0+1);
        assert!(bind_attempts.is_empty(),"unchanged valid monitor should not enter cross-monitor bind fallback");
    }
    #[test]
    fn failed_capture_retries_with_cached_valid_binding_when_ipc_fails() {
        let t0=std::time::Instant::now();
        let dp2=Output {name:"DP-2".into(),width:2560,height:1440,fps:180,scale:1.2,..Default::default()};
        let mut state=Selection::default();
        let mut topology=LiveTopology::default();
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2],false,||{},|_|Ok(()),true,t0),
            TopologyChange::Source {reset_resolution:true});
        let gen0=state.generation;
        state.sent(0,gen0);
        state.mark_failed(0,gen0,true,t0);

        // Before backoff while IPC is unavailable: no retry yet.
        let mut released=0usize;
        assert_eq!(recover_or_suspend_without_query_at(&mut state,&mut topology,true,||{released+=1;},
            t0+WAYLAND_CAPTURE_RETRY_BACKOFF-std::time::Duration::from_millis(1)),TopologyChange::Unchanged);
        assert_eq!((state.id,state.generation,released),(0,gen0,0));

        // After backoff while IPC is still unavailable and native binding stays valid: retries cached source.
        assert_eq!(recover_or_suspend_without_query_at(&mut state,&mut topology,true,||{released+=1;},
            t0+WAYLAND_CAPTURE_RETRY_BACKOFF),TopologyChange::Source {reset_resolution:false});
        assert_eq!((state.id,state.generation,released),(0,gen0+1,1));
        assert!(!state.failed && !state.unavailable);

        // Manual switch guard still suppresses retries during IPC outage.
        let gen1=state.generation;
        state.manual_switch=true;
        state.mark_failed(0,gen1,true,t0+WAYLAND_CAPTURE_RETRY_BACKOFF);
        assert_eq!(recover_or_suspend_without_query_at(&mut state,&mut topology,true,||{released+=1;},
            t0+WAYLAND_CAPTURE_RETRY_BACKOFF*3),TopologyChange::Unchanged);
        assert_eq!(state.generation,gen1);
    }
    #[test]
    fn failed_tool_promotion_preserves_previous_desktop_lease() {
        let now=std::time::Instant::now();
        let dp2=Output {name:"DP-2".into(),width:2560,height:1440,fps:180,scale:1.2,..Default::default()};
        let edp1=Output {name:"eDP-1".into(),width:2560,height:1600,fps:240,scale:1.5,..Default::default()};
        let mut state=Selection::default();
        let mut topology=LiveTopology::default();
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2.clone()],false,||{},|_|Ok(()),true,now),
            TopologyChange::Source {reset_resolution:true});
        state.sent(state.id,state.generation);
        let original=(state.id,state.generation,state.ready(),topology.outputs.len(),topology.revision);

        let input=Arc::new(crate::input::InputInjector::without_desktop());
        let old_desktop=input.desktop_session();
        old_desktop.connected();

        // Failed activation during promotion must leave the active desktop lease, selection, and topology intact.
        let (rev,sel)=(topology.revision,(state.id,state.generation));
        let res=input.try_takeover_desktop(|| {
            try_activate_topology(&mut state,&mut topology,vec![edp1.clone()],false,rev,sel,
                |_|Err("bind failed".into()))
        });
        assert!(matches!(res,Err(ActivateError::Failed(_))));
        assert!(old_desktop.is_current(),"previous desktop lease must survive failed takeover");
        assert_eq!((state.id,state.generation,state.ready(),topology.outputs.len(),topology.revision),original);

        // Once activation succeeds, the old desktop lease is atomically revoked and selection updates.
        let (rev,sel)=(topology.revision,(state.id,state.generation));
        let res=input.try_takeover_desktop(|| {
            try_activate_topology(&mut state,&mut topology,vec![dp2,edp1],true,rev,sel,|_|Ok(()))
        });
        assert_eq!(res,Ok((2560,1440)));
        assert!(!old_desktop.is_current(),"previous desktop lease must be revoked after takeover succeeds");
        assert_eq!((state.id,state.generation,topology.outputs.len()),(0,original.1+1,2));
    }
    #[test]
    fn takeover_rejects_stale_topology_plan() {
        let now=std::time::Instant::now();
        let a=Output {name:"DP-1".into(),width:2560,height:1440,fps:180,scale:1.0,..Default::default()};
        let b=Output {name:"eDP-1".into(),width:2560,height:1600,fps:240,scale:1.5,..Default::default()};
        let mut state=Selection::default();
        let mut topology=LiveTopology::default();
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![a.clone()],false,||{},|_|Ok(()),true,now),
            TopologyChange::Source {reset_resolution:true});
        // Prepare phase captures snapshot before B is plugged in.
        let stale_rev=topology.revision;
        let stale_sel=(state.id,state.generation);
        let stale_outputs=vec![a.clone()];

        // Meanwhile the active desktop's watcher detects B and the user switches to B (id=1).
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![a.clone(),b.clone()],true,||{},|_|Ok(()),false,now),
            TopologyChange::Screens);
        state.begin(1);
        let fresh_sel=(state.id,state.generation);
        let fresh_rev=topology.revision;

        // Committing the stale plan must be rejected as Stale without reverting B back to A.
        assert_eq!(try_activate_topology(&mut state,&mut topology,stale_outputs,true,stale_rev,stale_sel,|_|Ok(())),
            Err(ActivateError::Stale));
        assert_eq!((state.id,state.generation,topology.outputs.len()),(1,fresh_sel.1,2));

        // Re-preparing with fresh revision/selection preserves B.
        assert_eq!(try_activate_topology(&mut state,&mut topology,vec![a,b],true,fresh_rev,fresh_sel,|_|Ok(())),
            Ok((2560,1600)));
        assert_eq!((state.id,state.generation,topology.outputs.len()),(1,fresh_sel.1+1,2));
    }
    #[test]
    fn takeover_reuses_unchanged_valid_output() {
        let now=std::time::Instant::now();
        let dp1=Output {name:"DP-1".into(),width:2560,height:1440,fps:180,scale:1.2,..Default::default()};
        let edp1=Output {name:"eDP-1".into(),width:2560,height:1600,fps:240,scale:1.5,..Default::default()};
        let mut state=Selection::default();
        let mut topology=LiveTopology::default();
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp1.clone(),edp1.clone()],false,||{},|_|Ok(()),true,now),
            TopologyChange::Source {reset_resolution:true});
        let gen0=state.generation;
        let rev0=topology.revision;
        let mut bind_calls=0usize;
        // Even if rebinding DP-1 would fail while eDP-1 would succeed, a valid unchanged binding
        // is reused without rebinding or switching monitors.
        let res=try_activate_topology(&mut state,&mut topology,vec![dp1,edp1],true,rev0,(0,gen0),|o| {
            bind_calls+=1;
            if o.name=="DP-1" {Err("transient".into())} else {Ok(())}
        });
        assert_eq!(res,Ok((2560,1440)));
        assert_eq!((state.id,state.generation,bind_calls),(0,gen0+1,0));
    }
    #[test]
    fn native_capture_rejects_frames_after_owner_replacement() {
        let now=std::time::Instant::now();
        let dp1=Output {name:"DP-1".into(),width:1920,height:1080,fps:60,scale:1.0,..Default::default()};
        let edp1=Output {name:"eDP-1".into(),width:1920,height:1080,fps:60,scale:1.0,..Default::default()};
        let mut state=Selection::default();
        let mut topology=LiveTopology::default();
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp1.clone(),edp1.clone()],false,||{},|_|Ok(()),true,now),
            TopologyChange::Source {reset_resolution:true});
        let old_stream=Some((state.id,state.generation));
        assert!(check_live_capture_source(old_stream,(state.id,state.generation)).is_ok());

        // Replacement desktop takes over (same resolution, even same or different output id):
        // generation bumps so the superseded in-process native capture must reject frames.
        let (rev,sel)=(topology.revision,(state.id,state.generation));
        assert_eq!(try_activate_topology(&mut state,&mut topology,vec![dp1,edp1],true,rev,sel,|_|Ok(())),
            Ok((1920,1080)));
        assert!(check_live_capture_source(old_stream,(state.id,state.generation)).is_err());
        assert!(check_live_capture_source(None,(state.id,state.generation)).is_ok());
    }
    #[test]
    fn manual_switch_releases_retry_guard_before_codec_wait() {
        let t0=std::time::Instant::now();
        let mut state=Selection::default();
        state.begin(1);
        let gen1=state.generation;
        state.manual_switch=true;
        state.sent(1,gen1);
        // Simulate a codec switch after screen switch: capture fails right as codec switches.
        state.mark_failed(1,gen1,true,t0);
        // While manual_switch guard is held, automatic retry is suppressed.
        assert!(!state.should_retry_failed(t0+WAYLAND_CAPTURE_RETRY_BACKOFF,WAYLAND_CAPTURE_RETRY_BACKOFF));
        // Dropping the guard before track.wait_for_applied immediately enables automatic retry.
        state.manual_switch=false;
        assert!(state.should_retry_failed(t0+WAYLAND_CAPTURE_RETRY_BACKOFF,WAYLAND_CAPTURE_RETRY_BACKOFF));
    }
    #[test]
    fn manual_switch_guard_survives_first_frame_until_request_finishes() {
        let t0=std::time::Instant::now();
        let dp2=Output {name:"DP-2".into(),width:2560,height:1440,fps:180,scale:1.2,..Default::default()};
        let edp1=Output {name:"eDP-1".into(),width:2560,height:1600,fps:240,scale:1.5,..Default::default()};
        let mut state=Selection::default();
        let mut topology=LiveTopology::default();
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2.clone(),edp1.clone()],false,||{},|_|Ok(()),true,t0),
            TopologyChange::Source {reset_resolution:true});
        state.begin(1);
        state.manual_switch=true;
        let gen1=state.generation;
        // First frame arrives while the manual switch request still holds its guard.
        state.sent(1,gen1);
        assert!(state.ready() && state.manual_switch);
        // Immediate capture failure before the guard drops must not trigger automatic retry.
        state.mark_failed(1,gen1,true,t0);
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2.clone(),edp1.clone()],true,||{},|_|Ok(()),false,t0+std::time::Duration::from_secs(5)),
            TopologyChange::Unchanged);
        assert_eq!(state.generation,gen1);
        // Once the guard drops (manual_switch cleared), retry proceeds normally.
        state.manual_switch=false;
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2,edp1],true,||{},|_|Ok(()),false,t0+std::time::Duration::from_secs(5)),
            TopologyChange::Source {reset_resolution:false});
        assert_eq!(state.generation,gen1+1);
    }
    #[test]
    fn suspend_if_binding_lost_invalidates_input_only_when_native_output_is_gone() {
        let now=std::time::Instant::now();
        let dp2=Output {name:"DP-2".into(),width:2560,height:1440,fps:180,scale:1.2,..Default::default()};
        let mut state=Selection::default();
        let mut topology=LiveTopology::default();
        assert_eq!(refresh_topology_at(&mut state,&mut topology,vec![dp2],false,||{},|_|Ok(()),true,now),
            TopologyChange::Source {reset_resolution:true});
        state.sent(state.id,state.generation);
        assert!(state.ready());

        // Transient IPC failure while native Wayland binding is still valid keeps stream and input intact.
        let mut released=0usize;
        assert_eq!(recover_or_suspend_without_query_at(&mut state,&mut topology,true,||{released+=1;},now),TopologyChange::Unchanged);
        assert_eq!(released,0);
        assert!(state.ready() && !state.unavailable && !topology.outputs.is_empty());

        // IPC failure once the active monitor is gone immediately releases held input and suspends.
        assert_eq!(recover_or_suspend_without_query_at(&mut state,&mut topology,false,||{released+=1;},now),
            TopologyChange::Source {reset_resolution:true});
        assert_eq!(released,1);
        assert!(!state.ready() && state.unavailable && topology.outputs.is_empty());

        // Repeated polls while already suspended stay idempotent.
        assert_eq!(recover_or_suspend_without_query_at(&mut state,&mut topology,false,||{released+=1;},now),TopologyChange::Unchanged);
        assert_eq!(released,1);
    }
    #[test]
    fn mixed_scale_inventory_preserves_pixel_sizes_and_preferred_output() {
        let json=br#"[{"name":"eDP-1","width":1920,"height":1080,"scale":1.3333334,"transform":0,"refreshRate":144},
          {"name":"HDMI-A-1","width":2560,"height":1440,"scale":1.25,"transform":0,"refreshRate":75}]"#;
        let outputs=parse_outputs(json,"HDMI-A-1").unwrap();
        assert_eq!(outputs.iter().map(|m|(m.name.as_str(),m.width,m.height)).collect::<Vec<_>>(),
            vec![("HDMI-A-1",2560,1440),("eDP-1",1920,1080)]);
        assert_eq!(parse_outputs(json,"missing-output").unwrap()[0].name,"HDMI-A-1");
    }
    #[test]
    fn hyprland_dock_preserves_ids_and_detects_selected_layout_changes() {
        let inventory=|items: &[(&str,u32,u32,i32,f64,u8)]| {
            let json:Vec<_>=items.iter().map(|(name,w,h,x,scale,transform)|serde_json::json!({
                "name":name,"width":w,"height":h,"x":x,"scale":scale,"transform":transform,"refreshRate":60,
            })).collect();
            parse_outputs(&serde_json::to_vec(&json).unwrap(),"DP-1").unwrap()
        };
        let mut topology=LiveTopology::default();
        let internal=("eDP-1",1920,1080,0,1.0,0);
        let portrait=("DP-1",2560,1440,-1152,1.25,1);
        let before=topology.assign_ids(inventory(&[internal,portrait]));
        assert_eq!((before[0].id,before[0].width,before[0].height),(0,1440,2560));
        assert_eq!(before[1].id,1);
        topology.outputs=before.into();

        let undocked=topology.assign_ids(inventory(&[internal]));
        assert_eq!(undocked[0].id,1);
        assert_eq!(selected_candidate(&undocked,0).map(|o|o.id),Some(1));
        topology.outputs=undocked.into();

        let changed=("eDP-1",1920,1080,0,1.2,0);
        let redocked=topology.assign_ids(inventory(&[portrait,changed]));
        assert_eq!(redocked[0].id,0);
        assert_eq!(selected_candidate(&redocked,1).map(|o|o.id),Some(1));
        assert_ne!(selected_candidate(&redocked,1),topology.outputs.first());
        assert!(selected_candidate(&[],1).is_none());
    }

    #[test]
    fn unusable_outputs_are_not_advertised() {
        let json=br#"[{"name":"reflected","width":1920,"height":1080,"transform":5,"refreshRate":60},
          {"name":"too-large","width":16000,"height":16000,"transform":0,"refreshRate":60},
          {"name":"off","width":1920,"height":1080,"disabled":true,"transform":0,"refreshRate":60},
          {"name":"normal","width":1920,"height":1080,"transform":0,"refreshRate":60}]"#;
        let outputs=parse_outputs(json,"").unwrap();
        assert_eq!(outputs.len(),1);assert_eq!(outputs[0].name,"normal");
        assert!(parse_outputs(b"not JSON","").is_err());
    }
    #[test]
    fn x11_monitors_keep_their_root_offsets() {
        // #98: GNOME/X11, two 1920x1080 monitors side by side, primary on the right.
        let text="Monitors: 2\n 0: +*HDMI-0 1920/527x1080/296+1920+0  HDMI-0\n 1: +HDMI-1 1920/521x1080/293+0+0  HDMI-1\n";
        let outputs=parse_x11_monitors(text,"",60).unwrap();
        assert_eq!(outputs.iter().map(|m|(m.name.as_str(),m.width,m.height,m.x,m.y)).collect::<Vec<_>>(),
            vec![("HDMI-0",1920,1080,1920,0),("HDMI-1",1920,1080,0,0)]);
        let outputs=parse_x11_monitors(text,"HDMI-1",60).unwrap();
        assert_eq!((outputs[0].name.as_str(),outputs[1].name.as_str()),("HDMI-1","HDMI-0"));
        assert!(parse_x11_monitors(text,"DP-9",60).is_err());
        // xrandr --setmonitor virtual monitors (output "none"); no primary: left to right.
        let virtual_monitors="Monitors: 3\n 0: +A 1280/338x1024/270+1280+0  none\n 1: +B 1280/338x1024/270+0+0  none\n 2: C 0/0x0/0+0+0  none\n";
        let outputs=parse_x11_monitors(virtual_monitors,"",30).unwrap();
        assert_eq!(outputs.iter().map(|m|(m.name.as_str(),m.x)).collect::<Vec<_>>(),vec![("B",0),("A",1280)]);
        assert!(parse_x11_monitors("Monitors: 1\n 0: +*X 1920/1x1080/1-10+0  X\n","",60).is_err());
        assert!(parse_x11_monitors("garbage","",60).is_err());
    }
    #[test]
    fn sync_native_follows_the_wayland_source_id() {
        assert_eq!(sync_native(":0",1,(1920,1080)),(1920,1080));
        assert_eq!(sync_native("kms:/dev/dri/card0",1,(1920,1080)),(1920,1080));
        let inventory:&'static [Output]=Box::leak(vec![
            Output {name:"eDP-1".into(),width:1920,height:1080,fps:60,x:0,y:0,..Default::default()},
            Output {id:1,name:"HDMI-A-1".into(),width:2560,height:1440,fps:75,x:0,y:0,..Default::default()},
        ].into_boxed_slice());
        *test_outputs().lock().unwrap()=Some(inventory);
        // Connection opened on the first output; the encoder is reading the second.
        assert_eq!(sync_native("wayland:wayland-0",1,(1920,1080)),(2560,1440));
        assert_eq!(source_size(0,(800,600)),(1920,1080));
        assert_eq!(sync_native("wayland:wayland-0",9,(800,600)),(800,600));
        assert_eq!(sync_native(":0",1,(1920,1080)),(1920,1080));
        *test_outputs().lock().unwrap()=None;
    }
}

struct DmaConsumer<F> { consume: F, result: Option<Result<(), String>> }
unsafe extern "C" fn consume_dma_frame<F: FnMut(&crate::portal::DmaFrame) -> Result<(), String>>(
    frame: *const crate::portal::DmaFrame, raw: *mut libc::c_void,
) -> i32 {
    if frame.is_null() || raw.is_null() { return -1; }
    let context = &mut *(raw as *mut DmaConsumer<F>);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (context.consume)(&*frame)))
        .unwrap_or_else(|_| Err("DMA-BUF consumer panicked".into()));
    let code = if result.is_ok() { 0 } else { -1 };
    context.result = Some(result); code
}
/// A DMA-BUF lease: the consumer must synchronize GPU reads before returning.
/// `false` means damage is not ready; the request stays pending without blocking input.
pub fn capture_dmabuf<F: FnMut(&crate::portal::DmaFrame) -> Result<(), String>>(damage: bool, consume: F) -> Result<bool, String> {
    #[cfg(all(target_os="linux", feature="wayland"))]
    {
        let mut context = DmaConsumer { consume, result: None };
        let code = unsafe { uu_wl_capture_dmabuf(consume_dma_frame::<F>, &mut context as *mut _ as *mut libc::c_void, i32::from(damage)) };
        if code == 1 { return Ok(false); }
        return context.result.unwrap_or_else(|| Err(format!("Wayland direct DMA-BUF capture unavailable ({code})"))).map(|()| true);
    }
    #[cfg(not(all(target_os="linux", feature="wayland")))]
    { let _ = (damage,consume); Err("Wayland DMA-BUF capture unavailable".into()) }
}

#[cfg(test)]
mod dma_consumer_tests {
    use super::*;
    fn invoke<F: FnMut(&crate::portal::DmaFrame) -> Result<(), String>>(consume: F) -> (i32, Option<Result<(), String>>) {
        let frame = crate::portal::DmaFrame { width: 1920, ..Default::default() };
        let mut context = DmaConsumer { consume, result: None };
        let code = unsafe { consume_dma_frame::<F>(&frame, &mut context as *mut _ as *mut libc::c_void) };
        (code, context.result)
    }
    #[test]
    fn consumer_result_crosses_the_ffi_boundary() {
        let mut widths = Vec::new();
        assert_eq!(invoke(|f| { widths.push(f.width); Ok(()) }), (0, Some(Ok(()))));
        assert_eq!(widths, vec![1920]);
        assert_eq!(invoke(|_| Err("unsupported layout".into())), (-1, Some(Err("unsupported layout".into()))));
    }
    #[test]
    fn consumer_panic_becomes_an_error_instead_of_unwinding_through_c() {
        assert_eq!(invoke(|_| panic!("synthetic consumer panic")), (-1, Some(Err("DMA-BUF consumer panicked".into()))));
    }
}

/// Release a pending damage-only request on encoder cancellation or fallback.
pub(crate) struct DmaCaptureGuard { _slot: std::sync::MutexGuard<'static, ()> }
impl DmaCaptureGuard {
    pub(crate) fn acquire() -> Result<Self, String> {
        // The engine has one shared connection and buffer pair. A second native
        // stream must fall back instead of reusing another encoder's idle surface.
        static SLOT: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let slot = match SLOT.try_lock() {
            Ok(slot) => slot,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return Err("Native Wayland DMA-BUF capture is already in use".into()),
        };
        Ok(Self { _slot: slot })
    }
}
impl Drop for DmaCaptureGuard {
    fn drop(&mut self) {
        #[cfg(all(target_os="linux", feature="wayland"))]
        unsafe { uu_wl_capture_dmabuf_cancel(); }
    }
}

#[cfg(test)]
mod dma_session_tests {
    use super::*;
    #[test]
    fn overlapping_stream_cannot_reuse_an_encoders_idle_surface() {
        let first = DmaCaptureGuard::acquire().unwrap();
        assert!(DmaCaptureGuard::acquire().is_err());
        drop(first);
        assert!(DmaCaptureGuard::acquire().is_ok());
    }
}
