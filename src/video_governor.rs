//! Send-side bitrate (and, when adapted, frame-rate) response to RTCP loss and RTT.
//!
//! webrtc-rs 0.10 has no congestion control: an overloaded path only produces NACKs, and the
//! retransmissions multiply the traffic until the peer receives nothing while its input still
//! works (measured: 6 Mbit/s requested on a ~1-2 Mbit/s relay, RTT 17 ms -> 2.9 s, 260k NACKs,
//! 80 Mbit/s on the wire, frozen picture until a reconnect).
//!
//! The viewer adapts its own 自动清晰度 preset, so this is only a safety net below that ceiling:
//! it reacts to real loss or a swollen round trip and never fights a healthy path. NACK counts are
//! not a trigger — they arrive in bursts (hundreds within 100 ms on a clean path), so an
//! instantaneous NACK rate reads as congestion on a perfect link and makes the cap sawtooth.
use std::time::{Duration, Instant};

/// Lowest cap we still encode at; below this the picture is not worth the stream.
pub const FLOOR_KBPS: u32 = 800;
/// Frame-rate ladder for adaptive frame drop, floored at the protocol's minimum of 5 fps:
/// once the bitrate cap is on the floor, fewer complete frames beat a frozen 60 fps stream.
const FPS_LADDER: [u32; 13] = [144, 120, 90, 60, 45, 30, 24, 20, 15, 12, 10, 8, 5];

/// Adaptive frame rate is opt-in (`UU_VIDEO_FPS_ADAPT=1`): with it off the governor behaves
/// exactly as before and never returns a frame-rate decision.
#[derive(Debug, Clone, Copy, Default)]
pub struct FpsAdapt { pub enabled: bool }

/// One report's encoder-affecting decisions. `fps` nests: Some(Some(v)) runs the encoder at v,
/// Some(None) lifts the governor's frame-rate floor (the viewer's nominal rate is free again),
/// None changes nothing.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Decision { pub cap: Option<u32>, pub fps: Option<Option<u32>>, pub(crate) probe:Option<crate::media_probe::Request> }
/// Ceiling when the viewer has no explicit limit (自动清晰度, or the viewer's "unlimited" custom rate).
pub const AUTO_CEILING_KBPS: u32 = 8_000;
/// A decrease restarts the encoder, so give each step time to show up in a report.
const DECREASE_AFTER: Duration = Duration::from_secs(3);
/// Increases are slower than decreases, and a restart costs a keyframe.
const INCREASE_AFTER: Duration = Duration::from_secs(4);
const MIN_STEP_KBPS: u32 = 500;
/// Recovery stops at 90% of the rate that broke the path; only a probe may go above it, this often.
const PROBE_AFTER: Duration = Duration::from_secs(60);
/// Loss that means the path is overrun. Wi-Fi jitters to 5%, and halving for that costs a keyframe
/// and a visible hiccup, so only a real burst (measured 12-27% when a path breaks) counts.
const CONGESTION_LOSS_PERCENT: f32 = 8.0;
/// Below this the path is fine and the cap may climb.
const CLEAN_LOSS_PERCENT: f32 = 1.0;
/// Round trip above which the path is backed up, and below which it has room to grow.
const CONGESTION_RTT_MS: f64 = 300.0;
const CLEAN_RTT_MS: f64 = 150.0;
/// A long path (China-US measured 160 ms base, 177 ms average, 295 ms peak with zero loss) never
/// gets under the fixed knees, so after one loss burst the cap stayed at the floor for good. Both
/// knees therefore also allow this much queueing above the lowest round trip of the session.
const CONGESTION_QUEUE_MS: f64 = 250.0;
const CLEAN_QUEUE_MS: f64 = 100.0;
/// RTT is the noisy input: one session measured 52 ms, 127 ms, 321 ms, 94 ms, 72 ms and 1300 ms,
/// all on a path that was working. Acting on one sample that crosses the knee halves the cap, the
/// next clean report raises it again, and every step restarts the encoder - 25 rebuilds in four
/// minutes. A decrease therefore needs the knee crossed in this many reports in a row.
const RTT_CONFIRMATIONS: u8 = 2;
/// A halved rate needs more than one clean report before climbing back, otherwise a decrease is
/// followed straight by an increase and the cap seesaws across the point where the path broke.
const RECOVERY_AFTER_DECREASE: Duration = Duration::from_secs(10);
// A moderate RTT rise alone is not enough: require multiple reports and
// demand/queue evidence measured in the live video sender, not raw NACK bursts.
const EARLY_QUEUE_MS: f64 = 80.0;
const EARLY_CONFIRMATIONS: u8 = 3;
const EARLY_CUT_PERCENT: u32 = 15;

#[derive(Debug, Clone, Copy)]
pub(crate) struct SendPressure {
    pub sent_kbps: u32,
    pub queued_frames: u32,
    pub frames: u32,
}
impl SendPressure {
    fn busy(self, cap: u32) -> bool {
        self.frames >= 3 && (u64::from(self.sent_kbps)*100 >= u64::from(cap)*65
            || (self.queued_frames>=2 && self.queued_frames.saturating_mul(4)>=self.frames))
    }
}


#[derive(Default)]
pub struct Governor {
    /// The cap last returned to the caller, i.e. what settings.net_kbps holds. The encoder runs
    /// at `ceiling.min(cap)`, so this is only the governor's view while the ceiling matches;
    /// `effective` reconciles the two.
    cap: Option<u32>,
    /// The frame-rate step the governor has lowered the stream to; None = not intervening
    /// (or already climbed back to the viewer's rate).
    fps: Option<u32>,
    applied: Option<Instant>,
    /// Reports in a row that asked for the knee.
    rtt_over: u8,
    early_over: u8,
    last_early_at: Option<Instant>,
    last_early_cut_rtt: Option<f64>,
    twcc_over:u8,
    twcc_busy:u8,
    twcc_delivery_low:u8,
    twcc_estimator_disabled:bool,
    twcc_last_sample:Option<crate::twcc::Sample>,
    probe_enabled:bool,
    probe_id:u64,
    pending_probe:Option<crate::media_probe::Request>,
    probe_hold_until:Option<Instant>,
    probe_skip_once:bool,
    twcc_last:Option<Instant>,
    twcc_hold_until:Option<Instant>,
    /// When the cap was last cut, to hold off the recovery that would undo it.
    decreased_at: Option<Instant>,
    /// Rate that last broke the path and when: recovery aims below it, so a path whose capacity is
    /// 3 Mbit/s does not retry 3.1 Mbit/s every twenty seconds (each retry is a keyframe and a
    /// burst of loss).
    broken_at: Option<(u32, Instant)>,
    /// Only a loss burst re-arms the frame-rate probe window. Kept separate from `broken_at`
    /// so RTT-only bufferbloat still caps recovery at 90% of the rate that broke the path.
    loss_at: Option<Instant>,
    /// Lowest round trip seen this session: the propagation delay the knees are measured above.
    base_rtt_ms: Option<f64>,
}

impl Governor {
    /// Two fresh, growing transport-feedback queue windows under meaningful
    /// offered video load permit a small preemptive cut. Do not estimate
    /// available bandwidth from an idle sender, and never use TWCC missing
    /// statuses alone as a severe-loss trigger.
    pub(crate) fn set_twcc_estimator_enabled(&mut self,enabled:bool) {self.twcc_estimator_disabled=!enabled;}
    pub(crate) fn set_media_probe_enabled(&mut self,enabled:bool) {self.probe_enabled=enabled;}

    fn cancel_probe(&mut self,at:Instant) {
        self.pending_probe=None;
        self.probe_skip_once=false;
        self.probe_hold_until=Some(at+Duration::from_secs(10));
    }
    fn fresh_twcc(&self,now:Instant)->bool {
        !self.twcc_estimator_disabled && self.twcc_last_sample.is_some_and(|s|
            now.saturating_duration_since(s.at)<=Duration::from_millis(1500))
    }
    pub(crate) fn observe_probe_result(&mut self,r:crate::media_probe::Result,ceiling:u32,now:Instant)->Option<u32> {
        use crate::media_probe::Outcome;
        if self.pending_probe!=Some(r.request) {return None;}
        self.pending_probe=None;
        let current=self.effective(ceiling);
        let valid=current==r.request.base_kbps && ceiling>=r.request.target_kbps
            && now<=r.request.deadline+Duration::from_secs(1) && self.settled(now);
        self.probe_hold_until=Some(now+Duration::from_secs(10));
        if !valid {return None;}
        match r.outcome {
            Outcome::Success(estimate) if self.fresh_twcc(now) && self.twcc_recovery_ready(current,now)
                && estimate>=r.request.target_kbps => {
                self.apply(r.request.target_kbps,current,INCREASE_AFTER,now)
            }
            // No large enough media burst (e.g. small text changes). Preserve
            // cautious RR/TWCC recovery instead of pinning the cap forever.
            Outcome::Unavailable => {self.probe_skip_once=true;None}
            _=>None,
        }
    }


    pub(crate) fn observe_twcc(&mut self,sample:crate::twcc::Sample,ceiling:u32,now:Instant)->Option<u32> {
        if now.saturating_duration_since(sample.at)>Duration::from_millis(1500)
            || self.twcc_last.is_some_and(|at|sample.at<=at) {return None;}
        if self.twcc_last.is_none_or(|at|sample.at.saturating_duration_since(at)>Duration::from_secs(2)) {
            self.twcc_over=0;self.twcc_busy=0;self.twcc_delivery_low=0;
        }
        self.twcc_last=Some(sample.at);
        self.twcc_last_sample=Some(sample);
        let current=self.effective(ceiling);
        let demand=u64::from(sample.sent_kbps)*100>=u64::from(current)*65 && sample.matched>=12;
        let growing=demand && sample.queue_ms>=35. && sample.growth_ms>=5.;
        self.twcc_over=if growing {self.twcc_over.saturating_add(1)}else{0};
        self.twcc_busy=if demand {self.twcc_busy.saturating_add(1)}else{0};
        // Only populated, busy video windows can corroborate a delay signal.
        // Do not lower rates merely because a static desktop sends fewer bytes.
        let weak_delivery=demand && sample.delivery_kbps.is_some_and(|rate|
            u64::from(rate)*100<u64::from(sample.sent_kbps)*90);
        self.twcc_delivery_low=if weak_delivery {self.twcc_delivery_low.saturating_add(1)}else{0};
        // The previous >=35ms/two-window threshold still catches fast growth.
        // Persistent slower growth is now detected before that knee.
        let trend=!self.twcc_estimator_disabled && self.twcc_busy>=3 && sample.queue_ms>=18.
            && sample.growth_ms>=1.5 && sample.trend_ms_per_s.is_some_and(|s|s>=8.);
        if self.twcc_over<2 && !trend {return None;}
        self.twcc_hold_until=Some(now+Duration::from_secs(3));
        if current<=FLOOR_KBPS {return None;}
        // Slow drift only needs a small adjustment; avoid visibly reducing
        // quality to remove a few milliseconds of persistent queue.
        let mut target=current.saturating_mul(if self.twcc_over>=2 {90}else{95})/100;
        if !self.twcc_estimator_disabled && self.twcc_delivery_low>=2 {
            if let Some(delivery)=sample.delivery_kbps {
                // Approximate delivered rate is an aid, not an exact capacity
                // estimate. Bound one cut to 10-25%; severe RTCP loss retains
                // its independent emergency half-rate response.
                target=(delivery.saturating_mul(110)/100).clamp(current.saturating_mul(75)/100,current.saturating_mul(90)/100);
            }
        }
        let target=target.max(FLOOR_KBPS);
        if let Some(cap)=self.apply(target,current,DECREASE_AFTER,now) {
            self.twcc_over=0;self.twcc_busy=0;self.twcc_delivery_low=0;
            self.decreased_at=Some(now);self.broken_at=Some((current,now));
            self.cancel_probe(now);
            return Some(cap);
        }
        None
    }

    // A recent transport report can block recovery even when RTCP's RTT is
    // low. In application-limited/idle periods the sender does not know how
    // much spare bandwidth exists, so defer upward probes until demand returns.
    // Legacy peers (no fresh TWCC) keep the previous RR-based recovery.
    fn twcc_recovery_ready(&self,current:u32,now:Instant)->bool {
        if self.twcc_estimator_disabled {return true;}
        let Some(s)=self.twcc_last_sample.filter(|s|now.saturating_duration_since(s.at)<=Duration::from_millis(1500)) else {return true;};
        s.matched>=12 && s.queue_ms<=15. && s.growth_ms.abs()<=5. &&
            s.missing_percent<1. && u64::from(s.sent_kbps)*100>=u64::from(current)*65
            && s.delivery_kbps.is_none_or(|rate|u64::from(rate)*100>=u64::from(s.sent_kbps)*90)
    }
    /// One RTCP receiver report: `loss_percent` is its fraction lost in percent, `ceiling_kbps`
    /// the viewer's ceiling, `current_fps`/`ceiling_fps` the running and viewer-nominal frame
    /// rates, `adapt` the frame-drop opt-in. Returns what the encoder must restart at.
    pub fn observe(&mut self, loss_percent: f32, rtt_ms: Option<f64>, ceiling_kbps: u32,
        current_fps: u32, ceiling_fps: u32, adapt: &FpsAdapt, now: Instant) -> Decision {
        self.observe_with_pressure(loss_percent,rtt_ms,ceiling_kbps,current_fps,ceiling_fps,adapt,now,None)
    }

    /// Locally completed send rate is not receiver goodput. Treat it as evidence
    /// of offered demand only and never lower the cap from local age/bytes alone.
    pub(crate) fn observe_with_pressure(&mut self, loss_percent: f32, rtt_ms: Option<f64>, ceiling_kbps: u32,
        current_fps: u32, ceiling_fps: u32, adapt: &FpsAdapt, now: Instant, pressure: Option<SendPressure>) -> Decision {
        // The current rate is measured against the viewer's ceiling itself: clamping the
        // ceiling up to the floor would leave the governor aiming at a rate the encoder never
        // had (a 500k custom stream capped below the floor looked like an applied 800k cap,
        // and after a raise to 6M congestion found "current == floor" and never stepped down).
        let current = self.effective(ceiling_kbps);
        if let Some(rtt) = rtt_ms.filter(|rtt| rtt.is_finite() && *rtt > 0.0) {
            self.base_rtt_ms = Some(self.base_rtt_ms.map_or(rtt, |base| base.min(rtt)));
        }
        let base = self.base_rtt_ms.unwrap_or(0.0);
        let clean_rtt = CLEAN_RTT_MS.max(base + CLEAN_QUEUE_MS);
        let aim = self.broken_at
            .filter(|(_, at)| now.duration_since(*at) < PROBE_AFTER)
            .map_or(ceiling_kbps, |(broken, _)| (broken * 9 / 10).max(FLOOR_KBPS).min(ceiling_kbps));
        // Loss at that level only shows up when a path genuinely breaks, so one report is enough. A
        // round trip spike looks the same for a single report, so it has to hold across reports.
        let congested = loss_percent >= CONGESTION_LOSS_PERCENT
            || self.note_rtt(rtt_ms, CONGESTION_RTT_MS.max(base + CONGESTION_QUEUE_MS)) >= RTT_CONFIRMATIONS;
        let moderate_rtt=rtt_ms.is_some_and(|rtt|rtt.is_finite() && rtt>=base+EARLY_QUEUE_MS);
        let early_signal=pressure.is_some_and(|p|p.busy(current)) && moderate_rtt;
        if rtt_ms.is_some_and(|rtt|rtt.is_finite() && rtt<base+EARLY_QUEUE_MS) {
            self.last_early_cut_rtt=None;
        }
        // A different propagation path can raise the session's minimum-based
        // RTT without adding congestion. One cautious cut is acceptable; do
        // not ratchet down on an unchanged plateau that did not respond.
        let early_candidate=early_signal && rtt_ms.is_some_and(|rtt|
            self.last_early_cut_rtt.is_none_or(|last|(rtt-last).abs()>=25.));
        if early_candidate {
            if self.last_early_at.is_none_or(|last|now.saturating_duration_since(last)>Duration::from_secs(4)) {
                self.early_over=0;
            }
            self.early_over=self.early_over.saturating_add(1);
            self.last_early_at=Some(now);
        } else if pressure.is_some() || !moderate_rtt
            || self.last_early_at.is_none_or(|last|now.saturating_duration_since(last)>Duration::from_secs(4)) {
            self.early_over=0;
        }
        // Rapid RR packets may arrive between complete 250ms sender windows;
        // missing windows never count as a new evidence point.
        if self.pending_probe.is_some() && (loss_percent>=CLEAN_LOSS_PERCENT || early_signal
            || rtt_ms.is_some_and(|rtt|!rtt.is_finite() || rtt>=clean_rtt)) {
            self.cancel_probe(now);
        }
        let clean = self.early_over==0 && !early_signal
            && self.twcc_hold_until.is_none_or(|until|now>=until) && loss_percent < CLEAN_LOSS_PERCENT
            && rtt_ms.is_none_or(|rtt| rtt < clean_rtt)
            && self.settled(now) && self.twcc_recovery_ready(current,now);
        if congested {
            self.cancel_probe(now);
            self.rtt_over = 0;
            self.early_over = 0;
            self.last_early_cut_rtt=None;
            // Any congestion re-arms the bitrate probe: recovery must aim below the rate that
            // caused the queue, RTT-only bufferbloat included. Only an actual loss burst,
            // however, re-arms the frame-rate window: on a 0%-loss relay whose RTT oscillates
            // 320-560 ms, refreshing it on every spike pinned frames at 5 fps for 13 minutes.
            self.broken_at = Some((current, now));
            if loss_percent >= CONGESTION_LOSS_PERCENT { self.loss_at = Some(now); }
            self.decreased_at = Some(now);
            if let Some(cap) = self.apply((current / 2).max(FLOOR_KBPS).min(current), current, DECREASE_AFTER, now) {
                return Decision { cap: Some(cap), ..Default::default() };
            }
            // The bitrate cannot go lower: at the floor the choice is dropped frames or fewer
            // frames, and a slow-moving picture beats a frozen one (60 fps over a broken
            // relay delivers neither, just a queue that only a reconnect empties).
            if adapt.enabled && current <= FLOOR_KBPS {
                if let Some(step) = self.step_fps(FPS_LADDER.iter().filter(|&&s| s < current_fps).max().copied(), DECREASE_AFTER, now) {
                    return Decision { fps: Some(Some(step)), ..Default::default() };
                }
            }
            return Decision::default();
        }
        if early_candidate && self.early_over>=EARLY_CONFIRMATIONS && current>FLOOR_KBPS {
            let target=(current*(100-EARLY_CUT_PERCENT)/100).max(FLOOR_KBPS);
            if let Some(cap)=self.apply(target,current,DECREASE_AFTER,now) {
                self.early_over=0;
                self.last_early_cut_rtt=rtt_ms;
                self.decreased_at=Some(now);
                self.broken_at=Some((current,now));
                self.cancel_probe(now);
                log::info!("Video preemptive congestion reduction: {current}k -> {cap}k, rtt_ms={rtt_ms:?}, pressure={pressure:?}");
                return Decision {cap:Some(cap),..Default::default()};
            }
        }
        if clean {
            // With live observations we can probe in smaller steps: hot-rate
            // encoders avoid the old restart penalty, but the network still
            // needs time to settle. Legacy/no-feedback behavior is preserved.
            let step=if pressure.is_some() {(current/10).max(100)} else {(current/4).max(MIN_STEP_KBPS)};
            let target=current.saturating_add(step).min(aim.max(current));
            if self.probe_enabled && self.fresh_twcc(now) && target>current
                && self.cap.is_some() && self.applied.is_none_or(|at|now.saturating_duration_since(at)>=INCREASE_AFTER) {
                if self.pending_probe.is_some_and(|r|now>r.deadline+Duration::from_secs(1)) {
                    // Feedback vanished before a result could be polled. Do
                    // not infer capacity from an expired active probe.
                    self.pending_probe=None;
                    self.probe_hold_until=Some(now+Duration::from_secs(10));
                }
                if self.pending_probe.is_some() {return Decision::default();}
                if self.probe_skip_once {
                    self.probe_skip_once=false;
                    let target=(current+ (current/20).max(50)).min(target);
                    if let Some(cap)=self.apply(target,current,INCREASE_AFTER,now) {
                        return Decision{cap:Some(cap),..Default::default()};
                    }
                    return Decision::default();
                }
                if self.probe_hold_until.is_some_and(|at|now<at) {return Decision::default();}
                self.probe_id=self.probe_id.wrapping_add(1);
                let request=crate::media_probe::Request{id:self.probe_id,base_kbps:current,target_kbps:target,deadline:now+Duration::from_secs(2)};
                self.pending_probe=Some(request);
                return Decision{probe:Some(request),..Default::default()};
            }
            if let Some(cap) = self.apply(target,current, INCREASE_AFTER, now) {
                return Decision { cap: Some(cap), ..Default::default() };
            }
        }
        // Frames climb after a quiet probe window even when the report is not "clean", and
        // not only once the bitrate is back at the ceiling: a relay path that has recovered
        // keeps a 1-8% loss or 150-300 ms RTT baseline that never reads clean (measured:
        // frames pinned at 5 fps for minutes on a path quietly streaming a megabyte; a
        // healthy 300 ms line pins the cap at 800-2000k for an hour with 0% loss), starving
        // exactly the links this feature rescues. Bitrate still climbs only on clean
        // reports — every cap step is a keyframe burst into a marginal path — but a frame
        // raise adds no load (the cap holds the total) and a mis-timed one costs only the
        // next congested report stepping back down; that, plus the window a fresh
        // congestion report restarts, is the anti-flap.
        let quiet = self.loss_at.map_or(true, |at| now.duration_since(at) >= PROBE_AFTER);
        if adapt.enabled && self.fps.is_some() && quiet {
            if current_fps >= ceiling_fps { self.fps = None; return Decision { fps: Some(None), ..Default::default() }; }
            // The ladder descends, so the next step up is the *smallest* entry above the
            // current rate (a `find` would hit the 144 head and jump to the ceiling).
            let up = FPS_LADDER.iter().filter(|&&s| s > current_fps).min().map(|&s| s.min(ceiling_fps));
            if let Some(step) = self.step_fps(up, INCREASE_AFTER, now) {
                return Decision { fps: Some(Some(step)), ..Default::default() };
            }
        }
        Decision::default()
    }

    /// Move the frame rate to a ladder step unless there is none or a restart gate is still
    /// closed; `applied` is shared with the bitrate steps so one encoder never restarts twice.
    fn step_fps(&mut self, target: Option<u32>, gate: Duration, now: Instant) -> Option<u32> {
        let target = target.filter(|&t| Some(t) != self.fps && self.applied.map_or(true, |at| now.duration_since(at) >= gate))?;
        self.applied = Some(now);
        self.fps = Some(target);
        Some(target)
    }

    /// What the encoder is actually capped at right now.
    fn effective(&self, ceiling_kbps: u32) -> u32 {
        self.cap.map_or(ceiling_kbps, |cap| cap.min(ceiling_kbps))
    }

    /// Hand out a new cap unless it equals the current rate or the restart gate has not passed.
    fn apply(&mut self, target: u32, current: u32, gate: Duration, now: Instant) -> Option<u32> {
        if target == current || self.applied.is_some_and(|at| now.duration_since(at) < gate) {
            return None;
        }
        self.applied = Some(now);
        self.cap = Some(target);
        Some(target)
    }

    /// How many reports in a row asked for the knee. A single spike is Wi-Fi, not a broken path.
    fn note_rtt(&mut self, sample: Option<f64>, knee_ms: f64) -> u8 {
        self.rtt_over = if sample.is_some_and(|sample| sample >= knee_ms) {
            self.rtt_over.saturating_add(1)
        } else {
            0
        };
        self.rtt_over
    }

    /// Whether the path has had time to prove that a decrease it needed holds.
    fn settled(&self, now: Instant) -> bool {
        self.decreased_at.is_none_or(|at| now.duration_since(at) >= RECOVERY_AFTER_DECREASE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(governor: &mut Governor, at: Instant, loss: f32, rtt: Option<f64>) -> Option<u32> {
        governor.observe(loss, rtt, 6_000, 60, 60, &FpsAdapt::default(), at).cap
    }

    fn pressure(kbps:u32,queued:u32,frames:u32)->Option<SendPressure> {
        Some(SendPressure {sent_kbps:kbps,queued_frames:queued,frames})
    }
    fn live(g:&mut Governor,t:Instant,loss:f32,rtt:f64,p:Option<SendPressure>)->Option<u32> {
        g.observe_with_pressure(loss,Some(rtt),6000,60,60,&FpsAdapt::default(),t,p).cap
    }
    #[test]
    fn moderate_queue_is_cut_before_severe_loss_and_recovers_gently() {
        let t=Instant::now(); let mut g=Governor::default();
        assert_eq!(live(&mut g,t,0.,25.,pressure(4500,0,30)),None);
        for i in 1..3 {
            assert_eq!(live(&mut g,t+Duration::from_secs(i),0.,135.,pressure(4500,4,30)),None);
        }
        assert_eq!(live(&mut g,t+Duration::from_secs(3),0.,135.,pressure(4500,4,30)),Some(5100));
        assert_eq!(live(&mut g,t+Duration::from_secs(8),0.,28.,pressure(3900,0,30)),None);
        assert_eq!(live(&mut g,t+Duration::from_secs(13),0.,28.,pressure(3900,0,30)),Some(5400));
    }
    #[test]
    fn idle_long_rtt_and_local_queue_alone_do_not_trigger_early_cut() {
        let t=Instant::now(); let mut g=Governor::default();
        live(&mut g,t,0.,180.,pressure(4000,0,30));
        for i in 1..6 {
            assert_eq!(live(&mut g,t+Duration::from_secs(i),0.,280.,pressure(200,0,15)),None);
        }
        for i in 6..10 {
            assert_eq!(live(&mut g,t+Duration::from_secs(i),0.,185.,pressure(5500,20,30)),None);
        }
        // A single spike with demand must not cut.
        assert_eq!(live(&mut g,t+Duration::from_secs(10),0.,280.,pressure(5500,20,30)),None);
        assert_eq!(live(&mut g,t+Duration::from_secs(11),0.,185.,pressure(5500,20,30)),None);
        // Severe loss retains the original emergency behavior, independent of pressure.
        assert_eq!(live(&mut g,t+Duration::from_secs(12),15.,185.,None),Some(3000));
    }
    #[test]
    fn early_evidence_requires_distinct_fresh_windows_and_works_across_fast_rr() {
        let t=Instant::now();let mut g=Governor::default();
        live(&mut g,t,0.,25.,pressure(4500,0,30));
        for i in 1..3 {
            assert_eq!(live(&mut g,t+Duration::from_secs(i),0.,115.,pressure(1000,12,30)),None);
            assert_eq!(live(&mut g,t+Duration::from_millis(i*1000+100),0.,115.,None),None);
        }
        assert_eq!(live(&mut g,t+Duration::from_secs(3),0.,115.,None),None);
        assert_eq!(live(&mut g,t+Duration::from_millis(3200),0.,115.,pressure(1000,12,30)),Some(5100));
    }

    #[test]
    fn stable_route_rtt_step_does_not_ratchet_down_to_floor() {
        let t=Instant::now();let mut g=Governor::default();
        live(&mut g,t,0.,25.,pressure(4400,0,30));
        for i in 1..3 { assert_eq!(live(&mut g,t+Duration::from_secs(i),0.,130.,pressure(4400,0,30)),None); }
        assert_eq!(live(&mut g,t+Duration::from_secs(3),0.,130.,pressure(4400,0,30)),Some(5100));
        for i in 4..35 { assert_eq!(live(&mut g,t+Duration::from_secs(i),0.,132.,pressure(4000,0,30)),None); }
        // Fresh growth gets its own three evidence windows, not the old count.
        for i in 35..37 { assert_eq!(live(&mut g,t+Duration::from_secs(i),0.,165.,pressure(4000,5,30)),None); }
        assert_eq!(live(&mut g,t+Duration::from_secs(37),0.,165.,pressure(4000,5,30)),Some(4335));
    }

    #[test]
    fn twcc_requires_growing_queue_and_offered_demand_before_small_cut() {
        let t=Instant::now();let mut g=Governor::default();
        let sample=|at,queue,growth,sent|crate::twcc::Sample{at,queue_ms:queue,growth_ms:growth,
            sent_kbps:sent,acked_kbps:sent,missing_percent:0.,matched:25,trend_ms_per_s:None,delivery_kbps:None};
        // Low-rate static desktop and a stationary path delay don't imply congestion.
        assert_eq!(g.observe_twcc(sample(t,60.,20.,200),6000,t),None);
        assert_eq!(g.observe_twcc(sample(t+Duration::from_secs(1),80.,0.,4500),6000,t+Duration::from_secs(1)),None);
        let t2=t+Duration::from_secs(2);
        assert_eq!(g.observe_twcc(sample(t2,40.,10.,4500),6000,t2),None);
        assert_eq!(g.observe_twcc(sample(t2,40.,10.,4500),6000,t2),None); // duplicate
        let t3=t+Duration::from_secs(3);
        assert_eq!(g.observe_twcc(sample(t3,55.,15.,4500),6000,t3),Some(5400));
        assert_eq!(g.effective(6000),5400);
        assert_eq!(g.observe_twcc(sample(t3,80.,15.,4500),6000,t3+Duration::from_secs(5)),None); // stale
    }
    fn trend_sample(at:Instant,queue:f64,growth:f64,sent:u32,delivery:Option<u32>,trend:Option<f64>)->crate::twcc::Sample {
        crate::twcc::Sample{at,queue_ms:queue,growth_ms:growth,sent_kbps:sent,acked_kbps:delivery.unwrap_or(sent),
            missing_percent:0.,matched:30,trend_ms_per_s:trend,delivery_kbps:delivery}
    }
    #[test]
    fn slow_queue_growth_cuts_earlier_while_idle_or_flat_route_does_not() {
        let t=Instant::now();let mut new=Governor::default();let mut legacy=Governor::default();
        legacy.set_twcc_estimator_enabled(false);
        for i in 0..8 {
            let at=t+Duration::from_millis(i*250);
            let q=i as f64*3.;
            let sample=trend_sample(at,q,3.,4500,Some(4400),(i>=3).then_some(12.));
            assert_eq!(legacy.observe_twcc(sample,6000,at),None);
            let result=new.observe_twcc(sample,6000,at);
            if i==6 {assert_eq!(result,Some(5700));}else {assert_eq!(result,None);}
        }
        let mut idle=Governor::default();
        for i in 0..8 {
            let at=t+Duration::from_millis(i*250);
            assert_eq!(idle.observe_twcc(trend_sample(at,i as f64*10.,10.,300,Some(200),Some(40.)),6000,at),None);
        }
        let mut flat=Governor::default();
        for i in 0..8 {
            let at=t+Duration::from_millis(i*250);
            assert_eq!(flat.observe_twcc(trend_sample(at,100.,0.,4500,Some(3000),None),6000,at),None);
        }
    }
    #[test]
    fn delivery_evidence_bounds_cut_and_recovery_waits_for_busy_clean_windows() {
        let t=Instant::now();let mut g=Governor::default();
        for i in 0..3 {
            let at=t+Duration::from_millis(i*250);
            let sample=trend_sample(at,18.+i as f64*3.,3.,4500,Some(3000),Some(12.));
            assert_eq!(g.observe_twcc(sample,6000,at),if i==2 {Some(4500)}else{None});
        }
        let at=t+Duration::from_secs(12);
        g.observe_twcc(trend_sample(at,2.,0.,200,Some(190),None),6000,at);
        assert_eq!(live(&mut g,at,0.,25.,pressure(200,0,15)),None);
        let at=at+Duration::from_secs(1);
        g.observe_twcc(trend_sample(at,45.,0.,3500,Some(3400),None),6000,at);
        assert_eq!(live(&mut g,at,0.,25.,pressure(3500,0,30)),None);
        let at=at+Duration::from_secs(1);
        g.observe_twcc(trend_sample(at,2.,0.,3500,Some(3500),None),6000,at);
        assert_eq!(live(&mut g,at,0.,25.,pressure(3500,0,30)),Some(4950));
        // A peer that ceases reporting TWCC falls back to the existing RR behavior.
        let at=at+Duration::from_secs(4);
        assert_eq!(live(&mut g,at,0.,25.,pressure(3600,0,30)),Some(5400));
    }
    #[test]
    fn measured_probe_only_raises_cap_after_clean_feedback_and_no_later_cut() {
        use crate::media_probe::{Outcome,Result as ProbeResult};
        let t=Instant::now();let mut g=Governor::default();g.set_media_probe_enabled(true);
        assert_eq!(live(&mut g,t,20.,25.,pressure(4500,0,30)),Some(3000));
        let at=t+Duration::from_secs(12);
        g.observe_twcc(trend_sample(at,1.,0.,2400,Some(2400),None),6000,at);
        let d=g.observe_with_pressure(0.,Some(25.),6000,30,30,&FpsAdapt::default(),at,pressure(2400,0,30));
        assert!(d.cap.is_none());let req=d.probe.unwrap();assert_eq!(req.target_kbps,3300);
        let result=ProbeResult{request:req,outcome:Outcome::Success(3800),sent:6,received:6,send_kbps:6000,receive_kbps:3800};
        assert_eq!(g.observe_probe_result(result,6000,at+Duration::from_millis(100)),Some(3300));
        assert_eq!(g.observe_probe_result(result,6000,at+Duration::from_millis(200)),None);
        let at=at+Duration::from_secs(12);
        g.observe_twcc(trend_sample(at,1.,0.,2600,Some(2600),None),6000,at);
        let d=g.observe_with_pressure(0.,Some(25.),6000,30,30,&FpsAdapt::default(),at,pressure(2600,0,30));
        let req=d.probe.unwrap();
        assert!(live(&mut g,at+Duration::from_millis(50),20.,25.,pressure(2600,0,30)).is_some());
        assert_eq!(g.observe_probe_result(ProbeResult{request:req,..result},6000,at+Duration::from_millis(100)),None);
    }
    #[test]
    fn unprobeable_media_recovers_conservatively_failed_probe_holds() {
        use crate::media_probe::{Outcome,Result as ProbeResult};
        for (outcome,cap) in [(Outcome::Unavailable,Some(3150)),(Outcome::Failed,None)] {
            let t=Instant::now();let mut g=Governor::default();g.set_media_probe_enabled(true);
            live(&mut g,t,20.,25.,pressure(4500,0,30));
            let at=t+Duration::from_secs(12);
            g.observe_twcc(trend_sample(at,1.,0.,2400,Some(2400),None),6000,at);
            let req=g.observe_with_pressure(0.,Some(25.),6000,30,30,&FpsAdapt::default(),at,pressure(2400,0,30)).probe.unwrap();
            let later=at+Duration::from_secs(2);
            g.observe_twcc(trend_sample(later,1.,0.,2400,Some(2400),None),6000,later);
            assert_eq!(g.observe_probe_result(ProbeResult{request:req,outcome,sent:0,received:0,send_kbps:0,receive_kbps:0},6000,later),None);
            assert_eq!(live(&mut g,later,0.,25.,pressure(2400,0,30)),cap);
        }
    }
    #[test]
    fn slow_bottleneck_model_reduces_queue_without_large_quality_cut() {
        // Fluid queue at a mildly undersized link: 4.5M media offered to
        // 4.44M available, feedback windows 250ms. No real network is used.
        fn run(estimator:bool)->(f64,u32,f64) {
            let t=Instant::now();let mut gov=Governor::default();
            gov.set_twcc_estimator_enabled(estimator);
            let (mut cap,mut queue,mut peak,mut delivered)=(6000u32,0.0f64,0.0f64,0.0f64);
            for i in 0..32 {
                let at=t+Duration::from_millis(i*250);
                let offered=cap*3/4;
                let old=queue;
                queue=(queue+(offered as f64-4440.)/4440.*250.).max(0.);
                peak=peak.max(queue);
                let ack=(offered as f64+old*4440./250.).min(4440.) as u32;
                delivered+=f64::from(ack)*0.25;
                let trend=(i>=3 && queue>old).then_some((queue-old)*4.);
                if let Some(next)=gov.observe_twcc(trend_sample(at,queue,queue-old,offered,Some(ack),trend),6000,at) {cap=next;}
                if i%4==0 {
                    if let Some(next)=live(&mut gov,at,0.,20.+queue,pressure(offered,0,30)) {cap=next;}
                }
            }
            (peak,cap,delivered)
        }
        let old=run(false);let new=run(true);
        println!("fluid queue legacy={old:?} trend={new:?}");
        assert!(new.0<old.0*0.4 && new.1>=5700 && new.2>=old.2*0.95);
    }
    #[test]
    fn gradual_bottleneck_simulation_reduces_peak_queue_and_preserves_rate() {
        // Synthetic fluid queue: 6M offered traffic, 5.7M bottleneck, 300ms
        // finite queue, report once per second. Not a real link measurement.
        fn trial(early:bool)->(u32,u32,u32) {
            let t=Instant::now();let mut g=Governor::default();
            let (mut cap,mut queue,mut peak,mut lost)=(6000u32,0u32,0u32,0u32);
            live(&mut g,t,0.,25.,None);
            for i in 1..=7 {
                queue=queue.saturating_add(cap).saturating_sub(5700);
                let overflow=queue.saturating_sub(1710);
                lost+=overflow;queue=queue.min(1710);peak=peak.max(queue);
                let loss=overflow as f32*100./cap as f32;
                let p=if early {pressure(cap,0,30)} else {None};
                if let Some(next)=live(&mut g,t+Duration::from_secs(i),loss,25.+f64::from(queue)*1000./5700.,p) {
                    cap=next;
                }
            }
            (cap,peak,lost)
        }
        let legacy=trial(false);let improved=trial(true);
        eprintln!("simulated bottleneck: legacy cap/peak_queue/lost={legacy:?}, preemptive={improved:?}");
        assert!(improved.0>legacy.0 && improved.1<legacy.1 && improved.2<legacy.2);
    }

    #[test]
    fn congestion_halves_the_cap_down_to_the_floor() {
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(report(&mut governor, start, 20.0, Some(20.0)), Some(3_000));
        // A restart needs time to show up in the next report.
        assert_eq!(report(&mut governor, start + Duration::from_secs(1), 20.0, Some(20.0)), None);
        assert_eq!(report(&mut governor, start + DECREASE_AFTER, 20.0, Some(20.0)), Some(1_500));
        assert_eq!(report(&mut governor, start + DECREASE_AFTER * 2, 20.0, Some(20.0)), Some(FLOOR_KBPS));
        assert_eq!(report(&mut governor, start + DECREASE_AFTER * 3, 20.0, Some(20.0)), None);
    }

    #[test]
    fn a_round_trip_spike_leaves_the_cap_alone_but_a_sustained_one_halves_it() {
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(report(&mut governor, start, 0.0, Some(20.0)), None);
        // One 1300 ms report on a working path, which is what a session actually measured: a single
        // sample over the knee is not a congested path, so the cap stays where it is.
        assert_eq!(report(&mut governor, start + Duration::from_secs(1), 0.0, Some(1_300.0)), None);
        assert_eq!(report(&mut governor, start + Duration::from_secs(2), 0.0, Some(72.0)), None);
        assert_eq!(governor.effective(6_000), 6_000);
        // A round trip that stays over the knee halves the cap on the second confirming report.
        assert_eq!(report(&mut governor, start + Duration::from_secs(3), 0.0, Some(900.0)), None);
        assert_eq!(report(&mut governor, start + Duration::from_secs(4), 0.0, Some(900.0)), Some(3_000));
    }

    #[test]
    fn a_decrease_holds_before_the_cap_climbs_again() {
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(report(&mut governor, start, 20.0, Some(20.0)), Some(3_000));
        // Clean reports straight after the cut do not undo it.
        assert_eq!(report(&mut governor, start + INCREASE_AFTER, 0.0, Some(20.0)), None);
        assert_eq!(governor.cap, Some(3_000));
        assert_eq!(report(&mut governor, start + RECOVERY_AFTER_DECREASE, 0.0, Some(20.0)), Some(3_750));
    }

    #[test]
    fn a_clean_path_climbs_back_but_not_into_the_rate_that_broke_it() {
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(report(&mut governor, start, 20.0, Some(900.0)), Some(3_000));
        // Inside the increase gate the cap stays put.
        assert_eq!(report(&mut governor, start + Duration::from_secs(2), 0.0, Some(20.0)), None);
        // Past the recovery cooldown the climb resumes, and still stops below the break.
        let mut at = start + RECOVERY_AFTER_DECREASE;
        while let Some(cap) = report(&mut governor, at, 0.0, Some(20.0)) {
            assert!(cap <= 5_400, "cap {cap} probed into the rate that broke the path");
            at += INCREASE_AFTER;
        }
        assert_eq!(governor.cap, Some(5_400));
    }

    #[test]
    fn a_probe_after_a_quiet_minute_may_reach_the_viewer_ceiling_again() {
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(report(&mut governor, start, 20.0, Some(900.0)), Some(3_000));
        let mut at = start + PROBE_AFTER;
        let mut reached = None;
        while let Some(cap) = report(&mut governor, at, 0.0, Some(20.0)) {
            reached = Some(cap);
            at += INCREASE_AFTER;
        }
        assert_eq!(reached, Some(6_000));
    }

    #[test]
    fn a_long_clean_path_recovers_above_the_fixed_round_trip_knee() {
        // Issue #259: a loss burst on a 160 ms path, then zero loss at 160-295 ms round trips.
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(report(&mut governor, start, 43.0, Some(161.0)), Some(3_000));
        let mut at = start + PROBE_AFTER;
        let mut reached = None;
        for rtt in [177.0, 165.0, 295.0, 180.0, 170.0, 190.0, 175.0, 168.0, 172.0, 185.0] {
            if let Some(cap) = report(&mut governor, at, 0.0, Some(rtt)) {
                reached = Some(cap);
            }
            at += INCREASE_AFTER;
        }
        assert_eq!(reached, Some(6_000));
        // Queueing well above that base still counts as a backed-up path.
        assert_eq!(report(&mut governor, at, 0.0, Some(450.0)), None);
        assert_eq!(report(&mut governor, at + DECREASE_AFTER, 0.0, Some(450.0)), Some(3_000));
    }

    #[test]
    fn wifi_jitter_below_the_threshold_leaves_the_cap_alone() {
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(report(&mut governor, start, 3.5, Some(60.0)), None);
        assert_eq!(report(&mut governor, start + Duration::from_secs(2), 6.0, Some(90.0)), None);
        assert_eq!(governor.effective(6_000), 6_000);
    }

    #[test]
    fn an_auto_quality_session_halves_from_the_auto_ceiling() {
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(governor.observe(20.0, Some(20.0), AUTO_CEILING_KBPS, 60, 60, &FpsAdapt::default(), start).cap, Some(4_000));
    }

    #[test]
    fn an_explicit_high_rate_recovers_to_the_viewers_choice() {
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(governor.observe(20.0, Some(900.0), 20_000, 60, 60, &FpsAdapt::default(), start).cap, Some(10_000));
        let mut at = start + PROBE_AFTER;
        let mut reached = None;
        while let Some(cap) = governor.observe(0.0, Some(20.0), 20_000, 60, 60, &FpsAdapt::default(), at).cap {
            reached = Some(cap);
            at += INCREASE_AFTER;
        }
        assert_eq!(reached, Some(20_000));
    }

    #[test]
    fn a_rate_below_the_floor_does_not_blind_the_governor_to_a_raise() {
        let mut governor = Governor::default();
        let start = Instant::now();
        // 500k custom sits below the floor: there is no cap to write, the encoder runs at 500.
        assert_eq!(governor.observe(20.0, Some(20.0), 500, 60, 60, &FpsAdapt::default(), start).cap, None);
        // Raised to 6M: the governor must see the real 6M and halve it, not "current == floor".
        assert_eq!(governor.observe(20.0, Some(20.0), 6_000, 60, 60, &FpsAdapt::default(), start + Duration::from_secs(1)).cap, Some(3_000));
    }

    #[test]
    fn sustained_congestion_at_the_floor_keeps_moving_the_probe_clock() {
        let mut governor = Governor::default();
        let start = Instant::now();
        let mut at = start;
        while let Some(cap) = report(&mut governor, at, 20.0, Some(20.0)) {
            assert_eq!(Some(cap), governor.cap);
            at += DECREASE_AFTER;
        }
        // At the floor, ongoing congestion applies no step but must keep the clock fresh.
        assert_eq!(report(&mut governor, at, 20.0, Some(20.0)), None);
        // A brief recovery inside the probe window (from this last congested report) climbs
        // nothing: the aim is still the floor the path just broke at.
        at += PROBE_AFTER - Duration::from_secs(1);
        assert_eq!(report(&mut governor, at, 0.0, Some(20.0)), None);
        // Past the window, the climb restarts from the floor.
        at += Duration::from_secs(2);
        assert_eq!(report(&mut governor, at, 0.0, Some(20.0)), Some(1_300));
    }

    /// One ceiling whose halving reaches the floor in a single step, so the frame ladder is
    /// exercised without walking the whole bitrate ladder first.
    fn adapt() -> FpsAdapt { FpsAdapt { enabled: true } }

    #[test]
    fn congestion_at_the_bitrate_floor_walks_the_frame_ladder_down_to_five() {
        let mut governor = Governor::default();
        let mut at = Instant::now();
        assert_eq!(governor.observe(20.0, Some(20.0), 1_500, 60, 60, &adapt(), at).cap, Some(FLOOR_KBPS));
        // The cap step and the frame step never restart the encoder together: inside the gate
        // the ongoing congestion decides nothing.
        at += Duration::from_secs(1);
        assert_eq!(governor.observe(20.0, Some(20.0), 1_500, 60, 60, &adapt(), at), Decision::default());
        let mut fps = 60;
        for step in [45, 30, 24, 20, 15, 12, 10, 8, 5] {
            at += DECREASE_AFTER;
            assert_eq!(governor.observe(20.0, Some(20.0), 1_500, fps, 60, &adapt(), at).fps, Some(Some(step)), "ladder step {step}");
            fps = step;
        }
        // On the protocol floor there is no smaller frame rate to ask for.
        at += DECREASE_AFTER;
        assert_eq!(governor.observe(20.0, Some(20.0), 1_500, fps, 60, &adapt(), at).fps, None);
    }

    #[test]
    fn without_the_opt_in_a_floor_stays_a_floor() {
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(governor.observe(20.0, Some(20.0), 1_500, 60, 60, &FpsAdapt::default(), start).cap, Some(FLOOR_KBPS));
        for secs in 3..30 {
            assert_eq!(governor.observe(20.0, Some(20.0), 1_500, 60, 60, &FpsAdapt::default(), start + Duration::from_secs(secs)), Decision::default());
        }
    }

    #[test]
    fn frames_climb_back_after_a_quiet_probe_window() {
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(governor.observe(20.0, Some(20.0), 1_500, 60, 60, &adapt(), start).cap, Some(FLOOR_KBPS));
        assert_eq!(governor.observe(20.0, Some(20.0), 1_500, 60, 60, &adapt(), start + DECREASE_AFTER).fps, Some(Some(45)));
        // Clean reports lift the bitrate first, and no frame climbs inside the probe window
        // of the last congestion (a relay at 300 ms+ never lifts the cap to its ceiling).
        let mut at = start + DECREASE_AFTER + RECOVERY_AFTER_DECREASE;
        let mut cap = FLOOR_KBPS;
        while at < start + DECREASE_AFTER + PROBE_AFTER {
            let d = governor.observe(0.0, Some(20.0), 1_500, 45, 60, &adapt(), at);
            assert_eq!(d.fps, None, "frames must not climb before the probe window passed");
            if let Some(c) = d.cap { cap = c; }
            at += INCREASE_AFTER;
        }
        assert_eq!(cap, FLOOR_KBPS, "the broken path must not lift its cap above the aim yet");
        // Past the window the bitrate resumes its climb to the ceiling…
        assert_eq!(governor.observe(0.0, Some(20.0), 1_500, 45, 60, &adapt(), at).cap, Some(1_300));
        at += INCREASE_AFTER;
        assert_eq!(governor.observe(0.0, Some(20.0), 1_500, 45, 60, &adapt(), at).cap, Some(1_500));
        // …and once the cap has no step left, frames climb, capped by the viewer's nominal rate.
        at += INCREASE_AFTER;
        assert_eq!(governor.observe(0.0, Some(20.0), 1_500, 45, 60, &adapt(), at).fps, Some(Some(60)));
        // …and once the stream runs at the viewer's rate again the floor is lifted outright,
        // so a later viewer raise to 90 fps is not clamped by a stale governor step.
        let later = at + DECREASE_AFTER * 2;
        assert_eq!(governor.observe(0.0, Some(20.0), 1_500, 60, 60, &adapt(), later).fps, Some(None));
        assert_eq!(governor.fps, None);
    }

    #[test]
    fn rtt_jitter_without_loss_does_not_pin_the_frame_ladder() {
        // A relay link as measured: one loss burst walks the stream to the floor, then 0%
        // loss while the round trip oscillates across the 300 ms knee with a spike every
        // few reports. The spikes still hold the bitrate down, but they must not re-arm
        // the probe clock: they used to pin the frames at 5 fps for as long as the
        // session ran (measured: over thirteen minutes on a quietly streaming path).
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(governor.observe(20.0, Some(40.0), 1_500, 60, 60, &adapt(), start).cap, Some(FLOOR_KBPS));
        let mut at = start;
        let mut fps = 60;
        while fps > 5 {
            at += Duration::from_secs(4);
            governor.observe(0.0, Some(320.0), 1_500, fps, 60, &adapt(), at);
            at += Duration::from_secs(1);
            let d = governor.observe(0.0, Some(340.0), 1_500, fps, 60, &adapt(), at);
            assert_eq!(d.cap, None, "the floor holds");
            fps = d.fps.flatten().expect("the ladder walks down on jitter alone");
        }
        // The clock was armed once, by the loss burst. Past its window the path lifts its
        // cap back to the ceiling and the frames climb, spikes notwithstanding.
        at += PROBE_AFTER;
        let mut climbed = None;
        for step in 0..4 {
            let d = governor.observe(0.0, Some(40.0), 1_500, fps, 60, &adapt(), at + Duration::from_secs(4 * step));
            if let Some(rate @ Some(_)) = d.fps { climbed = rate; break; }
        }
        assert_eq!(climbed, Some(8), "frames climb the ladder once the probe window passed without loss");
        let d = governor.observe(0.0, Some(40.0), 1_500, 8, 60, &adapt(), at + Duration::from_secs(12));
        assert_eq!(d.fps, Some(Some(10)), "the climb walks one rung at a time, never jumps to the ceiling");
        // A confirmed round-trip spike pair still answers with the bitrate halving.
        at += Duration::from_secs(24);
        governor.observe(0.0, Some(330.0), 1_500, 8, 60, &adapt(), at);
        assert_eq!(governor.observe(0.0, Some(330.0), 1_500, 8, 60, &adapt(), at + Duration::from_secs(1)).cap,
            Some(FLOOR_KBPS), "real queueing still halves the risen cap");
    }

    #[test]
    fn frames_climb_back_on_a_marginal_path_that_never_reads_clean() {
        let mut governor = Governor::default();
        let start = Instant::now();
        assert_eq!(governor.observe(20.0, Some(20.0), 1_500, 60, 60, &adapt(), start).cap, Some(FLOOR_KBPS));
        assert_eq!(governor.observe(20.0, Some(20.0), 1_500, 60, 60, &adapt(), start + DECREASE_AFTER).fps, Some(Some(45)));
        // 3% loss over 200 ms never reads clean: it holds the bitrate exactly as before…
        let mut at = start + DECREASE_AFTER + RECOVERY_AFTER_DECREASE;
        while at < start + DECREASE_AFTER + PROBE_AFTER {
            assert_eq!(governor.observe(3.0, Some(200.0), 1_500, 45, 60, &adapt(), at), Decision::default(),
                "a marginal report must neither lift the cap nor climb frames early");
            at += INCREASE_AFTER;
        }
        // …but past the quiet window the path has demonstrably stopped collapsing, and the
        // frames that a real relay path recovers to matter more than the last cap step.
        assert_eq!(governor.observe(3.0, Some(200.0), 1_500, 45, 60, &adapt(), at).fps, Some(Some(60)));
        assert_eq!(governor.cap, Some(FLOOR_KBPS), "the marginal path keeps its bitrate floor");
    }

    #[test]
    fn rtt_only_congestion_keeps_the_ninety_percent_bitrate_ceiling() {
        let mut governor = Governor::default();
        let no_fps = FpsAdapt::default();
        let base_at = Instant::now();
        governor.observe(0.0, Some(40.0), 2_400, 30, 30, &no_fps, base_at);
        let start = base_at + Duration::from_secs(1);
        assert_eq!(governor.observe(0.0, Some(330.0), 2_400, 30, 30, &no_fps, start), Decision::default());
        assert_eq!(governor.observe(0.0, Some(340.0), 2_400, 30, 30, &no_fps, start + DECREASE_AFTER + Duration::from_secs(1)).cap,
            Some(1_200), "a confirmed RTT spike halves the cap");
        // Inside the probe window recovery must stop at 90% of the rate that broke the path.
        assert_eq!(governor.observe(0.0, Some(40.0), 2_400, 30, 30, &no_fps, start + Duration::from_secs(15)).cap, Some(1_700));
        assert_eq!(governor.observe(0.0, Some(40.0), 2_400, 30, 30, &no_fps, start + Duration::from_secs(19)).cap, Some(2_160));
        assert_eq!(governor.observe(0.0, Some(40.0), 2_400, 30, 30, &no_fps, start + Duration::from_secs(23)).cap, None,
            "2,400 * 0.9 is the ceiling until the probe window expires");
        assert_eq!(governor.cap, Some(2_160));
        assert_eq!(governor.observe(0.0, Some(40.0), 2_400, 30, 30, &no_fps, start + DECREASE_AFTER + PROBE_AFTER + Duration::from_secs(2)).cap,
            Some(2_400), "the full viewer ceiling is available again after 60 s");
    }
}
