//! In-process X11 capture (XDamage + XShm) and NVENC encoding through the NVIDIA driver.
//! With UU_VIDEO_ENCODER=vaapi, H.264 / HEVC go through VAAPI instead: a DRI3 DMA-BUF of the root window is
//! imported as a VA surface and converted/scaled by VPP, so the CPU never touches the pixels (XShm upload
//! when DRI3 is unavailable).
//! Portal sessions can instead upload their existing BGRA frames, sharing the same GPU VPP and encoder.
//! When capture and encoder sizes match, the XShm buffer is registered as CUDA pinned memory and
//! NVENC reads it by DMA, so there is no host-to-device copy (the X server still writes XShm).

use std::collections::VecDeque;
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

use crate::damage_capture::DamageCapture;

#[repr(C)]
struct NvencEngineOpaque {
    _private: [u8; 0],
}

#[repr(C)]
struct NvencConfigFFI {
    width: u32,
    height: u32,
    fps: u32,
    gop: u32,
    cq: u32,
    target_bps: i64,
    max_bps: i64,
    buffer_bits: i64,
    is_hevc: libc::c_int,
    chroma_444: libc::c_int,
}

#[repr(C)]
struct VaapiEngineOpaque {
    _private: [u8; 0],
}

#[repr(C)]
struct VaapiConfigFFI {
    width: u32,
    height: u32,
    cap_width: u32,
    cap_height: u32,
    fps: u32,
    gop: u32,
    target_bps: i64,
    max_bps: i64,
    buffer_bits: i64,
    is_hevc: libc::c_int,
    device: *const libc::c_char,
}

#[repr(C)]
struct Dri3CaptureOpaque {
    _private: [u8; 0],
}

#[repr(C)]
struct X264cEngineOpaque {
    _private: [u8; 0],
}

#[repr(C)]
struct X264cConfigFFI {
    width: u32,
    height: u32,
    fps: u32,
    gop: u32,
    cq: u32,
    abr: u32,
    target_bps: i64,
    max_bps: i64,
    buffer_bits: i64,
}

extern "C" {
    fn nvenc_create(config: *const NvencConfigFFI) -> *mut NvencEngineOpaque;
    fn nvenc_register_host_buffer(
        engine: *mut NvencEngineOpaque,
        host_ptr: *mut libc::c_void,
        size: usize,
    ) -> libc::c_int;
    fn nvenc_encode_frame(
        engine: *mut NvencEngineOpaque,
        input_argb: *const u8,
        pitch: u32,
        force_idr: libc::c_int,
        out_data: *mut *const u8,
        out_len: *mut u32,
    ) -> libc::c_int;
    fn nvenc_destroy(engine: *mut NvencEngineOpaque);

    fn vaapi_create(config: *const VaapiConfigFFI) -> *mut VaapiEngineOpaque;
    fn vaapi_can_update_rate(engine: *const VaapiEngineOpaque) -> libc::c_int;
    fn vaapi_update_rate(engine: *mut VaapiEngineOpaque, fps:u32, gop:u32,
        target_bps:i64, max_bps:i64, buffer_bits:i64) -> libc::c_int;
    fn vaapi_update_content_rate(engine: *mut VaapiEngineOpaque, fps: u32, idle: libc::c_int) -> libc::c_int;
    fn vaapi_encode_frame_cached(engine: *mut VaapiEngineOpaque, force_idr: libc::c_int,
        input_changed: libc::c_int, out_data: *mut *const u8, out_len: *mut u32) -> libc::c_int;
    fn vaapi_import_dma_buffer(engine: *mut VaapiEngineOpaque, dma_fd: libc::c_int, stride: u32) -> libc::c_int;
    fn vaapi_import_frame(engine: *mut VaapiEngineOpaque, frame: *const crate::portal::DmaFrame) -> libc::c_int;
    fn vaapi_upload_host_buffer(engine: *mut VaapiEngineOpaque, host_ptr: *const u8, pitch: u32) -> libc::c_int;
    fn vaapi_encode_frame(
        engine: *mut VaapiEngineOpaque,
        force_idr: libc::c_int,
        out_data: *mut *const u8,
        out_len: *mut u32,
    ) -> libc::c_int;
    fn vaapi_destroy(engine: *mut VaapiEngineOpaque);

    fn dri3_capture_create(display_name: *const libc::c_char, width: u32, height: u32) -> *mut Dri3CaptureOpaque;
    fn dri3_capture_blit(cap: *mut Dri3CaptureOpaque, force_full: libc::c_int, copied_pixels: *mut u64) -> libc::c_int;
    fn dri3_capture_wait_damage(cap: *mut Dri3CaptureOpaque, timeout_ms: libc::c_int) -> libc::c_int;
    fn dri3_capture_get_dma_fd(cap: *mut Dri3CaptureOpaque) -> libc::c_int;
    fn dri3_capture_get_stride(cap: *mut Dri3CaptureOpaque) -> u32;
    fn dri3_capture_destroy(cap: *mut Dri3CaptureOpaque);

    fn x264c_create(config: *const X264cConfigFFI, error: *mut libc::c_int) -> *mut X264cEngineOpaque;
    fn x264c_convert_bgrx_i420(src: *const u8, pitch: u32, y: *mut u8, u: *mut u8, v: *mut u8,
                               width: libc::c_int, height: libc::c_int);
    fn x264c_convert_row_pair(top: *const u8, bottom: *const u8, y_top: *mut u8, y_bottom: *mut u8,
                              u: *mut u8, v: *mut u8, width: libc::c_int);
    fn x264c_encode_i420(
        engine: *mut X264cEngineOpaque,
        y: *const u8,
        u: *const u8,
        v: *const u8,
        force_idr: libc::c_int,
        out_data: *mut *const u8,
        out_len: *mut u32,
    ) -> libc::c_int;
    fn x264c_destroy(engine: *mut X264cEngineOpaque);
}

struct SafeNvencEngine(*mut NvencEngineOpaque);

unsafe impl Send for SafeNvencEngine {}

impl Drop for SafeNvencEngine {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { nvenc_destroy(self.0) };
            self.0 = std::ptr::null_mut();
        }
    }
}

struct SafeVaapiEngine(*mut VaapiEngineOpaque);
unsafe impl Send for SafeVaapiEngine {}
impl Drop for SafeVaapiEngine {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { vaapi_destroy(self.0) };
            self.0 = std::ptr::null_mut();
        }
    }
}

struct SafeDri3Capture(*mut Dri3CaptureOpaque);
unsafe impl Send for SafeDri3Capture {}
impl Drop for SafeDri3Capture {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { dri3_capture_destroy(self.0) };
            self.0 = std::ptr::null_mut();
        }
    }
}

struct SafeX264Engine(*mut X264cEngineOpaque);
unsafe impl Send for SafeX264Engine {}
impl Drop for SafeX264Engine {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { x264c_destroy(self.0) };
            self.0 = std::ptr::null_mut();
        }
    }
}

#[derive(Clone)]
pub struct Config {
    pub portal: Option<Arc<crate::portal::PortalSession>>,
    pub display: String,
    pub input: (u32, u32),
    pub output: Option<(u32, u32)>,
    pub fps: u32,
    pub gop: u32,
    pub cq: u32,
    /// Effective cap: x264 uses ABR + VBV, including Auto and governor reductions.
    pub abr: bool,
    pub target_bps: i64,
    pub max_bps: i64,
    pub buffer_bits: i64,
    pub codec: crate::capture_setting::VideoCodec,
    /// ChromaFormat (capture_setting::CHROMA_444 = 4:4:4).
    pub chroma: u64,
    /// UU_VIDEO_ENCODER=vaapi: the VAAPI engine (H.264 / HEVC Main) instead of NVENC.
    pub vaapi: bool,
    /// Encoder::Cpu with H.264 on X11: the in-process libx264 engine (no FFmpeg child).
    pub cpu: bool,
    /// Active live Wayland `(source_id, source_generation)` when using shared native DMA-BUF capture.
    pub wayland_source: Option<(usize, u64)>,
}

pub fn disabled() -> bool {
    std::env::var("UU_VIDEO_PIPELINE").is_ok_and(|v| v == "process")
}

pub fn damage_enabled() -> bool {
    std::env::var("UU_CAPTURE").map_or(true, |v| v != "grab")
}

pub fn selected(encoder: crate::video::Encoder) -> bool {
    matches!(encoder, crate::video::Encoder::Nvenc | crate::video::Encoder::Vaapi) && damage_enabled() && !disabled() && crate::config::ffmpeg_root().is_none()
}

/// One encoder thread per stream. Aborting the reader only asks the blocking thread to stop at its
/// next wake-up, so a restart waits here until the previous NVENC session and XShm are released.
/// The key is the stream's IDR flag, which survives encoder restarts.
pub async fn stream_slot(stream: &Arc<AtomicBool>) -> tokio::sync::OwnedMutexGuard<()> {
    type Slots = Vec<(std::sync::Weak<AtomicBool>, Arc<tokio::sync::Mutex<()>>)>;
    static SLOTS: std::sync::Mutex<Slots> = std::sync::Mutex::new(Vec::new());
    let slot = {
        let mut slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
        slots.retain(|(key, _)| key.strong_count() > 0);
        match slots.iter().find(|(key, _)| std::ptr::eq(key.as_ptr(), Arc::as_ptr(stream))) {
            Some((_, slot)) => slot.clone(),
            None => {
                let slot = Arc::new(tokio::sync::Mutex::new(()));
                slots.push((Arc::downgrade(stream), slot.clone()));
                slot
            }
        }
    };
    slot.lock_owned().await
}

pub struct EncodedUnit {
    pub data: Vec<u8>,
    pub permit: OwnedSemaphorePermit,
    pub completed_at: Instant,
    pub is_new: bool,
    pub stages: Option<crate::video::FrameStages>,
}

fn acquire(
    budget: &Arc<Semaphore>,
    units: &mpsc::Sender<EncodedUnit>,
    handle: &tokio::runtime::Handle,
) -> Option<OwnedSemaphorePermit> {
    handle.block_on(async {
        tokio::select! {
            permit = budget.clone().acquire_owned() => permit.ok(),
            _ = units.closed() => None,
        }
    })
}

/// Calibrated against official GameViewer (WebRTC-PcFactoryDefaultBitrates/min:300):
/// 50–65 ms (~15–20 FPS) generates ~200–300 Kbps idle keepalive traffic, safely above
/// the 200 Kbps starvation threshold, preventing client watchdog "network freeze" warnings
/// while keeping host idle CPU/GPU load near zero.
fn random_keepalive(seed: &mut u32) -> Duration {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    Duration::from_millis(50 + u64::from(*seed % 16))
}

// Advance from the actual capture start, not from encode completion plus
// another interval. A slow capture can consume an entire frame budget; do not
// add a second budget or catch up with a burst of queued frames.
fn next_capture_tick(start:Instant, interval:Duration, completed:Instant)->Instant {
    (start+interval).max(completed)
}

// X11 native Intel HEVC: use actual output cadence for idle RC while preserving
// the viewer's nominal FPS/cap. Bound GOP by wall time rather than frame count.
struct DesktopActivity {
    fps: u32,
    rc_fps: u32,
    last_change: Instant,
    last_idr: Option<Instant>,
    window: Instant,
    frames: u32,
    observed: u32,
    idle: bool,
}
impl DesktopActivity {
    fn new(fps: u32, now: Instant) -> Self {
        Self { fps, rc_fps: fps, last_change: now, last_idr: None, window: now,
            frames: 0, observed: fps, idle: false }
    }
    fn set_nominal(&mut self, fps: u32, now: Instant) {
        if self.fps == fps { return; }
        self.fps = fps;
        self.rc_fps = fps;
        self.window = now;
        self.frames = 0;
        self.observed = fps;
    }
    fn before_frame(&mut self, now: Instant, changed: bool) -> (Option<u32>, bool) {
        if changed { self.last_change = now; }
        let idle = now.saturating_duration_since(self.last_change) >= Duration::from_secs(2);
        let elapsed = now.saturating_duration_since(self.window);
        if elapsed >= Duration::from_secs(2) {
            self.observed = ((self.frames as f64 / elapsed.as_secs_f64()).round() as u32).clamp(1, self.fps);
            self.window = now;
            self.frames = 0;
        }
        let desired = if idle { self.observed.max(self.fps.min(5)) } else { self.fps };
        let changed_mode = idle != self.idle;
        self.idle = idle;
        let update = (changed_mode ||
            self.rc_fps.abs_diff(desired) >= (self.rc_fps / 10).max(2))
            .then(|| { self.rc_fps = desired; desired });
        let period = Duration::from_secs(if idle { 6 } else { 2 });
        let keyframe = self.last_idr.is_none_or(|last| now.saturating_duration_since(last) >= period);
        (update, keyframe)
    }
    fn sent(&mut self, now: Instant, keyframe: bool) {
        self.frames += 1;
        if keyframe { self.last_idr = Some(now); }
    }
}

#[cfg(test)]
mod desktop_activity_tests {
    use super::*;
    #[test]
    fn capture_budget_does_not_wait_twice_after_slow_encode() {
        let t=Instant::now();
        let interval=Duration::from_millis(16);
        assert_eq!(next_capture_tick(t,interval,t+Duration::from_millis(8)),t+interval);
        assert_eq!(next_capture_tick(t,interval,t+Duration::from_millis(20)),t+Duration::from_millis(20));
    }
    #[test]
    fn idle_observed_cadence_and_bounded_keyframes() {
        let start = Instant::now();
        let mut policy = DesktopActivity::new(30, start);
        assert_eq!(policy.before_frame(start, true), (None, true));
        policy.sent(start, true);
        for i in 1..40 {
            let t = start + Duration::from_millis(i * 50);
            assert_eq!(policy.before_frame(t, false), (None, false));
            policy.sent(t, false);
        }
        let idle = start + Duration::from_secs(2);
        assert_eq!(policy.before_frame(idle, false), (Some(20), false));
        policy.sent(idle, false);
        let t = start + Duration::from_secs(6);
        assert!(policy.before_frame(t, false).1);
        policy.sent(t, true);
        let motion = t + Duration::from_millis(100);
        assert_eq!(policy.before_frame(motion, true), (Some(30), false));
        policy.sent(motion, false);
        assert!(policy.before_frame(t + Duration::from_secs(2), true).1);
    }
    #[test]
    fn nominal_reduction_and_manual_recovery_remain_bounded() {
        let t = Instant::now();
        let mut policy = DesktopActivity::new(60, t);
        policy.set_nominal(8, t);
        policy.sent(t, true);
        assert_eq!(policy.before_frame(t + Duration::from_secs(2), false).0, Some(5));
        assert_eq!(policy.before_frame(t + Duration::from_secs(2), true).0, Some(8));
        policy.set_nominal(30, t + Duration::from_secs(3));
        assert_eq!(policy.rc_fps, 30);
    }
}

pub fn run(
    config: Config,
    units: mpsc::Sender<EncodedUnit>,
    stop: Arc<AtomicBool>,
    idr: Arc<AtomicBool>,
    budget: Arc<Semaphore>,
) -> Result<(), String> {
    run_controlled(config, units, stop, idr, budget, None)
}

pub(crate) fn run_controlled(
    config: Config,
    units: mpsc::Sender<EncodedUnit>,
    stop: Arc<AtomicBool>,
    idr: Arc<AtomicBool>,
    budget: Arc<Semaphore>,
    hot: Option<Arc<crate::video::HotRateControl>>,
) -> Result<(), String> {
    if config.vaapi {
        run_vaapi(config, units, stop, idr, budget, hot)
    } else if config.cpu {
        run_x264(config, units, stop, idr, budget)
    } else {
        run_nvenc(config, units, stop, idr, budget)
    }
}

/// x264c_create reports why it failed; the message carries the reason, never a library path.
fn x264c_error(code: libc::c_int) -> &'static str {
    match code {
        1 => "libx264.so could not be dlopen'ed",
        2 => "libx264 lacks the compile-time X264_BUILD symbols (x264.h / library mismatch)",
        3 => "x264 encoder setup failed",
        _ => "unknown failure",
    }
}

/// One produced I420 frame waiting for the encoder thread.
struct QueuedFrame {
    planes: Planes,
    force_idr: libc::c_int,
    is_new: bool,
    permit: OwnedSemaphorePermit,
    /// Capture start → encoder finished, for the latency statistic (monotonic Instants only).
    captured_at: Instant,
    capture_us: u32,
    convert_us: u32,
}

fn elapsed_us(since: Instant) -> u32 { u32::try_from(since.elapsed().as_micros()).unwrap_or(u32::MAX) }

/// A frame handed to the encoder side, or the frame back when that side is already gone.
enum PushOutcome {
    /// Stored; a superseded frame is returned so its plane buffer can be recycled.
    Stored(Option<QueuedFrame>),
    Closed(QueuedFrame),
}

/// Depth-1 hand-off to the encoder. The producer waits for a free plane buffer, so the slot is
/// normally empty and a frame goes straight through; when the encoder is briefly behind, the
/// newest frame replaces the waiting one and the old plane buffer goes back to the pool.
struct FrameQueue {
    state: std::sync::Mutex<(Option<QueuedFrame>, bool)>,
    cv: std::sync::Condvar,
}

impl FrameQueue {
    fn new() -> Self {
        Self { state: std::sync::Mutex::new((None, false)), cv: std::sync::Condvar::new() }
    }

    fn push(&self, frame: QueuedFrame) -> PushOutcome {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.1 {
            return PushOutcome::Closed(frame);
        }
        let old = state.0.replace(frame);
        drop(state);
        self.cv.notify_one();
        PushOutcome::Stored(old)
    }

    fn take(&self) -> Option<QueuedFrame> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(frame) = state.0.take() {
                return Some(frame);
            }
            if state.1 {
                return None;
            }
            state = self.cv.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.1 = true;
        drop(state);
        self.cv.notify_all();
    }
}

/// Closes the queue when a pipeline thread unwinds, so a panic cannot leave its peer waiting.
struct CloseOnDrop<'a>(&'a FrameQueue);
impl Drop for CloseOnDrop<'_> {
    fn drop(&mut self) { self.0.close(); }
}

/// Double-buffered I420 planes shared by the capture and encoder threads. x264 copies the input
/// picture during encoder_encode, so the encoder returns its buffer right after encoding.
struct PlanePool {
    state: std::sync::Mutex<(Vec<Planes>, usize)>,
    cv: std::sync::Condvar,
    max: usize,
}

impl PlanePool {
    fn new(max: usize) -> Self {
        Self { state: std::sync::Mutex::new((Vec::new(), 0)), cv: std::sync::Condvar::new(), max }
    }

    /// Waits for a free plane buffer; None when `stop` is set while waiting.
    fn take(&self, w: u32, h: u32, stop: &AtomicBool) -> Option<Planes> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(planes) = state.0.pop() {
                return Some(planes);
            }
            if state.1 < self.max {
                state.1 += 1;
                drop(state);
                return Some(Planes::new(w, h));
            }
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            state = self.cv.wait_timeout(state, Duration::from_millis(20)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn give(&self, planes: Planes) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.0.push(planes);
        drop(state);
        self.cv.notify_one();
    }
}

/// In-process libx264 (H.264 only): XShm -> I420 on the CPU -> x264 in a dlopen'ed libx264.
/// Capture/scale/convert and encode run on two threads with a depth-1 hand-off, so their serial
/// per-frame work overlaps instead of adding up; the keepalive/budget/IDR policy is unchanged.
fn run_x264(
    config: Config,
    units: mpsc::Sender<EncodedUnit>,
    stop: Arc<AtomicBool>,
    idr: Arc<AtomicBool>,
    budget: Arc<Semaphore>,
) -> Result<(), String> {
    let (width0, height0) = config.output.unwrap_or(config.input);
    let (width, height) = (width0 + width0 % 2, height0 + height0 % 2);
    log::info!(
        "Initializing Native In-Process x264: {}x{}, {} fps, GOP {}, CQ {}",
        width,
        height,
        config.fps,
        config.gop,
        config.cq
    );
    // Fail before spawning anything, so read_encoder_cpu can fall back to the FFmpeg child
    // immediately (a missing libx264.so or X264_BUILD mismatch is not a stream error).
    let ffi_cfg = X264cConfigFFI {
        width,
        height,
        fps: config.fps,
        gop: config.gop,
        cq: config.cq,
        abr: u32::from(config.abr),
        target_bps: config.target_bps,
        max_bps: config.max_bps,
        buffer_bits: config.buffer_bits,
    };
    let mut reason = 0;
    let raw_engine = unsafe { x264c_create(&ffi_cfg, &mut reason) };
    if raw_engine.is_null() {
        return Err(format!("Failed to create native x264 engine: {}", x264c_error(reason)));
    }
    let engine = SafeX264Engine(raw_engine);
    let handle = tokio::runtime::Handle::current();
    let queue = Arc::new(FrameQueue::new());
    let pool = Arc::new(PlanePool::new(2));
    let producer = {
        let (config, queue, pool, units, stop, idr, budget, handle) = (
            config.clone(), queue.clone(), pool.clone(), units.clone(), stop.clone(),
            idr.clone(), budget.clone(), handle.clone(),
        );
        std::thread::Builder::new().name("x264-capture".into())
            .spawn(move || produce_x264(config, queue, pool, units, stop, idr, budget, handle, width, height))
            .map_err(|e| format!("x264 capture thread: {e}"))?
    };
    let encoder = {
        let (config, queue, pool, units, stop) = (config, queue.clone(), pool.clone(), units, stop.clone());
        let engine = engine;
        std::thread::Builder::new().name("x264-encode".into())
            .spawn(move || encode_x264(config, engine, queue, pool, units, stop, width, height))
    };
    let encoder = match encoder {
        Ok(thread) => thread,
        Err(e) => {
            stop.store(true, Ordering::Relaxed);
            queue.close();
            let _ = producer.join();
            return Err(format!("x264 encoder thread: {e}"));
        }
    };
    let encoder = encoder.join().unwrap_or_else(|_| Err("x264 encoder thread panicked".into()));
    if encoder.is_err() {
        // The capture thread checks `stop` and pushes into a closed queue; wake it before joining.
        stop.store(true, Ordering::Relaxed);
        queue.close();
    }
    let producer = producer.join().unwrap_or_else(|_| Err("x264 capture thread panicked".into()));
    encoder.and(producer)
}

fn produce_x264(
    config: Config, queue: Arc<FrameQueue>, pool: Arc<PlanePool>, units: mpsc::Sender<EncodedUnit>,
    stop: Arc<AtomicBool>, idr: Arc<AtomicBool>, budget: Arc<Semaphore>, handle: tokio::runtime::Handle,
    width: u32, height: u32,
) -> Result<(), String> {
    let _close_on_drop = CloseOnDrop(&queue);
    produce_x264_inner(&config, &queue, &pool, &units, &stop, &idr, &budget, &handle, width, height)
}

#[allow(clippy::too_many_arguments)]
fn produce_x264_inner(
    config: &Config, queue: &FrameQueue, pool: &PlanePool, units: &mpsc::Sender<EncodedUnit>,
    stop: &AtomicBool, idr: &AtomicBool, budget: &Arc<Semaphore>, handle: &tokio::runtime::Handle,
    width: u32, height: u32,
) -> Result<(), String> {
    let mut capture = DamageCapture::open(&config.display)
        .map_err(|e| format!("DamageCapture::open failed on {}: {e}", config.display))?;
    let (cap_width, cap_height) = capture.size();
    if cap_width != width || cap_height != height {
        log::info!(
            "Capture size ({}x{}) != encoder size ({}x{}): {} on the CPU before x264",
            cap_width,
            cap_height,
            width,
            height,
            if config.output.is_some() { "bilinear scaling" } else { "padding" }
        );
    }
    let bytes_per_line = cap_width as usize * 4;
    let frame_interval = Duration::from_nanos(1_000_000_000 / u64::from(config.fps));
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.subsec_nanos())
        | 1;
    let mut keepalive = random_keepalive(&mut seed);
    let mut dirty = true;
    let mut next_tick = Instant::now();
    let mut last_send = Instant::now();
    let mut frame_buf = Vec::new();
    let locked = crate::session_lock::watch_locked();
    let mut last_locked = *locked.borrow();
    // An IDR request or dirty mark on a frame that gets superseded before encoding is forwarded to the next one.
    let mut pending_idr = false;
    let mut pending_new = false;

    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let deadline = if dirty { next_tick } else { last_send + keepalive };
        let wait = deadline.saturating_duration_since(Instant::now());
        if capture.wait(wait.max(Duration::from_millis(1)))? {
            dirty = true;
        }
        let now = Instant::now();
        if dirty && now < next_tick {
            continue;
        }
        if !dirty && now < last_send + keepalive {
            continue;
        }
        let Some(permit) = acquire(budget, units, handle) else {
            return Ok(());
        };
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        dirty |= capture.wait(Duration::ZERO)?;
        let state = *locked.borrow();
        if state != last_locked {
            dirty = true;
            last_locked = state;
        }
        let force_idr = if idr.swap(false, Ordering::AcqRel) || pending_idr {
            pending_idr = false;
            1
        } else {
            0
        };
        // Keepalive frames re-encode the current screen contents as a tiny P-frame.
        let Some(mut planes) = pool.take(width, height, stop) else {
            return Ok(());
        };
        let captured_at = Instant::now();
        let source = capture.capture()?;
        let capture_us = elapsed_us(captured_at);
        let convert_started = Instant::now();
        if cap_width == width && cap_height == height {
            unsafe {
                x264c_convert_bgrx_i420(source.as_ptr(), bytes_per_line as u32, planes.y.as_mut_ptr(),
                                        planes.u.as_mut_ptr(), planes.v.as_mut_ptr(),
                                        width as libc::c_int, height as libc::c_int);
            }
        } else if config.output.is_some() {
            scale_convert_bgrx_i420(source, cap_width, cap_height, &mut planes.y, &mut planes.u, &mut planes.v, width, height);
        } else {
            frame_buf.resize(width as usize * height as usize * 4, 0);
            pad_argb32(source, cap_width, cap_height, &mut frame_buf, width, height);
            unsafe {
                x264c_convert_bgrx_i420(frame_buf.as_ptr(), width * 4, planes.y.as_mut_ptr(),
                                        planes.u.as_mut_ptr(), planes.v.as_mut_ptr(),
                                        width as libc::c_int, height as libc::c_int);
            }
        }
        let convert_us = elapsed_us(convert_started);

        let is_new = dirty || std::mem::take(&mut pending_new);
        let frame = QueuedFrame { planes, force_idr, is_new, permit, captured_at, capture_us, convert_us };
        match queue.push(frame) {
            PushOutcome::Stored(old) => {
                if let Some(old) = old {
                    if old.force_idr != 0 {
                        pending_idr = true;
                    }
                    if old.is_new {
                        pending_new = true;
                    }
                    pool.give(old.planes);
                }
            }
            PushOutcome::Closed(frame) => {
                pool.give(frame.planes);
                return Ok(());
            }
        }

        let now = Instant::now();
        if dirty {
            let next = next_tick + frame_interval;
            next_tick = if next > now {
                next
            } else {
                now + frame_interval
            };
            dirty = false;
        }
        last_send = now;
        keepalive = random_keepalive(&mut seed);
    }
}

/// Mean of a per-window microsecond sum in milliseconds; an empty window is zero.
fn window_mean_ms(sum_us: u64, window_frames: u64) -> f64 {
    if window_frames == 0 { 0.0 } else { sum_us as f64 / window_frames as f64 / 1000.0 }
}

fn encode_x264(
    config: Config, engine: SafeX264Engine, queue: Arc<FrameQueue>, pool: Arc<PlanePool>,
    units: mpsc::Sender<EncodedUnit>, stop: Arc<AtomicBool>, width: u32, height: u32,
) -> Result<(), String> {
    let _close_on_drop = CloseOnDrop(&queue);
    let result = encode_x264_inner(&config, &engine, &queue, &pool, &units, &stop, width, height);
    // Any encoder exit must also stop the capture side, otherwise the session hangs in run_x264.
    stop.store(true, Ordering::Relaxed);
    result
}

fn encode_x264_inner(
    config: &Config, engine: &SafeX264Engine, queue: &FrameQueue, pool: &PlanePool,
    units: &mpsc::Sender<EncodedUnit>, stop: &AtomicBool, width: u32, height: u32,
) -> Result<(), String> {

    // Stage means and the end-to-end latency median over one statistic window (2 s at 60 fps).
    const STATS_FRAMES: u64 = 120;
    let (mut window_frames, mut capture_sum, mut convert_sum, mut encode_sum) = (0u64, 0u64, 0u64, 0u64);
    let mut latencies: Vec<u32> = Vec::with_capacity(STATS_FRAMES as usize);
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let Some(frame) = queue.take() else {
            return Ok(());
        };
        let mut out_data: *const u8 = std::ptr::null();
        let mut out_len: u32 = 0;
        let encode_started = Instant::now();
        let res = unsafe {
            x264c_encode_i420(engine.0, frame.planes.y.as_ptr(), frame.planes.u.as_ptr(),
                              frame.planes.v.as_ptr(), frame.force_idr, &mut out_data, &mut out_len)
        };
        let encode_us = elapsed_us(encode_started);
        // x264 copied the input picture during encoder_encode; hand the buffer back immediately.
        pool.give(frame.planes);
        if res != 0 {
            return Err(format!("x264c_encode_i420 failed with error {res}"));
        }
        if out_len > 0 && !out_data.is_null() {
            let data = unsafe { std::slice::from_raw_parts(out_data, out_len as usize) }.to_vec();
            let completed_at = Instant::now();
            window_frames += 1;
            capture_sum += u64::from(frame.capture_us);
            convert_sum += u64::from(frame.convert_us);
            encode_sum += u64::from(encode_us);
            latencies.push(elapsed_us(frame.captured_at));
            if window_frames == STATS_FRAMES {
                latencies.sort_unstable();
                log::info!(
                    "x264 pipeline stages: frames={} capture={:.2}ms convert={:.2}ms encode={:.2}ms latency_median={:.2}ms",
                    window_frames,
                    window_mean_ms(capture_sum, window_frames),
                    window_mean_ms(convert_sum, window_frames),
                    window_mean_ms(encode_sum, window_frames),
                    f64::from(latencies[latencies.len() / 2]) / 1000.0
                );
                window_frames = 0;
                capture_sum = 0;
                convert_sum = 0;
                encode_sum = 0;
                latencies.clear();
            }
            if units
                .blocking_send(EncodedUnit { data, permit: frame.permit, completed_at, is_new: frame.is_new, stages: None })
                .is_err()
            {
                return Ok(());
            }
        }
    }
}

pub fn black_frame(codec: crate::capture_setting::VideoCodec) -> Result<bytes::Bytes, String> {
    let device = CString::new(crate::video::vaapi_device()).map_err(|_| "Invalid VAAPI device")?;
    let config = VaapiConfigFFI {
        width: 1280, height: 720, cap_width: 1280, cap_height: 720, fps: 1, gop: 1,
        target_bps: 1_000_000, max_bps: 2_000_000, buffer_bits: 500_000,
        is_hevc: libc::c_int::from(codec == crate::capture_setting::VideoCodec::H265),
        device: device.as_ptr(),
    };
    let engine = SafeVaapiEngine(unsafe { vaapi_create(&config) });
    if engine.0.is_null() { return Err("Locked video VAAPI initialization failed".into()); }
    let pixels = vec![0; 1280 * 720 * 4];
    if unsafe { vaapi_upload_host_buffer(engine.0, pixels.as_ptr(), 1280 * 4) } != 0 {
        return Err("Locked video VAAPI upload failed".into());
    }
    let mut data = std::ptr::null();
    let mut length = 0;
    if unsafe { vaapi_encode_frame(engine.0, 1, &mut data, &mut length) } != 0 || data.is_null() || length == 0 {
        return Err("Locked video VAAPI encode failed".into());
    }
    Ok(bytes::Bytes::copy_from_slice(unsafe { std::slice::from_raw_parts(data, length as usize) }))
}

fn run_vaapi(
    config: Config,
    units: mpsc::Sender<EncodedUnit>,
    stop: Arc<AtomicBool>,
    idr: Arc<AtomicBool>,
    budget: Arc<Semaphore>,
    hot: Option<Arc<crate::video::HotRateControl>>,
) -> Result<(), String> {
    let (width, height) = config.output.unwrap_or(config.input);
    let (width, height) = (width + width % 2, height + height % 2);
    let (cap_width, cap_height) = config.input;
    log::info!(
        "Initializing Native In-Process VAAPI: {}x{} -> {}x{}, {} fps, GOP {}, HEVC={}",
        cap_width,
        cap_height,
        width,
        height,
        config.fps,
        config.gop,
        config.codec == crate::capture_setting::VideoCodec::H265
    );
    let device = CString::new(crate::video::vaapi_device()).map_err(|_| "UU_VAAPI_DEVICE contains NUL".to_string())?;
    let ffi_cfg = VaapiConfigFFI {
        width,
        height,
        cap_width,
        cap_height,
        fps: config.fps,
        gop: config.gop,
        target_bps: config.target_bps,
        max_bps: config.max_bps,
        buffer_bits: config.buffer_bits,
        is_hevc: libc::c_int::from(config.codec == crate::capture_setting::VideoCodec::H265),
        device: device.as_ptr(),
    };
    let raw_engine = unsafe { vaapi_create(&ffi_cfg) };
    if raw_engine.is_null() {
        return Err("Failed to create native VAAPI engine".into());
    }
    let engine = SafeVaapiEngine(raw_engine);
    if let Some(portal) = config.portal.as_ref() {
        return run_portal_vaapi(&config, portal, &engine, units, stop, idr, budget);
    }

    if config.display.starts_with("wayland:") {
        return run_wayland_vaapi(&config, &engine, units, stop, idr, budget);
    }
    // Capture stays at the full input size; VPP scales (or pads) to the encoder size.
    let display = CString::new(config.display.as_str()).map_err(|_| "DISPLAY contains NUL".to_string())?;
    let dri3 = Some(SafeDri3Capture(unsafe { dri3_capture_create(display.as_ptr(), cap_width, cap_height) }))
        .filter(|c| !c.0.is_null())
        .filter(|c| unsafe {
            let (fd, stride) = (dri3_capture_get_dma_fd(c.0), dri3_capture_get_stride(c.0));
            fd >= 0 && stride > 0 && vaapi_import_dma_buffer(engine.0, fd, stride) == 0
        });
    let mut capture = None;
    if dri3.is_some() {
        log::info!("Native VAAPI imports a DRI3 DMA-BUF of the root window (GPU blit, VPP to NV12)");
    } else {
        log::warn!("DRI3 DMA-BUF unavailable on {}, uploading XShm frames to VAAPI", config.display);
        capture = Some(
            DamageCapture::open(&config.display)
                .map_err(|e| format!("DamageCapture::open failed on {}: {e}", config.display))?,
        );
    }

    // Only advertise hot updates on the tested Intel VBR X11 path. A guard
    // withdraws that capability before read_encoder can fall back to FFmpeg.
    struct Withdraw<'a>(&'a crate::video::HotRateControl);
    impl Drop for Withdraw<'_> { fn drop(&mut self) { self.0.deactivate(); } }
    let intel_adaptive = unsafe { vaapi_can_update_rate(engine.0) != 0 }
        && std::env::var("UU_VAAPI_ADAPTIVE").as_deref() != Ok("0")
        && std::env::var("UU_VIDEO_GOP_SECONDS").ok().and_then(|v| v.parse::<f64>().ok())
            .is_none_or(|v| !v.is_finite() || v <= 0.0 || v > 10.0);
    let mut activity = intel_adaptive.then(|| DesktopActivity::new(config.fps, Instant::now()));
    if intel_adaptive {
        // Set a six-second maximum in the driver; request active/idle IDRs explicitly below.
        let result = unsafe { vaapi_update_rate(engine.0, config.fps, config.gop * 3,
            config.target_bps, config.max_bps, config.buffer_bits) };
        if result != 0 { return Err(format!("Native VAAPI adaptive initialization failed ({result})")); }
        log::info!("Native VAAPI adaptive desktop cadence: active GOP 2s, idle GOP 6s");
    }
    let reuse_nv12 = std::env::var("UU_VAAPI_REUSE_NV12").as_deref() != Ok("0");
    let hot=hot.as_deref().filter(|_|unsafe { vaapi_can_update_rate(engine.0)!=0 });
    let _withdraw=hot.map(Withdraw);
    let mut hot_active=false;
    let mut frame_interval = Duration::from_nanos(1_000_000_000 / u64::from(config.fps));
    // Keep the 30fps and 60fps sequences in the same negotiated HEVC level
    // on this legacy Intel path; larger sources need an explicit codec negotiation.
    let interactive_eligible=intel_adaptive
        && u64::from(width.div_ceil(16)*16)*u64::from(height.div_ceil(16)*16)<=1920*1088;
    let mut nominal=(config.fps,config.gop,config.target_bps,config.max_bps,config.buffer_bits);
    let mut active_fps=config.fps;
    let desired_fps=|nominal:u32,now:Instant,has_damage:bool| {
        if interactive_eligible && has_damage {hot.map_or(nominal,|control|control.interaction_fps(nominal,now))}
        else {nominal}
    };
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.subsec_nanos())
        | 1;
    let mut keepalive = random_keepalive(&mut seed).max(frame_interval);
    let mut dirty = true;
    let mut next_tick = Instant::now();
    let mut last_send = Instant::now();
    let mut permits = VecDeque::with_capacity(4);

    let locked = crate::session_lock::watch_locked();
    let mut last_locked = *locked.borrow();
    let handle = tokio::runtime::Handle::current();

    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }

        let pending=hot.and_then(|control|control.take());
        if let Some(next)=pending {nominal=crate::video::native_vaapi_rate(&next);}
        let now=Instant::now();
        let fps=desired_fps(nominal.0,now,dirty || active_fps>nominal.0);
        if pending.is_some() || fps!=active_fps {
            let (base_fps,base_gop,target,max,buffer)=nominal;
            frame_interval=Duration::from_nanos(1_000_000_000/u64::from(fps));
            keepalive=random_keepalive(&mut seed).max(frame_interval);
            next_tick=now;
            let gop=if let Some(activity)=activity.as_mut() {
                activity.set_nominal(fps,now);
                (u64::from(base_gop)*3*u64::from(fps)/u64::from(base_fps)) as u32
            } else {base_gop};
            let ret=unsafe {vaapi_update_rate(engine.0,fps,gop,target,max,buffer)};
            if ret!=0 {return Err(format!("Native VAAPI hot rate update failed ({ret})"));}
            if fps!=active_fps && (fps>base_fps || active_fps>base_fps) {
                log::info!("Native VAAPI interactive cadence: {active_fps} -> {fps} fps, nominal={base_fps}, cap={}k",max/1000);
            }
            active_fps=fps;
            log::info!("Native VAAPI hot rate update: target={}k max={}k buffer={}k fps={} GOP={gop}",
                target/1000,max/1000,buffer/1000,fps);
        }

        let deadline = if dirty {
            next_tick
        } else {
            last_send + keepalive
        };
        let timeout = deadline.saturating_duration_since(Instant::now());

        if vaapi_wait(&dri3, &mut capture, timeout.max(Duration::from_millis(1)))? {
            dirty = true;
        }

        let now = Instant::now();
        // Damage can wake this wait just as input arrives; apply the fast
        // cadence before checking the previous 30fps deadline.
        if desired_fps(nominal.0,now,dirty || active_fps>nominal.0)!=active_fps {continue;}
        if dirty && now < next_tick {
            continue;
        }
        if !dirty && now < last_send + keepalive {
            continue;
        }

        let budget_started=Instant::now();
        let Some(permit) = acquire(&budget, &units, &handle) else {
            return Ok(());
        };
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }

        let capture_started=Instant::now();
        dirty |= vaapi_wait(&dri3, &mut capture, Duration::ZERO)?;
        let state = *locked.borrow();
        let force_full = state != last_locked;
        if force_full {
            dirty = true;
            last_locked = state;
        }

        let requested_idr = idr.swap(false, Ordering::AcqRel);
        let mut timed_idr = false;
        if let Some(activity) = activity.as_mut() {
            let (rate, due) = activity.before_frame(Instant::now(), dirty);
            if let Some(fps) = rate {
                let ret = unsafe { vaapi_update_content_rate(engine.0, fps, libc::c_int::from(activity.idle)) };
                if ret != 0 { return Err(format!("Native VAAPI observed FPS update failed ({ret})")); }
                log::info!("Native VAAPI content rate: observed FPS {fps}, idle={} (idle target 80% of normal)", activity.idle);
            }
            timed_idr = due;
        }
        let force_idr = libc::c_int::from(requested_idr || timed_idr);

        // Reuse converted NV12 on keepalive: XDamage guarantees the DRI3
        // snapshot or XShm upload is unchanged. New input always refreshes VPP.
        let mut copied_pixels = 0u64;
        if dirty {
            match (dri3.as_ref(), capture.as_mut()) {
                (Some(c), _) => {
                    if unsafe { dri3_capture_blit(c.0, libc::c_int::from(force_full), &mut copied_pixels) } != 0 {
                        return Err("DRI3 blit of the root window failed".into());
                    }
                }
                (None, Some(c)) => {
                    let pitch = c.size().0 * 4;
                    let res = unsafe { vaapi_upload_host_buffer(engine.0, c.capture()?.as_ptr(), pitch) };
                    if res != 0 {
                        return Err(format!("vaapi_upload_host_buffer failed with error {res}"));
                    }
                }
                (None, None) => unreachable!(),
            }
        }

        let capture_done=Instant::now();
        let mut out_data: *const u8 = std::ptr::null();
        let mut out_len: u32 = 0;
        let res = unsafe { vaapi_encode_frame_cached(engine.0, force_idr,
            libc::c_int::from(dirty || !reuse_nv12), &mut out_data, &mut out_len) };
        if res != 0 {
            return Err(format!("vaapi_encode_frame failed with error {res}"));
        }

        if out_len > 0 && !out_data.is_null() {
            let data = unsafe { std::slice::from_raw_parts(out_data, out_len as usize) }.to_vec();
            if let Some(activity) = activity.as_mut() {
                activity.sent(Instant::now(), crate::video::is_independent_frame_for(&data, config.codec));
            }
            let completed_at=Instant::now();
            let stages=crate::video::FrameStages {
                started_at: capture_started,
                budget_wait: capture_started.saturating_duration_since(budget_started),
                capture: capture_done.saturating_duration_since(capture_started),
                encode: completed_at.saturating_duration_since(capture_done),
                copied_pixels,
                full_pixels: if dirty && dri3.is_some() { u64::from(cap_width)*u64::from(cap_height) } else { 0 },
            };
            permits.push_back(permit);
            let send_permit = permits.pop_front().unwrap();

            if units
                .blocking_send(EncodedUnit {
                    data,
                    permit: send_permit,
                    completed_at,
                    is_new: dirty,
                    stages: Some(stages),
                })
                .is_err()
            {
                return Ok(());
            }
            if !hot_active {
                if let Some(control)=hot { control.activate(); }
                hot_active=true;
            }
        }

        let now = Instant::now();
        if dirty {
            next_tick=next_capture_tick(capture_started,frame_interval,now);
            dirty = false;
        }
        last_send = now;
        keepalive = random_keepalive(&mut seed).max(frame_interval);
    }
}
fn vaapi_packet(engine: &SafeVaapiEngine, idr: &AtomicBool) -> Result<Vec<u8>, String> {
    let mut data = std::ptr::null();
    let mut length = 0;
    let force_idr = libc::c_int::from(idr.swap(false, Ordering::AcqRel));
    let result = unsafe { vaapi_encode_frame(engine.0, force_idr, &mut data, &mut length) };
    if result != 0 { return Err(format!("VAAPI encode failed: {result}")); }
    if data.is_null() || length == 0 { return Ok(Vec::new()); }
    Ok(unsafe { std::slice::from_raw_parts(data, length as usize) }.to_vec())
}

fn run_portal_vaapi(
    config: &Config, portal: &crate::portal::PortalSession, engine: &SafeVaapiEngine,
    units: mpsc::Sender<EncodedUnit>, stop: Arc<AtomicBool>, idr: Arc<AtomicBool>, budget: Arc<Semaphore>,
) -> Result<(), String> {
    use crate::portal::DmaCapture;
    let interval = Duration::from_nanos(1_000_000_000 / u64::from(config.fps));
    let mut next_poll = Instant::now();
    let mut last_send = Instant::now();
    let mut seed = 1;
    let mut keepalive = random_keepalive(&mut seed);
    let mut dma_version = None;
    let mut cpu_version = None;
    let mut cpu_frame = Vec::new();
    let mut uploaded = false;
    let mut input_dma = false;
    let mut blank_frame = false;
    let mut dma_disabled = std::env::var("UU_PORTAL_DMABUF").is_ok_and(|v| v == "0");
    if dma_disabled { log::info!("Portal VAAPI DMA-BUF disabled by setting; pipeline=host-upload"); }
    let handle = tokio::runtime::Handle::current();
    loop {
        if stop.load(Ordering::Relaxed) || units.is_closed() { return Ok(()); }
        let wait_dur = next_poll.saturating_duration_since(Instant::now());
        if wait_dur > Duration::ZERO {
            match portal.wait_frame(wait_dur) {
                Ok(true) | Ok(false) => (),
                Err(_) => {
                    // Frame wait failed or stream closed/stalled: back off to next_poll
                    // (preventing 100% core busy-spin) and allow existing recovery in with_dmabuf
                    // and capture_changed to handle lock/scaling without prematurely aborting the encoder.
                    std::thread::sleep(wait_dur);
                }
            }
        }
        let now = Instant::now();
        if now < next_poll { continue; }
        next_poll = (next_poll + interval).max(now);
        if portal.size() != config.input { return Err("Portal size changed; restart encoder".into()); }
        let Some(permit) = acquire(&budget, &units, &handle) else { return Ok(()); };
        if stop.load(Ordering::Relaxed) { return Ok(()); }
        let due = last_send.elapsed() >= keepalive || idr.load(Ordering::Acquire);
        let mut is_new_frame = true;
        let captured = if dma_disabled { Ok(DmaCapture::Cpu) } else {
            portal.with_dmabuf(&mut dma_version, |frame, changed| {
                if !changed && input_dma && !due { return Ok(None); }
                is_new_frame = changed;
                if changed || !input_dma {
                    let result = unsafe { vaapi_import_frame(engine.0, frame) };
                    if result != 0 { return Err(format!("VAAPI DMA-BUF import failed: {result}")); }
                }
                // vaapi_encode_frame waits for VA completion before the PipeWire lease is released.
                let packet = vaapi_packet(engine, &idr)?;
                if !input_dma {
                    log::info!("Portal VAAPI capture pipeline=dma-buf zero_cpu_copy=true source={}x{} fourcc={} modifier={}",
                        frame.width, frame.height, frame.fourcc, frame.modifier);
                }
                input_dma = true;
                blank_frame = false;
                uploaded = true;
                Ok(Some(packet))
            })
        };
        let captured = match captured {
            Ok(DmaCapture::Unavailable(code)) => {
                let reason = match code {
                    14 => "buffer layout unsupported or DMA-BUF disabled for this session",
                    16 => "compositor selected shared memory",
                    17 => "DMA-BUF negotiation or first frame timed out",
                    18 => "explicit synchronization unsupported",
                    19 => "nonlinear modifier unsupported",
                    _ => "DMA-BUF interface unavailable",
                };
                log::warn!("Portal DMA-BUF unavailable: {reason} (code={code}); falling back to native VAAPI host upload");
                dma_disabled = true; portal.disable_dmabuf();
                DmaCapture::Cpu
            },
            Err(error) => {
                log::warn!("Portal DMA-BUF unavailable: {error}; falling back to native VAAPI host upload");
                dma_disabled = true; portal.disable_dmabuf();
                DmaCapture::Cpu
            },
            Ok(value) => value,
        };
        let data = match captured {
            DmaCapture::Frame(Some(packet)) => packet,
            DmaCapture::Frame(None) | DmaCapture::Pending => continue,
            state @ (DmaCapture::Cpu | DmaCapture::Blank) => {
                cpu_frame.resize(config.input.0 as usize * config.input.1 as usize * 4, 0);
                let changed = if matches!(state, DmaCapture::Blank) {
                    let changed = !blank_frame;
                    if changed { cpu_frame.fill(0); }
                    blank_frame = true;
                    changed
                } else {
                    blank_frame = false;
                    portal.capture_changed(&mut cpu_frame, &mut cpu_version)?
                };
                is_new_frame = changed;
                if !changed && !input_dma && uploaded && !due { continue; }
                if changed || input_dma || !uploaded {
                    let result = unsafe { vaapi_upload_host_buffer(engine.0, cpu_frame.as_ptr(), config.input.0 * 4) };
                    if result != 0 { return Err(format!("Portal VAAPI upload failed: {result}")); }
                    input_dma = false; uploaded = true;
                }
                vaapi_packet(engine, &idr)?
            },
            DmaCapture::Unavailable(_) => unreachable!(),
        };
        if data.is_empty() { continue; }
        if units.blocking_send(EncodedUnit { data, permit, completed_at: Instant::now(), is_new: is_new_frame, stages: None }).is_err() { return Ok(()); }
        last_send = Instant::now();
        keepalive = random_keepalive(&mut seed);
    }
}

fn vaapi_wait(dri3: &Option<SafeDri3Capture>, capture: &mut Option<DamageCapture>, timeout: Duration) -> Result<bool, String> {
    match (dri3, capture) {
        (Some(c), _) => match unsafe { dri3_capture_wait_damage(c.0, timeout.as_millis().min(1000) as i32) } {
            r if r < 0 => Err("XDamage wait on the DRI3 connection failed".into()),
            r => Ok(r > 0),
        },
        (None, Some(c)) => c.wait(timeout),
        (None, None) => unreachable!(),
    }
}

fn run_nvenc(
    config: Config,
    units: mpsc::Sender<EncodedUnit>,
    stop: Arc<AtomicBool>,
    idr: Arc<AtomicBool>,
    budget: Arc<Semaphore>,
) -> Result<(), String> {
    let (width, height) = config.output.unwrap_or(config.input);
    let (width, height) = (width + width % 2, height + height % 2);
    let is_hevc = if config.codec == crate::capture_setting::VideoCodec::H265 {
        1
    } else {
        0
    };

    let chroma_444 = libc::c_int::from(config.chroma == crate::capture_setting::CHROMA_444);
    log::info!(
        "Initializing Native In-Process NVENC: {}x{}, {} fps, GOP {}, CQ {}, HEVC={}, 4:4:4={}",
        width,
        height,
        config.fps,
        config.gop,
        config.cq,
        is_hevc == 1,
        chroma_444 == 1
    );

    let ffi_cfg = NvencConfigFFI {
        width,
        height,
        fps: config.fps,
        gop: config.gop,
        cq: config.cq,
        target_bps: config.target_bps,
        max_bps: config.max_bps,
        buffer_bits: config.buffer_bits,
        is_hevc,
        chroma_444,
    };

    let mut capture = DamageCapture::open(&config.display)
        .map_err(|e| format!("DamageCapture::open failed on {}: {e}", config.display))?;

    let raw_engine = unsafe { nvenc_create(&ffi_cfg) };
    if raw_engine.is_null() {
        return Err("Failed to create native NVENC engine".into());
    }
    let engine = SafeNvencEngine(raw_engine);
    let (cap_width, cap_height) = capture.size();

    // Check if capture buffer can be Zero-Copy registered directly
    let mut zero_copy = false;
    if cap_width == width && cap_height == height {
        let shm_ptr = capture.shm_raw_ptr() as *mut libc::c_void;
        let shm_len = capture.shm_size();
        let res = unsafe { nvenc_register_host_buffer(engine.0, shm_ptr, shm_len) };
        if res == 0 {
            zero_copy = true;
            log::info!("Native NVENC reads the registered XShm buffer directly (no host-to-device copy)");
        } else {
            log::warn!("nvenc_register_host_buffer returned {res}, copying frames with cuMemcpyHtoD");
        }
    } else {
        log::info!(
            "Capture size ({}x{}) != encoder size ({}x{}): {} on the CPU, then cuMemcpyHtoD",
            cap_width,
            cap_height,
            width,
            height,
            if config.output.is_some() { "bilinear scaling" } else { "padding" }
        );
    }

    let bytes_per_line = cap_width as usize * 4;
    let frame_interval = Duration::from_nanos(1_000_000_000 / u64::from(config.fps));

    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.subsec_nanos())
        | 1;
    let mut keepalive = random_keepalive(&mut seed);
    let mut dirty = true;
    let mut next_tick = Instant::now();
    let mut last_send = Instant::now();
    let mut permits = VecDeque::with_capacity(4);
    let mut frame_buf = Vec::new();

    let locked = crate::session_lock::watch_locked();
    let mut last_locked = *locked.borrow();
    let handle = tokio::runtime::Handle::current();

    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }

        let deadline = if dirty {
            next_tick
        } else {
            last_send + keepalive
        };
        let wait = deadline.saturating_duration_since(Instant::now());

        if capture.wait(wait.max(Duration::from_millis(1)))? {
            dirty = true;
        }

        let now = Instant::now();
        if dirty && now < next_tick {
            continue;
        }
        if !dirty && now < last_send + keepalive {
            continue;
        }

        let Some(permit) = acquire(&budget, &units, &handle) else {
            return Ok(());
        };
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }

        dirty |= capture.wait(Duration::ZERO)?;
        let state = *locked.borrow();
        if state != last_locked {
            dirty = true;
            last_locked = state;
        }

        let force_idr = if idr.swap(false, Ordering::AcqRel) {
            1
        } else {
            0
        };

        let mut out_data: *const u8 = std::ptr::null();
        let mut out_len: u32 = 0;

        let res = if zero_copy {
            // In Zero-Copy mode: refresh XShm, then NVENC DMA-reads directly from shm_ptr
            if dirty {
                capture.refresh()?;
            }
            unsafe {
                nvenc_encode_frame(
                    engine.0,
                    std::ptr::null(), // NULL means use zero-copy registered buffer
                    bytes_per_line as u32,
                    force_idr,
                    &mut out_data,
                    &mut out_len,
                )
            }
        } else {
            // Copy path: 其他分辨率 is scaled; an odd native size is padded with black to the even encoder size
            let source = capture.capture()?;
            let (target_ptr, pitch) = if cap_width == width && cap_height == height {
                (source.as_ptr(), bytes_per_line as u32)
            } else {
                frame_buf.resize(width as usize * height as usize * 4, 0);
                if config.output.is_some() {
                    scale_bilinear_argb32(source, cap_width, cap_height, &mut frame_buf, width, height);
                } else {
                    pad_argb32(source, cap_width, cap_height, &mut frame_buf, width, height);
                }
                (frame_buf.as_ptr(), width * 4)
            };
            unsafe {
                nvenc_encode_frame(
                    engine.0,
                    target_ptr,
                    pitch,
                    force_idr,
                    &mut out_data,
                    &mut out_len,
                )
            }
        };

        if res != 0 {
            return Err(format!("nvenc_encode_frame failed with error {res}"));
        }

        if out_len > 0 && !out_data.is_null() {
            let data = unsafe { std::slice::from_raw_parts(out_data, out_len as usize) }.to_vec();
            permits.push_back(permit);
            let send_permit = permits.pop_front().unwrap();

            if units
                .blocking_send(EncodedUnit {
                    data,
                    permit: send_permit,
                    completed_at: Instant::now(),
                    is_new: dirty,
                    stages: None,
                })
                .is_err()
            {
                return Ok(());
            }
        }

        let now = Instant::now();
        if dirty {
            let next = next_tick + frame_interval;
            next_tick = if next > now {
                next
            } else {
                now + frame_interval
            };
            dirty = false;
        }
        last_send = now;
        keepalive = random_keepalive(&mut seed);
    }
}

/// One I420 frame owned by the encoder pipeline. x264 copies the input picture during
/// encoder_encode, so a plane buffer is reusable as soon as x264c_encode_i420 returns.
struct Planes { y: Vec<u8>, u: Vec<u8>, v: Vec<u8> }
impl Planes {
    fn new(w: u32, h: u32) -> Self {
        let (cw, ch) = (w as usize / 2, h as usize / 2);
        Self { y: vec![0; w as usize * h as usize], u: vec![0; cw * ch], v: vec![0; cw * ch] }
    }
}

/// Source position in 1/256 pixel units: (d + 0.5) * src / dst - 0.5, clamped to the image.
fn taps_for(dst_len: u32, src_len: u32) -> Vec<(usize, usize, u32)> {
    (0..dst_len)
        .map(|d| {
            let pos = ((2 * u64::from(d) + 1) * u64::from(src_len) * 128 / u64::from(dst_len)).saturating_sub(128);
            let first = ((pos >> 8) as usize).min(src_len as usize - 1);
            let second = (first + 1).min(src_len as usize - 1);
            (first, second, (pos & 255) as u32)
        })
        .collect()
}

/// Bilinear ARGB32 scaling (the former swscale path used SWS_BILINEAR), with 8-bit fixed-point
/// weights and pixel centers aligned. Separable two-pass form: the vertical pass writes an
/// unrounded 16-bit intermediate (<= 255*256) with a row-uniform weight, the horizontal pass
/// rounds once at the end — bit-identical to the fused scalar form. On x86-64 with SSE4.1 the
/// horizontal pass runs one pixel (4 channels) per __m128i. The in-process x264 path uses the
/// fused scale+convert instead; this stays for the NVENC copy path and as the fused path test
/// reference.
fn scale_bilinear_argb32(src: &[u8], src_w: u32, src_h: u32, dst: &mut [u8], dst_w: u32, dst_h: u32) {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return;
    }
    let (columns, rows) = (taps_for(dst_w, src_w), taps_for(dst_h, src_h));
    let src_stride = src_w as usize * 4;
    let mut mid = vec![0u16; src_stride];
    for (r, dst_row) in dst.chunks_exact_mut(dst_w as usize * 4).enumerate() {
        scaled_row(src, src_stride, &rows, r, &columns, &mut mid, dst_row);
    }
}

/// One destination BGRX row of the separable scaler: vertical lerp into a u16 row, then the
/// SSE4.1/scalar horizontal pass. Weights stay in u32 in the vertical pass: a fy of 0 makes the
/// top weight 256, which must not wrap in u16 before the single end rounding.
fn scaled_row(src: &[u8], src_stride: usize, rows: &[(usize, usize, u32)], r: usize,
              columns: &[(usize, usize, u32)], mid: &mut [u16], dst_row: &mut [u8]) {
    let (y0, y1, fy) = rows[r];
    let (top, bottom) = (&src[y0 * src_stride..], &src[y1 * src_stride..]);
    let (a, b) = (256 - fy, fy);
    if avx2_available() {
        // Safety: avx2_available() checked the CPU feature; slices are live and equally long.
        unsafe { vertical_row_avx2(top, bottom, a as u16, b as u16, mid) };
    } else {
        vertical_row_scalar(top, bottom, a as u16, b as u16, mid);
    }
    if sse41_available() {
        // Safety: sse41_available() checked the CPU feature; rows come from live slices.
        unsafe { horizontal_row_sse41(mid, columns, dst_row) };
    } else {
        horizontal_row_scalar(mid, columns, dst_row);
    }
}

/// Scale and convert to I420 two destination rows at a time: the scaled rows live in two row
/// buffers and go straight into Y/U/V, so a scaled BGRX frame is never materialised.
fn scale_convert_bgrx_i420(src: &[u8], src_w: u32, src_h: u32, y: &mut [u8], u: &mut [u8], v: &mut [u8],
                           dst_w: u32, dst_h: u32) {
    debug_assert!(dst_w % 2 == 0 && dst_h % 2 == 0);
    let src_stride = src_w as usize * 4;
    let dst_stride = dst_w as usize * 4;
    let (columns, rows) = (taps_for(dst_w, src_w), taps_for(dst_h, src_h));
    let mut mid = vec![0u16; src_stride];
    let mut top = vec![0u8; dst_stride];
    let mut bottom = vec![0u8; dst_stride];
    let (dw, cw) = (dst_w as usize, dst_w as usize / 2);
    for pair in 0..dst_h as usize / 2 {
        scaled_row(src, src_stride, &rows, pair * 2, &columns, &mut mid, &mut top);
        scaled_row(src, src_stride, &rows, pair * 2 + 1, &columns, &mut mid, &mut bottom);
        let (y_row, c_row) = (pair * 2 * dw, pair * cw);
        unsafe {
            x264c_convert_row_pair(top.as_ptr(), bottom.as_ptr(), y[y_row..].as_mut_ptr(),
                                   y[y_row + dw..].as_mut_ptr(), u[c_row..].as_mut_ptr(),
                                   v[c_row..].as_mut_ptr(), dst_w as libc::c_int);
        }
    }
}

fn horizontal_row_scalar(row: &[u16], columns: &[(usize, usize, u32)], dst_row: &mut [u8]) {
    for (pixel, &(x0, x1, fx)) in dst_row.chunks_exact_mut(4).zip(columns) {
        let (a, b) = (256 - fx, fx);
        for c in 0..4 {
            let t = u32::from(row[x0 * 4 + c]) * a + u32::from(row[x1 * 4 + c]) * b;
            pixel[c] = ((t + 32768) >> 16) as u8;
        }
    }
}

fn vertical_row_scalar(top: &[u8], bottom: &[u8], a: u16, b: u16, mid: &mut [u16]) {
    for (m, (t, u)) in mid.iter_mut().zip(top.iter().zip(bottom.iter())) {
        *m = (u32::from(*t) * u32::from(a) + u32::from(*u) * u32::from(b)) as u16;
    }
}

/// Vertical pass of the scaler: 16 pixels per AVX2 iteration (u16 arithmetic cannot overflow:
/// top*a + bottom*b <= 255*256). Scalar tail and scalar fallback keep the same integers.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vertical_row_avx2(top: &[u8], bottom: &[u8], a: u16, b: u16, mid: &mut [u16]) {
    use std::arch::x86_64::*;
    let (va, vb) = (_mm256_set1_epi16(a as i16), _mm256_set1_epi16(b as i16));
    let mut i = 0;
    while i + 16 <= mid.len() {
        let t = _mm256_cvtepu8_epi16(_mm_loadu_si128(top.as_ptr().add(i) as *const __m128i));
        let u = _mm256_cvtepu8_epi16(_mm_loadu_si128(bottom.as_ptr().add(i) as *const __m128i));
        let m = _mm256_add_epi16(_mm256_mullo_epi16(t, va), _mm256_mullo_epi16(u, vb));
        _mm256_storeu_si256(mid.as_mut_ptr().add(i) as *mut __m256i, m);
        i += 16;
    }
    vertical_row_scalar(&top[i..], &bottom[i..], a, b, &mut mid[i..]);
}

fn avx2_available() -> bool {
    static AVX2: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    #[cfg(target_arch = "x86_64")]
    { *AVX2.get_or_init(|| std::arch::is_x86_feature_detected!("avx2")) }
    #[cfg(not(target_arch = "x86_64"))]
    { let _ = &AVX2; false }
}

fn sse41_available() -> bool {
    static SSE41: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    #[cfg(target_arch = "x86_64")]
    { *SSE41.get_or_init(|| std::arch::is_x86_feature_detected!("sse4.1")) }
    #[cfg(not(target_arch = "x86_64"))]
    { let _ = &SSE41; false }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.1")]
unsafe fn horizontal_row_sse41(row: &[u16], columns: &[(usize, usize, u32)], dst_row: &mut [u8]) {
    use std::arch::x86_64::*;
    let zero = _mm_setzero_si128();
    let bias = _mm_set1_epi32(32768);
    for (pixel, &(x0, x1, fx)) in dst_row.chunks_exact_mut(4).zip(columns) {
        // Values fit u32 exactly like the scalar form: 255*256*256 max, no saturation bites.
        let p0 = _mm_loadl_epi64(row.as_ptr().add(x0 * 4) as *const __m128i);
        let p1 = _mm_loadl_epi64(row.as_ptr().add(x1 * 4) as *const __m128i);
        let w0 = _mm_unpacklo_epi16(p0, zero);
        let w1 = _mm_unpacklo_epi16(p1, zero);
        let wa = _mm_set1_epi32((256 - fx) as i32);
        let wb = _mm_set1_epi32(fx as i32);
        let t = _mm_add_epi32(_mm_add_epi32(_mm_mullo_epi32(w0, wa), _mm_mullo_epi32(w1, wb)), bias);
        let s = _mm_srli_epi32(t, 16);
        let packed = _mm_packus_epi16(_mm_packs_epi32(s, s), zero);
        let out = _mm_cvtsi128_si32(packed) as u32;
        pixel.copy_from_slice(&out.to_ne_bytes());
    }
}

#[cfg(not(target_arch = "x86_64"))]
unsafe fn horizontal_row_sse41(row: &[u16], columns: &[(usize, usize, u32)], dst_row: &mut [u8]) {
    horizontal_row_scalar(row, columns, dst_row)
}

/// Non-x86-64 fallback for the vertical pass: same integers as the AVX2 kernel.
#[cfg(not(target_arch = "x86_64"))]
unsafe fn vertical_row_avx2(top: &[u8], bottom: &[u8], a: u16, b: u16, mid: &mut [u16]) {
    vertical_row_scalar(top, bottom, a, b, mid);
}

/// Copies the capture into the top-left corner of the larger encoder frame; the rest stays black.
fn pad_argb32(src: &[u8], src_w: u32, src_h: u32, dst: &mut [u8], dst_w: u32, dst_h: u32) {
    let (src_stride, dst_stride) = (src_w as usize * 4, dst_w as usize * 4);
    let copy = src_stride.min(dst_stride);
    for (y, dst_row) in dst.chunks_exact_mut(dst_stride).enumerate() {
        if y < src_h.min(dst_h) as usize {
            dst_row[..copy].copy_from_slice(&src[y * src_stride..y * src_stride + copy]);
            dst_row[copy..].fill(0);
        } else {
            dst_row.fill(0);
        }
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    #[test]
    #[ignore = "requires a VAAPI render node and FFmpeg for independent decode verification"]
    fn vaapi_locked_frames_decode_as_black_in_both_codecs() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        for codec in [crate::capture_setting::VideoCodec::H264, crate::capture_setting::VideoCodec::H265] {
            let frame = black_frame(codec).unwrap();
            let mut decoder = Command::new("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-i", "pipe:0",
                "-frames:v", "1", "-vf", "scale=1:1", "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
                .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
            decoder.stdin.take().unwrap().write_all(&frame).unwrap();
            let decoded = decoder.wait_with_output().unwrap();
            assert!(decoded.status.success(), "decode failed for {codec:?}");
            assert_eq!(decoded.stdout.len(), 3);
            assert!(decoded.stdout.iter().all(|&value| value <= 3), "frame is not black for {codec:?}");
        }
    }

    #[tokio::test]
    async fn closing_encoder_output_wakes_a_blocked_capture() {
        let budget = Arc::new(Semaphore::new(0));
        let (tx, rx) = mpsc::channel(1);
        let worker = tokio::task::spawn_blocking(move || acquire(&budget, &tx, &tokio::runtime::Handle::current()));
        tokio::task::yield_now().await;
        drop(rx);
        assert!(tokio::time::timeout(Duration::from_secs(1), worker).await.unwrap().unwrap().is_none());
    }

    #[tokio::test]
    async fn stream_slot_waits_for_the_previous_encoder_of_the_same_stream() {
        let (stream, other) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let held = stream_slot(&stream).await;
        // Another stream is independent.
        drop(tokio::time::timeout(Duration::from_secs(1), stream_slot(&other)).await.unwrap());
        assert!(tokio::time::timeout(Duration::from_millis(50), stream_slot(&stream)).await.is_err());
        drop(held);
        drop(tokio::time::timeout(Duration::from_secs(1), stream_slot(&stream)).await.unwrap());
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;
    fn image(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let pixel = &pixel;
        (0..h).flat_map(|y| (0..w).flat_map(move |x| pixel(x, y))).collect()
    }

    #[test]
    fn bilinear_scaling_keeps_flat_areas_and_averages_edges() {
        let flat = image(8, 6, |_, _| [10, 20, 30, 255]);
        let mut out = vec![0; 4 * 3 * 4];
        scale_bilinear_argb32(&flat, 8, 6, &mut out, 4, 3);
        assert!(out.chunks(4).all(|p| p == [10, 20, 30, 255]));
        // A 2:1 downscale of alternating black/white columns lands between the two, not on one of them.
        let stripes = image(4, 2, |x, _| if x % 2 == 0 { [0; 4] } else { [255; 4] });
        let mut out = vec![0; 2 * 1 * 4];
        scale_bilinear_argb32(&stripes, 4, 2, &mut out, 2, 1);
        assert!(out.iter().all(|&v| v == 128), "{out:?}");
        // Upscaling interpolates and never reads past the last row/column.
        let ramp = image(2, 1, |x, _| [(x * 200) as u8; 4]);
        let mut out = vec![0; 4 * 2 * 4];
        scale_bilinear_argb32(&ramp, 2, 1, &mut out, 4, 2);
        let row: Vec<u8> = out[..16].chunks(4).map(|p| p[0]).collect();
        assert_eq!(row, vec![0, 50, 150, 200]);
    }

    #[test]
    fn odd_capture_is_padded_with_black_not_stretched() {
        let src = image(3, 3, |x, y| [(x + 3 * y + 1) as u8; 4]);
        let mut out = vec![9; 4 * 4 * 4];
        pad_argb32(&src, 3, 3, &mut out, 4, 4);
        for y in 0..4usize {
            for x in 0..4usize {
                let expected = if x < 3 && y < 3 { (x + 3 * y + 1) as u8 } else { 0 };
                assert_eq!(out[(y * 4 + x) * 4], expected, "({x},{y})");
            }
        }
    }

    #[test]
    fn vertical_weight_256_does_not_wrap() {
        // 3 -> 1 rows lands on fy = 0, i.e. a top weight of 256; computing that weight in
        // u16 wraps to zero and would emit a black frame. The middle row is the tap target.
        let src = image(5, 3, |_, y| if y == 1 { [200; 4] } else { [100; 4] });
        let mut out = vec![0; 5 * 4];
        scale_bilinear_argb32(&src, 5, 3, &mut out, 5, 1);
        assert!(out.chunks(4).all(|p| p == [200; 4]), "{out:?}");
    }

    #[test]
    fn separable_scaling_matches_the_fused_form() {
        // The two-pass form must round exactly once like the fused expression it replaced.
        let src = image(7, 5, |x, y| [(x * 37 + y * 11) as u8; 4]);
        let mut out = vec![0; 4 * 3 * 4];
        scale_bilinear_argb32(&src, 7, 5, &mut out, 4, 3);
        for (d, (x0, x1, fx)) in (0..4usize).zip(taps_for(4, 7)) {
            for (r, (y0, y1, fy)) in (0..3usize).zip(taps_for(3, 5)) {
                for c in 0..4 {
                    let lerp = |row: usize| u32::from(src[row * 28 + x0 * 4 + c]) * (256 - fx) + u32::from(src[row * 28 + x1 * 4 + c]) * fx;
                    let expected = ((lerp(y0) * (256 - fy) + lerp(y1) * fy + 32768) >> 16) as u8;
                    assert_eq!(out[(r * 4 + d) * 4 + c], expected, "({d},{r},{c})");
                }
            }
        }
    }

    fn taps_for(dst_len: u32, src_len: u32) -> Vec<(usize, usize, u32)> {
        (0..dst_len)
            .map(|d| {
                let pos = ((2 * u64::from(d) + 1) * u64::from(src_len) * 128 / u64::from(dst_len)).saturating_sub(128);
                let first = ((pos >> 8) as usize).min(src_len as usize - 1);
                let second = (first + 1).min(src_len as usize - 1);
                (first, second, (pos & 255) as u32)
            })
            .collect()
    }
}

#[cfg(test)]
mod convert_tests {
    use super::*;

    extern "C" {
        fn x264c_test_convert(src: *const u8, pitch: u32, y: *mut u8, u: *mut u8, v: *mut u8,
                              w: libc::c_int, h: libc::c_int, force_scalar: libc::c_int) -> libc::c_int;
    }

    fn pixels(w: u32, h: u32, seed: u32) -> Vec<u8> {
        let mut s = seed | 1;
        let mut v = vec![0u8; w as usize * h as usize * 4];
        for p in v.chunks_exact_mut(4) {
            s ^= s << 13; s ^= s >> 17; s ^= s << 5;
            p.copy_from_slice(&[s as u8, (s >> 8) as u8, (s >> 16) as u8, 0xFF]);
        }
        v
    }

    /// (Y, U, V, whether the AVX2 path ran)
    fn convert(src: &[u8], pitch: u32, w: u32, h: u32, force_scalar: bool) -> (Vec<u8>, Vec<u8>, Vec<u8>, bool) {
        let (mut y, mut u, mut v) = (
            vec![0u8; (w * h) as usize],
            vec![0u8; (w / 2 * (h / 2)) as usize],
            vec![0u8; (w / 2 * (h / 2)) as usize],
        );
        let used = unsafe {
            x264c_test_convert(src.as_ptr(), pitch, y.as_mut_ptr(), u.as_mut_ptr(), v.as_mut_ptr(),
                               w as libc::c_int, h as libc::c_int, libc::c_int::from(force_scalar))
        };
        (y, u, v, used == 1)
    }

    #[test]
    fn avx2_bgrx_to_i420_matches_scalar_byte_for_byte() {
        // Widths that are not multiples of 16/32 exercise the vector tail; the heights give an
        // odd number of row pairs, and 1920x1200 is the production size.
        for (w, h) in [(1922u32, 10u32), (2560, 4), (1366, 6), (1920, 1200)] {
            let src = pixels(w, h, 0x1234_5678 ^ w);
            let (sy, su, sv, scalar_used) = convert(&src, w * 4, w, h, true);
            assert!(!scalar_used, "force_scalar must run the scalar path");
            let (ay, au, av, avx2_used) = convert(&src, w * 4, w, h, false);
            if !avx2_used {
                eprintln!("AVX2 not available; scalar output only for {w}x{h}");
                continue;
            }
            assert!(sy == ay, "Y differs at {w}x{h}");
            assert!(su == au, "U differs at {w}x{h}");
            assert!(sv == av, "V differs at {w}x{h}");
        }
    }

    #[test]
    fn fused_scale_convert_matches_scale_then_convert_byte_for_byte() {
        // Production size, a source whose width is not a multiple of the vector width, and an
        // odd number of destination row pairs.
        for (sw, sh, dw, dh) in [(2560u32, 1600u32, 1920u32, 1200u32), (1922, 1000, 1366, 710), (1920, 1200, 1280, 800)] {
            let src = pixels(sw, sh, 0x9E37_79B9 ^ sw);
            let mut scaled = vec![0u8; (dw * dh * 4) as usize];
            scale_bilinear_argb32(&src, sw, sh, &mut scaled, dw, dh);
            let (sy, su, sv, _) = convert(&scaled, dw * 4, dw, dh, true);
            let mut planes = Planes::new(dw, dh);
            scale_convert_bgrx_i420(&src, sw, sh, &mut planes.y, &mut planes.u, &mut planes.v, dw, dh);
            assert!(sy == planes.y, "Y differs at {sw}x{sh} -> {dw}x{dh}");
            assert!(su == planes.u, "U differs at {sw}x{sh} -> {dw}x{dh}");
            assert!(sv == planes.v, "V differs at {sw}x{sh} -> {dw}x{dh}");
        }
    }
}

#[cfg(test)]
mod pipeline_tests {
    use super::*;

    fn frame(planes: Planes, sem: &Arc<Semaphore>) -> QueuedFrame {
        let permit = sem.clone().try_acquire_owned().expect("permit");
        QueuedFrame { planes, force_idr: 0, is_new: true, permit, captured_at: Instant::now(), capture_us: 0, convert_us: 0 }
    }

    #[test]
    fn push_after_the_encoder_side_is_gone_reports_closed() {
        let queue = FrameQueue::new();
        queue.close();
        let sem = Arc::new(Semaphore::new(8));
        assert!(matches!(queue.push(frame(Planes::new(2, 2), &sem)), PushOutcome::Closed(_)));
    }

    #[test]
    fn capture_side_exits_when_the_encoder_side_is_gone() {
        // Simulated encoder: exits after a short delay, closing the queue and raising `stop`.
        let queue = Arc::new(FrameQueue::new());
        let pool = Arc::new(PlanePool::new(2));
        let stop = Arc::new(AtomicBool::new(false));
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let (cap_queue, cap_pool, cap_stop) = (queue.clone(), pool.clone(), stop.clone());
        let capture = std::thread::spawn(move || {
            let sem = Arc::new(Semaphore::new(8));
            loop {
                if cap_stop.load(Ordering::Relaxed) {
                    break;
                }
                let Some(planes) = cap_pool.take(2, 2, &cap_stop) else { break; };
                match cap_queue.push(frame(planes, &sem)) {
                    PushOutcome::Stored(old) => {
                        if let Some(old) = old {
                            cap_pool.give(old.planes);
                        }
                    }
                    PushOutcome::Closed(frame) => {
                        cap_pool.give(frame.planes);
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = done_tx.send(());
        });
        std::thread::sleep(Duration::from_millis(50));
        queue.close();
        stop.store(true, Ordering::Relaxed);
        assert!(done_rx.recv_timeout(Duration::from_secs(2)).is_ok(), "capture side must exit");
        capture.join().unwrap();
    }
}

#[cfg(test)]
mod stats_tests {
    use super::*;

    #[test]
    fn stage_mean_divides_by_the_window_frame_count() {
        assert_eq!(window_mean_ms(120 * 5_000, 120), 5.0);
        assert_eq!(window_mean_ms(60 * 2_500, 60), 2.5);
        assert_eq!(window_mean_ms(0, 0), 0.0);
    }
}

#[cfg(all(test, target_os = "linux", feature = "portal"))]
mod portal_hardware_tests {
    // Run on an unlocked desktop with saved Portal consent and VAAPI selected.
    // FFmpeg is used only for independent decode verification; desktop contents
    // are neither saved nor printed. These tests do not lock the real desktop
    // or replace system lock-screen acceptance in an isolated VM.
    use super::*;
    use crate::capture_setting::VideoCodec;

    struct Runner {
        stop: Arc<AtomicBool>,
        idr: Arc<AtomicBool>,
        rx: mpsc::Receiver<EncodedUnit>,
        job: Option<tokio::task::JoinHandle<Result<(), String>>>,
    }
    impl Drop for Runner {
        fn drop(&mut self) { self.stop.store(true, Ordering::Release); self.rx.close(); }
    }
    impl Runner {
        fn start(portal: Arc<crate::portal::PortalSession>, codec: VideoCodec) -> Self {
            let config = Config {
                input: portal.size(), portal: Some(portal), display: "wayland:portal".into(),
                output: None, fps: 60, gop: 120, cq: 18, abr: false, cpu: false, target_bps: 16_000_000,
                max_bps: 30_000_000, buffer_bits: 500_000, codec,
                chroma: crate::capture_setting::CHROMA_420, vaapi: true, wayland_source: None,
            };
            let (tx, rx) = mpsc::channel(4);
            let stop = Arc::new(AtomicBool::new(false));
            let idr = Arc::new(AtomicBool::new(false));
            let worker_stop = stop.clone();
            let worker_idr = idr.clone();
            let job = tokio::task::spawn_blocking(move || run(config, tx, worker_stop, worker_idr, Arc::new(Semaphore::new(4))));
            Self { stop, idr, rx, job: Some(job) }
        }
        async fn frame(&mut self) -> Vec<u8> {
            tokio::time::timeout(Duration::from_secs(10), self.rx.recv()).await.unwrap()
                .expect("native capture stopped").data
        }
        async fn hevc_idr(&mut self) -> Vec<u8> {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let frame = self.frame().await;
                    let nals = crate::hevc::payload(usize::MAX, &frame).unwrap();
                    if nals.iter().any(|nal| (16..=21).contains(&((nal[0] >> 1) & 63))) { return frame; }
                }
            }).await.expect("requested HEVC IDR did not arrive")
        }
        async fn finish(mut self) {
            self.stop.store(true, Ordering::Release);
            self.rx.close();
            tokio::time::timeout(Duration::from_secs(2), self.job.take().unwrap()).await
                .expect("native encoder did not stop").unwrap().unwrap();
        }
    }
    fn decoded_is_black(data: &[u8], codec: VideoCodec) -> bool {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let format = if codec == VideoCodec::H265 { "hevc" } else { "h264" };
        let mut decoder = Command::new("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-f", format,
            "-i", "pipe:0", "-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        // Concurrent writing avoids filling stdin while the decoder is blocked on raw RGB output.
        let mut input = decoder.stdin.take().unwrap();
        let encoded = data.to_vec();
        let writer = std::thread::spawn(move || input.write_all(&encoded));
        let decoded = decoder.wait_with_output().unwrap();
        writer.join().unwrap().unwrap();
        assert!(decoded.status.success() && !decoded.stdout.is_empty(), "native frame decode failed");
        decoded.stdout.iter().all(|&value| value <= 8)
    }
    fn resources() -> (usize, u64) {
        let fds = std::fs::read_dir("/proc/self/fd").unwrap().count();
        let rss = std::fs::read_to_string("/proc/self/status").unwrap().lines()
            .find(|line| line.starts_with("VmRSS:")).unwrap().split_whitespace().nth(1).unwrap().parse().unwrap();
        (fds, rss)
    }
    async fn reopen(portal: Arc<crate::portal::PortalSession>) {
        tokio::task::spawn_blocking(move || {
            portal.end();
            assert!(portal.recover(&AtomicBool::new(false)).unwrap());
        }).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires an unlocked Portal desktop and saved consent"]
    async fn portal_snapshot_after_dma_initialization() {
        let _ = env_logger::builder().is_test(true).try_init();
        tokio::task::spawn_blocking(|| {
            let mut portal = crate::portal::PortalSession::open().unwrap();
            let (locked, watch) = tokio::sync::watch::channel(Some(false));
            portal.test_lock_watch(watch);
            assert!(matches!(portal.with_dmabuf(&mut None, |_, _| Ok(())).unwrap(), crate::portal::DmaCapture::Frame(())));
            let (width, height) = portal.size();
            let mut pixels = vec![0; width as usize * height as usize * 4];
            for state in [Some(true), None, Some(false)] {
                locked.send(state).unwrap();
                portal.pause();
                portal.capture(&mut pixels).unwrap();
                assert!(pixels.chunks_exact(4).any(|p| p[..3].iter().any(|&v| v > 8)),
                    "healthy snapshot was blanked for lock state {state:?}");
                println!("snapshot_lock_state={state:?} valid_frame=true");
            }
        }).await.unwrap();
    }

    // RUST_LOG=info cargo test --release --locked --features wayland,portal,inproc-av portal_five_minute_endurance_with_full_decode -- --ignored --nocapture
    // Run for five minutes, independently decode every output frame, require equal
    // encoded/decoded counts and no decode errors, and report CPU, RSS and FDs.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "five-minute real Portal/VAAPI run; FFmpeg is used only as an independent decoder"]
    async fn portal_five_minute_endurance_with_full_decode() {
        use std::process::Stdio;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let _ = env_logger::builder().is_test(true).try_init();
        let session = tokio::task::spawn_blocking(crate::portal::PortalSession::open).await.unwrap().unwrap();
        let mut runner = Runner::start(Arc::new(session), VideoCodec::H265);
        let mut decoder = tokio::process::Command::new("ffmpeg").args([
            "-hide_banner", "-loglevel", "error", "-nostats", "-threads", "2", "-f", "hevc", "-i", "pipe:0",
            "-progress", "pipe:1", "-fps_mode", "passthrough", "-f", "null", "/dev/null",
        ]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
        let mut input = decoder.stdin.take().unwrap();
        let mut errors = decoder.stderr.take().unwrap();
        let error_reader = tokio::spawn(async move {
            let mut total = 0usize;
            let mut buffer = [0; 2048];
            loop {
                let count = errors.read(&mut buffer).await.unwrap();
                if count == 0 { return total; }
                total += count;
            }
        });
        let output = decoder.stdout.take().unwrap();
        let progress_reader = tokio::spawn(async move {
            let mut lines = BufReader::new(output).lines();
            let mut frames = 0u64;
            while let Some(line) = lines.next_line().await.unwrap() {
                if let Some(count) = line.strip_prefix("frame=") { frames = count.trim().parse().unwrap(); }
            }
            frames
        });
        let ticks = || {
            let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
            let fields: Vec<_> = stat.split_once(") ").unwrap().1.split_whitespace().collect();
            fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()
        };
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
        let started = Instant::now();
        let mut last_report = started;
        let mut last_ticks = ticks();
        let mut frames = 0u64;
        while started.elapsed() < Duration::from_secs(300) {
            let data = runner.frame().await;
            tokio::time::timeout(Duration::from_secs(5), input.write_all(&data)).await
                .expect("verification decoder stopped consuming").unwrap();
            frames += 1;
            if last_report.elapsed() >= Duration::from_secs(30) {
                let now_ticks = ticks();
                let cpu = (now_ticks - last_ticks) as f64 / hz / last_report.elapsed().as_secs_f64() * 100.0;
                let (fds, rss_kb) = resources();
                println!("endurance elapsed_s={} encoded_frames={} cpu_percent={cpu:.2} fds={fds} rss_kb={rss_kb}",
                    started.elapsed().as_secs(), frames);
                last_ticks = now_ticks; last_report = Instant::now();
            }
        }
        runner.finish().await;
        drop(input);
        assert!(tokio::time::timeout(Duration::from_secs(15), decoder.wait()).await.unwrap().unwrap().success());
        assert_eq!(error_reader.await.unwrap(), 0, "verification decoder reported errors");
        let decoded = progress_reader.await.unwrap();
        assert_eq!(decoded, frames, "decoder lost encoded frames");
        println!("portal_endurance_passed duration_s={:.2} encoded_frames={} decoded_frames={} decode_errors=0",
            started.elapsed().as_secs_f64(), frames, decoded);
    }

    // RUST_LOG=info cargo test --release --locked --features wayland,portal,inproc-av portal_restart_resources_and_injected_lock_recovery -- --ignored --nocapture
    // Recreate the Portal session 20 times, check resource growth, then inject
    // locked/unknown/unlocked observations to check healthy-frame passthrough.
    // Actually close/restore the source to check placeholder black and recovery.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires an unlocked Portal desktop, saved consent, VAAPI and FFmpeg decode verification"]
    async fn portal_restart_resources_and_injected_lock_recovery() {
        let _ = env_logger::builder().is_test(true).try_init();
        let mut session = tokio::task::spawn_blocking(crate::portal::PortalSession::open).await.unwrap().unwrap();
        // Inject only the lock observation; actual session closure/recovery and GPU encoding remain real.
        // This does not lock the user's desktop or bypass the isolated-VM acceptance guard.
        let (locked, watch) = tokio::sync::watch::channel(Some(false));
        session.test_lock_watch(watch);
        let portal = Arc::new(session);
        let mut snapshots = Vec::new();
        for cycle in 0..20 {
            let codec = if cycle % 2 == 0 { VideoCodec::H264 } else { VideoCodec::H265 };
            let mut runner = Runner::start(portal.clone(), codec);
            let frame = runner.frame().await;
            assert!(!decoded_is_black(&frame, codec), "restarted stream stayed black");
            runner.finish().await;
            reopen(portal.clone()).await;
            let (fds, rss_kb) = resources();
            snapshots.push((fds, rss_kb));
            println!("restart_cycle={} fds={} rss_kb={}", cycle + 1, fds, rss_kb);
        }
        let warm = snapshots[3];
        let last = *snapshots.last().unwrap();
        assert!(last.0 <= warm.0 + 2, "file descriptors grew across reconnects");
        assert!(last.1 <= warm.1 + 32 * 1024, "resident memory grew across reconnects");

        let mut runner = Runner::start(portal.clone(), VideoCodec::H265);
        assert!(!decoded_is_black(&runner.hevc_idr().await, VideoCodec::H265));
        for state in [Some(true), None, Some(false)] {
            locked.send(state).unwrap();
            portal.pause();
            runner.idr.store(true, Ordering::Release);
            assert!(!decoded_is_black(&runner.hevc_idr().await, VideoCodec::H265),
                "healthy DMA source was blanked for lock state {state:?}");
            assert!(matches!(portal.with_dmabuf(&mut None, |_, _| Ok(())).unwrap(), crate::portal::DmaCapture::Frame(())));
            println!("dma_lock_state={state:?} valid_frame=true");
        }
        for cycle in 0..3 {
            locked.send(Some(true)).unwrap();
            portal.end();
            runner.idr.store(true, Ordering::Release);
            assert!(decoded_is_black(&runner.hevc_idr().await, VideoCodec::H265), "closed Portal source did not produce placeholder frame");
            assert!(matches!(portal.with_dmabuf(&mut None, |_, _| Ok(())).unwrap(), crate::portal::DmaCapture::Cpu));
            locked.send(Some(false)).unwrap();
            let session = portal.clone();
            tokio::task::spawn_blocking(move || { session.recover(&AtomicBool::new(false)).unwrap(); }).await.unwrap();
            runner.idr.store(true, Ordering::Release);
            assert!(!decoded_is_black(&runner.hevc_idr().await, VideoCodec::H265), "desktop did not recover after unlock observation");
            println!("injected_lock_cycle={} source_closed=true placeholder_black=true same_arc_recovered=true", cycle + 1);
        }
        runner.finish().await;
        println!("portal_restart_resources_passed cycles=20 fd_growth={} rss_growth_kb={} injected_lock_cycles=3",
            last.0 as i64 - warm.0 as i64, last.1 as i64 - warm.1 as i64);
    }
}

#[derive(Default)]
struct WaylandCopyTimeout {
    ordinary_started: Option<Instant>,
}
impl WaylandCopyTimeout {
    const LIMIT: Duration = Duration::from_secs(3);

    fn observe(&mut self, damage: bool, ready: bool, attempt: Instant, now: Instant) -> Result<(), String> {
        // Damage-only copies may legitimately wait indefinitely on a static
        // desktop. Ordinary copies use the legacy Wayland capture time budget.
        if damage || ready {
            self.ordinary_started = None;
        } else {
            let started = *self.ordinary_started.get_or_insert(attempt);
            if now.saturating_duration_since(started) >= Self::LIMIT {
                return Err("Wayland DMA-BUF ordinary capture timed out".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod wayland_copy_timeout_tests {
    use super::*;

    #[test]
    fn ordinary_copy_returns_error_after_three_seconds_of_pending() {
        let start = Instant::now();
        let mut timeout = WaylandCopyTimeout::default();
        assert!(timeout.observe(false, false, start, start).is_ok());
        let almost = start + Duration::from_millis(2999);
        assert!(timeout.observe(false, false, almost, almost).is_ok());
        let deadline = start + Duration::from_secs(3);
        assert!(timeout.observe(false, false, deadline, deadline).is_err());
    }

    #[test]
    fn successful_copy_resets_budget_for_the_next_fixed_rate_copy() {
        let start = Instant::now();
        let mut timeout = WaylandCopyTimeout::default();
        assert!(timeout.observe(false, false, start, start).is_ok());
        let ready = start + Duration::from_millis(2900);
        assert!(timeout.observe(false, true, ready, ready).is_ok());
        let second = start + Duration::from_secs(8);
        assert!(timeout.observe(false, false, second, second).is_ok());
        let deadline = second + Duration::from_secs(3);
        assert!(timeout.observe(false, false, deadline, deadline).is_err());
    }

    #[test]
    fn static_damage_copies_do_not_inherit_or_arm_timeout() {
        let start = Instant::now();
        let mut timeout = WaylandCopyTimeout::default();
        assert!(timeout.observe(false, false, start, start).is_ok());
        let idle = start + Duration::from_secs(60);
        assert!(timeout.observe(true, false, idle, idle).is_ok());
        let still_idle = idle + Duration::from_secs(600);
        assert!(timeout.observe(true, false, still_idle, still_idle).is_ok());
        assert!(timeout.observe(false, false, still_idle, still_idle).is_ok());
    }
}

/// No raw-video pipe, CPU mapping or host upload. The C lease owns the buffer
/// until vaapi_packet synchronizes encoding and copies only the compressed packet.
fn run_wayland_vaapi(
    config: &Config, engine: &SafeVaapiEngine, units: mpsc::Sender<EncodedUnit>,
    stop: Arc<AtomicBool>, idr: Arc<AtomicBool>, budget: Arc<Semaphore>,
) -> Result<(), String> {
    let _capture = crate::wayland::DmaCaptureGuard::acquire()?;
    let dynamic = std::env::var("UU_WAYLAND_DYNAMIC_FPS").as_deref() != Ok("0");
    let mut schedule = crate::wayland::pacing::CaptureSchedule::new(Instant::now(), config.fps);
    let mut pacing = crate::wayland::pacing::FramePacing::new(dynamic);
    let mut copy_timeout = WaylandCopyTimeout::default();
    let handle = tokio::runtime::Handle::current();
    let mut report = Instant::now();
    let (mut changed_count, mut keepalive_count) = (0u64,0u64);
    while !stop.load(Ordering::Relaxed) && !units.is_closed() {
        while Instant::now() < schedule.deadline() {
            if stop.load(Ordering::Relaxed) || units.is_closed() { return Ok(()); }
            std::thread::sleep(schedule.deadline().saturating_duration_since(Instant::now()).min(Duration::from_millis(10)));
        }
        let Some(permit) = acquire(&budget, &units, &handle) else { return Ok(()); };
        if stop.load(Ordering::Relaxed) { return Ok(()); }
        let mut packet = None;
        let damage = pacing.wait_for_damage();
        let attempt = Instant::now();
        crate::wayland::ensure_live_capture_source(config.wayland_source)?;
        let captured = crate::wayland::capture_dmabuf(damage, |frame| {
            if (frame.width,frame.height) != config.input { return Err("Wayland DMA-BUF size changed".into()); }
            let code = unsafe { vaapi_import_frame(engine.0, frame) };
            if code != 0 { return Err(format!("Wayland VAAPI DMA-BUF import failed ({code})")); }
            packet = Some(vaapi_packet(engine, &idr)?);
            Ok(())
        })?;
        // Checked after the C capture lock is released so acquiring SELECTION.lock() cannot
        // invert lock order with bind_wayland(), while guaranteeing happens-before visibility
        // against any concurrent desktop takeover or monitor switch.
        crate::wayland::ensure_live_capture_source(config.wayland_source)?;
        copy_timeout.observe(damage, captured, attempt, Instant::now())?;
        if captured {
            if !pacing.has_frame() {
                log::info!("Native Wayland VAAPI pipeline=dma-buf zero_cpu_copy=true source={}x{} dynamic_fps={}",config.input.0,config.input.1,dynamic);
            }
            changed_count += 1;
        } else if pacing.keepalive_due(Instant::now(), idr.load(Ordering::Acquire)) {
            // The last imported surface remains leased by VAAPI. The pending
            // screencopy targets the alternate buffer, so this surface is stable.
            packet = Some(vaapi_packet(engine,&idr)?);
            keepalive_count += 1;
        }
        let mut encoded = false;
        if let Some(data) = packet {
            if !data.is_empty() {
                if units.blocking_send(EncodedUnit { data, permit, completed_at: Instant::now(), is_new: captured, stages: None }).is_err() { return Ok(()); }
                pacing.sent(Instant::now());
                encoded = true;
            }
        }
        if report.elapsed() >= Duration::from_secs(5) {
            log::info!("Wayland VAAPI cadence: seconds={:.2} changed={} keepalive={} target_fps={} dynamic={}",report.elapsed().as_secs_f64(),changed_count,keepalive_count,config.fps,dynamic);
            report=Instant::now(); changed_count=0; keepalive_count=0;
        }
        schedule.completed(Instant::now(), encoded);
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux", feature = "wayland"))]
mod wayland_hardware_tests {
    use super::*;
    fn is_idr(bytes: &[u8]) -> bool {
        bytes.windows(4).any(|w| w[..3] == [0,0,1] && w[3] & 31 == 5)
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires an unlocked wlroots desktop, UU_WAYLAND_DMABUF=1, Intel/AMD VAAPI and a static test scene"]
    async fn wayland_dma_idle_idr_and_restarts() {
        assert_eq!(std::env::var("UU_WAYLAND_DMABUF").as_deref(), Ok("1"));
        let input = crate::wayland::init().expect("native Wayland desktop");
        let config = || Config {
            portal: None, display: "wayland:native".into(), input, output: None,
            fps: 30, gop: 15, cq: 26, abr: false, cpu: false, target_bps: 1_500_000, max_bps: 2_000_000,
            buffer_bits: 250_000, codec: crate::capture_setting::VideoCodec::H264,
            chroma: crate::capture_setting::CHROMA_420, vaapi: true, wayland_source: None,
        };
        let fd_count = || std::fs::read_dir("/proc/self/fd").unwrap().count();
        let mut warm_fds = 0;
        for cycle in 0..10 {
            let (tx, mut rx) = mpsc::channel(4);
            let stop = Arc::new(AtomicBool::new(false));
            let idr = Arc::new(AtomicBool::new(false));
            let job = tokio::task::spawn_blocking({
                let (config, stop, idr) = (config(), stop.clone(), idr.clone());
                move || run(config, tx, stop, idr, Arc::new(Semaphore::new(4)))
            });
            let first = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
            assert!(is_idr(&first.data), "restart must start with an IDR");
            assert!(first.is_new, "initial capture is a new frame");
            drop(first);
            // Drain initial output damage, then request an IDR during the idle wait.
            let deadline = Instant::now() + Duration::from_secs(3);
            while let Ok(Some(frame)) = tokio::time::timeout(Duration::from_millis(100), rx.recv()).await {
                drop(frame);
                assert!(Instant::now() < deadline, "test scene is not static");
            }
            idr.store(true, Ordering::Release);
            let forced = tokio::time::timeout(Duration::from_millis(500), async {
                loop {
                    let frame = rx.recv().await.expect("encoder ended before requested IDR");
                    if is_idr(&frame.data) { return frame; }
                }
            }).await.expect("idle PLI/IDR request must not wait for screen damage");
            assert!(!forced.is_new, "IDR from the retained surface is not a new frame");
            drop(forced);
            assert!(tokio::time::timeout(Duration::from_millis(75), rx.recv()).await.is_err(), "test scene must remain idle");
            // Stop with a damage-only screencopy outstanding; cleanup must not hang.
            stop.store(true, Ordering::Release);
            drop(rx);
            tokio::time::timeout(Duration::from_secs(2), job).await.unwrap().unwrap().unwrap();
            if cycle == 1 { warm_fds = fd_count(); }
        }
        assert!(fd_count() <= warm_fds + 4, "file descriptors grew across native restarts");
        println!("native_wayland_restart_pass cycles=10 idle_idr=true cancellation_bounded=true fd_growth={}", fd_count() as isize - warm_fds as isize);
    }
}
