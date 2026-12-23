//! SDL scancodes are USB HID usages; translate physical keys, not typed text.
use serde_json::{json, Value};
use std::collections::{BTreeMap,BTreeSet};
/// Official Mac 4.48.4 sends every 30 ms; its host releases held input after
/// 200 ms without one. Keep this independent of the one-second stats timer.
/// Binary evidence and addresses: docs/viewer-input-heartbeat.md.
pub fn heartbeat_interval()->tokio::time::Interval {
    let mut tick=tokio::time::interval(std::time::Duration::from_millis(30));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    tick
}
pub fn windows_vk(scan: i32) -> Option<i32> {
    Some(match scan {
        4..=29 => 0x41 + scan - 4, 30..=38 => 0x31 + scan - 30, 39 => 0x30,
        40=>0x0d,41=>0x1b,42=>8,43=>9,44=>0x20,
        45=>0xbd,46=>0xbb,47=>0xdb,48=>0xdd,49=>0xdc,51=>0xba,52=>0xde,53=>0xc0,54=>0xbc,55=>0xbe,56=>0xbf,
        57=>0x14,58..=69=>0x70+scan-58,70=>0x2c,71=>0x91,72=>0x13,
        73=>0x2d,74=>0x24,75=>0x21,76=>0x2e,77=>0x23,78=>0x22,
        79=>0x27,80=>0x25,81=>0x28,82=>0x26,83=>0x90,
        84=>0x6f,85=>0x6a,86=>0x6d,87=>0x6b,88=>0x0d,
        89..=97=>0x61+scan-89,98=>0x60,99=>0x6e,101=>0x5d,
        104..=115=>0x7c+scan-104,
        224=>0xa2,225=>0xa0,226=>0xa4,227=>0x5b,228=>0xa3,229=>0xa1,230=>0xa5,231=>0x5c,
        _=>return None,
    })
}
pub fn mac_keycode(scan:i32)->Option<i32>{
    // Inverted SDL Darwin table (release-2.32.10/src/events/scancodes_darwin.h).
    // Live Mac host evidence: Windows VK 49 becomes Space, and VK 8 becomes C.
    Some(match scan{
        4=>0,22=>1,7=>2,9=>3,11=>4,10=>5,29=>6,27=>7,6=>8,25=>9,100=>10,5=>11,
        20=>12,26=>13,8=>14,21=>15,28=>16,23=>17,30=>18,31=>19,32=>20,33=>21,
        35=>22,34=>23,46=>24,38=>25,36=>26,45=>27,37=>28,39=>29,48=>30,18=>31,
        24=>32,47=>33,12=>34,19=>35,40=>36,15=>37,13=>38,52=>39,14=>40,51=>41,
        49=>42,54=>43,56=>44,17=>45,16=>46,55=>47,43=>48,44=>49,53=>50,42=>51,
        41=>53,231=>54,227=>55,225=>56,57=>57,226=>58,224=>59,229=>60,230=>61,228=>62,
        108=>64,99=>65,85=>67,87=>69,83=>71,84=>75,88=>76,86=>78,109=>79,110=>80,
        103=>81,98=>82,89=>83,90=>84,91=>85,92=>86,93=>87,94=>88,95=>89,96=>91,97=>92,
        62=>96,63=>97,64=>98,60=>99,65=>100,66=>101,68=>103,104=>105,107=>106,105=>107,
        70=>105,71=>107,72=>113,
        67=>109,101=>110,69=>111,106=>113,73=>114,74=>115,75=>116,76=>117,61=>118,
        77=>119,59=>120,78=>121,58=>122,80=>123,79=>124,81=>125,82=>126,
        _=>return None,
    })
}
/// The content rectangle inside a decoder canvas padded to a fixed size (ffmpeg's scale+pad).
/// Mirrors `force_original_aspect_ratio=decrease,pad=…:(ow-iw)/2:(oh-ih)/2` so pointer input
/// ignores the padding instead of compressing the valid area.
pub fn content_rect(canvas:(u32,u32),content:(u32,u32))->Option<(f64,f64,f64,f64)> {
    if canvas.0==0||canvas.1==0||content.0==0||content.1==0 {return None}
    let scale=(canvas.0 as f64/content.0 as f64).min(canvas.1 as f64/content.1 as f64);
    let(w,h)=(content.0 as f64*scale,content.1 as f64*scale);
    Some(((canvas.0 as f64-w)/2.,(canvas.1 as f64-h)/2.,w,h))
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Viewport { pub x:f64, pub y:f64, pub width:f64, pub height:f64 }
impl Viewport {
    pub fn fit(window:(u32,u32), frame:(u32,u32))->Self {
        let scale=(window.0 as f64 / frame.0.max(1) as f64).min(window.1 as f64 / frame.1.max(1) as f64);
        let (w,h)=(frame.0 as f64*scale,frame.1 as f64*scale);
        Self{x:(window.0 as f64-w)/2.,y:(window.1 as f64-h)/2.,width:w,height:h}
    }
    pub fn motion(self,x:f64,y:f64)->Option<Value> {
        if self.width<=0. || self.height<=0. || !x.is_finite() || !y.is_finite() {return None}
        Some(json!({"action":"mouse_move_absolute","abs_x":((x-self.x)/self.width).clamp(0.,1.),"abs_y":((y-self.y)/self.height).clamp(0.,1.)}))
    }
}
#[derive(Clone,Copy,PartialEq,Eq,PartialOrd,Ord)]
enum KeySlot { Physical(i32), Synthetic(i32) }
#[derive(Default)]
pub struct Input { view_only:bool, mac:bool, follow_natural_scroll:bool, keys:BTreeMap<KeySlot,(Option<i32>,i32)>, buttons:BTreeSet<i32>, generation:u64 }
pub fn view_only(argument:Option<&str>,environment:Option<&str>)->Result<bool,String> {
    match argument {None=>Ok(environment==Some("1")),Some("--view-only")=>Ok(true),_=>Err("Expected --view-only".into())}
}
impl Input {
    pub fn new(view_only:bool)->Self {Self{view_only,..Default::default()}}
    pub fn set_mac(&mut self,mac:bool){self.mac=mac;}
    pub fn set_follow_natural_scroll(&mut self,follow:bool){self.follow_natural_scroll=follow;}
    pub fn enabled(&self)->bool {!self.view_only}
    pub fn set_view_only(&mut self,view_only:bool){self.view_only=view_only;}
    pub fn can_encode(&self,scan:i32)->bool {
        if self.mac{mac_keycode(scan).is_some()}else{windows_vk(scan).is_some()}
    }
    pub fn key(&mut self,scan:i32,down:bool)->Option<Value> {
        let eff_mod=(224..=231).contains(&scan).then_some(scan);
        self.key_with_mod(scan,scan,eff_mod,down)
    }
    pub fn key_non_modifier(&mut self,phys_scan:i32,down:bool)->Option<Value> {
        if down {self.key_with_mod(phys_scan,phys_scan,None,true)} else {self.release_physical(phys_scan)}
    }
    pub fn key_mapped(&mut self,phys_scan:i32,eff_scan:i32,down:bool)->Option<Value> {
        let eff_mod=(224..=231).contains(&eff_scan).then_some(eff_scan);
        self.key_with_mod(phys_scan,eff_scan,eff_mod,down)
    }
    pub fn press_nonrouted_modifier(&mut self,phys_scan:i32,eff_scan:i32)->Option<Value> {
        if self.view_only {return None}
        let eff_mod=(224..=231).contains(&eff_scan).then_some(eff_scan);
        let msg=self.key_with_mod(phys_scan,eff_scan,eff_mod,true);
        if let Some(m)=eff_mod {
            if self.keys.contains_key(&KeySlot::Physical(phys_scan)) {
                self.keys.remove(&KeySlot::Synthetic(m));
            }
        }
        msg
    }
    fn key_with_mod(&mut self,phys_scan:i32,eff_scan:i32,eff_mod:Option<i32>,down:bool)->Option<Value> {
        if self.view_only {return None}
        if down {
            let vk=if self.mac{mac_keycode(eff_scan)}else{windows_vk(eff_scan)}?;
            if self.keys.contains_key(&KeySlot::Physical(phys_scan)) {return None}
            let already=self.keys.values().any(|&(_,v)|v==vk);
            self.keys.insert(KeySlot::Physical(phys_scan),(eff_mod,vk));
            (!already).then(||json!({"action":"kbd_press","key":vk}))
        }else{
            let (_,vk)=self.keys.remove(&KeySlot::Physical(phys_scan))
                .or_else(||eff_mod.and_then(|m|self.keys.remove(&KeySlot::Synthetic(m))))?;
            let still_held=self.keys.values().any(|&(_,v)|v==vk);
            (!still_held).then(||json!({"action":"kbd_release","key":vk}))
        }
    }
    pub fn release_physical(&mut self,phys_scan:i32)->Option<Value> {
        if self.view_only {return None}
        let (_,vk)=self.keys.remove(&KeySlot::Physical(phys_scan))?;
        let still_held=self.keys.values().any(|&(_,v)|v==vk);
        (!still_held).then(||json!({"action":"kbd_release","key":vk}))
    }
    pub fn release_modifier_physical(&mut self,phys_scan:i32)->Option<Value> {
        if self.view_only {return None}
        if !matches!(self.keys.get(&KeySlot::Physical(phys_scan)),Some(&(Some(_),_))) {return None}
        self.release_physical(phys_scan)
    }
    pub fn release_nonrouted_modifier(&mut self,phys_scan:i32,eff_scan:i32,still_depressed:bool)->Option<Value> {
        if self.view_only {return None}
        let has_other_phys=self.keys.iter().any(|(&slot,&(m,_))|{
            m==Some(eff_scan)&&matches!(slot,KeySlot::Physical(p) if p!=phys_scan)
        });
        let removed=if let Some(entry)=self.keys.remove(&KeySlot::Physical(phys_scan)) {
            if !still_depressed || has_other_phys {
                self.keys.remove(&KeySlot::Synthetic(eff_scan));
            } else {
                self.keys.entry(KeySlot::Synthetic(eff_scan)).or_insert(entry);
            }
            Some(entry)
        } else if !still_depressed || has_other_phys {
            self.keys.remove(&KeySlot::Synthetic(eff_scan))
        } else {
            None
        }?;
        let vk=removed.1;
        let still_held=self.keys.values().any(|&(_,v)|v==vk);
        (!still_held).then(||json!({"action":"kbd_release","key":vk}))
    }
    pub fn press_synthetic_modifier(&mut self,eff_scan:i32)->Option<Value> {
        if self.view_only {return None}
        let vk=if self.mac{mac_keycode(eff_scan)}else{windows_vk(eff_scan)}?;
        if self.keys.contains_key(&KeySlot::Synthetic(eff_scan)) {return None}
        let already=self.keys.values().any(|&(_,v)|v==vk);
        self.keys.insert(KeySlot::Synthetic(eff_scan),(Some(eff_scan),vk));
        (!already).then(||json!({"action":"kbd_press","key":vk}))
    }
    pub fn release_synthetic_modifier(&mut self,eff_scan:i32)->(bool,Option<Value>) {
        if self.view_only {return (false,None)}
        let Some((_,vk))=self.keys.remove(&KeySlot::Synthetic(eff_scan)) else {return (false,None)};
        let still_held=self.keys.values().any(|&(_,v)|v==vk);
        (true,(!still_held).then(||json!({"action":"kbd_release","key":vk})))
    }
    pub fn sync_modifier(&mut self,eff_scan:i32,down:bool)->Option<Value> {
        if self.view_only {return None}
        let vk=if self.mac{mac_keycode(eff_scan)}else{windows_vk(eff_scan)}?;
        if down {
            if self.keys.values().any(|&(m,_)|m==Some(eff_scan)) {return None}
            let already=self.keys.values().any(|&(_,v)|v==vk);
            self.keys.insert(KeySlot::Synthetic(eff_scan),(Some(eff_scan),vk));
            (!already).then(||json!({"action":"kbd_press","key":vk}))
        }else{
            let slots:Vec<KeySlot>=self.keys.iter()
                .filter_map(|(&slot,&(m,_))|(m==Some(eff_scan)).then_some(slot))
                .collect();
            if slots.is_empty() {return None}
            for slot in slots {self.keys.remove(&slot);}
            let still_held=self.keys.values().any(|&(_,v)|v==vk);
            (!still_held).then(||json!({"action":"kbd_release","key":vk}))
        }
    }
    pub fn normalize_modifiers_for_router(&mut self,mut is_tracked_physical:impl FnMut(i32)->bool) {
        let remapped:Vec<(KeySlot,i32,i32)>=self.keys.iter()
            .filter_map(|(&slot,&(eff_mod,vk))|{
                let eff=eff_mod?;
                match slot {
                    KeySlot::Physical(p) if !is_tracked_physical(p)=>Some((slot,eff,vk)),
                    _=>None,
                }
            })
            .collect();
        for (slot,eff,vk) in remapped {
            self.keys.remove(&slot);
            self.keys.entry(KeySlot::Synthetic(eff)).or_insert((Some(eff),vk));
        }
    }
    pub fn button(&mut self,button:i32,down:bool)->Option<Value> {
        if self.view_only {return None}
        if !matches!(button,1|2|16) {return None}
        let changed=if down{self.buttons.insert(button)}else{self.buttons.remove(&button)};
        changed.then(||json!({"action":if down{"mouse_press"}else{"mouse_release"},"button":button}))
    }
    /// SDL wheel units are notches; the wire uses the Mac convention (one notch = 120).
    /// Positive y is wheel-up, matching the host's `mouse_scroll` (button 4).
    /// SDL marks OS-natural deltas as flipped. Preserve them only when explicitly requested;
    /// normal wheel events keep their direction under either policy.
    pub fn scroll(&mut self,x:f64,y:f64,flipped:bool)->Option<Value> {
        if self.view_only {return None}
        let scale=if flipped&&!self.follow_natural_scroll {-120.}else{120.};
        let(dx,dy)=((x*scale).round() as i32,(y*scale).round() as i32);
        if dx==0&&dy==0 {return None}
        Some(json!({"action":"mouse_scroll","delta_x":dx,"delta_y":dy}))
    }
    pub fn generation(&self)->u64 {self.generation}
    pub fn physical_held(&self,phys_scan:i32)->bool {
        self.keys.contains_key(&KeySlot::Physical(phys_scan))
    }
    pub fn modifier_held(&self,eff_scan:i32)->bool {
        self.keys.values().any(|&(m,_)|m==Some(eff_scan))
    }
    pub fn key_held(&self,scan:i32)->bool {
        self.keys.iter().any(|(&slot,&(m,_))|m==Some(scan)||matches!(slot,KeySlot::Physical(p) if p==scan))
    }
    pub fn pointer_held(&self)->bool {!self.buttons.is_empty()}
    pub fn release_all(&mut self)->Vec<Value> {
        self.generation=self.generation.wrapping_add(1);
        let mut out=Vec::new();
        for key in std::mem::take(&mut self.keys).into_values().map(|(_,vk)|vk).collect::<BTreeSet<_>>() {out.push(json!({"action":"kbd_release","key":key}));}
        for button in std::mem::take(&mut self.buttons) {out.push(json!({"action":"mouse_release","button":button}));}
        out
    }
    /// Release only physical modifier keys currently held on the remote side, leaving a
    /// concurrently held regular key alone. Used when the local compositor handles a chord.
    pub fn release_modifiers(&mut self)->Vec<Value> {
        let slots:Vec<KeySlot>=self.keys.iter()
            .filter_map(|(&slot,&(m,_))|m.is_some().then_some(slot))
            .collect();
        let mut out=Vec::new();
        for slot in slots {
            if let Some((_,vk))=self.keys.remove(&slot) {
                if !self.keys.values().any(|&(_,v)|v==vk) {out.push(json!({"action":"kbd_release","key":vk}));}
            }
        }
        out
    }
    pub fn heartbeat()->Value {json!({"heartbeat":"kbd_heartbeat"})}
}
#[cfg(test)] mod tests {
    use super::*;
    // Model the official Mac's 100-ms check and 200-ms expiry. A 100-ms local
    // scheduling pause must not turn a continuous press into a remote release.
    #[tokio::test(start_paused=true)]
    async fn heartbeat_keeps_mac_drag_alive_with_short_scheduling_pause(){
        use std::time::Duration;
        use tokio::time::{advance,Instant};
        async fn survives(mut heartbeat:tokio::time::Interval)->bool {
            let start=Instant::now();let mut last=start;let mut held=true;
            for step in 0..500 {
                advance(Duration::from_millis(10)).await;
                // The receiver's watchdog keeps running while the sender is busy.
                if step%10==0 && Instant::now().duration_since(last)>=Duration::from_millis(200){held=false;}
                if (100..110).contains(&step){continue}
                tokio::select!{biased;_=heartbeat.tick()=>last=Instant::now(),_=tokio::task::yield_now()=>{}}
            }
            held
        }
        assert!(!survives(tokio::time::interval(Duration::from_secs(1))).await);
        assert!(survives(heartbeat_interval()).await);
    }
    #[test] fn mac_target_uses_native_codes_and_releases_same_keys(){
        let mut input=Input::default();input.set_mac(true);
        for (scan,code) in [(30,18),(39,29),(42,51),(44,49),(6,8),(4,0),(40,36),(43,48),
            (80,123),(79,124),(81,125),(82,126),(224,59),(225,56),(226,58),(227,55)]{
            assert_eq!(input.key(scan,true).unwrap()["key"],code);
            assert_eq!(input.key(scan,false).unwrap()["key"],code);
        }
        input.set_mac(false);assert_eq!(input.key(30,true).unwrap()["key"],49);
    }
    #[test] fn mac_focus_release_keeps_zero_keycode_and_modifiers(){
        let mut input=Input::default();input.set_mac(true);
        assert!(input.key(4,true).is_some());assert!(input.key(4,true).is_none());
        input.key(225,true);input.key(227,true);
        let release=input.release_all();
        assert_eq!(release,vec![json!({"action":"kbd_release","key":0}),
            json!({"action":"kbd_release","key":55}),json!({"action":"kbd_release","key":56})]);
        assert!(input.release_all().is_empty());assert!(input.key(4,false).is_none());
        let mut watch=Input::new(true);watch.set_mac(true);assert!(watch.key(4,true).is_none());
    }
    #[test] fn mac_function_key_aliases_release_after_last_keyup(){
        for (pc,function,code) in [(70,104,105),(71,105,107),(72,106,113)]{
            let mut input=Input::default();input.set_mac(true);
            assert_eq!(input.key(pc,true).unwrap()["key"],code);
            assert!(input.key(function,true).is_none());assert!(input.key(pc,false).is_none());
            assert_eq!(input.key(function,false).unwrap()["key"],code);
        }
    }
    #[test] fn watch_switch_is_explicit_and_validated(){
        assert!(!view_only(None,None).unwrap());assert!(!view_only(None,Some("0")).unwrap());
        assert!(view_only(None,Some("1")).unwrap());assert!(view_only(Some("--view-only"),Some("0")).unwrap());
        assert!(view_only(Some("invalid"),None).is_err());
    }
    #[test] fn wheel_notches_use_mac_wire_units(){
        let mut i=Input::default();
        assert_eq!(i.scroll(0.,1.,false).unwrap(),json!({"action":"mouse_scroll","delta_x":0,"delta_y":120}));
        assert_eq!(i.scroll(0.,-1.,false).unwrap()["delta_y"],-120);
        assert_eq!(i.scroll(1.,-2.,false).unwrap(),json!({"action":"mouse_scroll","delta_x":120,"delta_y":-240}));
        assert_eq!(i.scroll(0.,0.1,false).unwrap()["delta_y"],12); // precise trackpad deltas
        assert!(i.scroll(0.,0.,false).is_none());
        assert!(Input::new(true).scroll(0.,1.,false).is_none());
    }
    #[test] fn following_natural_scroll_preserves_normal_wheel_keys_and_buttons(){
        let mut input=Input::default();input.key(4,true);input.button(1,true);
        let mouse=input.scroll(1.,-2.,false).unwrap();
        assert_eq!(input.scroll(1.,-2.,true).unwrap(),json!({"action":"mouse_scroll","delta_x":-120,"delta_y":240}));
        input.set_follow_natural_scroll(true);
        assert_eq!(input.scroll(1.,-2.,false).unwrap(),mouse);
        assert_eq!(input.scroll(1.,-2.,true).unwrap(),mouse);
        assert_eq!(input.scroll(-0.25,0.5,true).unwrap()["delta_x"],-30);
        assert_eq!(input.scroll(-0.25,0.5,true).unwrap()["delta_y"],60);
        assert!(input.scroll(0.,0.,true).is_none());
        input.set_follow_natural_scroll(false);
        assert_eq!(input.scroll(0.,1.,true).unwrap()["delta_y"],-120);
        assert_eq!(input.release_all(),vec![json!({"action":"kbd_release","key":65}),json!({"action":"mouse_release","button":1})]);
        input.set_view_only(true);input.set_follow_natural_scroll(true);assert!(input.scroll(1.,1.,true).is_none());
    }
    #[test] fn release_modifiers_leaves_regular_keys_held() {
        let mut i=Input::default();
        i.key(227,true); i.key(4,true); // Super + A
        assert_eq!(i.release_modifiers(),vec![json!({"action":"kbd_release","key":0x5b})]);
        assert!(i.release_modifiers().is_empty());
        assert_eq!(i.release_all(),vec![json!({"action":"kbd_release","key":65})]);
    }
    #[test] fn mappings_encoding_and_focus() {
        for (scan,vk) in [(4,65),(29,90),(39,48),(58,112),(80,37),(224,162),(230,165),(52,222)] {assert_eq!(windows_vk(scan),Some(vk));}
        assert_eq!(windows_vk(100),None);
        let mut i=Input::default();assert_eq!(i.key(4,true).unwrap(),json!({"action":"kbd_press","key":65}));assert!(i.key(4,true).is_none());
        i.key(225,true);i.button(2,true);let release=i.release_all();assert_eq!(release.len(),3);
        assert!(release.iter().all(|v|v["action"].as_str().unwrap().ends_with("release")));
assert!(i.release_all().is_empty());
        assert_eq!(Input::heartbeat(),json!({"heartbeat":"kbd_heartbeat"}));
    }
    #[test] fn aliased_physical_keys_release_only_after_last_keyup() {
        let mut i=Input::default();assert!(i.key(40,true).is_some());assert!(i.key(88,true).is_none());
        assert!(i.key(40,false).is_none());assert_eq!(i.key(88,false).unwrap(),json!({"action":"kbd_release","key":13}));
        assert!(i.button(3,true).is_none());assert_eq!(i.button(16,true).unwrap()["button"],16);
    }
    #[test] fn letterbox() {
        let v=Viewport::fit((1000,1000),(1920,1080));
        assert_eq!(v.motion(500.,500.).unwrap()["abs_y"],0.5);
        assert_eq!(v.motion(-10.,0.).unwrap()["abs_y"],0.0);
        assert_eq!(v.motion(1010.,1000.).unwrap()["abs_x"],1.0);
        assert!(v.motion(f64::NAN,0.).is_none());
    }
    #[test] fn padded_canvas_maps_only_its_content_rectangle(){
        // 16:10 picture inside the default 16:9 canvas: 1728x1080 centred, 96 px pillarbox each side.
        assert_eq!(content_rect((1920,1080),(1280,800)),Some((96.,0.,1728.,1080.)));
        assert_eq!(content_rect((1920,1080),(1920,1080)),Some((0.,0.,1920.,1080.)));
        // 4:3 picture: 1440x1080 centred, 240 px each side.
        assert_eq!(content_rect((1920,1080),(640,480)),Some((240.,0.,1440.,1080.)));
        assert_eq!(content_rect((0,1080),(640,480)),None);
        // The content rectangle's edges are the screen edges, not the canvas edges.
        let (x,y,w,h)=content_rect((1920,1080),(1280,800)).unwrap();
        let v=Viewport::fit((1920,1080),(1280,800));
        assert_eq!((x,y,w,h),(v.x,v.y,v.width,v.height));
        let abs=|px:f64|v.motion(px,540.).unwrap();
        assert_eq!(abs(96.)["abs_x"],0.0);
        assert_eq!(abs(960.)["abs_x"],0.5);
        assert_eq!(abs(1824.)["abs_x"],1.0);
        assert_eq!(abs(0.)["abs_x"],0.0); // padding is clamped to the screen edge
    }
}
