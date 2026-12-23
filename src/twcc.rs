//! Sender-side transport-wide congestion feedback (draft-holmer-rmcat-transport-wide-cc-extensions-01).
//! We keep only bounded sequence/time/size history, never media contents or endpoint addresses.
//! This supplies a conservative queue-growth signal, not a full GCC bandwidth estimator.
use std::{collections::VecDeque,sync::{Arc,Mutex},time::{Duration,Instant}};
use async_trait::async_trait;
use webrtc::{
    interceptor::{self,Attributes,Interceptor,InterceptorBuilder,RTPWriter,RTPReader,RTCPReader,RTCPWriter,stream_info::StreamInfo},
    rtcp::{packet::Packet as RtcpPacket,transport_feedbacks::transport_layer_cc::{TransportLayerCc,PacketStatusChunk,SymbolTypeTcc}},
    rtp::packet::Packet,util::MarshalSize,
};
pub(crate) const URI:&str="http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01";
const HISTORY:usize=16_384; // less than half a 16-bit sequence epoch
const MAX_REPORT:usize=8192;
const REF_WRAP:i64=1<<24;

#[derive(Clone,Copy,Debug)]
pub(crate) struct Sample {
    pub at:Instant,
    pub queue_ms:f64,
    pub growth_ms:f64,
    pub sent_kbps:u32, // video RTP bytes over the matched send window, not wire rate
    pub acked_kbps:u32, // approximate received video bytes over arrival span
    pub missing_percent:f32, // statuses missing in feedback, not final RTP loss
    pub matched:u32,
    // Robust positive delay slope over the sender timeline, not RTCP arrival time.
    pub trend_ms_per_s:Option<f64>,
    // A timed, sufficiently populated video-only delivery sample. Idle/short
    // bursts and timestamp-less acknowledgments cannot bound path capacity.
    pub delivery_kbps:Option<u32>,
}

#[derive(Clone,Copy,Debug)]
enum Received { Missing, NoDelta, At(i64) }
fn decode(report:&TransportLayerCc)->Option<Vec<Received>> {
    let count=usize::from(report.packet_status_count);
    if count==0 || count>MAX_REPORT {return None;}
    let mut symbols=Vec::with_capacity(count);
    for chunk in &report.packet_chunks {
        let remaining=count.saturating_sub(symbols.len());
        if remaining==0 {break;}
        match chunk {
            PacketStatusChunk::RunLengthChunk(run)=>{
                if run.run_length==0 {return None;}
                symbols.extend(std::iter::repeat_n(run.packet_status_symbol,usize::from(run.run_length).min(remaining)));
            }
            PacketStatusChunk::StatusVectorChunk(vec)=>{
                symbols.extend(vec.symbol_list.iter().take(remaining).copied());
            }
        }
    }
    if symbols.len()!=count {return None;}
    let mut deltas=report.recv_deltas.iter();
    let mut offset=0i64;
    let mut arrivals=Vec::with_capacity(count);
    for symbol in symbols {
        let status=match symbol {
            SymbolTypeTcc::PacketNotReceived=>Received::Missing,
            SymbolTypeTcc::PacketReceivedWithoutDelta=>Received::NoDelta,
            SymbolTypeTcc::PacketReceivedSmallDelta|SymbolTypeTcc::PacketReceivedLargeDelta=>{
                let delta=deltas.next()?;
                if delta.type_tcc_packet!=symbol {return None;}
                offset=offset.checked_add(delta.delta)?;
                Received::At(offset)
            }
        };
        arrivals.push(status);
    }
    if deltas.next().is_some() {return None;}
    Some(arrivals)
}

#[derive(Clone,Copy,Debug)]
struct Sent {seq:u64,us:i64,bytes:u32,video:bool,valid:bool}
#[derive(Default,Debug)]
struct Window {
    start:Option<i64>,end:i64,matched:u32,missing:u32,video_packets:u32,
    sent:u64,acked:u64,transit:Vec<i64>,arrival_min:Option<i64>,arrival_max:Option<i64>,
    video_timed:u32,video_acked_timed:u64,video_arrival_min:Option<i64>,video_arrival_max:Option<i64>,
    video_send_min:Option<i64>,video_send_max:Option<i64>,
}
impl Window {
    fn add(&mut self,p:Sent,status:Received,reference:i64) {
        self.start.get_or_insert(p.us);self.end=p.us;
        self.matched+=1;
        if p.video {
            self.sent+=u64::from(p.bytes);self.video_packets+=1;
            self.video_send_min.get_or_insert(p.us);self.video_send_max=Some(p.us);
        }
        match status {
            Received::Missing=>self.missing+=1,
            Received::NoDelta=>if p.video {self.acked+=u64::from(p.bytes);},
            Received::At(offset)=>{
                if p.video {self.acked+=u64::from(p.bytes);}
                let arrival=reference+offset;
                if p.video {
                    self.video_timed+=1;
                    self.video_acked_timed+=u64::from(p.bytes);
                    self.video_arrival_min=Some(self.video_arrival_min.map_or(arrival,|v|v.min(arrival)));
                    self.video_arrival_max=Some(self.video_arrival_max.map_or(arrival,|v|v.max(arrival)));
                }
                self.arrival_min=Some(self.arrival_min.map_or(arrival,|v|v.min(arrival)));
                self.arrival_max=Some(self.arrival_max.map_or(arrival,|v|v.max(arrival)));
                self.transit.push(arrival-p.us);
            }
        }
    }
    fn span(&self)->i64 {self.start.map_or(0,|v|self.end-v)}
}

// Track the *direction* of the lower-quintile transit series. The median of
// pairwise slopes resists a delayed feedback burst or an isolated slow
// packet. Require repeated positive steps so a path-delay step or one large
// keyframe burst does not look like a growing queue. Time is sender-side us.
#[derive(Default)]
struct DelayTrend { points:VecDeque<(i64,i64)> }
impl DelayTrend {
    fn update(&mut self,send_us:i64,transit_us:i64)->Option<f64> {
        if self.points.back().is_some_and(|(last,_)|send_us<=*last || send_us-*last>1_000_000) {
            self.points.clear();
        }
        self.points.push_back((send_us,transit_us));
        while self.points.len()>7 || self.points.front().is_some_and(|(at,_)|send_us-at>2_000_000) {
            self.points.pop_front();
        }
        if self.points.len()<4 || send_us-self.points.front()?.0<750_000 {return None;}
        let increasing=self.points.iter().zip(self.points.iter().skip(1))
            .filter(|(a,b)|b.1-a.1>=1_500).count();
        if increasing<3 || increasing*3<(self.points.len()-1)*2 {return None;}
        let mut slopes=Vec::with_capacity(21);
        for (i,&(t0,d0)) in self.points.iter().enumerate() {
            for &(t1,d1) in self.points.iter().skip(i+1) {
                slopes.push((d1-d0) as f64*1000./(t1-t0) as f64);
            }
        }
        slopes.sort_unstable_by(f64::total_cmp);
        let slope=slopes[slopes.len()/2];
        (slope.is_finite() && slope>0.).then_some(slope)
    }
}

struct Inner {
    epoch:Instant,next:u64,sent:VecDeque<Sent>,last_covered:Option<u64>,last_ref:Option<i64>,
    window:Window,baseline:VecDeque<(Instant,i64)>,previous:Option<(Instant,i64)>,trend:DelayTrend,probe:crate::media_probe::Tracker,
}
impl Inner {
    fn new(now:Instant)->Self {
        Self{epoch:now,next:0,sent:VecDeque::new(),last_covered:None,last_ref:None,
            window:Window::default(),baseline:VecDeque::new(),previous:None,trend:DelayTrend::default(),probe:Default::default()}
    }
    fn record(&mut self,now:Instant,bytes:u32,video:bool)->u64 {
        let seq=self.next;self.next+=1;
        let us=now.saturating_duration_since(self.epoch).as_micros().min(i64::MAX as u128) as i64;
        self.sent.push_back(Sent{seq,us,bytes,video,valid:true});
        while self.sent.len()>HISTORY || self.sent.front().is_some_and(|p|us-p.us>8_000_000) {self.sent.pop_front();}
        seq
    }
    fn invalidate(&mut self,seq:u64) {
        if let Some(first)=self.sent.front() {
            if let Some(p)=self.sent.get_mut(seq.saturating_sub(first.seq) as usize) {
                if p.seq==seq {p.valid=false;}
            }
        }
    }
    fn unwrap_seq(&self,base:u16)->Option<u64> {
        let latest=self.next.checked_sub(1)?;
        latest.checked_sub(u64::from((latest as u16).wrapping_sub(base)))
    }
    fn unwrap_ref(&self,raw:u32)->i64 {
        let raw=i64::from(raw&0x00ff_ffff);
        self.last_ref.map_or(raw,|prev|prev+((raw-prev+REF_WRAP/2).rem_euclid(REF_WRAP)-REF_WRAP/2))
    }
    fn observe(&mut self,report:&TransportLayerCc,now:Instant)->Option<Sample> {
        let decoded=decode(report)?;
        let base=self.unwrap_seq(report.base_sequence_number)?;
        let end=base.checked_add(decoded.len() as u64-1)?;
        let first=self.sent.front()?.seq;
        if base<first || end>=self.next || self.last_covered.is_some_and(|v|end<=v) {return None;}
        // Missing feedback is not packet loss. Do not bridge a hole with a delay trend.
        if self.last_covered.is_some_and(|v|base>v+1) || self.previous.is_some_and(|(at,_)|now.saturating_duration_since(at)>Duration::from_secs(2)) {
            self.window=Window::default();self.previous=None;self.baseline.clear();self.trend.points.clear();
        }
        let reference=self.unwrap_ref(report.reference_time);
        self.last_ref=Some(reference);
        for (i,status) in decoded.into_iter().enumerate() {
            let seq=base+i as u64;
            if self.last_covered.is_some_and(|v|seq<=v) {continue;}
            if let Some(p)=self.sent.get((seq-first) as usize).copied().filter(|p|p.seq==seq && p.valid) {
                self.window.add(p,status,reference*64_000);
                self.probe.status(seq,match status {Received::At(offset)=>Some(reference*64_000+offset),_=>None});
            }
        }
        self.last_covered=Some(end);
        let span=self.window.span();
        if span<250_000 {return None;}
        if self.window.transit.len()<8 || self.window.video_packets<4 || self.window.matched<12 {
            if span>1_000_000 {self.window=Window::default();}
            return None;
        }
        let mut w=std::mem::take(&mut self.window);
        // The lower quintile avoids treating a single reordered packet or
        // instantaneous keyframe burst as growth of the path's standing queue.
        w.transit.sort_unstable();
        let p20=w.transit[(w.transit.len()-1)/5];
        while self.baseline.front().is_some_and(|(t,_)|now.saturating_duration_since(*t)>Duration::from_secs(30)) || self.baseline.len()>=120 {self.baseline.pop_front();}
        self.baseline.push_back((now,p20));
        let min=self.baseline.iter().map(|(_,p)|*p).min().unwrap_or(p20);
        let growth=self.previous.map_or(0,|(_,p)|p20-p);
        self.previous=Some((now,p20));
        let arrival_span=w.arrival_max.zip(w.arrival_min).map_or(span,|(a,b)|(a-b).max(50_000));
        let rate=|bytes:u64,us:i64|((bytes.saturating_mul(8000))/us.max(1) as u64).min(u64::from(u32::MAX)) as u32;
        let trend_ms_per_s=self.trend.update(w.end,p20);
        let delivery_kbps=w.video_send_max.zip(w.video_send_min)
            .zip(w.video_arrival_max.zip(w.video_arrival_min))
            .filter(|((s1,s0),(a1,a0))|s1-s0>=200_000 && a1-a0>=100_000
                && w.video_packets>=12 && w.video_timed*5>=w.video_packets*4)
            .map(|(_, (a1,a0))|rate(w.video_acked_timed,a1-a0));
        Some(Sample{at:now,queue_ms:(p20-min).max(0) as f64/1000.,growth_ms:growth as f64/1000.,
            sent_kbps:rate(w.sent,span),acked_kbps:rate(w.acked,arrival_span),
            missing_percent:w.missing as f32*100./w.matched as f32,matched:w.matched,
            trend_ms_per_s,delivery_kbps})
    }
}

// The existing NACK responder retries the original RTP packet (same media
// SSRC/sequence/timestamp). Bound *only* those repairs during confirmed
// congestion. First sends and all nonvideo streams bypass the budget.
#[derive(Clone,Copy)]
struct SeenRtp {ssrc:u32,seq:u16,timestamp:u32,at:Instant}
#[derive(Default)]
struct RepairBudget {
    seen:Vec<Option<SeenRtp>>,
    until:Option<Instant>,
    updated:Option<Instant>,
    rate:f64,
    burst:f64,
    tokens:f64,
    admitted:u64,
    limited:u64,
}
impl RepairBudget {
    fn refill(&mut self,at:Instant) {
        if let Some(last)=self.updated {
            self.tokens=(self.tokens+at.saturating_duration_since(last).as_secs_f64()*self.rate).min(self.burst);
        }
        self.updated=Some(at);
    }
    fn arm(&mut self,cap_kbps:u32,at:Instant) {
        let active=self.until.is_some_and(|until|at<until);
        if active {self.refill(at);}
        // 35% of media cap; a bounded burst gives the decoder a chance to
        // recover small gaps even on a low-rate path. No budget for first sends.
        self.rate=(f64::from(cap_kbps)*1000./8.*0.35).clamp(8192.,262144.);
        self.burst=(self.rate*0.1).clamp(32768.,65536.);
        self.tokens=if active {self.tokens.min(self.burst)}else{self.burst};
        self.updated=Some(at);
        self.until=Some(at+Duration::from_secs(5));
    }
    fn admit(&mut self,ssrc:u32,seq:u16,timestamp:u32,bytes:u32,at:Instant)->bool {
        if self.seen.is_empty() {self.seen.resize(4096,None);}
        let index=(usize::from(seq)^(ssrc as usize))%self.seen.len();
        let repeat=self.seen[index].is_some_and(|p|p.ssrc==ssrc && p.seq==seq && p.timestamp==timestamp
            && at.saturating_duration_since(p.at)<Duration::from_secs(4));
        if !repeat {
            self.seen[index]=Some(SeenRtp{ssrc,seq,timestamp,at});
            return true;
        }
        if self.until.is_some_and(|until|at<until) {
            self.refill(at);
            if self.tokens<f64::from(bytes) {self.limited+=1;return false;}
            self.tokens-=f64::from(bytes);
        }
        self.admitted+=1;
        true
    }
}

pub(crate) struct Feedback {
    state:Mutex<Inner>,
    repair:Mutex<RepairBudget>,
    samples:tokio::sync::watch::Sender<Option<Sample>>,
}
impl std::fmt::Debug for Feedback {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {f.write_str("TwccFeedback")}
}
impl Feedback {
    pub fn new()->Arc<Self> {Arc::new(Self{state:Mutex::new(Inner::new(Instant::now())),repair:Mutex::new(RepairBudget::default()),samples:tokio::sync::watch::channel(None).0})}
    pub fn subscribe(&self)->tokio::sync::watch::Receiver<Option<Sample>> {self.samples.subscribe()}
    pub(crate) fn request_probe(&self,r:crate::media_probe::Request)->bool {
        self.state.lock().unwrap_or_else(|e|e.into_inner()).probe.request(r)
    }
    pub(crate) fn begin_probe(&self,at:Instant,cap:u32,sequence:u16,timestamp:u32,sizes:&[usize],span_ms:u32)->Option<crate::media_probe::Pacing> {
        self.state.lock().unwrap_or_else(|e|e.into_inner()).probe.begin(at,cap,sequence,timestamp,sizes,span_ms)
    }
    pub(crate) fn seal_probe(&self) {self.state.lock().unwrap_or_else(|e|e.into_inner()).probe.seal();}
    pub(crate) fn take_probe_result(&self,at:Instant)->Option<crate::media_probe::Result> {
        self.state.lock().unwrap_or_else(|e|e.into_inner()).probe.take(at)
    }
    pub fn arm_repair_budget(&self,cap_kbps:u32,at:Instant) {
        self.repair.lock().unwrap_or_else(|e|e.into_inner()).arm(cap_kbps,at);
    }
    pub fn repair_counts(&self)->(u64,u64) {
        let r=self.repair.lock().unwrap_or_else(|e|e.into_inner());
        (r.admitted,r.limited)
    }
    fn admit_video(&self,p:&Packet,bytes:u32)->bool {
        self.repair.lock().unwrap_or_else(|e|e.into_inner()).admit(
            p.header.ssrc,p.header.sequence_number,p.header.timestamp,bytes,Instant::now())
    }
    fn record(&self,bytes:u32,video:bool,p:&Packet)->u64 {
        let mut inner=self.state.lock().unwrap_or_else(|e|e.into_inner());
        let at=Instant::now();
        let seq=inner.record(at,bytes,video);
        if video {
            let us=at.saturating_duration_since(inner.epoch).as_micros().min(i64::MAX as u128) as i64;
            inner.probe.record(p.header.sequence_number,p.header.timestamp,seq,us,bytes);
        }
        seq
    }
    fn invalidate(&self,seq:u64) {self.state.lock().unwrap_or_else(|e|e.into_inner()).invalidate(seq);}
    fn observe(&self,report:&TransportLayerCc) {
        let sample=self.state.lock().unwrap_or_else(|e|e.into_inner()).observe(report,Instant::now());
        if let Some(sample)=sample {self.samples.send_replace(Some(sample));}
    }
}

pub(crate) struct SenderBuilder(pub Arc<Feedback>);
impl InterceptorBuilder for SenderBuilder {
    fn build(&self,_:&str)->Result<Arc<dyn Interceptor+Send+Sync>,interceptor::Error> {Ok(Arc::new(Sender(self.0.clone())))}
}
struct Sender(Arc<Feedback>);
struct Writer {next:Arc<dyn RTPWriter+Send+Sync>,feedback:Arc<Feedback>,id:u8,video:bool}
#[async_trait]
impl RTPWriter for Writer {
    async fn write(&self,p:&Packet,a:&Attributes)->Result<usize,interceptor::Error> {
        let bytes=(p.marshal_size()+4).min(u32::MAX as usize) as u32;
        // A refused repair never enters the transport sequence history and
        // never blocks an original RTP packet or adds artificial TWCC loss.
        if self.video && !self.feedback.admit_video(p,bytes) {return Ok(0);}
        let mut packet=p.clone();
        let seq=self.feedback.record(bytes,self.video,p);
        // Preserve all existing RTP metadata; if an extension cannot be appended,
        // send the original packet instead and do not use it for measurement.
        if packet.header.set_extension(self.id,bytes::Bytes::copy_from_slice(&(seq as u16).to_be_bytes())).is_err() {
            self.feedback.invalidate(seq);
            return self.next.write(p,a).await;
        }
        let result=self.next.write(&packet,a).await;
        if result.as_ref().map_or(true,|n|*n==0) {self.feedback.invalidate(seq);}
        result
    }
}
struct Reader {next:Arc<dyn RTCPReader+Send+Sync>,feedback:Arc<Feedback>}
#[async_trait]
impl RTCPReader for Reader {
    async fn read(&self,b:&mut[u8],a:&Attributes)->Result<(Vec<Box<dyn RtcpPacket+Send+Sync>>,Attributes),interceptor::Error> {
        let (packets,attrs)=self.next.read(b,a).await?;
        for packet in &packets {if let Some(report)=packet.as_any().downcast_ref::<TransportLayerCc>() {self.feedback.observe(report);}}
        Ok((packets,attrs))
    }
}
#[async_trait]
impl Interceptor for Sender {
    async fn bind_local_stream(&self,info:&StreamInfo,writer:Arc<dyn RTPWriter+Send+Sync>)->Arc<dyn RTPWriter+Send+Sync> {
        // The current RTP implementation uses one-byte extensions for these short
        // metadata values. An incompatible ID must not break live media.
        let Some(ext)=info.rtp_header_extensions.iter().find(|e|e.uri==URI && (1..=14).contains(&e.id)) else{return writer;};
        log::info!("TWCC sender extension negotiated: video={}",info.mime_type.to_ascii_lowercase().starts_with("video/"));
        Arc::new(Writer{next:writer,feedback:self.0.clone(),id:ext.id as u8,video:info.mime_type.to_ascii_lowercase().starts_with("video/")})
    }
    async fn bind_rtcp_reader(&self,reader:Arc<dyn RTCPReader+Send+Sync>)->Arc<dyn RTCPReader+Send+Sync> {Arc::new(Reader{next:reader,feedback:self.0.clone()})}
    async fn bind_rtcp_writer(&self,writer:Arc<dyn RTCPWriter+Send+Sync>)->Arc<dyn RTCPWriter+Send+Sync>{writer}
    async fn bind_remote_stream(&self,_:&StreamInfo,reader:Arc<dyn RTPReader+Send+Sync>)->Arc<dyn RTPReader+Send+Sync>{reader}
    async fn unbind_local_stream(&self,_:&StreamInfo){}
    async fn unbind_remote_stream(&self,_:&StreamInfo){}
    async fn close(&self)->Result<(),interceptor::Error>{Ok(())}
}

#[cfg(test)]
mod tests {
    use super::*;
    use webrtc::rtcp::transport_feedbacks::transport_layer_cc::{RecvDelta,RunLengthChunk,StatusVectorChunk,StatusChunkTypeTcc,SymbolSizeTypeTcc};
    fn run_report(base:u16,count:u16,arrival_us:i64,spacing:i64)->TransportLayerCc {
        let ref_time=arrival_us.div_euclid(64_000);
        let deltas=(0..count).map(|i|RecvDelta{type_tcc_packet:SymbolTypeTcc::PacketReceivedLargeDelta,
            delta:if i==0 {arrival_us.rem_euclid(64_000)}else{spacing}}).collect();
        TransportLayerCc{base_sequence_number:base,packet_status_count:count,reference_time:(ref_time.rem_euclid(REF_WRAP)) as u32,
            packet_chunks:vec![PacketStatusChunk::RunLengthChunk(RunLengthChunk{packet_status_symbol:SymbolTypeTcc::PacketReceivedLargeDelta,
                run_length:count,..Default::default()})],recv_deltas:deltas,..Default::default()}
    }
    #[test]
    fn decoding_respects_missing_without_delta_negative_and_padding() {
        let r=TransportLayerCc{packet_status_count:4,
            packet_chunks:vec![PacketStatusChunk::StatusVectorChunk(StatusVectorChunk{
                type_tcc:StatusChunkTypeTcc::StatusVectorChunk,symbol_size:SymbolSizeTypeTcc::TwoBit,
                symbol_list:vec![SymbolTypeTcc::PacketReceivedSmallDelta,SymbolTypeTcc::PacketNotReceived,
                    SymbolTypeTcc::PacketReceivedWithoutDelta,SymbolTypeTcc::PacketReceivedLargeDelta,
                    SymbolTypeTcc::PacketNotReceived]})],
            recv_deltas:vec![RecvDelta{type_tcc_packet:SymbolTypeTcc::PacketReceivedSmallDelta,delta:1000},
                RecvDelta{type_tcc_packet:SymbolTypeTcc::PacketReceivedLargeDelta,delta:-250}],..Default::default()};
        let a=decode(&r).unwrap();
        assert!(matches!(a[0],Received::At(1000)));
        assert!(matches!(a[1],Received::Missing));
        assert!(matches!(a[2],Received::NoDelta));
        assert!(matches!(a[3],Received::At(750)));
        let mut malformed=r;malformed.recv_deltas.pop();
        assert!(decode(&malformed).is_none());
    }
    #[test]
    fn persistent_slow_growth_has_trend_but_route_step_and_spike_do_not() {
        let mut trend=DelayTrend::default();
        for i in 0..6 {
            let slope=trend.update(i*250_000, i*3_000);
            if i>=3 {assert!((slope.unwrap()-12.).abs()<0.01);} else {assert!(slope.is_none());}
        }
        assert!(trend.update(4_000_000,100_000).is_none()); // feedback gap
        for i in 1..7 {assert!(trend.update(4_000_000+i*250_000,100_000).is_none());}
        let mut spike=DelayTrend::default();
        for i in 0..7 {
            let delay=if i==3 {80_000} else if i>=5 {35_000} else {0};
            assert!(spike.update(i*250_000,delay).is_none());
        }
    }
    #[test]
    fn wrap_and_duplicate_feedback_does_not_fake_growth() {
        let t=Instant::now();let mut h=Inner::new(t);h.next=65520;
        let receiver=(REF_WRAP-2)*64_000;
        for i in 0..30 {h.record(t+Duration::from_millis(i*10),1000,true);}
        let r=run_report(65520,30,receiver,10_000);
        let first=h.observe(&r,t+Duration::from_millis(350)).unwrap();
        assert_eq!(first.queue_ms,0.);assert_eq!(first.matched,30);
        assert!(first.delivery_kbps.is_some_and(|v|(800..=830).contains(&v)));
        assert!(h.observe(&r,t+Duration::from_millis(360)).is_none());
        for i in 30..60 {h.record(t+Duration::from_millis(i*10),1000,true);}
        let next=run_report((65520u32+30) as u16,30,receiver+300_000,10_000);
        let second=h.observe(&next,t+Duration::from_millis(650)).unwrap();
        assert_eq!(second.queue_ms,0.);assert_eq!(second.growth_ms,0.);
        for i in 60..90 {h.record(t+Duration::from_millis(i*10),1000,true);}
        let next=run_report((65520u32+60) as u16,30,receiver+640_000,10_000);
        let growing=h.observe(&next,t+Duration::from_millis(950)).unwrap();
        assert_eq!(growing.queue_ms,40.);assert_eq!(growing.growth_ms,40.);
        assert!(growing.sent_kbps>=800 && growing.sent_kbps<=830);
    }
    #[test]
    fn delivery_estimate_requires_long_enough_timestamped_video_not_audio_or_bursts() {
        let t=Instant::now();
        let mut feedback=Inner::new(t);
        // Sufficient total feedback, but just four video packets: audio must
        // not allow a tiny video burst to act as a bandwidth estimate.
        for i in 0..30 {feedback.record(t+Duration::from_millis(i*10),1000,i<4);}
        let a=feedback.observe(&run_report(0,30,0,10_000),t+Duration::from_millis(350)).unwrap();
        assert!(a.delivery_kbps.is_none());
        // Twelve video packets over 110ms, despite a long mixed send window.
        for i in 30..60 {feedback.record(t+Duration::from_millis(i*10),1000,i<42);}
        let b=feedback.observe(&run_report(30,30,300_000,10_000),t+Duration::from_millis(650)).unwrap();
        assert!(b.delivery_kbps.is_none());
        for i in 60..90 {feedback.record(t+Duration::from_millis(i*10),1000,true);}
        let c=feedback.observe(&run_report(60,30,600_000,10_000),t+Duration::from_millis(950)).unwrap();
        assert!(c.delivery_kbps.is_some_and(|v|(800..=830).contains(&v)));
    }
    #[test]
    fn missing_feedback_range_resets_baseline_not_counts_as_loss() {
        let t=Instant::now();let mut h=Inner::new(t);
        for i in 0..90 {h.record(t+Duration::from_millis(i*10),1000,true);}
        let a=h.observe(&run_report(0,30,0,10_000),t+Duration::from_millis(350)).unwrap();
        assert_eq!(a.queue_ms,0.);
        let b=h.observe(&run_report(60,30,700_000,10_000),t+Duration::from_millis(950)).unwrap();
        assert_eq!(b.queue_ms,0.);assert_eq!(b.growth_ms,0.);assert_eq!(b.missing_percent,0.);
    }

    #[test]
    fn repair_budget_never_blocks_first_send_and_expires_without_refilling_on_rearm() {
        let t=Instant::now();let mut b=RepairBudget::default();
        for seq in 0..100 {assert!(b.admit(7,seq,5,1000,t));}
        b.arm(800,t);
        let allowed=(0..100).filter(|&seq|b.admit(7,seq,5,1000,t)).count();
        assert_eq!(allowed,32);
        assert_eq!((b.admitted,b.limited),(32,68));
        b.arm(800,t);
        assert!(!b.admit(7,90,5,1000,t));
        for seq in 100..200 {assert!(b.admit(7,seq,5,1000,t));}
        // Sequence reuse on a new media timestamp is not a repair.
        assert!(b.admit(7,0,6,1000,t));
        assert!(b.admit(9,1,5,1000,t));
        let later=t+Duration::from_millis(250);
        assert!((50..57).all(|seq|b.admit(7,seq,5,1000,later)));
        let expired=t+Duration::from_secs(6);
        assert!(b.admit(7,50,5,1000,expired));
    }

    #[tokio::test]
    async fn limited_repair_does_not_allocate_transport_sequence_but_original_does() {
        struct Sink;
        #[async_trait]
        impl RTPWriter for Sink {
            async fn write(&self,p:&Packet,_:&Attributes)->Result<usize,interceptor::Error>{Ok(p.marshal_size())}
        }
        let f=Feedback::new();
        let w=Writer{next:Arc::new(Sink),feedback:f.clone(),id:3,video:true};
        let mut packet=Packet{header:webrtc::rtp::header::Header{version:2,ssrc:3,sequence_number:2,timestamp:15,..Default::default()},
            payload:vec![0x55;1000].into()};
        assert!(w.write(&packet,&Attributes::new()).await.unwrap()>0);
        f.arm_repair_budget(800,Instant::now());
        for _ in 0..100 {let _=w.write(&packet,&Attributes::new()).await.unwrap();}
        let (admitted,limited)=f.repair_counts();
        assert!(limited>0 && admitted>0);
        assert_eq!(f.state.lock().unwrap().next,1+admitted);
        packet.header.sequence_number=3;
        assert!(w.write(&packet,&Attributes::new()).await.unwrap()>0);
        assert_eq!(f.state.lock().unwrap().next,2+admitted);
    }
    #[tokio::test]
    async fn repeated_rtp_sequence_uses_fresh_transport_sequence_even_at_wrap() {
        #[derive(Default)]
        struct Sink(Mutex<Vec<(u16,u16)>>);
        #[async_trait]
        impl RTPWriter for Sink {
            async fn write(&self,p:&Packet,_:&Attributes)->Result<usize,interceptor::Error>{
                let ext=p.header.get_extension(3).unwrap();
                self.0.lock().unwrap().push((p.header.sequence_number,u16::from_be_bytes([ext[0],ext[1]])));
                Ok(p.marshal_size())
            }
        }
        let feedback=Feedback::new();feedback.state.lock().unwrap().next=65535;
        let sink=Arc::new(Sink::default());
        let writer=Writer{next:sink.clone(),feedback,id:3,video:true};
        let packet=Packet{header:webrtc::rtp::header::Header{version:2,sequence_number:77,..Default::default()},
            payload:bytes::Bytes::from_static(&[1,2,3])};
        writer.write(&packet,&Attributes::new()).await.unwrap();
        writer.write(&packet,&Attributes::new()).await.unwrap();
        assert_eq!(*sink.0.lock().unwrap(),vec![(77,65535),(77,0)]);
        assert!(packet.header.get_extension(3).is_none()); // retransmit original RTP unchanged
    }

    #[tokio::test]
    async fn media_probe_uses_existing_video_packets_and_actual_twcc_feedback() {
        probe_virtual_codec(crate::capture_setting::VideoCodec::H264).await;
        probe_virtual_codec(crate::capture_setting::VideoCodec::H265).await;
    }
    async fn probe_virtual_codec(codec:crate::capture_setting::VideoCodec) {
        use webrtc::{api::{APIBuilder,media_engine::MediaEngine,interceptor_registry::register_default_interceptors},
            peer_connection::{configuration::RTCConfiguration,peer_connection_state::RTCPeerConnectionState},
            rtp_transceiver::rtp_codec::RTPCodecType,interceptor::registry::Registry,
            media::Sample,rtp::packetizer::Payloader};
        use crate::{video_track::{VideoTrack,PaceConfig},capture_setting::VideoCodec,media_probe::{Request,Outcome}};
        let (rs,hs,router)=crate::test_network::virtual_network().await;
        let mut rm=MediaEngine::default();rm.register_default_codecs().unwrap();crate::video_track::register_hevc(&mut rm).unwrap();
        let rr=register_default_interceptors(Registry::new(),&mut rm).unwrap();
        let remote=APIBuilder::new().with_setting_engine(rs).with_media_engine(rm).with_interceptor_registry(rr).build()
            .new_peer_connection(RTCConfiguration::default()).await.unwrap();
        remote.add_transceiver_from_kind(RTPCodecType::Video,None).await.unwrap();
        let feedback=Feedback::new();
        let mut hm=MediaEngine::default();hm.register_default_codecs().unwrap();crate::video_track::register_hevc(&mut hm).unwrap();
        let mut reg=Registry::new();reg.add(Box::new(SenderBuilder(feedback.clone())));
        let hr=register_default_interceptors(reg,&mut hm).unwrap();
        let host=APIBuilder::new().with_setting_engine(hs).with_media_engine(hm).with_interceptor_registry(hr).build()
            .new_peer_connection(RTCConfiguration::default()).await.unwrap();
        let track=Arc::new(VideoTrack::new());track.enable_media_probe(feedback.clone());
        let sender=host.add_track(track.clone()).await.unwrap();
        let drain=tokio::spawn(async move{let mut b=[0;1500];while sender.read(&mut b).await.is_ok(){}});
        let (tx,mut rx)=tokio::sync::mpsc::unbounded_channel();
        remote.on_track(Box::new(move|track,_,_| {let tx=tx.clone();Box::pin(async move{
            tokio::spawn(async move{while let Ok((p,_))=track.read_rtp().await {if tx.send(p).is_err(){break;}}});
        })}));
        let offer=remote.create_offer(None).await.unwrap();
        let mut g=remote.gathering_complete_promise().await;remote.set_local_description(offer).await.unwrap();g.recv().await;
        host.set_remote_description(remote.local_description().await.unwrap()).await.unwrap();
        let answer=host.create_answer(None).await.unwrap();
        let mut g=host.gathering_complete_promise().await;host.set_local_description(answer).await.unwrap();g.recv().await;
        remote.set_remote_description(host.local_description().await.unwrap()).await.unwrap();
        tokio::time::timeout(Duration::from_secs(15),async {
            while host.connection_state()!=RTCPeerConnectionState::Connected || !track.supports(codec) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.unwrap();
        // Synthetic FU payloads: transport framing test, not encoded image data.
        let mut data=if codec==VideoCodec::H264 {vec![0,0,0,1,0x65]}else{vec![0,0,0,1,0x26,0x01]};
        data.extend(std::iter::repeat_n(0x55,22000));
        let sample=Sample{data:data.into(),..Default::default()};
        let expected=if codec==VideoCodec::H264 {
            webrtc::rtp::codecs::h264::H264Payloader::default().payload(1160,&sample.data).unwrap().len()
        }else{crate::hevc::payload_bytes(1160,&sample.data).unwrap().len()};
        let t=Instant::now();
        assert!(feedback.request_probe(Request{id:7,base_kbps:2000,target_kbps:2100,deadline:t+Duration::from_secs(3)}));
        track.write_sample_paced(codec,&sample,t,&[],Some(PaceConfig{cap_kbps:2000,fps:30,enabled:true,span_ms:20})).await.unwrap();
        let mut prev=None;
        for _ in 0..expected {
            let p=tokio::time::timeout(Duration::from_secs(3),rx.recv()).await.unwrap().unwrap();
            assert!(!p.header.padding && !p.payload.is_empty());
            if let Some(last)=prev {assert_eq!(p.header.sequence_number,last);}
            prev=Some(p.header.sequence_number.wrapping_add(1));
        }
        assert!(tokio::time::timeout(Duration::from_millis(100),rx.recv()).await.is_err());
        let result=tokio::time::timeout(Duration::from_secs(4),async{
            loop {
                if let Some(r)=feedback.take_probe_result(Instant::now()){break r;}
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.unwrap();
        eprintln!("Actual {codec:?} media probe result: {result:?}, media_packets={expected}");
        assert!(result.sent>=4 && result.sent==result.received);
        // Real scheduling/virtual network jitter may legitimately produce a
        // lower capacity measurement. The safety invariant is that no such
        // measurement can authorize an increase (success tested deterministically
        // against exact packet arrival times in media_probe unit tests).
        match result.outcome {
            Outcome::Success(estimate)=>assert!(u64::from(estimate)*100>=u64::from(result.request.target_kbps)*105),
            Outcome::Failed=>assert!(result.send_kbps==0 || result.receive_kbps==0 ||
                result.receive_kbps>2*result.send_kbps ||
                u64::from(result.send_kbps.min(result.receive_kbps))*100<u64::from(result.request.target_kbps)*105),
            Outcome::Unavailable=>assert!(result.send_kbps<result.request.target_kbps),
        }
        assert_eq!(result.request.id,7);
        host.close().await.unwrap();remote.close().await.unwrap();drain.abort();router.lock().await.stop().await.unwrap();
    }

    // Actual SRTP/TWCC negotiation and received per-packet feedback on virtual
    // peers; never touches an external interface, account, or desktop.
    #[tokio::test]
    async fn virtual_peer_sends_and_receives_transport_feedback() {
        use webrtc::{api::{APIBuilder,media_engine::MediaEngine,interceptor_registry::register_default_interceptors},
            peer_connection::{configuration::RTCConfiguration,peer_connection_state::RTCPeerConnectionState},
            rtp_transceiver::rtp_codec::{RTCRtpCodecCapability,RTPCodecType},
            track::track_local::{track_local_static_rtp::TrackLocalStaticRTP,TrackLocalWriter},
            rtp::header::Header,interceptor::registry::Registry};
        let (rs,hs,router)=crate::test_network::virtual_network().await;
        let mut rm=MediaEngine::default();rm.register_default_codecs().unwrap();
        let rr=register_default_interceptors(Registry::new(),&mut rm).unwrap();
        let remote=APIBuilder::new().with_setting_engine(rs).with_media_engine(rm).with_interceptor_registry(rr).build()
            .new_peer_connection(RTCConfiguration::default()).await.unwrap();
        remote.add_transceiver_from_kind(RTPCodecType::Video,None).await.unwrap();
        let feedback=Feedback::new();
        let mut samples=feedback.subscribe();
        let mut hm=MediaEngine::default();hm.register_default_codecs().unwrap();
        let mut reg=Registry::new();reg.add(Box::new(SenderBuilder(feedback.clone())));
        let hr=register_default_interceptors(reg,&mut hm).unwrap();
        let host=APIBuilder::new().with_setting_engine(hs).with_media_engine(hm).with_interceptor_registry(hr).build()
            .new_peer_connection(RTCConfiguration::default()).await.unwrap();
        let track=Arc::new(TrackLocalStaticRTP::new(RTCRtpCodecCapability{mime_type:"video/H264".into(),clock_rate:90_000,..Default::default()},"video".into(),"test".into()));
        let sender=host.add_track(track.clone()).await.unwrap();
        let drain=tokio::spawn(async move {let mut b=[0;1500];while sender.read(&mut b).await.is_ok() {}});
        let (tx,mut rx)=tokio::sync::mpsc::unbounded_channel();
        remote.on_track(Box::new(move|track,_,_|{let tx=tx.clone();Box::pin(async move{
            tokio::spawn(async move{while let Ok((p,_))=track.read_rtp().await {if tx.send(p).is_err(){break;}}});
        })}));
        let offer=remote.create_offer(None).await.unwrap();
        let mut gathering=remote.gathering_complete_promise().await;
        remote.set_local_description(offer).await.unwrap();gathering.recv().await;
        host.set_remote_description(remote.local_description().await.unwrap()).await.unwrap();
        let answer=host.create_answer(None).await.unwrap();
        let id:u8=answer.sdp.lines().find_map(|line|{
            let (id,uri)=line.strip_prefix("a=extmap:")?.split_once(' ')?;
            (uri==URI).then(||id.split('/').next().unwrap().parse().unwrap())
        }).expect("TWCC extension negotiated");
        let mut gathering=host.gathering_complete_promise().await;
        host.set_local_description(answer).await.unwrap();gathering.recv().await;
        remote.set_remote_description(host.local_description().await.unwrap()).await.unwrap();
        tokio::time::timeout(Duration::from_secs(15),async {
            while host.connection_state()!=RTCPeerConnectionState::Connected {tokio::time::sleep(Duration::from_millis(10)).await;}
        }).await.unwrap();
        for i in 0..80u16 {
            let mut data=vec![0x55;900];data[0]=0x65;
            let p=Packet{header:Header{version:2,sequence_number:i,timestamp:u32::from(i)*900,marker:true,..Default::default()},payload:data.into()};
            assert!(track.write_rtp(&p).await.unwrap()>0);
            tokio::time::sleep(Duration::from_millis(8)).await;
        }
        let mut previous=None;
        let mut media=None;
        for _ in 0..80 {
            let p=tokio::time::timeout(Duration::from_secs(3),rx.recv()).await.unwrap().unwrap();
            media.get_or_insert((p.header.ssrc,p.header.sequence_number));
            let ext=p.header.get_extension(id).expect("transport sequence on wire");
            assert_eq!(ext.len(),2);
            let seq=u16::from_be_bytes([ext[0],ext[1]]);
            if let Some(last)=previous{assert_eq!(seq,last+1);}
            previous=Some(seq);
        }
        let s=tokio::time::timeout(Duration::from_secs(5),async {
            loop {if let Some(v)=*samples.borrow_and_update(){break v;}samples.changed().await.unwrap();}
        }).await.expect("received actual TWCC feedback");
        eprintln!("TWCC virtual peer: matched={} sent_kbps={} acked_kbps={} queue_ms={:.1} missing={:.1}%",s.matched,s.sent_kbps,s.acked_kbps,s.queue_ms,s.missing_percent);
        assert!(s.matched>=12 && s.sent_kbps>0 && s.acked_kbps>0);
        // Real encrypted RTCP NACK burst through the actual responder:
        // verify the new guard admits repairs and prevents a repair storm.
        use webrtc::rtcp::transport_feedbacks::transport_layer_nack::{TransportLayerNack,NackPair};
        let (ssrc,base)=media.unwrap();
        feedback.arm_repair_budget(800,Instant::now());
        let pairs=(0..5).map(|i|NackPair{packet_id:base.wrapping_add(i*17),
            lost_packets:if i==4 {0x07ff}else{0xffff}}).collect();
        remote.write_rtcp(&[Box::new(TransportLayerNack{sender_ssrc:12345,media_ssrc:ssrc,nacks:pairs})]).await.unwrap();
        let counts=tokio::time::timeout(Duration::from_secs(3),async {
            loop {
                let (admitted,limited)=feedback.repair_counts();
                if admitted>0 && limited>0 {break (admitted,limited);}
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await.expect("real RTCP NACK repairs were bounded");
        eprintln!("TWCC virtual NACK burst: admitted={} limited={}",counts.0,counts.1);
        host.close().await.unwrap();remote.close().await.unwrap();drain.abort();
        router.lock().await.stop().await.unwrap();
    }
}
