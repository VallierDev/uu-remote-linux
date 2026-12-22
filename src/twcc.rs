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
}
impl Window {
    fn add(&mut self,p:Sent,status:Received,reference:i64) {
        self.start.get_or_insert(p.us);self.end=p.us;
        self.matched+=1;
        if p.video {self.sent+=u64::from(p.bytes);self.video_packets+=1;}
        match status {
            Received::Missing=>self.missing+=1,
            Received::NoDelta=>if p.video {self.acked+=u64::from(p.bytes);},
            Received::At(offset)=>{
                if p.video {self.acked+=u64::from(p.bytes);}
                let arrival=reference+offset;
                self.arrival_min=Some(self.arrival_min.map_or(arrival,|v|v.min(arrival)));
                self.arrival_max=Some(self.arrival_max.map_or(arrival,|v|v.max(arrival)));
                self.transit.push(arrival-p.us);
            }
        }
    }
    fn span(&self)->i64 {self.start.map_or(0,|v|self.end-v)}
}

struct Inner {
    epoch:Instant,next:u64,sent:VecDeque<Sent>,last_covered:Option<u64>,last_ref:Option<i64>,
    window:Window,baseline:VecDeque<(Instant,i64)>,previous:Option<(Instant,i64)>,
}
impl Inner {
    fn new(now:Instant)->Self {
        Self{epoch:now,next:0,sent:VecDeque::new(),last_covered:None,last_ref:None,
            window:Window::default(),baseline:VecDeque::new(),previous:None}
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
            self.window=Window::default();self.previous=None;self.baseline.clear();
        }
        let reference=self.unwrap_ref(report.reference_time);
        self.last_ref=Some(reference);
        for (i,status) in decoded.into_iter().enumerate() {
            let seq=base+i as u64;
            if self.last_covered.is_some_and(|v|seq<=v) {continue;}
            if let Some(p)=self.sent.get((seq-first) as usize).copied().filter(|p|p.seq==seq && p.valid) {
                self.window.add(p,status,reference*64_000);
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
        Some(Sample{at:now,queue_ms:(p20-min).max(0) as f64/1000.,growth_ms:growth as f64/1000.,
            sent_kbps:rate(w.sent,span),acked_kbps:rate(w.acked,arrival_span),
            missing_percent:w.missing as f32*100./w.matched as f32,matched:w.matched})
    }
}

pub(crate) struct Feedback {
    state:Mutex<Inner>,
    samples:tokio::sync::watch::Sender<Option<Sample>>,
}
impl Feedback {
    pub fn new()->Arc<Self> {Arc::new(Self{state:Mutex::new(Inner::new(Instant::now())),samples:tokio::sync::watch::channel(None).0})}
    pub fn subscribe(&self)->tokio::sync::watch::Receiver<Option<Sample>> {self.samples.subscribe()}
    fn record(&self,bytes:u32,video:bool)->u64 {self.state.lock().unwrap_or_else(|e|e.into_inner()).record(Instant::now(),bytes,video)}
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
        let mut packet=p.clone();
        let bytes=(packet.marshal_size()+4).min(u32::MAX as usize) as u32;
        let seq=self.feedback.record(bytes,self.video);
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
    fn wrap_and_duplicate_feedback_does_not_fake_growth() {
        let t=Instant::now();let mut h=Inner::new(t);h.next=65520;
        let receiver=(REF_WRAP-2)*64_000;
        for i in 0..30 {h.record(t+Duration::from_millis(i*10),1000,true);}
        let r=run_report(65520,30,receiver,10_000);
        let first=h.observe(&r,t+Duration::from_millis(350)).unwrap();
        assert_eq!(first.queue_ms,0.);assert_eq!(first.matched,30);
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
    fn missing_feedback_range_resets_baseline_not_counts_as_loss() {
        let t=Instant::now();let mut h=Inner::new(t);
        for i in 0..90 {h.record(t+Duration::from_millis(i*10),1000,true);}
        let a=h.observe(&run_report(0,30,0,10_000),t+Duration::from_millis(350)).unwrap();
        assert_eq!(a.queue_ms,0.);
        let b=h.observe(&run_report(60,30,700_000,10_000),t+Duration::from_millis(950)).unwrap();
        assert_eq!(b.queue_ms,0.);assert_eq!(b.growth_ms,0.);assert_eq!(b.missing_percent,0.);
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
        for _ in 0..80 {
            let p=tokio::time::timeout(Duration::from_secs(3),rx.recv()).await.unwrap().unwrap();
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
        host.close().await.unwrap();remote.close().await.unwrap();drain.abort();
        router.lock().await.stop().await.unwrap();
    }
}
