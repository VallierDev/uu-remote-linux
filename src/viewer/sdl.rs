use super::{desktop::{Frame,FrameSink},input::{Input,Viewport},session::Session,shortcuts::{self,Shortcut,ShortcutRouter}};
use sdl2::{event::{Event,WindowEvent},mouse::MouseButton,pixels::PixelFormatEnum,rect::Rect};
#[derive(Debug)] enum Command { Files, Type }
pub struct Window {cursor:super::cursor::Display,canvas:sdl2::render::Canvas<sdl2::video::Window>, events:sdl2::EventPump, _sdl:sdl2::Sdl, frame:(u32,u32), focused:bool, files:bool, shortcut_settings:bool, mac:bool, last_window_size:(u32,u32), resize_pending_at:Option<std::time::Instant>, follow_quality_pending:bool,
    clipboard:sdl2::clipboard::ClipboardUtil, clipboard_dirty:bool, clipboard_tx:tokio::sync::mpsc::Sender<super::clipboard::ClipboardRequest>, clipboard_requests:tokio::sync::mpsc::Receiver<super::clipboard::ClipboardRequest>,
    pub last_frame:Option<Frame>, chrome:Chrome, key_router:ShortcutRouter, grab_applied:bool, routing_active:bool,
    activate_modifiers_pending:bool, release_modifiers_pending:bool, phys_mods:sdl2::keyboard::Mod, phys_keys:Vec<sdl2::keyboard::Scancode>,
    held_avoid_left:Vec<(u32,u8)>, deferred_events:Vec<Event>, replay_job:Option<ReplayJob>, last_prefs_raw:Option<String> }
struct ReplayJob { op:shortcuts::ReplayOp, held_avoid:u8, tap_avoid:u8, keysyms:(u32,u32), prev_submap:String, stage:ReplayStage }
enum ReplayStage { Wait(std::time::Instant), Inject(std::sync::mpsc::Receiver<(bool,Option<String>)>) }
/// In-window chrome state (src/viewer/hud.rs): menu, network panel, loading screen.
struct Chrome { font:Option<ab_glyph::FontVec>, scale:f32, pub state:hud::State, menu:hud::Menu, net:Option<hud::NetStats>, tab_hover:bool, tab_down:bool,
    commands:Vec<hud::Command>, started:std::time::Instant, last_loading:std::time::Instant, title:String, stage:String, labels:std::collections::HashMap<(String,u32,u32),hud::Layer>,
    menu_cache:Option<(hud::State,hud::Menu,f32,hud::Layer)> }
use super::hud;
/// Linux desktop shortcuts which the official client keeps local in local-first mode.
fn is_linux_system_shortcut_with_keymap(code:sdl2::keyboard::Scancode,keymod:sdl2::keyboard::Mod,keymap:fn(sdl2::keyboard::Scancode)->i32)->bool{
    use sdl2::keyboard::{Mod as M,Scancode as S};
    let eff=shortcuts::mapped_modifier_for_scancode(code,keymap).unwrap_or(code);
    if matches!(eff,S::LGui|S::RGui) || keymod.intersects(M::LGUIMOD|M::RGUIMOD) {return true}
    Shortcut::from_event(code,keymod).is_some_and(shortcuts::is_official_system_chord)
}
#[cfg(test)]
fn is_linux_system_shortcut(code:sdl2::keyboard::Scancode,keymod:sdl2::keyboard::Mod)->bool{
    is_linux_system_shortcut_with_keymap(code,keymod,shortcuts::active_keycode_for_scancode)
}
fn phys_mod_mask()->sdl2::keyboard::Mod{
    use sdl2::keyboard::Mod as M;
    M::LCTRLMOD|M::RCTRLMOD|M::LALTMOD|M::RALTMOD|M::LSHIFTMOD|M::RSHIFTMOD|M::LGUIMOD|M::RGUIMOD
}
fn mod_flag_for_scancode(code:sdl2::keyboard::Scancode)->sdl2::keyboard::Mod{
    use sdl2::keyboard::{Mod as M,Scancode as S};
    match code {
        S::LCtrl=>M::LCTRLMOD, S::RCtrl=>M::RCTRLMOD,
        S::LAlt=>M::LALTMOD, S::RAlt=>M::RALTMOD,
        S::LShift=>M::LSHIFTMOD, S::RShift=>M::RSHIFTMOD,
        S::LGui=>M::LGUIMOD, S::RGui=>M::RGUIMOD,
        _=>M::NOMOD,
    }
}
fn scancode_mod_flag_with_keymap(code:sdl2::keyboard::Scancode,keymap:fn(sdl2::keyboard::Scancode)->i32)->sdl2::keyboard::Mod{
    shortcuts::mapped_modifier_for_scancode(code,keymap).map_or(sdl2::keyboard::Mod::NOMOD,mod_flag_for_scancode)
}
fn scancode_mod_flag(code:sdl2::keyboard::Scancode)->sdl2::keyboard::Mod{
    scancode_mod_flag_with_keymap(code,shortcuts::active_keycode_for_scancode)
}
fn prefer_wayland_video_driver()->bool {
    std::env::var_os("SDL_VIDEODRIVER").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_some()
        && std::env::var("XDG_SESSION_TYPE").map_or(true,|t|t!="x11")
}
impl Window {
    pub fn new()->Result<Self,String>{
        // Prefer native Wayland in Wayland sessions. When DISPLAY is also set SDL may pick X11 /
        // XWayland, where XGrabKeyboard cannot inhibit compositor Super shortcuts (Super+Tab,
        // Super alone); the Wayland shortcuts-inhibit protocol is required for keyboard grab.
        let prefer_wayland=prefer_wayland_video_driver();
        if prefer_wayland { std::env::set_var("SDL_VIDEODRIVER","wayland"); }
        // SDL's default nearest-neighbour scaling makes remote text uneven whenever the window size
        // differs from the stream; filter instead. Set before the renderer/textures exist.
        sdl2::hint::set_with_priority("SDL_RENDER_SCALE_QUALITY","linear",&sdl2::hint::Hint::Default);
        // SDL sets _NET_WM_BYPASS_COMPOSITOR=1 on every X11 window (meant for fullscreen games). KWin
        // then suspends compositing for the whole desktop while the viewer is open: no shadows or
        // animations, opaque black where shadows were. Default priority keeps the env override.
        sdl2::hint::set_with_priority("SDL_VIDEO_X11_NET_WM_BYPASS_COMPOSITOR","0",&sdl2::hint::Hint::Default);
        #[cfg(uu_gtk)] cairo_decorations();
        let sdl=sdl2::init()?;
        let video=match sdl.video() {
            Ok(video)=>video,
            Err(first) if prefer_wayland=>{
                // WAYLAND_DISPLAY may be stale or SDL may lack the Wayland driver; keep the old
                // automatic/X11 fallback instead of failing the whole connection.
                log::warn!("Wayland SDL video init failed, falling back to automatic driver: {first}");
                std::env::remove_var("SDL_VIDEODRIVER");
                sdl.video().map_err(|e|{ log::warn!("SDL video fallback failed: {e}"); e })?
            },
            Err(e)=>return Err(e),
        };
        let name=super::device_label(std::env::var("UU_VIEWER_DEVICE_NAME").ok().as_deref()).to_owned();
        let window=video.window(&format!("{name} · {}",crate::i18n::s("UU 远程 Linux 控制端","UU Remote Linux viewer")),1280,720).position_centered().resizable().build().map_err(|_|"Window creation failed")?;
        let mut canvas=window.into_canvas().build().map_err(|_|"Renderer creation failed")?;
        // This window forwards scancodes, not SDL_TEXTINPUT. SDL enables text input by
        // default; its X11 IME path can consume keys before KeyDown/KeyUp (#149).
        video.text_input().stop();
        // Wayland maps a toplevel only after its first buffer; without this the window stays
        // invisible until the first decoded frame, which a stalled stream never delivers.
        canvas.set_draw_color(LOADING_BG);canvas.clear();canvas.present();
        let scale=std::env::var("UU_VIEWER_UI_SCALE").ok().and_then(|v|v.parse::<f32>().ok()).filter(|v|(0.5..=4.).contains(v)).unwrap_or(1.);
        let mut state=hud::State::default();
        let last_prefs_raw=hud::read_prefs_raw();
        if let Some(raw)=last_prefs_raw.as_deref() {
            if let Ok(v)=serde_json::from_str::<serde_json::Value>(raw) { hud::apply_prefs(&mut state,&v); }
        }
        if let Some(mac_shortcuts)=super::input::mac_shortcuts_env() { state.mac_shortcuts=mac_shortcuts; }
        let now=std::time::Instant::now();
        let chrome=Chrome{font:hud::load_font(),scale,state,menu:hud::Menu::default(),net:None,tab_hover:false,tab_down:false,commands:Vec::new(),started:now,last_loading:now-std::time::Duration::from_secs(1),
            title:crate::tr!("正在连接 {name}","Connecting to {name}"),stage:crate::i18n::s("正在连接远端设备…","Contacting the remote device…").into(),labels:Default::default(),menu_cache:None};
        let events=sdl.event_pump()?;let clipboard=video.clipboard();
        let(clipboard_tx,clipboard_requests)=tokio::sync::mpsc::channel(16);
        Ok(Self{cursor:super::cursor::Display::new(),canvas,events,_sdl:sdl,frame:(1920,1080),focused:true,files:false,shortcut_settings:false,mac:false,last_window_size:(1280,720),resize_pending_at:None,follow_quality_pending:false,clipboard,clipboard_dirty:true,clipboard_tx,clipboard_requests,last_frame:None,chrome,key_router:ShortcutRouter::new(),grab_applied:false,routing_active:false,activate_modifiers_pending:false,release_modifiers_pending:false,phys_mods:sdl2::keyboard::Mod::NOMOD,phys_keys:Vec::new(),held_avoid_left:Vec::new(),deferred_events:Vec::new(),replay_job:None,last_prefs_raw})
    }
    pub fn clipboard_bridge(&self)->super::clipboard::Bridge{super::clipboard::Bridge::sdl(self.clipboard_tx.clone())}
    pub fn set_mac(&mut self,mac:bool){
        self.mac=mac;
        if mac && self.follow_quality_pending {
            self.follow_quality_pending=false;
            if !self.chrome.state.follow_remote && self.chrome.state.quality!=4 {
                self.chrome.state.quality=4;
                self.persist_prefs();
            }
        } else if !mac { self.follow_quality_pending=false; }
        if self.grab_applied!=self.wants_keyboard_grab() || self.routing_active!=self.shortcut_routing_active() {
            self.sync_keyboard_grab();
        }
    }
    fn persist_prefs(&mut self){
        hud::save_prefs(&self.chrome.state);
        self.last_prefs_raw=hud::read_prefs_raw();
    }
    /// Reloads external `viewer.json` shortcut changes (from the GTK Settings / configurator window)
    /// without restarting the remote desktop session.
    pub fn reload_shortcut_prefs_if_changed(&mut self)->bool{
        if self.replay_job.is_some() { return false; }
        let raw=hud::read_prefs_raw();
        if raw==self.last_prefs_raw { return false; }
        self.last_prefs_raw=raw.clone();
        let Some(text)=raw.as_deref() else { return false; };
        let Ok(v)=serde_json::from_str::<serde_json::Value>(text) else { return false; };
        let prev_grab=self.chrome.state.grab_keys;
        if !hud::apply_shortcut_prefs(&mut self.chrome.state,&v) { return false; }
        let was_routing=self.routing_active;
        self.chrome.menu_cache=None;
        self.sync_keyboard_grab();
        if was_routing && self.routing_active && self.chrome.state.grab_keys!=prev_grab {
            self.key_router.reset();
            self.held_avoid_left.clear();
            self.release_modifiers_pending=true;
            self.activate_modifiers_pending=true;
        }
        log::info!(
            "Viewer shortcut preferences reloaded: grab_keys={} local={} remote={}",
            self.chrome.state.grab_keys,
            self.chrome.state.local_shortcuts.len(),
            self.chrome.state.remote_shortcuts.len()
        );
        true
    }
    fn sync_cursor(&mut self,state:&super::cursor::State){
        let mouse=self.events.mouse_state();let(x,y)=(mouse.x() as f64,mouse.y() as f64);let v=self.viewport();
        let tab=hud::tab_rect(self.chrome.font.as_ref(),self.canvas.window().size(),self.chrome.scale);
        let active=self.focused&&self.canvas.window().has_mouse_focus()&&!self.chrome.menu.open
            &&x>=v.x&&y>=v.y&&x<v.x+v.width&&y<v.y+v.height
            &&!(self.tab_visible()&&tab.contains(x as f32,y as f32));
        self.cursor.update(state.take(),active);
    }
    fn viewport(&self)->Viewport {
        let window=self.canvas.window().size();
        if !self.chrome.state.one_to_one {return Viewport::fit(window,self.frame)}
        let (w,h)=(self.frame.0 as f64,self.frame.1 as f64);
        Viewport{x:((window.0 as f64-w)/2.).round(),y:((window.1 as f64-h)/2.).round(),width:w,height:h}
    }
    fn poll_clipboard(&mut self){
        // Use the existing SDL window; wl-paste creates a transient toplevel on GNOME every poll.
        while let Ok(request)=self.clipboard_requests.try_recv(){
            use super::clipboard::ClipboardRequest;
            match request {
                ClipboardRequest::Read(reply)=>{
                    if self.clipboard_dirty {log::debug!("Viewer clipboard read: focused={} has_text={}",self.focused,self.clipboard.has_clipboard_text());}
                    let result=if self.focused && std::mem::take(&mut self.clipboard_dirty) && self.clipboard.has_clipboard_text(){read_clipboard()}else{Ok(None)};
                    let _=reply.send(result);
                },
                ClipboardRequest::Write(text,reply)=>{
                    let result=if self.focused {
                        self.clipboard_dirty=true;
                        self.clipboard.set_clipboard_text(&text).map(|()|true).map_err(|_|())
                    }else{Ok(false)};
                    let _=reply.send(result);
                },
            }
        }
    }
    fn has_usable_remote_shortcuts(&self)->bool{
        self.chrome.state.remote_shortcuts.iter().any(|s|s.can_encode_remote_for(self.mac))
    }
    fn shortcut_routing_active(&self)->bool{
        let st=&self.chrome.state;
        if st.grab_keys {!st.local_shortcuts.is_empty()} else {self.has_usable_remote_shortcuts()}
    }
    fn wants_keyboard_grab(&self)->bool{
        self.chrome.state.grab_keys||self.has_usable_remote_shortcuts()
    }
    fn sync_routing_state(&mut self){
        let active=self.shortcut_routing_active();
        if active!=self.routing_active {
            if self.routing_active {
                self.release_modifiers_pending=true;
                self.activate_modifiers_pending=false;
                self.held_avoid_left.clear();
            } else {
                self.activate_modifiers_pending=true;
                self.release_modifiers_pending=false;
            }
            self.routing_active=active;
            self.key_router.reset();
        }
    }
    /// Apply the inhibitor state required by the active keyboard mode and load compositor
    /// shortcuts lazily when local-first needs to replay bound shortcuts.
    fn sync_keyboard_grab(&mut self){
        let want=self.wants_keyboard_grab();
        if want!=self.grab_applied {
            self.canvas.window_mut().set_keyboard_grab(want);
            self.events.pump_events();
            self.grab_applied=want;
            let routing=self.shortcut_routing_active();
            let st=&self.chrome.state;
            log::info!("Keyboard shortcut inhibitor active={want} routing={routing} local={} remote={}", st.local_shortcuts.len(), st.remote_shortcuts.len());
        }
        if self.shortcut_routing_active() {self.key_router.ensure_local_binds();}
        self.sync_routing_state();
    }
    fn finish_injected_replay(&mut self,op:shortcuts::ReplayOp,held_avoid:u8,tap_avoid:u8,prev_submap:String,ok:bool,submap:Option<String>){
        if let Some(submap)=submap {self.key_router.set_active_submap(submap);}
        else if !ok {
            self.key_router.set_active_submap(prev_submap);
            if let shortcuts::ReplayOp::Hold(held)=op {
                self.key_router.cancel_held_release(held);
                if let Some(ev)=held.evdev_key() {self.held_avoid_left.retain(|(k,_)|*k!=ev);}
            }
        }
        let want=self.wants_keyboard_grab();
        self.canvas.window_mut().set_keyboard_grab(want);
        self.grab_applied=want;
        self.events.pump_events();
        let events=poll_events(&mut self.events);
        if ok {
            let (retained,phys_mods)=open_physical_state_with_keys(&self.phys_keys,self.phys_mods,&self.deferred_events,self.key_router.keymap());
            self.deferred_events.extend(filter_replay_events_with_avoid(op,held_avoid,tap_avoid,&retained,phys_mods,events));
        }
        else {self.deferred_events.extend(events);}
        log::debug!("Local shortcut replay: ok={ok}");
    }
    fn deferred_cancels_replay(&self)->bool{
        !self.focused || self.deferred_events.iter().any(|e|matches!(
            e,
            Event::Quit{..}|Event::Window{win_event:WindowEvent::Close|WindowEvent::FocusLost,..}
        ))
    }
    fn cancel_pending_replay(&mut self,job:ReplayJob){
        self.key_router.set_active_submap(job.prev_submap);
        match job.op {
            shortcuts::ReplayOp::Hold(held)=>{
                self.key_router.cancel_held_release(held);
                if let Some(ev)=held.evdev_key() {self.held_avoid_left.retain(|(k,_)|*k!=ev);}
            }
            shortcuts::ReplayOp::Release{held,..}=>shortcuts::release_local_hold(held),
            shortcuts::ReplayOp::Tap(_)=>{}
        }
        let want=self.wants_keyboard_grab();
        self.canvas.window_mut().set_keyboard_grab(want);
        self.grab_applied=want;
    }
    /// Advance a replay worker. During the pre-injection wait the inhibitor is already off, so
    /// poll and defer physical input; while the worker injects, leave SDL events queued.
    fn advance_replay(&mut self)->bool{
        let Some(mut job)=self.replay_job.take() else {return false};
        match job.stage {
            ReplayStage::Wait(until)=>{
                let events=poll_events(&mut self.events);
                self.deferred_events.extend(events);
                self.deferred_events=coalesce_repeat_events(std::mem::take(&mut self.deferred_events));
                if self.deferred_cancels_replay() {
                    self.cancel_pending_replay(job);
                    return false;
                }
                if std::time::Instant::now()<until {
                    self.replay_job=Some(job);
                    return true;
                }
                let (tx,rx)=std::sync::mpsc::channel();
                let (op,tap_avoid,keysyms)=(job.op,job.tap_avoid,job.keysyms);
                let query_submap=self.key_router.tracks_hyprland_submap();
                std::thread::spawn(move||{
                    let ok=shortcuts::execute_replay_op_avoiding(op,tap_avoid,keysyms);
                    let submap=query_submap.then(shortcuts::query_hyprland_submap).flatten();
                    let _=tx.send((ok,submap));
                });
                job.stage=ReplayStage::Inject(rx);
                self.replay_job=Some(job);
                true
            }
            ReplayStage::Inject(rx)=>{
                match rx.try_recv() {
                    Ok((ok,submap))=>{self.finish_injected_replay(job.op,job.held_avoid,job.tap_avoid,job.prev_submap,ok,submap);false}
                    Err(std::sync::mpsc::TryRecvError::Empty)=>{
                        job.stage=ReplayStage::Inject(rx);
                        self.replay_job=Some(job);
                        true
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected)=>{
                        self.finish_injected_replay(job.op,job.held_avoid,job.tap_avoid,job.prev_submap,false,None);
                        false
                    }
                }
            }
        }
    }
    fn update_phys_mods(&mut self,event:&Event){
        step_phys_state_with_keymap(&mut self.phys_keys,&mut self.phys_mods,event,self.key_router.keymap());
    }
    pub fn poll(&mut self,input:&mut Input)->(bool,Vec<serde_json::Value>){
        if self.advance_replay() {return (false,Vec::new())}
        let viewport=self.viewport();
        let mut redraw=false;
        let mut events=std::mem::take(&mut self.deferred_events);
        events.extend(poll_events(&mut self.events));
        let events=coalesce_repeat_events(events);
        let mut messages=Vec::new();
        if std::mem::take(&mut self.release_modifiers_pending) {
            self.key_router.cancel_modifiers(input,&mut messages);
        }
        if std::mem::take(&mut self.activate_modifiers_pending) {
            if self.routing_active && self.focused {
                self.key_router.activate_from_physical_state(&self.phys_keys,self.phys_mods,input,&mut messages);
            } else {
                input.normalize_modifiers_for_router(|_|false);
            }
        }
        let mut forward=Vec::with_capacity(events.len());
        let mut quit=false;
        let mut remaining=events.into_iter();
        while let Some(event)=remaining.next() {
            if matches!(event,Event::ClipboardUpdate{..}|Event::Window{win_event:WindowEvent::FocusGained,..}){self.clipboard_dirty=true;}
            redraw|=needs_redraw(&event);
            match &event {
                Event::Window{win_event:WindowEvent::FocusLost,..}=>{
                    drain_forward_with_keymap(&mut forward,input,viewport,&mut self.focused,&mut self.files,&mut quit,&mut messages,self.key_router.keymap());
                    self.focused=false;
                    self.activate_modifiers_pending=false;
                    self.release_modifiers_pending=false;
                    self.phys_mods=sdl2::keyboard::Mod::NOMOD;
                    self.phys_keys.clear();
                    self.held_avoid_left.clear();
                    self.key_router.reset();
                    messages.extend(input.release_all());
                    continue;
                }
                Event::Window{win_event:WindowEvent::FocusGained,..}=>{
                    drain_forward_with_keymap(&mut forward,input,viewport,&mut self.focused,&mut self.files,&mut quit,&mut messages,self.key_router.keymap());
                    self.focused=true;
                    if self.reload_shortcut_prefs_if_changed() {
                        if std::mem::take(&mut self.release_modifiers_pending) {
                            self.key_router.cancel_modifiers(input,&mut messages);
                        }
                        if std::mem::take(&mut self.activate_modifiers_pending) {
                            if self.routing_active && self.focused {
                                self.key_router.activate_from_physical_state(&self.phys_keys,self.phys_mods,input,&mut messages);
                            } else {
                                input.normalize_modifiers_for_router(|_|false);
                            }
                        }
                        redraw|=self.chrome.menu.open;
                    }
                    self.key_router.refresh_active_submap_fast();
                    continue;
                }
                _=>{}
            }
            let was_key=matches!(event,Event::KeyDown{..}|Event::KeyUp{..});
            if !self.focused && was_key {continue;}
            self.update_phys_mods(&event);
            let was_active=self.routing_active;
            let (consumed,changed)=self.chrome_event(&event);redraw|=changed;
            self.key_router.set_suppress_remote(self.chrome.menu.open);
            let deactivated=std::mem::take(&mut self.release_modifiers_pending);
            let activated_pending=std::mem::take(&mut self.activate_modifiers_pending);
            let active=was_active||self.routing_active;
            if consumed {
                let files_chord=matches!(&event,Event::KeyDown{scancode:Some(sdl2::keyboard::Scancode::F),keymod,repeat:false,..}
                    if keymod.intersects(sdl2::keyboard::Mod::LCTRLMOD|sdl2::keyboard::Mod::RCTRLMOD)
                        && keymod.intersects(sdl2::keyboard::Mod::LALTMOD|sdl2::keyboard::Mod::RALTMOD));
                let activated=(!was_active&&self.routing_active)||activated_pending;
                let closed_keyup=!active&&matches!(event,Event::KeyUp{scancode:Some(_),..});
                if (was_key&&active)||activated||deactivated||closed_keyup||files_chord {
                    drain_forward_with_keymap(&mut forward,input,viewport,&mut self.focused,&mut self.files,&mut quit,&mut messages,self.key_router.keymap());
                    if quit || !self.focused {continue;}
                    if deactivated && !(was_key&&active) {
                        self.key_router.cancel_modifiers(input,&mut messages);
                    }
                    if self.routing_active && (activated || matches!(event,Event::KeyDown{..})) {
                        if activated {
                            self.key_router.activate_from_physical_state(&self.phys_keys,self.phys_mods,input,&mut messages);
                        } else {
                            self.key_router.sync_physical_modifiers(self.phys_mods,input,&mut messages);
                        }
                    }
                    if was_key&&active {match &event {
                        Event::KeyDown{scancode:Some(code),repeat:false,..}=>self.key_router.on_consumed_key(*code,true,input,&mut messages),
                        Event::KeyDown{scancode:Some(_),repeat:true,..}=>self.key_router.cancel_modifiers(input,&mut messages),
                        Event::KeyUp{scancode:Some(code),keymod,..}=>self.key_router.on_consumed_key_with_mod(*code,*keymod,false,input,&mut messages),
                        _=>{}
                    }} else if let Event::KeyUp{scancode:Some(code),keymod,..}=&event {
                        let msg=match shortcuts::mapped_modifier_for_scancode(*code,self.key_router.keymap()) {
                            Some(eff)=>input.release_nonrouted_modifier(*code as i32,eff as i32,keymod.intersects(mod_flag_for_scancode(eff))),
                            None=>input.key_non_modifier(*code as i32,false),
                        };
                        if let Some(m)=msg {messages.push(m);}
                    }
                    if files_chord {messages.extend(input.release_all());}
                }
                continue;
            }
            if was_key&&active {
                drain_forward_with_keymap(&mut forward,input,viewport,&mut self.focused,&mut self.files,&mut quit,&mut messages,self.key_router.keymap());
                if quit || !self.focused {continue;}
                {
                    let Window{key_router,canvas,chrome,events,replay_job,phys_keys,phys_mods,held_avoid_left,..}=&mut *self;
                    let state=&chrome.state;
                    let prev_submap=key_router.active_submap.clone();
                    let keymap=key_router.keymap();
                    let cur_avoid=avoid_left_for_physical_state(phys_keys,*phys_mods);
                    let mut replay=|op:shortcuts::ReplayOp|{
                        let held_avoid=match op {
                            shortcuts::ReplayOp::Hold(held)=>{
                                if let Some(ev)=held.evdev_key() {
                                    held_avoid_left.retain(|(k,_)|*k!=ev);
                                    held_avoid_left.push((ev,cur_avoid));
                                }
                                cur_avoid
                            }
                            shortcuts::ReplayOp::Release{held,..}=>{
                                held.evdev_key()
                                    .and_then(|ev|held_avoid_left.iter().position(|(k,_)|*k==ev).map(|i|held_avoid_left.remove(i).1))
                                    .unwrap_or(cur_avoid)
                            }
                            shortcuts::ReplayOp::Tap(_)=>cur_avoid,
                        };
                        start_local_replay(canvas,events,replay_job,op,held_avoid,cur_avoid,shortcuts::replay_keysyms_for_keymap(op.chord(),keymap),prev_submap.clone())
                    };
                    match &event {
                        Event::KeyDown{scancode:Some(code),keymod,repeat,..}=>key_router.handle_key_down_op(*code,*keymod,*repeat,state.grab_keys,
                            &state.local_shortcuts,&state.remote_shortcuts,input,&mut messages,&mut replay),
                        Event::KeyUp{scancode:Some(code),keymod,..}=>key_router.handle_key_up_with_mod_op(*code,*keymod,state.grab_keys,true,input,&mut messages,&mut replay),
                        _=>{}
                    }
                }
                if self.replay_job.is_some() {
                    self.deferred_events.extend(remaining.by_ref());
                    if self.deferred_cancels_replay() {
                        if let Some(job)=self.replay_job.take() {self.cancel_pending_replay(job);}
                        remaining=std::mem::take(&mut self.deferred_events).into_iter();
                        continue;
                    }
                    break;
                }
            } else {
                let pointer_flush=matches!(event,Event::MouseButtonDown{..}|Event::MouseButtonUp{..}|Event::MouseWheel{..})
                    || matches!(event,Event::MouseMotion{..})&&input.pointer_held();
                if self.focused&&!was_key&&pointer_flush {
                    if active {
                        if self.key_router.needs_pointer_flush(input,self.chrome.state.grab_keys) {
                            drain_forward_with_keymap(&mut forward,input,viewport,&mut self.focused,&mut self.files,&mut quit,&mut messages,self.key_router.keymap());
                            if self.focused && !quit {
                                self.key_router.flush_before_pointer(input,&mut messages,self.chrome.state.grab_keys);
                            }
                        }
                    } else if !self.chrome.menu.open && self.needs_inactive_pointer_flush(input) {
                        drain_forward_with_keymap(&mut forward,input,viewport,&mut self.focused,&mut self.files,&mut quit,&mut messages,self.key_router.keymap());
                        if self.focused && !quit {
                            self.flush_inactive_modifiers_before_pointer(input,&mut messages);
                        }
                    }
                }
                forward.push(event);
            }
        }
        drain_forward_with_keymap(&mut forward,input,viewport,&mut self.focused,&mut self.files,&mut quit,&mut messages,self.key_router.keymap());
        if self.routing_active && self.focused && !self.chrome.menu.open {
            self.key_router.flush_expired(input,&mut messages,self.chrome.state.grab_keys);
        }
        let size=self.canvas.window().size();
        if size.0>0 && size.1>0 {
            if size!=self.last_window_size {
                self.last_window_size=size;
                // While the remote resolution follows this window, wait for the resize to settle
                // (interactive drags change the window size every few frames) and send the final
                // size once; `run` also deduplicates the resulting field list.
                self.resize_pending_at=if self.chrome.state.follow_remote { None } else { Some(std::time::Instant::now()) };
            } else if self.resize_pending_at.is_some_and(|t| t.elapsed()>=std::time::Duration::from_millis(150)) {
                self.resize_pending_at=None;
                self.chrome.commands.push(hud::Command::FollowLocalResize);
            }
        }
        // A compositor resize (tiling, maximize) leaves the surface without a buffer of the new size
        // until the next frame; a static remote desktop sends none, so repaint the last frame now.
        if redraw {if let Some(frame)=self.last_frame.take(){
            log::debug!("Viewer window resized: {:?}",self.canvas.window().size());
            if let Err(e)=self.draw(&frame){log::warn!("Viewer redraw failed: {e}");}
            self.last_frame=Some(frame);
        }else{self.loading_frame(true);}}
        (quit,input.rewrite_mac_shortcuts(messages))
    }
    fn needs_inactive_pointer_flush(&self,input:&Input)->bool{
        use sdl2::keyboard::{Mod as M,Scancode as S};
        if !input.enabled() {return false}
        let allow_super=self.chrome.state.grab_keys;
        let keymap=self.key_router.keymap();
        for &phys in &self.phys_keys {
            if let Some(eff)=shortcuts::mapped_modifier_for_scancode(phys,keymap) {
                if !allow_super && matches!(eff,S::LGui|S::RGui) {continue;}
                if !input.physical_held(phys as i32) {return true}
            }
        }
        for (scan,flag) in [
            (S::LCtrl,M::LCTRLMOD),(S::LShift,M::LSHIFTMOD),(S::LAlt,M::LALTMOD),(S::LGui,M::LGUIMOD),
            (S::RCtrl,M::RCTRLMOD),(S::RShift,M::RSHIFTMOD),(S::RAlt,M::RALTMOD),(S::RGui,M::RGUIMOD),
        ] {
            if !allow_super && matches!(scan,S::LGui|S::RGui) {continue;}
            if self.phys_mods.contains(flag) && !input.modifier_held(scan as i32) {return true}
        }
        false
    }
    fn flush_inactive_modifiers_before_pointer(&self,input:&mut Input,out:&mut Vec<serde_json::Value>){
        use sdl2::keyboard::{Mod as M,Scancode as S};
        if !input.enabled() {return}
        let allow_super=self.chrome.state.grab_keys;
        let keymap=self.key_router.keymap();
        for &phys in &self.phys_keys {
            if let Some(eff)=shortcuts::mapped_modifier_for_scancode(phys,keymap) {
                if !allow_super && matches!(eff,S::LGui|S::RGui) {continue;}
                if let Some(m)=input.press_nonrouted_modifier(phys as i32,eff as i32) {out.push(m);}
            }
        }
        for (scan,flag) in [
            (S::LCtrl,M::LCTRLMOD),(S::LShift,M::LSHIFTMOD),(S::LAlt,M::LALTMOD),(S::LGui,M::LGUIMOD),
            (S::RCtrl,M::RCTRLMOD),(S::RShift,M::RSHIFTMOD),(S::RAlt,M::RALTMOD),(S::RGui,M::RGUIMOD),
        ] {
            if !allow_super && matches!(scan,S::LGui|S::RGui) {continue;}
            if self.phys_mods.contains(flag) && !input.modifier_held(scan as i32) {
                if let Some(m)=input.press_synthetic_modifier(scan as i32) {out.push(m);}
            }
        }
    }
    /// Menu, hotkeys and the control tab. Returns (consumed, needs redraw).
    fn chrome_event(&mut self,event:&Event)->(bool,bool){
        use sdl2::keyboard::{Mod,Scancode};
        let size=self.canvas.window().size();let scale=self.chrome.scale;
        let tab=hud::tab_rect(self.chrome.font.as_ref(),size,scale);
        let tab_visible=self.tab_visible();
        if let Event::KeyDown{scancode:Some(code),keymod,repeat,..}=event {
            let chord=keymod.intersects(Mod::LCTRLMOD|Mod::RCTRLMOD)&&keymod.intersects(Mod::LALTMOD|Mod::RALTMOD);
            let command=match code {
                Scancode::M=>Some(None),
                Scancode::F=>Some(Some(hud::Command::Files)),
                Scancode::G=>Some(Some(hud::Command::Stats(!self.chrome.state.stats))),
                Scancode::K=>Some(Some(hud::Command::GrabKeys(!self.chrome.state.grab_keys))),
                Scancode::Return=>Some(Some(hud::Command::Fullscreen)),
                _=>None
            };
            if chord { if let Some(command)=command {
                if !repeat {
                    let _=self.reload_shortcut_prefs_if_changed();
                    let command=if *code==Scancode::K {Some(hud::Command::GrabKeys(!self.chrome.state.grab_keys))} else {command};
                    match command {None=>self.chrome.menu.open^=true,Some(c)=>self.command(c)}
                }
                return (true,true)
            }}
            if self.chrome.menu.open {
                if *code==Scancode::Escape && shortcuts::mods_from_sdl(*keymod)==0 {
                    self.chrome.menu.open=false;
                    return (true,true);
                }
                if !self.shortcut_routing_active() {return (true,true)}
            }
            // Local-first keeps Linux system shortcuts on the local desktop. Bound shortcuts are
            // consumed by the compositor before they reach us; also drop unbound ones so they are
            // never sent to the remote host. Key-up still passes through to release forwarded keys.
            if !self.shortcut_routing_active() && !self.chrome.state.grab_keys && is_linux_system_shortcut_with_keymap(*code,*keymod,self.key_router.keymap()) {return (true,false)}
        }
        if !self.chrome.menu.open {
            return match *event {
                Event::MouseMotion{x,y,..}=>{let h=tab_visible&&tab.contains(x as f32,y as f32);let changed=h!=self.chrome.tab_hover;self.chrome.tab_hover=h;(false,changed)},
                Event::MouseButtonDown{x,y,mouse_btn:MouseButton::Left,..} if tab_visible&&tab.contains(x as f32,y as f32)=>{self.chrome.menu.open=true;self.chrome.tab_down=true;(true,true)},
                Event::MouseButtonUp{mouse_btn:MouseButton::Left,..} if self.chrome.tab_down=>{self.chrome.tab_down=false;(true,false)},
                _=>(false,false),
            }
        }
        let lay=hud::layout(self.chrome.font.as_ref(),&self.chrome.state,&self.chrome.menu,scale);let origin=self.menu_origin(&lay);
        let hit=|x:i32,y:i32|->Option<hud::Hit>{
            let (lx,ly)=(x as f32-origin.0,y as f32-origin.1);
            if tab.contains(x as f32,y as f32) {return Some(hud::Hit::Tab)}
            if !lay.panels.iter().any(|p|p.contains(lx,ly)) {return None}
            Some(lay.items.iter().find(|(r,_)|r.contains(lx,ly)).map_or(hud::Hit::Panel,|(_,h)|*h))
        };
        match *event {
            Event::MouseMotion{x,y,..}=>{
                if self.chrome.menu.dragging { if let Some((a,len))=slider(&lay) {self.command(hud::Command::Volume(hud::slider_value(x as f32-origin.0,a,len)));} return (true,true) }
                let h=hit(x,y);
                if let Some(hud::Hit::Category(i))=h { if hud::category_command(i).is_none() {self.chrome.menu.category=i;} }
                let changed=h!=self.chrome.menu.hover;self.chrome.menu.hover=h;(true,changed)
            },
            Event::MouseButtonDown{x,y,mouse_btn:MouseButton::Left,..}=>{
                match hit(x,y) {
                    None|Some(hud::Hit::Tab)=>{self.chrome.menu.open=false;self.chrome.tab_down=true},
                    Some(hud::Hit::Category(i))=>match hud::category_command(i) {Some(c)=>{self.chrome.menu.open=false;self.command(c)},None=>self.chrome.menu.category=i},
                    Some(hud::Hit::Option(c,i))=>if let Some(command)=hud::option_command(&self.chrome.state,c,i) {
                        if matches!(command,hud::Command::Files|hud::Command::ShortcutSettings) {self.chrome.menu.open=false;}
                        self.command(command);
                    },
                    Some(hud::Hit::Slider(a,len))=>{self.chrome.menu.dragging=true;self.command(hud::Command::Volume(hud::slider_value(x as f32-origin.0,a,len)))},
                    Some(hud::Hit::Panel)=>{},
                }
                (true,true)
            },
            Event::MouseButtonUp{..}=>{self.chrome.tab_down=false;if std::mem::take(&mut self.chrome.menu.dragging){let _=self.reload_shortcut_prefs_if_changed();self.persist_prefs();}(true,true)},
            Event::KeyUp{..} if !self.shortcut_routing_active()=>(true,false),
            Event::MouseButtonDown{..}|Event::MouseWheel{..}|Event::TextInput{..}=>(true,false),
            _=>(false,false),
        }
    }
    /// Local effects happen here; remote ones are drained by `run` through `take_commands`.
    fn command(&mut self,command:hud::Command){
        if matches!(command,
            hud::Command::Quality(_)|hud::Command::Fps(_)|hud::Command::Chroma(_)|hud::Command::FollowRemote(_)
            |hud::Command::OneToOne(_)|hud::Command::Stats(_)|hud::Command::HideTab(_)
            |hud::Command::GrabKeys(_)|hud::Command::MacShortcuts(_)|hud::Command::FollowNaturalScroll(_)
            |hud::Command::DecodeMode(_)|hud::Command::CodecPref(_)
        ) {
            let _=self.reload_shortcut_prefs_if_changed();
        }
        let mut resync_grab=false;
        let mut should_persist=false;
        {
            let st=&mut self.chrome.state;
            match command {
                hud::Command::Quality(q)=>{st.quality=q;self.follow_quality_pending=false;should_persist=true}, hud::Command::Fps(f)=>{st.fps=f;should_persist=true},
                hud::Command::Chroma(c)=>{st.chroma=c;should_persist=true},
                hud::Command::FollowRemote(b)=>{
                    st.follow_remote=b;
                    self.resize_pending_at=None;
                    // Official Mac hosts require 原画 to keep the requested resolution; reflect the
                    // effective quality in the HUD and saved prefs instead of overriding only on wire.
                    // Before platform detection, defer the override so a later explicit quality choice
                    // made while loading is not overwritten; `set_mac` applies it in command order.
                    if b { self.follow_quality_pending=false; }
                    else if self.mac { st.quality=4; self.follow_quality_pending=false; should_persist=true; }
                    else { self.follow_quality_pending=true; }
                }, hud::Command::FollowLocalResize=>{},
                hud::Command::Volume(v)=>st.volume=v,
                hud::Command::AutoLock(b)=>st.auto_lock=b, hud::Command::HostMute(b)=>st.host_mute=b, hud::Command::Watch(b)=>st.watch=b,
                hud::Command::OneToOne(b)=>{st.one_to_one=b;should_persist=true},
                hud::Command::Stats(b)=>{st.stats=b;should_persist=true},
                hud::Command::HideTab(b)=>{st.hide_tab=b;should_persist=true},
                hud::Command::GrabKeys(b)=>{st.grab_keys=b;should_persist=true;resync_grab=true},
                hud::Command::MacShortcuts(b)=>{st.mac_shortcuts=b;should_persist=true},
                hud::Command::ShortcutSettings=>self.shortcut_settings=true,
                hud::Command::FollowNaturalScroll(b)=>{st.follow_natural_scroll=b;should_persist=true},
                hud::Command::Screen(_)=>{},
                hud::Command::DecodeMode(m)=>{st.decode_mode=m;should_persist=true},
                hud::Command::CodecPref(c)=>{st.codec_pref=c;should_persist=true},
                hud::Command::Fullscreen=>{
                    st.fullscreen^=true;let mode=if st.fullscreen{sdl2::video::FullscreenType::Desktop}else{sdl2::video::FullscreenType::Off};
                    let _=self.canvas.window_mut().set_fullscreen(mode);
                },
                hud::Command::Files=>self.files=true,
                hud::Command::Disconnect=>{},
            }
        }
        if should_persist {self.persist_prefs();}
        if resync_grab {self.sync_keyboard_grab();}
        self.chrome.commands.push(command);
    }
    pub fn take_commands(&mut self)->Vec<hud::Command>{std::mem::take(&mut self.chrome.commands)}
    /// The host starts every session at the official defaults; repeat the saved choices that differ.
    pub fn restore_remote_settings(&mut self){
        let(st,d)=(&self.chrome.state,hud::State::default());let c=&mut self.chrome.commands;
        if st.quality!=d.quality {c.push(hud::Command::Quality(st.quality));}
        if st.fps!=d.fps {c.push(hud::Command::Fps(st.fps));}
        if st.chroma!=d.chroma {c.push(hud::Command::Chroma(st.chroma));}
    }
    pub fn state(&self)->&hud::State{&self.chrome.state}
    /// The host's ScreenSources message is a live inventory; it is not a saved preference.
    pub fn set_screens(&mut self,src:Option<&super::rtc::ScreenSources>)->bool{
        let choices=screen_choices(src);
        let current=src.and_then(|s|u32::try_from(s.current_id).ok());
        if self.chrome.state.screens==choices&&self.chrome.state.current_screen==current {return false}
        self.chrome.state.screens=choices;self.chrome.state.current_screen=current;true
    }
    pub fn set_decode_mode_supported(&mut self,supported:bool){self.chrome.state.decode_mode_supported=supported;}
    pub fn sync_chroma(&mut self,chroma:u32){if chroma!=0 {self.chrome.state.chroma=chroma;}}
    pub fn set_stage(&mut self,stage:&str){self.chrome.stage=stage.into();}
    pub fn window_size(&self)->(u32,u32){self.canvas.window().size()}
    pub fn has_picture(&self)->bool{self.last_frame.is_some()}
    pub fn set_net(&mut self,net:hud::NetStats){
        let show=self.chrome.state.stats;let changed=self.chrome.net.as_ref()!=Some(&net);
        self.chrome.net=Some(net);
        if show && changed {self.redraw();}
    }
    fn tab_visible(&self)->bool{!(self.chrome.state.fullscreen&&self.chrome.state.hide_tab)||self.chrome.menu.open}
    fn menu_layout(&self)->(hud::Layer,hud::Layout){hud::menu_layer(self.chrome.font.as_ref(),&self.chrome.state,&self.chrome.menu,self.chrome.scale)}
    fn menu_origin(&self,lay:&hud::Layout)->(f32,f32){
        let size=self.canvas.window().size();
        // The category list sits centered under the tab; the cascade card grows to its right.
        let shadow=14.*self.chrome.scale;let main=lay.panels.first().map_or(lay.w,|p|p.w);
        (((size.0 as f32-main)/2.-shadow).max(-shadow).min(size.0 as f32-lay.w+shadow).round(),(hud::TAB_H*self.chrome.scale+4.-shadow).round())
    }
    pub fn redraw(&mut self){
        if let Some(frame)=self.last_frame.take(){if let Err(e)=self.draw(&frame){log::warn!("Viewer redraw failed: {e}");}self.last_frame=Some(frame);}
        else {self.loading_frame(true);}
    }
    fn blit(&mut self,layer:&hud::Layer,x:i32,y:i32)->Result<(),String>{
        let creator=self.canvas.texture_creator();
        let mut t=creator.create_texture_streaming(PixelFormatEnum::RGBA32,layer.w,layer.h).map_err(|_|"Texture creation failed")?;
        t.set_blend_mode(sdl2::render::BlendMode::Blend);
        t.update(None,&layer.px,layer.w as usize*4).map_err(|_|"Texture update failed")?;
        self.canvas.copy(&t,None,Some(Rect::new(x,y,layer.w,layer.h)))
    }
    fn label(&mut self,text:&str,size:f32,color:hud::Rgba)->hud::Layer{
        let key=(text.to_owned(),size.to_bits(),u32::from_le_bytes(color));
        if self.chrome.labels.len()>64 {self.chrome.labels.clear();}
        let font=self.chrome.font.as_ref();
        let layer=self.chrome.labels.entry(key).or_insert_with(||hud::label_layer(font,text,size,color));
        hud::Layer{w:layer.w,h:layer.h,px:layer.px.clone()}
    }
    /// Network panel, control tab and menu over the picture.
    fn draw_chrome(&mut self)->Result<(),String>{
        let size=self.canvas.window().size();let scale=self.chrome.scale;
        if self.chrome.state.stats { if let Some(net)=self.chrome.net.clone() {
            let layer=hud::stats_layer(self.chrome.font.as_ref(),&hud::stats_lines(&net),scale);
            self.blit(&layer,size.0 as i32-layer.w as i32-(12.*scale) as i32,size.1 as i32-layer.h as i32-(12.*scale) as i32)?;
        }}
        if self.tab_visible() {
            let r=hud::tab_rect(self.chrome.font.as_ref(),size,scale);
            let layer=hud::tab_layer(self.chrome.font.as_ref(),scale,self.chrome.tab_hover||self.chrome.menu.open);
            self.blit(&layer,r.x.round() as i32,0)?;
        }
        if self.chrome.menu.open {
            // Rasterizing the menu is costly; reuse it until what it shows changes.
            let c=&self.chrome;
            let cached=matches!(&c.menu_cache,Some((st,m,sc,_)) if *st==c.state&&*m==c.menu&&*sc==c.scale);
            if !cached {let (layer,_)=self.menu_layout();self.chrome.menu_cache=Some((self.chrome.state.clone(),self.chrome.menu.clone(),scale,layer));}
            let lay=hud::layout(self.chrome.font.as_ref(),&self.chrome.state,&self.chrome.menu,scale);let o=self.menu_origin(&lay);
            let (st,m,sc,layer)=self.chrome.menu_cache.take().expect("menu cached above");
            let r=self.blit(&layer,o.0 as i32,o.1 as i32);
            self.chrome.menu_cache=Some((st,m,sc,layer));r?;
        }
        Ok(())
    }
    /// Animated "connecting" screen until the first remote picture; throttled to ~60 fps.
    pub fn loading_frame(&mut self,force:bool){
        let now=std::time::Instant::now();
        if !force && now.duration_since(self.chrome.last_loading)<std::time::Duration::from_millis(16) {return}
        self.chrome.last_loading=now;
        let size=self.canvas.window().size();let scale=self.chrome.scale;
        self.canvas.set_draw_color(LOADING_BG);self.canvas.clear();
        let t=now.duration_since(self.chrome.started).as_secs_f32();
        let spin=hud::spinner(t,(56.*scale) as u32);
        let cy=size.1 as i32/2-(40.*scale) as i32;
        let _=self.blit(&spin,(size.0 as i32-spin.w as i32)/2,cy-spin.h as i32/2);
        let (title,stage)=(self.chrome.title.clone(),self.chrome.stage.clone());
        let a=self.label(&title,20.*scale,[240,242,245,255]);
        let _=self.blit(&a,(size.0 as i32-a.w as i32)/2,cy+(48.*scale) as i32);
        // The stage line breathes gently so a long wait still looks alive.
        let alpha=(170.+60.*(t*2.2).sin()) as u8;
        let b=self.label(&stage,14.*scale,[160,166,176,255]);
        let mut b2=b;for p in b2.px.chunks_exact_mut(4){p[3]=(u16::from(p[3])*u16::from(alpha)/255) as u8;}
        let _=self.blit(&b2,(size.0 as i32-b2.w as i32)/2,cy+(84.*scale) as i32);
        if self.chrome.menu.open||self.tab_visible() {let _=self.draw_chrome();}
        self.canvas.present();
    }
    fn draw(&mut self,frame:&Frame)->Result<(),String>{
        // Pad bars belong to the decoded canvas, not the remote picture: viewport and input use the
        // content aspect, and only the content sub-rectangle of the texture is drawn.
        let content=frame.content.unwrap_or((frame.width,frame.height));
        self.frame=content;let v=self.viewport();let creator=self.canvas.texture_creator();
        let mut texture=creator.create_texture_streaming(PixelFormatEnum::RGB24,frame.width,frame.height).map_err(|_|"Texture creation failed")?;
        texture.update(None,&frame.rgb,frame.width as usize*3).map_err(|_|"Texture update failed")?;
        self.canvas.set_draw_color(sdl2::pixels::Color::BLACK);self.canvas.clear();
        let src=super::input::content_rect((frame.width,frame.height),content)
            .map(|(x,y,w,h)|Rect::new(x.round() as i32,y.round() as i32,w.round().max(1.) as u32,h.round().max(1.) as u32));
        self.canvas.copy(&texture,src,Some(Rect::new(v.x.round() as i32,v.y.round() as i32,v.width.round().max(1.) as u32,v.height.round().max(1.) as u32)))?;
        drop(texture);self.draw_chrome()?;self.canvas.present();Ok(())
    }
}
/// On Wayland SDL draws its title bar through libdecor; the GTK plugin calls GTK3 from SDL's thread
/// while the tool windows run gtk_main on theirs, and the two crash in GTK's style code (SIGSEGV on
/// closing the file window). Offer libdecor only its cairo plugin unless the user chose a directory.
#[cfg(uu_gtk)]
fn cairo_decorations(){
    if std::env::var_os("LIBDECOR_PLUGIN_DIR").is_some() {return}
    let Some(cairo)=["/usr/lib64/libdecor/plugins-1","/usr/lib/x86_64-linux-gnu/libdecor/plugins-1","/usr/lib/libdecor/plugins-1"]
        .iter().map(|d|std::path::Path::new(d).join("libdecor-cairo.so")).find(|p|p.exists()) else {return};
    let dir=std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir,std::path::PathBuf::from).join("uuremote-libdecor");
    let link=dir.join("libdecor-cairo.so");
    if std::fs::create_dir_all(&dir).is_ok() && (link.exists() || std::os::unix::fs::symlink(&cairo,&link).is_ok()) {
        std::env::set_var("LIBDECOR_PLUGIN_DIR",&dir);
    }
}
const LOADING_BG:sdl2::pixels::Color=sdl2::pixels::Color::RGB(17,19,24);
/// sdl2 0.37 transmutes every event type into its `SDL_EventType` enum, which is undefined
/// behaviour for a type SDL 2 does not define (an abort with debug checks). sdl2-compat on SDL3
/// delivers such types (e.g. 0x207), so drop them before the crate converts the event.
fn poll_events(_pump:&mut sdl2::EventPump)->Vec<Event>{
    let mut events=Vec::new();
    loop{
        let mut raw=std::mem::MaybeUninit::<sdl2::sys::SDL_Event>::uninit();
        // SAFETY: the pump proves SDL events are initialised on this thread; SDL_PollEvent fills the event when it returns 1.
        if unsafe{sdl2::sys::SDL_PollEvent(raw.as_mut_ptr())}!=1 {return events}
        let raw=unsafe{raw.assume_init()};
        if sdl2_event_type(unsafe{raw.type_}) {events.push(Event::from_ll(raw));}
    }
}
/// The values of sdl2-sys 0.37 `SDL_EventType`.
fn sdl2_event_type(t:u32)->bool{
    matches!(t,0|0x100..=0x107|0x150|0x200|0x201|0x300..=0x305|0x400..=0x403|0x600..=0x607|0x650..=0x659|0x700..=0x702
        |0x800..=0x802|0x900|0x1000..=0x1003|0x1100|0x1101|0x1200|0x2000|0x2001|0x7F00|0x8000|0xFFFF)
}
fn slider(lay:&hud::Layout)->Option<(f32,f32)>{lay.items.iter().find_map(|(_,h)|match h{hud::Hit::Slider(a,len)=>Some((*a,*len)),_=>None})}
/// Runs `fut` while the window shows the loading animation; closing the window cancels it.
pub async fn loading<T>(window:Option<&mut Window>,stage:&str,fut:impl std::future::Future<Output=T>)->Result<T,String>{
    let Some(window)=window else {return Ok(fut.await)};
    window.set_stage(stage);
    tokio::pin!(fut);
    let mut tick=tokio::time::interval(std::time::Duration::from_millis(16));
    loop {tokio::select!{
        value=&mut fut=>return Ok(value),
        _=tick.tick()=>{
            for event in poll_events(&mut window.events) {
                if matches!(event,Event::Quit{..}|Event::Window{win_event:WindowEvent::Close,..}) {return Err("Viewer window closed".into())}
                let _=window.chrome_event(&event);
            }
            window.loading_frame(false);
        },
    }}
}
fn clipboard_text(bytes:&[u8])->Option<String>{
    if bytes.len()>super::clipboard::MAX_TEXT{return None}
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}
fn read_clipboard()->Result<Option<String>,()>{
    // SDL2 0.37's String wrapper panics on invalid UTF-8; validate native bytes before copying.
    // SDL still acquires the selection synchronously; the bridge timeout cannot interrupt it.
    unsafe{
        let data=sdl2::sys::SDL_GetClipboardText();
        if data.is_null(){return Err(())}
        let length=libc::strnlen(data,super::clipboard::MAX_TEXT+1);
        let text=clipboard_text(std::slice::from_raw_parts(data.cast::<u8>(),length));
        sdl2::sys::SDL_free(data.cast());Ok(text)
    }
}
fn avoid_left_for_physical_state(phys_keys:&[sdl2::keyboard::Scancode],phys_mods:sdl2::keyboard::Mod)->u8{
    use sdl2::keyboard::{Mod as M,Scancode as S};
    let mut mask=0;
    for (bit,left,right,lflag,rflag) in [
        (shortcuts::MOD_CTRL,S::LCtrl,S::RCtrl,M::LCTRLMOD,M::RCTRLMOD),
        (shortcuts::MOD_ALT,S::LAlt,S::RAlt,M::LALTMOD,M::RALTMOD),
        (shortcuts::MOD_SHIFT,S::LShift,S::RShift,M::LSHIFTMOD,M::RSHIFTMOD),
        (shortcuts::MOD_SUPER,S::LGui,S::RGui,M::LGUIMOD,M::RGUIMOD),
    ] {
        let has_left=phys_keys.contains(&left)||(!phys_keys.contains(&right)&&phys_mods.contains(lflag)&&!phys_mods.contains(rflag));
        let has_right=phys_keys.contains(&right)||(phys_mods.contains(rflag)&&!phys_keys.contains(&left));
        if has_left && !has_right { mask|=bit; }
    }
    mask
}
/// Start replaying a local compositor chord on a worker thread: the run loop keeps ticking
/// (sending input heartbeats) while the inhibitor is temporarily dropped.
fn start_local_replay(canvas:&mut sdl2::render::Canvas<sdl2::video::Window>,pump:&mut sdl2::EventPump,
                      job:&mut Option<ReplayJob>,op:shortcuts::ReplayOp,held_avoid:u8,tap_avoid:u8,
                      keysyms:(u32,u32),prev_submap:String)->bool{
    canvas.window_mut().set_keyboard_grab(false);
    pump.pump_events();
    *job=Some(ReplayJob{op,held_avoid,tap_avoid,keysyms,prev_submap,stage:ReplayStage::Wait(std::time::Instant::now()+std::time::Duration::from_millis(40))});
    true
}
fn step_phys_state_with_keymap(
    phys_keys:&mut Vec<sdl2::keyboard::Scancode>,
    mods:&mut sdl2::keyboard::Mod,
    event:&Event,
    keymap:fn(sdl2::keyboard::Scancode)->i32,
){
    let mask=phys_mod_mask();
    match event {
        Event::Quit{..}|Event::Window{win_event:WindowEvent::Close|WindowEvent::FocusLost,..}=>{
            phys_keys.clear();
            *mods=sdl2::keyboard::Mod::NOMOD;
        }
        Event::KeyDown{scancode,keymod,..}=>{
            if let Some(code)=scancode {
                if !phys_keys.contains(code) {phys_keys.push(*code);}
            }
            let own=scancode.map_or(sdl2::keyboard::Mod::NOMOD,|c|scancode_mod_flag_with_keymap(c,keymap));
            if own.is_empty() {*mods=*keymod&mask;}
            else if keymod.is_empty() {mods.insert(own);}
            else {*mods=(*keymod&mask)|own;}
        }
        Event::KeyUp{scancode:Some(code),keymod,..}=>{
            phys_keys.retain(|c|c!=code);
            let own=scancode_mod_flag_with_keymap(*code,keymap);
            if own.is_empty() {
                *mods=(*keymod&mask)|phys_keys.iter().fold(sdl2::keyboard::Mod::NOMOD,|acc,&k|acc|scancode_mod_flag_with_keymap(k,keymap));
            } else if !keymod.intersects(own) && !phys_keys.iter().any(|&k|scancode_mod_flag_with_keymap(k,keymap)==own) {
                mods.remove(own);
            } else {
                mods.insert(own);
            }
            *mods|=*keymod&mask;
        }
        _=>{}
    }
}
fn step_phys_mods(mods:&mut sdl2::keyboard::Mod,event:&Event){
    let mask=phys_mod_mask();
    match event {
        Event::Quit{..}|Event::Window{win_event:WindowEvent::Close|WindowEvent::FocusLost,..}=>*mods=sdl2::keyboard::Mod::NOMOD,
        Event::KeyDown{scancode,keymod,..}=>{
            let own=scancode.map_or(sdl2::keyboard::Mod::NOMOD,scancode_mod_flag);
            if own.is_empty() {*mods=*keymod&mask;}
            else if keymod.is_empty() {mods.insert(own);}
            else {*mods=(*keymod&mask)|own;}
        }
        Event::KeyUp{scancode:Some(code),..}=>mods.remove(scancode_mod_flag(*code)),
        _=>{}
    }
}
fn scancodes_from_phys_mods(mods:sdl2::keyboard::Mod)->Vec<sdl2::keyboard::Scancode>{
    use sdl2::keyboard::{Mod as M,Scancode as S};
    let mut out=Vec::new();
    for (flag,scan) in [
        (M::LCTRLMOD,S::LCtrl),(M::RCTRLMOD,S::RCtrl),
        (M::LALTMOD,S::LAlt),(M::RALTMOD,S::RAlt),
        (M::LSHIFTMOD,S::LShift),(M::RSHIFTMOD,S::RShift),
        (M::LGUIMOD,S::LGui),(M::RGUIMOD,S::RGui),
    ] {
        if mods.intersects(flag) { out.push(scan); }
    }
    out
}
fn open_physical_state_with_keys(
    phys_keys:&[sdl2::keyboard::Scancode],
    mut mods:sdl2::keyboard::Mod,
    events:&[Event],
    keymap:fn(sdl2::keyboard::Scancode)->i32,
)->(Vec<sdl2::keyboard::Scancode>,sdl2::keyboard::Mod){
    let mut open=phys_keys.to_vec();
    for sc in scancodes_from_phys_mods(mods) {
        let flag=mod_flag_for_scancode(sc);
        if !open.iter().any(|&k|scancode_mod_flag_with_keymap(k,keymap)==flag) && !open.contains(&sc) {
            open.push(sc);
        }
    }
    for event in events {
        step_phys_state_with_keymap(&mut open,&mut mods,event,keymap);
        if let Event::KeyDown{repeat:false,..}=event {
            let cur_mods=mods;
            open.retain(|c|{let f=scancode_mod_flag_with_keymap(*c,keymap);f.is_empty()||cur_mods.intersects(f)});
            for sc in scancodes_from_phys_mods(cur_mods) {
                let flag=mod_flag_for_scancode(sc);
                if !open.iter().any(|&k|scancode_mod_flag_with_keymap(k,keymap)==flag) && !open.contains(&sc) {
                    open.push(sc);
                }
            }
        }
    }
    (open,mods)
}
fn open_physical_state(mods:sdl2::keyboard::Mod,events:&[Event])->(Vec<sdl2::keyboard::Scancode>,sdl2::keyboard::Mod){
    open_physical_state_with_keys(&[],mods,events,shortcuts::active_keycode_for_scancode)
}
fn open_physical_downs(events:&[Event])->Vec<sdl2::keyboard::Scancode>{
    open_physical_state(sdl2::keyboard::Mod::NOMOD,events).0
}
fn filter_replay_events(op:shortcuts::ReplayOp,events:impl IntoIterator<Item=Event>)->Vec<Event>{
    filter_replay_events_with_retained(op,&[],events)
}
fn replay_prefix_mods_match(mod_seq:&[sdl2::keyboard::Scancode],step:usize,keymod:sdl2::keyboard::Mod,allowed_mods:u8)->bool{
    let mut acc=0u8;
    for &scan in &mod_seq[..=step] {
        acc|=shortcuts::modifier_bit(scan).unwrap_or(0);
    }
    let mods=shortcuts::mods_from_sdl(keymod);
    (mods&!allowed_mods)==0 && (mods&acc)==acc
}
enum StagedReplayEvent {
    Down{step:usize,code:sdl2::keyboard::Scancode,repeat:bool,ev:Event},
    Up{code:sdl2::keyboard::Scancode,ev:Event},
    Other(Event),
}
fn flush_staged_replay(
    staged:&mut Vec<StagedReplayEvent>,
    physical_down:&mut Vec<sdl2::keyboard::Scancode>,
    phys_mods:&mut sdl2::keyboard::Mod,
    kept:&mut Vec<Event>,
){
    for item in staged.drain(..) {
        match item {
            StagedReplayEvent::Down{code,repeat,ev,..}=>{
                step_phys_mods(phys_mods,&ev);
                if !repeat && !physical_down.contains(&code) {
                    physical_down.push(code);
                }
                kept.push(ev);
            }
            StagedReplayEvent::Up{code,ev}=>{
                step_phys_mods(phys_mods,&ev);
                if let Some(pos)=physical_down.iter().position(|c|*c==code) {
                    physical_down.swap_remove(pos);
                }
                kept.push(ev);
            }
            StagedReplayEvent::Other(ev)=>{
                step_phys_mods(phys_mods,&ev);
                kept.push(ev);
            }
        }
    }
}
fn keep_staged_other_events(
    staged:&mut Vec<StagedReplayEvent>,
    phys_mods:&mut sdl2::keyboard::Mod,
    kept:&mut Vec<Event>,
){
    for item in staged.drain(..) {
        if let StagedReplayEvent::Other(ev)=item {
            step_phys_mods(phys_mods,&ev);
            kept.push(ev);
        }
    }
}
fn is_virtual_echo_release(
    chord:Shortcut,
    code:sdl2::keyboard::Scancode,
    keymod:sdl2::keyboard::Mod,
    phys_mods:sdl2::keyboard::Mod,
    tail:&[Event],
)->bool{
    for next in tail {
        match next {
            Event::KeyDown{scancode:Some(c),repeat:false,..} if *c==code=>break,
            Event::KeyUp{scancode:Some(c),..} if *c==code=>return true,
            _=>{}
        }
    }
    let self_bit=shortcuts::modifier_bit(code).unwrap_or(0);
    let virt_base=chord.mods&!self_bit;
    let phys_base=shortcuts::mods_from_sdl(phys_mods)&!self_bit;
    let up_base=shortcuts::mods_from_sdl(keymod)&!self_bit;
    if code==chord.key {
        virt_base!=phys_base && up_base==virt_base
    } else {
        up_base!=phys_base && (up_base&!virt_base)==0 && (virt_base==0 || up_base!=0)
    }
}
fn is_virtual_hold_release(
    held:Shortcut,
    code:sdl2::keyboard::Scancode,
    keymod:sdl2::keyboard::Mod,
    phys_mods:sdl2::keyboard::Mod,
    physical_down:&[sdl2::keyboard::Scancode],
    preseeded_hold_up:&[sdl2::keyboard::Scancode],
    tail:&[Event],
)->bool{
    for next in tail {
        match next {
            Event::KeyDown{scancode:Some(c),repeat:false,..} if *c==code=>break,
            Event::KeyUp{scancode:Some(c),..} if *c==code=>return true,
            _=>{}
        }
    }
    let companion=preseeded_hold_up.iter().any(|other|{
        if *other==code || physical_down.contains(other) {return false;}
        for next in tail {
            match next {
                Event::KeyDown{scancode:Some(c),repeat:false,..} if c==other=>return false,
                Event::KeyUp{scancode:Some(c),..} if c==other=>return true,
                _=>{}
            }
        }
        false
    });
    if companion {return true;}
    let self_bit=shortcuts::modifier_bit(code).unwrap_or(0);
    let virt_base=held.mods&!self_bit;
    let phys_base=shortcuts::mods_from_sdl(phys_mods)&!self_bit;
    let up_base=shortcuts::mods_from_sdl(keymod)&!self_bit;
    if code==held.key {
        virt_base!=phys_base && up_base==virt_base
    } else {
        up_base!=phys_base && (up_base&!virt_base)==0 && (virt_base==0 || up_base!=0)
    }
}
fn filter_replay_events_with_retained(op:shortcuts::ReplayOp,initial_retained:&[sdl2::keyboard::Scancode],
                                      events:impl IntoIterator<Item=Event>)->Vec<Event>{
    let mut mods=sdl2::keyboard::Mod::NOMOD;
    for &code in initial_retained { mods.insert(scancode_mod_flag(code)); }
    filter_replay_events_with_state(op,initial_retained,mods,events)
}
fn filter_replay_events_with_state(op:shortcuts::ReplayOp,initial_retained:&[sdl2::keyboard::Scancode],
                                   phys_mods:sdl2::keyboard::Mod,
                                   events:impl IntoIterator<Item=Event>)->Vec<Event>{
    let avoid=avoid_left_for_physical_state(initial_retained,phys_mods);
    filter_replay_events_with_avoid(op,avoid,avoid,initial_retained,phys_mods,events)
}
fn filter_replay_events_with_avoid(op:shortcuts::ReplayOp,held_avoid:u8,tap_avoid:u8,
                                   initial_retained:&[sdl2::keyboard::Scancode],
                                   mut phys_mods:sdl2::keyboard::Mod,
                                   events:impl IntoIterator<Item=Event>)->Vec<Event>{
    let events:Vec<Event>=events.into_iter().collect();
    let chord=op.chord();
    let mod_seq=shortcuts::replay_injected_modifier_scancodes_avoiding(chord,tap_avoid);
    let allowed_mods=chord.mods|shortcuts::modifier_bit(chord.key).unwrap_or(0);
    let mut echoed_replay_up=Vec::with_capacity(5);
    let mut preseeded_hold_up=Vec::with_capacity(5);
    let mut staged:Vec<StagedReplayEvent>=Vec::new();
    let mut staged_full=false;
    let mut physical_down=initial_retained.to_vec();
    for sc in scancodes_from_phys_mods(phys_mods) {
        let flag=mod_flag_for_scancode(sc);
        if !physical_down.iter().any(|&k|scancode_mod_flag(k)==flag) && !physical_down.contains(&sc) {
            physical_down.push(sc);
        }
    }
    if let shortcuts::ReplayOp::Release{held,..}=op {
        preseeded_hold_up.extend(shortcuts::replay_injected_scancodes_avoiding(held,held_avoid));
    }
    let allow_down=!matches!(op,shortcuts::ReplayOp::Release{held,chord} if held==chord);
    let allow_up=!matches!(op,shortcuts::ReplayOp::Hold(_));
    let mut replay_done=false;
    let mut kept=Vec::with_capacity(events.len());
    for idx in 0..events.len() {
        let event=events[idx].clone();
        if allow_down && !replay_done {
            let has_staged_ups=staged.iter().any(|i|matches!(i,StagedReplayEvent::Up{..}));
            match &event {
                Event::KeyDown{scancode:Some(code),keymod,repeat,..} if !has_staged_ups=>{
                    if *code==chord.key && shortcuts::is_replay_generated_key_avoiding(chord,tap_avoid,*code,*keymod) {
                        for item in staged.drain(..) {
                            match item {
                                StagedReplayEvent::Down{code:sc,..}=>if allow_up { echoed_replay_up.push(sc); },
                                StagedReplayEvent::Up{..}=>{}
                                StagedReplayEvent::Other(ev)=>{
                                    step_phys_mods(&mut phys_mods,&ev);
                                    kept.push(ev);
                                }
                            }
                        }
                        if allow_up { echoed_replay_up.push(*code); }
                        staged_full=false;
                        replay_done=true;
                        continue;
                    }
                    let min_step=staged.iter().rev().find_map(|i|match i{
                        StagedReplayEvent::Down{step,..}=>Some(step+1),
                        _=>None,
                    }).unwrap_or(0);
                    if let Some(rel)=mod_seq.get(min_step..).and_then(|s|s.iter().position(|c|c==code)) {
                        let step=min_step+rel;
                        if replay_prefix_mods_match(&mod_seq,step,*keymod,allowed_mods) {
                            staged_full|=shortcuts::is_replay_generated_key_avoiding(chord,tap_avoid,*code,*keymod);
                            staged.push(StagedReplayEvent::Down{step,code:*code,repeat:*repeat,ev:event});
                            continue;
                        }
                    }
                }
                Event::KeyUp{scancode:Some(code),..}
                    if !staged.is_empty() && allow_up && staged_full
                        && staged.iter().filter(|i|matches!(i,StagedReplayEvent::Down{..})).count()==mod_seq.len()
                        && staged.iter().any(|i|matches!(i,StagedReplayEvent::Down{code:sc,..} if sc==code))
                        && !staged.iter().any(|i|matches!(i,StagedReplayEvent::Up{code:sc,..} if sc==code))=>
                {
                    staged.push(StagedReplayEvent::Up{code:*code,ev:event});
                    let down_cnt=staged.iter().filter(|i|matches!(i,StagedReplayEvent::Down{..})).count();
                    let up_cnt=staged.iter().filter(|i|matches!(i,StagedReplayEvent::Up{..})).count();
                    if up_cnt==down_cnt {
                        keep_staged_other_events(&mut staged,&mut phys_mods,&mut kept);
                        staged_full=false;
                        replay_done=true;
                    }
                    continue;
                }
                _ if !staged.is_empty()
                    && !matches!(event,
                        Event::KeyDown{..}|Event::KeyUp{..}
                        |Event::Quit{..}|Event::Window{win_event:WindowEvent::Close|WindowEvent::FocusLost,..}
                    )=>
                {
                    staged.push(StagedReplayEvent::Other(event));
                    continue;
                }
                _=>{}
            }
        }
        if !staged.is_empty() {
            flush_staged_replay(&mut staged,&mut physical_down,&mut phys_mods,&mut kept);
            staged_full=false;
        }
        match &event {
            Event::KeyDown{scancode:Some(code),repeat:false,..}=>{
                if !physical_down.contains(code) {
                    physical_down.push(*code);
                }
            }
            Event::KeyUp{scancode:Some(code),keymod,..}=>{
                let in_phys=physical_down.iter().position(|c|c==code);
                if allow_up {
                    if let Some(pos)=echoed_replay_up.iter().position(|c|c==code) {
                        if let Some(p)=in_phys {
                            if is_virtual_echo_release(chord,*code,*keymod,phys_mods,&events[idx+1..]) {
                                echoed_replay_up.swap_remove(pos);
                                if *code!=chord.key {
                                    echoed_replay_up.retain(|c|*c!=chord.key);
                                }
                                continue;
                            }
                            physical_down.swap_remove(p);
                            echoed_replay_up.swap_remove(pos);
                            if let Some(h)=preseeded_hold_up.iter().position(|c|c==code) {
                                preseeded_hold_up.swap_remove(h);
                            }
                        } else {
                            echoed_replay_up.swap_remove(pos);
                            if *code!=chord.key {
                                echoed_replay_up.retain(|c|*c!=chord.key);
                            }
                            continue;
                        }
                    } else if let Some(h)=preseeded_hold_up.iter().position(|c|c==code) {
                        let held=match op {shortcuts::ReplayOp::Release{held,..}=>held,_=>chord};
                        if let Some(p)=in_phys {
                            if is_virtual_hold_release(held,*code,*keymod,phys_mods,&physical_down,&preseeded_hold_up,&events[idx+1..]) {
                                preseeded_hold_up.swap_remove(h);
                                if *code!=held.key {
                                    preseeded_hold_up.retain(|c|*c!=held.key);
                                }
                                continue;
                            }
                            physical_down.swap_remove(p);
                            preseeded_hold_up.swap_remove(h);
                        } else {
                            preseeded_hold_up.swap_remove(h);
                            if *code!=held.key {
                                preseeded_hold_up.retain(|c|*c!=held.key);
                            }
                            continue;
                        }
                    } else if let Some(p)=in_phys {
                        physical_down.swap_remove(p);
                    }
                } else if let Some(p)=in_phys {
                    physical_down.swap_remove(p);
                }
            }
            _=>{}
        }
        step_phys_mods(&mut phys_mods,&event);
        kept.push(event);
    }
    let down_cnt=staged.iter().filter(|i|matches!(i,StagedReplayEvent::Down{..})).count();
    let has_up=staged.iter().any(|i|matches!(i,StagedReplayEvent::Up{..}));
    if !allow_up && staged_full && down_cnt==mod_seq.len() && !has_up {
        keep_staged_other_events(&mut staged,&mut phys_mods,&mut kept);
    } else {
        flush_staged_replay(&mut staged,&mut physical_down,&mut phys_mods,&mut kept);
    }
    kept
}
fn coalesce_repeat_events(events:Vec<Event>)->Vec<Event>{
    if !events.iter().any(|e|matches!(e,Event::KeyDown{repeat:true,..})) {return events}
    let mut kept_rev=Vec::with_capacity(events.len());
    let mut seen_repeat=Vec::<sdl2::keyboard::Scancode>::new();
    let mut cancelled_repeat=Vec::<sdl2::keyboard::Scancode>::new();
    let mut cancel_all=false;
    for event in events.into_iter().rev() {
        match &event {
            Event::Quit{..}|Event::Window{win_event:WindowEvent::Close|WindowEvent::FocusLost,..}=>{
                cancel_all=true;
            }
            Event::KeyUp{scancode:Some(code),..}=>{
                if !cancelled_repeat.contains(code) {cancelled_repeat.push(*code);}
                seen_repeat.retain(|c|c!=code);
            }
            Event::KeyDown{scancode:Some(code),repeat:false,..}=>{
                cancelled_repeat.retain(|c|c!=code);
                seen_repeat.retain(|c|c!=code);
            }
            Event::KeyDown{scancode:Some(code),repeat:true,..}=>{
                if cancel_all || cancelled_repeat.contains(code) || seen_repeat.contains(code) {
                    continue;
                }
                seen_repeat.push(*code);
            }
            _=>{}
        }
        kept_rev.push(event);
    }
    let mut fresh_press=Vec::<sdl2::keyboard::Scancode>::new();
    let mut out=Vec::with_capacity(kept_rev.len());
    for event in kept_rev.into_iter().rev() {
        match &event {
            Event::KeyDown{scancode:Some(code),repeat:false,..}=>{
                if !fresh_press.contains(code) {fresh_press.push(*code);}
            }
            Event::KeyUp{scancode:Some(code),..}=>fresh_press.retain(|c|c!=code),
            Event::KeyDown{scancode:Some(code),repeat:true,..} if fresh_press.contains(code)=>continue,
            _=>{}
        }
        out.push(event);
    }
    out
}
fn is_motion_message(m:&serde_json::Value)->bool{
    m.get("action").and_then(serde_json::Value::as_str)==Some("mouse_move_absolute")
}
fn push_coalesced_message(messages:&mut Vec<serde_json::Value>,m:serde_json::Value){
    if is_motion_message(&m) && messages.last().is_some_and(is_motion_message) {messages.pop();}
    messages.push(m);
}
fn drain_forward_with_keymap(
    forward:&mut Vec<Event>,
    input:&mut Input,
    viewport:Viewport,
    focused:&mut bool,
    files:&mut bool,
    quit:&mut bool,
    messages:&mut Vec<serde_json::Value>,
    keymap:fn(sdl2::keyboard::Scancode)->i32,
){
    if forward.is_empty(){return}
    let(q,m)=translate_actions_with_keymap(std::mem::take(forward),input,viewport,focused,files,keymap);
    *quit|=q;
    for msg in m {push_coalesced_message(messages,msg);}
}
fn translate(events:impl IntoIterator<Item=Event>,input:&mut Input,viewport:Viewport,focused:&mut bool)->(bool,Vec<serde_json::Value>){
    translate_actions(events,input,viewport,focused,&mut false)
}
fn translate_actions(events:impl IntoIterator<Item=Event>,input:&mut Input,viewport:Viewport,focused:&mut bool,files:&mut bool)->(bool,Vec<serde_json::Value>){
    translate_actions_with_keymap(events,input,viewport,focused,files,shortcuts::active_keycode_for_scancode)
}
fn translate_actions_with_keymap(
    events:impl IntoIterator<Item=Event>,
    input:&mut Input,
    viewport:Viewport,
    focused:&mut bool,
    files:&mut bool,
    keymap:fn(sdl2::keyboard::Scancode)->i32,
)->(bool,Vec<serde_json::Value>){
        let mut messages=Vec::new();let mut quit=false;
        for event in events{
            let message=match event {
                Event::Quit{..}|Event::Window{win_event:WindowEvent::Close,..}=>{quit=true;messages.extend(input.release_all());None},
                Event::Window{win_event:WindowEvent::FocusLost,..}=>{*focused=false;messages.extend(input.release_all());None},
                Event::Window{win_event:WindowEvent::FocusGained,..}=>{*focused=true;None},
                Event::KeyDown{scancode:Some(sdl2::keyboard::Scancode::F),keymod,repeat,..}
                    if *focused && keymod.intersects(sdl2::keyboard::Mod::LCTRLMOD|sdl2::keyboard::Mod::RCTRLMOD)
                        && keymod.intersects(sdl2::keyboard::Mod::LALTMOD|sdl2::keyboard::Mod::RALTMOD)=>{
                            if !repeat{*files=true;messages.extend(input.release_all());}None
                        },
                _ if !*focused || !input.enabled()=>None,
                Event::KeyDown{scancode:Some(s),keymod,repeat:false,..}=>{
                    // FocusLost releases remote keys, while a modifier may remain physically held.
                    // SDL_Keysym.mod is the event-time snapshot: restore it before the next key,
                    // without querying the final state of a whole polled batch or typing text.
                    match shortcuts::mapped_modifier_for_scancode(s,keymap) {
                        Some(eff)=>input.press_nonrouted_modifier(s as i32,eff as i32),
                        None=>{
                            messages.extend(sync_modifiers(input,keymod));
                            input.key_non_modifier(s as i32,true)
                        }
                    }
                },
                Event::KeyDown{scancode:Some(s),repeat:true,..}=>{
                    match shortcuts::mapped_modifier_for_scancode(s,keymap) {
                        Some(_)=>None,
                        None=>input.key_repeat(s as i32),
                    }
                },
                Event::KeyUp{scancode:Some(s),keymod,..}=>{
                    match shortcuts::mapped_modifier_for_scancode(s,keymap) {
                        Some(eff)=>input.release_nonrouted_modifier(s as i32,eff as i32,keymod.intersects(mod_flag_for_scancode(eff))),
                        None=>input.key_non_modifier(s as i32,false),
                    }
                },
                Event::MouseMotion{x,y,..}=>viewport.motion(x as f64,y as f64),
                Event::MouseButtonDown{mouse_btn,..}=>button(mouse_btn).and_then(|b|input.button(b,true)),
                Event::MouseButtonUp{mouse_btn,..}=>button(mouse_btn).and_then(|b|input.button(b,false)),
                Event::MouseWheel{x,y,precise_x,precise_y,direction,..}=>{
                    let(dx,dy)=if precise_x!=0.||precise_y!=0.{(f64::from(precise_x),f64::from(precise_y))}else{(f64::from(x),f64::from(y))};
                    input.scroll(dx,dy,direction==sdl2::mouse::MouseWheelDirection::Flipped)
                },
                _=>None,
            };if let Some(m)=message{
                // Several motions in one poll: only the newest position matters. Sending each one
                // queues a drag behind itself on a slow (relayed) path; clicks keep their order.
                push_coalesced_message(&mut messages,m);
            }
        } (quit,messages)
}

fn sync_modifiers(input:&mut Input,keymod:sdl2::keyboard::Mod)->Vec<serde_json::Value>{
    use sdl2::keyboard::Mod as M;
    let modifiers=[(224,M::LCTRLMOD),(225,M::LSHIFTMOD),(226,M::LALTMOD),(227,M::LGUIMOD),
        (228,M::RCTRLMOD),(229,M::RSHIFTMOD),(230,M::RALTMOD),(231,M::RGUIMOD)];
    let mut out=Vec::new();
    // Release stale modifiers before pressing new ones. Input deduplicates transitions.
    // Caps/Num/Scroll Lock and MODE are not physical held modifiers.
    for down in [false,true]{for (scan,flag) in modifiers{
        if keymod.contains(flag)==down{out.extend(input.sync_modifier(scan,down));}
    }}out
}

fn needs_redraw(event:&Event)->bool{
    matches!(event,Event::Window{win_event:WindowEvent::SizeChanged(..)|WindowEvent::Resized(..)|WindowEvent::Exposed|WindowEvent::Maximized|WindowEvent::Restored,..})
}
fn button(b:MouseButton)->Option<i32>{match b{MouseButton::Left=>Some(1),MouseButton::Right=>Some(2),MouseButton::Middle=>Some(16),_=>None}}
impl FrameSink for Window {
    fn present(&mut self,frame:&Frame)->Result<(),String>{
        self.last_frame=Some(Frame{width:frame.width,height:frame.height,rgb:frame.rgb.clone(),content:frame.content});
        self.draw(frame)
    }
}
fn log_follow_local_request(ww:u32, hh:u32, fields:&[(u32,u64)]) {
    // Field numbers only: field 4 carries the remote screen id.
    let numbers:Vec<u32>=fields.iter().map(|(field,_)| *field).collect();
    log::info!("Viewer follow-local request: window={}x{} fields={:?}", ww, hh, numbers);
}
fn follow_local_fields(mac:bool, quality:u64, screens:Option<&super::rtc::ScreenSources>, ww:u32, hh:u32)->Vec<(u32,u64)> {
    let (w,h)=(u64::from(ww&!1),u64::from(hh&!1));
    let mut fields=if mac {
        // Official Mac hosts require a screen id and a size they advertise (logical + pixel):
        if let Some((screen_id,r))=screens.and_then(|s|super::rtc::select_resolution(s,w,h)) {
            let (pw,ph)=if r.pixel_width>0 && r.pixel_height>0 {(r.pixel_width,r.pixel_height)} else {(r.width,r.height)};
            let mut f=vec![(5,u64::from(r.width)),(6,u64::from(r.height)),(10,4),(16,u64::from(pw)),(17,u64::from(ph))];
            if screen_id!=0 { f.push((4,u64::from(screen_id))); }
            f
        } else { vec![(5,w),(6,h),(10,2),(16,w),(17,h)] }
    } else {
        // Other hosts keep accepting the window size directly. In particular the project's X11
        // host advertises only the resized desktop after a mode change, so selecting from that
        // shrinking inventory would prevent the window from ever growing back. Still name the
        // advertised current screen: without field 4 a live Wayland host interprets screen 0
        // and a plain resize would switch back to a replugged connector 0.
        let mut f=vec![(5,w),(6,h),(10,2),(16,w),(17,h)];
        if let Some(id)=screens.and_then(|src|u32::try_from(src.current_id).ok()
            .filter(|id|src.screens.iter().any(|s|s.id==*id))) {
            f.push((4,u64::from(id)));
        }
        f
    };
    if mac {
        // 原画 keeps the requested resolution; 自动/HD caps the Mac stream back to 1080p/1440p.
        fields.push((2,quality));
    }
    fields
}
fn screen_choices(src:Option<&super::rtc::ScreenSources>)->Vec<hud::ScreenChoice>{
    src.map(|s|s.screens.iter().map(|i|hud::ScreenChoice{id:i.id,name:i.display_name.chars().filter(|c|!c.is_control()).take(120).collect(),primary:i.primary}).collect()).unwrap_or_default()
}
fn screen_sources_with_pending(screens:Option<super::rtc::ScreenSources>,pending:Option<u32>)->Option<super::rtc::ScreenSources>{
    match pending {
        Some(id)=>{let mut screens=screens?;if screens.screens.iter().any(|s|s.id==id) {if let Ok(id)=i32::try_from(id) {screens.current_id=id;}}Some(screens)},
        None=>screens,
    }
}
/// A setting-only CaptureSettingRequest (quality/FPS/chroma/follow-remote) must name the
/// current or still-pending screen: a native multi-screen host treats an omitted field 4 as
/// output 0 and would switch back there.
fn with_screen_target(mut fields:Vec<(u32,u64)>,screens:Option<&super::rtc::ScreenSources>,pending:Option<u32>)->Vec<(u32,u64)>{
    if fields.iter().any(|(field,_)|*field==4) {return fields}
    let target=pending.or_else(||{let s=screens?;let id=u32::try_from(s.current_id).ok()?;s.screens.iter().any(|x|x.id==id).then_some(id)});
    if let Some(id)=target {fields.push((4,u64::from(id)));}
    fields
}
/// Apply CaptureSettingResponse outcomes for the pending screen switch. A matching success only
/// confirms that request (ScreenSources may lag); a matching rejection clears the target.
fn note_screen_switch_response(pending_screen:&mut Option<u32>,pending_screen_seq:&mut Option<u64>,confirmed:&mut bool,responses:&[(u64,bool)])->bool{
    let Some(seq)=*pending_screen_seq else {return false};
    if let Some((_,rejected))=responses.iter().find(|(id,_)|*id==seq) {
        if *rejected {*pending_screen=None;*pending_screen_seq=None;*confirmed=false;true} else {*confirmed=true;false}
    } else {false}
}
/// Only a successful response for this very request lets an observed screen match clear it.
/// Before that, ScreenSources can still describe the screen from before the request.
fn screen_target_confirmed(pending_screen:Option<u32>,confirmed:bool,screens:Option<&super::rtc::ScreenSources>)->bool{
    confirmed&&pending_screen.is_some_and(|id|screens.is_some_and(|s|i32::try_from(id).is_ok_and(|id|s.current_id==id)))
}
/// CaptureSettingRequest for a deliberate screen switch. Field 4 is the host's screen id; a
/// Windows/Linux host otherwise keeps the current window-size selection, and a live Wayland host
/// resets a prior custom size on switch. Rebuild the same size request for the chosen screen.
fn screen_switch_fields(mac:bool,quality:u64,follow_remote:bool,screens:Option<&super::rtc::ScreenSources>,id:u32,ww:u32,hh:u32)->Option<Vec<(u32,u64)>>{
    let screens=screens?;
    if !screens.screens.iter().any(|s|s.id==id) {return None}
    if follow_remote {return Some(vec![(4,u64::from(id)),(10,3)])}
    let mut target=screens.clone();target.current_id=i32::try_from(id).ok()?;
    let mut fields=follow_local_fields(mac,quality,Some(&target),ww,hh);
    if !fields.iter().any(|(field,_)|*field==4) {fields.push((4,u64::from(id)));}
    Some(fields)
}
/// A decode-mode switch before the first picture has no decoder state to discard and no
/// reference chain to protect: arming KeyGate would drop the host's initial SPS/PPS before
/// remember_parameter_sets() can cache them. Only re-arm after a picture was shown.
fn arm_decode_mode_switch(desktop:&super::desktop::Desktop,gate:&mut super::desktop::KeyGate,has_picture:bool) {
    if has_picture {desktop.reset.store(true,std::sync::atomic::Ordering::Release);gate.arm();}
    desktop.pli.store(true,std::sync::atomic::Ordering::Release);
}
pub async fn run(session:&mut Session,window:&mut Window,decoder:&mut dyn super::desktop::Decoder,view_only:bool,device:&str)->Result<(),String>{
    #[cfg(uu_gtk)]
    let mut files:Option<tokio::task::JoinHandle<Result<(),String>>>=None;
    #[cfg(uu_gtk)]
    let mut shortcut_ui:Option<super::shortcut_ui::StandaloneChild>=None;
    let(tx,mut commands)=tokio::sync::mpsc::channel::<Command>(8);
    if std::env::var("UU_VIEWER_COMMANDS").as_deref()==Ok("1") {
        std::thread::spawn(move||{
            use std::io::Read;
            let mut input=std::io::stdin().lock();let mut line=Vec::new();let mut byte=[0];
            while input.read(&mut byte).ok()==Some(1){
                if byte[0]==b'\n'{
                    let cmd=match line.as_slice(){b"files"=>Some(Command::Files),b"type"=>Some(Command::Type),_=>None};
                    line.clear();
                    if let Some(cmd)=cmd { if tx.blocking_send(cmd).is_err(){break} }
                }
                else if line.len()<32{line.push(byte[0]);}else{break}
            }
        });
    }else{drop(tx);}
    let(type_tx,mut type_rx)=tokio::sync::mpsc::channel::<super::type_ipc::PendingType>(4);
    let type_ipc=match super::type_ipc::Server::bind(device).await {
        Ok(server)=>{
            log::info!("Type IPC ready for device key {}", &super::type_ipc::device_key(device)[..12]);
            Some(tokio::spawn(async move { server.run(type_tx).await; }))
        }
        Err(e)=>{ log::warn!("Type IPC not started: {e}"); None }
    };
    let mut native_gamepad=if super::native_gamepad::enabled(){
        if window.mac{return Err(crate::i18n::s("原生手柄实验仅支持 Windows/Linux 被控端","Native gamepad experiment requires a Windows or Linux host").into())}
        Some(super::native_gamepad::NativeGamepad::new(&window._sdl,session.peer.rumble.clone())?)
    }else{None};
    let mut command_open=true;let mut requested=false;let mut type_requested=false;let mut restored=false;
    let mut last_follow_local:Option<Vec<(u32,u64)>>=None;
    let mut pending_screen:Option<u32>=None;
    let mut pending_screen_seq:Option<u64>=None;
    let mut pending_screen_confirmed=false;
    let mut type_job:Option<TypeJob>=None;
    let mut terminate=tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).map_err(|_|"Cannot watch termination")?;
    let mut audio=super::audio::Playback::new(&window._sdl,session.peer.audio.clone());
    let mut input=Input::new(view_only);input.set_mac(window.mac);input.set_follow_natural_scroll(window.state().follow_natural_scroll);let _=input.set_mac_shortcuts(window.state().mac_shortcuts);
    let mut tick=tokio::time::interval(std::time::Duration::from_millis(8));
    let mut heartbeat=super::input::heartbeat_interval();
    let mut stats_tick=tokio::time::interval(std::time::Duration::from_secs(1));
    let deadline=tokio::time::sleep(std::time::Duration::from_secs(30));tokio::pin!(deadline);
    window.set_stage(crate::i18n::s("正在传输画面…","Waiting for the remote picture…"));
    if let Err(e)=decoder.set_decode_mode(window.state().decode_mode) { log::warn!("Viewer decode mode switch failed: {e}"); }
    if let Some(playback)=audio.as_mut(){playback.volume=window.state().volume;}
    window.sync_keyboard_grab();
    let started=std::time::Instant::now();let mut seq=3_000_000u64;
    let mut last=(0u64,0u64,0u64,0u64,std::time::Instant::now());
    let mut codec_name="--";
    let mut decode_hw:Option<bool>=None;
    // After a local drop the decoder has no reference picture; P-frames would only smear blocks.
    let mut key_gate=super::desktop::KeyGate::new();
    let mut next_thumb=std::time::Instant::now()+std::time::Duration::from_secs(5);
    let mut startup=super::desktop::StartupRecovery::default();
    // A session whose CONTROL channel never opened cannot show a picture: the host starts the
    // track only after the echo handshake. `StartupRecovery` ignores that case on purpose,
    // so it is tracked separately here.
    let mut control_recovery=super::desktop::ControlRecovery::default();
    // How long the CONTROL channel may stay closed. Measured with the official macOS host it
    // can take 10-20 s, and the picture appears right after it opens, so the limit is generous.
    let control_wait=std::env::var("UU_VIEWER_CONTROL_WAIT_MS").ok().and_then(|v|v.parse().ok()).unwrap_or(30_000u64);
    let result=async {
        loop {tokio::select!{
            command=commands.recv(),if command_open=>{
                match command {
                    Some(Command::Files)=>{requested=true},
                    Some(Command::Type)=>{type_requested=true},
                    None=>{command_open=false},
                }
            },
            pending=type_rx.recv()=>{
                if let Some(mut pending)=pending {
                    if type_job.is_some() {
                        let _=pending.reply.send(super::type_ipc::TypeResponse{ok:false,events:0,chars:0,snapshot:None,error:Some("Secure input busy".into())});
                    } else {
                        let mut snapshot_create_new=false;
                        if pending.request.snapshot.as_ref().map_or(true, |s| s.is_empty()) {
                            if let Ok(path)=super::type_ipc::default_snapshot_path(device) {
                                pending.request.snapshot=Some(path.display().to_string());
                                snapshot_create_new=true;
                            }
                        }
                        match start_type_job(pending, window.mac, input.enabled(), snapshot_create_new) {
                            Ok(job)=>type_job=Some(job),
                            Err(())=>{},
                        }
                    }
                }
            },
            _=terminate.recv()=>return Ok(()),
            _=tokio::signal::ctrl_c()=>return Ok(()),
            result=session.step()=>result?,
            _=&mut deadline,if !session.peer.observed.echo_received.load(std::sync::atomic::Ordering::Acquire)=>return Err("CONTROL echo timed out".into()),
            _=heartbeat.tick()=>{
                if input.enabled() && session.peer.ready(super::rtc::ReadyPolicy::EchoOnly,false){session.peer.send_input(&Input::heartbeat()).await?;}
            },
            _=stats_tick.tick()=>{
                #[cfg(uu_gtk)]
                if shortcut_ui.as_mut().is_some_and(super::shortcut_ui::StandaloneChild::reap_if_exited) {
                    shortcut_ui=None;
                }
                if window.reload_shortcut_prefs_if_changed() && window.chrome.menu.open {
                    window.redraw();
                }
                let o=&session.peer.observed;let s=&super::desktop::STATS;let r=std::sync::atomic::Ordering::Relaxed;
                log::info!("Viewer desktop stats: control_open={} echo={} media_packets={} access_units={} presented={} decode_errors={}",
                    o.control_open.load(r),o.echo_received.load(r),o.media_packets.load(r),s[0].load(r),s[1].load(r),s[2].load(r));
                if startup.stalled(std::time::Instant::now(),o.control_open.load(r)&&o.echo_received.load(r),o.video_received.load(r),decoder.missing_startup_parameters(),window.has_picture()) {
                    return Err(super::desktop::STARTUP_PARAMETERS_MISSING.into());
                }
                // The CONTROL channel never opened: no echo, and therefore no track on the host.
                // The missing startup parameters above are a consequence of it, so this has to be
                // checked separately or it is never reached.
                if control_recovery.stalled(std::time::Instant::now(),o.control_open.load(r),window.has_picture(),std::time::Duration::from_millis(control_wait)) {
                    log::warn!("CONTROL channel still closed after {control_wait} ms");
                    return Err(super::desktop::CONTROL_STAYS_CLOSED.into());
                }
                // Network-status panel: per-second deltas of local counters plus the selected ICE pair.
                let now=(s[1].load(r),o.media_bytes.load(r),o.video_received.load(r),o.video_expected.load(r),std::time::Instant::now());
                let secs=now.4.duration_since(last.4).as_secs_f64().max(0.2);
                let expected=now.3.saturating_sub(last.3);let lost=expected.saturating_sub(now.2.saturating_sub(last.2));
                let (rtt_ms,route)=session.peer.route().await;
                if std::env::var("UU_VIEWER_DIAGNOSTICS").as_deref()==Ok("1") {super::desktop::diagnose_report();log::info!("DIAG network route={} rtt_ms={:?} video_received={} video_expected={}",route,rtt_ms,now.2,now.3);}
                window.sync_chroma(o.chroma.load(r));
                let size=window.last_frame.as_ref().map_or((0,0),|f|f.content.unwrap_or((f.width,f.height)));
                decode_hw=Some(decoder.hardware_active());
                window.set_net(hud::NetStats{elapsed:started.elapsed().as_secs(),route,fps:((now.0-last.0) as f64/secs).round() as u32,
                    kbps:(now.1-last.1) as f64*8./1000./secs,rtt_ms,loss:if expected>0 {lost as f64*100./expected as f64} else {0.},size,
                    codec:codec_name,chroma:window.state().chroma,decode_hw});
                last=now;
                if std::time::Instant::now()>=next_thumb { if let Some(frame)=window.last_frame.as_ref() {
                    if let Err(e)=super::thumbs::save(device,frame){log::debug!("Viewer thumbnail not saved: {e}");}
                    next_thumb=std::time::Instant::now()+std::time::Duration::from_secs(30);
                }}
            },
            _=tick.tick()=>{
                if audio.as_mut().is_some_and(|playback|playback.pump().is_err()) {
                    log::warn!("Viewer audio playback stopped");if let Some(playback)=audio.take(){playback.close().await;}
                }
                let observed_screens=session.peer.observed.screens.lock().ok().and_then(|s|s.clone());
                if window.set_screens(observed_screens.as_ref()) {window.redraw();}
                let responses:Vec<(u64,bool)>=session.peer.observed.capture_setting_responses.lock().map(|mut q|std::mem::take(&mut *q)).unwrap_or_default();
                if note_screen_switch_response(&mut pending_screen,&mut pending_screen_seq,&mut pending_screen_confirmed,&responses) {log::info!("Viewer screen switch rejected by host: cleared pending screen");}
                if screen_target_confirmed(pending_screen,pending_screen_confirmed,observed_screens.as_ref()) {pending_screen=None;pending_screen_seq=None;pending_screen_confirmed=false;}
                if pending_screen.is_some_and(|id| observed_screens.as_ref().is_some_and(|s|!s.screens.iter().any(|x|x.id==id))) {pending_screen=None;pending_screen_seq=None;pending_screen_confirmed=false;}
                let (quit,mut messages)=window.poll(&mut input);
                window.sync_cursor(&session.peer.cursor);
                if !window.has_picture() {window.loading_frame(false);}
                if !restored && session.peer.ready(super::rtc::ReadyPolicy::EchoOnly,false) {restored=true;window.restore_remote_settings();}
                for command in window.take_commands() {
                    seq+=1;
                    let mut follow_local_to_cache:Option<Vec<(u32,u64)>>=None;
                    let mut pending_screen_to_cache:Option<u32>=None;
                    let mut pending_screen_seq_to_cache:Option<u64>=None;
                    let control=match command {
                        // A quality change can override (or be overridden by) the Mac follow-local
                        // quality preset; do not suppress a later Match-this-window resend.
                        hud::Command::Quality(q)=>{last_follow_local=None;Some(super::wire::capture_setting(seq,&with_screen_target(vec![(2,q)],observed_screens.as_ref(),pending_screen)))},
                        hud::Command::Fps(f)=>Some(super::wire::capture_setting(seq,&with_screen_target(vec![(1,match f{30=>1,60=>2,90=>3,_=>4}),(18,u64::from(f))],observed_screens.as_ref(),pending_screen))),
                        hud::Command::Chroma(c)=>Some(super::wire::capture_setting(seq,&with_screen_target(vec![(7,u64::from(c))],observed_screens.as_ref(),pending_screen))),
                        hud::Command::FollowRemote(true)=>{last_follow_local=None;Some(super::wire::capture_setting(seq,&with_screen_target(vec![(10,3)],observed_screens.as_ref(),pending_screen)))},
                        hud::Command::Screen(id)=>{
                            let (ww,hh)=window.window_size();
                            let screens=session.peer.observed.screens.lock().ok().and_then(|s|s.clone());
                            match screen_switch_fields(window.mac,window.state().quality,window.state().follow_remote,screens.as_ref(),id,ww,hh) {
                                Some(fields)=>{
                                    log::info!("Viewer screen switch requested: fields={:?}",fields.iter().map(|(field,_)|*field).collect::<Vec<_>>());
                                    last_follow_local=None;
                                    pending_screen_to_cache=Some(id);
                                    pending_screen_seq_to_cache=Some(seq);
                                    follow_local_to_cache=Some(fields.clone());
                                    Some(super::wire::capture_setting(seq,&fields))
                                }
                                None=>{log::warn!("Viewer screen switch ignored: screen not in current inventory");None}
                            }
                        },
                        // An explicit click always resends: the host might have rejected the
                        // previous RPC (e.g. no active output) or the user changed quality since.
                        hud::Command::FollowRemote(false)=>{
                            let (ww,hh)=window.window_size();
                            let screens=session.peer.observed.screens.lock().ok().and_then(|s|s.clone());
                            let screens=screen_sources_with_pending(screens,pending_screen);
                            let fields=follow_local_fields(window.mac,window.state().quality,screens.as_ref(),ww,hh);
                            log_follow_local_request(ww,hh,&fields);
                            follow_local_to_cache=Some(fields.clone());
                            Some(super::wire::capture_setting(seq,&fields))
                        },
                        // Resize-triggered updates are debounced and deduplicated.
                        hud::Command::FollowLocalResize=>{
                            let (ww,hh)=window.window_size();
                            let screens=session.peer.observed.screens.lock().ok().and_then(|s|s.clone());
                            let screens=screen_sources_with_pending(screens,pending_screen);
                            let fields=follow_local_fields(window.mac,window.state().quality,screens.as_ref(),ww,hh);
                            if last_follow_local.as_ref()==Some(&fields) { None } else {
                                log_follow_local_request(ww,hh,&fields);
                                follow_local_to_cache=Some(fields.clone());
                                Some(super::wire::capture_setting(seq,&fields))
                            }
                        },
                        // 远程结束后自动锁屏: SimpleAction 19, value 2 = on, 1 = off.
                        hud::Command::AutoLock(on)=>Some(super::wire::simple_action(seq,19,Some(if on {2} else {1}))),
                        // 静音运行: on = SimpleAction 14 then 18, off = 16 (src/system_actions.rs).
                        hud::Command::HostMute(true)=>{let _=session.peer.send_control(super::wire::simple_action(seq,14,None)).await;seq+=1;Some(super::wire::simple_action(seq,18,None))},
                        hud::Command::HostMute(false)=>Some(super::wire::simple_action(seq,16,None)),
                        hud::Command::Volume(v)=>{if let Some(playback)=audio.as_mut(){playback.volume=v;}None},
                        hud::Command::Watch(on)=>{messages.extend(input.release_all());input.set_view_only(on||view_only);None},
                        hud::Command::FollowNaturalScroll(on)=>{input.set_follow_natural_scroll(on);None},
                        hud::Command::MacShortcuts(on)=>{messages.extend(input.set_mac_shortcuts(on));None},
                        hud::Command::DecodeMode(mode)=>{
                            match decoder.set_decode_mode(mode) {
                                Ok(())=>{
                                    arm_decode_mode_switch(&session.peer.desktop,&mut key_gate,window.has_picture());
                                    log::info!("Viewer decode mode: {}",match mode{0=>"auto (prefer hardware)",1=>"hardware (VAAPI)",2=>"software (FFmpeg)",_=>"unknown"});
                                }
                                Err(e)=>log::warn!("Viewer decode mode switch failed: {e}"),
                            }
                            None
                        },
                        hud::Command::CodecPref(pref)=>{
                            log::info!("Viewer codec preference: {} (applies on next connection)",match pref{1=>"H.264",2=>"H.265",_=>"auto"});
                            None
                        },
                        hud::Command::Disconnect=>return Ok(()),
                        _=>None,
                    };
                    if let Some(data)=control {
                        match session.peer.send_control(data).await {
                            // Cache only a sent request: a CONTROL-not-open failure before setup
                            // must not suppress a later Match-this-window click.
                            Ok(())=>{ if let Some(fields)=follow_local_to_cache { last_follow_local=Some(fields); } if let Some(id)=pending_screen_to_cache { pending_screen=Some(id); pending_screen_seq=pending_screen_seq_to_cache; pending_screen_confirmed=false; } },
                            Err(e)=>{ log::warn!("Viewer control command not sent: {e}"); }
                        }
                    }
                }
                window.poll_clipboard();
                if std::mem::take(&mut window.shortcut_settings) {
                    #[cfg(uu_gtk)] {
                        super::shortcut_ui::present_or_spawn(&mut shortcut_ui);
                    }
                    #[cfg(not(uu_gtk))] {
                        log::warn!("Shortcut settings window requires GTK3");
                    }
                }
                requested|=std::mem::take(&mut window.files);
                #[cfg(uu_gtk)] {
                    if files.as_ref().is_some_and(|f|f.is_finished()){
                        if let Some(f)=files.take(){let _=f.await;}session.peer.tools.lock().unwrap().take();
                    }
                    if requested && !(files.is_some() && super::tools_ui::closed()) && session.peer.channels[super::tools::FILE].ready_state()==webrtc::data_channel::data_channel_state::RTCDataChannelState::Open {
                        if files.is_some(){super::tools_ui::present();}
                        else {let(io,rx)=super::tools::attach(&session.peer)?;
                            let name=super::device_label(std::env::var("UU_VIEWER_DEVICE_NAME").ok().as_deref()).to_owned();
                            files=Some(tokio::spawn(async move{super::tools_ui::files(io,rx,&name).await}));}
                        requested=false;
                    }
                }
                #[cfg(not(uu_gtk))] {if requested{log::warn!("File window requires GTK3");requested=false;}}
                                if type_requested {
                    type_requested=false;
                    if type_job.is_some() {
                        log::warn!("Secure type command ignored: busy");
                    } else if !input.enabled() {
                        log::warn!("Secure type command ignored: view-only session");
                    } else if std::env::var_os("UU_INPUT_ENV").is_none() {
                        log::warn!("Secure type command ignored: set UU_INPUT_ENV (stdin is the command channel)");
                    } else {
                        match super::secure_input::load_secret(std::io::Cursor::new([] as [u8;0])) {
                            Ok(mut secret)=>{
                                match enqueue_local_type(&mut type_job, &mut secret, window.mac, None, 0, std::time::Duration::ZERO, None) {
                                    Ok(())=>{},
                                    Err(e)=>log::warn!("Secure type failed: {e}"),
                                }
                            }
                            Err(e)=>log::warn!("Secure type load failed: {e}"),
                        }
                    }
                }
                if let Some(job)=type_job.as_mut() {
                    if let Err(e)=pump_type_job(job, session, window).await {
                        log::warn!("Secure type job failed: {e}");
                        type_job=None;
                    } else if job.done {
                        type_job=None;
                    }
                }
                if let Some(pad)=native_gamepad.as_mut(){
                    let active=!quit&&window.focused&&input.enabled()&&!window.chrome.menu.open&&type_job.is_none()
                        &&session.peer.ready(super::rtc::ReadyPolicy::EchoOnly,false)
                        &&session.peer.observed.control_open.load(std::sync::atomic::Ordering::Acquire)
                        &&session.peer.pc.connection_state()==webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState::Connected;
                    messages.extend(pad.poll(active));
                }
                if session.peer.ready(super::rtc::ReadyPolicy::EchoOnly,false){for m in messages{session.peer.send_input(&m).await?;}}
                else {input.release_all();}
                if quit{return Ok(())}
                if let Some(codec)=super::desktop::pump(&session.peer.desktop,decoder,window,&mut key_gate)? {
                    codec_name=if codec==super::media::Codec::H265 {"H.265"} else {"H.264"};
                    decode_hw=Some(decoder.hardware_active());
                }
            }
        }}
    }.await;
    if let Some(playback)=audio.take(){playback.close().await;}
    if let Some(frame)=window.last_frame.as_ref() {if let Err(e)=super::thumbs::save(device,frame){log::debug!("Viewer thumbnail not saved: {e}");}}
    #[cfg(uu_gtk)] if let Some(f)=files {f.abort();let _=f.await;super::tools_ui::hide();session.peer.tools.lock().unwrap().take();}
    if let Some(t)=type_ipc {t.abort();let _=t.await;}
    if let Some(pad)=native_gamepad.as_mut(){for m in pad.close(){
        let _=tokio::time::timeout(std::time::Duration::from_millis(300),session.peer.send_input(&m)).await;
    }}
    for m in input.release_all(){let _=session.peer.send_input(&m).await;}
    result
}

struct TypeJob {
    actions: super::secure_input::ActionList,
    index: usize,
    delay: std::time::Duration,
    next_at: tokio::time::Instant,
    chars: usize,
    snapshot_path: Option<std::path::PathBuf>,
    snapshot_create_new: bool,
    phase: TypePhase,
    reply: Option<tokio::sync::oneshot::Sender<super::type_ipc::TypeResponse>>,
    done: bool,
}
enum TypePhase { Sending, WaitSnap(tokio::time::Instant) }

fn start_type_job(mut pending: super::type_ipc::PendingType, mac: bool, enabled: bool, snapshot_create_new: bool) -> Result<TypeJob, ()> {
    let reply = pending.reply;
    let respond_err = |reply: tokio::sync::oneshot::Sender<super::type_ipc::TypeResponse>, msg: String| {
        let _ = reply.send(super::type_ipc::TypeResponse{ok:false,events:0,chars:0,snapshot:None,error:Some(msg)});
    };
    if !enabled {
        respond_err(reply, "view-only session".into());
        return Err(());
    }
    let mut secret = super::secure_input::Secret::new(std::mem::take(&mut pending.request.secret));
    if let Err(e) = secret.omit_last_chars(pending.request.omit_last) {
        respond_err(reply, e);
        return Err(());
    }
    let chars = secret.chars_count();
    let actions = match super::secure_input::expand(secret.as_str(), mac) {
        Ok(a) => a,
        Err(e) => { respond_err(reply, e); return Err(()); }
    };
    drop(secret);
    log::info!("Secure input prepared: chars={} events={} delay_ms={}", chars, actions.len(), pending.request.delay_ms);
    let snapshot_path = pending.request.snapshot.as_ref().filter(|s| !s.is_empty()).map(std::path::PathBuf::from);
    Ok(TypeJob {
        actions,
        index: 0,
        delay: std::time::Duration::from_millis(pending.request.delay_ms.min(5_000)),
        next_at: tokio::time::Instant::now(),
        chars,
        snapshot_path,
        snapshot_create_new,
        phase: TypePhase::Sending,
        reply: Some(reply),
        done: false,
    })
}

fn enqueue_local_type(
    slot: &mut Option<TypeJob>,
    secret: &mut super::secure_input::Secret,
    mac: bool,
    snapshot: Option<std::path::PathBuf>,
    omit_last: usize,
    delay: std::time::Duration,
    reply: Option<tokio::sync::oneshot::Sender<super::type_ipc::TypeResponse>>,
) -> Result<(), String> {
    secret.omit_last_chars(omit_last)?;
    let chars = secret.chars_count();
    let actions = super::secure_input::expand(secret.as_str(), mac)?;
    drop(std::mem::replace(secret, super::secure_input::Secret::new(String::new())));
    log::info!("Secure input prepared: chars={} events={}", chars, actions.len());
    *slot = Some(TypeJob {
        actions,
        index: 0,
        delay,
        next_at: tokio::time::Instant::now(),
        chars,
        snapshot_path: snapshot,
        snapshot_create_new: false,
        phase: TypePhase::Sending,
        reply,
        done: false,
    });
    Ok(())
}

async fn pump_type_job(job: &mut TypeJob, session: &mut Session, window: &mut Window) -> Result<(), String> {
    use super::type_ipc::TypeResponse;
    match job.phase {
        TypePhase::Sending => {
            if !session.peer.ready(super::rtc::ReadyPolicy::EchoOnly, false) {
                return Ok(());
            }
            if tokio::time::Instant::now() < job.next_at {
                return Ok(());
            }
            if job.index >= job.actions.len() {
                let wait = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
                job.phase = TypePhase::WaitSnap(wait);
                return Ok(());
            }
            let action = &job.actions[job.index];
            session.peer.send_input(&action.to_json()).await?;
            job.index += 1;
            if !job.delay.is_zero() {
                job.next_at = tokio::time::Instant::now() + job.delay;
            }
            Ok(())
        }
        TypePhase::WaitSnap(deadline) => {
            if tokio::time::Instant::now() < deadline {
                return Ok(());
            }
            let mut snap = None;
            if let Some(path) = job.snapshot_path.clone() {
                if let Some(frame) = window.last_frame.as_ref() {
                    match super::type_ipc::write_png_rgb(&path, frame.width, frame.height, &frame.rgb, job.snapshot_create_new) {
                        Ok(()) => {
                            log::info!("Secure input snapshot written: {}", path.display());
                            snap = Some(path.display().to_string());
                        }
                        Err(e) => log::warn!("Secure input snapshot failed: {e}"),
                    }
                } else {
                    log::warn!("Secure input snapshot skipped: no decoded frame yet");
                }
            }
            let events = job.actions.len();
            let chars = job.chars;
            if let Some(reply) = job.reply.take() {
                let _ = reply.send(TypeResponse {
                    ok: true,
                    events,
                    chars,
                    snapshot: snap,
                    error: None,
                });
            } else {
                log::info!("Secure input finished: chars={} events={}", chars, events);
            }
            job.done = true;
            Ok(())
        }
    }
}

#[cfg(test)] mod modifier_tests {
    use super::*;
    use sdl2::keyboard::{Scancode as S,Mod as M};
    fn key(scan:S,down:bool,mods:M)->Event{
        if down{Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(scan),keymod:mods,repeat:false}}
        else{Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(scan),keymod:mods,repeat:false}}
    }
    fn focus(event:WindowEvent)->Event{Event::Window{timestamp:0,window_id:1,win_event:event}}
    fn send(input:&mut Input,focused:&mut bool,events:impl IntoIterator<Item=Event>)->Vec<serde_json::Value>{
        translate(events,input,Viewport::fit((800,600),(1920,1080)),focused).1
    }
    fn codes(messages:&[serde_json::Value])->Vec<(&str,i64)>{
        messages.iter().map(|m|(m["action"].as_str().unwrap(),m["key"].as_i64().unwrap())).collect()
    }
    #[test] fn held_left_and_right_modifiers_recover_after_focus_return(){
        for mac in [false,true]{for (scan,flag) in [(S::LCtrl,M::LCTRLMOD),(S::LShift,M::LSHIFTMOD),
            (S::LAlt,M::LALTMOD),(S::LGui,M::LGUIMOD),(S::RCtrl,M::RCTRLMOD),(S::RShift,M::RSHIFTMOD),
            (S::RAlt,M::RALTMOD),(S::RGui,M::RGUIMOD)]{
            let code=|scan:S|i64::from(if mac{super::super::input::mac_keycode(scan as i32)}else{super::super::input::windows_vk(scan as i32)}.unwrap());
            let mut input=Input::default();input.set_mac(mac);let mut focused=true;
            let out=send(&mut input,&mut focused,[key(scan,true,flag),focus(WindowEvent::FocusLost)]);
            assert_eq!(codes(&out),vec![("kbd_press",code(scan)),("kbd_release",code(scan))]);
            assert!(!focused);
            let out=send(&mut input,&mut focused,[focus(WindowEvent::FocusGained),key(S::Num2,true,flag),
                key(S::Num2,false,flag),key(scan,false,M::NOMOD)]);
            assert_eq!(codes(&out),vec![("kbd_press",code(scan)),("kbd_press",code(S::Num2)),
                ("kbd_release",code(S::Num2)),("kbd_release",code(scan))]);
            assert!(input.release_all().is_empty());
        }}
    }
    #[test] fn combined_snapshot_releases_stale_modifiers_before_new_chord(){
        let mut input=Input::default();input.set_mac(true);let mut focused=true;
        send(&mut input,&mut focused,[key(S::LShift,true,M::LSHIFTMOD),key(S::RGui,true,M::LSHIFTMOD|M::RGUIMOD)]);
        let mods=M::RSHIFTMOD|M::LCTRLMOD|M::LALTMOD;
        let out=send(&mut input,&mut focused,[key(S::A,true,mods),key(S::A,false,mods),
            key(S::B,true,M::NOMOD),key(S::B,false,M::NOMOD)]);
        assert_eq!(codes(&out),vec![("kbd_release",56),("kbd_release",54),
            ("kbd_press",59),("kbd_press",58),("kbd_press",60),("kbd_press",0),("kbd_release",0),
            ("kbd_release",59),("kbd_release",58),("kbd_release",60),("kbd_press",11),("kbd_release",11)]);
        assert!(input.release_all().is_empty());
    }
    #[test] fn complete_chords_and_overlapping_letters_are_not_duplicated(){
        let mut input=Input::default();input.set_mac(true);let mut focused=true;
        let mods=M::LSHIFTMOD|M::RSHIFTMOD;
        let out=send(&mut input,&mut focused,[key(S::LShift,true,M::LSHIFTMOD),key(S::RShift,true,mods),
            key(S::A,true,mods),key(S::B,true,mods),key(S::A,false,mods),key(S::LShift,false,M::RSHIFTMOD),
            key(S::B,false,M::RSHIFTMOD),key(S::RShift,false,M::NOMOD)]);
        assert_eq!(codes(&out),vec![("kbd_press",56),("kbd_press",60),("kbd_press",0),("kbd_press",11),
            ("kbd_release",0),("kbd_release",56),("kbd_release",11),("kbd_release",60)]);
        assert!(input.release_all().is_empty());
    }
    #[test] fn snapshot_is_event_time_and_does_not_create_lock_or_view_only_keys(){
        let mut input=Input::default();let mut focused=true;
        let out=send(&mut input,&mut focused,[key(S::Num2,true,M::LSHIFTMOD|M::CAPSMOD|M::NUMMOD|M::MODEMOD),
            key(S::Num2,false,M::LSHIFTMOD),key(S::A,true,M::NOMOD),key(S::A,false,M::NOMOD)]);
        assert_eq!(codes(&out),vec![("kbd_press",0xa0),("kbd_press",0x32),("kbd_release",0x32),
            ("kbd_release",0xa0),("kbd_press",0x41),("kbd_release",0x41)]);
        for watch in [false,true]{
            let mut input=Input::new(watch);let mut focused=false;
            assert!(send(&mut input,&mut focused,[key(S::A,true,M::LSHIFTMOD)]).is_empty());
            if watch{assert!(send(&mut input,&mut focused,[focus(WindowEvent::FocusGained),key(S::A,true,M::LSHIFTMOD)]).is_empty());}
            assert!(input.release_all().is_empty());
        }
    }
    #[test] fn non_router_shared_mapped_modifiers_preserve_hold_until_all_physical_keys_release(){
        fn nocaps(code:S)->i32{
            if code==S::CapsLock { S::LCtrl as i32 | (1<<30) } else { shortcuts::active_keycode_for_scancode(code) }
        }
        let vp=Viewport::fit((800,600),(1920,1080));
        // Hold LCtrl, press/release CapsLock (both Control_L), then click/scroll before releasing LCtrl.
        let mut input=Input::default();let mut focused=true;let mut files=false;
        let (_,out1)=translate_actions_with_keymap([
            key(S::LCtrl,true,M::LCTRLMOD),
            key(S::CapsLock,true,M::LCTRLMOD),
            key(S::CapsLock,false,M::NOMOD),
            Event::MouseButtonDown{timestamp:0,window_id:1,which:0,mouse_btn:MouseButton::Left,clicks:1,x:400,y:300},
            Event::MouseButtonUp{timestamp:0,window_id:1,which:0,mouse_btn:MouseButton::Left,clicks:1,x:400,y:300},
            Event::MouseWheel{timestamp:0,window_id:1,which:0,x:0,y:1,direction:sdl2::mouse::MouseWheelDirection::Normal,precise_x:0.,precise_y:1.,mouse_x:400,mouse_y:300},
        ],&mut input,vp,&mut focused,&mut files,nocaps);
        assert!(input.key_held(S::LCtrl as i32),"{out1:?}");
        assert_eq!(out1[0],serde_json::json!({"action":"kbd_press","key":0xa2}));
        assert!(!out1.iter().any(|m|m["action"]=="kbd_release"),"{out1:?}");
        let (_,out2)=translate_actions_with_keymap([key(S::LCtrl,false,M::NOMOD)],&mut input,vp,&mut focused,&mut files,nocaps);
        assert_eq!(out2,vec![serde_json::json!({"action":"kbd_release","key":0xa2})]);
        assert!(!input.key_held(S::LCtrl as i32));
        // Reverse order: hold CapsLock, press/release LCtrl, then release CapsLock.
        let (_,out3)=translate_actions_with_keymap([
            key(S::CapsLock,true,M::LCTRLMOD),
            key(S::LCtrl,true,M::LCTRLMOD),
            key(S::LCtrl,false,M::NOMOD),
        ],&mut input,vp,&mut focused,&mut files,nocaps);
        assert_eq!(out3,vec![serde_json::json!({"action":"kbd_press","key":0xa2})]);
        assert!(input.key_held(S::LCtrl as i32));
        let (_,out4)=translate_actions_with_keymap([key(S::CapsLock,false,M::NOMOD)],&mut input,vp,&mut focused,&mut files,nocaps);
        assert_eq!(out4,vec![serde_json::json!({"action":"kbd_release","key":0xa2})]);
        assert!(input.release_all().is_empty());
        // Refocus with CapsLock held, tap C (creates Synthetic(LCtrl)), press LCtrl, then release both.
        for release_caps_first in [true,false] {
            let mut input=Input::default();let mut focused=false;let mut files=false;
            let (_,out5)=translate_actions_with_keymap([
                focus(WindowEvent::FocusGained),
                key(S::C,true,M::LCTRLMOD),
                key(S::C,false,M::LCTRLMOD),
                key(S::LCtrl,true,M::LCTRLMOD),
            ],&mut input,vp,&mut focused,&mut files,nocaps);
            assert_eq!(codes(&out5),vec![("kbd_press",0xa2),("kbd_press",0x43),("kbd_release",0x43)]);
            let (first,second)=if release_caps_first{(S::CapsLock,S::LCtrl)}else{(S::LCtrl,S::CapsLock)};
            let (_,out6)=translate_actions_with_keymap([key(first,false,M::LCTRLMOD)],&mut input,vp,&mut focused,&mut files,nocaps);
            assert!(out6.is_empty()&&input.key_held(S::LCtrl as i32),"release_caps_first={release_caps_first}: {out6:?}");
            let (_,out7)=translate_actions_with_keymap([key(second,false,M::NOMOD)],&mut input,vp,&mut focused,&mut files,nocaps);
            assert_eq!(out7,vec![serde_json::json!({"action":"kbd_release","key":0xa2})]);
            assert!(!input.key_held(S::LCtrl as i32));
        }
        // Refocus with both CapsLock and LCtrl already held, tap C, release CapsLock, then release LCtrl.
        let mut input=Input::default();let mut focused=false;let mut files=false;
        let (_,out8)=translate_actions_with_keymap([
            focus(WindowEvent::FocusGained),
            key(S::C,true,M::LCTRLMOD),
            key(S::C,false,M::LCTRLMOD),
            key(S::CapsLock,false,M::LCTRLMOD),
        ],&mut input,vp,&mut focused,&mut files,nocaps);
        assert_eq!(codes(&out8),vec![("kbd_press",0xa2),("kbd_press",0x43),("kbd_release",0x43)]);
        assert!(input.key_held(S::LCtrl as i32));
        let (_,out9)=translate_actions_with_keymap([key(S::LCtrl,false,M::NOMOD)],&mut input,vp,&mut focused,&mut files,nocaps);
        assert_eq!(out9,vec![serde_json::json!({"action":"kbd_release","key":0xa2})]);
        assert!(!input.key_held(S::LCtrl as i32));
    }
}

#[cfg(test)] mod tests {
    use super::*;
    #[cfg_attr(target_os="macos",ignore)]
    #[test] fn readable_menus_render_and_click_at_multiple_scales(){
        const CHILD:&str="UU_VIEWER_READABILITY_TEST_CHILD";
        if std::env::var_os(CHILD).is_none(){
            let dir=std::env::temp_dir().join(format!("uu-viewer-readability-{}-{}",std::process::id(),rand::random::<u64>()));
            std::fs::create_dir(&dir).unwrap();
            for lang in ["zh","en"] {for scale in ["1","1.5","2"] {
                let output=std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact","viewer::sdl::tests::readable_menus_render_and_click_at_multiple_scales","--test-threads=1"])
                    .env(CHILD,"1").env("SDL_VIDEODRIVER","dummy").env("UU_LANG",lang).env("UU_VIEWER_UI_SCALE",scale)
                    .env("UU_CONFIG",dir.join("config.json")).output().unwrap();
                assert!(output.status.success(),"{lang} {scale}x: {}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
            }}
            std::fs::remove_dir_all(dir).unwrap();return
        }
        let mut window=Window::new().unwrap();let scale=window.chrome.scale;
        window.canvas.window_mut().set_size((1280.*scale) as u32,(720.*scale) as u32).unwrap();
        let frame=Frame{width:1280,height:720,rgb:[60,64,72].repeat(1280*720),content:None};
        window.chrome.menu.open=true;window.chrome.menu.category=1;
        window.draw(&frame).unwrap();
        let (_,layout)=window.menu_layout();let origin=window.menu_origin(&layout);
        let (row,_)=layout.items.iter().find(|(_,h)|matches!(h,hud::Hit::Option(1,1))).unwrap();
        let event=Event::MouseButtonDown{timestamp:0,window_id:window.canvas.window().id(),which:0,mouse_btn:MouseButton::Left,clicks:1,
            x:(origin.0+row.x+row.w/2.) as i32,y:(origin.1+row.y+row.h/2.) as i32};
        window._sdl.event().unwrap().push_event(event).unwrap();
        let (_,remote)=window.poll(&mut Input::new(false));
        assert!(remote.is_empty());assert_eq!(window.state().quality,4);
        assert!(window.take_commands().contains(&hud::Command::Quality(4)));
        window.chrome.menu.category=3;
        for volume in [0,50,100] {
            let (_,layout)=window.menu_layout();let origin=window.menu_origin(&layout);
            let (row,start,len)=layout.items.iter().find_map(|(r,h)|match h{hud::Hit::Slider(a,l)=>Some((r,*a,*l)),_=>None}).unwrap();
            let x=(origin.0+start+len*volume as f32/100.).round() as i32;
            let y=(origin.1+row.y+row.h/2.).round() as i32;
            let id=window.canvas.window().id();
            window._sdl.event().unwrap().push_event(Event::MouseButtonDown{timestamp:0,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x,y}).unwrap();
            window._sdl.event().unwrap().push_event(Event::MouseButtonUp{timestamp:0,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x,y}).unwrap();
            let (_,remote)=window.poll(&mut Input::new(false));
            assert!(remote.is_empty());assert_eq!(window.state().volume,volume);
            assert!(window.take_commands().contains(&hud::Command::Volume(volume)));
        }
        if let Some(dir)=std::env::var_os("UU_HUD_WINDOW_PREVIEW") {
            for category in [1,3] {
                window.chrome.menu.category=category;window.draw(&frame).unwrap();
                let size=window.canvas.output_size().unwrap();
                let rgb=window.canvas.read_pixels(None,PixelFormatEnum::RGB24).unwrap();
                let name=crate::tr!("zh-{scale}x-menu{category}.png","en-{scale}x-menu{category}.png");
                super::super::type_ipc::write_png_rgb(&std::path::PathBuf::from(&dir).join(name),size.0,size.1,&rgb,false).unwrap();
            }
        }
    }
    #[cfg_attr(target_os="macos",ignore)]
    #[test] fn remote_window_disables_local_text_input_and_forwards_shift(){
        if std::env::var_os("UU_VIEWER_IME_TEST_CHILD").is_none(){
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","viewer::sdl::tests::remote_window_disables_local_text_input_and_forwards_shift","--test-threads=1"])
                .env("SDL_VIDEODRIVER","dummy").env("UU_VIEWER_IME_TEST_CHILD","1").output().unwrap();
            assert!(output.status.success(),"{}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));return
        }
        let mut window=Window::new().unwrap();
        assert!(!window.canvas.window().subsystem().text_input().is_active());
        let id=window.canvas.window().id();
        let key=|down,scan|if down {
            Event::KeyDown{timestamp:0,window_id:id,keycode:None,scancode:Some(scan),keymod:sdl2::keyboard::Mod::NOMOD,repeat:false}
        }else{
            Event::KeyUp{timestamp:0,window_id:id,keycode:None,scancode:Some(scan),keymod:sdl2::keyboard::Mod::NOMOD,repeat:false}
        };
        let push=|event|window._sdl.event().unwrap().push_event(event).unwrap();
        use sdl2::keyboard::Scancode as S;
        for event in [key(true,S::LShift),key(false,S::LShift),key(true,S::A),key(false,S::A),
            key(true,S::RShift),Event::Window{timestamp:0,window_id:id,win_event:WindowEvent::FocusLost},
            Event::Window{timestamp:0,window_id:id,win_event:WindowEvent::FocusGained}] {push(event);}
        let (_,messages)=window.poll(&mut Input::new(false));
        let keys:Vec<_>=messages.iter().filter_map(|m|Some((m.get("action")?.as_str()?,m.get("key")?.as_i64()?))).collect();
        assert_eq!(keys,vec![("kbd_press",0xa0),("kbd_release",0xa0),("kbd_press",0x41),("kbd_release",0x41),
            ("kbd_press",0xa1),("kbd_release",0xa1)]);
        assert!(!window.canvas.window().subsystem().text_input().is_active());
    }
    // macOS: SDL video must start on the main thread, which the test harness does not use; CI runs it on Linux.
    #[cfg_attr(target_os="macos",ignore)]
    #[tokio::test] async fn clipboard_requests_use_existing_window(){
        if std::env::var_os("UU_VIEWER_CLIPBOARD_TEST_CHILD").is_none(){
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","viewer::sdl::tests::clipboard_requests_use_existing_window","--test-threads=1"])
                .env("SDL_VIDEODRIVER","dummy").env("UU_VIEWER_CLIPBOARD_TEST_CHILD","1").output().unwrap();
            assert!(output.status.success(),"{}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));return
        }
        let mut window=Window::new().unwrap();
        let tx=window.clipboard_tx.clone();
        use super::super::clipboard::ClipboardRequest;
        for text in ["clipboard text\n",""]{
            let(reply,rx)=tokio::sync::oneshot::channel();
            tx.send(ClipboardRequest::Write(text.into(),reply)).await.unwrap();
            window.poll_clipboard();assert_eq!(rx.await.unwrap(),Ok(true));
            let(reply,rx)=tokio::sync::oneshot::channel();
            tx.send(ClipboardRequest::Read(reply)).await.unwrap();
            window.poll_clipboard();assert_eq!(rx.await.unwrap(),Ok((!text.is_empty()).then(||text.to_owned())));
            let(reply,rx)=tokio::sync::oneshot::channel();
            tx.send(ClipboardRequest::Read(reply)).await.unwrap();
            window.poll_clipboard();assert_eq!(rx.await.unwrap(),Ok(None));
        }
        window.focused=false;window.clipboard_dirty=true;
        let(reply,rx)=tokio::sync::oneshot::channel();
        tx.send(ClipboardRequest::Read(reply)).await.unwrap();
        window.poll_clipboard();assert_eq!(rx.await.unwrap(),Ok(None));assert!(window.clipboard_dirty);
        let(reply,rx)=tokio::sync::oneshot::channel();
        tx.send(ClipboardRequest::Write("background".into(),reply)).await.unwrap();
        window.poll_clipboard();assert_eq!(rx.await.unwrap(),Ok(false));
        window.focused=true;
        let(reply,rx)=tokio::sync::oneshot::channel();
        tx.send(ClipboardRequest::Read(reply)).await.unwrap();
        window.poll_clipboard();assert_eq!(rx.await.unwrap(),Ok(None));
        window.clipboard_dirty=false;
        window._sdl.event().unwrap().push_event(Event::Window{timestamp:0,window_id:window.canvas.window().id(),win_event:WindowEvent::FocusGained}).unwrap();
        window.poll(&mut Input::new(true));assert!(window.clipboard_dirty);
        let bridge=window.clipboard_bridge();assert!(bridge.enabled);
        drop(window);
        assert!(tx.is_closed());drop(bridge);
        let window=Window::new().unwrap();assert!(window.clipboard_bridge().enabled);
    }
    #[test] fn only_event_types_sdl2_defines_reach_the_crate(){
        use sdl2::sys::SDL_EventType as T;
        for t in [T::SDL_QUIT,T::SDL_LOCALECHANGED,T::SDL_DISPLAYEVENT,T::SDL_WINDOWEVENT,T::SDL_TEXTEDITING_EXT,T::SDL_MOUSEWHEEL,
            T::SDL_JOYBATTERYUPDATED,T::SDL_CONTROLLERSENSORUPDATE,T::SDL_FINGERMOTION,T::SDL_MULTIGESTURE,T::SDL_CLIPBOARDUPDATE,
            T::SDL_DROPCOMPLETE,T::SDL_AUDIODEVICEREMOVED,T::SDL_SENSORUPDATE,T::SDL_RENDER_DEVICE_RESET,T::SDL_POLLSENTINEL,T::SDL_USEREVENT]{
            assert!(sdl2_event_type(t as u32),"{:#x}",t as u32);
        }
        for t in [0x151,0x202,0x207,0x306,0x404,0x608,0x65A,0x703,0x901,0x1004,0x1102,0x1201,0x2002,0x8001]{assert!(!sdl2_event_type(t),"{t:#x}");}
    }
    #[test] fn clipboard_text_rejects_invalid_or_large_data_and_keeps_empty_text(){
        assert_eq!(clipboard_text(b""),Some(String::new()));
        assert_eq!(clipboard_text(b"text\n"),Some("text\n".into()));
        assert_eq!(clipboard_text(&[255]),None);
        assert_eq!(clipboard_text(&vec![b'a';super::super::clipboard::MAX_TEXT+1]),None);
    }
    #[test] fn file_shortcut_is_local_in_control_and_watch_modes(){
        use sdl2::keyboard::{Scancode as S,Mod as M};
        for watch in [false,true]{
            let mut input=Input::new(watch);let mut focused=true;let mut files=false;
            input.key(S::LCtrl as i32,true);input.key(S::LAlt as i32,true);
            let key=|repeat|Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::F),keymod:M::LCTRLMOD|M::LALTMOD,repeat};
            let (_,out)=translate_actions([key(false),key(true),Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(S::F),keymod:M::NOMOD,repeat:false}],
                &mut input,Viewport::fit((800,600),(1920,1080)),&mut focused,&mut files);
            assert!(files);assert!(out.iter().all(|v|v["action"]=="kbd_release"));
            assert!(input.release_all().is_empty());
        }
    }
    #[test] fn compositor_resize_and_expose_repaint_the_last_frame(){
        let w=|win_event|Event::Window{timestamp:0,window_id:1,win_event};
        for e in [WindowEvent::SizeChanged(1280,800),WindowEvent::Resized(1280,800),WindowEvent::Exposed,WindowEvent::Maximized,WindowEvent::Restored]{assert!(needs_redraw(&w(e)));}
        for e in [WindowEvent::FocusGained,WindowEvent::Moved(0,0)]{assert!(!needs_redraw(&w(e)));}
    }
    #[test] fn wheel_events_become_scroll_messages(){
        use sdl2::mouse::MouseWheelDirection;
        let mut input=Input::default();let mut focused=true;
        let v=Viewport::fit((800,600),(1920,1080));
        let wheel=|direction,x,y|Event::MouseWheel{timestamp:0,window_id:1,which:0,mouse_x:0,mouse_y:0,x,y,precise_x:0.,precise_y:0.,direction};
        let(_,out)=translate([wheel(MouseWheelDirection::Normal,0,1),wheel(MouseWheelDirection::Flipped,0,1),wheel(MouseWheelDirection::Normal,0,0)],&mut input,v,&mut focused);
        assert_eq!(out.len(),2);
        assert_eq!(out[0]["action"],"mouse_scroll");
        assert_eq!(out[0]["delta_y"],120);
        assert_eq!(out[1]["delta_y"],-120);
        // Trackpads report fractional precise deltas; a quarter notch is 30 wire units.
        let precise=Event::MouseWheel{timestamp:0,window_id:1,which:0,mouse_x:0,mouse_y:0,x:0,y:0,precise_x:0.,precise_y:-0.25,direction:MouseWheelDirection::Normal};
        let(_,out)=translate([precise],&mut input,v,&mut focused);
        assert_eq!(out[0]["delta_y"],-30);
        input.set_follow_natural_scroll(true);
        let(_,out)=translate([wheel(MouseWheelDirection::Normal,1,2),wheel(MouseWheelDirection::Flipped,1,2)],&mut input,v,&mut focused);
        assert_eq!((out[0]["delta_x"].as_i64(),out[0]["delta_y"].as_i64()),(Some(120),Some(240)));
        assert_eq!((out[1]["delta_x"].as_i64(),out[1]["delta_y"].as_i64()),(Some(120),Some(240)));
        let precise=Event::MouseWheel{timestamp:0,window_id:1,which:0,mouse_x:0,mouse_y:0,x:0,y:0,precise_x:0.5,precise_y:-0.25,direction:MouseWheelDirection::Flipped};
        let(_,out)=translate([precise],&mut input,v,&mut focused);
        assert_eq!((out[0]["delta_x"].as_i64(),out[0]["delta_y"].as_i64()),(Some(60),Some(-30)));
        let mut watch=Input::new(true);let mut watching=true;
        let(_,out)=translate([wheel(MouseWheelDirection::Normal,0,1)],&mut watch,v,&mut watching);
        assert!(out.is_empty());
    }
    #[test] fn watch_events_never_emit_input_and_still_close(){
        let mut input=Input::new(true);let mut focused=true;
        assert!(input.key(4,true).is_none());assert!(input.button(1,true).is_none());assert!(!input.enabled());
        let events=[
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(sdl2::keyboard::Scancode::A),keymod:sdl2::keyboard::Mod::NOMOD,repeat:false},
            Event::MouseMotion{timestamp:0,window_id:1,which:0,mousestate:sdl2::mouse::MouseState::from_sdl_state(0),x:12,y:34,xrel:1,yrel:1},
            Event::MouseButtonDown{timestamp:0,window_id:1,which:0,mouse_btn:MouseButton::Left,clicks:1,x:12,y:34},
            Event::MouseButtonUp{timestamp:0,window_id:1,which:0,mouse_btn:MouseButton::Left,clicks:1,x:12,y:34},
            Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(sdl2::keyboard::Scancode::A),keymod:sdl2::keyboard::Mod::NOMOD,repeat:false},
            Event::Window{timestamp:0,window_id:1,win_event:WindowEvent::FocusLost},
            Event::Window{timestamp:0,window_id:1,win_event:WindowEvent::FocusGained},Event::Quit{timestamp:0}];
        let (quit,out)=translate(events,&mut input,Viewport::fit((800,600),(1920,1080)),&mut focused);
        assert!(quit);assert!(out.is_empty());assert!(input.release_all().is_empty());
    }
    #[test] fn motions_in_one_poll_send_only_the_newest_and_keep_click_order(){
        let mut input=Input::default();let mut focused=true;
        let motion=|x,y|Event::MouseMotion{timestamp:0,window_id:1,which:0,mousestate:sdl2::mouse::MouseState::from_sdl_state(0),x,y,xrel:1,yrel:1};
        let down=Event::MouseButtonDown{timestamp:0,window_id:1,which:0,mouse_btn:MouseButton::Left,clicks:1,x:0,y:0};
        let v=Viewport::fit((800,600),(800,600));
        let (_,out)=translate([motion(10,10),motion(20,20),down,motion(30,30),motion(40,40)],&mut input,v,&mut focused);
        let actions:Vec<&str>=out.iter().map(|m|m["action"].as_str().unwrap()).collect();
        assert_eq!(actions.len(),3,"{out:?}");
        assert_eq!(actions[0],"mouse_move_absolute");assert_eq!(actions[2],"mouse_move_absolute");assert_ne!(actions[1],"mouse_move_absolute");
        assert!((out[0]["abs_x"].as_f64().unwrap()-20./800.).abs()<0.01 && (out[2]["abs_x"].as_f64().unwrap()-40./800.).abs()<0.01,"{out:?}");
    }
    #[test] fn focus_event_releases_and_suppresses_input_until_focus_returns(){
        let mut input=Input::default();input.key(4,true);input.button(1,true);let mut focused=true;
        let focus=|win_event|Event::Window{timestamp:0,window_id:1,win_event};
        let key=Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(sdl2::keyboard::Scancode::A),keymod:sdl2::keyboard::Mod::NOMOD,repeat:false};
        let v=Viewport::fit((800,600),(1920,1080));
        let (quit,out)=translate([focus(WindowEvent::FocusLost),key.clone()],&mut input,v,&mut focused);
        assert!(!quit);assert_eq!(out.len(),2);assert!(input.release_all().is_empty());assert!(!focused);
        let (_,out)=translate([focus(WindowEvent::FocusGained),key,Event::Quit{timestamp:0}],&mut input,v,&mut focused);
        assert_eq!(out.len(),2);assert_eq!(out[0]["action"],"kbd_press");assert_eq!(out[1]["action"],"kbd_release");
    }
    #[test] fn linux_system_shortcuts_match_official_set(){
        use sdl2::keyboard::{Mod as M,Scancode as S};
        for (code,mods) in [
            (S::LGui,M::NOMOD),(S::RGui,M::NOMOD),(S::A,M::LGUIMOD),(S::Tab,M::RGUIMOD|M::LSHIFTMOD),
            (S::Tab,M::LALTMOD),(S::Tab,M::RALTMOD|M::RSHIFTMOD),(S::Escape,M::LALTMOD),
            (S::F4,M::LALTMOD),(S::Escape,M::LCTRLMOD),(S::Escape,M::LCTRLMOD|M::LSHIFTMOD),
            (S::PrintScreen,M::NOMOD),(S::C,M::LCTRLMOD|M::LGUIMOD),
        ] {assert!(is_linux_system_shortcut(code,mods),"{code:?} {mods:?}");}
        for (code,mods) in [
            (S::A,M::NOMOD),(S::A,M::LCTRLMOD),(S::A,M::LALTMOD),(S::Tab,M::LCTRLMOD),
            (S::Tab,M::LALTMOD|M::LCTRLMOD),(S::Escape,M::LALTMOD|M::LSHIFTMOD),
            (S::F4,M::LALTMOD|M::LSHIFTMOD),(S::PrintScreen,M::LSHIFTMOD),
        ] {assert!(!is_linux_system_shortcut(code,mods),"{code:?} {mods:?}");}
    }
    // macOS: SDL video must start on the main thread, which the test harness does not use; CI runs it on Linux.
    #[cfg_attr(target_os="macos",ignore)]
    #[test] fn grab_keys_shortcut_toggles_state(){
        if std::env::var_os("UU_VIEWER_GRAB_KEYS_TEST_CHILD").is_none(){
            let dir=std::env::temp_dir().join(format!("uu-grab-keys-test-{}",std::process::id()));
            let _=std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let cfg=dir.join("config.json");
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","viewer::sdl::tests::grab_keys_shortcut_toggles_state","--test-threads=1"])
                .env("SDL_VIDEODRIVER","dummy")
                .env("UU_CONFIG",&cfg)
                .env("UU_VIEWER_GRAB_KEYS_TEST_CHILD","1")
                .output().unwrap();
            let _=std::fs::remove_dir_all(&dir);
            assert!(output.status.success(),"{}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));return
        }
        let custom_dir=if std::env::var_os("UU_CONFIG").is_none(){
            let dir=std::env::temp_dir().join(format!("uu-grab-keys-child-{}",std::process::id()));
            let _=std::fs::create_dir_all(&dir);
            std::env::set_var("UU_CONFIG",dir.join("config.json"));
            Some(dir)
        }else{None};
        use sdl2::keyboard::{Scancode as S,Mod as M};
        let mut window=Window::new().unwrap();
        assert!(!window.state().grab_keys);
        let super_tab=Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::Tab),keymod:M::LALTMOD,repeat:false};
        assert_eq!(window.chrome_event(&super_tab),(true,false),"local-first consumes system shortcuts");
        let key=Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::K),keymod:M::LCTRLMOD|M::LALTMOD,repeat:false};
        let (consumed,changed)=window.chrome_event(&key);
        assert!(consumed && changed);
        assert!(window.state().grab_keys);
        let mut reloaded=hud::State::default();
        hud::load_prefs(&mut reloaded);
        assert!(reloaded.grab_keys);
        assert_eq!(window.chrome_event(&super_tab),(false,false),"remote-first forwards system shortcuts");
        let (consumed,changed)=window.chrome_event(&key);
        assert!(consumed && changed);
        assert!(!window.state().grab_keys);
        hud::load_prefs(&mut reloaded);
        assert!(!reloaded.grab_keys);
        window.chrome.state.grab_keys=true;
        window.chrome.state.local_shortcuts=vec![Shortcut::parse("Super+F").unwrap()];
        assert!(window.shortcut_routing_active());
        let files_key=Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::F),keymod:M::LCTRLMOD|M::LALTMOD,repeat:false};
        let (consumed,changed)=window.chrome_event(&files_key);
        assert!(consumed && changed);
        assert!(window.files);
        assert!(window.take_commands().contains(&hud::Command::Files));
        if let Some(dir)=custom_dir{
            let _=std::fs::remove_dir_all(&dir);
            std::env::remove_var("UU_CONFIG");
        }
    }
    #[test] fn filter_replay_events_drops_synthetic_keyups_and_keeps_physical_ctrl_for_click(){
        use sdl2::keyboard::{Mod as M,Scancode as S};
        use serde_json::json;
        let chord=Shortcut::parse("Ctrl+F").unwrap();
        let mut input=Input::new(false);
        let mut router=ShortcutRouter::new();
        let local=[chord];
        let mut out=Vec::new();
        router.handle_key_down(S::LCtrl,M::LCTRLMOD,false,true,&local,&[],&mut input,&mut out,&mut |_|true);
        router.handle_key_down(S::F,M::LCTRLMOD,false,true,&local,&[],&mut input,&mut out,&mut |_|true);
        assert!(out.is_empty());
        // The virtual keyboard emits LCtrl down, F down/up, LCtrl up while physical LCtrl stays held;
        // also ensure a physical RCtrl release in the same batch is preserved.
        let synthetic=vec![
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:true},
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::F),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(S::F),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false},
            Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(S::RCtrl),keymod:M::NOMOD,repeat:false},
        ];
        let remaining=filter_replay_events(shortcuts::ReplayOp::Tap(chord),synthetic);
        assert_eq!(remaining.len(),1,"only non-injected RCtrl release should remain: {remaining:?}");
        assert!(router.needs_pointer_flush(&input,true));
        router.flush_before_pointer(&mut input,&mut out,true);
        assert_eq!(out,vec![json!({"action":"kbd_press","key":0xa2})]);
        assert!(!router.needs_pointer_flush(&input,true));
        // When the compositor consumes Super+F without echoing it, an ordinary physical F tap keeps its release.
        let physical_f=vec![
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::F),keymod:M::NOMOD,repeat:false},
            Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(S::F),keymod:M::NOMOD,repeat:false},
        ];
        let kept=filter_replay_events(shortcuts::ReplayOp::Tap(Shortcut::parse("Super+F").unwrap()),physical_f);
        assert_eq!(kept.len(),2,"physical press and release must stay paired: {kept:?}");
        // Mismatched held/release replay (e.g. CapsLock remapped to Escape paired with code:66 release)
        // filters both the held Escape release and the tapped CapsLock press+release.
        let esc=Shortcut{mods:0,key:S::Escape};
        let caps=Shortcut{mods:0,key:S::CapsLock};
        let mismatched=vec![
            Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(S::Escape),keymod:M::NOMOD,repeat:false},
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::CapsLock),keymod:M::NOMOD,repeat:false},
            Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(S::CapsLock),keymod:M::NOMOD,repeat:false},
            Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
        ];
        let after_mismatch=filter_replay_events(shortcuts::ReplayOp::Release{held:esc,chord:caps},mismatched);
        assert_eq!(after_mismatch.len(),1,"only unrelated F8 release should remain: {after_mismatch:?}");
        assert!(matches!(after_mismatch[0],Event::KeyUp{scancode:Some(S::F8),..}));
        // When the compositor consumes a paired Super+F8 release without echoing it, an ordinary
        // physical F8 tap queued during release replay keeps both its press and release.
        let super_f8=Shortcut::parse("Super+F8").unwrap();
        let physical_f8=vec![
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
            Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
        ];
        let kept_f8=filter_replay_events(shortcuts::ReplayOp::Release{held:super_f8,chord:super_f8},physical_f8);
        assert_eq!(kept_f8.len(),2,"physical F8 tap during release replay must stay paired: {kept_f8:?}");
        // Same physical F8 tap split across Wait (KeyDown in deferred_events) and Inject (KeyUp polled after injection).
        let wait_deferred=vec![
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
        ];
        let inject_polled=vec![
            Event::KeyUp{timestamp:1,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
        ];
        let retained=open_physical_downs(&wait_deferred);
        let kept_split=filter_replay_events_with_retained(shortcuts::ReplayOp::Release{held:super_f8,chord:super_f8},&retained,inject_polled);
        assert_eq!(kept_split.len(),1,"split physical F8 release must be preserved: {kept_split:?}");
        // Typing physical Shift+W (without Super) while Super+Shift+F is replaying and consumed
        // by the compositor must keep both LShift press and LShift release so Shift never sticks remotely.
        let super_shift_f=Shortcut::parse("Super+Shift+F").unwrap();
        let physical_shift_w=vec![
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::LShift),keymod:M::LSHIFTMOD,repeat:false},
            Event::KeyDown{timestamp:1,window_id:1,keycode:None,scancode:Some(S::W),keymod:M::LSHIFTMOD,repeat:false},
            Event::KeyUp{timestamp:2,window_id:1,keycode:None,scancode:Some(S::W),keymod:M::LSHIFTMOD,repeat:false},
            Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::LShift),keymod:M::NOMOD,repeat:false},
        ];
        let kept_shift_w=filter_replay_events(shortcuts::ReplayOp::Tap(super_shift_f),physical_shift_w);
        assert_eq!(kept_shift_w.len(),4,"physical Shift+W must keep all four events: {kept_shift_w:?}");
        let mut input2=Input::new(false);
        let mut router2=ShortcutRouter::new();
        let mut out2=Vec::new();
        for ev in kept_shift_w {
            match ev {
                Event::KeyDown{scancode:Some(c),keymod,repeat,..}=>router2.handle_key_down(c,keymod,repeat,true,&[super_shift_f],&[],&mut input2,&mut out2,&mut |_|true),
                Event::KeyUp{scancode:Some(c),..}=>router2.handle_key_up(c,true,true,&mut input2,&mut out2,&mut |_|true),
                _=>{}
            }
        }
        assert_eq!(out2,vec![
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_press","key":0x57}),
            json!({"action":"kbd_release","key":0x57}),
            json!({"action":"kbd_release","key":0xa0}),
        ]);
        assert!(!input2.key_held(S::LShift as i32));
        // An echoed multi-modifier replay whose SDL keymod accumulates incrementally still drops cleanly.
        let incremental_echo=vec![
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::LShift),keymod:M::LSHIFTMOD,repeat:false},
            Event::KeyDown{timestamp:1,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::LSHIFTMOD|M::LGUIMOD,repeat:false},
            Event::KeyDown{timestamp:2,window_id:1,keycode:None,scancode:Some(S::F),keymod:M::LSHIFTMOD|M::LGUIMOD,repeat:false},
            Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::F),keymod:M::LSHIFTMOD|M::LGUIMOD,repeat:false},
            Event::KeyUp{timestamp:4,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::LSHIFTMOD,repeat:false},
            Event::KeyUp{timestamp:5,window_id:1,keycode:None,scancode:Some(S::LShift),keymod:M::NOMOD,repeat:false},
        ];
        assert!(filter_replay_events(shortcuts::ReplayOp::Tap(super_shift_f),incremental_echo).is_empty());
        // Typing physical Ctrl+Shift+W while Ctrl+Shift+F is replaying and consumed by the compositor
        // (and Ctrl+W while Ctrl+F is replaying) must keep all modifier presses and releases paired.
        let ctrl_shift_f=Shortcut::parse("Ctrl+Shift+F").unwrap();
        let physical_ctrl_shift_w=vec![
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyDown{timestamp:1,window_id:1,keycode:None,scancode:Some(S::LShift),keymod:M::LCTRLMOD|M::LSHIFTMOD,repeat:false},
            Event::KeyDown{timestamp:2,window_id:1,keycode:None,scancode:Some(S::W),keymod:M::LCTRLMOD|M::LSHIFTMOD,repeat:false},
            Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::W),keymod:M::LCTRLMOD|M::LSHIFTMOD,repeat:false},
            Event::KeyUp{timestamp:4,window_id:1,keycode:None,scancode:Some(S::LShift),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyUp{timestamp:5,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false},
        ];
        let kept_csw=filter_replay_events(shortcuts::ReplayOp::Tap(ctrl_shift_f),physical_ctrl_shift_w);
        assert_eq!(kept_csw.len(),6,"physical Ctrl+Shift+W must keep all six events: {kept_csw:?}");
        let mut input3=Input::new(false);
        let mut router3=ShortcutRouter::new();
        let mut out3=Vec::new();
        for ev in kept_csw {
            match ev {
                Event::KeyDown{scancode:Some(c),keymod,repeat,..}=>router3.handle_key_down(c,keymod,repeat,true,&[ctrl_shift_f],&[],&mut input3,&mut out3,&mut |_|true),
                Event::KeyUp{scancode:Some(c),..}=>router3.handle_key_up(c,true,true,&mut input3,&mut out3,&mut |_|true),
                _=>{}
            }
        }
        assert_eq!(out3,vec![
            json!({"action":"kbd_press","key":0xa2}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_press","key":0x57}),
            json!({"action":"kbd_release","key":0x57}),
            json!({"action":"kbd_release","key":0xa0}),
            json!({"action":"kbd_release","key":0xa2}),
        ]);
        assert!(!input3.key_held(S::LCtrl as i32) && !input3.key_held(S::LShift as i32));
        let physical_ctrl_w=vec![
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyDown{timestamp:1,window_id:1,keycode:None,scancode:Some(S::W),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyUp{timestamp:2,window_id:1,keycode:None,scancode:Some(S::W),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false},
        ];
        let kept_cw=filter_replay_events(shortcuts::ReplayOp::Tap(chord),physical_ctrl_w);
        assert_eq!(kept_cw.len(),4,"physical Ctrl+W must keep all four events: {kept_cw:?}");
        // When the user releases physical Super+F during the 40-ms wait and the compositor consumes
        // the injected F while delivering Super down/up transitions, no remote Win tap may leak.
        let super_f=Shortcut::parse("Super+F").unwrap();
        let mut input4=Input::new(false);
        let mut router4=ShortcutRouter::new();
        let mut out4=Vec::new();
        router4.handle_key_down(S::LGui,M::LGUIMOD,false,true,&[super_f],&[],&mut input4,&mut out4,&mut |_|true);
        router4.handle_key_down(S::F,M::LGUIMOD,false,true,&[super_f],&[],&mut input4,&mut out4,&mut |_|true);
        assert!(out4.is_empty());
        let wait_releases=vec![
            Event::KeyUp{timestamp:1,window_id:1,keycode:None,scancode:Some(S::F),keymod:M::LGUIMOD,repeat:false},
            Event::KeyUp{timestamp:2,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::NOMOD,repeat:false},
        ];
        let compositor_mod_echo=vec![
            Event::KeyDown{timestamp:3,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::LGUIMOD,repeat:false},
            Event::KeyUp{timestamp:4,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::NOMOD,repeat:false},
        ];
        let retained4=open_physical_downs(&wait_releases);
        let filtered4=filter_replay_events_with_retained(shortcuts::ReplayOp::Tap(super_f),&retained4,compositor_mod_echo);
        assert!(filtered4.is_empty(),"modifier-only echo of compositor-consumed Super+F must drop: {filtered4:?}");
        for ev in wait_releases.into_iter().chain(filtered4) {
            if let Event::KeyUp{scancode:Some(c),..}=ev {
                router4.handle_key_up(c,true,true,&mut input4,&mut out4,&mut |_|true);
            }
        }
        assert!(out4.is_empty(),"no remote Win tap may emit after blacklisted Super+F: {out4:?}");
        let multi_mod_only_echo=vec![
            Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(S::LShift),keymod:M::LSHIFTMOD,repeat:false},
            Event::KeyDown{timestamp:1,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::LSHIFTMOD|M::LGUIMOD,repeat:false},
            Event::KeyUp{timestamp:2,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::LSHIFTMOD,repeat:false},
            Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::LShift),keymod:M::NOMOD,repeat:false},
        ];
        assert!(filter_replay_events(shortcuts::ReplayOp::Tap(super_shift_f),multi_mod_only_echo).is_empty());
        // Holding unmodified F8 during Wait of a paired Super+F8 release must stay held remotely
        // when the compositor echoes the virtual Super+F8 release before physical F8 releases.
        let binds_json:serde_json::Value=serde_json::from_str(r#"[
          {"modmask":64,"key":"F8","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":64,"key":"F8","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote_wl=[Shortcut::parse("Super+Tab").unwrap()];
        for virtual_release in [
            vec![
                Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::LGUIMOD,repeat:false},
                Event::KeyUp{timestamp:4,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::NOMOD,repeat:false},
            ],
            vec![
                Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
                Event::KeyUp{timestamp:4,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::NOMOD,repeat:false},
            ],
            vec![
                Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::LGUIMOD,repeat:false},
            ],
        ] {
            let mut inp=Input::new(false);
            let mut rtr=ShortcutRouter::new();
            rtr.local_binds=shortcuts::parse_hyprland_binds(&binds_json);
            let mut msgs=Vec::new();
            rtr.handle_key_down_op(S::LGui,M::LGUIMOD,false,false,&[],&remote_wl,&mut inp,&mut msgs,&mut |_|true);
            rtr.handle_key_down_op(S::F8,M::LGUIMOD,false,false,&[],&remote_wl,&mut inp,&mut msgs,&mut |_|true);
            rtr.handle_key_up_op(S::F8,false,true,&mut inp,&mut msgs,&mut |_|true);
            assert!(msgs.is_empty());
            let wait_ev=vec![
                Event::KeyUp{timestamp:1,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::NOMOD,repeat:false},
                Event::KeyDown{timestamp:2,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
            ];
            let (ret,pmods)=open_physical_state(M::LGUIMOD,&wait_ev);
            let kept_rel=filter_replay_events_with_state(shortcuts::ReplayOp::Release{held:super_f8,chord:super_f8},&ret,pmods,virtual_release);
            assert!(kept_rel.is_empty(),"virtual Super+F8 release must not close deferred physical F8 hold: {kept_rel:?}");
            for ev in wait_ev.into_iter().chain(kept_rel) {
                match ev {
                    Event::KeyDown{scancode:Some(c),keymod,repeat,..}=>rtr.handle_key_down_op(c,keymod,repeat,false,&[],&remote_wl,&mut inp,&mut msgs,&mut |_|true),
                    Event::KeyUp{scancode:Some(c),..}=>rtr.handle_key_up_op(c,false,true,&mut inp,&mut msgs,&mut |_|true),
                    _=>{}
                }
            }
            assert_eq!(msgs,vec![json!({"action":"kbd_press","key":0x77})]);
            assert!(inp.key_held(S::F8 as i32));
            rtr.handle_key_up_op(S::F8,false,true,&mut inp,&mut msgs,&mut |_|true);
            assert_eq!(msgs,vec![
                json!({"action":"kbd_press","key":0x77}),
                json!({"action":"kbd_release","key":0x77}),
            ]);
        }
        // When both virtual F8-up and physical F8-up arrive in the same Inject batch around typing A,
        // the virtual release drops first so F8 remains held across A.
        let both_ups=vec![
            Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
            Event::KeyDown{timestamp:4,window_id:1,keycode:None,scancode:Some(S::A),keymod:M::NOMOD,repeat:false},
            Event::KeyUp{timestamp:5,window_id:1,keycode:None,scancode:Some(S::A),keymod:M::NOMOD,repeat:false},
            Event::KeyUp{timestamp:6,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
        ];
        let kept_both=filter_replay_events_with_retained(shortcuts::ReplayOp::Release{held:super_f8,chord:super_f8},&[S::F8],both_ups);
        assert_eq!(kept_both.len(),3,"virtual F8-up at t=3 must drop while physical F8-up at t=6 stays: {kept_both:?}");
        assert!(matches!(kept_both[2],Event::KeyUp{scancode:Some(S::F8),timestamp:6,..}));
        // Releasing a pre-existing physical modifier during Inject of a paired Ctrl+F8 release
        // (with the compositor consuming the virtual release) must preserve the real Ctrl-up so
        // subsequent pointer flushes never reconstruct a stale Ctrl hold, while an echoed virtual
        // Ctrl+F8 release still keeps physical Ctrl held when the user does not release it.
        let ctrl_f8=Shortcut::parse("Ctrl+F8").unwrap();
        let ctrl_f8_binds:serde_json::Value=serde_json::from_str(r#"[
          {"modmask":4,"key":"F8","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":4,"key":"F8","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let mut inp5=Input::new(false);
        let mut rtr5=ShortcutRouter::new();
        rtr5.local_binds=shortcuts::parse_hyprland_binds(&ctrl_f8_binds);
        let mut msgs5=Vec::new();
        rtr5.handle_key_down_op(S::LCtrl,M::LCTRLMOD,false,true,&[ctrl_f8],&[],&mut inp5,&mut msgs5,&mut |_|true);
        rtr5.handle_key_down_op(S::F8,M::LCTRLMOD,false,true,&[ctrl_f8],&[],&mut inp5,&mut msgs5,&mut |_|true);
        rtr5.handle_key_up_op(S::F8,true,true,&mut inp5,&mut msgs5,&mut |_|true);
        let (ret5,pmods5)=open_physical_state(M::LCTRLMOD,&[]);
        assert_eq!(ret5,vec![S::LCtrl]);
        let kept_ctrl_up=filter_replay_events_with_state(
            shortcuts::ReplayOp::Release{held:ctrl_f8,chord:ctrl_f8},
            &ret5,pmods5,
            vec![Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false}],
        );
        assert_eq!(kept_ctrl_up.len(),1,"real Ctrl-up during Inject must be preserved: {kept_ctrl_up:?}");
        rtr5.handle_key_up_op(S::LCtrl,true,true,&mut inp5,&mut msgs5,&mut |_|true);
        rtr5.flush_before_pointer(&mut inp5,&mut msgs5,true);
        assert!(msgs5.is_empty() && !inp5.key_held(S::LCtrl as i32),"{msgs5:?}");
        for echoed in [
            vec![
                Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::LCTRLMOD,repeat:false},
                Event::KeyUp{timestamp:4,window_id:1,keycode:None,scancode:Some(S::RCtrl),keymod:M::NOMOD,repeat:false},
            ],
            vec![
                Event::KeyUp{timestamp:4,window_id:1,keycode:None,scancode:Some(S::RCtrl),keymod:M::NOMOD,repeat:false},
            ],
        ] {
            let mut inp6=Input::new(false);
            let mut rtr6=ShortcutRouter::new();
            rtr6.local_binds=shortcuts::parse_hyprland_binds(&ctrl_f8_binds);
            let mut msgs6=Vec::new();
            rtr6.handle_key_down_op(S::LCtrl,M::LCTRLMOD,false,true,&[ctrl_f8],&[],&mut inp6,&mut msgs6,&mut |_|true);
            rtr6.handle_key_down_op(S::F8,M::LCTRLMOD,false,true,&[ctrl_f8],&[],&mut inp6,&mut msgs6,&mut |_|true);
            rtr6.handle_key_up_op(S::F8,true,true,&mut inp6,&mut msgs6,&mut |_|true);
            let echoed_ctrl_f8=filter_replay_events_with_state(
                shortcuts::ReplayOp::Release{held:ctrl_f8,chord:ctrl_f8},
                &ret5,pmods5,echoed,
            );
            assert!(echoed_ctrl_f8.is_empty(),"echoed virtual Ctrl+F8 release must drop without clearing physical LCtrl: {echoed_ctrl_f8:?}");
            assert!(rtr6.needs_pointer_flush(&inp6,true));
            rtr6.flush_before_pointer(&mut inp6,&mut msgs6,true);
            assert_eq!(msgs6,vec![json!({"action":"kbd_press","key":0xa2})]);
            assert!(inp6.key_held(S::LCtrl as i32));
        }
        // Release-only Ctrl+F8 (`Tap(Ctrl+F8)`) where unmodified physical F8-down was collected
        // during Wait and F8-up arrives during Inject while the compositor echoes virtual F8-down
        // but consumes its bound virtual F8-up: physical F8-up must not be consumed.
        for inject_batch in [
            vec![
                Event::KeyDown{timestamp:3,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:false},
                Event::KeyDown{timestamp:4,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::LCTRLMOD,repeat:false},
                Event::KeyUp{timestamp:5,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false},
                Event::KeyUp{timestamp:6,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
            ],
            vec![
                Event::KeyDown{timestamp:3,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:false},
                Event::KeyDown{timestamp:4,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::LCTRLMOD,repeat:false},
                Event::KeyUp{timestamp:5,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
                Event::KeyUp{timestamp:6,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false},
            ],
        ] {
            let wait_tap=vec![
                Event::KeyUp{timestamp:1,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false},
                Event::KeyDown{timestamp:2,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
            ];
            let (ret7,pmods7)=open_physical_state(M::LCTRLMOD,&wait_tap);
            assert_eq!(ret7,vec![S::F8]);
            let kept7=filter_replay_events_with_state(shortcuts::ReplayOp::Tap(ctrl_f8),&ret7,pmods7,inject_batch);
            assert_eq!(kept7.len(),1,"physical unmodified F8-up must be preserved: {kept7:?}");
            assert!(matches!(kept7[0],Event::KeyUp{scancode:Some(S::F8),..}));
        }
        // Paired Super+F8 release (`held_avoid = MOD_SUPER` -> virtual RGui+F8) where unmodified
        // physical F8-down occurred during Wait and physical F8-up follows an echoed virtual RGui-up
        // during Inject (virtual F8-up consumed): physical F8-up must be preserved.
        let mut inp8=Input::new(false);
        let mut rtr8=ShortcutRouter::new();
        rtr8.local_binds=shortcuts::parse_hyprland_binds(&binds_json);
        let mut msgs8=Vec::new();
        rtr8.handle_key_down_op(S::LGui,M::LGUIMOD,false,false,&[],&remote_wl,&mut inp8,&mut msgs8,&mut |_|true);
        rtr8.handle_key_down_op(S::F8,M::LGUIMOD,false,false,&[],&remote_wl,&mut inp8,&mut msgs8,&mut |_|true);
        rtr8.handle_key_up_op(S::F8,false,true,&mut inp8,&mut msgs8,&mut |_|true);
        let wait_tap8=vec![
            Event::KeyUp{timestamp:1,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::NOMOD,repeat:false},
            Event::KeyDown{timestamp:2,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
        ];
        let (ret8,pmods8)=open_physical_state(M::LGUIMOD,&wait_tap8);
        let kept8=filter_replay_events_with_avoid(
            shortcuts::ReplayOp::Release{held:super_f8,chord:super_f8},
            shortcuts::MOD_SUPER,0,&ret8,pmods8,
            vec![
                Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::RGui),keymod:M::NOMOD,repeat:false},
                Event::KeyUp{timestamp:4,window_id:1,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false},
            ],
        );
        assert_eq!(kept8.len(),1,"physical F8-up after echoed virtual RGui-up must stay: {kept8:?}");
        for ev in wait_tap8.into_iter().chain(kept8) {
            match ev {
                Event::KeyDown{scancode:Some(c),keymod,repeat,..}=>rtr8.handle_key_down_op(c,keymod,repeat,false,&[],&remote_wl,&mut inp8,&mut msgs8,&mut |_|true),
                Event::KeyUp{scancode:Some(c),keymod,..}=>rtr8.handle_key_up_with_mod_op(c,keymod,false,true,&mut inp8,&mut msgs8,&mut |_|true),
                _=>{}
            }
        }
        assert_eq!(msgs8,vec![
            json!({"action":"kbd_press","key":0x77}),
            json!({"action":"kbd_release","key":0x77}),
        ]);
        assert!(!inp8.key_held(S::F8 as i32));
        // Intervening MouseMotion during a compositor-consumed Super+F tap echo must preserve the
        // pointer event without reclassifying the staged synthetic Super-down/up as physical input.
        let motion_ev=Event::MouseMotion{timestamp:4,window_id:1,which:0,mousestate:sdl2::mouse::MouseState::from_sdl_state(0),x:120,y:80,xrel:5,yrel:3};
        let kept9=filter_replay_events_with_retained(
            shortcuts::ReplayOp::Tap(super_f),
            &retained4,
            vec![
                Event::KeyDown{timestamp:3,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::LGUIMOD,repeat:false},
                motion_ev,
                Event::KeyUp{timestamp:5,window_id:1,keycode:None,scancode:Some(S::LGui),keymod:M::NOMOD,repeat:false},
            ],
        );
        assert_eq!(kept9.len(),1,"only MouseMotion should remain: {kept9:?}");
        assert!(matches!(kept9[0],Event::MouseMotion{x:120,y:80,..}));
        // Conversely, an unmatched physical modifier down followed by MouseButtonDown keeps its press before the click.
        let kept10=filter_replay_events(
            shortcuts::ReplayOp::Tap(chord),
            vec![
                Event::KeyDown{timestamp:1,window_id:1,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:false},
                Event::MouseButtonDown{timestamp:2,window_id:1,which:0,mouse_btn:MouseButton::Left,clicks:1,x:100,y:100},
            ],
        );
        assert_eq!(kept10.len(),2);
        assert!(matches!(kept10[0],Event::KeyDown{scancode:Some(S::LCtrl),..}));
        assert!(matches!(kept10[1],Event::MouseButtonDown{..}));
    }
    #[test] fn coalesce_repeat_events_collapses_bursts_and_cancels_on_release_or_close(){
        use sdl2::keyboard::{Mod as M,Scancode as S};
        // Multiple queued repeats while held collapse to the newest one, letting intervening remote input run first.
        let burst=vec![
            Event::KeyDown{timestamp:1,window_id:1,keycode:None,scancode:Some(S::VolumeUp),keymod:M::NOMOD,repeat:true},
            Event::KeyDown{timestamp:2,window_id:1,keycode:None,scancode:Some(S::A),keymod:M::NOMOD,repeat:false},
            Event::KeyDown{timestamp:3,window_id:1,keycode:None,scancode:Some(S::VolumeUp),keymod:M::NOMOD,repeat:true},
            Event::KeyUp{timestamp:4,window_id:1,keycode:None,scancode:Some(S::A),keymod:M::NOMOD,repeat:false},
            Event::KeyDown{timestamp:5,window_id:1,keycode:None,scancode:Some(S::VolumeUp),keymod:M::NOMOD,repeat:true},
        ];
        let collapsed=coalesce_repeat_events(burst);
        assert_eq!(collapsed.len(),3,"{collapsed:?}");
        assert!(matches!(collapsed[0],Event::KeyDown{scancode:Some(S::A),repeat:false,..}));
        assert!(matches!(collapsed[1],Event::KeyUp{scancode:Some(S::A),..}));
        assert!(matches!(collapsed[2],Event::KeyDown{scancode:Some(S::VolumeUp),repeat:true,timestamp:5,..}));
        // Once physical KeyUp or Quit arrives, all preceding queued repeats for that hold are dropped.
        let released=vec![
            Event::KeyDown{timestamp:1,window_id:1,keycode:None,scancode:Some(S::VolumeUp),keymod:M::NOMOD,repeat:true},
            Event::KeyDown{timestamp:2,window_id:1,keycode:None,scancode:Some(S::VolumeUp),keymod:M::NOMOD,repeat:true},
            Event::KeyUp{timestamp:3,window_id:1,keycode:None,scancode:Some(S::VolumeUp),keymod:M::NOMOD,repeat:false},
        ];
        let after_up=coalesce_repeat_events(released);
        assert_eq!(after_up.len(),1,"{after_up:?}");
        assert!(matches!(after_up[0],Event::KeyUp{scancode:Some(S::VolumeUp),..}));
        let closing=vec![
            Event::KeyDown{timestamp:1,window_id:1,keycode:None,scancode:Some(S::VolumeUp),keymod:M::NOMOD,repeat:true},
            Event::Quit{timestamp:2},
        ];
        let after_quit=coalesce_repeat_events(closing);
        assert_eq!(after_quit.len(),1,"{after_quit:?}");
        assert!(matches!(after_quit[0],Event::Quit{..}));
        // Repeats already queued in the same batch as the initial press do not schedule a second replay ahead of time.
        let initial_plus_repeats=vec![
            Event::KeyDown{timestamp:1,window_id:1,keycode:None,scancode:Some(S::VolumeUp),keymod:M::NOMOD,repeat:false},
            Event::KeyDown{timestamp:2,window_id:1,keycode:None,scancode:Some(S::VolumeUp),keymod:M::NOMOD,repeat:true},
            Event::KeyDown{timestamp:3,window_id:1,keycode:None,scancode:Some(S::VolumeUp),keymod:M::NOMOD,repeat:true},
        ];
        let after_initial=coalesce_repeat_events(initial_plus_repeats);
        assert_eq!(after_initial.len(),1,"{after_initial:?}");
        assert!(matches!(after_initial[0],Event::KeyDown{scancode:Some(S::VolumeUp),repeat:false,..}));
    }
    #[cfg_attr(target_os="macos",ignore)]
    #[test] fn active_drag_coalesces_motions_with_exception_routing_enabled(){
        if std::env::var_os("UU_VIEWER_DRAG_COALESCE_CHILD").is_none(){
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","viewer::sdl::tests::active_drag_coalesces_motions_with_exception_routing_enabled","--test-threads=1"])
                .env("SDL_VIDEODRIVER","dummy")
                .env("UU_VIEWER_DRAG_COALESCE_CHILD","1")
                .output().unwrap();
            assert!(output.status.success(),"{}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));return
        }
        let mut window=Window::new().unwrap();
        window.chrome.state.grab_keys=true;
        window.chrome.state.local_shortcuts=vec![Shortcut::parse("Super+F").unwrap()];
        window.sync_keyboard_grab();
        assert!(window.routing_active);
        let id=window.canvas.window().id();
        let mut input=Input::new(false);
        let _=window.poll(&mut input);
        window.focused=true;
        assert!(input.button(1,true).is_some());
        assert!(input.pointer_held());
        for (x,y) in [(100,100),(200,200),(300,300)] {
            window._sdl.event().unwrap().push_event(Event::MouseMotion{
                timestamp:0,window_id:id,which:0,mousestate:sdl2::mouse::MouseState::from_sdl_state(1),x,y,xrel:10,yrel:10
            }).unwrap();
        }
        let (_,messages)=window.poll(&mut input);
        assert_eq!(messages.len(),1,"three drag motions should coalesce into one: {messages:?}");
        assert_eq!(messages[0]["action"],"mouse_move_absolute");
        let v=window.viewport();
        let expected_x=((300.-v.x)/v.width).clamp(0.,1.);
        assert!((messages[0]["abs_x"].as_f64().unwrap()-expected_x).abs()<0.01,"{messages:?}");
    }
    #[cfg_attr(target_os="macos",ignore)]
    #[test] fn ctrl_alt_k_activating_routing_keeps_held_ctrl_for_pointer_actions(){
        if std::env::var_os("UU_VIEWER_TOGGLE_SEED_CHILD").is_none(){
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","viewer::sdl::tests::ctrl_alt_k_activating_routing_keeps_held_ctrl_for_pointer_actions","--test-threads=1"])
                .env("SDL_VIDEODRIVER","dummy")
                .env("UU_VIEWER_TOGGLE_SEED_CHILD","1")
                .output().unwrap();
            assert!(output.status.success(),"{}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));return
        }
        use sdl2::keyboard::{Mod as M,Scancode as S};
        use serde_json::json;
        let dir=std::env::temp_dir().join(format!("uu-viewer-toggle-seed-{}",std::process::id()));
        let _=std::fs::create_dir_all(&dir);
        std::env::set_var("UU_CONFIG",dir.join("config.json"));
        let mut window=Window::new().unwrap();
        window.chrome.state.grab_keys=false;
        window.chrome.state.local_shortcuts=vec![Shortcut::parse("Super+F").unwrap()];
        window.chrome.state.remote_shortcuts.clear();
        window.sync_keyboard_grab();
        assert!(!window.routing_active);
        let id=window.canvas.window().id();
        let mut input=Input::new(false);
        let _=window.poll(&mut input);
        window.focused=true;
        let ev=window._sdl.event().unwrap();
        for e in [
            Event::KeyDown{timestamp:1,window_id:id,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyDown{timestamp:2,window_id:id,keycode:None,scancode:Some(S::LAlt),keymod:M::LCTRLMOD|M::LALTMOD,repeat:false},
            Event::KeyDown{timestamp:3,window_id:id,keycode:None,scancode:Some(S::K),keymod:M::LCTRLMOD|M::LALTMOD,repeat:false},
            Event::KeyUp{timestamp:4,window_id:id,keycode:None,scancode:Some(S::K),keymod:M::LCTRLMOD|M::LALTMOD,repeat:false},
            Event::KeyUp{timestamp:5,window_id:id,keycode:None,scancode:Some(S::LAlt),keymod:M::LCTRLMOD,repeat:false},
        ] { ev.push_event(e).unwrap(); }
        let (_,toggle_msgs)=window.poll(&mut input);
        assert!(window.state().grab_keys && window.routing_active);
        assert!(!input.key_held(S::LCtrl as i32) && !input.key_held(S::LAlt as i32), "{toggle_msgs:?}");
        for e in [
            Event::MouseButtonDown{timestamp:6,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:200,y:200},
            Event::MouseButtonUp{timestamp:7,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:200,y:200},
            Event::MouseWheel{timestamp:8,window_id:id,which:0,x:0,y:1,direction:sdl2::mouse::MouseWheelDirection::Normal,precise_x:0.,precise_y:1.,mouse_x:200,mouse_y:200},
            Event::KeyUp{timestamp:9,window_id:id,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false},
        ] { ev.push_event(e).unwrap(); }
        let (_,pointer_msgs)=window.poll(&mut input);
        assert_eq!(pointer_msgs,vec![
            json!({"action":"kbd_press","key":0xa2}),
            json!({"action":"mouse_press","button":1}),
            json!({"action":"mouse_release","button":1}),
            json!({"action":"mouse_scroll","delta_x":0,"delta_y":120}),
            json!({"action":"kbd_release","key":0xa2}),
        ]);
        let _=std::fs::remove_dir_all(&dir);
        std::env::remove_var("UU_CONFIG");
    }
    #[cfg_attr(target_os="macos",ignore)]
    #[test] fn open_control_center_still_replays_local_shortcuts_and_blocks_remote_keys(){
        if std::env::var_os("UU_VIEWER_MENU_SHORTCUT_CHILD").is_none(){
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","viewer::sdl::tests::open_control_center_still_replays_local_shortcuts_and_blocks_remote_keys","--test-threads=1"])
                .env("SDL_VIDEODRIVER","dummy")
                .env("UU_VIEWER_MENU_SHORTCUT_CHILD","1")
                .output().unwrap();
            assert!(output.status.success(),"{}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));return
        }
        use sdl2::keyboard::{Mod as M,Scancode as S};
        let mut window=Window::new().unwrap();
        window.chrome.state.grab_keys=false;
        window.chrome.state.remote_shortcuts=vec![Shortcut::parse("Super+Tab").unwrap()];
        window.chrome.state.local_shortcuts.clear();
        window.sync_keyboard_grab();
        assert!(window.routing_active);
        let id=window.canvas.window().id();
        let mut input=Input::new(false);
        let _=window.poll(&mut input);
        window.focused=true;
        let ev=window._sdl.event().unwrap();
        // Open control center with Ctrl+Alt+M, then press local Super+F while menu is open.
        for e in [
            Event::KeyDown{timestamp:1,window_id:id,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyDown{timestamp:2,window_id:id,keycode:None,scancode:Some(S::LAlt),keymod:M::LCTRLMOD|M::LALTMOD,repeat:false},
            Event::KeyDown{timestamp:3,window_id:id,keycode:None,scancode:Some(S::M),keymod:M::LCTRLMOD|M::LALTMOD,repeat:false},
            Event::KeyUp{timestamp:4,window_id:id,keycode:None,scancode:Some(S::M),keymod:M::LCTRLMOD|M::LALTMOD,repeat:false},
            Event::KeyUp{timestamp:5,window_id:id,keycode:None,scancode:Some(S::LAlt),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyUp{timestamp:6,window_id:id,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false},
            Event::KeyDown{timestamp:7,window_id:id,keycode:None,scancode:Some(S::LGui),keymod:M::LGUIMOD,repeat:false},
            Event::KeyDown{timestamp:8,window_id:id,keycode:None,scancode:Some(S::F),keymod:M::LGUIMOD,repeat:false},
            Event::KeyUp{timestamp:9,window_id:id,keycode:None,scancode:Some(S::F),keymod:M::LGUIMOD,repeat:false},
            Event::KeyUp{timestamp:10,window_id:id,keycode:None,scancode:Some(S::LGui),keymod:M::NOMOD,repeat:false},
        ] { ev.push_event(e).unwrap(); }
        let (_,msgs)=window.poll(&mut input);
        assert!(window.chrome.menu.open);
        assert!(msgs.is_empty(),"{msgs:?}");
        assert_eq!(window.replay_job.as_ref().map(|j|j.op),Some(shortcuts::ReplayOp::Tap(Shortcut::parse("Super+F").unwrap())));
        window.replay_job=None;
        let (_,msgs)=window.poll(&mut input);
        assert!(msgs.is_empty(),"{msgs:?}");
        // Whitelisted remote Super+Tab and regular typing do not replay or forward while menu is open.
        for e in [
            Event::KeyDown{timestamp:11,window_id:id,keycode:None,scancode:Some(S::LGui),keymod:M::LGUIMOD,repeat:false},
            Event::KeyDown{timestamp:12,window_id:id,keycode:None,scancode:Some(S::Tab),keymod:M::LGUIMOD,repeat:false},
            Event::KeyUp{timestamp:13,window_id:id,keycode:None,scancode:Some(S::Tab),keymod:M::LGUIMOD,repeat:false},
            Event::KeyUp{timestamp:14,window_id:id,keycode:None,scancode:Some(S::LGui),keymod:M::NOMOD,repeat:false},
            Event::KeyDown{timestamp:15,window_id:id,keycode:None,scancode:Some(S::A),keymod:M::NOMOD,repeat:false},
            Event::KeyUp{timestamp:16,window_id:id,keycode:None,scancode:Some(S::A),keymod:M::NOMOD,repeat:false},
            Event::KeyDown{timestamp:17,window_id:id,keycode:None,scancode:Some(S::Escape),keymod:M::NOMOD,repeat:false},
            Event::KeyUp{timestamp:18,window_id:id,keycode:None,scancode:Some(S::Escape),keymod:M::NOMOD,repeat:false},
        ] { ev.push_event(e).unwrap(); }
        let (_,msgs)=window.poll(&mut input);
        assert!(window.replay_job.is_none());
        assert!(msgs.is_empty(),"{msgs:?}");
        assert!(!window.chrome.menu.open);
    }
    #[cfg_attr(target_os="macos",ignore)]
    #[test] fn focus_lost_suppresses_routed_keys_and_local_replays_until_focus_returns(){
        if std::env::var_os("UU_VIEWER_FOCUS_GATE_CHILD").is_none(){
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","viewer::sdl::tests::focus_lost_suppresses_routed_keys_and_local_replays_until_focus_returns","--test-threads=1"])
                .env("SDL_VIDEODRIVER","dummy")
                .env("UU_VIEWER_FOCUS_GATE_CHILD","1")
                .output().unwrap();
            assert!(output.status.success(),"{}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));return
        }
        use sdl2::keyboard::{Mod as M,Scancode as S};
        use serde_json::json;
        let mut window=Window::new().unwrap();
        window.chrome.state.grab_keys=false;
        window.chrome.state.remote_shortcuts=vec![Shortcut::parse("Super+Tab").unwrap()];
        window.chrome.state.local_shortcuts.clear();
        window.sync_keyboard_grab();
        assert!(window.routing_active);
        let id=window.canvas.window().id();
        let mut input=Input::new(false);
        let _=window.poll(&mut input);
        window.focused=true;
        let ev=window._sdl.event().unwrap();
        for e in [
            Event::KeyDown{timestamp:1,window_id:id,keycode:None,scancode:Some(S::W),keymod:M::NOMOD,repeat:false},
            Event::Window{timestamp:2,window_id:id,win_event:WindowEvent::FocusLost},
            Event::KeyDown{timestamp:3,window_id:id,keycode:None,scancode:Some(S::A),keymod:M::NOMOD,repeat:false},
            Event::KeyDown{timestamp:4,window_id:id,keycode:None,scancode:Some(S::LGui),keymod:M::LGUIMOD,repeat:false},
            Event::KeyDown{timestamp:5,window_id:id,keycode:None,scancode:Some(S::F),keymod:M::LGUIMOD,repeat:false},
            Event::KeyUp{timestamp:6,window_id:id,keycode:None,scancode:Some(S::F),keymod:M::LGUIMOD,repeat:false},
            Event::KeyUp{timestamp:7,window_id:id,keycode:None,scancode:Some(S::LGui),keymod:M::NOMOD,repeat:false},
        ] { ev.push_event(e).unwrap(); }
        let (_,msgs)=window.poll(&mut input);
        assert!(!window.focused);
        assert!(window.replay_job.is_none());
        assert_eq!(msgs,vec![
            json!({"action":"kbd_press","key":0x57}),
            json!({"action":"kbd_release","key":0x57}),
        ]);
        for e in [
            Event::Window{timestamp:8,window_id:id,win_event:WindowEvent::FocusGained},
            Event::KeyDown{timestamp:9,window_id:id,keycode:None,scancode:Some(S::B),keymod:M::NOMOD,repeat:false},
            Event::KeyUp{timestamp:10,window_id:id,keycode:None,scancode:Some(S::B),keymod:M::NOMOD,repeat:false},
        ] { ev.push_event(e).unwrap(); }
        let (_,msgs)=window.poll(&mut input);
        assert!(window.focused);
        assert_eq!(msgs,vec![
            json!({"action":"kbd_press","key":0x42}),
            json!({"action":"kbd_release","key":0x42}),
        ]);
    }
    #[cfg_attr(target_os="macos",ignore)]
    #[test] fn pre_injection_focus_loss_cancels_pending_replay_and_split_wait_inject_tap_stays_paired(){
        if std::env::var_os("UU_VIEWER_WAIT_FOCUS_CHILD").is_none(){
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","viewer::sdl::tests::pre_injection_focus_loss_cancels_pending_replay_and_split_wait_inject_tap_stays_paired","--test-threads=1"])
                .env("SDL_VIDEODRIVER","dummy")
                .env("UU_VIEWER_WAIT_FOCUS_CHILD","1")
                .output().unwrap();
            assert!(output.status.success(),"{}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));return
        }
        use sdl2::keyboard::{Mod as M,Scancode as S};
        use serde_json::json;
        let mut window=Window::new().unwrap();
        window.chrome.state.grab_keys=false;
        window.chrome.state.remote_shortcuts=vec![Shortcut::parse("Super+Tab").unwrap()];
        window.chrome.state.local_shortcuts.clear();
        window.sync_keyboard_grab();
        assert!(window.routing_active);
        let id=window.canvas.window().id();
        let mut input=Input::new(false);
        let _=window.poll(&mut input);
        window.focused=true;
        let ev=window._sdl.event().unwrap();
        // Start Super+F local replay (entering the 40-ms Wait phase) while W is remotely held.
        for e in [
            Event::KeyDown{timestamp:1,window_id:id,keycode:None,scancode:Some(S::W),keymod:M::NOMOD,repeat:false},
            Event::KeyDown{timestamp:2,window_id:id,keycode:None,scancode:Some(S::LGui),keymod:M::LGUIMOD,repeat:false},
            Event::KeyDown{timestamp:3,window_id:id,keycode:None,scancode:Some(S::F),keymod:M::LGUIMOD,repeat:false},
        ] { ev.push_event(e).unwrap(); }
        let (_,msgs)=window.poll(&mut input);
        assert_eq!(msgs,vec![json!({"action":"kbd_press","key":0x57})]);
        assert!(window.replay_job.is_some());
        // Expire the pre-injection wait with FocusLost queued: advance_replay must cancel without spawning Inject.
        if let Some(job)=window.replay_job.as_mut() {
            job.stage=ReplayStage::Wait(std::time::Instant::now()-std::time::Duration::from_millis(1));
        }
        ev.push_event(Event::Window{timestamp:4,window_id:id,win_event:WindowEvent::FocusLost}).unwrap();
        let (_,msgs)=window.poll(&mut input);
        assert!(window.replay_job.is_none());
        assert!(!window.focused);
        assert_eq!(msgs,vec![json!({"action":"kbd_release","key":0x57})]);
        // Regain focus and verify a physical F8 tap split across Wait (down) and Inject (up) stays paired.
        ev.push_event(Event::Window{timestamp:5,window_id:id,win_event:WindowEvent::FocusGained}).unwrap();
        let _=window.poll(&mut input);
        assert!(window.focused);
        let super_f8=Shortcut::parse("Super+F8").unwrap();
        let rel_op=shortcuts::ReplayOp::Release{held:super_f8,chord:super_f8};
        window.replay_job=Some(ReplayJob{
            op:rel_op,held_avoid:0,tap_avoid:0,keysyms:(0,0),prev_submap:String::new(),
            stage:ReplayStage::Wait(std::time::Instant::now()+std::time::Duration::from_secs(5)),
        });
        ev.push_event(Event::KeyDown{timestamp:6,window_id:id,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false}).unwrap();
        assert!(window.advance_replay());
        window.replay_job=None;
        ev.push_event(Event::KeyUp{timestamp:7,window_id:id,keycode:None,scancode:Some(S::F8),keymod:M::NOMOD,repeat:false}).unwrap();
        window.finish_injected_replay(rel_op,0,0,String::new(),true,None);
        let (_,msgs)=window.poll(&mut input);
        assert_eq!(msgs,vec![
            json!({"action":"kbd_press","key":0x77}),
            json!({"action":"kbd_release","key":0x77}),
        ]);
        assert!(!input.key_held(S::F8 as i32));
    }
    #[cfg_attr(target_os="macos",ignore)]
    #[test] fn disabling_routing_from_menu_with_remapped_capslock_releases_ctrl_and_hold_release_preserves_ctrl(){
        if std::env::var_os("UU_VIEWER_NOCAPS_DEACTIVATE_CHILD").is_none(){
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","viewer::sdl::tests::disabling_routing_from_menu_with_remapped_capslock_releases_ctrl_and_hold_release_preserves_ctrl","--test-threads=1"])
                .env("SDL_VIDEODRIVER","dummy")
                .env("UU_VIEWER_NOCAPS_DEACTIVATE_CHILD","1")
                .output().unwrap();
            assert!(output.status.success(),"{}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));return
        }
        use sdl2::keyboard::{Mod as M,Scancode as S};
        use serde_json::json;
        fn nocaps_keymap(code:S)->i32{
            if code==S::CapsLock { S::LCtrl as i32 | (1<<30) } else { shortcuts::active_keycode_for_scancode(code) }
        }
        let dir=std::env::temp_dir().join(format!("uu-viewer-nocaps-deactivate-{}",std::process::id()));
        let _=std::fs::create_dir_all(&dir);
        std::env::set_var("UU_CONFIG",dir.join("config.json"));
        let mut window=Window::new().unwrap();
        window.key_router.set_keymap(nocaps_keymap);
        window.chrome.state.grab_keys=true;
        window.chrome.state.local_shortcuts=vec![Shortcut::parse("Ctrl+F8").unwrap()];
        window.chrome.state.remote_shortcuts.clear();
        window.sync_keyboard_grab();
        assert!(window.routing_active);
        let id=window.canvas.window().id();
        let mut input=Input::new(false);
        let _=window.poll(&mut input);
        window.focused=true;
        let ev=window._sdl.event().unwrap();
        // Hold CapsLock (mapped to Control_L) past MOD_WAIT so LCtrl is forwarded to Input.
        ev.push_event(Event::KeyDown{timestamp:1,window_id:id,keycode:None,scancode:Some(S::CapsLock),keymod:M::LCTRLMOD,repeat:false}).unwrap();
        let (_,m0)=window.poll(&mut input);
        assert!(m0.is_empty());
        std::thread::sleep(std::time::Duration::from_millis(220));
        let (_,m1)=window.poll(&mut input);
        assert_eq!(m1,vec![json!({"action":"kbd_press","key":0xa2})]);
        assert!(input.key_held(S::LCtrl as i32));
        // Open the menu, select local-first with the mouse, close the menu, and release CapsLock.
        let size=window.canvas.window().size();
        let tab=hud::tab_rect(window.chrome.font.as_ref(),size,window.chrome.scale);
        let (tx,ty)=((tab.x+tab.w/2.) as i32,(tab.y+tab.h/2.) as i32);
        ev.push_event(Event::MouseButtonDown{timestamp:2,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:tx,y:ty}).unwrap();
        ev.push_event(Event::MouseButtonUp{timestamp:3,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:tx,y:ty}).unwrap();
        let _=window.poll(&mut input);
        assert!(window.chrome.menu.open);
        window.chrome.menu.category=5;
        let (_,lay)=window.menu_layout();
        let origin=window.menu_origin(&lay);
        let (opt,_)=lay.items.iter().find(|(_,h)|matches!(h,hud::Hit::Option(5,1))).unwrap();
        let (ox,oy)=((origin.0+opt.x+opt.w/2.) as i32,(origin.1+opt.y+opt.h/2.) as i32);
        ev.push_event(Event::MouseButtonDown{timestamp:4,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:ox,y:oy}).unwrap();
        ev.push_event(Event::MouseButtonUp{timestamp:5,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:ox,y:oy}).unwrap();
        // Click outside the menu to close it, then release CapsLock and perform a remote click + scroll.
        ev.push_event(Event::MouseButtonDown{timestamp:6,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:5,y:5}).unwrap();
        ev.push_event(Event::MouseButtonUp{timestamp:7,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:5,y:5}).unwrap();
        ev.push_event(Event::KeyUp{timestamp:8,window_id:id,keycode:None,scancode:Some(S::CapsLock),keymod:M::NOMOD,repeat:false}).unwrap();
        ev.push_event(Event::MouseButtonDown{timestamp:9,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300}).unwrap();
        ev.push_event(Event::MouseButtonUp{timestamp:10,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300}).unwrap();
        ev.push_event(Event::MouseWheel{timestamp:11,window_id:id,which:0,x:0,y:1,direction:sdl2::mouse::MouseWheelDirection::Normal,precise_x:0.,precise_y:1.,mouse_x:300,mouse_y:300}).unwrap();
        let (_,m2)=window.poll(&mut input);
        assert!(!window.routing_active && !window.chrome.menu.open);
        assert!(!input.key_held(S::LCtrl as i32) && !input.key_held(S::CapsLock as i32));
        assert_eq!(m2,vec![
            json!({"action":"kbd_release","key":0xa2}),
            json!({"action":"mouse_press","button":1}),
            json!({"action":"mouse_release","button":1}),
            json!({"action":"mouse_scroll","delta_x":0,"delta_y":120}),
        ]);
        // Re-enable remote-first with paired Ctrl+F8 binds: holding physical LCtrl across F8 release
        // when the compositor consumes F8-up and echoes virtual RCtrl-up must keep LCtrl held for Ctrl-click.
        window.key_router.set_keymap(shortcuts::active_keycode_for_scancode);
        let ctrl_f8_binds:serde_json::Value=serde_json::from_str(r#"[
          {"modmask":4,"key":"F8","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":4,"key":"F8","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        window.key_router.local_binds=shortcuts::parse_hyprland_binds(&ctrl_f8_binds);
        window.key_router.binds_loaded=true;
        window.chrome.state.grab_keys=true;
        window.sync_keyboard_grab();
        assert!(window.routing_active);
        let ctrl_f8=Shortcut::parse("Ctrl+F8").unwrap();
        ev.push_event(Event::KeyDown{timestamp:12,window_id:id,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:false}).unwrap();
        ev.push_event(Event::KeyDown{timestamp:13,window_id:id,keycode:None,scancode:Some(S::F8),keymod:M::LCTRLMOD,repeat:false}).unwrap();
        let (_,m3)=window.poll(&mut input);
        assert!(m3.is_empty());
        let hold_job=window.replay_job.take().unwrap();
        assert_eq!(hold_job.op,shortcuts::ReplayOp::Hold(ctrl_f8));
        assert_eq!(hold_job.held_avoid,shortcuts::MOD_CTRL);
        window.finish_injected_replay(hold_job.op,hold_job.held_avoid,hold_job.tap_avoid,hold_job.prev_submap,true,None);
        ev.push_event(Event::KeyUp{timestamp:14,window_id:id,keycode:None,scancode:Some(S::F8),keymod:M::LCTRLMOD,repeat:false}).unwrap();
        let (_,m4)=window.poll(&mut input);
        assert!(m4.is_empty());
        let rel_job=window.replay_job.take().unwrap();
        assert_eq!(rel_job.op,shortcuts::ReplayOp::Release{held:ctrl_f8,chord:ctrl_f8});
        assert_eq!(rel_job.held_avoid,shortcuts::MOD_CTRL);
        // Compositor consumes F8-up and echoes only virtual RCtrl-up while physical LCtrl stays down.
        ev.push_event(Event::KeyUp{timestamp:15,window_id:id,keycode:None,scancode:Some(S::RCtrl),keymod:M::NOMOD,repeat:false}).unwrap();
        window.finish_injected_replay(rel_job.op,rel_job.held_avoid,rel_job.tap_avoid,rel_job.prev_submap,true,None);
        ev.push_event(Event::MouseButtonDown{timestamp:16,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300}).unwrap();
        ev.push_event(Event::MouseButtonUp{timestamp:17,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300}).unwrap();
        ev.push_event(Event::KeyUp{timestamp:18,window_id:id,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false}).unwrap();
        let (_,m5)=window.poll(&mut input);
        assert_eq!(m5,vec![
            json!({"action":"kbd_press","key":0xa2}),
            json!({"action":"mouse_press","button":1}),
            json!({"action":"mouse_release","button":1}),
            json!({"action":"kbd_release","key":0xa2}),
        ]);
        // Remote-first with empty exception lists (non-router Window path) and nocaps_keymap:
        // holding LCtrl across a CapsLock tap keeps Ctrl held for pointer clicks and scrolling.
        window.key_router.set_keymap(nocaps_keymap);
        window.chrome.state.local_shortcuts.clear();
        window.chrome.state.remote_shortcuts.clear();
        window.sync_keyboard_grab();
        assert!(!window.routing_active);
        for e in [
            Event::KeyDown{timestamp:19,window_id:id,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyDown{timestamp:20,window_id:id,keycode:None,scancode:Some(S::CapsLock),keymod:M::LCTRLMOD,repeat:false},
            Event::KeyUp{timestamp:21,window_id:id,keycode:None,scancode:Some(S::CapsLock),keymod:M::NOMOD,repeat:false},
            Event::MouseButtonDown{timestamp:22,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300},
            Event::MouseButtonUp{timestamp:23,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300},
            Event::MouseWheel{timestamp:24,window_id:id,which:0,x:0,y:1,direction:sdl2::mouse::MouseWheelDirection::Normal,precise_x:0.,precise_y:1.,mouse_x:300,mouse_y:300},
        ] { ev.push_event(e).unwrap(); }
        let (_,m6)=window.poll(&mut input);
        assert!(input.key_held(S::LCtrl as i32),"{m6:?}");
        assert_eq!(m6,vec![
            json!({"action":"kbd_press","key":0xa2}),
            json!({"action":"mouse_press","button":1}),
            json!({"action":"mouse_release","button":1}),
            json!({"action":"mouse_scroll","delta_x":0,"delta_y":120}),
        ]);
        ev.push_event(Event::KeyUp{timestamp:25,window_id:id,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false}).unwrap();
        let (_,m7)=window.poll(&mut input);
        assert_eq!(m7,vec![json!({"action":"kbd_release","key":0xa2})]);
        assert!(!input.key_held(S::LCtrl as i32));
        // Active routing across multiple poll ticks with nocaps_keymap: hold CapsLock, begin a
        // Ctrl-drag, press LCtrl, move the pointer, then release only LCtrl on separate polls.
        window.chrome.state.local_shortcuts=vec![Shortcut::parse("Super+F").unwrap()];
        window.sync_keyboard_grab();
        assert!(window.routing_active);
        let _=window.poll(&mut input);
        ev.push_event(Event::KeyDown{timestamp:26,window_id:id,keycode:None,scancode:Some(S::CapsLock),keymod:M::LCTRLMOD,repeat:false}).unwrap();
        let (_,m8)=window.poll(&mut input);
        assert!(m8.is_empty());
        ev.push_event(Event::MouseButtonDown{timestamp:27,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300}).unwrap();
        ev.push_event(Event::MouseMotion{timestamp:28,window_id:id,which:0,mousestate:sdl2::mouse::MouseState::from_sdl_state(1),x:310,y:300,xrel:10,yrel:0}).unwrap();
        let (_,m9)=window.poll(&mut input);
        assert_eq!(m9[0],json!({"action":"kbd_press","key":0xa2}));
        assert_eq!(m9[1],json!({"action":"mouse_press","button":1}));
        assert!(input.key_held(S::LCtrl as i32) && input.key_held(S::CapsLock as i32));
        ev.push_event(Event::KeyDown{timestamp:29,window_id:id,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:false}).unwrap();
        let (_,m10)=window.poll(&mut input);
        assert!(m10.is_empty());
        ev.push_event(Event::MouseMotion{timestamp:30,window_id:id,which:0,mousestate:sdl2::mouse::MouseState::from_sdl_state(1),x:320,y:300,xrel:10,yrel:0}).unwrap();
        let (_,m11)=window.poll(&mut input);
        assert!(!m11.iter().any(|m|m["action"]=="kbd_press"||m["action"]=="kbd_release"),"{m11:?}");
        ev.push_event(Event::KeyUp{timestamp:31,window_id:id,keycode:None,scancode:Some(S::LCtrl),keymod:M::LCTRLMOD,repeat:false}).unwrap();
        let (_,m12)=window.poll(&mut input);
        assert!(m12.is_empty() && input.key_held(S::LCtrl as i32),"CapsLock must still own remote Ctrl across polls: {m12:?}");
        ev.push_event(Event::MouseButtonUp{timestamp:32,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:320,y:300}).unwrap();
        ev.push_event(Event::KeyUp{timestamp:33,window_id:id,keycode:None,scancode:Some(S::CapsLock),keymod:M::NOMOD,repeat:false}).unwrap();
        let (_,m13)=window.poll(&mut input);
        assert_eq!(m13,vec![
            json!({"action":"mouse_release","button":1}),
            json!({"action":"kbd_release","key":0xa2}),
        ]);
        assert!(!input.key_held(S::LCtrl as i32));
        // Regain focus while both CapsLock (Control_L) and LCtrl are already held: tap C, release
        // CapsLock with LCTRLMOD still present, click, then release LCtrl.
        ev.push_event(Event::Window{timestamp:34,window_id:id,win_event:WindowEvent::FocusLost}).unwrap();
        ev.push_event(Event::Window{timestamp:35,window_id:id,win_event:WindowEvent::FocusGained}).unwrap();
        ev.push_event(Event::KeyDown{timestamp:36,window_id:id,keycode:None,scancode:Some(S::C),keymod:M::LCTRLMOD,repeat:false}).unwrap();
        ev.push_event(Event::KeyUp{timestamp:37,window_id:id,keycode:None,scancode:Some(S::C),keymod:M::LCTRLMOD,repeat:false}).unwrap();
        ev.push_event(Event::KeyUp{timestamp:38,window_id:id,keycode:None,scancode:Some(S::CapsLock),keymod:M::LCTRLMOD,repeat:false}).unwrap();
        ev.push_event(Event::MouseButtonDown{timestamp:39,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300}).unwrap();
        ev.push_event(Event::MouseButtonUp{timestamp:40,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300}).unwrap();
        let (_,m14)=window.poll(&mut input);
        assert!(input.key_held(S::LCtrl as i32),"{m14:?}");
        assert_eq!(m14,vec![
            json!({"action":"kbd_press","key":0xa2}),
            json!({"action":"kbd_press","key":0x43}),
            json!({"action":"kbd_release","key":0x43}),
            json!({"action":"mouse_press","button":1}),
            json!({"action":"mouse_release","button":1}),
        ]);
        ev.push_event(Event::KeyUp{timestamp:41,window_id:id,keycode:None,scancode:Some(S::LCtrl),keymod:M::NOMOD,repeat:false}).unwrap();
        let (_,m15)=window.poll(&mut input);
        assert_eq!(m15,vec![json!({"action":"kbd_release","key":0xa2})]);
        assert!(!input.key_held(S::LCtrl as i32));
        // Local-first with empty remote_shortcuts (inactive router): pressing Shift while Super is
        // held drops Shift-down locally, and releasing Super before clicking/scrolling restores Shift.
        window.chrome.state.grab_keys=false;
        window.chrome.state.local_shortcuts.clear();
        window.chrome.state.remote_shortcuts.clear();
        window.sync_keyboard_grab();
        assert!(!window.routing_active);
        let _=window.poll(&mut input);
        for e in [
            Event::KeyDown{timestamp:42,window_id:id,keycode:None,scancode:Some(S::LGui),keymod:M::LGUIMOD,repeat:false},
            Event::KeyDown{timestamp:43,window_id:id,keycode:None,scancode:Some(S::LShift),keymod:M::LGUIMOD|M::LSHIFTMOD,repeat:false},
            Event::KeyUp{timestamp:44,window_id:id,keycode:None,scancode:Some(S::LGui),keymod:M::LSHIFTMOD,repeat:false},
            Event::MouseButtonDown{timestamp:45,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300},
            Event::MouseButtonUp{timestamp:46,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300},
            Event::MouseWheel{timestamp:47,window_id:id,which:0,x:0,y:1,direction:sdl2::mouse::MouseWheelDirection::Normal,precise_x:0.,precise_y:1.,mouse_x:300,mouse_y:300},
        ] { ev.push_event(e).unwrap(); }
        let (_,m16)=window.poll(&mut input);
        assert!(input.key_held(S::LShift as i32) && !input.key_held(S::LGui as i32),"{m16:?}");
        assert_eq!(m16,vec![
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"mouse_press","button":1}),
            json!({"action":"mouse_release","button":1}),
            json!({"action":"mouse_scroll","delta_x":0,"delta_y":120}),
        ]);
        ev.push_event(Event::KeyUp{timestamp:48,window_id:id,keycode:None,scancode:Some(S::LShift),keymod:M::NOMOD,repeat:false}).unwrap();
        let (_,m17)=window.poll(&mut input);
        assert_eq!(m17,vec![json!({"action":"kbd_release","key":0xa0})]);
        assert!(!input.key_held(S::LShift as i32));
        // Swallowed Shift-down while the control center is open, then mouse-close, C tap (creates
        // Synthetic(LShift)), mouse click (transfers ownership to Physical(LShift)), and Shift-up.
        window.chrome.menu.open=true;
        ev.push_event(Event::KeyDown{timestamp:49,window_id:id,keycode:None,scancode:Some(S::LShift),keymod:M::LSHIFTMOD,repeat:false}).unwrap();
        let (_,m18)=window.poll(&mut input);
        assert!(m18.is_empty() && !input.key_held(S::LShift as i32));
        ev.push_event(Event::MouseButtonDown{timestamp:50,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:10,y:700}).unwrap();
        ev.push_event(Event::MouseButtonUp{timestamp:51,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:10,y:700}).unwrap();
        let (_,m19)=window.poll(&mut input);
        assert!(!window.chrome.menu.open && m19.is_empty());
        for e in [
            Event::KeyDown{timestamp:52,window_id:id,keycode:None,scancode:Some(S::C),keymod:M::LSHIFTMOD,repeat:false},
            Event::KeyUp{timestamp:53,window_id:id,keycode:None,scancode:Some(S::C),keymod:M::LSHIFTMOD,repeat:false},
            Event::MouseButtonDown{timestamp:54,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300},
            Event::MouseButtonUp{timestamp:55,window_id:id,which:0,mouse_btn:MouseButton::Left,clicks:1,x:300,y:300},
            Event::KeyUp{timestamp:56,window_id:id,keycode:None,scancode:Some(S::LShift),keymod:M::NOMOD,repeat:false},
        ] { ev.push_event(e).unwrap(); }
        let (_,m20)=window.poll(&mut input);
        assert_eq!(m20,vec![
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_press","key":0x43}),
            json!({"action":"kbd_release","key":0x43}),
            json!({"action":"mouse_press","button":1}),
            json!({"action":"mouse_release","button":1}),
            json!({"action":"kbd_release","key":0xa0}),
        ]);
        assert!(!input.key_held(S::LShift as i32) && input.release_all().is_empty());
        let _=std::fs::remove_dir_all(&dir);
        std::env::remove_var("UU_CONFIG");
    }
    #[test] fn mac_target_forwards_os_key_repeats_while_non_mac_drops_them(){
        use sdl2::keyboard::{Mod,Scancode};
        let vp=Viewport::fit((800,600),(1920,1080));
        let down=|scan,repeat| Event::KeyDown{timestamp:0,window_id:1,keycode:None,scancode:Some(scan),keymod:Mod::NOMOD,repeat};
        let up=|scan| Event::KeyUp{timestamp:0,window_id:1,keycode:None,scancode:Some(scan),keymod:Mod::NOMOD,repeat:false};
        // Non-Mac host: OS repeats are dropped so host-side repeat never doubles.
        let mut pc=Input::default();let mut focused=true;
        let (_,out)=translate([down(Scancode::A,false),down(Scancode::A,true),down(Scancode::A,true),up(Scancode::A)],&mut pc,vp,&mut focused);
        assert_eq!(out,vec![serde_json::json!({"action":"kbd_press","key":0x41}),serde_json::json!({"action":"kbd_release","key":0x41})]);
        // Mac host: OS repeats on held regular keys re-send kbd_press; modifiers never repeat.
        let mut mac=Input::default();mac.set_mac(true);
        let (_,out)=translate([down(Scancode::A,false),down(Scancode::A,true),down(Scancode::A,true),up(Scancode::A)],&mut mac,vp,&mut focused);
        assert_eq!(out,vec![
            serde_json::json!({"action":"kbd_press","key":0}),
            serde_json::json!({"action":"kbd_press","key":0}),
            serde_json::json!({"action":"kbd_press","key":0}),
            serde_json::json!({"action":"kbd_release","key":0}),
        ]);
        assert!(mac.release_all().is_empty());
    }
    #[cfg_attr(target_os="macos",ignore)]
    #[test] fn live_reloads_shortcut_preferences_on_focus_and_preserves_lists_across_hud_saves(){
        const CHILD:&str="UU_VIEWER_LIVE_SHORTCUT_RELOAD_CHILD";
        if std::env::var_os(CHILD).is_none(){
            let dir=std::env::temp_dir().join(format!("uu-viewer-live-shortcuts-{}-{}",std::process::id(),rand::random::<u64>()));
            std::fs::create_dir_all(&dir).unwrap();
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","viewer::sdl::tests::live_reloads_shortcut_preferences_on_focus_and_preserves_lists_across_hud_saves","--test-threads=1"])
                .env("SDL_VIDEODRIVER","dummy")
                .env("UU_CONFIG",dir.join("config.json"))
                .env(CHILD,"1")
                .output().unwrap();
            let _=std::fs::remove_dir_all(&dir);
            assert!(output.status.success(),"{}{}",String::from_utf8_lossy(&output.stdout),String::from_utf8_lossy(&output.stderr));
            return;
        }
        use crate::viewer::shortcut_prefs::{self,ListKind,PRESET_OMARCHY_MAC};
        let mut window=Window::new().unwrap();
        assert!(!window.state().grab_keys && !window.routing_active);

        let prefs_file=shortcut_prefs::prefs_path();
        let mut ext=shortcut_prefs::load_from_path(&prefs_file);
        ext.grab_keys=true;
        ext.apply_preset("omarchy-mac").unwrap();
        shortcut_prefs::save_to_path(&prefs_file,&ext).unwrap();

        // Regaining focus after closing the GTK configurator reloads mode & blacklist immediately.
        let id=window.canvas.window().id();
        let mut input=Input::new(false);
        let ev=window._sdl.event().unwrap();
        ev.push_event(Event::Window{timestamp:1,window_id:id,win_event:WindowEvent::FocusLost}).unwrap();
        ev.push_event(Event::Window{timestamp:2,window_id:id,win_event:WindowEvent::FocusGained}).unwrap();
        let _=window.poll(&mut input);
        assert!(window.state().grab_keys && window.routing_active);
        assert_eq!(window.state().local_shortcuts.len(),PRESET_OMARCHY_MAC.len());

        // An external whitelist edit right before an in-window HUD save is picked up rather than overwritten.
        ext.add_text(ListKind::RemoteWhitelist,"Super+Tab").unwrap();
        shortcut_prefs::save_to_path(&prefs_file,&ext).unwrap();
        window.command(hud::Command::Quality(4));
        let disk=shortcut_prefs::load_from_path(&prefs_file);
        assert_eq!(disk.local_shortcuts.len(),PRESET_OMARCHY_MAC.len());
        assert_eq!(disk.remote_shortcuts,vec!["Super+Tab".to_owned()]);

        // New video preference commands persist too, so they must also reload the external
        // shortcut config before saving or they would overwrite a just-saved whitelist edit.
        let added=ext.add_text(ListKind::RemoteWhitelist,"Super+Shift+Z").unwrap();
        shortcut_prefs::save_to_path(&prefs_file,&ext).unwrap();
        window.command(hud::Command::DecodeMode(2));
        let disk=shortcut_prefs::load_from_path(&prefs_file);
        assert!(disk.remote_shortcuts.contains(&added));
        assert_eq!(window.state().decode_mode,2);
        let added=ext.add_text(ListKind::RemoteWhitelist,"Super+Shift+Y").unwrap();
        shortcut_prefs::save_to_path(&prefs_file,&ext).unwrap();
        window.command(hud::Command::CodecPref(1));
        let disk=shortcut_prefs::load_from_path(&prefs_file);
        assert!(disk.remote_shortcuts.contains(&added));
        assert_eq!(window.state().codec_pref,1);
    }
}

#[cfg(test)] mod follow_local_tests {
    use super::*;
    fn screen_sources()->super::super::rtc::ScreenSources {
        use super::super::rtc::{RectInfo,ScreenInfo,ScreenSources};
        let rect=RectInfo{left:0,top:0,width:1600,height:900,pixel_width:0,pixel_height:0};
        let other=RectInfo{left:0,top:0,width:1280,height:720,pixel_width:2560,pixel_height:1440};
        ScreenSources{current_id:7,screens:vec![ScreenInfo{id:7,fps:60,video_track_index:0,resolutions:vec![rect,other],..Default::default()}]}
    }
    #[test]
    fn mac_uses_advertised_logical_and_pixel_size_and_requested_quality() {
        let src=screen_sources();
        // Window 1280x720 selects the exact advertised size; missing pixel fields fall back to logical.
        let mac=follow_local_fields(true,4,Some(&src),1280,720);
        assert_eq!(mac,vec![(5,1280),(6,720),(10,4),(16,2560),(17,1440),(4,7),(2,4)]);
        // A selected entry without pixel width/height uses its logical size for fields 16/17.
        let fallback=follow_local_fields(true,4,Some(&src),1696,1200);
        assert_eq!(fallback,vec![(5,1600),(6,900),(10,4),(16,1600),(17,900),(4,7),(2,4)]);
        // No inventory: keep the old raw request plus the effective Mac quality.
        let none=follow_local_fields(true,4,None,1696,1200);
        assert_eq!(none,vec![(5,1696),(6,1200),(10,2),(16,1696),(17,1200),(2,4)]);
    }
    #[test]
    fn non_mac_hosts_keep_direct_window_size_requests() {
        let src=screen_sources();
        let f=follow_local_fields(false,5,Some(&src),1696,1200);
        assert_eq!(f,vec![(5,1696),(6,1200),(10,2),(16,1696),(17,1200),(4,7)]);
        let none=follow_local_fields(false,5,None,1696,1200);
        assert_eq!(none,vec![(5,1696),(6,1200),(10,2),(16,1696),(17,1200)]);
    }
    #[test]
    fn pending_screen_keeps_resize_on_the_selected_screen(){
        let mut src=screen_sources();
        let mut other=src.screens[0].clone();other.id=9;src.screens.push(other);
        let resized=screen_sources_with_pending(Some(src.clone()),Some(9)).unwrap();
        assert_eq!(resized.current_id,9);
        assert_eq!(follow_local_fields(false,5,Some(&resized),1696,1200),vec![(5,1696),(6,1200),(10,2),(16,1696),(17,1200),(4,9)]);
        assert_eq!(screen_sources_with_pending(Some(src.clone()),None).unwrap().current_id,7);
        assert_eq!(screen_sources_with_pending(Some(src),Some(12345)).unwrap().current_id,7);
    }
    #[test]
    fn screen_switch_response_matches_its_request_and_confirms_on_success(){
        let mut pending=Some(9);let mut pending_seq=Some(3_000_001);let mut confirmed=false;
        assert!(!note_screen_switch_response(&mut pending,&mut pending_seq,&mut confirmed,&[(3_000_000,true)]));
        assert_eq!((pending,pending_seq,confirmed),(Some(9),Some(3_000_001),false));
        assert!(!note_screen_switch_response(&mut pending,&mut pending_seq,&mut confirmed,&[(3_000_001,false)]));
        assert_eq!((pending,pending_seq,confirmed),(Some(9),Some(3_000_001),true));
        assert!(note_screen_switch_response(&mut pending,&mut pending_seq,&mut confirmed,&[(3_000_001,true)]));
        assert_eq!((pending,pending_seq,confirmed),(None,None,false));
        let mut none=None;let mut none_seq=None;
        assert!(!note_screen_switch_response(&mut none,&mut none_seq,&mut confirmed,&[(3_000_001,true)]));
    }
    #[test]
    fn delayed_screen_switch_keeps_its_target_until_its_own_response(){
        let src=screen_sources();
        let mut pending=Some(9);let mut pending_seq=Some(101);let mut confirmed=false;
        assert_eq!(pending_seq,Some(101));
        assert!(!screen_target_confirmed(pending,confirmed,Some(&src)));
        pending=Some(7);pending_seq=Some(102);
        // The old ScreenSources still reports screen 7, equal to the latest target: stale, not confirmation.
        assert!(!screen_target_confirmed(pending,confirmed,Some(&src)));
        note_screen_switch_response(&mut pending,&mut pending_seq,&mut confirmed,&[(101,false)]);
        assert!(!confirmed);
        let mut screen_nine=src.clone();screen_nine.current_id=9;
        assert!(!screen_target_confirmed(pending,confirmed,Some(&screen_nine)));
        note_screen_switch_response(&mut pending,&mut pending_seq,&mut confirmed,&[(102,false)]);
        assert!(confirmed);
        assert!(!screen_target_confirmed(pending,confirmed,Some(&screen_nine)));
        let mut screen_seven=screen_nine.clone();screen_seven.current_id=7;
        assert!(screen_target_confirmed(pending,confirmed,Some(&screen_seven)));
    }
    #[test]
    fn setting_only_requests_carry_the_screen_target(){
        let src=screen_sources();
        assert_eq!(with_screen_target(vec![(2,4)],Some(&src),None),vec![(2,4),(4,7)]);
        assert_eq!(with_screen_target(vec![(2,4)],Some(&src),Some(9)),vec![(2,4),(4,9)]);
        assert_eq!(with_screen_target(vec![(4,9),(2,4)],Some(&src),None),vec![(4,9),(2,4)]);
        assert_eq!(with_screen_target(vec![(2,4)],None,None),vec![(2,4)]);
    }
    #[test]
    fn screen_switch_fields_preserve_follow_modes_and_require_known_id(){
        let mut src=screen_sources();src.screens[0].display_name="left screen".into();
        let mut other=src.screens[0].clone();other.id=9;other.display_name="right screen".into();src.screens.push(other);
        assert_eq!(screen_switch_fields(false,5,true,Some(&src),9,1696,1200),Some(vec![(4,9),(10,3)]));
        assert_eq!(screen_switch_fields(false,5,false,Some(&src),9,1696,1200),Some(vec![(5,1696),(6,1200),(10,2),(16,1696),(17,1200),(4,9)]));
        assert_eq!(screen_switch_fields(true,4,false,Some(&src),9,1280,720),Some(vec![(5,1280),(6,720),(10,4),(16,2560),(17,1440),(4,9),(2,4)]));
        assert_eq!(screen_switch_fields(false,5,true,Some(&src),12345,1696,1200),None);
        assert_eq!(screen_switch_fields(false,5,true,None,9,1696,1200),None);
        let mut zero=src.clone();zero.screens[0].id=0;
        assert!(screen_switch_fields(true,4,false,Some(&zero),0,1280,720).unwrap().contains(&(4,0)));
        let choices=screen_choices(Some(&src));
        assert_eq!(choices.iter().map(|c|(c.id,c.name.as_str())).collect::<Vec<_>>(),vec![(7,"left screen"),(9,"right screen")]);
    }
    #[test]
    fn decode_mode_switch_before_picture_does_not_arm_key_gate(){
        let desktop=super::super::desktop::Desktop::default();
        let mut gate=super::super::desktop::KeyGate::new();
        arm_decode_mode_switch(&desktop,&mut gate,false);
        assert!(!desktop.reset.load(std::sync::atomic::Ordering::Acquire));
        assert!(desktop.pli.load(std::sync::atomic::Ordering::Acquire));
        assert!(gate.admit(super::super::media::Codec::H264,&[0,0,0,1,0x41]));
        let desktop=super::super::desktop::Desktop::default();
        let mut gate=super::super::desktop::KeyGate::new();
        arm_decode_mode_switch(&desktop,&mut gate,true);
        assert!(desktop.reset.load(std::sync::atomic::Ordering::Acquire));
        assert!(!gate.admit(super::super::media::Codec::H264,&[0,0,0,1,0x41]));
    }
}
