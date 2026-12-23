#[cfg(test)]
#[path = "video_wake_tests.rs"]
mod wake_tests;

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::{mpsc, Semaphore, OwnedSemaphorePermit};
use webrtc::media::Sample;
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;
use webrtc::peer_connection::RTCPeerConnection;
use crate::capture_setting::{VideoCodec, VideoSettings};

/// Default frame rate; the viewer's 帧率 setting overrides it per connection.
pub const FPS: u64 = 60;


/// Refresh rate reported to the viewer (display_info / capability / codec negotiation), like the
/// official hosts report the monitor's mode (official Mac capability: 120). `UU_DISPLAY_FPS` overrides;
/// Hyprland from `hyprctl -j monitors`, X11 from the current `xrandr` mode, otherwise 60.
pub fn display_fps() -> u32 {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, u32)>> = std::sync::Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, fps)) = *cache { if at.elapsed() < Duration::from_secs(30) { return fps; } }
    let fps = std::env::var("UU_DISPLAY_FPS").ok().and_then(|v| v.trim().parse::<f64>().ok())
        .or_else(detect_refresh).map_or(FPS as u32, |hz| hz.round().clamp(24.0, 360.0) as u32);
    *cache = Some((std::time::Instant::now(), fps));
    fps
}
fn detect_refresh() -> Option<f64> {
    if cfg!(test) { return None; }
    // Bounded: a display tool must never stall connection setup (e.g. an X server started on demand).
    let run = |program: &str, args: &[&str]| -> Option<String> {
        use std::io::Read;
        let mut child = std::process::Command::new(program).args(args).stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().ok()?;
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        let status = loop {
            if let Some(status) = child.try_wait().ok()? { break status; }
            if std::time::Instant::now() >= deadline { let _ = child.kill(); let _ = child.wait(); return None; }
            std::thread::sleep(Duration::from_millis(10));
        };
        let mut text = String::new();
        child.stdout.take()?.read_to_string(&mut text).ok()?;
        status.success().then_some(text)
    };
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        if let Some(hz) = run("hyprctl", &["-j", "monitors"]).as_deref().and_then(hyprland_refresh) { return Some(hz); }
    }
    if std::env::var_os("DISPLAY").is_some() { return run("xrandr", &["--current"]).as_deref().and_then(xrandr_refresh); }
    None
}
/// The focused monitor (else the first); the portal/Hyprland capture serves one output.
fn hyprland_refresh(json: &str) -> Option<f64> {
    let monitors: Vec<serde_json::Value> = serde_json::from_str(json).ok()?;
    let monitor = monitors.iter().find(|m| m["focused"] == true).or(monitors.first())?;
    monitor["refreshRate"].as_f64().filter(|hz| *hz > 0.0)
}
/// The current mode (`60.00*+`) of the output marked `primary`, else of the first connected output.
fn xrandr_refresh(text: &str) -> Option<f64> {
    let current = |lines: &mut dyn Iterator<Item = &str>| lines.take_while(|l| l.starts_with(' '))
        .flat_map(str::split_whitespace).find(|t| t.contains('*'))
        .and_then(|t| t.trim_end_matches(['*', '+']).parse::<f64>().ok());
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.contains(" connected primary") { return current(&mut lines); }
    }
    let mut lines = text.lines().skip_while(|l| !l.contains(" connected")).skip(1);
    current(&mut lines)
}
/// Keyframe interval. All-intra 60fps measured 30 Mbit/s on the real desktop (saturating the
/// viewer's Wi-Fi: 3-6 fps received). On a static desktop with NVENC CQ18 a 0.5s GOP measured
/// 7.7 Mbit/s and a 2s GOP 1.9 Mbit/s. A broken prediction chain freezes until the next IDR or
/// a PLI. CPU and child-process encoders default to 0.5s for recovery; native hardware
/// encoders retain 2s and can answer PLI/FIR with an IDR.
const GOP_SECONDS_PROCESS: f64 = 0.5;
const GOP_SECONDS_IN_PROCESS: f64 = 2.0;

/// Keyframe interval in frames at the nominal rate. `UU_VIDEO_GOP_SECONDS` overrides the default for both paths.
fn gop_frames(fps: u32, in_process: bool) -> u64 {
    gop_frames_with_override(fps, in_process, std::env::var("UU_VIDEO_GOP_SECONDS").ok().as_deref())
}
fn gop_frames_with_override(fps: u32, in_process: bool, value: Option<&str>) -> u64 {
    let default = if in_process { GOP_SECONDS_IN_PROCESS } else { GOP_SECONDS_PROCESS };
    let seconds = value.and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0 && *v <= 10.0).unwrap_or(default);
    ((f64::from(fps) * seconds).round() as u64).max(1)
}
const MAX_ACCESS_UNIT: usize = 8 * 1024 * 1024;

/// True when the unit carries at least one slice, i.e. an actual picture.
///
/// A unit holding only AUD/SPS/PPS/SEI is a parameter-set prefix emitted by
/// encoders that do not repeat headers (the V4L2 M2M encoders do not); it
/// belongs to the picture that follows it.
fn has_slice_for(bytes: &[u8], codec: VideoCodec) -> bool {
    match codec {
        VideoCodec::H264 => !nal_offsets_for(bytes, 1, codec).is_empty()
                         || !nal_offsets_for(bytes, 5, codec).is_empty(),
        VideoCodec::H265 => {
            let mut found = false;
            let mut i = 0;
            while i + 3 < bytes.len() {
                let prefix = if bytes[i..].starts_with(&[0, 0, 0, 1]) { 4 }
                    else if bytes[i..].starts_with(&[0, 0, 1]) { 3 } else { i += 1; continue };
                if let Some(kind) = hevc_nal_kind(bytes, i + prefix) {
                    if kind < 32 { found = true; break; }
                }
                i += prefix;
            }
            found
        }
    }
}

fn nal_offsets_for(bytes: &[u8], kind: u8, codec: VideoCodec) -> Vec<usize> {
    let mut result = Vec::new();
    let mut i = 0;
    while i + 3 < bytes.len() {
        let prefix = if bytes[i..].starts_with(&[0, 0, 0, 1]) { 4 }
            else if bytes[i..].starts_with(&[0, 0, 1]) { 3 } else { i += 1; continue };
        let header = i + prefix;
        let matches = match codec {
            VideoCodec::H264 => header < bytes.len() && bytes[header] & 31 == kind,
            // HEVC has a two-byte header: forbidden_zero_bit=0, temporal_id_plus1 != 0.
            VideoCodec::H265 => hevc_nal_kind(bytes, header) == Some(kind),
        };
        if matches { result.push(i); }
        i += prefix;
    }
    result
}

/// Validated HEVC NAL unit type from the two-byte header (`None` when it is incomplete or the
/// forbidden bit is set or temporal_id_plus1 is zero).
fn hevc_nal_kind(bytes: &[u8], header: usize) -> Option<u8> {
    (header + 1 < bytes.len() && bytes[header] & 128 == 0 && bytes[header + 1] & 7 != 0)
        .then(|| (bytes[header] >> 1) & 63)
}

/// Access-unit starts for H.265, independent of where the encoder puts its AUDs. VAAPI writes an
/// AUD only at IRAPs, so splitting on AUD alone groups a whole GOP into one "frame" (and that
/// frame then fails the IRAP gate, so nothing is sent). RFC 7798 §3.1 puts the boundary at the
/// first NAL after a VCL NAL that is either non-VCL (AUD/VPS/SPS/PPS/SEI) or starts a picture
/// (first_slice_segment_in_pic_flag), which also keeps multi-slice pictures in one unit.
fn hevc_au_offsets(bytes: &[u8]) -> Vec<usize> {
    let mut result = Vec::new();
    let mut previous_vcl = false;
    let mut first = true;
    let mut i = 0;
    while i + 3 < bytes.len() {
        let prefix = if bytes[i..].starts_with(&[0, 0, 0, 1]) { 4 }
            else if bytes[i..].starts_with(&[0, 0, 1]) { 3 } else { i += 1; continue };
        let header = i + prefix;
        if let Some(kind) = hevc_nal_kind(bytes, header) {
            let vcl = kind < 32;
            let starts_picture = vcl && bytes.get(header + 2).is_some_and(|byte| byte & 0x80 != 0);
            // RFC 7798 / H.265 7.4.2.4.4: only these non-VCL types may open the next access unit.
            // Suffix SEI (40), filler (38) and end of sequence/bitstream (36, 37) stay with the
            // picture they follow.
            let opens_unit = matches!(kind, 32..=35 | 39 | 41..=44 | 48..=55);
            if first || (previous_vcl && (opens_unit || starts_picture)) { result.push(i); }
            // Trailing NALs (suffix SEI, filler, end markers) do not end "after a VCL NAL".
            if vcl || opens_unit { previous_vcl = vcl; }
            first = false;
        }
        i += prefix;
    }
    result
}

fn au_offsets_for(bytes: &[u8], codec: VideoCodec) -> Vec<usize> {
    match codec {
        VideoCodec::H264 => nal_offsets_for(bytes, 9, codec),
        VideoCodec::H265 => hevc_au_offsets(bytes),
    }
}
pub(crate) fn is_independent_frame_for(bytes: &[u8], codec: VideoCodec) -> bool {
    match codec {
        VideoCodec::H264 => !nal_offsets_for(bytes, 5, codec).is_empty() && nal_offsets_for(bytes, 1, codec).is_empty(),
        // BLA/IDR/CRA are IRAP (RFC 7798 §4.1); no leading pictures with our no-B-frame encoder.
        VideoCodec::H265 => {
            let mut has_irap = false;
            let mut has_non_irap_vcl = false;
            let mut i = 0;
            while i + 3 < bytes.len() {
                let prefix = if bytes[i..].starts_with(&[0, 0, 0, 1]) { 4 }
                    else if bytes[i..].starts_with(&[0, 0, 1]) { 3 } else { i += 1; continue };
                let header = i + prefix;
                if let Some(kind) = hevc_nal_kind(bytes, header) {
                    if (16..=21).contains(&kind) {
                        has_irap = true;
                    } else if kind < 16 {
                        has_non_irap_vcl = true;
                    }
                }
                i += prefix;
            }
            has_irap && !has_non_irap_vcl
        }
    }
}
#[cfg(test)]
fn aud_offsets(bytes: &[u8]) -> Vec<usize> { au_offsets_for(bytes, VideoCodec::H264) }
fn is_independent_frame(bytes: &[u8]) -> bool { is_independent_frame_for(bytes, VideoCodec::H264) }

// Stage timings are available on native X11 VAAPI. Others intentionally
// report no sample rather than pretending external encoder timing is known.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameStages {
    pub started_at: Instant,
    pub budget_wait: Duration,
    pub capture: Duration,
    pub encode: Duration,
    pub copied_pixels: u64,
    pub full_pixels: u64,
}

#[derive(Default)]
struct StageWindow {
    count: u64,
    sums_us: [u128; 6],
    max_us: [u128; 6],
    partial: u64,
    full: u64,
    pixels: u128,
    full_pixels: u128,
}
impl StageWindow {
    fn observe(&mut self, stages: FrameStages, completed: Instant, sent_start: Instant, sent_end: Instant) {
        let values = [stages.budget_wait, stages.capture, stages.encode,
            sent_start.saturating_duration_since(completed),
            sent_end.saturating_duration_since(sent_start),
            sent_end.saturating_duration_since(stages.started_at)];
        self.count += 1;
        for (i, duration) in values.into_iter().enumerate() {
            let us=duration.as_micros();
            self.sums_us[i]+=us;
            self.max_us[i]=self.max_us[i].max(us);
        }
        if stages.full_pixels>0 {
            if stages.copied_pixels<stages.full_pixels { self.partial+=1; } else { self.full+=1; }
            self.pixels+=u128::from(stages.copied_pixels);
            self.full_pixels+=u128::from(stages.full_pixels);
        }
    }
    fn report(&self, kind: &str) {
        if self.count==0 { return; }
        let avg=self.sums_us.map(|v| v as f64 / self.count as f64 / 1000.0);
        let max=self.max_us.map(|v|v as f64/1000.0);
        let copied_percent=if self.full_pixels>0 {100.0*self.pixels as f64/self.full_pixels as f64} else {0.0};
        log::info!("Native video stage timing: kind={kind} frames={} avg_ms(budget/capture/encode_vpp/slot/send/total)={avg:.2?} max_ms={max:.2?} partial_blits={} full_blits={} copied_percent={copied_percent:.1}", self.count,self.partial,self.full);
    }
}

#[derive(Debug)]
struct CompleteFrame {
    source_id: usize,
    source_generation: u64,
    codec: VideoCodec,
    sequence: u64,
    completed_at: Instant,
    stages: Option<FrameStages>,
    data: bytes::Bytes,
    is_new: bool,
    _permit: Option<OwnedSemaphorePermit>,
}

impl CompleteFrame {
    fn matches(&self,settings:&VideoSettings)->bool {
        self.codec==settings.codec && self.source_id==settings.source_id && self.source_generation==settings.source_generation
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum Encoder { Cpu, Nvenc, Vaapi }
impl Encoder {
    pub(crate) fn name_for(self, codec: VideoCodec) -> &'static str {
        match (self, codec) {
            (Self::Cpu, VideoCodec::H264) => "libx264", (Self::Cpu, VideoCodec::H265) => "libx265",
            (Self::Nvenc, VideoCodec::H264) => "h264_nvenc", (Self::Nvenc, VideoCodec::H265) => "hevc_nvenc",
            (Self::Vaapi, VideoCodec::H264) => "h264_vaapi", (Self::Vaapi, VideoCodec::H265) => "hevc_vaapi",
        }
    }
}
pub(crate) fn nvidia_present() -> bool {
    std::path::Path::new("/proc/driver/nvidia/version").exists() || std::path::Path::new("/dev/nvidia0").exists()
}
/// 真彩 (4:4:4): NVENC (in-process or FFmpeg) and libx264; h264_vaapi is 4:2:0 only.
/// A GPU without 4:4:4 NVENC falls back to libx264, which keeps 4:4:4.
pub(crate) fn full_chroma_for(encoder: Encoder) -> bool { encoder != Encoder::Vaapi }

/// (-profile:v, -pix_fmt) for NVENC / libx264 / libx265: 4:4:4 (真彩) needs a 4:4:4 profile.
fn chroma_args(settings: &VideoSettings, encoder: Encoder) -> (&'static str, &'static str) {
    if settings.chroma != crate::capture_setting::CHROMA_444 { return (profile_for(settings.codec, false), "yuv420p"); }
    match (settings.codec, encoder) {
        (VideoCodec::H264, Encoder::Nvenc) => ("high444p", "yuv444p"),
        (VideoCodec::H264, _) => ("high444", "yuv444p"),
        (VideoCodec::H265, Encoder::Nvenc) => ("rext", "yuv444p"),
        (VideoCodec::H265, _) => ("main444-8", "yuv444p"),
    }
}
pub(crate) fn vaapi_device() -> String { std::env::var("UU_VAAPI_DEVICE").unwrap_or_else(|_| "/dev/dri/renderD128".into()) }

/// The actual VAAPI probe still verifies that the selected Intel node can encode.
pub(crate) fn intel_vaapi_present() -> bool {
    let Ok(device) = std::fs::canonicalize(vaapi_device()) else { return false };
    let Some(node) = device.file_name().and_then(|name| name.to_str()) else { return false };
    if !node.strip_prefix("renderD").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        return false;
    }
    std::fs::read_to_string(format!("/sys/class/drm/{node}/device/vendor")).is_ok_and(|v| v.trim() == "0x8086")
}

/// NV12 conversion must precede upload; scaling runs on software frames, before hwupload.
fn vaapi_filter(output: Option<(u32, u32)>) -> String {
    let scale = output.map_or(String::new(), |(w,h)| format!("scale={w}:{h}:flags=bilinear,"));
    format!("{scale}format=nv12,hwupload")
}
fn vaapi_options(settings: &VideoSettings, gop: &str) -> Vec<String> {
    let (maxrate, buffer) = rate_args(settings, Encoder::Vaapi);
    // QVBR is not uniformly available on Intel/AMD drivers. VBR + qmin bounds the minimum quantization
    // parameter while retaining the viewer's bitrate cap; unsupported drivers fall back to CPU.
    let mut options: Vec<String> = ["-c:v", Encoder::Vaapi.name_for(settings.codec), "-profile:v", profile_for(settings.codec, true),
        "-g", gop, "-bf", "0", "-rc_mode", "VBR", "-b:v", &settings.max_kbps().map_or("16M".into(), |k| format!("{}k",k*3/4)),
        "-maxrate", &maxrate, "-bufsize", &buffer, "-qmin", &settings.cq().to_string(), "-async_depth", "1"]
        .into_iter().map(str::to_owned).collect();
    // h264_vaapi writes an AUD per picture and the reader splits access units on it. hevc_vaapi
    // does not: with `-aud 1` it writes an AUD only at IRAPs and drops every other picture from
    // the bitstream (a 90-frame clip encoded to 3 IDRs and no P-frames), so HEVC leaves AUD off
    // and hevc_au_offsets() splits pictures by their own boundaries. Parameter sets are still
    // repeated in-band ahead of every IDR.
    if settings.codec == VideoCodec::H264 { options.extend(["-aud".into(), "1".into()]); }
    options
}

fn profile_for(codec: VideoCodec, vaapi: bool) -> &'static str {
    match codec { VideoCodec::H265 => "main", VideoCodec::H264 => if vaapi { "constrained_baseline" } else { "baseline" } }
}
pub(crate) fn x265_params(gop: &str) -> String {
    // Explicit no-B/no-lookahead avoids delayed frames; repeat parameter sets at each IRAP.
    format!("aud=1:repeat-headers=1:scenecut=0:keyint={gop}:min-keyint={gop}:open-gop=0:bframes=0:rc-lookahead=0:frame-threads=1:pools=4")
}
fn cpu_hevc_options(settings: &VideoSettings, gop: &str) -> Vec<String> {
    let (maxrate, buffer) = rate_args(settings, Encoder::Cpu);
    let (profile, pix_fmt) = chroma_args(settings, Encoder::Cpu);
    let mut options = ["-c:v", "libx265", "-preset", "superfast", "-tune", "zerolatency", "-profile:v", profile,
        "-pix_fmt", pix_fmt, "-g", gop, "-bf", "0", "-threads", "4",
        "-maxrate", &maxrate, "-bufsize", &buffer, "-x265-params", &x265_params(gop)]
        .into_iter().map(str::to_owned).collect::<Vec<_>>();
    // Same as libx264: capped CRF starves repeated keyframes, so bitrate presets use ABR.
    match settings.max_kbps() {
        Some(k) => options.extend(["-b:v".into(), format!("{}k", k * 3 / 4)]),
        None => options.extend(["-crf".into(), settings.cq().to_string()]),
    }
    options
}

/// NVENC converts packed RGB on the GPU (BT.601 limited range, tagged bt470bg like the swscale default;
/// compared on the 3090), so 4:2:0 without scaling skips the CPU BGRA→YUV pass (#16: ~2 cores at 4K).
/// When the desktop is composited on the NVIDIA card itself, the packed-RGB path is slower than CPU
/// conversion (#16: RTX 5070 at 4K, 82.6 vs 98 fps), so it stays off unless `UU_NVENC_RGB=1`.
/// `input` is the source pixel format; `UU_NVENC_RGB=0` always restores CPU conversion.
fn nvenc_rgb_input(settings: &VideoSettings, encoder: Encoder, input: &'static str) -> Option<&'static str> {
    let wanted = match std::env::var("UU_NVENC_RGB").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => !nvidia_drives_display(std::path::Path::new("/sys/class/drm")),
    };
    (encoder == Encoder::Nvenc && settings.chroma != crate::capture_setting::CHROMA_444 && settings.output.is_none() && wanted)
        .then_some(input)
}

/// A connected DRM connector (`cardN-HDMI-A-1/status`) on a card bound to the nvidia driver.
/// Only visible with nvidia-drm modeset, which Wayland compositors require.
fn nvidia_drives_display(drm: &std::path::Path) -> bool {
    std::fs::read_dir(drm).into_iter().flatten().flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((card, _)) = name.split_once('-') else { return false; };
        card.starts_with("card")
            && std::fs::read_to_string(entry.path().join("status")).is_ok_and(|s| s.trim() == "connected")
            && std::fs::read_link(drm.join(card).join("device/driver")).is_ok_and(|p| p.file_name().is_some_and(|n| n == "nvidia"))
    })
}

fn encoder_options(settings: &VideoSettings, encoder: Encoder, gop: &str, rgb: Option<&'static str>) -> Vec<String> {
    let (maxrate, bufsize) = rate_args(settings, encoder);
    let cq = settings.cq().to_string();
    let target = settings.max_kbps().map_or("16M".to_string(), |k| format!("{}k", k * 3 / 4));
    if encoder == Encoder::Vaapi { return vaapi_options(settings, gop); }
    let (profile, pix_fmt) = chroma_args(settings, encoder);
    if encoder == Encoder::Nvenc {
        return ["-c:v", encoder.name_for(settings.codec), "-preset", "p4", "-tune", "ull",
            "-profile:v", profile, "-pix_fmt", rgb.unwrap_or(pix_fmt), "-g", gop, "-bf", "0",
            "-rc", "vbr", "-cq", &cq, "-b:v", &target, "-maxrate", &maxrate, "-bufsize", &bufsize,
            "-rc-lookahead", "0", "-zerolatency", "1", "-delay", "0", "-aud", "1"]
            .into_iter().map(str::to_owned).collect();
    }
    if settings.codec == VideoCodec::H265 { return cpu_hevc_options(settings, gop); }
    let params = format!("aud=1:repeat-headers=1:scenecut=0:keyint={gop}:min-keyint={gop}");
    let mut options = vec!["-c:v", "libx264", "-preset", "superfast", "-tune", "zerolatency",
        "-profile:v", profile, "-pix_fmt", pix_fmt, "-g", gop, "-threads", "4",
        "-maxrate", &maxrate, "-bufsize", &bufsize, "-x264-params", &params];
    // Capped CRF starves repeated 4K keyframes; use ABR for the effective cap, including Auto.
    if settings.max_kbps().is_some() { options.extend(["-b:v", &target]); }
    else { options.extend(["-crf", &cq]); }
    options.into_iter().map(str::to_owned).collect()
}

/// Filter chain for a capture of `source` size (None when the input size is not known yet, e.g.
/// the fixed-input probe). H.264/HEVC 4:2:0 encoders — and NVENC's surface allocation — require
/// even frame dimensions, but the captured size is not always even: the portal backend reports the
/// compositor's logical desktop size, so two stacked monitors at 150% scale capture 2560x2507 and
/// every encoder failed to open ("height not divisible by 2 (2560x2507)" from libx264,
/// "InitializeEncoder failed: out of memory (10)" from h264_nvenc), leaving the viewer stuck on the
/// 正在传输画面 spinner. When the native capture size is odd, pad the odd row/column; the host
/// display mode and every reported capture setting stay untouched.
fn scale_options(settings: &VideoSettings, encoder: Encoder, source: Option<(u32,u32)>) -> Vec<String> {
    const EVEN_PAD: &str = "pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0:black";
    let odd_capture = settings.output.is_none() && source.is_some_and(|(w,h)| w % 2 != 0 || h % 2 != 0);
    if encoder == Encoder::Vaapi {
        let filtered = if odd_capture { format!("{EVEN_PAD},{}", vaapi_filter(None)) } else { vaapi_filter(settings.output) };
        return vec!["-vf".into(), filtered];
    }
    if odd_capture { return vec!["-vf".into(), EVEN_PAD.into()]; }
    settings.output.map_or_else(Vec::new, |(w,h)| vec!["-vf".into(), format!("scale={w}:{h}:flags=bilinear")])
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct FfmpegSpec {
    program: PathBuf,
    ld_library_path: Option<OsString>,
    path: Option<OsString>,
}

impl FfmpegSpec {
    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        if let Some(path) = &self.ld_library_path { command.env("LD_LIBRARY_PATH", path); }
        if let Some(path) = &self.path { command.env("PATH", path); }
        command
    }
}

fn ffmpeg_spec() -> FfmpegSpec {
    match crate::config::ffmpeg_root() {
        Some(root) => FfmpegSpec {
            program: root.join("bin/ffmpeg"),
            ld_library_path: Some(root.join("lib/x86_64-linux-gnu").into_os_string()),
            path: None,
        },
        None => FfmpegSpec {
            program: PathBuf::from("ffmpeg"),
            ld_library_path: None,
            path: std::env::var_os("PATH"),
        },
    }
}

pub(crate) fn ffmpeg_command() -> Command { ffmpeg_spec().command() }

/// Encoders of interest that the configured FFmpeg lists; `None` when it cannot run (bounded to 5 s).
pub async fn ffmpeg_encoders() -> Option<Vec<&'static str>> {
    let mut ffmpeg = ffmpeg_command();
    ffmpeg.args(["-hide_banner", "-encoders"]).kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(5), ffmpeg.output()).await.ok()?.ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    Some(["libx264", "libx265", "h264_nvenc", "hevc_nvenc", "h264_vaapi", "hevc_vaapi"].into_iter()
        .filter(|name| text.split_whitespace().any(|word| word == *name)).collect())
}

/// Without FFmpeg the desktop stream fails after the viewer connects and it waits on
/// 正在传输画面 with no message of its own. Checked at startup and on each desktop offer:
/// logged, shown in the host window, and sent as a desktop notification (at most every 5 minutes).
/// Installing FFmpeg clears the window line on the next check; no restart is needed.
pub fn check_ffmpeg_usable() {
    if crate::desktop_backend::headless() { return; }
    #[cfg(feature = "inproc-av")]
    if native_engine_eligible(crate::video_select::selection().encoder, NativeDisplayKind::Portal)
        && native_display_kind() == NativeDisplayKind::Portal { return; }
    tokio::spawn(async {
        static LAST_NOTICE: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
        let summary = crate::i18n::s("无法传输远程画面","Cannot stream the remote desktop");
        match ffmpeg_encoders().await {
            None => {
                log::error!("FFmpeg is not runnable: desktop video cannot start and viewers stay on 正在传输画面. Install ffmpeg (Debian/Ubuntu: sudo apt install ffmpeg; Arch: sudo pacman -S ffmpeg; Fedora: ffmpeg from RPM Fusion), or set ffmpeg_root, then check `uuremote-server doctor`");
                let text = crate::i18n::s("未找到可运行的 FFmpeg，客户端会一直停在「正在传输画面」。\n请安装后重新连接：sudo apt install ffmpeg（Arch：sudo pacman -S ffmpeg；Fedora 需先启用 RPM Fusion）","No runnable FFmpeg found; viewers stay on the loading screen.\nInstall it and reconnect: sudo apt install ffmpeg (Arch: sudo pacman -S ffmpeg; Fedora: enable RPM Fusion first)");
                let previous = {
                    let mut last = LAST_NOTICE.lock().unwrap_or_else(|e| e.into_inner());
                    let previous = *last;
                    let due = previous.is_none_or(|at| at.elapsed() >= Duration::from_secs(300));
                    if due { *last = Some(Instant::now()); }
                    due.then_some(previous)
                };
                // The notification is a blocking D-Bus call (bounded to 3 s).
                let told = tokio::task::spawn_blocking(move || crate::assist::show_problem(summary, Some(text), previous.is_some())).await.unwrap_or(false);
                // Only a notice that reached the person starts the 5-minute quiet period.
                if let (Some(previous), false) = (previous, told) {
                    *LAST_NOTICE.lock().unwrap_or_else(|e| e.into_inner()) = previous;
                    log::warn!("Missing FFmpeg: no desktop notification daemon and no host window to show it");
                }
            }
            Some(found) => {
                if !found.contains(&"libx264") { log::warn!("FFmpeg has no libx264: CPU encoding and the fallback after a hardware encoder failure are unavailable. Install a full ffmpeg build"); }
                tokio::task::spawn_blocking(move || crate::assist::show_problem(summary, None, false));
            }
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FfmpegTimingMode { Modern, Legacy }

fn help_has_option(help: &str, option: &str) -> bool {
    help.lines().filter_map(|line| line.split_whitespace().next()).any(|token| {
        token == option || token.starts_with(&format!("{option}:") ) || token.starts_with(&format!("{option}["))
    })
}

fn timing_mode_from_help(help: &str) -> FfmpegTimingMode {
    if help_has_option(help, "-fps_mode") && help_has_option(help, "-enc_time_base") {
        FfmpegTimingMode::Modern
    } else {
        FfmpegTimingMode::Legacy
    }
}

fn timing_args(mode: FfmpegTimingMode, fps: u32) -> Vec<String> {
    match mode {
        FfmpegTimingMode::Modern => vec!["-fps_mode".into(), "vfr".into(), "-enc_time_base".into(), format!("1/{fps}")],
        FfmpegTimingMode::Legacy => vec!["-vsync".into(), "0".into()],
    }
}

/// Legacy is chosen only from a completed help dump that visibly lacks the
/// modern options. A failed probe (spawn error, non-zero exit, timeout, or no
/// parseable help text) must keep the modern args: `-vsync` is deprecated
/// since FFmpeg 5.1 and may not be accepted by newer builds, so falling back
/// to it on a failed probe would kill the encoder there — worse than guessing.
fn timing_mode_from_probe(success: bool, stdout: &[u8], stderr: &[u8]) -> FfmpegTimingMode {
    let mut help = Vec::with_capacity(stdout.len() + stderr.len());
    help.extend_from_slice(stdout);
    help.extend_from_slice(stderr);
    if !success || help.is_empty() { return FfmpegTimingMode::Modern; }
    timing_mode_from_help(&String::from_utf8_lossy(&help))
}

async fn probe_timing_mode(spec: &FfmpegSpec) -> FfmpegTimingMode {
    let mut command = spec.command();
    command.args(["-hide_banner", "-nostdin", "-h", "full"])
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    match tokio::time::timeout(Duration::from_secs(3), command.output()).await {
        Ok(Ok(output)) => timing_mode_from_probe(output.status.success(), &output.stdout, &output.stderr),
        _ => timing_mode_from_probe(false, &[], &[]),
    }
}

fn timing_cache() -> &'static Mutex<HashMap<FfmpegSpec, Arc<tokio::sync::OnceCell<FfmpegTimingMode>>>> {
    static CACHE: OnceLock<Mutex<HashMap<FfmpegSpec, Arc<tokio::sync::OnceCell<FfmpegTimingMode>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn timing_cell(
    cache: &Mutex<HashMap<FfmpegSpec, Arc<tokio::sync::OnceCell<FfmpegTimingMode>>>>,
    spec: &FfmpegSpec,
) -> Arc<tokio::sync::OnceCell<FfmpegTimingMode>> {
    let mut cache = cache.lock().expect("FFmpeg timing cache poisoned");
    cache.entry(spec.clone()).or_insert_with(|| Arc::new(tokio::sync::OnceCell::const_new())).clone()
}

async fn ffmpeg_timing_mode(spec: &FfmpegSpec) -> FfmpegTimingMode {
    let cell = timing_cell(timing_cache(), spec);
    *cell.get_or_init(|| probe_timing_mode(spec)).await
}

type HevcCache = Mutex<HashMap<(FfmpegSpec, Encoder, bool), Arc<tokio::sync::OnceCell<bool>>>>;

fn hevc_cache() -> &'static HevcCache {
    static CACHE: OnceLock<HevcCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn hevc_cell(cache: &HevcCache, spec: &FfmpegSpec, encoder: Encoder, cpu_fallback: bool) -> Arc<tokio::sync::OnceCell<bool>> {
    let mut cache = cache.lock().expect("HEVC probe cache poisoned");
    cache.entry((spec.clone(), encoder, cpu_fallback)).or_insert_with(|| Arc::new(tokio::sync::OnceCell::const_new())).clone()
}

/// A compiled-in encoder name does not prove that its driver can initialize.
/// Probe one synthetic 4:2:0 frame per resolved encoder and FFmpeg spec. The caller
/// passes the session's encoder so capability matches that snapshot. set-encoder
/// changes the snapshot for the next session, so a process-wide bool would keep advertising
/// the first session's result.
const AUTO_PROBE_BUDGET: Duration = Duration::from_secs(3);

/// One synthetic H.264 IDR. Failure reasons stay enum values: stderr and device paths are not logged.
pub(crate) async fn probe_encoder_idr(encoder: Encoder) -> crate::video_select::ProbeOutcome {
    use crate::video_select::{ProbeFail, ProbeOutcome};
    let settings = VideoSettings { codec: VideoCodec::H264, ..Default::default() };
    let mut command = ffmpeg_command();
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if encoder == Encoder::Vaapi { command.args(["-vaapi_device", &vaapi_device()]); }
    command.args(["-f", "lavfi", "-i", "color=c=black:s=256x256:r=1", "-frames:v", "1", "-an"]);
    if encoder == Encoder::Vaapi { command.args(["-vf", &vaapi_filter(None)]); }
    command.args(encoder_options(&settings, encoder, "30", None));
    command.args(["-f", "h264", "pipe:1"]).kill_on_drop(true).stderr(std::process::Stdio::null());
    let process = match tokio::time::timeout(AUTO_PROBE_BUDGET, command.output()).await {
        Ok(Ok(output)) if output.status.success() && is_independent_frame_for(&output.stdout, VideoCodec::H264) => ProbeOutcome::Ok,
        Ok(Ok(output)) if output.status.success() => ProbeOutcome::Fail(ProbeFail::NoIdr),
        Ok(Ok(_)) => ProbeOutcome::Fail(ProbeFail::Exit),
        Ok(Err(_)) => ProbeOutcome::Fail(ProbeFail::Spawn),
        Err(_) => ProbeOutcome::Fail(ProbeFail::Timeout),
    };
    // The native engine opens against a real X display, so a synthetic lavfi frame cannot
    // exercise it. When this build would try that engine first, a process-only failure must
    // not drop NVENC (NativeUnprobed → legacy auto for it). Intel VAAPI auto
    // requires a successful process probe so failures remain eligible for retry.
    crate::video_select::outcome_for_candidate(process, encoder == Encoder::Nvenc && native_engine_would_run(encoder))
}

/// True when `read_encoder_with` would open the in-process engine for this candidate
/// on the selected backend (X11 hardware encoders, or Portal VAAPI).
fn native_engine_would_run(encoder: Encoder) -> bool {
    native_engine_eligible(encoder, native_display_kind())
}

fn native_display_kind() -> NativeDisplayKind {
    if crate::desktop_backend::headless() { return NativeDisplayKind::None; }
    match crate::desktop_backend::detect() {
        Ok(crate::desktop_backend::DesktopBackend::Wayland) => NativeDisplayKind::Wayland,
        Ok(crate::desktop_backend::DesktopBackend::Kms) => NativeDisplayKind::Kms,
        Ok(crate::desktop_backend::DesktopBackend::Portal) => NativeDisplayKind::Portal,
        _ => NativeDisplayKind::X11,
    }
}

fn auto_probe_flight() -> &'static tokio::sync::Mutex<()> {
    static FLIGHT: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    FLIGHT.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Start the auto probe when auto is selected and the cache is empty or stale
/// (TTL, or GPU availability changed since the report). Returns immediately.
/// One probe runs at a time; an in-flight probe is left alone.
/// Explicit encoder (setting or `UU_VIDEO_ENCODER`) does not spawn a probe.
pub fn warm_auto_probe() {
    if !crate::video_select::should_warm_auto_probe(crate::video_select::selection().encoder_source) { return; }
    if !crate::video_select::probe_needs_run(std::time::Instant::now(), nvidia_present(), intel_vaapi_present()) { return; }
    tokio::spawn(async { let _ = run_auto_probe().await; });
}

/// Diagnostics that encode must see the same auto choice as a warmed-up host.
/// An explicit encoder (setting or env) skips the probe.
pub async fn ensure_auto_probed() {
    if crate::video_select::selection().encoder_source == crate::video_select::Source::Auto {
        let _ = run_auto_probe().await;
    }
}

/// Run the probe to completion (doctor, or the background warm-up).
/// A success or a CPU-only skip stays cached. A hardware failure expires after
/// `PROBE_FAILURE_TTL`; the next `warm_auto_probe` starts one background retry.
pub async fn run_auto_probe() -> crate::video_select::ProbeReport {
    let now = std::time::Instant::now();
    let nvidia = nvidia_present();
    let intel_vaapi = intel_vaapi_present();
    if let Some(cached) = crate::video_select::cached_probe() {
        if !crate::video_select::probe_stale(&cached, now, nvidia, intel_vaapi) { return cached; }
    }
    let _flight = auto_probe_flight().lock().await;
    let now = std::time::Instant::now();
    let nvidia = nvidia_present();
    let intel_vaapi = intel_vaapi_present();
    if let Some(cached) = crate::video_select::cached_probe() {
        if !crate::video_select::probe_stale(&cached, now, nvidia, intel_vaapi) { return cached; }
    }
    let reason = crate::video_select::reprobe_reason(crate::video_select::cached_probe().as_ref(), nvidia, intel_vaapi);
    let order = crate::video_select::auto_order(nvidia, intel_vaapi);
    // One candidate (CPU, no NVIDIA) has nothing to choose; skip the synthetic IDR.
    let mut outcomes = Vec::with_capacity(order.len());
    if order.len() == 1 {
        outcomes.push(crate::video_select::ProbeOutcome::NotProbed);
    } else {
        for encoder in &order { outcomes.push(probe_encoder_idr(*encoder).await); }
    }
    let probed = crate::video_select::choose_from_probe(&order, &outcomes);
    let chosen = crate::video_select::chosen_after_native(nvidia, &order, &outcomes, probed);
    let report = crate::video_select::ProbeReport::fresh(order, outcomes, chosen, now, nvidia);
    let parts: Vec<String> = report.order.iter().zip(report.outcomes.iter()).map(|(e, o)| format!("{}={}", format!("{e:?}").to_ascii_lowercase(), o.label())).collect();
    if let Some(reason) = reason {
        log::info!("Encoder probe: {reason} {}", parts.join(" "));
    } else {
        log::info!("Encoder probe: {}", parts.join(" "));
    }
    crate::video_select::store_probe(report.clone());
    report
}

fn hevc_cpu_fallback(selection: crate::video_select::Selection) -> bool {
    // Some Intel drivers only support H.264. Do not prefer CPU HEVC over VAAPI H.264.
    selection.encoder != Encoder::Vaapi || selection.codec_pref == crate::video_select::CodecPref::H265
}

pub async fn hevc_available(selection: crate::video_select::Selection) -> bool {
    let spec = ffmpeg_spec();
    let cpu_fallback = hevc_cpu_fallback(selection);
    let cell = hevc_cell(hevc_cache(), &spec, selection.encoder, cpu_fallback);
    *cell.get_or_init(|| probe_hevc(spec, selection.encoder, cpu_fallback)).await
}

async fn probe_hevc(spec: FfmpegSpec, requested: Encoder, cpu_fallback: bool) -> bool {
    let mut candidates = vec![requested];
    if cpu_fallback && requested != Encoder::Cpu { candidates.push(Encoder::Cpu); }
    for encoder in candidates {
        let settings = VideoSettings { codec: VideoCodec::H265, ..Default::default() };
        let mut command = spec.command();
        command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if encoder == Encoder::Vaapi { command.args(["-vaapi_device", &vaapi_device()]); }
        command.args(["-f", "lavfi", "-i", "color=black:size=256x256:rate=1", "-frames:v", "1", "-an"]);
        if encoder == Encoder::Vaapi { command.args(["-vf", &vaapi_filter(None)]); }
        command.args(encoder_options(&settings, encoder, "30", None));
        command.args(["-f", "hevc", "pipe:1"]).kill_on_drop(true).stderr(std::process::Stdio::null());
        if let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(5), command.output()).await {
            if output.status.success() && is_independent_frame_for(&output.stdout, VideoCodec::H265) {
                log::info!("HEVC encoder probe: {} ok", encoder.name_for(VideoCodec::H265));
                return true;
            }
        }
    }
    log::info!("HEVC encoder probe: unavailable");
    false
}

/// Frames travel through a short queue so P-frames are never silently replaced.
/// After an overflow, dependent frames are skipped until the next IDR, so the
/// viewer never receives a broken prediction chain and no backlog can build up.
struct DependencyGate {needs_idr:bool}
impl Default for DependencyGate {fn default()->Self{Self{needs_idr:true}}}
impl DependencyGate{
    fn submit(&mut self,tx:&mpsc::Sender<Arc<CompleteFrame>>,frame:Arc<CompleteFrame>){
        if self.needs_idr&&!is_independent_frame_for(&frame.data, frame.codec){return;}
        match tx.try_send(frame){
            Ok(())=>self.needs_idr=false,
            Err(mpsc::error::TrySendError::Full(_))=>self.needs_idr=true,
            Err(mpsc::error::TrySendError::Closed(_))=>{},
        }
    }
}

/// A rate-only change must not cross capture, codec or format boundaries.
fn rate_only_change(before: VideoSettings, after: VideoSettings) -> bool {
    before.source_id == after.source_id && before.source_generation == after.source_generation
        && before.codec == after.codec && before.chroma == after.chroma && before.output == after.output
}

/// Each reader has its own mailbox. A failed native reader deactivates it before
/// FFmpeg fallback, and the fallback starts with the newest accepted settings.
pub(crate) struct HotRateControl(std::sync::Mutex<HotRateState>,Option<std::sync::Weak<crate::video_track::VideoTrack>>);
struct HotRateState {
    active: bool,
    latest: VideoSettings,
    target: VideoSettings,
    pending: Option<VideoSettings>,
}
impl HotRateControl {
    fn new(settings: VideoSettings) -> Self {
        Self(std::sync::Mutex::new(HotRateState {active:false, latest:settings, target:settings, pending:None}),None)
    }
    fn with_track(settings:VideoSettings,track:&Arc<crate::video_track::VideoTrack>)->Self {
        let mut control=Self::new(settings);
        control.1=Some(Arc::downgrade(track));control
    }
    pub(crate) fn interaction_fps(&self, nominal:u32, at:Instant)->u32 {
        let state=self.0.lock().unwrap_or_else(|e|e.into_inner());
        let settings=state.latest;
        if !state.active || !(30..60).contains(&nominal)
            || settings.effective_fps()!=nominal
            || settings.net_fps.is_some_and(|fps|fps<settings.fps)
            || settings.net_kbps.is_some_and(|cap|cap<settings.ceiling_kbps())
            || settings.max_kbps().unwrap_or(0)<2000 {
            return nominal;
        }
        drop(state);
        if self.1.as_ref().and_then(|track|track.upgrade()).is_some_and(|track|track.interactive_fast(at)) {60}
        else {nominal}
    }
    pub(crate) fn activate(&self) { self.0.lock().unwrap_or_else(|e|e.into_inner()).active=true; }
    pub(crate) fn deactivate(&self) { self.0.lock().unwrap_or_else(|e|e.into_inner()).active=false; }
    pub(crate) fn take(&self) -> Option<VideoSettings> {
        self.0.lock().unwrap_or_else(|e|e.into_inner()).pending.take()
    }
    fn snapshot(&self) -> VideoSettings { self.0.lock().unwrap_or_else(|e|e.into_inner()).latest }
    fn submit(&self, next:VideoSettings)->bool {
        let mut state=self.0.lock().unwrap_or_else(|e|e.into_inner());
        if !state.active || !rate_only_change(state.latest,next) { return false; }
        let previous=state.target;
        state.latest=next;
        let old=previous.max_kbps().unwrap_or(30_000);
        let new=next.max_kbps().unwrap_or(30_000);
        let fps_same=previous.effective_fps()==next.effective_fps();
        let same_preset=previous.quality==next.quality && previous.custom_bps==next.custom_bps
            && previous.fps==next.fps;
        // Do not discard reductions, manual changes or frame-rate reductions. Coalesce small
        // congestion-recovery increases against the *last requested hardware target* so they accumulate.
        if fps_same && old==new {
            state.target=next;
            return true;
        }
        if same_preset && fps_same && new>old && new-old < (old/20).max(50) { return true; }
        state.target=next;
        state.pending=Some(next);
        true
    }
}

// Aborting the owner task drops Child, whose kill_on_drop kills only this encoder.
struct EncoderTask(Option<tokio::task::JoinHandle<Result<(), String>>>);
impl Drop for EncoderTask {
    fn drop(&mut self) {
        if let Some(task) = &self.0 { task.abort(); }
    }
}
impl EncoderTask {
    fn spawn(future: impl std::future::Future<Output = Result<(), String>> + Send + 'static) -> Self {
        Self(Some(tokio::spawn(future)))
    }

    async fn join(&mut self) -> Result<Result<(), String>, tokio::task::JoinError> {
        // Keep the handle in place if a competing select branch cancels this wait.
        let result = self.0.as_mut().expect("encoder task is missing").await;
        self.0 = None;
        result
    }

    async fn stop(&mut self) {
        // abort() alone can leave the old producer running until its next yield.
        // Finish it before a new IDR can be followed by an old encoder's P-frame.
        if let Some(task) = self.0.take() {
            task.abort();
            let _ = task.await;
        }
    }

    async fn restart(&mut self, future: impl std::future::Future<Output = Result<(), String>> + Send + 'static) {
        self.stop().await;
        *self = Self::spawn(future);
    }
}

#[cfg(feature = "inproc-av")]
struct StopOnDrop(Arc<AtomicBool>);
#[cfg(feature = "inproc-av")]
impl Drop for StopOnDrop { fn drop(&mut self) { self.0.store(true, std::sync::atomic::Ordering::Relaxed); } }

async fn read_encoder(
    size: (u32, u32), display: String, portal:Option<Arc<crate::portal::PortalSession>>,
    latest: mpsc::Sender<Arc<CompleteFrame>>,
    mut settings: VideoSettings, sequence: Arc<std::sync::atomic::AtomicU64>, idr: Arc<AtomicBool>, budget: Arc<Semaphore>,
    selection: crate::video_select::Selection, hot: Option<Arc<HotRateControl>>,
) -> Result<(), String> {
    #[cfg(test)]
    if display == wake_tests::DISPLAY { return wake_tests::encode(latest, settings, sequence, budget).await; }
    // The sequence is shared so a CPU fallback or settings restart continues it (skip statistics stay correct).
    // `selection` is fixed for this desktop connection (taken where the codec is negotiated).
    let encoder = selection.encoder;
    if settings.chroma == crate::capture_setting::CHROMA_444 && !full_chroma_for(encoder) {
        settings.chroma = crate::capture_setting::CHROMA_420;
        log::info!("Chroma 4:4:4 requested; encoder={} source={} encodes 4:2:0", format!("{encoder:?}").to_ascii_lowercase(), crate::video_select::encoder_source_label(selection.encoder_source));
    }
    if encoder == Encoder::Cpu { return read_encoder_cpu(size,display,portal,latest,sequence,settings,idr,budget,selection).await; }
    #[cfg_attr(not(feature = "inproc-av"), allow(unused_mut))]
    let mut result = read_encoder_with(size,display.clone(),portal.clone(),latest.clone(),encoder,true,sequence.clone(),settings,idr.clone(),budget.clone(),selection,hot.clone()).await;
    // A failed native session still leaves the matching FFmpeg hardware pipeline.
    #[cfg(feature = "inproc-av")]
    if let Err(error) = &result {
        let inproc = native_inproc(&display, portal.is_some(), encoder);
        if inproc_fallback_allowed(inproc, latest.is_closed(), x11_resized(&display, portal.is_some(), size))
            && !wayland_output_lost(&display, settings.source_id) {
            log::warn!("In-process {} stream unavailable; switching to the FFmpeg process pipeline: {}",encoder.name_for(settings.codec),error);
            if let Some(control)=&hot { settings=control.snapshot(); }
            if !full_chroma_for(encoder) { settings.chroma=crate::capture_setting::CHROMA_420; }
            result = read_encoder_with(size,display.clone(),portal.clone(),latest.clone(),encoder,false,sequence.clone(),settings,idr.clone(),budget.clone(),selection,None).await;
        }
    }
    match result {
        Ok(())=>Ok(()),
        Err(error) if (settings.codec != VideoCodec::H265 || hevc_cpu_fallback(selection))
            && encoder_fallback_allowed(
            latest.is_closed(),
            x11_resized(&display, portal.is_some(), size).is_some(),
            wayland_output_lost(&display, settings.source_id),
        ) => {
            log::warn!("{} stream unavailable; switching scoped encoder to CPU: {}",encoder.name_for(settings.codec),error);
            read_encoder_cpu(size,display,portal,latest,sequence,settings,idr,budget,selection).await
        },
        Err(error)=>Err(error),
    }
}

/// Encoder::Cpu opens the in-process libx264 engine first on X11; a failed in-process session
/// (no libx264.so, X264_BUILD mismatch) still leaves FFmpeg's libx264 process pipeline.
async fn read_encoder_cpu(
    size: (u32, u32), display: String, portal: Option<Arc<crate::portal::PortalSession>>, latest: mpsc::Sender<Arc<CompleteFrame>>,
    sequence: Arc<std::sync::atomic::AtomicU64>, settings: VideoSettings, idr: Arc<AtomicBool>, budget: Arc<Semaphore>,
    selection: crate::video_select::Selection,
) -> Result<(), String> {
    #[cfg(feature = "inproc-av")]
    {
        let mut result = read_encoder_with(size,display.clone(),portal.clone(),latest.clone(),Encoder::Cpu,true,sequence.clone(),settings,idr.clone(),budget.clone(),selection,None).await;
        if let Err(error) = &result {
            let inproc = cpu_inproc(&display, portal.is_some(), Encoder::Cpu, &settings);
            if inproc_fallback_allowed(inproc, latest.is_closed(), x11_resized(&display, portal.is_some(), size))
                && !wayland_output_lost(&display, settings.source_id) {
                log::warn!("In-process libx264 stream unavailable; switching to the FFmpeg process pipeline: {error}");
                result = read_encoder_with(size,display,portal,latest,Encoder::Cpu,false,sequence,settings,idr,budget,selection,None).await;
            }
        }
        result
    }
    #[cfg(not(feature = "inproc-av"))]
    read_encoder_with(size,display,portal,latest,Encoder::Cpu,true,sequence,settings,idr,budget,selection,None).await
}

/// A resized X11 root fails every encoder alike (x11grab BadMatch on the old size);
/// returns the new size so the stream restarts capture instead of walking the fallback chain.
fn x11_resized(display: &str, portal: bool, size: (u32, u32)) -> Option<(u32, u32)> {
    if portal || display.starts_with("wayland:") || display.starts_with("kms:") { return None; }
    crate::capture::x11_size().filter(|current| *current != size)
}

/// A disconnected or reconfigured live Wayland output fails every encoder alike;
/// skip CPU fallback so `stream_desktop_at` refreshes topology and keeps hardware encoding.
fn wayland_output_lost(display: &str, source_id: usize) -> bool {
    display == "wayland:native" && crate::wayland::live_outputs() && !crate::wayland::output_valid_for(source_id)
}

fn encoder_fallback_allowed(latest_closed: bool, x11_resized: bool, wayland_lost: bool) -> bool {
    !latest_closed && !x11_resized && !wayland_lost
}

/// An in-process session that failed may retry the FFmpeg child only while the viewer still
/// reads this stream and a resized root is not the real reason (that restarts capture instead).
#[cfg(feature = "inproc-av")]
fn inproc_fallback_allowed(inproc: bool, latest_closed: bool, resized: Option<(u32, u32)>) -> bool {
    inproc && !latest_closed && resized.is_none()
}

/// Same predicate `native_inproc` uses for backend/encoder eligibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeDisplayKind { X11, Wayland, Portal, Kms, None }

pub(crate) fn native_engine_eligible(encoder: Encoder, kind: NativeDisplayKind) -> bool {
    #[cfg(feature = "inproc-av")]
    { (kind == NativeDisplayKind::X11 || (encoder == Encoder::Vaapi && (kind == NativeDisplayKind::Portal ||
        (kind == NativeDisplayKind::Wayland && std::env::var("UU_WAYLAND_VAAPI_INPROC").as_deref() == Ok("1")))))
        && crate::inproc_encoder::selected(encoder) }
    #[cfg(not(feature = "inproc-av"))]
    { let _ = (encoder, kind); false }
}

/// NVENC serves X11; VAAPI also accepts frames from the existing Portal session.
#[cfg(feature = "inproc-av")]
fn native_inproc(display: &str, portal: bool, encoder: Encoder) -> bool {
    native_engine_eligible(encoder, display_kind(display, portal))
}

/// Encoder::Cpu goes in-process for plain H.264 on X11: x264 cannot encode HEVC, and 真彩 4:4:4
/// keeps the child process until a high444 CSP is wired in. Deliberately not part of
/// `inproc_encoder::selected()`: the auto probe's native-unprobed semantics must not change.
#[cfg(feature = "inproc-av")]
fn cpu_inproc(display: &str, portal: bool, encoder: Encoder, settings: &VideoSettings) -> bool {
    encoder == Encoder::Cpu
        && settings.codec == VideoCodec::H264
        && settings.chroma != crate::capture_setting::CHROMA_444
        && display_kind(display, portal) == NativeDisplayKind::X11
        && crate::inproc_encoder::damage_enabled()
        && !crate::inproc_encoder::disabled()
}

#[cfg(feature = "inproc-av")]
fn display_kind(display: &str, portal: bool) -> NativeDisplayKind {
    if portal { NativeDisplayKind::Portal }
    else if display.starts_with("wayland:") { NativeDisplayKind::Wayland }
    else if display.starts_with("kms:") { NativeDisplayKind::Kms }
    else { NativeDisplayKind::X11 }
}

/// Capture and encode inside this process; each packet is one access unit.
#[cfg(feature = "inproc-av")]
async fn read_inprocess(
    config: crate::inproc_encoder::Config, latest: mpsc::Sender<Arc<CompleteFrame>>,
    sequence: Arc<std::sync::atomic::AtomicU64>, idr: Arc<AtomicBool>, budget: Arc<Semaphore>, source: (usize, u64), hot: Option<Arc<HotRateControl>>,
) -> Result<(), String> {
    let codec = config.codec;
    let (units_tx, mut units) = mpsc::channel::<crate::inproc_encoder::EncodedUnit>(4);
    let stop = Arc::new(AtomicBool::new(false));
    // If this future is dropped (reader task aborted), the blocking encoder stops at its next packet.
    let _stop_on_drop = StopOnDrop(stop.clone());
    // A restart aborts the previous reader without waiting for its blocking encoder; wait for it here.
    let slot = crate::inproc_encoder::stream_slot(&idr).await;
    let job = tokio::task::spawn_blocking({
        let stop = stop.clone();
        move || { let _slot = slot; crate::inproc_encoder::run_controlled(config, units_tx, stop, idr, budget, hot) }
    });
    let mut gate = DependencyGate::default();
    while let Some(unit) = units.recv().await {
        let sequence = sequence.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let is_new = unit.is_new;
        gate.submit(&latest, Arc::new(CompleteFrame { source_generation: source.1, source_id: source.0, codec, sequence, completed_at: unit.completed_at, stages: unit.stages, data: unit.data.into(), is_new, _permit: Some(unit.permit) }));
        if latest.is_closed() { break; }
    }
    // Dropping the receiver also unblocks the encoder if it is waiting to send.
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    drop(units);
    job.await.map_err(|e| format!("Encoder task: {e}"))?
}

/// VBV buffer in kbit. libx264 and NVENC need room for a whole IDR frame, otherwise large desktops get
/// keyframes quantized into a blur that sharpens over the GOP (#8 libx264, #103 NVENC). Half a second of
/// bitrate still starved repeated 0.5 s-GOP keyframes at 3296x2036/2M; one second did not. The 8000 kbit
/// cap bounds the keyframe burst: 4K hevc_nvenc CQ18 IDRs measured 0.45 MB (desktop) to 0.76 MB (photo).
/// Intel iHD also needs room for a full desktop IDR: its former 125 ms buffer
/// repeatedly blurred text even at 1080p/2M. Leave non-Intel VAAPI defaults unchanged.
fn buffer_kbits(max_kbps: u32, encoder: Encoder) -> u32 {
    let env = match encoder {
        Encoder::Cpu => return max_kbps.clamp(500, 8000),
        Encoder::Vaapi => "UU_VAAPI_BUFFER_MS",
        Encoder::Nvenc => "UU_NVENC_BUFFER_MS",
    };
    let requested = std::env::var(env).ok();
    let default = hardware_default_buffer(max_kbps, encoder, encoder == Encoder::Vaapi && intel_vaapi_present());
    buffer_ms_kbits(max_kbps, requested.as_deref()).unwrap_or(default)
}

fn hardware_default_buffer(max_kbps: u32, encoder: Encoder, intel: bool) -> u32 {
    if encoder == Encoder::Nvenc || (encoder == Encoder::Vaapi && intel) {
        max_kbps.clamp(500, 8000)
    } else {
        (max_kbps / 8).clamp(100, 500)
    }
}

/// Hardware VBV buffer override: `码率上限 × 毫秒 / 1000` for `UU_VAAPI_BUFFER_MS` /
/// `UU_NVENC_BUFFER_MS` in 10-1000 ms. With the old VAAPI 100-500 kbit buffer the encoder quantizes a
/// whole desktop keyframe, which reads as a blur that sharpens over each GOP (#42); a small NVENC value
/// brings back the old low-latency buffer. Unset, out of range or unparsable values keep the default buffer.
fn buffer_ms_kbits(max_kbps: u32, value: Option<&str>) -> Option<u32> {
    let ms = value?.trim().parse::<u32>().ok().filter(|ms| (10..=1000).contains(ms))?;
    Some((max_kbps.saturating_mul(ms) / 1000).max(1))
}

fn buffer_for(settings: &VideoSettings, encoder: Encoder) -> u32 {
    if settings.codec == VideoCodec::H265 && encoder == Encoder::Cpu {
        settings.max_kbps().unwrap_or(30_000) // one second of HEVC bitrate, including high presets
    } else { buffer_kbits(settings.max_kbps().unwrap_or(30_000), encoder) }
}

/// Match the FFmpeg child's effective cap, including the governor: CPU H.264 uses ABR at
/// 3/4 of that cap and the same VBV bound. Auto now has an 8 Mbit/s ceiling, so it also uses ABR.
#[cfg(feature = "inproc-av")]
struct InprocRateControl { abr: bool, target_bps: i64, max_bps: i64, buffer_bits: i64 }

#[cfg(feature = "inproc-av")]
fn inproc_rate_control(settings: &VideoSettings, encoder: Encoder) -> InprocRateControl {
    let max_kbps = i64::from(settings.max_kbps().unwrap_or(30_000));
    InprocRateControl {
        abr: settings.max_kbps().is_some(),
        target_bps: settings.max_kbps().map_or(16_000, |k| i64::from(k) * 3 / 4) * 1000,
        max_bps: max_kbps * 1000,
        buffer_bits: i64::from(buffer_for(settings, encoder)) * 1000,
    }
}

/// Rate-control bounds use the viewer's ceiling reduced by the congestion governor.
fn rate_args(settings: &VideoSettings, encoder: Encoder) -> (String, String) {
    let max_kbps = settings.max_kbps().unwrap_or(30_000);
    (format!("{max_kbps}k"), format!("{}k", buffer_for(settings, encoder)))
}

#[cfg(feature = "inproc-av")]
pub(crate) fn native_vaapi_rate(settings:&VideoSettings)->(u32,u32,i64,i64,i64) {
    let rate=inproc_rate_control(settings,Encoder::Vaapi);
    let fps=settings.effective_fps();
    (fps,gop_frames(fps,true) as u32,rate.target_bps,rate.max_bps,rate.buffer_bits)
}
#[cfg(feature = "inproc-av")]
fn inproc_config(
    settings: &VideoSettings, encoder: Encoder, size: (u32, u32), display: String,
    portal: Option<Arc<crate::portal::PortalSession>>,
) -> crate::inproc_encoder::Config {
    let rate = inproc_rate_control(settings, encoder);
    let wayland_source = (display == "wayland:native" && crate::wayland::live_outputs())
        .then_some((settings.source_id, settings.source_generation));
    crate::inproc_encoder::Config {
        portal, display, input: size, output: settings.output, fps: settings.effective_fps(),
        gop: gop_frames(settings.effective_fps(), encoder != Encoder::Cpu) as u32, cq: settings.cq(),
        abr: rate.abr, target_bps: rate.target_bps, max_bps: rate.max_bps, buffer_bits: rate.buffer_bits,
        codec: settings.codec, chroma: settings.chroma, vaapi: encoder == Encoder::Vaapi, cpu: encoder == Encoder::Cpu,
        wayland_source,
    }
}

async fn read_encoder_with(
    size: (u32,u32),display:String,portal:Option<Arc<crate::portal::PortalSession>>,latest:mpsc::Sender<Arc<CompleteFrame>>,encoder:Encoder,
    #[cfg_attr(not(feature = "inproc-av"), allow(unused_variables))] allow_inproc: bool,sequence:Arc<std::sync::atomic::AtomicU64>,
    settings: VideoSettings, #[cfg_attr(not(feature = "inproc-av"), allow(unused_variables))] idr: Arc<AtomicBool>, budget: Arc<Semaphore>,
    selection: crate::video_select::Selection,
    #[cfg_attr(not(feature = "inproc-av"), allow(unused_variables))] hot: Option<Arc<HotRateControl>>,
)->Result<(),String>{
    let selected_output=crate::wayland::capture_source(&display,portal.is_some(),settings.source_id);
    if display=="wayland:native" && crate::wayland::live_outputs() && selected_output.is_none() {
        return Err("No capturable Wayland output".into());
    }
    // Portal frames come from the session's current monitor, whatever the advertised mode says.
    let size=portal.as_ref().map(|p|p.size()).or(selected_output.as_ref().map(|s|(s.width,s.height))).unwrap_or(size);
    let kms=display.starts_with("kms:");
    let wayland=kms || display.starts_with("wayland:");
    // X11 multi-screen: x11grab reads only the selected monitor's region of the root.
    let x11_region=selected_output.as_ref().filter(|_|!wayland);
    let (permits_tx,mut permits_rx)=mpsc::channel::<OwnedSemaphorePermit>(4);
    let kms_capture=if kms {
        let capture=tokio::task::spawn_blocking(crate::kms::Capture::open).await.map_err(|_|"KMS worker failed")??;
        if (capture.width,capture.height)!=size { return Err("KMS mode changed; restart host to refresh desktop geometry".into()); }
        Some(Arc::new(capture))
    } else { None };
    #[cfg(feature = "inproc-av")]
    if allow_inproc && x11_region.is_none() && (native_inproc(&display, portal.is_some(), encoder) || cpu_inproc(&display, portal.is_some(), encoder, &settings)) {
        let config = inproc_config(&settings, encoder, size, display.clone(), portal.clone());
        log::info!("Desktop encoder: display={} source={}x{} output={:?} fps={} cq={} maxrate={}k encoder={} source={} pipeline=in-process",
            display,size.0,size.1,settings.output,settings.effective_fps(),config.cq,config.max_bps / 1000,encoder.name_for(settings.codec),
            crate::video_select::encoder_source_label(selection.encoder_source));
        return read_inprocess(config, latest, sequence, idr, budget, (settings.source_id, settings.source_generation), hot).await;
    }
    let source_size = size;
    let size = format!("{}x{}", size.0, size.1);
    let fps = settings.effective_fps().to_string();
    // Keep the process pipeline IDR interval at the configured duration.
    let gop = gop_frames(settings.effective_fps(), false).to_string();
    let (maxrate, vbv_buffer) = rate_args(&settings, encoder);
    let cq = settings.cq().to_string();
    // x11grab delivers bgr0; the Wayland/portal/KMS pipe is bgra.
    let rgb = nvenc_rgb_input(&settings, encoder, if wayland { "bgra" } else { "bgr0" });
    log::info!("Desktop encoder: display={} source={} output={:?} fps={} cq={} maxrate={} bufsize={} encoder={} source={} pix_fmt={} low_latency=true",display,size,settings.output,settings.effective_fps(),cq,maxrate,vbv_buffer,encoder.name_for(settings.codec),crate::video_select::encoder_source_label(selection.encoder_source),if encoder == Encoder::Vaapi { "nv12" } else { rgb.unwrap_or(chroma_args(&settings, encoder).1) });
    // A bundled FFmpeg prefix (config ffmpeg_root / UU_FFMPEG_ROOT) or `ffmpeg` on PATH.
    let ffmpeg = ffmpeg_spec();
    let mut command = ffmpeg.command();
    command.args(["-hide_banner","-loglevel","error","-nostdin"]);
    if encoder == Encoder::Vaapi { command.args(["-vaapi_device", &vaapi_device()]); }
    if wayland {
        command.args(["-f","rawvideo","-pixel_format","bgra","-video_size",&size,
            "-framerate",&fps,"-i","pipe:0","-an"]);
    } else {
        // The viewer draws its local pointer; do not bake a second into video.
        let input=x11_region.map_or_else(||display.clone(),|o|format!("{display}+{},{}",o.x,o.y));
        command.args(["-f","x11grab","-draw_mouse","0","-framerate",&fps,
            "-video_size",&size,"-i",&input,"-an"]);
    }
    // 其他分辨率: scale the captured desktop (the host display mode is left untouched).
    command.args(scale_options(&settings, encoder, Some(source_size)));
    command.args(encoder_options(&settings, encoder, &gop, rgb));
    // x11grab paces against an absolute schedule; after a capture stall it grabs
    // back-to-back to "catch up" (measured 69 frames in 200ms). vfr on a 1/FPS
    // timebase drops those same-slot frames instead of encoding a burst. The
    // legacy -vsync 0 path (FFmpeg 4.x) passes catch-up frames straight through
    // and encodes the whole burst; a known degradation on old FFmpeg.
    // Native Wayland: the capture process writes straight into the encoder's stdin;
    // relaying 33 MB 4K frames through this process cost a full extra copy per frame.
    let mut native_capture=None;
    if wayland && kms_capture.is_none() && portal.is_none() {
        // Linux keeps the running executable inode accessible after a scoped
        // development/release replacement; current_exe may name a deleted path.
        #[cfg(target_os="linux")]
        let executable=std::path::PathBuf::from("/proc/self/exe");
        #[cfg(not(target_os="linux"))]
        let executable=std::env::current_exe().map_err(|e|format!("Capture executable: {e}"))?;
        let mut capture_command=wayland_capture_command(&executable,settings.effective_fps());
        if let Some(output)=selected_output {capture_command.env("UU_WAYLAND_OUTPUT",&output.name);}
        let mut capture=capture_command
            .env("UU_WAYLAND_CAPTURE_SIZE",&size)
            .env("UU_WAYLAND_DEMAND","1")
            .kill_on_drop(true).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::inherit())
            .spawn().map_err(|e|format!("Start Wayland capture: {e}"))?;
        let source:std::process::Stdio=capture.stdout.take().ok_or("Capture stdout missing")?
            .try_into().map_err(|e|format!("Capture pipe: {e}"))?;
        command.stdin(source);
        native_capture=Some(capture);
    } else if wayland { command.stdin(std::process::Stdio::piped()); }
    let timing = timing_args(ffmpeg_timing_mode(&ffmpeg).await, settings.effective_fps());
    let mut output_args = timing;
    output_args.extend(["-f".into(), if settings.codec == VideoCodec::H265 { "hevc".into() } else { "h264".into() }, "pipe:1".into()]);
    let mut child=command.args(output_args)
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .spawn().map_err(|e| format!("Start scoped encoder: {e}"))?;
    // Scope capture to this encoder. Dropping either task kills its child.
    let _capture=if let Some(capture)=kms_capture {
        let mut sink=child.stdin.take().ok_or("Encoder stdin missing")?;
        Some(EncoderTask::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let mut tick=tokio::time::interval(Duration::from_nanos(1_000_000_000/u64::from(settings.effective_fps())));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut bytes=vec![0;capture.width as usize*capture.height as usize*4];
            loop {
                tick.tick().await;
                let permit=budget.clone().acquire_owned().await.map_err(|_|"Encoder stopped")?;
                permits_tx.send(permit).await.map_err(|_|"Encoder stopped")?;
                let capture=capture.clone();
                bytes=tokio::task::spawn_blocking(move || {
                    capture.capture(&mut bytes)?; Ok::<_,String>(bytes)
                }).await.map_err(|_|"KMS worker failed")??;
                sink.write_all(&bytes).await.map_err(|_|"KMS encoder pipe failed")?;
            }
        }))
    } else if let Some(session)=portal {
        let mut sink=child.stdin.take().ok_or("Encoder stdin missing")?;
        Some(EncoderTask::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let interval=Duration::from_nanos(1_000_000_000/u64::from(settings.effective_fps()));
            let mut tick=tokio::time::interval(interval);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let (width,height)=session.size();
            let mut frame=vec![0;(width as usize)*(height as usize)*4];
            let mut version=None;
            let (mut fresh,mut repeated)=(0u32,0u32);
            let mut window=std::time::Instant::now();
            loop {
                tick.tick().await;
                let permit=budget.clone().acquire_owned().await.map_err(|_|"Encoder stopped")?;
                permits_tx.send(permit).await.map_err(|_|"Encoder stopped")?;
                let session=session.clone();
                let (next,next_version,changed)=tokio::task::spawn_blocking(move || {
                    let changed=session.capture_changed(&mut frame,&mut version)?;
                    Ok::<_,String>((frame,version,changed))
                }).await.map_err(|e|format!("Portal capture worker: {e}"))??;
                (frame,version)=(next,next_version);
                sink.write_all(&frame).await.map_err(|e|format!("Portal encoder pipe: {e}"))?;
                // Repeats are expected on a static desktop; a compositor that stopped painting
                // (powered-off outputs) sends zero new frames while the stream still looks alive.
                if changed { fresh+=1; } else { repeated+=1; }
                if window.elapsed()>=Duration::from_secs(30) {
                    log::info!("Portal frames: new={fresh} repeated={repeated} window_s={}",window.elapsed().as_secs());
                    (fresh,repeated)=(0,0); window=std::time::Instant::now();
                }
            }
        }))
    } else if let Some(mut capture)=native_capture {
        let mut demand=capture.stdin.take().ok_or("Capture stdin missing")?;
        Some(EncoderTask::spawn(async move {
            use tokio::io::AsyncWriteExt;
            tokio::select! {
                result=async {
                    let mut tick=tokio::time::interval(Duration::from_nanos(1_000_000_000/u64::from(settings.effective_fps())));
                    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    loop {
                        let permit=budget.clone().acquire_owned().await.map_err(|_|"Encoder stopped")?;
                        tick.tick().await;
                        permits_tx.send(permit).await.map_err(|_|"Encoder stopped")?;
                        demand.write_all(&[1]).await.map_err(|_|"Capture demand pipe closed")?;
                    }
                } => result,
                status=capture.wait() => {
                    let status=status.map_err(|e|format!("Wayland capture: {e}"))?;
                    // Nothing awaits this task; log so the cause survives the generic encoder EOF.
                    log::warn!("Wayland capture exited: {status}");
                    Err(format!("Wayland capture exited: {status}"))
                },
            }
        }))
    } else { None };
    let mut stdout = child.stdout.take().ok_or("Encoder stdout missing")?;
    let mut pending = Vec::new();
    // Parameter sets that arrived in an access unit of their own, waiting for the
    // picture they belong to.
    let mut prefix: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 16384];
    let mut gate = DependencyGate::default();
    loop {
        let count = stdout.read(&mut chunk).await.map_err(|e| format!("Encoder read: {e}"))?;
        if count == 0 { return Err("Encoder output ended".into()); }
        pending.extend_from_slice(&chunk[..count]);
        // A chunk can include the next AUD, so split before enforcing the bound.
        loop {
            let aud = au_offsets_for(&pending, settings.codec);
            if aud.len() < 2 { break; }
            let next = aud[1];
            if next > MAX_ACCESS_UNIT { return Err("Encoder access unit exceeds limit".into()); }
            let mut unit: Vec<u8> = pending.drain(..next).collect();
            if !has_slice_for(&unit, settings.codec) {
                // Header-only unit: hold it for the picture that follows instead of
                // dropping the parameter sets together with it.
                prefix.extend_from_slice(&unit);
                if prefix.len() > MAX_ACCESS_UNIT { prefix.clear(); }
                continue;
            }
            let frame: bytes::Bytes = if prefix.is_empty() {
                unit.into()
            } else {
                prefix.extend_from_slice(&unit);
                std::mem::take(&mut prefix).into()
            };
            let sequence = sequence.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let permit=if wayland {Some(permits_rx.recv().await.ok_or("Capture producer stopped")?)} else {None};
            gate.submit(&latest, Arc::new(CompleteFrame { source_generation: settings.source_generation, source_id: settings.source_id,
                codec: settings.codec, sequence, completed_at: Instant::now(), stages: None, data: frame, is_new: true, _permit: permit,
            }));
            if latest.is_closed() { return Ok(()); }
        }
        if pending.len() > MAX_ACCESS_UNIT { return Err("Encoder access unit exceeds limit".into()); }
    }
}

fn wayland_capture_command(executable:&std::path::Path,fps:u32)->Command {
    let mut command=Command::new(executable);
    command.arg("wayland-capture").env("UU_WAYLAND_FPS",fps.to_string());
    command
}

pub(crate) fn transport_closed(pc: &RTCPeerConnection) -> bool {
    matches!(pc.connection_state(), RTCPeerConnectionState::Closed | RTCPeerConnectionState::Failed)
        || pc.sctp().state() == webrtc::sctp_transport::sctp_transport_state::RTCSctpTransportState::Closed
}

/// Encoder and settings for `desktop-video-probe` / `UU_PROBE_INPUT`.
/// `UU_PROBE_CHROMA=444` is the viewer's 真彩 request, applied when the selected encoder can do 4:4:4.
pub(crate) fn probe_plan() -> Result<(crate::video_select::Selection, VideoSettings), String> {
    let fps=crate::wayland::capture_fps(std::env::var("UU_PROBE_FPS").ok().as_deref())?;
    // UU_PROBE_QUALITY selects a viewer preset (1 fast 1M, 2 general 2M, 3 HD 8M, 4 bluray 20M,
    // 5 auto); all CPU H.264 modes exercise ABR with the effective cap (Auto starts at 8M).
    let quality=match std::env::var("UU_PROBE_QUALITY").ok().as_deref() {
        None=>crate::capture_setting::QUALITY_AUTO,
        Some(v)=>v.parse::<u64>().ok().filter(|q|(1..=5).contains(q)).ok_or("UU_PROBE_QUALITY must be 1-5")?,
    };
    // Explicit profile for synthetic hardware tests; never changes a live peer.
    let quality_profile=if std::env::var("UU_PROBE_QUALITY_PROFILE").as_deref()==Ok("windows") {
        crate::capture_setting::QualityProfile::Windows
    } else { crate::capture_setting::QualityProfile::Legacy };
    let mut settings=VideoSettings {fps,quality,quality_profile,..VideoSettings::default()};
    let selection = crate::video_select::selection();
    let chroma = if std::env::var("UU_PROBE_CHROMA").as_deref()==Ok("444") { crate::capture_setting::CHROMA_444 } else { crate::capture_setting::CHROMA_420 };
    settings.codec = match crate::video_select::codec_force(selection.codec_pref) {
        Some("h265") => VideoCodec::H265,
        _ => VideoCodec::H264,
    };
    if chroma == crate::capture_setting::CHROMA_444 && full_chroma_for(selection.encoder) { settings.chroma = chroma; }
    Ok((selection, settings))
}

fn probe_input_command(spec:&FfmpegSpec,input:&std::ffi::OsStr,loop_input:bool,settings:&VideoSettings,
    encoder:Encoder,wanted:u64,timing:FfmpegTimingMode)->Command {
    let mut command=spec.command();
    command.args(["-hide_banner","-loglevel","error","-nostdin"]);
    if encoder==Encoder::Vaapi { command.args(["-vaapi_device",&vaapi_device()]); }
    if loop_input { command.args(["-stream_loop","-1"]); }
    // Override source timestamps so clips and image sequences use the same nominal probe rate.
    command.args(["-r",&settings.fps.to_string(),"-i"]).arg(input).args(["-map","0:v:0","-an"]);
    command.args(scale_options(settings,encoder,None));
    command.args(encoder_options(settings,encoder,&gop_frames(settings.fps,false).to_string(),None));
    command.args(timing_args(timing,settings.fps));
    command.args(["-frames:v",&wanted.to_string(),"-f",if settings.codec==VideoCodec::H265 {"hevc"} else {"h264"},"pipe:1"]);
    command
}

async fn probe_input_size(spec:&FfmpegSpec,input:&std::ffi::OsStr)->Result<(u32,u32),String> {
    // Read only the PNG header; never log decoded pixels, input paths or FFmpeg diagnostics.
    let mut child=spec.command().args(["-hide_banner","-loglevel","error","-nostdin","-i"]).arg(input)
        .args(["-map","0:v:0","-frames:v","1","-c:v","png","-f","image2pipe","pipe:1"])
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null())
        .kill_on_drop(true).spawn().map_err(|e|format!("Start fixed-input probe: {e}"))?;
    let mut header=[0u8;24];
    let result=tokio::time::timeout(Duration::from_secs(15),child.stdout.as_mut().unwrap().read_exact(&mut header)).await;
    let _=child.kill().await;
    if !matches!(result,Ok(Ok(_))) || &header[..8]!=b"\x89PNG\r\n\x1a\n" {
        return Err("Cannot open/decode UU_PROBE_INPUT video input".into());
    }
    Ok((u32::from_be_bytes(header[16..20].try_into().unwrap()),u32::from_be_bytes(header[20..24].try_into().unwrap())))
}

/// Fixed input bypasses desktop initialization and always uses the FFmpeg process encoder.
pub async fn probe_input(input:OsString,path:Option<String>)->Result<(),String> {
    ensure_auto_probed().await;
    use std::io::Write;
    let (selection, settings)=probe_plan()?;
    let wanted:u64=std::env::var("UU_PROBE_FRAMES").ok().and_then(|v|v.parse().ok()).unwrap_or(5);
    if wanted==0 { return Err("Fixed-input UU_PROBE_FRAMES must be positive".into()); }
    let spec=ffmpeg_spec();
    let size=probe_input_size(&spec,&input).await?;
    let encoder = selection.encoder;
    let (maxrate,_)=rate_args(&settings,encoder);
    let output=settings.output.unwrap_or(size);
    println!("Fixed input probe: source={}x{} output={}x{} fps={} cq={} maxrate={} encoder={}",
        size.0,size.1,output.0,output.1,settings.fps,settings.cq(),maxrate,encoder.name_for(settings.codec));
    let mut file=match path {
        Some(path)=>Some(std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e|format!("Video probe file: {e}"))?),
        None=>None,
    };
    let mut command=probe_input_command(&spec,&input,std::env::var("UU_PROBE_LOOP").as_deref()==Ok("1"),
        &settings,encoder,wanted,ffmpeg_timing_mode(&spec).await);
    let mut child=command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null()).kill_on_drop(true).spawn().map_err(|e|format!("Start fixed-input encoder: {e}"))?;
    let mut stdout=child.stdout.take().ok_or("Encoder stdout missing")?;
    let (mut count,mut bytes)=(0u64,0usize);
    tokio::time::timeout(Duration::from_secs(15+wanted/30),async {
        let mut pending=Vec::new();
        let mut chunk=[0u8;16384];
        loop {
            let n=stdout.read(&mut chunk).await.map_err(|e|format!("Encoder read: {e}"))?;
            pending.extend_from_slice(&chunk[..n]);
            loop {
                let aud=au_offsets_for(&pending,settings.codec);
                let end=if aud.len()>1 { aud[1] } else if n==0 && !pending.is_empty() { pending.len() } else { break; };
                if end>MAX_ACCESS_UNIT { return Err("Encoder access unit exceeds limit".into()); }
                if count==0 && !is_independent_frame_for(&pending[..end], settings.codec) { return Err("Video probe did not begin with IDR".into()); }
                if let Some(file)=file.as_mut() { file.write_all(&pending[..end]).map_err(|e|e.to_string())?; }
                bytes+=end; count+=1;
                pending.drain(..end);
            }
            if pending.len()>MAX_ACCESS_UNIT { return Err("Encoder access unit exceeds limit".into()); }
            if n==0 { break; }
        }
        let status=child.wait().await.map_err(|e|format!("Fixed-input encoder: {e}"))?;
        if !status.success() { return Err(format!("Fixed-input encoder failed ({status}); check input and encoder availability")); }
        if count!=wanted { return Err(format!("Fixed input ended after {count} frames; requested {wanted} (use UU_PROBE_LOOP=1 to repeat)")); }
        Ok::<(),String>(())
    }).await.map_err(|_|"Video probe timed out".to_owned())??;
    println!("Encoded capture probe: frames={count} h264_bytes={bytes} first_frame_idr=true");
    Ok(())
}

/// Exercise the real capture/encoder chain without UU auth or a network peer.
pub async fn probe(size:(u32,u32),display:String,portal:Option<Arc<crate::portal::PortalSession>>,path:Option<String>)->Result<(),String> {
    ensure_auto_probed().await;
    use std::io::Write;
    let mut file=match path {
        Some(path)=>Some(std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e|format!("Video probe file: {e}"))?),
        None=>None,
    };
    let (tx,mut rx)=mpsc::channel(4);
    let sequence=Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (selection, settings)=probe_plan()?;
    let idr=Arc::new(AtomicBool::new(false));
    // Synthetic probe only: no real input event is sent to the desktop.
    let interaction_at=std::env::var("UU_PROBE_INTERACTION_AT").ok().and_then(|v|v.parse::<u64>().ok()).filter(|n|*n>0);
    let probe_track=interaction_at.map(|_|Arc::new(crate::video_track::VideoTrack::new()));
    let hot=Arc::new(if let Some(track)=&probe_track {HotRateControl::with_track(settings,track)} else {HotRateControl::new(settings)});
    let _reader=EncoderTask::spawn(read_encoder(size,display,portal,tx,settings,sequence,idr.clone(),Arc::new(Semaphore::new(4)),selection,Some(hot.clone())));
    let mut count=0;
    let mut bytes=0;
    let mut new_frames=0u64;
    let mut keyframes=0u64;
    let mut stage_count=0u64;
    let mut stage_capture=Duration::ZERO;
    let mut stage_encode=Duration::ZERO;
    let force_at=std::env::var("UU_PROBE_FORCE_IDR_AT").ok().and_then(|v|v.parse::<u64>().ok()).filter(|n|*n>0);
    let hot_at=std::env::var("UU_PROBE_HOT_RATE").ok().map(|value| {
        let parts=value.split(':').map(str::parse::<u32>).collect::<Result<Vec<_>,_>>()
            .map_err(|_|"UU_PROBE_HOT_RATE must be frame:kbps:fps")?;
        if parts.len()!=3 || parts[0]==0 || !(1..=100_000).contains(&parts[1]) ||
            !(5..=144).contains(&parts[2]) { return Err("UU_PROBE_HOT_RATE must be frame:kbps:fps"); }
        Ok((u64::from(parts[0]),parts[1],parts[2]))
    }).transpose().map_err(str::to_owned)?;
    // UU_PROBE_FRAMES lengthens the sample for baseline measurements; default is 5 frames.
    let wanted:u64=std::env::var("UU_PROBE_FRAMES").ok().and_then(|v|v.parse().ok()).unwrap_or(5);
    tokio::time::timeout(Duration::from_secs(15+wanted/30),async {
        while count<wanted {
            let frame=rx.recv().await.ok_or("Video probe encoder ended")?;
            if count==0 && !is_independent_frame_for(&frame.data, settings.codec) { return Err("Video probe did not begin with IDR".to_owned()); }
            if let Some(file)=file.as_mut() { file.write_all(&frame.data).map_err(|e|e.to_string())?; }
            bytes+=frame.data.len(); count+=1;
            if let Some(stages)=frame.stages {
                stage_count+=1;
                stage_capture+=stages.capture;
                stage_encode+=stages.encode;
            }
            if frame.is_new { new_frames+=1; }
            if is_independent_frame_for(&frame.data, frame.codec) { keyframes+=1; }
            if force_at==Some(count) { idr.store(true, std::sync::atomic::Ordering::Release); }
            if interaction_at==Some(count) {
                if let Some(track)=&probe_track {
                    let now=Instant::now();let start=now-Duration::from_secs(2);
                    for i in 0..3 {track.observe_latency(start+Duration::from_secs(i),0.,Some(15.),None);}
                    track.note_interaction(now);
                    println!("Requested synthetic interaction burst at frame {count}");
                }
            }
            if let Some((at,kbps,fps))=hot_at.filter(|(at,_,_)|*at==count) {
                let mut next=settings; next.net_kbps=Some(kbps); next.net_fps=Some(fps);
                if !hot.submit(next) { return Err("Native hot rate update not available".into()); }
                println!("Requested hot rate at frame {at}: {kbps}k {fps} fps");
            }
        }
        Ok::<(),String>(())
    }).await.map_err(|_|"Video probe timed out".to_owned())??;
    println!("Encoded capture probe: frames={count} h264_bytes={bytes} first_frame_idr=true");
    println!("Capture probe details: new_frames={new_frames} keyframes={keyframes} requested_idr_at={force_at:?}");
    if stage_count>0 {
        println!("Capture probe native stages: samples={stage_count} avg_capture_ms={:.3} avg_encode_vpp_ms={:.3}",
            stage_capture.as_secs_f64()*1000.0/stage_count as f64,stage_encode.as_secs_f64()*1000.0/stage_count as f64);
    }
    Ok(())
}

fn keep_stream_display_awake() {
    #[cfg(test)]
    let result = wake_tests::wake().unwrap_or_else(crate::capture::keep_display_awake);
    #[cfg(not(test))]
    let result = crate::capture::keep_display_awake();
    // Waking the output is optional; a transient failure does not mean capture failed.
    if result.is_err() { log::warn!("Display wake failed; continuing desktop stream and retrying next interval"); }
}

pub(crate) type WaylandRefresh = mpsc::Sender<tokio::sync::oneshot::Sender<()>>;

async fn wayland_can_fall_back(
    refresh: &WaylandRefresh, settings: &tokio::sync::watch::Receiver<VideoSettings>, current: VideoSettings,
) -> bool {
    let (reply, refreshed) = tokio::sync::oneshot::channel();
    let check = async {
        refresh.send(reply).await.ok()?;
        refreshed.await.ok()
    };
    matches!(tokio::time::timeout(Duration::from_secs(2), check).await, Ok(Some(())))
        && *settings.borrow() == current
}

/// `sync_tx` receives a Message 25 payload when a live encoder switch changes the encoded chroma.
pub async fn stream_desktop(pc: Arc<RTCPeerConnection>, track: Arc<crate::video_track::VideoTrack>, size: (u32, u32), display: String, portal:Option<Arc<crate::portal::PortalSession>>,
    settings: tokio::sync::watch::Receiver<VideoSettings>, applied: Arc<tokio::sync::watch::Sender<VideoSettings>>, idr: Arc<AtomicBool>,
    selection: crate::video_select::Selection, sync_tx: Option<tokio::sync::mpsc::UnboundedSender<Vec<u8>>>) -> Result<(), String> {
    stream_desktop_at(pc, track, size, display, portal, settings, applied, idr, selection, sync_tx,
        crate::video_select::reload_generation_value(), None).await
}

pub async fn stream_desktop_at(pc: Arc<RTCPeerConnection>, track: Arc<crate::video_track::VideoTrack>, mut size: (u32, u32), display: String, portal:Option<Arc<crate::portal::PortalSession>>,
    mut settings: tokio::sync::watch::Receiver<VideoSettings>, applied: Arc<tokio::sync::watch::Sender<VideoSettings>>, idr: Arc<AtomicBool>,
    selection: crate::video_select::Selection, sync_tx: Option<tokio::sync::mpsc::UnboundedSender<Vec<u8>>>, reload_at_session: u64,
    refresh_output: Option<WaylandRefresh>) -> Result<(), String> {
    let _desktop_mode = crate::desktop_mode::StreamGuard::new();
    loop {
        if transport_closed(&pc) { return Ok(()); }
        if pc.connection_state() == RTCPeerConnectionState::Connected
            && pc.sctp().state() == webrtc::sctp_transport::sctp_transport_state::RTCSctpTransportState::Connected { break; }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Portal power/idle policy belongs to its CONTROL-scoped supervisor,
    // including when video has no frames or the user locks manually.
    if portal.is_none() { keep_stream_display_awake(); }
    let portal_stream = portal.is_some();
    let live_outputs=display=="wayland:native" && crate::wayland::live_outputs();
    let (latest, mut receiver) = mpsc::channel(4);
    let budget=Arc::new(Semaphore::new(4));
    let sequence = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut current = *settings.borrow_and_update();
    if !track.supports(current.codec) && track.supports(VideoCodec::H265) {
        current.codec = VideoCodec::H265; // H265-only remote video offer.
        applied.send_replace(current);
        settings.borrow_and_update();
    }
    // SIGUSR2 re-reads host_settings and restarts this encoder when the effective encoder changes.
    // The negotiated codec stays; a codec-only change is logged and applied on the next connection.
    let mut live_selection = selection;
    let mut seen_codec_pref = selection.codec_pref;
    let mut reload = crate::video_select::subscribe_reload();
    // Only a SIGUSR2 since the session snapshot. A probe that finishes during setup is not a reload
    // (sessions started before the probe keep the legacy encoder for their lifetime).
    let mut reload_pending = crate::video_select::reload_since_session(reload_at_session, *reload.borrow());
    let hot_slot=Arc::new(std::sync::Mutex::new(None::<Arc<HotRateControl>>));
    let open = {
        let hot_slot=hot_slot.clone();
        let display = display.clone();
        let portal = portal.clone();
        let latest = latest.clone();
        let sequence = sequence.clone();
        let idr = idr.clone();
        let budget = budget.clone();
        let interactive_track=track.clone();
        move |size: (u32, u32), selection: crate::video_select::Selection, settings: VideoSettings| {
            let control=Arc::new(HotRateControl::with_track(settings,&interactive_track));
            *hot_slot.lock().unwrap_or_else(|e|e.into_inner())=Some(control.clone());
            read_encoder(size, display.clone(), portal.clone(), latest.clone(), settings, sequence.clone(), idr.clone(), budget.clone(), selection,Some(control))
        }
    };
    let mut reader = EncoderTask::spawn(open(size, live_selection, current));
    // The privacy screen swaps the portal stream to a virtual output that can have another size.
    let mut portal_size = portal.as_ref().map(|p| p.size());
    let mut previous = None;
    let mut settings_open = true;
    let mut frames = 0u64;
    let mut skipped = 0u64;
    let mut max_age_ms = 0u128;
    let mut max_send_ms = 0u128;
    let mut changed_stages = StageWindow::default();
    let mut repeat_stages = StageWindow::default();
    let mut health = tokio::time::interval(Duration::from_millis(200));
    health.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut stats = Instant::now();
    // sent/skipped are cumulative; window_* and max_* cover the interval since the last stats line.
    let (mut window_frames, mut window_skipped) = (0u64, 0u64);
    let mut send_interrupted=false;
    let pace_enabled=std::env::var("UU_VIDEO_PACING").as_deref()!=Ok("0");
    'stream: loop {
        if reload.has_changed().unwrap_or(false) || reload_pending {
            reload_pending = false;
            // Mark the watch seen. An unconsumed has_changed stays true and restarts every frame.
            let _ = reload.borrow_and_update();
            let fresh = crate::video_select::selection();
            let plan = crate::video_select::plan_switch(live_selection.encoder, seen_codec_pref, &fresh, current.chroma);
            if let Some(plan) = plan.filter(|plan| plan.encoder.is_some()) {
                    let encoder = plan.encoder.unwrap();
                    let chroma = if plan.chroma_downgraded { "420" } else if current.chroma == crate::capture_setting::CHROMA_444 { "444" } else { "420" };
                    log::info!("Encoder switch: {} -> {} reason={} chroma={chroma}",
                        format!("{:?}", live_selection.encoder).to_ascii_lowercase(),
                        format!("{encoder:?}").to_ascii_lowercase(),
                        crate::video_select::encoder_source_label(fresh.encoder_source));
                    live_selection.encoder = encoder;
                    live_selection.encoder_source = fresh.encoder_source;
                    seen_codec_pref = fresh.codec_pref;
                    if plan.chroma_downgraded {
                        applied.send_modify(|value| value.chroma = plan.chroma);
                        current.chroma = plan.chroma;
                        settings.borrow_and_update();
                        if let Some(sync) = sync_tx.as_ref() {
                            // Wayland: x11_resized is None, and the connection size can be a previous output.
                            let native = x11_resized(&display, portal_stream, size).unwrap_or_else(|| crate::wayland::sync_native(&display, current.source_id, size));
                            let payload = crate::capture_setting::sync_payload(&current, native);
                            let _ = sync.send(payload);
                        }
                    }
                    // In-process engines honor this on the first frame; the process pipeline starts on an IDR.
                    idr.store(true, std::sync::atomic::Ordering::Relaxed);
                    if reader.0.is_some() { reader.restart(open(size, live_selection, current)).await; }
            } else if plan.is_some() {
                    log::info!("Codec preference changed; takes effect the next time a desktop connection starts");
                    seen_codec_pref = fresh.codec_pref;
                    live_selection.codec_pref = fresh.codec_pref;
                    live_selection.codec_source = fresh.codec_source;
            }
        }
        let next = *settings.borrow_and_update();
        if next != current || send_interrupted {
            let discard = next.codec != current.codec || next.source_generation != current.source_generation || next.source_id != current.source_id || send_interrupted;
            // A viewer resolution choice may have changed the X11 display mode (desktop_mode).
            let resized=x11_resized(&display, portal_stream, size);
            let hot_applied=!discard && resized.is_none() && rate_only_change(current,next) &&
                hot_slot.lock().unwrap_or_else(|e|e.into_inner()).as_ref().is_some_and(|control|control.submit(next));
            current = next;
            if let Some(resized)=resized { size=resized; }
            if hot_applied {
                // Native thread applies the new parameters without recreating the capture or codec.
            } else if discard {
                reader.stop().await;
                while receiver.try_recv().is_ok() {}
                reader = EncoderTask::spawn(open(size, live_selection, next));
            } else {
                reader.restart(open(size, live_selection, next)).await;
            }
            send_interrupted=false;
        }
        tokio::select! {
            result = reader.join() => {
                let result = result.map_err(|e| format!("Encoder reader task: {e}"))?;
                if let Some(resized) = result.as_ref().err().and_then(|_| x11_resized(&display, portal_stream, size)) {
                    log::info!("Desktop geometry changed during the stream ({}x{} -> {}x{}); restarting capture", size.0, size.1, resized.0, resized.1);
                    size = resized;
                    while receiver.try_recv().is_ok() {}
                    reader = EncoderTask::spawn(open(size, live_selection, current));
                    continue;
                }
                if live_outputs && *settings.borrow()!=current {
                    send_interrupted=true;
                    continue;
                }
                let can_use_h264 = track.supports(VideoCodec::H264)
                    && (!live_outputs || crate::wayland::source(current.source_id).is_some());
                if let (Err(error), VideoCodec::H265, true) = (&result, current.codec, can_use_h264) {
                    // Capture can fail before the periodic watcher sees a monitor change.
                    if let Some(refresh) = &refresh_output {
                        if !wayland_can_fall_back(refresh, &settings, current).await {
                            // Retry the same codec at the poll rate if the query was unavailable.
                            let unchanged = *settings.borrow() == current;
                            if unchanged
                                && matches!(tokio::time::timeout(crate::wayland::WAYLAND_MONITOR_POLL, settings.changed()).await, Ok(Err(_))) {
                                return result;
                            }
                            if transport_closed(&pc) { return Ok(()); }
                            send_interrupted = true;
                            continue;
                        }
                    }
                    if !applied.send_if_modified(|value| {
                        if (value.source_id, value.source_generation, value.codec)
                            != (current.source_id, current.source_generation, current.codec) {
                            return false;
                        }
                        value.codec = VideoCodec::H264;
                        true
                    }) {
                        send_interrupted = true;
                        continue;
                    }
                    log::warn!("HEVC stream failed ({error}); falling back to negotiated H264");
                    current = *settings.borrow_and_update();
                    while receiver.try_recv().is_ok() {}
                    reader = EncoderTask::spawn(open(size, live_selection, current));
                    continue;
                }
                if live_outputs || (result.is_err() && !crate::wayland::outputs().is_empty() && !crate::wayland::input_ready()) {
                    // Leave the stream task alive so the request worker can roll back
                    // a failed capture/encoder and restart the previous source.
                    crate::wayland::failed(current.source_id,current.source_generation);
                    loop {
                        tokio::select! {
                            changed=settings.changed()=>{if changed.is_err(){return result;}break;},
                            _=health.tick()=>{if transport_closed(&pc){return Ok(());}},
                        }
                    }
                    send_interrupted=true;
                    continue;
                }
                return result;
            },
            _ = health.tick() => {
                if transport_closed(&pc) { return Ok(()); }
                let now = portal.as_ref().map(|p| p.size());
                if now != portal_size {
                    log::info!("Portal stream size changed; restarting capture");
                    portal_size = now;
                    reader.stop().await;
                    while receiver.try_recv().is_ok() {}
                    idr.store(true, std::sync::atomic::Ordering::Relaxed);
                    reader = EncoderTask::spawn(open(size, live_selection, current));
                }
            },
            changed = settings.changed(), if settings_open => {
                if changed.is_err() { settings_open = false; }
                continue;
            },
            frame = receiver.recv() => {
                // A closed queue means the reader ended; its JoinHandle carries the reason.
                let Some(frame) = frame else { return reader.join().await.map_err(|e| format!("Encoder reader task: {e}"))?; };
                if !frame.matches(&current) { continue; }
                if let Some(last) = previous { skipped += frame.sequence.saturating_sub(last + 1); }
                max_age_ms = max_age_ms.max(frame.completed_at.elapsed().as_millis());
                // Continue monitoring close even if the network send stalls.
                let sample = Sample {
                    data: frame.data.clone(), ..Default::default()
                };
                // Official GameViewer (streamer.dll) negotiates WebRTC-VideoIsNewFrame/Enabled and tracks
                // both `frames` and `newFrames`/`newFramesPerSecond`. Static repeat/keepalive frames are
                // sent with is_new=false (video-frame-is-new-frame=0) so viewer stats and jitter buffer
                // recognize idle repetitions without registering spurious new frame updates or watchdog stalls.
                let latency=track.latency_profile(Instant::now());
                let mut extensions = vec![crate::rtp_metadata::capture_index(0), crate::rtp_metadata::is_new_frame(frame.is_new)];
                if let Some(max_ms)=latency.playout_max_ms {
                    extensions.push(crate::rtp_metadata::playout_delay(max_ms));
                }
                let sent_before=track.revision();
                let pace=crate::video_track::PaceConfig {cap_kbps:current.max_kbps().unwrap_or(30_000),
                    fps:current.effective_fps(),enabled:pace_enabled,span_ms:latency.span_ms};
                let send = track.write_sample_paced(frame.codec, &sample, frame.completed_at, &extensions,Some(pace));
                let send_started=Instant::now();
                tokio::pin!(send);
                loop {
                    tokio::select! {
                        result = &mut send => { result.map_err(|e| format!("Video send: {e}"))?; break; },
                        _ = health.tick() => { if transport_closed(&pc) { return Ok(()); } },
                        changed = settings.changed(), if settings_open => {
                            if changed.is_err() { settings_open=false; }
                            else if *settings.borrow()!=current {
                                // A rate-only change may arrive while a large frame is paced.
                                // Finish this access unit before applying it; otherwise cancelling
                                // the in-flight FU fragments would force another IDR/restart.
                                // Source/codec/geometry changes must still interrupt immediately.
                                if !rate_only_change(current,*settings.borrow()) {
                                    send_interrupted=true; continue 'stream;
                                }
                            }
                        },
                    }
                }
                if !crate::wayland::outputs().is_empty() && track.revision()>sent_before {
                    crate::wayland::presented(current.source_id,current.source_generation);
                }
                previous = Some(frame.sequence);
                max_send_ms=max_send_ms.max(send_started.elapsed().as_millis());
                if let Some(timing)=frame.stages {
                    let window=if frame.is_new {&mut changed_stages} else {&mut repeat_stages};
                    window.observe(timing, frame.completed_at, send_started, Instant::now());
                }
                frames += 1;
                #[cfg(test)]
                if wake_tests::active() { stats = Instant::now() - Duration::from_secs(30); }
                if stats.elapsed() >= Duration::from_secs(30) {
                    if !portal_stream { keep_stream_display_awake(); }
                    log::info!("Desktop latest-frame stats: sent={} skipped={} latest_seq={} window_s={} window_sent={} window_skipped={} max_slot_age_ms={} max_send_ms={}",
                        frames, skipped, frame.sequence, stats.elapsed().as_secs(), frames - window_frames, skipped - window_skipped, max_age_ms, max_send_ms);
                    changed_stages.report("new");
                    repeat_stages.report("repeat");
                    changed_stages=StageWindow::default();
                    repeat_stages=StageWindow::default();
                    (window_frames, window_skipped) = (frames, skipped);
                    stats = Instant::now();
                    max_age_ms = 0;
                    max_send_ms = 0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn stage_window_tracks_exact_host_durations_and_copied_area() {
        use super::*;
        let start=Instant::now();
        let ms=Duration::from_millis;
        let mut window=StageWindow::default();
        let stages=FrameStages {
            started_at:start, budget_wait:ms(2), capture:ms(3), encode:ms(5),
            copied_pixels:100,full_pixels:1000,
        };
        window.observe(stages,start+ms(8),start+ms(9),start+ms(13));
        window.observe(FrameStages {copied_pixels:1000,..stages},start+ms(8),start+ms(10),start+ms(18));
        assert_eq!(window.count,2);
        assert_eq!(window.sums_us,[4000,6000,10000,3000,12000,31000]);
        assert_eq!(window.max_us,[2000,3000,5000,2000,8000,18000]);
        assert_eq!((window.partial,window.full,window.pixels,window.full_pixels),(1,1,1100,2000));
    }
    #[test]
    fn hot_rate_mailbox_coalesces_only_small_recovery_increases() {
        let initial=super::VideoSettings {quality:crate::capture_setting::QUALITY_GENERAL, fps:30,..Default::default()};
        let control=super::HotRateControl::new(initial);
        let mut next=initial; next.net_kbps=Some(800);
        assert!(!control.submit(next));
        control.activate();
        assert!(control.submit(next));
        assert_eq!(control.take(),Some(next));
        // Small recovery changes accumulate against the old hardware target.
        next.net_kbps=Some(820);
        assert!(control.submit(next));
        assert_eq!(control.take(),None);
        assert_eq!(control.snapshot(),next);
        next.net_kbps=Some(865);
        assert!(control.submit(next));
        assert_eq!(control.take(),Some(next));
        // Lowers and FPS changes are never suppressed.
        next.net_kbps=Some(855);
        assert!(control.submit(next));
        assert_eq!(control.take(),Some(next));
        next.net_fps=Some(15);
        assert!(control.submit(next));
        assert_eq!(control.take(),Some(next));
        let different=super::VideoSettings {output:Some((640,480)),..next};
        assert!(!control.submit(different));
        assert_eq!(control.snapshot(),next);
        control.deactivate();
        assert!(!control.submit(next));
    }

    #[test]
    fn interaction_boost_is_short_scoped_and_never_overrides_congestion() {
        let t=Instant::now();
        let track=std::sync::Arc::new(crate::video_track::VideoTrack::new());
        let base=VideoSettings {fps:30,quality:crate::capture_setting::QUALITY_GENERAL,..Default::default()};
        let control=super::HotRateControl::with_track(base,&track);
        control.activate();
        for i in 0..3 {track.observe_latency(t+Duration::from_secs(i),0.,Some(15.),None);}
        let now=t+Duration::from_secs(2);
        assert_eq!(control.interaction_fps(30,now),30);
        track.note_interaction(now);
        assert_eq!(control.interaction_fps(30,now),60);
        assert_eq!(control.interaction_fps(30,now+Duration::from_millis(651)),30);
        track.note_interaction(now+Duration::from_secs(1));
        let low=VideoSettings {net_kbps:Some(1500),..base};
        assert!(control.submit(low));
        assert_eq!(control.interaction_fps(30,now+Duration::from_secs(1)),30);
        let low_fps=VideoSettings {net_fps:Some(15),..base};
        assert!(control.submit(low_fps));
        assert_eq!(control.interaction_fps(15,now+Duration::from_secs(1)),15);
        assert!(control.submit(base));
        track.observe_latency(now+Duration::from_secs(1),5.,Some(15.),None);
        assert_eq!(control.interaction_fps(30,now+Duration::from_secs(1)),30);
    }
    #[test]
    fn hot_rate_mailbox_keeps_latest_for_fallback() {
        let initial=super::VideoSettings {quality:crate::capture_setting::QUALITY_GENERAL, fps:30,..Default::default()};
        let control=super::HotRateControl::new(initial);
        control.activate();
        let first=super::VideoSettings {net_kbps:Some(1000), ..initial};
        let last=super::VideoSettings {net_kbps:Some(800), ..first};
        assert!(control.submit(first));
        assert!(control.submit(last));
        assert_eq!(control.take(),Some(last));
        control.deactivate();
        assert_eq!(control.snapshot(),last);
    }

    #[tokio::test]
    async fn hevc_fallback_requires_a_fresh_unchanged_wayland_source() {
        use super::{wayland_can_fall_back, VideoCodec, VideoSettings};
        let current = VideoSettings { codec: VideoCodec::H265, ..Default::default() };
        let (settings, observed) = tokio::sync::watch::channel(current);
        let (refresh, mut requests) = tokio::sync::mpsc::channel(1);
        for changed in [false, true] {
            let watcher = async {
                let reply: tokio::sync::oneshot::Sender<()> = requests.recv().await.unwrap();
                if changed { settings.send_modify(|value| value.source_generation += 1); }
                reply.send(()).unwrap();
            };
            let (allowed, ()) = tokio::join!(wayland_can_fall_back(&refresh, &observed, current), watcher);
            assert_eq!(allowed, !changed);
        }
        drop(requests);
        let latest = *settings.borrow();
        assert!(!wayland_can_fall_back(&refresh, &observed, latest).await);
    }

    #[test]
    fn encoder_fallback_skips_cpu_when_wayland_output_is_lost() {
        use super::encoder_fallback_allowed;
        assert!(encoder_fallback_allowed(false, false, false));
        assert!(!encoder_fallback_allowed(true, false, false));
        assert!(!encoder_fallback_allowed(false, true, false));
        assert!(!encoder_fallback_allowed(false, false, true));
    }

    #[test]
    fn cpu_gop_defaults_to_half_a_second() {
        assert_eq!(super::gop_frames_with_override(60, false, None), 30);
    }
    #[test]
    fn explicit_gop_can_select_two_seconds() {
        assert_eq!(super::gop_frames_with_override(60, false, Some("2")), 120);
    }
    #[test]
    fn invalid_gop_uses_default() {
        for value in ["NaN", "inf", "0", "-1", "11", "bad"] {
            assert_eq!(super::gop_frames_with_override(60, false, Some(value)), 30);
        }
    }
    #[test]
    fn hardware_inprocess_gop_is_unchanged() {
        assert_eq!(super::gop_frames_with_override(60, true, None), 120);
    }
    #[test]
    fn auto_quality_encodes_at_the_8m_ceiling() {
        assert_eq!(super::rate_args(&crate::capture_setting::VideoSettings::default(), super::Encoder::Cpu).0,
            format!("{}k", crate::video_governor::AUTO_CEILING_KBPS));
    }

    #[test]
    fn nvidia_display_is_detected_from_connected_connectors() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("uu-drm-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let card = |n: &str, driver: &str, connector: &str, status: &str| {
            std::fs::create_dir_all(root.join(format!("drivers/{driver}"))).unwrap();
            std::fs::create_dir_all(root.join(format!("drm/{n}/device"))).unwrap();
            let _ = symlink(root.join(format!("drivers/{driver}")), root.join(format!("drm/{n}/device/driver")));
            std::fs::create_dir_all(root.join(format!("drm/{n}-{connector}"))).unwrap();
            std::fs::write(root.join(format!("drm/{n}-{connector}/status")), format!("{status}\n")).unwrap();
        };
        let drm = root.join("drm");
        card("card0", "i915", "HDMI-A-1", "connected");
        card("card1", "nvidia", "DP-1", "disconnected");
        assert!(!super::nvidia_drives_display(&drm), "iGPU drives the display");
        card("card1", "nvidia", "DP-2", "connected");
        assert!(super::nvidia_drives_display(&drm), "NVIDIA drives a display");
        assert!(!super::nvidia_drives_display(&root.join("missing")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn native_frame_dimensions_are_padded_to_even() {
        // A scaled compositor can report an odd logical desktop (e.g. two stacked 150% monitors →
        // 2560x2507); H.264/HEVC 4:2:0 encoders reject odd dimensions, so a native-size capture
        // with a known odd size gets a pad filter. Even sizes, explicit output scaling and the
        // fixed-input probe (size unknown) keep their existing filter chains.
        let native = VideoSettings { output: None, ..Default::default() };
        let pad = "pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0:black";
        for encoder in [Encoder::Cpu, Encoder::Nvenc] {
            assert_eq!(scale_options(&native, encoder, Some((2560, 2507))), vec!["-vf".to_string(), pad.to_string()]);
            assert!(scale_options(&native, encoder, Some((2560, 2508))).is_empty());
            assert!(scale_options(&native, encoder, None).is_empty());
        }
        assert_eq!(scale_options(&native, Encoder::Vaapi, Some((2560, 2507))),
            vec!["-vf".to_string(), format!("{pad},format=nv12,hwupload")]);
        assert_eq!(scale_options(&native, Encoder::Vaapi, Some((2560, 2508))),
            vec!["-vf".to_string(), "format=nv12,hwupload".to_string()]);
        let scaled = VideoSettings { output: Some((1280, 720)), ..Default::default() };
        assert_eq!(scale_options(&scaled, Encoder::Cpu, Some((2560, 2507))),
            vec!["-vf".to_string(), "scale=1280:720:flags=bilinear".to_string()]);
    }

    #[test]
    fn fixed_input_arguments_share_production_encoding_options() {
        let spec=FfmpegSpec {program:"ffmpeg".into(),ld_library_path:None,path:None};
        for encoder in [Encoder::Cpu,Encoder::Nvenc,Encoder::Vaapi] {
            for quality in 1..=5 {
                for chroma in [crate::capture_setting::CHROMA_420,crate::capture_setting::CHROMA_444] {
                    let settings=VideoSettings {fps:30,quality,chroma,output:Some((640,360)),..Default::default()};
                    let command=probe_input_command(&spec,std::ffi::OsStr::new("frames/%05d.png"),false,
                        &settings,encoder,17,FfmpegTimingMode::Modern);
                    let args:Vec<_>=command.as_std().get_args().map(|a|a.to_str().unwrap().to_owned()).collect();
                    let expected=encoder_options(&settings,encoder,&gop_frames(30,false).to_string(),None);
                    assert!(args.windows(expected.len()).any(|w|w==expected));
                    let scale=scale_options(&settings,encoder,None);
                    assert!(args.windows(scale.len()).any(|w|w==scale));
                    assert!(args.windows(4).any(|w|w==["-r","30","-i","frames/%05d.png"]));
                    assert!(args.windows(2).any(|w|w==["-frames:v","17"]));
                    assert!(args.windows(4).any(|w|w==["-fps_mode","vfr","-enc_time_base","1/30"]));
                    assert!(!args.iter().any(|a|["x11grab","rawvideo","-stream_loop"].contains(&a.as_str())));
                }
            }
        }
    }

    #[test]
    fn fixed_input_loop_is_an_input_option_and_keeps_paths_literal() {
        let spec=FfmpegSpec {program:"ffmpeg".into(),ld_library_path:None,path:None};
        for input in ["clip.y4m","a clip.mp4","frames/%05d.png"] {
            let command=probe_input_command(&spec,std::ffi::OsStr::new(input),true,&VideoSettings::default(),
                Encoder::Cpu,5,FfmpegTimingMode::Legacy);
            let args:Vec<_>=command.as_std().get_args().map(|a|a.to_str().unwrap()).collect();
            assert!(args.windows(2).any(|w|w==["-i",input]));
            assert!(args.windows(2).any(|w|w==["-stream_loop","-1"]));
            assert!(args.iter().position(|a|*a=="-stream_loop")<args.iter().position(|a|*a=="-i"));
            assert!(args.windows(2).any(|w|w==["-vsync","0"]));
            assert!(!args.contains(&"-vf"));
        }
    }

    #[test]
    fn display_refresh_parsers() {
        let xrandr = "Screen 0: minimum 8 x 8, current 5760 x 2160\nHDMI-1 connected 1920x1080+3840+0 (normal) 0mm x 0mm\n   1920x1080     60.00*+  50.00\nDP-1 connected primary 3840x2160+0+0 (normal) 600mm x 340mm\n   3840x2160     60.00 +  143.98*\n   2560x1440    120.00\n";
        assert_eq!(xrandr_refresh(xrandr), Some(143.98));
        assert_eq!(xrandr_refresh("Screen 0:\nVGA-1 disconnected\nHDMI-1 connected 1920x1080+0+0\n   1920x1080     74.97*+  60.00\n"), Some(74.97));
        assert_eq!(xrandr_refresh("Screen 0:\nHDMI-1 connected\n   1920x1080     60.00 +\n"), None);
        assert_eq!(hyprland_refresh(r#"[{"name":"HDMI-A-1","focused":false,"refreshRate":60.0},{"name":"DP-1","focused":true,"refreshRate":143.856}]"#), Some(143.856));
        assert_eq!(hyprland_refresh("[]"), None);
    }

    #[test]
    fn native_wayland_child_uses_requested_capture_rate() {
        for fps in [5,30,60,90,144] {
            let command=super::wayland_capture_command(std::path::Path::new("uuremote-server"),fps);
            let value=fps.to_string();
            assert!(command.as_std().get_envs().any(|(k,v)|k=="UU_WAYLAND_FPS" && v==Some(std::ffi::OsStr::new(&value))));
        }
    }
    use super::*;
    #[tokio::test]
    async fn frame_budget_spans_queued_sending_and_restarted_encoders() {
        let budget=Arc::new(Semaphore::new(2));
        let (tx,mut rx)=mpsc::channel(4);
        let mut gate=DependencyGate::default();
        for sequence in 1..=2 {
            let permit=budget.clone().acquire_owned().await.unwrap();
            gate.submit(&tx,Arc::new(CompleteFrame { source_generation: 0, source_id: 0,codec:VideoCodec::H264,sequence,completed_at:Instant::now(), stages: None,
                data:vec![0,0,1,5,42].into(),is_new:true,_permit:Some(permit)}));
        }
        let sending=rx.recv().await.unwrap();
        assert_eq!(budget.available_permits(),0);
        let restarted=tokio::spawn(budget.clone().acquire_owned());
        tokio::task::yield_now().await;
        assert!(!restarted.is_finished());
        drop(sending);
        let permit=tokio::time::timeout(Duration::from_secs(1),restarted).await.unwrap().unwrap().unwrap();
        assert_eq!(budget.available_permits(),0);
        drop(rx);
        assert_eq!(budget.available_permits(),1);
        drop(permit);
        assert_eq!(budget.available_permits(),2);
    }
    #[test]
    fn timing_help_requires_both_modern_options() {
        let modern = "  -fps_mode mode  video sync method\n  -enc_time_base ratio  set encoder timebase";
        assert_eq!(timing_mode_from_help(modern), FfmpegTimingMode::Modern);
        assert_eq!(timing_mode_from_help("  -vsync parameter\n"), FfmpegTimingMode::Legacy);
        assert_eq!(timing_mode_from_help("  -fps_mode mode\n"), FfmpegTimingMode::Legacy);
        assert_eq!(timing_mode_from_help("  -enc_time_base ratio\n"), FfmpegTimingMode::Legacy);
        assert_eq!(timing_mode_from_help("  --not-fps_mode-test\n"), FfmpegTimingMode::Legacy);
    }

    #[test]
    fn timing_args_match_ffmpeg_generation() {
        assert_eq!(timing_args(FfmpegTimingMode::Modern, 60),
            vec!["-fps_mode", "vfr", "-enc_time_base", "1/60"]);
        assert_eq!(timing_args(FfmpegTimingMode::Legacy, 30), vec!["-vsync", "0"]);
        assert!(!timing_args(FfmpegTimingMode::Modern, 60).contains(&"-r".to_owned()));
    }

    #[test]
    fn native_unprobed_only_when_x11_inproc_is_eligible() {
        use crate::video_select::{outcome_for_candidate, ProbeFail, ProbeOutcome};
        let exit = ProbeOutcome::Fail(ProbeFail::Exit);
        for kind in [NativeDisplayKind::Wayland, NativeDisplayKind::Portal, NativeDisplayKind::Kms, NativeDisplayKind::None] {
            assert!(!native_engine_eligible(Encoder::Nvenc, kind), "{kind:?}");
            assert_eq!(outcome_for_candidate(exit, native_engine_eligible(Encoder::Nvenc, kind)), exit);
        }
        assert!(!native_engine_eligible(Encoder::Cpu, NativeDisplayKind::X11));
        let x11 = native_engine_eligible(Encoder::Nvenc, NativeDisplayKind::X11);
        let stored = outcome_for_candidate(exit, x11);
        if cfg!(feature = "inproc-av") && native_engine_eligible(Encoder::Nvenc, NativeDisplayKind::X11) {
            assert!(x11);
            assert_eq!(stored, ProbeOutcome::NativeUnprobed);
        } else {
            assert!(!x11);
            assert_eq!(stored, exit);
        }
    }

    #[test]
    fn portal_native_pipeline_only_accepts_vaapi() {
        assert!(!native_engine_eligible(Encoder::Cpu, NativeDisplayKind::Portal));
        assert!(!native_engine_eligible(Encoder::Nvenc, NativeDisplayKind::Portal));
        #[cfg(feature = "inproc-av")]
        assert_eq!(native_engine_eligible(Encoder::Vaapi, NativeDisplayKind::Portal),
            crate::inproc_encoder::selected(Encoder::Vaapi));
        for kind in [NativeDisplayKind::Wayland, NativeDisplayKind::Kms, NativeDisplayKind::None] {
            assert!(!native_engine_eligible(Encoder::Vaapi, kind));
        }
    }

    #[test]
    fn timing_probe_failure_keeps_modern_args() {
        let modern = b"  -fps_mode mode\n  -enc_time_base ratio\n";
        // Legacy is only confirmed from a completed help dump that lacks the options.
        assert_eq!(timing_mode_from_probe(true, b"", b"  -fps_mode mode\n"), FfmpegTimingMode::Legacy);
        // Any probe failure keeps the modern args (-vsync is deprecated on new FFmpeg).
        assert_eq!(timing_mode_from_probe(false, modern, &[]), FfmpegTimingMode::Modern);
        assert_eq!(timing_mode_from_probe(false, &[], &[]), FfmpegTimingMode::Modern);
        assert_eq!(timing_mode_from_probe(true, &[], &[]), FfmpegTimingMode::Modern);
        assert_eq!(timing_mode_from_probe(true, modern, &[]), FfmpegTimingMode::Modern);
    }

    #[tokio::test]
    async fn timing_cache_initializer_runs_once_for_concurrent_requests() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cell = Arc::new(tokio::sync::OnceCell::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let first = cell.clone();
        let first_calls = calls.clone();
        let second = cell.clone();
        let second_calls = calls.clone();
        let (first_mode, second_mode) = tokio::join!(
            async move { *first.get_or_init(|| async {
                first_calls.fetch_add(1, Ordering::SeqCst);
                tokio::task::yield_now().await;
                FfmpegTimingMode::Legacy
            }).await },
            async move { *second.get_or_init(|| async {
                second_calls.fetch_add(1, Ordering::SeqCst);
                tokio::task::yield_now().await;
                FfmpegTimingMode::Modern
            }).await },
        );
        assert_eq!(first_mode, second_mode);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn ffmpeg_specs_separate_executable_environments() {
        let path = FfmpegSpec { program: PathBuf::from("ffmpeg"), ld_library_path: None,
            path: Some(OsString::from("/one")) };
        let other_path = FfmpegSpec { program: PathBuf::from("ffmpeg"), ld_library_path: None,
            path: Some(OsString::from("/two")) };
        let bundled = FfmpegSpec { program: PathBuf::from("/opt/ffmpeg/bin/ffmpeg"),
            ld_library_path: Some(OsString::from("/opt/ffmpeg/lib/x86_64-linux-gnu")), path: None };
        assert_ne!(path, other_path);
        assert_ne!(path, bundled);
    }

    #[test]
    fn x264_buffer_fits_keyframes() {
        // NVENC follows libx264 (#103): one second of the cap within 500-8000 kbit.
        assert_eq!(buffer_kbits(2000, Encoder::Nvenc), 2000);
        assert_eq!(buffer_kbits(300, Encoder::Nvenc), 500);
        assert_eq!(buffer_kbits(30_000, Encoder::Nvenc), 8000);
        assert_eq!(hardware_default_buffer(2000, Encoder::Vaapi, false), 250);
        assert_eq!(hardware_default_buffer(2000, Encoder::Vaapi, true), 2000);
        assert_eq!(hardware_default_buffer(300, Encoder::Vaapi, true), 500);
        assert_eq!(hardware_default_buffer(30_000, Encoder::Vaapi, true), 8000);
        assert_eq!(buffer_kbits(2000, Encoder::Vaapi), if intel_vaapi_present() { 2000 } else { 250 });
        assert_eq!(buffer_kbits(2000, Encoder::Cpu), 2000);
        assert_eq!(buffer_kbits(300, Encoder::Cpu), 500);
        assert_eq!(buffer_kbits(30_000, Encoder::Cpu), 8000);
    }

    #[test]
    fn hw_buffer_env_is_opt_in_and_bounded() {
        assert_eq!(buffer_ms_kbits(30_000, None), None);
        assert_eq!(buffer_ms_kbits(30_000, Some("250")), Some(7500));
        assert_eq!(buffer_ms_kbits(30_000, Some(" 10 ")), Some(300));
        assert_eq!(buffer_ms_kbits(30_000, Some("1000")), Some(30_000));
        // Out of the documented range, empty or unparsable keeps the default buffer.
        for value in ["", "9", "1001", "0", "abc", "-250", "250ms"] {
            assert_eq!(buffer_ms_kbits(30_000, Some(value)), None, "{value}");
        }
        // A tiny cap must not produce a zero-sized buffer.
        assert_eq!(buffer_ms_kbits(1, Some("10")), Some(1));
    }

    #[test]
    fn vaapi_is_explicit_and_upload_follows_scale() {
        assert_eq!(vaapi_filter(None), "format=nv12,hwupload");
        assert_eq!(vaapi_filter(Some((1280,720))), "scale=1280:720:flags=bilinear,format=nv12,hwupload");
        let options = vaapi_options(&VideoSettings::default(), "30");
        for pair in [["-g","30"], ["-bf","0"], ["-async_depth","1"], ["-aud","1"]] {
            assert!(options.windows(2).any(|w| w[0] == pair[0] && w[1] == pair[1]));
        }
        assert!(!options.iter().any(|v| v == "-r" || v == "-pix_fmt"));
    }

    #[tokio::test]
    async fn encoder_restart_stops_old_producer_before_starting_new_chain() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct MarkStopped(Arc<AtomicBool>);
        impl Drop for MarkStopped {
            fn drop(&mut self) { self.0.store(true, Ordering::SeqCst); }
        }
        let stopped = Arc::new(AtomicBool::new(false));
        let old_stopped = stopped.clone();
        let (tx, mut rx) = mpsc::channel(4);
        let old_tx = tx.clone();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let frame = |sequence, idr| Arc::new(CompleteFrame { source_generation: 0, source_id: 0, _permit: None,
            sequence, codec: VideoCodec::H264, completed_at: Instant::now(), stages: None, is_new: true,
            data: vec![0, 0, 1, 9, 240, 0, 0, 1, if idr { 5 } else { 1 }, 42].into(),
        });
        let mut reader = EncoderTask::spawn(async move {
            let _stopped = MarkStopped(old_stopped);
            let mut gate = DependencyGate::default();
            gate.submit(&old_tx, frame(1, true));
            gate.submit(&old_tx, frame(2, false));
            started_tx.send(()).unwrap();
            std::future::pending::<Result<(), String>>().await
        });
        started_rx.await.unwrap();
        let replacement_stopped = stopped.clone();
        reader.restart(async move {
            assert!(replacement_stopped.load(Ordering::SeqCst));
            DependencyGate::default().submit(&tx, frame(3, true));
            Ok(())
        }).await;
        // On this current-thread runtime, abort without awaiting cannot drop the old
        // future before returning here. No sleep or scheduler race is needed.
        assert!(stopped.load(Ordering::SeqCst), "old producer is still alive after restart");
        reader.join().await.unwrap().unwrap();
        for (sequence, idr) in [(1, true), (2, false), (3, true)] {
            let queued = rx.recv().await.unwrap();
            assert_eq!(queued.sequence, sequence);
            assert_eq!(is_independent_frame(&queued.data), idr);
        }
    }
    #[tokio::test]
    async fn encoder_restart_after_join_does_not_poll_the_consumed_handle() {
        let mut reader = EncoderTask::spawn(async { Err("encoder ended".into()) });
        let error = tokio::select! { result = reader.join() => result.unwrap().unwrap_err() };
        assert_eq!(error, "encoder ended");
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        reader.restart(async move {
            started_tx.send(()).unwrap();
            Ok(())
        }).await;
        started_rx.await.unwrap();
        reader.join().await.unwrap().unwrap();
    }
    #[test]
    fn boundaries_accept_complete_idr_and_reject_dependent_frames() {
        let bytes = [0,0,0,1,9,240,0,0,1,7,1,0,0,1,5,42,0,0,1,9,240];
        assert_eq!(aud_offsets(&bytes), vec![0,16]);
        assert!(is_independent_frame(&bytes[..16]));
        assert!(!is_independent_frame(&[0,0,1,9,240,0,0,1,1,42]));
        assert!(!is_independent_frame(&[0,0,1,7,1,0,0,0,1]));
    }
    #[tokio::test]
    async fn bounded_queue_never_sends_broken_prediction_chain_after_overload(){
        let(tx,mut rx)=mpsc::channel(1);
        let mut gate=DependencyGate::default();
        let frame=|sequence,idr|Arc::new(CompleteFrame{source_generation:0,source_id:0,_permit:None,sequence,codec:VideoCodec::H264,completed_at:Instant::now(),stages:None,is_new:true,data:vec![0,0,1,9,240,0,0,1,if idr{5}else{1},42].into()});
        gate.submit(&tx,frame(1,false));assert!(rx.try_recv().is_err()); // no IDR yet
        gate.submit(&tx,frame(2,true));
        gate.submit(&tx,frame(3,false)); // queue full: P3 lost
        assert_eq!(rx.recv().await.unwrap().sequence,2);
        gate.submit(&tx,frame(4,false)); // P4 references lost P3
        assert!(rx.try_recv().is_err());
        gate.submit(&tx,frame(31,true));assert_eq!(rx.recv().await.unwrap().sequence,31);
        gate.submit(&tx,frame(32,false));assert_eq!(rx.recv().await.unwrap().sequence,32);
    }
    #[tokio::test]
    #[ignore = "requires installed FFmpeg with a working HEVC encoder"]
    async fn hevc_capability_probe_initializes_real_encoder() {
        assert!(hevc_available(crate::video_select::selection()).await);
    }
    #[tokio::test]
    async fn hevc_probe_cache_is_keyed_by_encoder_and_ffmpeg_spec() {
        let cache = Mutex::new(HashMap::new());
        let spec = FfmpegSpec { program: PathBuf::from("ffmpeg"), ld_library_path: None, path: None };
        let other = FfmpegSpec { program: PathBuf::from("/opt/ffmpeg/bin/ffmpeg"), ld_library_path: None, path: None };
        let calls = Arc::new(AtomicUsize::new(0));
        let lookup = |spec: &FfmpegSpec, encoder: Encoder, cpu_fallback, result: bool| {
            let cell = hevc_cell(&cache, spec, encoder, cpu_fallback);
            let calls = calls.clone();
            async move { *cell.get_or_init(|| async move { calls.fetch_add(1, Ordering::SeqCst); result }).await }
        };
        assert!(lookup(&spec, Encoder::Cpu, true, true).await);
        assert!(lookup(&spec, Encoder::Cpu, true, false).await);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(!lookup(&spec, Encoder::Nvenc, true, false).await);
        assert!(lookup(&other, Encoder::Cpu, true, true).await);
        assert!(!lookup(&spec, Encoder::Vaapi, false, false).await);
        assert!(lookup(&spec, Encoder::Vaapi, true, true).await);
        assert_eq!(calls.load(Ordering::SeqCst), 5);
    }
    #[test]
    fn vaapi_auto_has_no_software_hevc_fallback() {
        use crate::video_select::{resolve_pair, CodecPref};
        let auto = resolve_pair(Some("vaapi"), None, None, None, false, None);
        assert!(!hevc_cpu_fallback(auto));
        assert!(hevc_cpu_fallback(crate::video_select::Selection { codec_pref: CodecPref::H265, ..auto }));
    }
    #[test]
    fn hevc_annex_b_boundaries_and_irap_use_two_byte_headers() {
        let bytes = [0,0,0,1,70,1,80,0,0,1,64,1,42,0,0,1,38,1,42,0,0,1,70,1,80];
        assert_eq!(au_offsets_for(&bytes, VideoCodec::H265), vec![0,19]);
        assert!(is_independent_frame_for(&bytes[..19], VideoCodec::H265));
        for kind in 16..=21 {
            assert!(is_independent_frame_for(&[0,0,1,kind << 1,1,42], VideoCodec::H265));
        }
        assert!(!is_independent_frame_for(&[0,0,1,2,1,42], VideoCodec::H265));
        assert!(!is_independent_frame_for(&[0,0,1,38], VideoCodec::H265));
        assert!(!is_independent_frame_for(&[0,0,1,38,0,42], VideoCodec::H265));
        assert!(!is_independent_frame_for(&[0,0,1,166,1,42], VideoCodec::H265));
        assert!(!is_independent_frame_for(&[0,0,1,38,1,42,0,0,1,2,1,42], VideoCodec::H265));
    }
    #[test]
    fn hevc_access_units_do_not_depend_on_aud_placement() {
        // VAAPI writes an AUD only at IRAPs: AUD VPS SPS PPS IDR, then one P per picture.
        let vaapi = [0,0,0,1,70,1,0x80, 0,0,0,1,64,1,0x42, 0,0,0,1,66,1,0x42,
            0,0,0,1,68,1,0x42, 0,0,0,1,38,1,0x80, 0,0,0,1,2,1,0x80, 0,0,0,1,2,1,0x80];
        assert_eq!(hevc_au_offsets(&vaapi), vec![0, 35, 42]);
        // x265/nvenc style: an AUD in front of every picture.
        let with_aud = [0,0,0,1,70,1,0x80, 0,0,0,1,64,1,0x42, 0,0,0,1,38,1,0x80,
            0,0,0,1,70,1,0x80, 0,0,0,1,2,1,0x80, 0,0,0,1,70,1,0x80, 0,0,0,1,2,1,0x80];
        assert_eq!(hevc_au_offsets(&with_aud), vec![0, 21, 35]);
        // A picture split over several slices stays one access unit.
        let multi_slice = [0,0,0,1,38,1,0x80, 0,0,0,1,38,1,0x00, 0,0,0,1,2,1,0x80];
        assert_eq!(hevc_au_offsets(&multi_slice), vec![0, 14]);
        // Truncated/invalid NALs must not invent boundaries. An invalid header is skipped, and
        // the first valid NAL after it still opens the first unit.
        assert_eq!(hevc_au_offsets(&[0,0,1,70]), Vec::<usize>::new());
        assert_eq!(hevc_au_offsets(&[0,0,1,128,1,0x80]), Vec::<usize>::new());
        assert_eq!(hevc_au_offsets(&[0,0,1,128,1,0x80, 0,0,1,2,1,0x80]), vec![6]);
        // A suffix SEI (40) after a picture stays in that picture's unit; the next slice opens the next one.
        assert_eq!(hevc_au_offsets(&[0,0,1,0x26,1,0x80, 0,0,1,0x50,1,0x05, 0,0,1,0x02,1,0x80]), vec![0, 12]);
    }
    #[tokio::test]
    async fn hevc_dependency_gate_recovers_only_at_irap_after_overflow() {
        let (tx, mut rx) = mpsc::channel(1);
        let mut gate = DependencyGate::default();
        let frame = |sequence, irap| Arc::new(CompleteFrame { source_generation: 0, source_id: 0, _permit: None, codec: VideoCodec::H265,
            sequence, completed_at: Instant::now(), stages: None, is_new: true, data: vec![0,0,1,if irap { 38 } else { 2 },1,42].into() });
        gate.submit(&tx, frame(1, false));
        assert!(rx.try_recv().is_err());
        gate.submit(&tx, frame(2, true));
        gate.submit(&tx, frame(3, false));
        assert_eq!(rx.recv().await.unwrap().sequence, 2);
        gate.submit(&tx, frame(4, false));
        assert!(rx.try_recv().is_err());
        gate.submit(&tx, frame(5, true));
        assert_eq!(rx.recv().await.unwrap().sequence, 5);
    }
    #[test]
    fn hevc_options_keep_420_low_latency_and_existing_rate_policy() {
        let settings = VideoSettings { codec: VideoCodec::H265, ..Default::default() };
        let cpu = cpu_hevc_options(&settings, "30");
        // Auto quality now caps at 8 Mbit/s instead of the old 30M VBV fallback.
        for pair in [["-c:v", "libx265"], ["-profile:v", "main"], ["-pix_fmt", "yuv420p"],
            ["-bf", "0"], ["-bufsize", "8000k"]] {
            assert!(cpu.windows(2).any(|window| window == pair));
        }
        let params = x265_params("30");
        for option in ["aud=1", "repeat-headers=1", "bframes=0", "rc-lookahead=0", "keyint=30", "min-keyint=30"] {
            assert!(params.split(':').any(|value| value == option));
        }
        let vaapi = vaapi_options(&settings, "30");
        for pair in [["-c:v", "hevc_vaapi"], ["-profile:v", "main"], ["-bf", "0"], ["-bufsize", if intel_vaapi_present() { "8000k" } else { "500k" }]] {
            assert!(vaapi.windows(2).any(|window| window == pair));
        }
        // hevc_vaapi with -aud drops every non-IRAP picture, so H.265 must not ask for AUDs.
        assert!(!vaapi.iter().any(|option| option == "-aud"));
        assert_eq!(Encoder::Nvenc.name_for(VideoCodec::H265), "hevc_nvenc");
        assert_eq!(Encoder::Cpu.name_for(VideoCodec::H264), "libx264");
    }
    #[test]
    fn nvenc_idr_with_parameter_sets_is_independent(){
        // AUD, SPS, PPS, IDR slice as h264_nvenc emits every GOP (verified on the 3090).
        let idr=[0,0,0,1,9,16,0,0,0,1,7,66,0,0,0,1,8,206,0,0,1,5,136];
        assert!(is_independent_frame(&idr));
        assert!(!is_independent_frame(&[0,0,0,1,9,48,0,0,1,1,154]));
    }
    #[cfg(feature = "inproc-av")]
    #[test]
    fn inproc_fallback_needs_a_live_stream_and_a_stable_root() {
        assert!(inproc_fallback_allowed(true, false, None));
        // Not an in-process candidate: the FFmpeg child failed for another reason, so retrying is moot.
        assert!(!inproc_fallback_allowed(false, false, None));
        // The viewer already dropped the stream.
        assert!(!inproc_fallback_allowed(true, true, None));
        // A resized X11 root fails x11grab for every encoder; the stream restarts capture instead.
        assert!(!inproc_fallback_allowed(true, false, Some((1920, 1080))));
    }
    #[cfg(feature = "inproc-av")]
    #[test]
    fn inproc_config_tracks_network_fps_and_restores_nominal_rate() {
        let mut settings = VideoSettings { fps: 60, ..Default::default() };
        let override_seconds = std::env::var("UU_VIDEO_GOP_SECONDS").ok();
        for (net_fps, fps) in [(None, 60), (Some(20), 20), (None, 60), (Some(90), 60)] {
            settings.net_fps = net_fps;
            for encoder in [Encoder::Cpu, Encoder::Nvenc, Encoder::Vaapi] {
                let config = inproc_config(&settings, encoder, (1920, 1080), ":0".into(), None);
                assert_eq!(config.fps, fps);
                assert_eq!(config.gop, gop_frames_with_override(fps, encoder != Encoder::Cpu, override_seconds.as_deref()) as u32);
                assert_eq!((config.cpu, config.vaapi), (encoder == Encoder::Cpu, encoder == Encoder::Vaapi));
                assert_eq!(settings.fps, 60); // The viewer's nominal setting is never rewritten.
            }
        }
    }
    #[cfg(feature = "inproc-av")]
    #[test]
    fn inproc_x264_matches_ffmpeg_effective_rate_control() {
        use crate::capture_setting::{QUALITY_GENERAL, QUALITY_BLURAY, QUALITY_CUSTOM};
        for (settings, cap, target, buffer) in [
            (VideoSettings::default(), 8_000, 6_000, 8_000),
            (VideoSettings { quality: QUALITY_GENERAL, ..Default::default() }, 2_000, 1_500, 2_000),
            (VideoSettings { net_kbps: Some(1_500), ..Default::default() }, 1_500, 1_125, 1_500),
            (VideoSettings { quality: QUALITY_BLURAY, net_kbps: Some(3_000), ..Default::default() }, 3_000, 2_250, 3_000),
            (VideoSettings { quality: QUALITY_CUSTOM, custom_bps: 0, ..Default::default() }, 8_000, 6_000, 8_000),
        ] {
            let rate = inproc_rate_control(&settings, Encoder::Cpu);
            assert!(rate.abr);
            assert_eq!((rate.target_bps, rate.max_bps, rate.buffer_bits),
                (i64::from(target) * 1000, i64::from(cap) * 1000, i64::from(buffer) * 1000));
            let options = encoder_options(&settings, Encoder::Cpu, "30", None);
            for (flag, value) in [("-b:v", target), ("-maxrate", cap), ("-bufsize", buffer)] {
                assert!(options.windows(2).any(|pair| pair[0] == flag && pair[1] == format!("{value}k")));
            }
            assert!(!options.iter().any(|arg| arg == "-crf"));
        }
    }
}


#[cfg(test)]
mod screen_frame_tests {
    use super::*;
    #[test]
    fn source_restart_rejects_queued_frames_even_with_same_screen_and_codec() {
        let frame=CompleteFrame {source_id:0,source_generation:7,codec:VideoCodec::H264,sequence:1,completed_at:Instant::now(),stages:None,data:vec![].into(),is_new:true,_permit:None};
        let mut settings=VideoSettings {source_id:0,source_generation:7,..Default::default()};
        assert!(frame.matches(&settings));
        settings.source_generation=9;assert!(!frame.matches(&settings));
        settings.source_generation=7;settings.source_id=1;assert!(!frame.matches(&settings));
        settings.source_id=0;settings.codec=VideoCodec::H265;assert!(!frame.matches(&settings));
    }
}
