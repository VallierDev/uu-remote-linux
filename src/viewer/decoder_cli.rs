//! H.264/H.265 decoding through an external `ffmpeg` process, like the host's encoder pipeline.
//! Needs only the ffmpeg CLI, not FFmpeg development libraries.
//! Raw RGB frames use FIFO size metadata from the final showinfo filter. A resolution change keeps
//! the same decoder and its parameter sets/reference pictures. `UU_VIEWER_SIZE` still selects a
//! fixed letterboxed canvas; a second showinfo filter supplies each frame's source aspect.
use super::desktop::{Decoder,Frame};
use super::media::Codec;
use std::io::{BufRead,Read,Write};
use std::process::{Child,ChildStdin,Command,Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool,Ordering};
use std::sync::mpsc::{Receiver,TryRecvError};

pub struct Cli { child:Child, input:Option<ChildStdin>, codec:Codec, frames:Receiver<Frame>, fixed:Option<(u32,u32)>, missing_parameters:Arc<AtomicBool>, produced:Arc<AtomicBool>, hardware_active:Arc<AtomicBool>, decode_mode:u8, hardware_attempted:bool, cached_parameters:Vec<Vec<u8>>, replay_parameters:bool, pending_aus:Vec<Vec<u8>>, recovery_requested:bool }

impl Cli {
    /// `UU_VIEWER_SIZE=WxH` scales into a fixed canvas (default: native size); `UU_VIEWER_FFMPEG` the binary.
    pub fn new()->Result<Self,String> { Self::new_with_mode(0) }
    pub fn new_with_mode(decode_mode:u8)->Result<Self,String> {
        let fixed=std::env::var("UU_VIEWER_SIZE").ok()
            .and_then(|v|{let (w,h)=v.split_once('x')?;Some((w.parse().ok()?,h.parse().ok()?))})
            .filter(|&(w,h):&(u32,u32)|(16..=8192).contains(&w)&&(16..=8192).contains(&h)&&w%2==0&&h%2==0);
        Self::with_codec_mode(Codec::H264,fixed,decode_mode)
    }
    fn with_codec(codec:Codec,fixed:Option<(u32,u32)>)->Result<Self,String> { Self::with_codec_mode(codec,fixed,2) }
    fn with_codec_mode(codec:Codec,fixed:Option<(u32,u32)>,decode_mode:u8)->Result<Self,String> {
        let ffmpeg=std::env::var("UU_VIEWER_FFMPEG").unwrap_or_else(|_|"ffmpeg".into());
        let mut filter=fixed.map(|(width,height)|format!("showinfo@uu_source=checksum=0,scale={width}:{height}:force_original_aspect_ratio=decrease:flags=lanczos,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,")).unwrap_or_default();
        filter.push_str("format=pix_fmts=rgb24,showinfo@uu_frame=checksum=0");
        let passthrough=passthrough_args(&ffmpeg);
        let mut command=Command::new(&ffmpeg);
        let hardware=decode_mode==1||(decode_mode==0&&std::path::Path::new(&vaapi_device()).exists());
        if hardware {
            let device=vaapi_device();
            command.args(["-hwaccel","vaapi","-vaapi_device",&device]);
        }
        // Keep packets consumed by the 32-byte probe: they can contain the stream's only IDR.
        command.args(["-hide_banner","-loglevel","info","-nostats","-nostdin","-threads","1","-probesize","32","-analyzeduration","0",
                "-flags","low_delay","-f",codec.demuxer(),"-i","pipe:0","-an","-vf",&filter]);
        let mut child=command.args(["-pix_fmt","rgb24",
                // Raw H.264/H.265 carries no timestamps; constant-rate output dropped almost every frame of
                // the official Mac host's stream (270 → 2). Pass frames through unchanged.
                // No implicit scale back to the initial size; one encoder thread preserves the
                // filter's frame order without frame-thread buffering. RGB sizes may change.
                passthrough.0,passthrough.1,"-noautoscale","-threads","1","-f","rawvideo","pipe:1"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().map_err(|e|format!("Start ffmpeg decoder: {e}"))?;
        let input=child.stdin.take().ok_or("ffmpeg stdin missing")?;
        let mut output=child.stdout.take().ok_or("ffmpeg stdout missing")?;
        let missing_parameters=Arc::new(AtomicBool::new(false));let produced=Arc::new(AtomicBool::new(false));
        let hardware_active=Arc::new(AtomicBool::new(hardware));
        // showinfo emits one size before each RGB frame, including after filter reinitialization.
        // Keep only dimensions, not FFmpeg's other metadata, and bound the metadata backlog too.
        let (size_tx,size_rx)=std::sync::mpsc::sync_channel::<(u32,u32,Option<(u32,u32)>)>(64);
        if let Some(stderr)=child.stderr.take() {
            let missing=missing_parameters.clone();
            let hw=hardware_active.clone();
            let _=std::thread::Builder::new().name("uu-viewer-ffmpeg-info".into()).spawn(move||{
                let mut source=None;
                for line in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
                    if is_missing_parameter_error(&line) && !missing.swap(true,Ordering::AcqRel) {
                        log::warn!("Viewer decoder: missing video parameter sets; waiting for a decodable startup picture");
                    }
                    if is_vaapi_setup_error(&line) && hw.swap(false,Ordering::AcqRel) {
                        log::warn!("Viewer decoder: VAAPI setup failed");
                    }
                    if fixed.is_some() {if let Some(size)=parse_frame_size(&line,"uu_source") {source=Some(size);}}
                    if let Some((w,h))=parse_frame_size(&line,"uu_frame") {
                        if size_tx.send((w,h,source)).is_err(){break}
                    }
                }
            });
        }
        // Bounded: a slow window drops decoded frames instead of growing memory.
        let (tx,frames)=std::sync::mpsc::sync_channel(2);
        let output_ready=produced.clone();
        std::thread::Builder::new().name("uu-viewer-decode".into()).spawn(move||{
            let mut last_size=None;
            while let Ok((width,height,content))=size_rx.recv() {
                let size=width as usize*height as usize*3;
                let mut frame=vec![0;size];
                if output.read_exact(&mut frame).is_err() {break;}
                if last_size!=Some((width,height,content)) {log::info!("Viewer decoder frame size: width={width} height={height} content={content:?}");last_size=Some((width,height,content));}
                output_ready.store(true,Ordering::Release);
                match tx.try_send(Frame{width,height,rgb:frame,content}) { Ok(())|Err(std::sync::mpsc::TrySendError::Full(_))=>{}, Err(_)=>break }
            }
        }).map_err(|e|format!("Decoder reader: {e}"))?;
        Ok(Self{child,input:Some(input),codec,frames,fixed,missing_parameters,produced,hardware_active,decode_mode,hardware_attempted:hardware,cached_parameters:Vec::new(),replay_parameters:false,pending_aus:Vec::new(),recovery_requested:false})
    }
}
fn is_missing_parameter_error(line:&str)->bool {line.contains("non-existing PPS") || line.contains("SPS unavailable") || line.contains("PPS id out of range")}
fn is_vaapi_setup_error(line:&str)->bool {let line=line.to_ascii_lowercase();line.contains("vaapi")&&(line.contains("failed")||line.contains("error")||line.contains("no va display"))}

fn is_parameter_set(codec:Codec,nal:&[u8])->bool {
    if nal.is_empty() {return false}
    match codec {Codec::H264=>matches!(nal[0]&0x1f,7|8),Codec::H265=>matches!((nal[0]>>1)&0x3f,32|33|34)}
}
/// True when an access unit carries a picture slice, not merely parameter sets.
fn contains_slice(codec:Codec,au:&[u8])->bool {
    let mut i=0;
    while i+3<au.len() {
        let start=if au[i..].starts_with(&[0,0,0,1]) {i+4} else if au[i..].starts_with(&[0,0,1]) {i+3} else {i+=1;continue};
        if let Some(&b)=au.get(start) {
            let slice=match codec {Codec::H264=>matches!(b&0x1f,1..=5),Codec::H265=>matches!((b>>1)&0x3f,0..=9|16..=21)};
            if slice {return true}
        }
        i=start;
    }
    false
}
/// Annex-B parameter sets from an access unit, kept to replay them into a rebuilt decoder.
fn collect_parameter_sets(codec:Codec,au:&[u8])->Vec<Vec<u8>> {
    let mut out=Vec::new();let mut i=0;
    while i+3<au.len() {
        let start=if au[i..].starts_with(&[0,0,0,1]) {i+4} else if au[i..].starts_with(&[0,0,1]) {i+3} else {i+=1;continue};
        let mut end=start;
        while end<au.len() && !((end+3<au.len()&&&au[end..end+4]==[0,0,0,1])||(end+2<au.len()&&&au[end..end+3]==[0,0,1])) {end+=1}
        if is_parameter_set(codec,&au[start..end]) {let mut v=vec![0,0,0,1];v.extend_from_slice(&au[start..end]);out.push(v);}
        i=end;
    }
    out
}

struct BitReader<'a>{data:&'a [u8],at:usize}
impl<'a> BitReader<'a>{
    fn new(data:&'a [u8])->Self{Self{data,at:0}}
    fn bit(&mut self)->Option<u8>{if self.at/8>=self.data.len(){return None}let bit=(self.data[self.at/8]>>(7-self.at%8))&1;self.at+=1;Some(bit)}
    fn bits(&mut self,n:usize)->Option<u32>{let mut v=0u32;for _ in 0..n {v=(v<<1)|u32::from(self.bit()?);}Some(v)}
    fn skip(&mut self,n:usize)->Option<()>{for _ in 0..n{self.bit()?;}Some(())}
    fn ue(&mut self)->Option<u32>{let mut zeros=0usize;while self.bit()?==0 {zeros+=1;if zeros>31{return None}}let mut v=0u32;for _ in 0..zeros{v=(v<<1)|u32::from(self.bit()?);}Some((1u32<<zeros)-1+v)}
}
fn rbsp(data:&[u8])->Vec<u8>{let mut out=Vec::with_capacity(data.len());let mut zeros=0;for &b in data {if zeros>=2&&b==3 {zeros=0;continue}out.push(b);if b==0{zeros+=1}else{zeros=0}}out}
/// The parameter-set id used as the cache key: H.264 SPS/PPS and H.265 VPS/SPS/PPS.
fn parameter_set_id(codec:Codec,nal:&[u8])->Option<u32>{
    let (typ,body)=match codec {Codec::H264 if !nal.is_empty()=>(nal[0]&0x1f,&nal[1..]),Codec::H265 if nal.len()>1=>((nal[0]>>1)&0x3f,&nal[2..]),_=>return None};
    let data=rbsp(body);let mut r=BitReader::new(&data);
    if codec==Codec::H264 {match typ {7=>{r.bits(8)?;r.bits(8)?;r.bits(8)?;r.ue()},8=>r.ue(),_=>None}}
    else {match typ {32=>r.bits(4),33=>{r.bits(4)?;let max=r.bits(3)?;r.bit()?;r.skip(96)?;if max>0{return None}r.ue()},34=>r.ue(),_=>None}}
}
fn parameter_set_key(codec:Codec,nal:&[u8])->(u8,u32) {
    let at=nal.windows(3).position(|w|w==[0,0,1]).map_or(0,|i|i+3);
    let bytes=nal.get(at..).unwrap_or(&[]);
    let kind=match codec {Codec::H264=>bytes.first().map_or(0,|b|b&0x1f),Codec::H265=>bytes.first().map_or(0,|b|(b>>1)&0x3f)};
    (kind,parameter_set_id(codec,bytes).unwrap_or(u32::MAX))
}
/// Replay order: a PPS depends on its SPS (and an HEVC SPS depends on its VPS). Updating only
/// the SPS evicts it from the middle of the cache; a plain remove+push would put PPS first.
fn parameter_set_order(codec:Codec,nal:&[u8])->u8 {
    let at=nal.windows(3).position(|w|w==[0,0,1]).map_or(0,|i|i+3);
    let kind=match codec {Codec::H264=>nal.get(at).map_or(0,|b|b&0x1f),Codec::H265=>nal.get(at).map_or(0,|b|(b>>1)&0x3f)};
    match codec {Codec::H264=>match kind{7=>0,8=>1,_=>2},Codec::H265=>match kind{32=>0,33=>1,34=>2,_=>3}}
}

fn vaapi_device()->String {std::env::var("UU_VAAPI_DEVICE").unwrap_or_else(|_|"/dev/dri/renderD128".into())}
/// Only our named filter's per-frame record counts; setup/side-data lines are not RGB frames.
fn parse_frame_size(line:&str,name:&str)->Option<(u32,u32)> {
    let rest=line.strip_prefix("[showinfo@")?.strip_prefix(name)?.strip_prefix(" @ ")?;
    if !rest.contains(" n:"){return None}
    let token=rest.split_whitespace().find_map(|word|word.strip_prefix("s:"))?;
    let (w,h)=token.split_once('x')?;
    let (w,h)=(w.parse::<u32>().ok()?,h.parse::<u32>().ok()?);
    ((16..=16384).contains(&w)&&(16..=16384).contains(&h)).then_some((w,h))
}

/// FFmpeg ≥ 5.1 has `-fps_mode`; FFmpeg 8+ removed `-vsync`, and Ubuntu 22.04's 4.4 lacks `-fps_mode`.
/// Probe once per binary with a one-frame null run instead of parsing version strings.
fn passthrough_args(ffmpeg:&str)->(&'static str,&'static str) {
    static CACHE:std::sync::Mutex<Vec<(String,bool)>>=std::sync::Mutex::new(Vec::new());
    let mut cache=CACHE.lock().unwrap_or_else(|e|e.into_inner());
    let fps_mode=match cache.iter().find(|(name,_)|name==ffmpeg) {
        Some(&(_,known))=>known,
        None=>{
            let ok=Command::new(ffmpeg).args(["-hide_banner","-loglevel","quiet","-nostdin","-f","lavfi","-i","color=s=16x16:d=0.04",
                "-fps_mode","passthrough","-f","null","-"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
                .status().is_ok_and(|s|s.success());
            cache.push((ffmpeg.into(),ok));ok
        }
    };
    if fps_mode {("-fps_mode","passthrough")} else {("-vsync","0")}
}

impl Decoder for Cli {
    fn missing_startup_parameters(&self)->bool {self.missing_parameters.load(Ordering::Acquire)&&!self.produced.load(Ordering::Acquire)}
    fn hardware_active(&self)->bool {self.hardware_active.load(Ordering::Acquire)}
    fn supports_decode_mode(&self)->bool {true}
    fn take_recovery_request(&mut self)->bool {let requested=std::mem::take(&mut self.recovery_requested);requested&&!self.produced.load(Ordering::Acquire)}
    fn set_codec(&mut self,codec:Codec)->Result<(),String>{
        if self.codec!=codec {*self=Self::with_codec_mode(codec,self.fixed,self.decode_mode)?;}Ok(())
    }
    fn set_decode_mode(&mut self,mode:u8)->Result<(),String>{
        if self.decode_mode!=mode {self.rebuild_with_mode(mode)?;}Ok(())
    }
    fn reset(&mut self) {}
    fn decode(&mut self,au:&[u8])->Result<Vec<Frame>,String> {
        self.note_unconfirmed(au);
        self.remember_parameter_sets(au);
        if self.can_software_fallback() && self.child.try_wait().ok().flatten().is_some() {
            log::warn!("Viewer decoder: VAAPI process exited before its first picture; rebuilding with software decoding");
            self.rebuild_with_mode(2)?;
            return self.finish_software_fallback();
        }
        match self.write_au(au) {
            Ok(frames)=>{
                if frames.is_empty() && self.can_software_fallback() && self.child.try_wait().ok().flatten().is_some() {
                    log::warn!("Viewer decoder: VAAPI process exited before its first picture; rebuilding with software decoding");
                    self.rebuild_with_mode(2)?;
                    return self.finish_software_fallback();
                }
                Ok(frames)
            }
            Err(_) if self.can_software_fallback()=>{
                log::warn!("Viewer decoder: VAAPI setup failed; rebuilding with software decoding");
                self.rebuild_with_mode(2)?;
                self.finish_software_fallback()
            }
            result=>result,
        }
    }
    fn poll(&mut self)->Vec<Frame> {
        if self.produced.load(Ordering::Acquire) {self.pending_aus.clear();}
        let frames=self.take_frames();
        let empty=frames.as_ref().is_err()||frames.as_ref().is_ok_and(|f|f.is_empty());
        if empty && self.can_software_fallback() && (frames.is_err() || self.child.try_wait().ok().flatten().is_some()) {
            log::warn!("Viewer decoder: VAAPI process exited before its first picture; rebuilding with software decoding");
            if self.rebuild_with_mode(2).is_ok() {return self.finish_software_fallback().unwrap_or_default();}
            return Vec::new();
        }
        frames.unwrap_or_default()
    }
}
impl Cli {
    fn rebuild_with_mode(&mut self,mode:u8)->Result<(),String>{
        let cached=std::mem::take(&mut self.cached_parameters);
        let pending=if self.produced.load(Ordering::Acquire){Vec::new()}else{std::mem::take(&mut self.pending_aus)};
        let mut next=Self::with_codec_mode(self.codec,self.fixed,mode)?;
        next.cached_parameters=cached;next.replay_parameters=!next.cached_parameters.is_empty();
        next.pending_aus=pending;
        *self=next;Ok(())
    }
    /// Keep access units sent before this decoder has shown a picture. A VAAPI process can
    /// accept a recovery key frame on its pipe and only then exit asynchronously; replaying
    /// the pending units into the rebuilt software decoder recovers that lost key frame.
    fn note_unconfirmed(&mut self,au:&[u8]) {
        if self.produced.load(Ordering::Acquire) {self.pending_aus.clear();return}
        if self.hardware_attempted {
            self.pending_aus.push(au.to_vec());
            if self.pending_aus.len()>32 {self.pending_aus.remove(0);}
        }
    }
    fn finish_software_fallback(&mut self)->Result<Vec<Frame>,String>{
        let pending=std::mem::take(&mut self.pending_aus);
        let has_picture=pending.iter().any(|au|contains_slice(self.codec,au));
        let mut out=Vec::new();
        for au in pending {out.extend(self.write_au(&au)?);out.extend(self.take_frames()?);}
        // Only an actual picture access unit is a recovery input. Parameter sets alone (SPS/PPS,
        // or just the first SPS before PPS arrives) have nothing to recover: arming the key gate
        // here would drop the remaining initial parameter sets before remember_parameter_sets().
        if has_picture && out.is_empty() {self.recovery_requested=true;}
        Ok(out)
    }
    fn remember_parameter_sets(&mut self,au:&[u8]){
        for p in collect_parameter_sets(self.codec,au) {
            let key=parameter_set_key(self.codec,&p);
            self.cached_parameters.retain(|old|parameter_set_key(self.codec,old)!=key);
            self.cached_parameters.push(p);
        }
    }
    fn can_software_fallback(&self)->bool {self.hardware_attempted&&!self.produced.load(Ordering::Acquire)}
    fn write_au(&mut self,au:&[u8])->Result<Vec<Frame>,String> {
        let input=self.input.as_mut().ok_or("ffmpeg input closed")?;
        // The raw-stream parser ends an access unit only when the next one starts; an access unit
        // delimiter right after it releases the picture now instead of one remote frame later.
        let delimiter:&[u8]=match self.codec {Codec::H264=>&[0,0,0,1,0x09,0xf0],Codec::H265=>&[0,0,0,1,0x46,0x01,0x50]};
        if self.replay_parameters {
            let mut order:Vec<usize>=(0..self.cached_parameters.len()).collect();
            order.sort_by_key(|&i|parameter_set_order(self.codec,&self.cached_parameters[i]));
            for i in order {input.write_all(&self.cached_parameters[i]).map_err(|_|"ffmpeg decoder exited")?;}
            self.replay_parameters=false;
        }
        input.write_all(au).and_then(|_|input.write_all(delimiter)).and_then(|_|input.flush()).map_err(|_|"ffmpeg decoder exited")?;
        self.take_frames()
    }
    fn take_frames(&mut self)->Result<Vec<Frame>,String> {
        let mut out=Vec::new();
        loop {
            match self.frames.try_recv() {
                Ok(frame)=>out.push(frame),
                Err(TryRecvError::Empty)=>break,
                Err(TryRecvError::Disconnected)=>return Err("ffmpeg decoder exited".into()),
            }
        }
        Ok(out)
    }
}

impl Drop for Cli { fn drop(&mut self) { let _=self.child.kill(); let _=self.child.wait(); } }

#[cfg(test)] mod tests {
    use super::*;
    fn ffmpeg_available()->bool {
        let ffmpeg=std::env::var("UU_VIEWER_FFMPEG").unwrap_or_else(|_|"ffmpeg".into());
        match Command::new(ffmpeg).arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status(){
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{eprintln!("skip: ffmpeg executable is unavailable");false},
            result=>{assert!(result.expect("ffmpeg availability").success());true},
        }
    }
    #[test] fn startup_parameter_errors_are_classified_without_exposing_stderr(){
        assert!(is_missing_parameter_error("[h264 @ 0x00] non-existing PPS 0 referenced"));
        assert!(!is_missing_parameter_error("not enough frames to estimate rate; consider increasing probesize"));
        assert!(!is_missing_parameter_error("concealing 2 DC errors in P frame"));
        assert!(is_vaapi_setup_error("[hevc @ 0x00] Failed setup for format vaapi: hwaccel initialisation returned error."));
        assert!(is_vaapi_setup_error("[VAAPI @ 0x00] No VA display found for device /dev/dri/renderD128."));
        assert!(!is_vaapi_setup_error("[VAAPI @ 0x00] VAAPI driver: iHD driver 24.1"));
    }
    #[test] fn missing_parameters_clear_when_decoder_produces_a_picture(){
        if !ffmpeg_available(){return}
        let mut cli=Cli::with_codec_mode(Codec::H264,None,2).unwrap();
        assert!(!cli.missing_startup_parameters());
        let mut broken=Vec::new();
        for _ in 0..20 {broken.extend_from_slice(&[0,0,0,1,0x41,0x9a,0x20,0,0,0,1,9,0xf0]);}
        let _=cli.decode(&broken);
        let until=std::time::Instant::now()+std::time::Duration::from_secs(3);
        while !cli.missing_startup_parameters() && std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));}
        assert!(cli.missing_startup_parameters());
        let _=cli.decode(include_bytes!("../../tests/fixtures/viewer/red-420.h264"));
        drop(cli.input.take());
        let until=std::time::Instant::now()+std::time::Duration::from_secs(3);
        while cli.missing_startup_parameters() && std::time::Instant::now()<until {let _=cli.poll();std::thread::sleep(std::time::Duration::from_millis(10));}
        assert!(!cli.missing_startup_parameters());
    }
    // Six synthetic red IDRs per fixture; no captured desktop or external encoder dependency.
    #[cfg(unix)] #[test] fn passthrough_follows_ffmpeg_option_support(){
        use std::os::unix::fs::PermissionsExt;
        let dir=std::env::temp_dir().join(format!("uu-ffprobe-{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();
        for (name,script,expected) in [("new","exit 0",("-fps_mode","passthrough")),("old","case \"$*\" in *-fps_mode*) exit 1;; esac",("-vsync","0"))]{
            let path=dir.join(name);std::fs::write(&path,format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(super::passthrough_args(path.to_str().unwrap()),expected);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test] fn software_decode_mode_never_reports_hardware(){
        if !ffmpeg_available(){return}
        let cli=Cli::with_codec_mode(Codec::H264,None,2).unwrap();
        assert!(!cli.hardware_active());
    }
    #[test] fn hardware_startup_failure_rebuilds_software_decoder(){
        if !ffmpeg_available(){return}
        let _lock=crate::viewer::secure_input::ENV_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let old=std::env::var_os("UU_VAAPI_DEVICE");
        std::env::set_var("UU_VAAPI_DEVICE","/nonexistent/uu-viewer-test-vaapi");
        let mut cli=Cli::with_codec_mode(Codec::H264,None,1).unwrap();
        let data=include_bytes!("../../tests/fixtures/viewer/red-420.h264");
        let mut frames=cli.decode(data).unwrap();
        frames.extend(cli.poll());
        let until=std::time::Instant::now()+std::time::Duration::from_secs(5);
        while frames.is_empty()&&std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));frames.extend(cli.poll());if frames.is_empty(){frames.extend(cli.decode(data).unwrap_or_default());}}
        match old {Some(v)=>std::env::set_var("UU_VAAPI_DEVICE",v),None=>std::env::remove_var("UU_VAAPI_DEVICE")}
        assert!(!frames.is_empty(),"software fallback produced no frame");
        assert!(!cli.hardware_active());
    }
    #[test] fn software_fallback_replays_an_unconfirmed_recovery_frame_after_a_shown_picture(){
        if !ffmpeg_available(){return}
        let _lock=crate::viewer::secure_input::ENV_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let old=std::env::var_os("UU_VAAPI_DEVICE");
        std::env::set_var("UU_VAAPI_DEVICE","/nonexistent/uu-viewer-test-vaapi");
        let data=include_bytes!("../../tests/fixtures/viewer/red-420.h264");
        let mut cli=Cli::with_codec_mode(Codec::H264,None,2).unwrap();
        let mut first=cli.decode(data).unwrap();first.extend(cli.poll());
        let until=std::time::Instant::now()+std::time::Duration::from_secs(3);
        while first.is_empty()&&std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));first.extend(cli.poll());}
        assert!(!first.is_empty());
        cli.set_decode_mode(1).unwrap();
        let mut frames=cli.decode(data).unwrap();frames.extend(cli.poll());
        let until=std::time::Instant::now()+std::time::Duration::from_secs(5);
        while frames.is_empty()&&std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));frames.extend(cli.poll());if frames.is_empty(){frames.extend(cli.decode(data).unwrap_or_default());}}
        match old {Some(v)=>std::env::set_var("UU_VAAPI_DEVICE",v),None=>std::env::remove_var("UU_VAAPI_DEVICE")}
        assert!(!frames.is_empty(),"software fallback lost the already-shown session's recovery frame");
        assert!(!cli.hardware_active());
    }
    #[cfg(unix)] #[test] fn idle_poll_triggers_software_fallback_after_async_vaapi_exit(){
        if !ffmpeg_available(){return}
        use std::os::unix::fs::PermissionsExt;
        let _lock=crate::viewer::secure_input::ENV_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let old_ffmpeg=std::env::var_os("UU_VIEWER_FFMPEG");
        let real=old_ffmpeg.clone().and_then(|v|v.into_string().ok()).unwrap_or_else(||"ffmpeg".into());
        let dir=std::env::temp_dir().join(format!("uu-viewer-vaapi-exit-{}",std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script=dir.join("ffmpeg");
        std::fs::write(&script,format!(r#"#!/bin/sh
for a in "$@"; do
  if [ "$a" = "-hwaccel" ]; then sleep 0.2; exit 1; fi
done
exec '{}' "$@"
"#,real)).unwrap();
        std::fs::set_permissions(&script,std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("UU_VIEWER_FFMPEG",&script);
        let data=include_bytes!("../../tests/fixtures/viewer/red-420.h264");
        let mut cli=Cli::with_codec_mode(Codec::H264,None,2).unwrap();
        let mut first=cli.decode(data).unwrap();first.extend(cli.poll());
        let until=std::time::Instant::now()+std::time::Duration::from_secs(3);
        while first.is_empty()&&std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));first.extend(cli.poll());}
        assert!(!first.is_empty());
        cli.set_decode_mode(1).unwrap();
        let mut after=cli.decode(data).unwrap();after.extend(cli.poll());
        let until=std::time::Instant::now()+std::time::Duration::from_secs(5);
        while cli.child.try_wait().unwrap().is_none()&&std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));}
        assert!(cli.child.try_wait().unwrap().is_some(),"async VAAPI stub did not exit");
        while after.is_empty()&&std::time::Instant::now()<until {after.extend(cli.poll());std::thread::sleep(std::time::Duration::from_millis(10));}
        match old_ffmpeg {Some(v)=>std::env::set_var("UU_VIEWER_FFMPEG",v),None=>std::env::remove_var("UU_VIEWER_FFMPEG")}
        std::fs::remove_dir_all(dir).ok();
        assert!(!after.is_empty(),"idle poll did not trigger software fallback after async VAAPI exit");
        assert!(!cli.hardware_active());
    }
    #[test] fn fallback_before_any_video_does_not_request_a_recovery_gate(){
        if !ffmpeg_available(){return}
        let _lock=crate::viewer::secure_input::ENV_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let old=std::env::var_os("UU_VAAPI_DEVICE");
        std::env::set_var("UU_VAAPI_DEVICE","/nonexistent/uu-viewer-test-vaapi");
        let mut cli=Cli::with_codec_mode(Codec::H264,None,1).unwrap();
        let until=std::time::Instant::now()+std::time::Duration::from_secs(5);
        while cli.child.try_wait().unwrap().is_none()&&std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));}
        assert!(cli.child.try_wait().unwrap().is_some());
        for _ in 0..50 {let _=cli.poll();if !cli.hardware_active(){break}std::thread::sleep(std::time::Duration::from_millis(10));}
        let asked=cli.take_recovery_request();
        match old {Some(v)=>std::env::set_var("UU_VAAPI_DEVICE",v),None=>std::env::remove_var("UU_VAAPI_DEVICE")}
        assert!(!cli.hardware_active(),"VAAPI fallback did not rebuild software");
        assert!(!asked,"a fallback with no pending input must not arm the key gate");
        let data=include_bytes!("../../tests/fixtures/viewer/red-420.h264");
        let mut frames=cli.decode(data).unwrap();frames.extend(cli.poll());
        let frame_until=std::time::Instant::now()+std::time::Duration::from_secs(3);
        while frames.is_empty()&&std::time::Instant::now()<frame_until {std::thread::sleep(std::time::Duration::from_millis(10));frames.extend(cli.poll());}
        assert!(!frames.is_empty(),"fallback before any video lost the initial parameter sets");
    }
    #[test] fn parameter_only_pending_does_not_request_a_recovery_gate(){
        if !ffmpeg_available(){return}
        let _lock=crate::viewer::secure_input::ENV_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let old=std::env::var_os("UU_VAAPI_DEVICE");
        std::env::set_var("UU_VAAPI_DEVICE","/nonexistent/uu-viewer-test-vaapi");
        let data=include_bytes!("../../tests/fixtures/viewer/red-420.h264");
        let sets=collect_parameter_sets(Codec::H264,data);
        let sps=sets.iter().find(|p|p.len()>4&&p[4]&0x1f==7).unwrap().clone();
        assert!(!contains_slice(Codec::H264,&sps));
        let mut cli=Cli::with_codec_mode(Codec::H264,None,1).unwrap();
        let _=cli.decode(&sps);
        let until=std::time::Instant::now()+std::time::Duration::from_secs(5);
        while cli.hardware_active()&&std::time::Instant::now()<until {let _=cli.poll();std::thread::sleep(std::time::Duration::from_millis(10));}
        let asked=cli.take_recovery_request();
        match old {Some(v)=>std::env::set_var("UU_VAAPI_DEVICE",v),None=>std::env::remove_var("UU_VAAPI_DEVICE")}
        assert!(!cli.hardware_active(),"VAAPI fallback did not rebuild software");
        assert!(!asked,"a parameter-only pending input must not arm the key gate");
        let mut frames=cli.decode(data).unwrap();frames.extend(cli.poll());
        let frame_until=std::time::Instant::now()+std::time::Duration::from_secs(3);
        while frames.is_empty()&&std::time::Instant::now()<frame_until {std::thread::sleep(std::time::Duration::from_millis(10));frames.extend(cli.poll());}
        assert!(!frames.is_empty(),"parameter-only fallback lost the initial parameter sets");
    }
    #[test] fn decode_mode_switch_replays_cached_parameter_sets(){
        if !ffmpeg_available(){return}
        let data=include_bytes!("../../tests/fixtures/viewer/red-420.h264");
        let mut cli=Cli::with_codec_mode(Codec::H264,None,2).unwrap();
        let mut frames=cli.decode(data).unwrap();frames.extend(cli.poll());
        let until=std::time::Instant::now()+std::time::Duration::from_secs(3);
        while frames.is_empty()&&std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));frames.extend(cli.poll());}
        assert!(!frames.is_empty());
        assert!(!cli.cached_parameters.is_empty());
        let mut stripped=data.to_vec();
        for p in collect_parameter_sets(Codec::H264,data) {while let Some(i)=stripped.windows(p.len()).position(|w|w==p) {stripped.drain(i..i+p.len());}}
        assert!(collect_parameter_sets(Codec::H264,&stripped).is_empty());
        cli.rebuild_with_mode(2).unwrap();
        assert!(cli.replay_parameters);
        let mut after=cli.decode(&stripped).unwrap();after.extend(cli.poll());
        let until=std::time::Instant::now()+std::time::Duration::from_secs(3);
        while after.is_empty()&&std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));after.extend(cli.poll());}
        assert!(!after.is_empty(),"rebuilt decoder did not get its parameter sets replayed");
    }
    #[test] fn parameter_cache_tracks_latest_version_across_resolution_round_trip(){
        if !ffmpeg_available(){return}
        for (codec,small,large) in [
            (Codec::H264,&include_bytes!("../../tests/fixtures/viewer/resize-small.h264")[..],&include_bytes!("../../tests/fixtures/viewer/resize-large.h264")[..]),
            (Codec::H265,&include_bytes!("../../tests/fixtures/viewer/resize-small.hevc")[..],&include_bytes!("../../tests/fixtures/viewer/resize-large.hevc")[..]),
        ] {
            let mut cli=Cli::with_codec_mode(codec,None,2).unwrap();
            let small_sets=collect_parameter_sets(codec,small);
            let large_sets=collect_parameter_sets(codec,large);
            cli.remember_parameter_sets(small);assert_eq!(cli.cached_parameters,small_sets);
            cli.remember_parameter_sets(large);assert_eq!(cli.cached_parameters,large_sets);
            cli.remember_parameter_sets(small);assert_eq!(cli.cached_parameters,small_sets);
            let mut stripped=small.to_vec();
            for p in &small_sets {while let Some(i)=stripped.windows(p.len()).position(|w|w==p) {stripped.drain(i..i+p.len());}}
            assert!(collect_parameter_sets(codec,&stripped).is_empty());
            cli.rebuild_with_mode(2).unwrap();assert!(cli.replay_parameters);
            let mut frames=cli.decode(&stripped).unwrap();frames.extend(cli.poll());
            let until=std::time::Instant::now()+std::time::Duration::from_secs(3);
            while frames.is_empty()&&std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));frames.extend(cli.poll());}
            assert!(!frames.is_empty(),"{codec:?}: round-trip parameter sets did not decode");
        }
    }
    #[test] fn updated_sps_replays_before_cached_pps(){
        if !ffmpeg_available(){return}
        for (codec,small,large) in [
            (Codec::H264,&include_bytes!("../../tests/fixtures/viewer/resize-small.h264")[..],&include_bytes!("../../tests/fixtures/viewer/resize-large.h264")[..]),
            (Codec::H265,&include_bytes!("../../tests/fixtures/viewer/resize-small.hevc")[..],&include_bytes!("../../tests/fixtures/viewer/resize-large.hevc")[..]),
        ] {
            let small_sets=collect_parameter_sets(codec,small);
            let large_sets=collect_parameter_sets(codec,large);
            let changed:Vec<Vec<u8>>=large_sets.iter().filter(|p|!small_sets.contains(p)).cloned().collect();
            assert_eq!(changed.len(),1,"resize fixture should change only its SPS");
            let mut cli=Cli::with_codec_mode(codec,None,2).unwrap();
            cli.remember_parameter_sets(small);
            for p in &changed {cli.remember_parameter_sets(p);}
            let stored:Vec<u8>=cli.cached_parameters.iter().map(|p|parameter_set_order(codec,p)).collect();
            assert!(!stored.windows(2).all(|w|w[0]<=w[1]),"fixture should leave the cache out of dependency order");
            let mut stripped=large.to_vec();
            for p in &large_sets {while let Some(i)=stripped.windows(p.len()).position(|w|w==p) {stripped.drain(i..i+p.len());}}
            assert!(collect_parameter_sets(codec,&stripped).is_empty());
            cli.rebuild_with_mode(2).unwrap();assert!(cli.replay_parameters);
            let mut frames=cli.decode(&stripped).unwrap();frames.extend(cli.poll());
            let until=std::time::Instant::now()+std::time::Duration::from_secs(3);
            while frames.is_empty()&&std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));frames.extend(cli.poll());}
            assert!(!frames.is_empty(),"{codec:?}: only-SPS update replay order broke decoding");
        }
    }
    #[test] fn ffmpeg_decodes_h264_and_hevc_420_and_444_to_rgb24(){
        if !ffmpeg_available(){return}
        // Native size and the fixed UU_VIEWER_SIZE canvas.
        for fixed in [None,Some((32,32))] {
        let mut cli=Cli::with_codec(Codec::H265,fixed).unwrap();
        for (codec,data) in [
            (Codec::H264,&include_bytes!("../../tests/fixtures/viewer/red-420.h264")[..]),
            (Codec::H265,&include_bytes!("../../tests/fixtures/viewer/red-420.hevc")[..]),
            (Codec::H264,&include_bytes!("../../tests/fixtures/viewer/red-444.h264")[..]),
            (Codec::H265,&include_bytes!("../../tests/fixtures/viewer/red-444.hevc")[..]),
        ] {
            cli.set_codec(codec).unwrap();
            // Exercise the same streaming process and RGB conversion as SDL, then drain at EOF.
            let mut frames=cli.decode(data).unwrap();drop(cli.input.take());
            loop {match cli.frames.recv_timeout(std::time::Duration::from_secs(5)) {
                Ok(frame)=>frames.push(frame),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected)=>break,
                Err(e)=>panic!("{codec:?} decoder did not finish: {e}"),
            }}
            let status=cli.child.wait().unwrap();
            assert!(status.success(),"{codec:?}: ffmpeg exited with {status}");
            assert!(!frames.is_empty(),"{codec:?}: no RGB frames");
            for frame in frames {
                assert_eq!(frame.rgb.len(),32*32*3);
                assert_eq!((frame.width,frame.height),(32,32));
                assert!(frame.rgb.chunks_exact(3).all(|p|p[0]>220 && p[1]<30 && p[2]<30),"{codec:?}: RGB conversion");
            }
        }
        }
    }
    #[test] fn resolution_changes_keep_decoding_without_restarting_or_repeating_headers(){
        if !ffmpeg_available(){return}
        fn units(data:&[u8],codec:Codec)->Vec<&[u8]> {
            let mut starts=Vec::new();let mut i=0;
            while i+4<data.len() {
                let prefix=if data[i..].starts_with(&[0,0,0,1]){4}else if data[i..].starts_with(&[0,0,1]){3}else{i+=1;continue};
                let kind=match codec {Codec::H264=>data[i+prefix]&31,Codec::H265=>(data[i+prefix]>>1)&63};
                if kind==if codec==Codec::H264{9}else{35}{starts.push(i);}
                i+=prefix+1;
            }
            assert_eq!(starts.first(),Some(&0));starts.push(data.len());
            starts.windows(2).map(|s|&data[s[0]..s[1]]).collect()
        }
        for (codec,small,large) in [
            (Codec::H264,&include_bytes!("../../tests/fixtures/viewer/resize-small.h264")[..],&include_bytes!("../../tests/fixtures/viewer/resize-large.h264")[..]),
            (Codec::H265,&include_bytes!("../../tests/fixtures/viewer/resize-small.hevc")[..],&include_bytes!("../../tests/fixtures/viewer/resize-large.hevc")[..]),
        ] {
          for fixed in [None,Some((80,64))] {
            let mut cli=Cli::with_codec(codec,fixed).unwrap();let pid=cli.child.id();
            let warmup:&[u8]=match codec {Codec::H264=>include_bytes!("../../tests/fixtures/viewer/red-420.h264"),Codec::H265=>include_bytes!("../../tests/fixtures/viewer/red-420.hevc")};
            cli.decode(warmup).unwrap();
            for (data,size,blue) in [(small,(32,32),false),(large,(64,48),true),(small,(32,32),false)] {
                let mut matched=0;
                let inspect=|frames:Vec<Frame>| {
                    let mut count=0;
                    for frame in frames {
                        if (frame.width,frame.height)!=fixed.unwrap_or(size) || frame.content!=fixed.map(|_|size) {continue}
                        assert_eq!(frame.rgb.len(),frame.width as usize*frame.height as usize*3);
                        let center=((frame.height/2*frame.width+frame.width/2)*3) as usize;let p=&frame.rgb[center..center+3];
                        if (blue&&p[2]>220&&p[0]<30)||(!blue&&p[0]>220&&p[2]<30){count+=1;}
                    }
                    count
                };
                for unit in units(data,codec) {
                    let mut frames=cli.decode(unit).expect("resolution change must retain decoder parameters");
                    std::thread::sleep(std::time::Duration::from_millis(20));frames.extend(cli.poll());
                    matched+=inspect(frames);
                }
                let until=std::time::Instant::now()+std::time::Duration::from_secs(3);
                while matched<2 && std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));matched+=inspect(cli.poll());}
                assert!(matched>=2,"{codec:?} fixed={fixed:?}: no continuing pictures at {size:?}");
                assert_eq!(cli.child.id(),pid,"keep the parameter sets and reference pictures in the same decoder");
                assert!(!cli.missing_startup_parameters());
            }
          }
        }
    }
    #[test] fn dimensions_only_come_from_named_per_frame_metadata(){
        let line="[showinfo@uu_frame @ 0x123] n:   0 pts: 12000 pts_time:0.01 fmt:rgb24 sar:0/1 s:3840x2160 i:P iskey:1 type:I";
        assert_eq!(parse_frame_size(line,"uu_frame"),Some((3840,2160)));
        assert_eq!(parse_frame_size(&line.replace("3840x2160","1920x1080"),"uu_frame"),Some((1920,1080)));
        assert_eq!(parse_frame_size(line,"uu_source"),None);
        for invalid in ["[showinfo@uu_frame @ 0x123] config in time_base: 1/1200000", "  Stream #0:0: Video: h264, 1920x1080", "[showinfo@uu_frame @ 0x123] color_range:pc"] {
            assert_eq!(parse_frame_size(invalid,"uu_frame"),None);
        }
        for invalid in ["0x1080","1920x0","999999x1080","-32x1080","32xfoo"] {
            assert_eq!(parse_frame_size(&line.replace("3840x2160",invalid),"uu_frame"),None);
        }
    }
}
