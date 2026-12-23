//! One negotiated video m-line/SSRC, with codec-specific payload types.
//! A single RTP sequence/timestamp survives format changes (never two independent SSRC timelines).
use std::{any::Any, sync::atomic::{AtomicBool, Ordering}, time::{Duration, Instant}};
use async_trait::async_trait;
use tokio::sync::Mutex;
use webrtc::{error::{Error, Result}, media::Sample, rtp::{packet::Packet, header::Header, packetizer::Payloader}};
use webrtc::rtp_transceiver::rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType};
use webrtc::track::track_local::{TrackLocal, TrackLocalContext, track_local_static_rtp::TrackLocalStaticRTP};
use crate::capture_setting::VideoCodec;

/// Official SDK GetSupportedFormats constructs H265 with an empty parameter map.
pub fn register_hevc(media: &mut webrtc::api::media_engine::MediaEngine) -> Result<()> {
    media.register_codec(RTCRtpCodecParameters { capability: RTCRtpCodecCapability {
        mime_type: VideoCodec::H265.mime().into(), clock_rate: 90_000,
        rtcp_feedback: vec![webrtc::rtp_transceiver::RTCPFeedback { typ: "nack".into(), parameter: String::new() },
            webrtc::rtp_transceiver::RTCPFeedback { typ: "nack".into(), parameter: "pli".into() }],
        ..Default::default() }, payload_type: 126, ..Default::default() }, RTPCodecType::Video)
}

/// Pace only bursts large enough to queue multiple ordinary frame budgets.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PaceConfig { pub cap_kbps: u32, pub fps: u32, pub enabled: bool, pub span_ms: u32 }

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
enum LatencyMode { #[default] Safe, Balanced, Fast, Ultra }
impl LatencyMode {
    fn span_ms(self)->u32 {match self {Self::Safe=>80,Self::Balanced=>40,Self::Fast|Self::Ultra=>20}}
    fn playout_max_ms(self)->u16 {match self {Self::Safe=>40_950,Self::Balanced=>80,Self::Fast=>30,Self::Ultra=>10}}
}
#[derive(Debug,Default)]
struct LatencyControl {
    mode:LatencyMode,
    last:Option<Instant>,
    fast:u8,
    balanced:u8,
    ever_limited:bool,
    ultra_since:Option<Instant>,
    ultra_reports:u8,
    ultra_blocked_until:Option<Instant>,
    poor_render:u8,
    twcc_hold_until:Option<Instant>,
    twcc_clean_until:Option<Instant>,
    twcc_rtt_spikes:u8,
}
impl LatencyControl {
    fn expire(&mut self, now:Instant) {
        if self.last.is_none_or(|last|now.saturating_duration_since(last)>Duration::from_secs(6)) {
            self.mode=LatencyMode::Safe;
            self.fast=0;self.balanced=0;self.last=None;
            self.ultra_since=None;self.ultra_reports=0;self.poor_render=0;
            self.twcc_clean_until=None;self.twcc_rtt_spikes=0;
        }
    }
    fn leave_ultra(&mut self, now:Instant, hold:Duration) {
        if self.mode==LatencyMode::Ultra {self.mode=LatencyMode::Fast;}
        self.ultra_since=None;self.ultra_reports=0;self.poor_render=0;
        self.ultra_blocked_until=Some(now+hold);
    }
    fn observe_render(&mut self, now:Instant, received:f64, rendered:f64) {
        if self.mode!=LatencyMode::Ultra || !received.is_finite() || !rendered.is_finite() || received<8. || rendered<0. {
            self.poor_render=0;return;
        }
        let poor=rendered<received*0.75 && received-rendered>=3.;
        self.poor_render=if poor {self.poor_render.saturating_add(1)}else{0};
        if self.poor_render>=2 || (poor && rendered<received*0.5) {
            self.leave_ultra(now,Duration::from_secs(120));
        }
    }
    fn observe(&mut self, now:Instant, loss:f32, rtt:Option<f64>, pressure:Option<crate::video_governor::SendPressure>) {
        self.expire(now);
        // Deterioration must act immediately, even if two RR blocks arrive together.
        let queue=pressure.is_some_and(|p|p.frames>=3 && p.queued_frames>=2
            && p.queued_frames.saturating_mul(4)>=p.frames);
        // A fresh, clean *video arrival* window can reject one isolated
        // RTT spike on a relay. Never override loss, sender backlog, severe
        // RTT, or a second elevated report; stale feedback restores old behavior.
        let elevated=rtt.is_some_and(|v|v>60. && v<=150.) && loss<0.5 && !queue;
        if elevated {self.twcc_rtt_spikes=self.twcc_rtt_spikes.saturating_add(1);}
        else {self.twcc_rtt_spikes=0;}
        let isolated_spike=elevated && self.twcc_rtt_spikes==1
            && self.twcc_clean_until.is_some_and(|until|now<=until);
        if self.mode==LatencyMode::Ultra && (loss>=0.5 || (rtt.is_some_and(|rtt|rtt>60.) && !isolated_spike) || queue) {
            self.leave_ultra(now,Duration::from_secs(10));
        }
        if loss>=3. || rtt.is_some_and(|rtt|rtt>180.) || (queue && rtt.is_some_and(|rtt|rtt>80.)) {
            self.leave_ultra(now,Duration::from_secs(10));
            self.mode=LatencyMode::Safe;
            self.fast=0;self.balanced=0;
            self.last=Some(now);
            return;
        }
        let Some(rtt)=rtt.filter(|rtt|rtt.is_finite() && *rtt>0.) else {return;};
        let good=loss<1. && rtt<=80. && !queue;
        let moderate=loss<3. && rtt<=150. && !queue;
        // Promotion requires separate, fresh reports. A modest RTT spike
        // between 80 and 120 ms does not instantly demote a healthy stream.
        if self.mode==LatencyMode::Fast && (loss>=1. || (rtt>120. && !isolated_spike) || queue) {
            self.mode=if moderate {LatencyMode::Balanced}else{LatencyMode::Safe};
            self.fast=0;
        }
        if self.mode==LatencyMode::Balanced && !moderate {self.mode=LatencyMode::Safe;self.balanced=0;}
        if self.last.is_some_and(|last|now.saturating_duration_since(last)<Duration::from_millis(250)) {return;}
        self.last=Some(now);
        if self.twcc_hold_until.is_some_and(|until|now<until) {
            self.fast=0;self.balanced=0;
            return;
        }
        self.fast=if good {self.fast.saturating_add(1)}else{0};
        self.balanced=if moderate {self.balanced.saturating_add(1)}else{0};
        if self.fast>=3 && self.mode!=LatencyMode::Ultra {self.mode=LatencyMode::Fast;}
        else if self.balanced>=3 && self.mode==LatencyMode::Safe {self.mode=LatencyMode::Balanced;}
        // Keep the verified 30ms Fast mode as fallback. Only try a 10ms
        // maximum after a stricter sustained zero-loss, very-low-RTT period.
        let ultra_good=loss==0. && rtt<=35. && !queue
            && self.ultra_blocked_until.is_none_or(|until|now>=until);
        if ultra_good {
            let since=*self.ultra_since.get_or_insert(now);
            self.ultra_reports=self.ultra_reports.saturating_add(1);
            if self.mode==LatencyMode::Fast && self.ultra_reports>=5
                && now.saturating_duration_since(since)>=Duration::from_secs(2) {
                self.mode=LatencyMode::Ultra;
            }
        } else {self.ultra_since=None;self.ultra_reports=0;}
        self.ever_limited|=self.mode!=LatencyMode::Safe;
    }
}
#[derive(Clone,Copy,Debug)]
pub(crate) struct LatencyProfile { pub span_ms:u32, pub playout_max_ms:Option<u16> }


#[derive(Debug)]
struct BurstPlan { group: usize, groups: usize, span: Duration }
impl BurstPlan {
    fn new(packets: usize, bytes: usize, config: Option<PaceConfig>) -> Option<Self> {
        let config = config?;
        if !config.enabled || config.cap_kbps == 0 || config.fps == 0 || packets <= 4 { return None; }
        let frame_budget = u64::from(config.cap_kbps) * 125 / u64::from(config.fps);
        if (bytes as u64) <= (frame_budget * 2).max(16 * 1024) { return None; }
        // 2x encoder ceiling gives headroom for VBR/IDR while smoothing the
        // initial burst. Bound *added* delay even for a very large keyframe.
        let micros=(bytes as u64).saturating_mul(4_000) / u64::from(config.cap_kbps);
        let span=Duration::from_micros(micros.min(u64::from(config.span_ms.min(80))*1000));
        let group=packets.div_ceil(16).max(4);
        let groups=packets.div_ceil(group);
        (groups>1 && span>=Duration::from_millis(6)).then_some(Self {group,groups,span})
    }
    fn delay(&self, index: usize) -> Option<Duration> {
        if index == 0 || index % self.group != 0 { return None; }
        Some(self.span * (index / self.group) as u32 / (self.groups-1) as u32)
    }
}

#[derive(Debug)]
struct SendWindow { start: Instant, bytes: u64, frames: u32, queued_frames: u32 }
impl SendWindow {
    fn new(now: Instant) -> Self { Self {start:now,bytes:0,frames:0,queued_frames:0} }
    fn record(&mut self, bytes: usize, age: Duration) {
        self.bytes=self.bytes.saturating_add(bytes as u64);
        self.frames=self.frames.saturating_add(1);
        if age>=Duration::from_millis(80) { self.queued_frames=self.queued_frames.saturating_add(1); }
    }
    fn sample(&mut self, now: Instant) -> Option<crate::video_governor::SendPressure> {
        let elapsed=now.saturating_duration_since(self.start);
        if elapsed<Duration::from_millis(250) { return None; }
        let old=std::mem::replace(self,Self::new(now));
        if elapsed>Duration::from_secs(15) || old.frames<3 { return None; }
        let sent_kbps=((old.bytes as f64 * 8.) / elapsed.as_secs_f64() / 1000.) as u32;
        Some(crate::video_governor::SendPressure {sent_kbps,queued_frames:old.queued_frames,frames:old.frames})
    }
}

#[derive(Debug)]
struct Timeline { sequence: u16, timestamp: u32, origin: Option<(std::time::Instant, u32, u128)>, h264: webrtc::rtp::codecs::h264::H264Payloader }
#[derive(Debug)]
pub struct VideoTrack {
    h264: TrackLocalStaticRTP, h265: TrackLocalStaticRTP,
    has_h264: AtomicBool, has_h265: AtomicBool, timeline: Mutex<Timeline>,
    progress: tokio::sync::watch::Sender<(u64, VideoCodec)>,
    send_window: std::sync::Mutex<SendWindow>,
    latency:std::sync::Mutex<LatencyControl>,
    low_latency_enabled:bool,
    playout_enabled:bool,
    negotiated_playout:AtomicBool,
    last_interaction:std::sync::Mutex<Option<Instant>>,
    interactive_enabled:bool,
    probe_feedback:std::sync::OnceLock<std::sync::Arc<crate::twcc::Feedback>>,
}
impl VideoTrack {
    pub fn new() -> Self {
        let track = |codec: VideoCodec| TrackLocalStaticRTP::new(
            RTCRtpCodecCapability { mime_type: codec.mime().into(), clock_rate: 90_000, ..Default::default() },
            "video_0".into(), "video_0".into());
        let (progress, _) = tokio::sync::watch::channel((0, VideoCodec::H264));
        Self { progress, probe_feedback:Default::default(), send_window: std::sync::Mutex::new(SendWindow::new(Instant::now())),
            latency:std::sync::Mutex::new(LatencyControl::default()),
            low_latency_enabled:std::env::var("UU_VIDEO_LOW_LATENCY").as_deref()!=Ok("0"),
            playout_enabled:std::env::var("UU_VIDEO_PLAYOUT_DELAY").as_deref()!=Ok("0"),
            negotiated_playout:AtomicBool::new(false), last_interaction:std::sync::Mutex::new(None),
            interactive_enabled:std::env::var("UU_VIDEO_INTERACTIVE_FPS").as_deref()!=Ok("0"), h264: track(VideoCodec::H264), h265: track(VideoCodec::H265), has_h264: AtomicBool::new(false),
            has_h265: AtomicBool::new(false), timeline: Mutex::new(Timeline { sequence: rand::random(), timestamp: rand::random(), origin: None, h264: Default::default() }) }
    }
    pub(crate) fn enable_media_probe(&self,feedback:std::sync::Arc<crate::twcc::Feedback>) {
        let _=self.probe_feedback.set(feedback);
    }
    pub fn supports(&self, codec: VideoCodec) -> bool {
        match codec { VideoCodec::H264 => &self.has_h264, VideoCodec::H265 => &self.has_h265 }.load(Ordering::Acquire)
    }
    pub fn revision(&self) -> u64 { self.progress.borrow().0 }
    /// Format-change RPC success follows a transmitted frame, including a negotiated fallback.
    pub async fn wait_for_applied(&self, since: u64, settings: &tokio::sync::watch::Sender<crate::capture_setting::VideoSettings>) -> bool {
        let mut progress = self.progress.subscribe();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let (revision, codec) = *progress.borrow_and_update();
                if revision > since && codec == settings.borrow().codec { return true; }
                if progress.changed().await.is_err() { return false; }
            }
        }).await.unwrap_or(false)
    }
    /// Assign this frame's media time before packetization, including idle gaps.
    pub async fn write_sample_at(&self, codec: VideoCodec, sample: &Sample, completed_at: Instant, extensions: &[webrtc::rtp::extension::HeaderExtension]) -> Result<()> {
        self.write_sample_paced(codec,sample,completed_at,extensions,None).await
    }
    pub(crate) fn observe_latency(&self, at:Instant, loss:f32, rtt:Option<f64>, pressure:Option<crate::video_governor::SendPressure>) {
        if !self.low_latency_enabled {return;}
        let mut control=self.latency.lock().unwrap_or_else(|e|e.into_inner());
        let old=control.mode;
        control.observe(at,loss,rtt,pressure);
        if old!=control.mode {
            log::info!("Video latency profile: {:?} -> {:?}, pace_max_ms={}, playout_max_ms={}, rtt_ms={rtt:?}, loss={loss:.1}%",
                old,control.mode,control.mode.span_ms(),control.mode.playout_max_ms());
        }
    }
    pub(crate) fn observe_twcc_signal(&self,sample:crate::twcc::Sample,at:Instant) {
        if !self.low_latency_enabled {return;}
        let mut control=self.latency.lock().unwrap_or_else(|e|e.into_inner());
        let clean=sample.matched>=12 && sample.queue_ms<=15. && sample.growth_ms.abs()<=5.
            && sample.missing_percent<1. && at.saturating_duration_since(sample.at)<=Duration::from_millis(500);
        control.twcc_clean_until=clean.then_some(sample.at+Duration::from_millis(800));
    }
    pub(crate) fn note_twcc_congestion(&self,at:Instant) {
        if !self.low_latency_enabled {return;}
        let mut control=self.latency.lock().unwrap_or_else(|e|e.into_inner());
        let old=control.mode;
        control.leave_ultra(at,Duration::from_secs(10));
        if control.mode==LatencyMode::Fast {control.mode=LatencyMode::Balanced;}
        control.fast=0;control.balanced=0;
        control.twcc_hold_until=Some(at+Duration::from_secs(3));
        control.twcc_clean_until=None;
        if old!=control.mode {log::info!("Video latency profile: {:?} -> {:?} (TWCC queue growth)",old,control.mode);}
    }
    pub(crate) fn note_interaction(&self,at:Instant) {
        // Only the timestamp of authorized input is kept; never its contents.
        if self.interactive_enabled {
            *self.last_interaction.lock().unwrap_or_else(|e|e.into_inner())=Some(at);
        }
    }
    pub(crate) fn interactive_fast(&self,at:Instant)->bool {
        if !self.interactive_enabled || !self.low_latency_enabled {return false;}
        let recent=self.last_interaction.lock().unwrap_or_else(|e|e.into_inner())
            .is_some_and(|last|at.saturating_duration_since(last)<=Duration::from_millis(650));
        if !recent {return false;}
        let mut state=self.latency.lock().unwrap_or_else(|e|e.into_inner());
        state.expire(at);
        matches!(state.mode,LatencyMode::Fast|LatencyMode::Ultra)
    }
    pub(crate) fn observe_viewer_render(&self,nums:&[(String,f64)],at:Instant) {
        if !self.low_latency_enabled || !self.playout_enabled || !self.negotiated_playout.load(Ordering::Acquire) {return;}
        let get=|key:&str| nums.iter().find(|(k,_)|k==key).map(|(_,v)|*v);
        let (Some(received),Some(rendered))=(get("stats.avg_received_fps"),get("stats.avg_render_fps")) else {return;};
        let mut control=self.latency.lock().unwrap_or_else(|e|e.into_inner());
        let old=control.mode;
        control.observe_render(at,received,rendered);
        if old!=control.mode {log::info!("Video latency profile: {:?} -> {:?} (viewer render guard received_fps={received} render_fps={rendered})",old,control.mode);}
    }
    pub(crate) fn latency_profile(&self,at:Instant)->LatencyProfile {
        if !self.low_latency_enabled {return LatencyProfile{span_ms:80,playout_max_ms:None};}
        let mut control=self.latency.lock().unwrap_or_else(|e|e.into_inner());
        let old=control.mode;
        control.expire(at);
        if old!=control.mode {log::info!("Video latency profile: feedback stale, restoring safe pacing/playout");}
        let mode=control.mode;
        // When good feedback first enables a low playout maximum, advertise it
        // on all subsequent frames, including an unconstrained reset on fallback.
        let playout_max_ms=(control.ever_limited && self.playout_enabled
            && self.negotiated_playout.load(Ordering::Acquire)).then_some(mode.playout_max_ms());
        LatencyProfile{span_ms:mode.span_ms(),playout_max_ms}
    }
    // Synthetic lock pictures must not inherit a previously requested tight
    // rendering deadline. They are independent, sparse, high-priority pictures.
    pub(crate) fn locked_playout_reset(&self)->Option<webrtc::rtp::extension::HeaderExtension> {
        if !self.low_latency_enabled || !self.playout_enabled || !self.negotiated_playout.load(Ordering::Acquire) {return None;}
        self.latency.lock().unwrap_or_else(|e|e.into_inner()).ever_limited
            .then(||crate::rtp_metadata::playout_delay(LatencyMode::Safe.playout_max_ms()))
    }
    pub(crate) fn take_send_pressure(&self, now: Instant) -> Option<crate::video_governor::SendPressure> {
        self.send_window.lock().unwrap_or_else(|e|e.into_inner()).sample(now)
    }
    pub(crate) async fn write_sample_paced(&self, codec: VideoCodec, sample: &Sample, completed_at: Instant,
        extensions: &[webrtc::rtp::extension::HeaderExtension], pace: Option<PaceConfig>) -> Result<()> {
        if !self.supports(codec) { return Err(Error::ErrUnsupportedCodec); }
        let track = match codec { VideoCodec::H264 => &self.h264, VideoCodec::H265 => &self.h265 };
        if track.all_binding_paused().await { return Ok(()); }
        let mut state = self.timeline.lock().await;
        // Leave room for the RTP header and negotiated UU extensions below the 1200 byte MTU.
        let payloads = match codec {
            VideoCodec::H264 => state.h264.payload(1160, &sample.data).map_err(Error::Rtp)?,
            VideoCodec::H265 => crate::hevc::payload_bytes(1160, &sample.data).map_err(Error::new)?,
        };
        let count = payloads.len();
        let bytes = payloads.iter().map(|p| p.len()+28).sum();
        let plan = BurstPlan::new(count,bytes,pace);
        let started = tokio::time::Instant::now();
        // Age at dequeue, excluding the intentional pacing delay of *this* frame.
        let age = Instant::now().saturating_duration_since(completed_at);
        let mut complete = count > 0;
        let timestamp = {
            let at = completed_at;
            let base = state.timestamp;
            let (origin, stamp, next_tick) = state.origin.get_or_insert((at, base, 0));
            let real = (at.saturating_duration_since(*origin).as_nanos() * 90_000 + 500_000_000) / 1_000_000_000;
            // Distinct access units can share a completion time (one FFmpeg read).
            // Clamp before wrapping, so ties and long idle gaps are both safe.
            let ticks = real.max(*next_tick);
            *next_tick = ticks + 1;
            stamp.wrapping_add(ticks as u32)
        };
        state.timestamp = timestamp;
        // Use only real media packets on a recent live frame, before any
        // synthetic lock picture and without inserting dummy codec data.
        let probe=self.probe_feedback.get().zip(pace).and_then(|(feedback,pace)| {
            if !pace.enabled || age>Duration::from_millis(12) || count<4 {return None;}
            let mut sizes=[0usize;12];
            let len=count.min(sizes.len());
            for (slot,p) in sizes.iter_mut().zip(payloads.iter()) {*slot=p.len()+28;}
            feedback.begin_probe(Instant::now(),pace.cap_kbps,state.sequence,timestamp,&sizes[..len],pace.span_ms)
        });
        for (index, payload) in payloads.into_iter().enumerate() {
            let normal=plan.as_ref().and_then(|p|p.delay(index)).unwrap_or(Duration::ZERO);
            let delay=probe.as_ref().map_or(normal,|p|if index<p.count(){p.delay(index)}else{normal.max(p.delay(index))});
            if !delay.is_zero() {
                // Absolute deadlines avoid accumulating timer or send latency.
                tokio::time::sleep_until(started+delay).await;
            }
            let packet = Packet { header: Header { version: 2, sequence_number: state.sequence, timestamp,
                marker: index + 1 == count, ..Default::default() }, payload };
            state.sequence = state.sequence.wrapping_add(1);
            complete &= track.write_rtp_with_extensions(&packet, extensions).await? > 0;
            if probe.as_ref().is_some_and(|p|index+1==p.count()) && complete {
                if let Some(feedback)=self.probe_feedback.get() {feedback.seal_probe();}
            }
        }
        if complete {
            // Synthetic lock pictures use the unpaced wrapper; do not let their
            // intentionally sparse traffic influence live desktop congestion.
            if pace.is_some() {
                self.send_window.lock().unwrap_or_else(|e|e.into_inner()).record(bytes,age);
            }
            self.progress.send_modify(|value| { value.0 += 1; value.1 = codec; });
        }
        Ok(())
    }
}
#[async_trait]
impl TrackLocal for VideoTrack {
    async fn bind(&self, context: &TrackLocalContext) -> Result<RTCRtpCodecParameters> {
        let h264 = self.h264.bind(context).await.ok();
        let h265 = self.h265.bind(context).await.ok();
        self.has_h264.store(h264.is_some(), Ordering::Release);
        self.has_h265.store(h265.is_some(), Ordering::Release);
        let playout=context.header_extensions().iter().any(|v|v.uri==crate::rtp_metadata::PLAYOUT_DELAY_URI);
        self.negotiated_playout.store(playout,Ordering::Release);
        log::info!("Video track negotiated: h264={} h265={} playout-delay={playout}", h264.is_some(), h265.is_some());
        h264.or(h265).ok_or(Error::ErrUnsupportedCodec)
    }
    async fn unbind(&self, context: &TrackLocalContext) -> Result<()> {
        self.negotiated_playout.store(false,Ordering::Release);
        *self.latency.lock().unwrap_or_else(|e|e.into_inner())=LatencyControl::default();
        *self.last_interaction.lock().unwrap_or_else(|e|e.into_inner())=None;
        if self.has_h264.swap(false, Ordering::AcqRel) { self.h264.unbind(context).await?; }
        if self.has_h265.swap(false, Ordering::AcqRel) { self.h265.unbind(context).await?; }
        Ok(())
    }
    fn id(&self) -> &str { "video_0" }
    fn stream_id(&self) -> &str { "video_0" }
    fn kind(&self) -> RTPCodecType { RTPCodecType::Video }
    fn as_any(&self) -> &dyn Any { self }
}

#[cfg(test)]
mod tests {
    use super::*;
    use webrtc::{api::{APIBuilder, media_engine::MediaEngine}, peer_connection::configuration::RTCConfiguration};
    fn register_new_frame(media: &mut MediaEngine) {
        media.register_header_extension(
            webrtc::rtp_transceiver::rtp_codec::RTCRtpHeaderExtensionCapability {
                uri: crate::rtp_metadata::NEW_FRAME_URI.into(),
            },
            RTPCodecType::Video, None,
        ).unwrap();
    }
    async fn negotiate(h264: bool, hevc: bool) {
        let mut remote_media = MediaEngine::default();
        if h264 { remote_media.register_codec(RTCRtpCodecParameters { capability: RTCRtpCodecCapability {
            mime_type: VideoCodec::H264.mime().into(), clock_rate: 90_000,
            sdp_fmtp_line: "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f".into(), ..Default::default()
        }, payload_type: 102, ..Default::default() }, RTPCodecType::Video).unwrap(); }
        if hevc { register_hevc(&mut remote_media).unwrap(); }
        register_new_frame(&mut remote_media);
        if hevc {crate::rtp_metadata::register_playout_delay(&mut remote_media).unwrap();}
        let (remote_setting, host_setting, router) = crate::test_network::virtual_network().await;
        let remote = APIBuilder::new().with_setting_engine(remote_setting).with_media_engine(remote_media).build().new_peer_connection(RTCConfiguration::default()).await.unwrap();
        remote.add_transceiver_from_kind(RTPCodecType::Video, None).await.unwrap();
        let mut media = MediaEngine::default(); media.register_default_codecs().unwrap(); register_hevc(&mut media).unwrap();
        register_new_frame(&mut media);
        crate::rtp_metadata::register_playout_delay(&mut media).unwrap();
        let host = APIBuilder::new().with_setting_engine(host_setting).with_media_engine(media).build().new_peer_connection(RTCConfiguration::default()).await.unwrap();
        let (packets_tx, mut packets_rx) = tokio::sync::mpsc::unbounded_channel();
        remote.on_track(Box::new(move |remote_track, _, _| {
            let packets_tx = packets_tx.clone();
            Box::pin(async move {
                tokio::spawn(async move {
                    while let Ok((packet, _)) = remote_track.read_rtp().await {
                        if packets_tx.send((packet,Instant::now())).is_err() { break; }
                    }
                });
            })
        }));
        let track = std::sync::Arc::new(VideoTrack::new());
        host.add_track(track.clone()).await.unwrap();
        let offer = remote.create_offer(None).await.unwrap();
        let mut gathered = remote.gathering_complete_promise().await;
        remote.set_local_description(offer).await.unwrap();
        gathered.recv().await;
        host.set_remote_description(remote.local_description().await.unwrap()).await.unwrap();
        let answer = host.create_answer(None).await.unwrap();
        assert_eq!(answer.sdp.contains("H265/90000"), hevc);
        assert_eq!(answer.sdp.contains("H264/90000"), h264);
        let new_frame_id: u8 = answer.sdp.lines().find_map(|line| {
            let (id, uri) = line.strip_prefix("a=extmap:")?.split_once(' ')?;
            (uri == crate::rtp_metadata::NEW_FRAME_URI)
                .then(|| id.split('/').next().unwrap().parse().unwrap())
        }).expect("fresh-frame extension negotiated");
        let playout_id:Option<u8>=answer.sdp.lines().find_map(|line| {
            let (id,uri)=line.strip_prefix("a=extmap:")?.split_once(' ')?;
            (uri==crate::rtp_metadata::PLAYOUT_DELAY_URI).then(||id.split('/').next().unwrap().parse().unwrap())
        });
        assert_eq!(playout_id.is_some(),hevc);
        let mut gathered = host.gathering_complete_promise().await;
        host.set_local_description(answer).await.unwrap();
        gathered.recv().await;
        remote.set_remote_description(host.local_description().await.unwrap()).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !track.supports(VideoCodec::H264) && !track.supports(VideoCodec::H265) { tokio::time::sleep(std::time::Duration::from_millis(10)).await; }
        }).await.unwrap();
        assert_eq!(track.supports(VideoCodec::H264), h264);
        assert_eq!(track.supports(VideoCodec::H265), hevc);
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while host.connection_state() != webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState::Connected {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }).await.unwrap();
        let codecs = if !h264 { vec![VideoCodec::H265] } else if hevc { vec![VideoCodec::H264, VideoCodec::H265, VideoCodec::H264] } else { vec![VideoCodec::H264] };
        let mut previous: Option<Packet> = None;
        // Exercise idle -> motion, codec changes and u32 wrap on wire.
        track.timeline.lock().await.timestamp = u32::MAX - 1000;
        let origin = std::time::Instant::now();
        // Ties/sub-tick bursts model a single FFmpeg stdout read; a slightly
        // older completion models an in-flight live frame after a lock picture.
        let offsets = [(0,0), (0,1), (1,2), (2,3), (17_000,1530),
            (1_000_000,90_000), (2_000_000,180_000), (2_033_000,182_970),
            (2_032_000,182_971), (2_067_000,186_030), (3_067_000,276_030),
            (3_600_000_000,324_000_000), (50_000_000_000,4_500_000_000u64)];
        let mut first_stamp = None;
        for (index, (micros, ticks)) in offsets.into_iter().enumerate() {
            let codec = codecs[index % codecs.len()];
            let data = match codec { VideoCodec::H264 => bytes::Bytes::from_static(&[0,0,1,65,1,2]),
                VideoCodec::H265 => bytes::Bytes::from_static(&[0,0,1,38,1,2]) };
            let (settings, _) = tokio::sync::watch::channel(crate::capture_setting::VideoSettings { codec, ..Default::default() });
            let applied = track.wait_for_applied(track.revision(), &settings);
            tokio::pin!(applied);
            assert!(tokio::time::timeout(std::time::Duration::from_millis(1), &mut applied).await.is_err());
            let is_new = micros != 1_000_000 && micros != 2_000_000;
            let extensions = [crate::rtp_metadata::is_new_frame(is_new)];
            track.write_sample_at(codec, &Sample { data, ..Default::default() },
                origin + std::time::Duration::from_micros(micros), &extensions).await.unwrap();
            assert!(applied.await);
            let (packet,_) = tokio::time::timeout(std::time::Duration::from_secs(3), packets_rx.recv()).await.unwrap().unwrap();
            assert_eq!(packet.header.payload_type, if codec == VideoCodec::H264 { 102 } else { 126 });
            assert!(packet.header.marker);
            assert_eq!(packet.header.get_extension(new_frame_id).as_deref(),
                Some(&[u8::from(is_new)][..]));
            if index == 0 { assert_eq!(packet.header.timestamp, u32::MAX - 1000); }
            let first = *first_stamp.get_or_insert(packet.header.timestamp);
            assert_eq!(packet.header.timestamp.wrapping_sub(first), ticks as u32);
            if let Some(previous) = previous {
                assert_eq!(packet.header.ssrc, previous.header.ssrc);
                assert_eq!(packet.header.sequence_number, previous.header.sequence_number.wrapping_add(1));
            }
            previous = Some(packet);
        }
        let t=Instant::now()-Duration::from_secs(3);
        for i in 0..3 {track.observe_latency(t+Duration::from_secs(i),0.,Some(15.),None);}
        let profile=track.latency_profile(Instant::now());
        assert_eq!(profile.span_ms,20);
        assert_eq!(profile.playout_max_ms,if hevc{Some(30)}else{None});
        for i in 3..5 {track.observe_latency(t+Duration::from_secs(i),0.,Some(15.),None);}
        let ultra=track.latency_profile(t+Duration::from_secs(4));
        assert_eq!(ultra.playout_max_ms,if hevc{Some(10)}else{None});
        if hevc {
            let mut nal=vec![0,0,1,38,1];
            nal.extend(std::iter::repeat_n(0x55,64*1024));
            let data=bytes::Bytes::from(nal);
            let extensions=[crate::rtp_metadata::is_new_frame(true),crate::rtp_metadata::playout_delay(profile.playout_max_ms.unwrap())];
            let mut last_seq=previous.as_ref().unwrap().header.sequence_number;
            // Same burst: unpaced, old safe pacing, then short healthy pacing.
            // Verify negotiated playout-delay on every packet, without changing RTP continuity.
            for (enabled,span_ms) in [(false,80),(true,80),(true,profile.span_ms)] {
                let config=PaceConfig {cap_kbps:2000,fps:30,enabled,span_ms};
                let start=Instant::now();
                track.write_sample_paced(VideoCodec::H265,&Sample{data:data.clone(),..Default::default()},start,
                    &extensions,Some(config)).await.unwrap();
                let send_ms=start.elapsed().as_millis();
                let mut arrivals=Vec::new();let mut stamp=None;
                loop {
                    let (packet,at)=tokio::time::timeout(Duration::from_secs(3),packets_rx.recv()).await.unwrap().unwrap();
                    assert_eq!(packet.header.sequence_number,last_seq.wrapping_add(1));
                    last_seq=packet.header.sequence_number;
                    assert_eq!(packet.header.timestamp,*stamp.get_or_insert(packet.header.timestamp));
                    assert_eq!(packet.header.get_extension(playout_id.unwrap()).as_deref(),Some(&[0,0,3][..]));
                    arrivals.push(at);
                    if packet.header.marker {break;}
                }
                assert!(arrivals.len()>40);
                let span=arrivals.last().unwrap().duration_since(arrivals[0]);
                if enabled {
                    assert!(send_ms>=u128::from(span_ms.saturating_sub(3)));
                    assert!(span<Duration::from_secs(2));
                }
                let mut bins=std::collections::HashMap::<u128,usize>::new();
                for t in &arrivals { *bins.entry(t.duration_since(arrivals[0]).as_millis()/10).or_default()+=1; }
                eprintln!("RTP burst pacing={enabled} cap_ms={span_ms}: packets={} send_ms={send_ms} arrival_span_ms={} peak_packets_per_10ms={}",
                    arrivals.len(),span.as_millis(),bins.values().max().unwrap());
            }
            // Ultra request is carried in the same negotiated extension with max=1 (10ms).
            track.write_sample_paced(VideoCodec::H265,&Sample{data:bytes::Bytes::from_static(&[0,0,1,38,1,0x55]),..Default::default()},
                Instant::now(),&[crate::rtp_metadata::playout_delay(ultra.playout_max_ms.unwrap())],None).await.unwrap();
            let (packet,_)=tokio::time::timeout(Duration::from_secs(3),packets_rx.recv()).await.unwrap().unwrap();
            assert_eq!(packet.header.get_extension(playout_id.unwrap()).as_deref(),Some(&[0,0,1][..]));
            // The lock stream uses an independent picture and explicitly clears the old tight deadline.
            let reset_extension=track.locked_playout_reset().unwrap();
            track.write_sample_at(VideoCodec::H265,&Sample{data:bytes::Bytes::from_static(&[0,0,1,38,1,0x55]),..Default::default()},
                Instant::now(),&[reset_extension]).await.unwrap();
            let (packet,_)=tokio::time::timeout(Duration::from_secs(3),packets_rx.recv()).await.unwrap().unwrap();
            assert_eq!(packet.header.get_extension(playout_id.unwrap()).as_deref(),Some(&[0,0x0f,0xff][..]));
            // Severe loss restores unconstrained playout rather than stranding
            // a receiver at the previous low maximum.
            track.observe_latency(Instant::now(),5.,Some(100.),None);
            let reset=track.latency_profile(Instant::now());
            assert_eq!((reset.span_ms,reset.playout_max_ms),(80,Some(40_950)));
            track.write_sample_paced(VideoCodec::H265,&Sample{data:bytes::Bytes::from_static(&[0,0,1,38,1,0x55]),..Default::default()},
                Instant::now(),&[crate::rtp_metadata::playout_delay(reset.playout_max_ms.unwrap())],None).await.unwrap();
            let (packet,_)=tokio::time::timeout(Duration::from_secs(3),packets_rx.recv()).await.unwrap().unwrap();
            assert_eq!(packet.header.get_extension(playout_id.unwrap()).as_deref(),Some(&[0,0x0f,0xff][..]));
        }
        host.close().await.unwrap(); remote.close().await.unwrap();
        router.lock().await.stop().await.unwrap();
    }
    #[test]
    fn latency_policy_requires_fresh_good_reports_and_relaxes_on_loss() {
        let t=Instant::now();let mut c=LatencyControl::default();
        assert_eq!(c.mode,LatencyMode::Safe);
        c.observe(t,0.,Some(15.),None);
        c.observe(t+Duration::from_millis(10),0.,Some(15.),None);
        assert_eq!(c.mode,LatencyMode::Safe);
        c.observe(t+Duration::from_secs(1),0.,Some(15.),None);
        c.observe(t+Duration::from_secs(2),0.,Some(15.),None);
        assert_eq!(c.mode,LatencyMode::Fast);
        assert!(c.ever_limited);
        c.observe(t+Duration::from_secs(3),0.,Some(100.),None);
        assert_eq!(c.mode,LatencyMode::Fast); // single mild jitter
        c.observe(t+Duration::from_secs(4),1.5,Some(100.),None);
        assert_eq!(c.mode,LatencyMode::Balanced);
        c.observe(t+Duration::from_secs(5),5.,Some(100.),None);
        assert_eq!(c.mode,LatencyMode::Safe);
        for i in 6..9 {c.observe(t+Duration::from_secs(i),0.,Some(15.),None);}
        assert_eq!(c.mode,LatencyMode::Fast);
        c.expire(t+Duration::from_secs(15));
        assert_eq!(c.mode,LatencyMode::Safe);
        assert!(c.ever_limited);
    }
    #[test]
    fn ultra_needs_sustained_zero_loss_and_render_guard_can_relax_it() {
        let t=Instant::now();let mut c=LatencyControl::default();
        for i in 0..4 {c.observe(t+Duration::from_secs(i),0.,Some(20.),None);}
        assert_eq!(c.mode,LatencyMode::Fast);
        c.observe(t+Duration::from_secs(4),0.,Some(20.),None);
        assert_eq!(c.mode,LatencyMode::Ultra);
        assert_eq!(c.mode.playout_max_ms(),10);
        c.observe_render(t+Duration::from_secs(5),20.,12.);
        assert_eq!(c.mode,LatencyMode::Ultra);
        c.observe_render(t+Duration::from_secs(6),20.,12.);
        assert_eq!(c.mode,LatencyMode::Fast);
        for i in 7..20 {c.observe(t+Duration::from_secs(i),0.,Some(20.),None);}
        assert_eq!(c.mode,LatencyMode::Fast);
        for i in 127..133 {c.observe(t+Duration::from_secs(i),0.,Some(20.),None);}
        assert_eq!(c.mode,LatencyMode::Ultra);
        c.observe(t+Duration::from_secs(133),0.,Some(70.),None);
        assert_eq!(c.mode,LatencyMode::Fast);
    }
    #[test]
    fn twcc_clean_window_holds_one_transient_rtt_spike_not_two() {
        let t=Instant::now();let mut c=LatencyControl::default();
        for i in 0..5 {c.observe(t+Duration::from_secs(i),0.,Some(20.),None);}
        assert_eq!(c.mode,LatencyMode::Ultra);
        let at=t+Duration::from_millis(4500);
        c.twcc_clean_until=Some(at+Duration::from_millis(800));
        c.observe(at,0.,Some(135.),None);
        assert_eq!(c.mode,LatencyMode::Ultra);
        c.observe(at+Duration::from_millis(200),0.,Some(135.),None);
        assert_eq!(c.mode,LatencyMode::Balanced);
        // A fresh TWCC signal must never mask actual reported loss or severe RTT.
        c.mode=LatencyMode::Ultra;c.twcc_clean_until=Some(at+Duration::from_secs(2));
        c.observe(at+Duration::from_secs(1),3.,Some(20.),None);
        assert_eq!(c.mode,LatencyMode::Safe);
    }
    #[test]
    fn latency_policy_does_not_force_low_playout_on_long_or_queued_paths() {
        let t=Instant::now();let mut c=LatencyControl::default();
        for i in 0..3 {c.observe(t+Duration::from_secs(i),0.,Some(145.),None);}
        assert_eq!(c.mode,LatencyMode::Balanced);
        let p=crate::video_governor::SendPressure{sent_kbps:1400,queued_frames:5,frames:10};
        c.observe(t+Duration::from_secs(3),0.,Some(100.),Some(p));
        assert_eq!(c.mode,LatencyMode::Safe);
        for i in 4..8 {c.observe(t+Duration::from_secs(i),0.,Some(15.),Some(p));}
        assert_eq!(c.mode,LatencyMode::Safe);
    }
    #[test]
    fn packet_burst_plan_is_bounded_and_does_not_delay_small_frames() {
        let config=PaceConfig {cap_kbps:2000,fps:30,enabled:true,span_ms:80};
        assert!(BurstPlan::new(6,7200,Some(config)).is_none());
        assert!(BurstPlan::new(100,120000,Some(PaceConfig{enabled:false,..config})).is_none());
        let p=BurstPlan::new(100,120000,Some(config)).unwrap();
        assert!(p.delay(0).is_none());
        let deadlines=(0..100).filter_map(|i|p.delay(i)).collect::<Vec<_>>();
        assert!(deadlines.len()>1 && deadlines.len()<=15);
        assert!(deadlines.windows(2).all(|w|w[1]>w[0]));
        assert_eq!(*deadlines.last().unwrap(),Duration::from_millis(80));
        let fast=BurstPlan::new(100,120000,Some(PaceConfig{span_ms:20,..config})).unwrap();
        let deadlines=(0..100).filter_map(|i|fast.delay(i)).collect::<Vec<_>>();
        assert_eq!(*deadlines.last().unwrap(),Duration::from_millis(20));
    }
    #[test]
    fn sender_window_ignores_short_stale_and_sparse_reports() {
        let t=Instant::now();let mut w=SendWindow::new(t);
        for _ in 0..3 { w.record(10_000,Duration::from_millis(100)); }
        assert!(w.sample(t+Duration::from_millis(100)).is_none());
        let p=w.sample(t+Duration::from_secs(1)).unwrap();
        assert_eq!((p.sent_kbps,p.queued_frames,p.frames),(240,3,3));
        w.record(100_000,Duration::ZERO);
        assert!(w.sample(t+Duration::from_secs(2)).is_none());
        for _ in 0..3 { w.record(10_000,Duration::ZERO); }
        assert!(w.sample(t+Duration::from_secs(20)).is_none());
    }
    #[tokio::test]
    async fn negotiated_codecs_only_and_legacy_h264_offer() { negotiate(true, false).await; negotiate(true, true).await; negotiate(false, true).await; }
}
