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
pub(crate) struct PaceConfig { pub cap_kbps: u32, pub fps: u32, pub enabled: bool }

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
        let span=Duration::from_micros(micros.min(80_000));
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
}
impl VideoTrack {
    pub fn new() -> Self {
        let track = |codec: VideoCodec| TrackLocalStaticRTP::new(
            RTCRtpCodecCapability { mime_type: codec.mime().into(), clock_rate: 90_000, ..Default::default() },
            "video_0".into(), "video_0".into());
        let (progress, _) = tokio::sync::watch::channel((0, VideoCodec::H264));
        Self { progress, send_window: std::sync::Mutex::new(SendWindow::new(Instant::now())), h264: track(VideoCodec::H264), h265: track(VideoCodec::H265), has_h264: AtomicBool::new(false),
            has_h265: AtomicBool::new(false), timeline: Mutex::new(Timeline { sequence: rand::random(), timestamp: rand::random(), origin: None, h264: Default::default() }) }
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
        for (index, payload) in payloads.into_iter().enumerate() {
            if let Some(delay)=plan.as_ref().and_then(|p|p.delay(index)) {
                // Absolute deadlines avoid accumulating timer or send latency.
                tokio::time::sleep_until(started+delay).await;
            }
            let packet = Packet { header: Header { version: 2, sequence_number: state.sequence, timestamp,
                marker: index + 1 == count, ..Default::default() }, payload };
            state.sequence = state.sequence.wrapping_add(1);
            complete &= track.write_rtp_with_extensions(&packet, extensions).await? > 0;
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
        log::info!("Video track negotiated: h264={} h265={}", h264.is_some(), h265.is_some());
        h264.or(h265).ok_or(Error::ErrUnsupportedCodec)
    }
    async fn unbind(&self, context: &TrackLocalContext) -> Result<()> {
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
        let (remote_setting, host_setting, router) = crate::test_network::virtual_network().await;
        let remote = APIBuilder::new().with_setting_engine(remote_setting).with_media_engine(remote_media).build().new_peer_connection(RTCConfiguration::default()).await.unwrap();
        remote.add_transceiver_from_kind(RTPCodecType::Video, None).await.unwrap();
        let mut media = MediaEngine::default(); media.register_default_codecs().unwrap(); register_hevc(&mut media).unwrap();
        register_new_frame(&mut media);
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
        if hevc {
            let mut nal=vec![0,0,1,38,1];
            nal.extend(std::iter::repeat_n(0x55,64*1024));
            let data=bytes::Bytes::from(nal);
            let extensions=[crate::rtp_metadata::is_new_frame(true)];
            let mut last_seq=previous.as_ref().unwrap().header.sequence_number;
            // Same encoded burst over the same virtual connection, once before
            // and once after pacing. Compare arrival groups as well as RTP continuity.
            for enabled in [false,true] {
                let config=PaceConfig {cap_kbps:2000,fps:30,enabled};
                let start=Instant::now();
                track.write_sample_paced(VideoCodec::H265,&Sample{data:data.clone(),..Default::default()},start,
                    &extensions,Some(config)).await.unwrap();
                let mut arrivals=Vec::new();let mut stamp=None;
                loop {
                    let (packet,at)=tokio::time::timeout(Duration::from_secs(3),packets_rx.recv()).await.unwrap().unwrap();
                    assert_eq!(packet.header.sequence_number,last_seq.wrapping_add(1));
                    last_seq=packet.header.sequence_number;
                    assert_eq!(packet.header.timestamp,*stamp.get_or_insert(packet.header.timestamp));
                    arrivals.push(at);
                    if packet.header.marker {break;}
                }
                assert!(arrivals.len()>40);
                let span=arrivals.last().unwrap().duration_since(arrivals[0]);
                if enabled { assert!(span>=Duration::from_millis(50) && span<Duration::from_secs(2)); }
                let mut bins=std::collections::HashMap::<u128,usize>::new();
                for t in &arrivals { *bins.entry(t.duration_since(arrivals[0]).as_millis()/10).or_default()+=1; }
                eprintln!("RTP burst pacing={enabled}: packets={} arrival_span_ms={} peak_packets_per_10ms={}",
                    arrivals.len(),span.as_millis(),bins.values().max().unwrap());
            }
        }
        host.close().await.unwrap(); remote.close().await.unwrap();
        router.lock().await.stop().await.unwrap();
    }
    #[test]
    fn packet_burst_plan_is_bounded_and_does_not_delay_small_frames() {
        let config=PaceConfig {cap_kbps:2000,fps:30,enabled:true};
        assert!(BurstPlan::new(6,7200,Some(config)).is_none());
        assert!(BurstPlan::new(100,120000,Some(PaceConfig{enabled:false,..config})).is_none());
        let p=BurstPlan::new(100,120000,Some(config)).unwrap();
        assert!(p.delay(0).is_none());
        let deadlines=(0..100).filter_map(|i|p.delay(i)).collect::<Vec<_>>();
        assert!(deadlines.len()>1 && deadlines.len()<=15);
        assert!(deadlines.windows(2).all(|w|w[1]>w[0]));
        assert_eq!(*deadlines.last().unwrap(),Duration::from_millis(80));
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
