use super::media::Latest;
use std::sync::{Arc, atomic::{AtomicBool,AtomicU32,Ordering}};
// Local diagnostic build: numeric metadata only, never retain media payloads.
static DIAG_NALS:[std::sync::atomic::AtomicU64;24]=[const {std::sync::atomic::AtomicU64::new(0)};24];
static DIAG_EVENTS:[std::sync::atomic::AtomicU64;3]=[const {std::sync::atomic::AtomicU64::new(0)};3];
fn diag_enabled()->bool {static ON:std::sync::OnceLock<bool>=std::sync::OnceLock::new();*ON.get_or_init(||std::env::var("UU_VIEWER_DIAGNOSTICS").as_deref()==Ok("1"))}
fn diag_kind(stage:usize,kind:u8){let index=match kind {1=>0,5=>1,6=>2,7=>3,8=>4,_=>5};DIAG_NALS[stage*6+index].fetch_add(1,Ordering::Relaxed);}
pub fn diagnose_rtp(codec:super::media::Codec,p:&[u8]){
    if !diag_enabled()||codec!=super::media::Codec::H264||p.is_empty(){return}
    match p[0]&31 {
        24=>{let mut rest=&p[1..];while rest.len()>=2 {let n=u16::from_be_bytes([rest[0],rest[1]]) as usize;rest=&rest[2..];if n==0||n>rest.len(){break}diag_kind(0,rest[0]&31);rest=&rest[n..];}},
        28=>{if p.len()>1&&p[1]&128!=0 {diag_kind(0,p[1]&31);}},
        kind=>diag_kind(0,kind),
    }
}
pub fn diagnose_au(stage:usize,codec:super::media::Codec,au:&[u8]){
    if !diag_enabled()||codec!=super::media::Codec::H264{return}
    for w in au.windows(4){if w[..3]==[0,0,1]{diag_kind(stage,w[3]&31);}}
}
pub fn diagnose_event(index:usize){if diag_enabled(){DIAG_EVENTS[index].fetch_add(1,Ordering::Relaxed);}}
pub fn diagnose_receiver_drop(reason:&str,au:&[u8],pending:usize,wait_ms:u128){
    if !diag_enabled(){return}
    static COUNT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
    if COUNT.fetch_add(1,Ordering::Relaxed)>=32{return}
    let mut nals=[0u32;3];
    for w in au.windows(4){if w[..3]==[0,0,1]{match w[3]&31{5=>nals[0]+=1,7=>nals[1]+=1,8=>nals[2]+=1,_=>{}}}}
    log::info!("DIAG receiver drop reason={} buffered_bytes={} pending_packets={} wait_ms={} buffered_idr_sps_pps={:?}",reason,au.len(),pending,wait_ms,nals);
}
pub fn diagnose_report(){
    if !diag_enabled(){return}
    let read=|stage:usize|std::array::from_fn::<_,6,_>(|i|DIAG_NALS[stage*6+i].load(Ordering::Relaxed));
    log::info!("DIAG H264 counts order=[non_idr,idr,sei,sps,pps,other] rtp={:?} assembled={:?} gated={:?} decoder={:?} assembly_resets={} queue_overflows={} gated_units={}",read(0),read(1),read(2),read(3),DIAG_EVENTS[0].load(Ordering::Relaxed),DIAG_EVENTS[1].load(Ordering::Relaxed),DIAG_EVENTS[2].load(Ordering::Relaxed));
}
#[derive(Clone)]
pub struct Desktop { pub units:Latest<super::media::AccessUnit>, pub pli:Arc<AtomicBool>, pub reset:Arc<AtomicBool>, pub ssrc:Arc<AtomicU32> }
impl Default for Desktop {
    // A repaired 250-ms packet gap can release 36 pictures at 144 FPS at once.
    // Retain that reference chain, bounded by both unit count and compressed bytes.
    fn default()->Self {Self{units:Latest::with_bytes(64,16*1024*1024,|au:&super::media::AccessUnit|au.data.len()),pli:Arc::new(AtomicBool::new(false)),reset:Arc::new(AtomicBool::new(false)),ssrc:Arc::new(AtomicU32::new(0))}}
}
impl Desktop {
    pub fn receive(&self,output:super::media::Output){
        // PLI is feedback; reset positions travel with their access units. A single
        // output can contain several discontinuous segments separated by keyframes.
        if output.pli {diagnose_event(0);self.pli.store(true,Ordering::Release);}
        for au in output.units {
            diagnose_au(1,au.codec,&au.data);
            if self.units.push(au) {diagnose_event(1);self.reset.store(true,Ordering::Release);self.pli.store(true,Ordering::Release);}
        }
    }
}
/// `content` is the source picture size inside the (possibly padded) RGB canvas; None = full frame.
pub struct Frame { pub width:u32, pub height:u32, pub rgb:Vec<u8>, pub content:Option<(u32,u32)> }
pub trait Decoder { fn set_codec(&mut self,codec:super::media::Codec)->Result<(),String>; fn decode(&mut self, au:&[u8])->Result<Vec<Frame>,String>; fn reset(&mut self);
    /// Select the video decoder backend when the implementation supports it:
    /// 0 = auto (prefer hardware), 1 = hardware (VAAPI), 2 = software (FFmpeg).
    fn set_decode_mode(&mut self,_mode:u8)->Result<(),String>{Ok(())}
    /// Whether this decoder implements `set_decode_mode` with real backend choices.
    fn supports_decode_mode(&self)->bool {false}
    /// Explicit decoder evidence that startup parameters are missing, not merely slow output.
    fn missing_startup_parameters(&self)->bool {false}
    /// Frames finished since the last call, without new input; an asynchronous decoder
    /// returns a picture here instead of holding it until the next access unit arrives.
    fn poll(&mut self)->Vec<Frame> {Vec::new()}
    /// True when the decoder is currently using hardware (VAAPI) decoding.
    fn hardware_active(&self)->bool {false}
    /// One-shot: a software fallback lost an unconfirmed recovery picture; the caller must
    /// request a fresh key frame and re-arm its gate.
    fn take_recovery_request(&mut self)->bool {false} }
pub trait FrameSink { fn present(&mut self,frame:&Frame)->Result<(),String>; }
pub const STARTUP_PARAMETERS_MISSING:&str="viewer startup video parameters missing";
/// The CONTROL channel never opened, so the echo handshake never completed either. The host
/// starts a track for a session only after that handshake, so it cannot show a picture either.
pub const CONTROL_STAYS_CLOSED:&str="viewer CONTROL channel stayed closed";
#[derive(Default)]
pub struct StartupRecovery { since:Option<std::time::Instant>, presented:bool }
impl StartupRecovery {
    pub fn stalled(&mut self,now:std::time::Instant,ready:bool,video_packets:u64,missing:bool,presented:bool)->bool {
        self.presented|=presented;
        if self.presented||!ready||video_packets==0||!missing {self.since=None;return false}
        now.saturating_duration_since(*self.since.get_or_insert(now))>=std::time::Duration::from_secs(8)
    }
}
/// Tracks a session whose CONTROL channel never opened. `StartupRecovery` deliberately ignores
/// that case (`!ready` returns false), so it cannot notice it: the missing startup parameters
/// are a *consequence* of the handshake that never completed, not the first symptom.
#[derive(Default)]
pub struct ControlRecovery { since:Option<std::time::Instant>, opened:bool }
impl ControlRecovery {
    /// True once the CONTROL channel stayed closed for `limit` and no picture was shown.
    /// `opened` latches: once the channel opened, this tracker stops interfering and
    /// `StartupRecovery` takes over.
    pub fn stalled(&mut self,now:std::time::Instant,control_open:bool,presented:bool,limit:std::time::Duration)->bool {
        if control_open||presented {self.opened=true;self.since=None;return false}
        if self.opened {return false}
        now.saturating_duration_since(*self.since.get_or_insert(now))>=limit
    }
}
/// Counts only (access units, presented frames, decode errors) for the periodic stats line.
pub static STATS:[std::sync::atomic::AtomicU64;3]=[std::sync::atomic::AtomicU64::new(0),std::sync::atomic::AtomicU64::new(0),std::sync::atomic::AtomicU64::new(0)];
fn wants_key_frame(units:u64,presented:u64)->bool {presented==0 && units%30==0}
/// True when an Annex-B access unit carries a picture the decoder can restart from: an IDR/IRAP,
/// an H.264 recovery-point SEI or an H.264 I slice (some hosts answer PLI without an IDR, #136).
pub fn is_key_frame(codec:super::media::Codec,au:&[u8])->bool {
    au.windows(4).enumerate().filter(|(_,w)|w[..3]==[0,0,1]).any(|(i,w)|match codec {
        super::media::Codec::H264=>match w[3]&0x1f {5=>true,6=>au.get(i+4)==Some(&6),1=>h264_i_slice(&au[i+4..]),_=>false},
        super::media::Codec::H265=>(16..=21).contains(&((w[3]>>1)&0x3f)),
    })
}
/// Reads first_mb_in_slice and slice_type (both ue(v)) from a slice header; I = 2 or 7.
fn h264_i_slice(rbsp:&[u8])->bool {
    let mut bit=0usize;
    let mut ue=||->Option<u32>{
        let mut zeros=0;
        while (rbsp.get(bit/8)?>>(7-bit%8))&1==0 {zeros+=1;bit+=1;if zeros>31 {return None}}
        bit+=1;let mut v=0u32;
        for _ in 0..zeros {v=(v<<1)|u32::from((rbsp.get(bit/8)?>>(7-bit%8))&1);bit+=1;}
        Some((1u32<<zeros)-1+v)
    };
    ue().is_some() && matches!(ue(),Some(2|7))
}
/// True when an access unit only carries parameter-set NALs (H.264 SPS/PPS; H.265 VPS/SPS/PPS).
/// They contain no picture and need no reference frame, so KeyGate must let them reach the decoder
/// and its parameter-set cache even while it waits for a random access point.
fn is_parameter_set_au(codec:super::media::Codec,au:&[u8])->bool {
    let mut i=0;let mut found=false;
    while i+3<au.len() {
        let start=if au[i..].starts_with(&[0,0,0,1]) {i+4} else if au[i..].starts_with(&[0,0,1]) {i+3} else {i+=1;continue};
        let Some(&b)=au.get(start) else {break};
        let parameter_set=match codec {super::media::Codec::H264=>matches!(b&0x1f,7|8),super::media::Codec::H265=>matches!((b>>1)&0x3f,32|33|34)};
        if !parameter_set {return false}
        found=true;i=start+1;
    }
    found
}
/// After a local reset, holds back pictures until a restart point arrives, but never longer
/// than `limit`: a host that ignores PLI must not leave the window blank (#136).
pub struct KeyGate { since:Option<std::time::Instant>, limit:std::time::Duration }
impl KeyGate {
    pub fn new()->Self {Self{since:None,limit:std::time::Duration::from_millis(1500)}}
    pub fn arm(&mut self) {self.since.get_or_insert_with(std::time::Instant::now);}
    /// False = drop this unit and keep asking for a key frame. Parameter-set-only units pass
    /// without clearing the wait (a post-switch resolution change sends new SPS/PPS first).
    pub fn admit(&mut self,codec:super::media::Codec,au:&[u8])->bool {
        let Some(since)=self.since else {return true};
        let timed_out=since.elapsed()>=self.limit;
        if timed_out || is_key_frame(codec,au) {
            if timed_out {log::debug!("Viewer desktop: no key frame within {:?} after reset; decoding on",self.limit);}
            self.since=None;true
        } else if is_parameter_set_au(codec,au) {true}
        else {false}
    }
}
fn present(sink:&mut dyn FrameSink,frame:&Frame)->Result<(),String> {
    sink.present(frame)?;
    // Local acceptance aid: UU_VIEWER_DUMP_FRAME=path writes the 5th frame as PPM (owner's own screen).
    if STATS[1].fetch_add(1,Ordering::Relaxed)==std::env::var("UU_VIEWER_DUMP_FRAME_INDEX").ok().and_then(|v|v.parse().ok()).unwrap_or(4u64) { if let Some(path)=std::env::var_os("UU_VIEWER_DUMP_FRAME") {
        let mut ppm=format!("P6\n{} {}\n255\n",frame.width,frame.height).into_bytes();ppm.extend_from_slice(&frame.rgb);let _=std::fs::write(path,ppm);
    }}
    Ok(())
}
fn decode(decoder:&mut dyn Decoder,au:&[u8],codec:super::media::Codec,pli:&AtomicBool)->Vec<Frame> {
    diagnose_au(3,codec,au);
    let units=STATS[0].fetch_add(1,Ordering::Relaxed)+1;
    // A later session can join a clean stream with no IDR in flight (#124): keep asking until a frame shows.
    if wants_key_frame(units,STATS[1].load(Ordering::Relaxed)) {
        pli.store(true,Ordering::Release);
        if units==300 { log::warn!("Viewer desktop: no decodable frame after {units} access units; requesting key frames (another session may hold the host)"); }
    }
    // Local diagnostic: UU_VIEWER_DUMP_H264=path appends the first 300 access units (owner's own stream).
    if codec==super::media::Codec::H264 && STATS[0].load(Ordering::Relaxed)<=300 { if let Some(path)=std::env::var_os("UU_VIEWER_DUMP_H264") {
        use std::io::Write; if let Ok(mut f)=std::fs::OpenOptions::new().create(true).append(true).open(path){let _=f.write_all(au);}
    }}
    match decoder.decode(au) {
        Ok(frames)=>frames,
        Err(_)=>{STATS[2].fetch_add(1,Ordering::Relaxed);decoder.reset();pli.store(true,Ordering::Release);Vec::new()},
    }
}
/// Feed reference-dependent units in FIFO order, but present only the newest decoded picture.
pub fn pump(desktop:&Desktop,decoder:&mut dyn Decoder,sink:&mut dyn FrameSink,gate:&mut KeyGate)->Result<Option<super::media::Codec>,String> {
    let started=std::time::Instant::now();
    pump_with_elapsed(desktop,decoder,sink,gate,||started.elapsed())
}
fn pump_with_elapsed(desktop:&Desktop,decoder:&mut dyn Decoder,sink:&mut dyn FrameSink,gate:&mut KeyGate,mut elapsed:impl FnMut()->std::time::Duration)->Result<Option<super::media::Codec>,String> {
    let mut newest=None;let mut codec=None;
    for _ in 0..8 {
        let Some(au)=desktop.units.pop() else {break};
        if desktop.reset.swap(false,Ordering::AcqRel) || au.reset_before {decoder.reset();gate.arm();}
        if !gate.admit(au.codec,&au.data) {diagnose_au(2,au.codec,&au.data);diagnose_event(2);desktop.pli.store(true,Ordering::Release);}
        else {
            decoder.set_codec(au.codec)?;codec=Some(au.codec);
            let mut frames=decode(decoder,&au.data,au.codec,&desktop.pli);
            if let Some(frame)=frames.pop() {newest=Some(frame);}
        }
        // A soft budget between calls: an in-progress decoder call cannot be interrupted.
        if elapsed()>=std::time::Duration::from_millis(4) {break}
    }
    // Asynchronous decoders may finish a picture even when no new input has arrived.
    if let Some(frame)=decoder.poll().pop() {newest=Some(frame);}
    if decoder.take_recovery_request() {gate.arm();desktop.pli.store(true,Ordering::Release);}
    if let Some(frame)=newest {present(sink,&frame)?;}
    Ok(codec)
}
#[cfg(test)] mod tests {
    #[test] fn startup_recovery_requires_persistent_decoder_evidence_and_stops_after_picture(){
        let start=std::time::Instant::now();let mut r=super::StartupRecovery::default();
        assert!(!r.stalled(start,true,200,false,false));
        assert!(!r.stalled(start+std::time::Duration::from_secs(60),true,200,false,false));
        assert!(!r.stalled(start,true,0,true,false));
        assert!(!r.stalled(start,false,200,true,false));
        assert!(!r.stalled(start,true,200,true,false));
        assert!(!r.stalled(start+std::time::Duration::from_secs(7),true,200,true,false));
        assert!(r.stalled(start+std::time::Duration::from_secs(8),true,200,true,false));
        assert!(!r.stalled(start+std::time::Duration::from_secs(9),true,200,false,false));
        assert!(!r.stalled(start+std::time::Duration::from_secs(10),true,200,true,false));
        assert!(!r.stalled(start+std::time::Duration::from_secs(11),true,200,true,true));
        assert!(!r.stalled(start+std::time::Duration::from_secs(99),true,200,true,false));
    }
    #[test] fn control_recovery_fires_only_when_the_channel_stays_closed(){
        let start=std::time::Instant::now();let mut r=super::ControlRecovery::default();
        let limit=std::time::Duration::from_secs(30);
        // A closed channel that stays closed long enough is a failure.
        assert!(!r.stalled(start,false,false,limit));
        assert!(!r.stalled(start+std::time::Duration::from_secs(29),false,false,limit));
        assert!(r.stalled(start+std::time::Duration::from_secs(30),false,false,limit));
        // The channel opened: the tracker latches and never fires again, so a later close
        // (for example after the picture is up) is left to the normal session handling.
        let mut r=super::ControlRecovery::default();
        assert!(!r.stalled(start,false,false,limit));
        assert!(!r.stalled(start+std::time::Duration::from_secs(5),true,false,limit));
        assert!(!r.stalled(start+std::time::Duration::from_secs(600),false,false,limit));
    }
    #[test] fn control_recovery_stops_once_a_picture_arrived(){
        // A picture without an open CONTROL channel is unusual, but it must not trigger a
        // reconnect: the picture is the evidence that the session works.
        let start=std::time::Instant::now();let mut r=super::ControlRecovery::default();
        assert!(!r.stalled(start+std::time::Duration::from_secs(600),false,true,std::time::Duration::from_secs(30)));
        assert!(!r.stalled(start+std::time::Duration::from_secs(601),false,true,std::time::Duration::from_secs(30)));
    }
    #[test] fn control_recovery_and_startup_recovery_cover_disjoint_cases(){
        // `StartupRecovery` deliberately ignores a session that is not ready, which is exactly
        // the case `ControlRecovery` handles: the two must not overlap, or a closed channel
        // would be reported as missing startup parameters.
        let start=std::time::Instant::now();let limit=std::time::Duration::from_secs(30);
        let mut startup=super::StartupRecovery::default();
        let mut control=super::ControlRecovery::default();
        // Both trackers are polled from the first stats tick, so both start their timer there.
        assert!(!startup.stalled(start,false,200,true,false));
        assert!(!control.stalled(start,false,false,limit));
        // Not ready (CONTROL closed) and the decoder reports missing parameters.
        let at=start+std::time::Duration::from_secs(31);
        assert!(!startup.stalled(at,false,200,true,false));
        assert!(control.stalled(at,false,false,limit));
    }
    #[test] fn key_frames_by_nal_type(){
        use crate::viewer::media::Codec;
        assert!(super::is_key_frame(Codec::H264,&[0,0,0,1,0x67,1,0,0,0,1,0x68,2,0,0,0,1,0x65,3]));
        assert!(!super::is_key_frame(Codec::H264,&[0,0,0,1,0x61,1]));
        assert!(super::is_key_frame(Codec::H265,&[0,0,0,1,0x40,1,0,0,1,0x26,1,3]));
        assert!(!super::is_key_frame(Codec::H265,&[0,0,0,1,0x02,1]));
        // I slice (first_mb=0 '1', slice_type=7 '0001000') and P slice (slice_type=5 '00110').
        assert!(super::is_key_frame(Codec::H264,&[0,0,0,1,0x41,0b1000_1000,0]));
        assert!(!super::is_key_frame(Codec::H264,&[0,0,0,1,0x41,0b1001_1000]));
        // Recovery-point SEI (payload type 6).
        assert!(super::is_key_frame(Codec::H264,&[0,0,0,1,0x06,0x06,1,0x80]));
    }
    #[test] fn key_gate_waits_then_gives_up(){
        use crate::viewer::media::Codec;
        let mut g=super::KeyGate::new();let p=[0,0,0,1,0x41,0b1001_1000];
        assert!(g.admit(Codec::H264,&p));
        g.arm();assert!(!g.admit(Codec::H264,&p));
        assert!(g.admit(Codec::H264,&[0,0,0,1,0x65,0x88]));assert!(g.admit(Codec::H264,&p));
        g.limit=std::time::Duration::ZERO;g.arm();assert!(g.admit(Codec::H264,&p));
    }
    #[test] fn key_gate_admits_parameter_sets_without_clearing_the_wait(){
        use crate::viewer::media::Codec;
        let mut g=super::KeyGate::new();g.arm();
        let sps=[0,0,0,1,0x67,0x42,0x00,0x0a];let pps=[0,0,0,1,0x68,0xce];
        assert!(super::is_parameter_set_au(Codec::H264,&sps));assert!(super::is_parameter_set_au(Codec::H264,&pps));
        assert!(g.admit(Codec::H264,&sps));assert!(g.admit(Codec::H264,&pps));
        assert!(!g.admit(Codec::H264,&[0,0,0,1,0x41,0b1001_1000]));
        assert!(g.admit(Codec::H264,&[0,0,0,1,0x65,0x88]));
        let mut h=super::KeyGate::new();h.arm();assert!(h.admit(Codec::H265,&[0,0,0,1,0x40,1]));
        assert!(!super::is_parameter_set_au(Codec::H264,&[0,0,0,1,0x65,0x88]));
    }
    #[test] fn parameter_sets_reach_decoder_while_key_gate_waits(){
        struct SeenDec(Vec<Vec<u8>>);
        impl Decoder for SeenDec {
            fn set_codec(&mut self,_:crate::viewer::media::Codec)->Result<(),String>{Ok(())}
            fn decode(&mut self,au:&[u8])->Result<Vec<Frame>,String>{self.0.push(au.to_vec());Ok(vec![])}
            fn reset(&mut self){}
        }
        let desktop=Desktop::default();let mut d=SeenDec(Vec::new());let mut s=Sink(0);let mut gate=KeyGate::new();gate.arm();
        let sps=vec![0,0,0,1,0x67,0x42,0x00,0x0a];
        enqueue(&desktop,AccessUnit{codec:Codec::H264,data:sps.clone(),reset_before:false});
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();
        assert_eq!(d.0.first(),Some(&sps));
        assert!(!gate.admit(Codec::H264,&[0,0,0,1,0x41,0b1001_1000]));
        enqueue(&desktop,AccessUnit{codec:Codec::H264,data:vec![0,0,0,1,0x65,0x88],reset_before:false});
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();
        assert_eq!(d.0.len(),2);
    }
    use super::*;
    struct Mock(bool);impl Decoder for Mock {fn set_codec(&mut self,_:crate::viewer::media::Codec)->Result<(),String>{Ok(())} fn decode(&mut self,_:&[u8])->Result<Vec<Frame>,String>{if self.0{Err("synthetic".into())}else{Ok(vec![Frame{width:1,height:1,rgb:vec![0;3],content:None}])}} fn reset(&mut self){self.0=false;}}
    struct Sink(usize);impl FrameSink for Sink{fn present(&mut self,f:&Frame)->Result<(),String>{assert_eq!(f.rgb.len(),3);self.0+=1;Ok(())}}
    #[test] fn requests_key_frames_until_the_first_frame(){
        assert_eq!((1..=90).filter(|&n|wants_key_frame(n,0)).count(),3);
        assert!(!(1..=90).any(|n|wants_key_frame(n,1)));
    }
    #[test] fn decode_error_requests_pli_and_recovers(){
        let desktop=Desktop::default();let mut d=Mock(true);let mut s=Sink(0);let mut gate=KeyGate::new();
        enqueue(&desktop,unit(0,false));
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();assert!(desktop.pli.load(Ordering::Acquire));assert_eq!(s.0,0);
        enqueue(&desktop,unit(1,false));
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();assert_eq!(s.0,1);
    }

    use crate::viewer::media::{AccessUnit,Codec};
    use std::time::Duration;
    fn unit(id:u32,key:bool)->AccessUnit {
        let mut data=vec![0,0,0,1,if key {0x65}else{0x41},0b1001_1000];
        data.extend_from_slice(&id.to_le_bytes());AccessUnit{codec:Codec::H264,data,reset_before:false}
    }
    fn picture(id:u32)->Frame {Frame{width:1,height:1,rgb:id.to_le_bytes()[..3].to_vec(),content:None}}
    #[derive(Default)]
    struct BatchDecoder {seen:Vec<u32>,resets:usize,pending:Vec<Frame>,extra_picture:bool}
    impl Decoder for BatchDecoder {
        fn set_codec(&mut self,_:Codec)->Result<(),String>{Ok(())}
        fn decode(&mut self,au:&[u8])->Result<Vec<Frame>,String>{
            let id=u32::from_le_bytes(au[6..].try_into().unwrap());self.seen.push(id);
            let mut frames=vec![picture(id)];if self.extra_picture {frames.push(picture(id+100));}Ok(frames)
        }
        fn reset(&mut self){self.resets+=1;self.pending.clear();}
        fn poll(&mut self)->Vec<Frame>{std::mem::take(&mut self.pending)}
    }
    #[derive(Default)]
    struct Pictures(Vec<u32>);
    impl FrameSink for Pictures {
        fn present(&mut self,frame:&Frame)->Result<(),String>{assert_eq!(frame.rgb.len(),3);self.0.push(u32::from_le_bytes([frame.rgb[0],frame.rgb[1],frame.rgb[2],0]));Ok(())}
    }
    // Match the RTP reader's overflow signal without a network or wall-clock sleeps.
    fn enqueue(desktop:&Desktop,au:AccessUnit)->bool {
        let dropped=desktop.units.push(au);
        if dropped {desktop.reset.store(true,Ordering::Release);desktop.pli.store(true,Ordering::Release);}
        dropped
    }
    #[test] fn one_unit_per_tick_overflows_even_with_a_larger_queue(){
        for capacity in [3,8] {
            let q=Latest::new(capacity);let mut arrived=0;let mut dropped=0;
            // 1,000 ticks at 125 Hz = 8 seconds; exactly 1,152 units arrive at 144 Hz.
            for tick in 1..=1000 {
                let due=tick*144/125;
                while arrived<due {dropped+=usize::from(q.push(arrived));arrived+=1;}
                assert!(q.pop().is_some());
            }
            assert_eq!(arrived,1152);assert_eq!(dropped,152-(capacity-1));
        }
    }
    #[test] fn batches_keep_up_with_144_units_per_second_in_fifo_order(){
        let desktop=Desktop::default();let mut d=BatchDecoder::default();let mut s=Pictures::default();let mut gate=KeyGate::new();let mut arrived=0;
        for tick in 1..=1000 {
            let due=tick*144/125;
            while arrived<due {assert!(!enqueue(&desktop,unit(arrived,false)));arrived+=1;}
            let before=s.0.len();
            assert_eq!(pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap(),Some(Codec::H264));
            assert_eq!(s.0.len(),before+1);assert_eq!(s.0.last(),Some(&(due-1)));
        }
        assert_eq!(arrived,1152);assert_eq!(d.seen,(0..1152).collect::<Vec<_>>());
        assert_eq!(d.resets,0);assert!(desktop.units.pop().is_none());assert!(!desktop.reset.load(Ordering::Acquire));
    }
    #[test] fn batch_presents_only_the_latest_picture_and_polls_when_idle(){
        let desktop=Desktop::default();let mut d=BatchDecoder{extra_picture:true,..Default::default()};let mut s=Pictures::default();let mut gate=KeyGate::new();
        for id in 0..3 {assert!(!enqueue(&desktop,unit(id,false)));}
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();
        assert_eq!(d.seen,vec![0,1,2]);assert_eq!(s.0,vec![102]);
        d.pending=vec![picture(103),picture(104)];
        assert_eq!(pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap(),None);
        assert_eq!(s.0,vec![102,104]);
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();assert_eq!(s.0,vec![102,104]);
        enqueue(&desktop,unit(105,false));d.pending=vec![picture(206)];
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();assert_eq!(s.0,vec![102,104,206]);
    }
    #[test] fn software_fallback_recovery_request_rearms_the_gate_and_requests_pli(){
        struct Recovering{calls:u32,request:bool}
        impl Decoder for Recovering {
            fn set_codec(&mut self,_:Codec)->Result<(),String>{Ok(())}
            fn decode(&mut self,_:&[u8])->Result<Vec<Frame>,String>{self.calls+=1;Ok(vec![])}
            fn reset(&mut self){}
            fn take_recovery_request(&mut self)->bool{std::mem::take(&mut self.request)}
        }
        let desktop=Desktop::default();let mut d=Recovering{calls:0,request:true};let mut s=Sink(0);let mut gate=KeyGate::new();
        enqueue(&desktop,unit(0,true));
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();
        assert_eq!(d.calls,1);assert!(desktop.pli.load(Ordering::Acquire));assert!(gate.since.is_some());
        enqueue(&desktop,unit(1,false));
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();
        assert_eq!(d.calls,1);
        enqueue(&desktop,unit(2,true));
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();
        assert_eq!(d.calls,2);
    }
    #[test] fn actual_queue_loss_still_resets_and_waits_for_a_key_frame(){
        let desktop=Desktop{units:Latest::new(8),..Default::default()};let mut d=BatchDecoder::default();let mut s=Pictures::default();let mut gate=KeyGate::new();
        for id in 0..8 {assert!(!enqueue(&desktop,unit(id,false)));}
        assert!(enqueue(&desktop,unit(8,false)));
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();
        assert_eq!(d.resets,1);assert!(d.seen.is_empty());assert!(s.0.is_empty());assert!(desktop.pli.load(Ordering::Acquire));
        enqueue(&desktop,unit(9,false));enqueue(&desktop,unit(10,true));enqueue(&desktop,unit(11,false));
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();
        assert_eq!(d.resets,1);assert_eq!(d.seen,vec![10,11]);assert_eq!(s.0,vec![11]);
    }
    #[test] fn repaired_rtp_burst_keeps_the_first_keyframe_and_reference_chain(){
        let desktop=Desktop::default();let mut d=BatchDecoder::default();let mut s=Pictures::default();let mut gate=KeyGate::new();
        for id in 0..40 {assert!(!enqueue(&desktop,unit(id,id==0)));}
        for _ in 0..5 {pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();}
        assert_eq!(d.seen,(0..40).collect::<Vec<_>>());assert_eq!(d.resets,0);assert_eq!(s.0.last(),Some(&39));
    }
    #[test] fn batch_count_limit_leaves_remaining_units_for_the_next_tick(){
        let desktop=Desktop{units:Latest::new(12),..Default::default()};let mut d=BatchDecoder::default();let mut s=Pictures::default();let mut gate=KeyGate::new();
        for id in 0..12 {assert!(!enqueue(&desktop,unit(id,false)));}
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();
        assert_eq!(d.seen,(0..8).collect::<Vec<_>>());assert_eq!(s.0,vec![7]);
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();
        assert_eq!(d.seen,(0..12).collect::<Vec<_>>());assert_eq!(s.0,vec![7,11]);
    }
    #[test] fn elapsed_budget_is_checked_between_calls_and_preserves_the_queue(){
        let desktop=Desktop::default();let mut d=BatchDecoder::default();let mut s=Pictures::default();let mut gate=KeyGate::new();
        for id in 0..4 {enqueue(&desktop,unit(id,false));}
        let mut times=[Duration::from_millis(3),Duration::from_millis(4)].into_iter();
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||times.next().unwrap()).unwrap();
        assert_eq!(d.seen,vec![0,1]);assert_eq!(s.0,vec![1]);
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::from_millis(20)).unwrap();
        assert_eq!(d.seen,vec![0,1,2]);assert_eq!(s.0,vec![1,2]);
        pump_with_elapsed(&desktop,&mut d,&mut s,&mut gate,||Duration::ZERO).unwrap();
        assert_eq!(d.seen,vec![0,1,2,3]);assert_eq!(s.0,vec![1,2,3]);
    }
}
