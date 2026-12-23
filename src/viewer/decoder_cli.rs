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

pub struct Cli { child:Child, input:Option<ChildStdin>, codec:Codec, frames:Receiver<Frame>, fixed:Option<(u32,u32)>, missing_parameters:Arc<AtomicBool>, produced:Arc<AtomicBool>, hardware_active:Arc<AtomicBool>, decode_mode:u8 }

impl Cli {
    /// `UU_VIEWER_SIZE=WxH` scales into a fixed canvas (default: native size); `UU_VIEWER_FFMPEG` the binary.
    pub fn new()->Result<Self,String> {
        let fixed=std::env::var("UU_VIEWER_SIZE").ok()
            .and_then(|v|{let (w,h)=v.split_once('x')?;Some((w.parse().ok()?,h.parse().ok()?))})
            .filter(|&(w,h):&(u32,u32)|(16..=8192).contains(&w)&&(16..=8192).contains(&h)&&w%2==0&&h%2==0);
        Self::with_codec(Codec::H264,fixed)
    }
    fn with_codec(codec:Codec,fixed:Option<(u32,u32)>)->Result<Self,String> { Self::with_codec_mode(codec,fixed,0) }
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
                        log::warn!("Viewer decoder: VAAPI setup failed; FFmpeg fell back to software decoding");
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
        Ok(Self{child,input:Some(input),codec,frames,fixed,missing_parameters,produced,hardware_active,decode_mode})
    }
}
fn is_missing_parameter_error(line:&str)->bool {line.contains("non-existing PPS") || line.contains("SPS unavailable") || line.contains("PPS id out of range")}
fn is_vaapi_setup_error(line:&str)->bool {let line=line.to_ascii_lowercase();line.contains("vaapi")&&(line.contains("failed")||line.contains("error")||line.contains("no va display"))}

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
    fn set_codec(&mut self,codec:Codec)->Result<(),String>{
        if self.codec!=codec {*self=Self::with_codec_mode(codec,self.fixed,self.decode_mode)?;}Ok(())
    }
    fn set_decode_mode(&mut self,mode:u8)->Result<(),String>{
        if self.decode_mode!=mode {let codec=self.codec;let fixed=self.fixed;*self=Self::with_codec_mode(codec,fixed,mode)?;}Ok(())
    }
    fn reset(&mut self) {}
    fn decode(&mut self,au:&[u8])->Result<Vec<Frame>,String> {
        let input=self.input.as_mut().ok_or("ffmpeg input closed")?;
        // The raw-stream parser ends an access unit only when the next one starts; an access unit
        // delimiter right after it releases the picture now instead of one remote frame later.
        let delimiter:&[u8]=match self.codec {Codec::H264=>&[0,0,0,1,0x09,0xf0],Codec::H265=>&[0,0,0,1,0x46,0x01,0x50]};
        input.write_all(au).and_then(|_|input.write_all(delimiter)).and_then(|_|input.flush()).map_err(|_|"ffmpeg decoder exited")?;
        self.take_frames()
    }
    fn poll(&mut self)->Vec<Frame> {self.take_frames().unwrap_or_default()}
}
impl Cli {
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
        let mut cli=Cli::new().unwrap();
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
    #[test] fn h264_hardware_decode_reports_active(){
        if !ffmpeg_available()||!std::path::Path::new(&super::vaapi_device()).exists(){return}
        let mut cli=Cli::with_codec_mode(Codec::H264,None,1).unwrap();
        let _=cli.decode(include_bytes!("../../tests/fixtures/viewer/red-420.h264"));
        let until=std::time::Instant::now()+std::time::Duration::from_secs(3);
        while !cli.hardware_active() && std::time::Instant::now()<until {std::thread::sleep(std::time::Duration::from_millis(10));}
        assert!(cli.hardware_active());
    }
    #[test] fn h265_hardware_attempt_reports_software_fallback(){
        if !ffmpeg_available()||!std::path::Path::new(&super::vaapi_device()).exists(){return}
        let mut cli=Cli::new().unwrap();
        cli.set_decode_mode(1).unwrap();
        cli.set_codec(Codec::H265).unwrap();
        let _=cli.decode(include_bytes!("../../tests/fixtures/viewer/red-420.hevc"));
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(!cli.hardware_active());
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
