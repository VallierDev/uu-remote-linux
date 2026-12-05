//! Bounded RFC 6184 / RFC 7798 non-interleaved receivers (no DONL). No media contents in logs.
use std::{collections::VecDeque, sync::{Arc, Mutex}};
use std::time::{Duration,Instant};
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub enum Codec { #[default] H264, H265 }
impl Codec {
    pub fn from_mime(mime:&str)->Option<Self> {
        if mime.eq_ignore_ascii_case("video/H264"){Some(Self::H264)}
        else if mime.eq_ignore_ascii_case("video/H265"){Some(Self::H265)}else{None}
    }
    pub fn demuxer(self)->&'static str {match self {Self::H264=>"h264",Self::H265=>"hevc"}}
}
pub struct AccessUnit {pub codec:Codec,pub data:Vec<u8>,pub reset_before:bool}
const MAX_AU: usize = 8 * 1024 * 1024;
// The default WebRTC NACK generator runs every 100 ms. A 32-packet/40-ms window
// discarded the initial Mac IDR (including SPS/PPS) before its retransmission.
// Contiguous packets are still delivered immediately; only a gap waits.
const REORDER_WAIT: Duration = Duration::from_millis(250);
const MAX_PENDING_PACKETS: usize = 1024;
const MAX_PENDING_BYTES: usize = 8 * 1024 * 1024;
#[derive(Clone)]
pub struct Packet { pub seq: u16, pub timestamp: u32, pub marker: bool, pub payload: Vec<u8> }
#[derive(Default)]
pub struct Output { pub units: Vec<AccessUnit>, pub pli: bool }
struct PendingPacket { packet:Packet, arrived:Instant }
pub struct Receiver {
    codec: Codec,
    next: Option<u16>, pending: Vec<PendingPacket>, pending_bytes:usize, timestamp: Option<u32>,
    au: Vec<u8>, fragment: Option<u16>, damaged: bool, reset_pending:bool, gap_since:Option<Instant>, last_packet:Instant,
}
impl Default for Receiver {
    fn default() -> Self { Self { codec: Codec::H264, next: None, pending: Vec::new(), pending_bytes:0, timestamp: None, au: Vec::new(), fragment: None, damaged: false, reset_pending:false, gap_since:None,last_packet:Instant::now() } }
}
impl Receiver {
    pub fn new(codec:Codec)->Self {Self{codec,..Self::default()}}
    pub fn codec(&self)->Codec {self.codec}
    /// Keep the discontinuity in FIFO order, including when this call emits no picture.
    pub fn reset_before_next_unit(&mut self){self.reset_pending=true;}
    fn discontinuity(&mut self,out:&mut Output){self.reset_before_next_unit();out.pli=true;}
    pub fn push(&mut self, p: Packet) -> Output {self.push_at(p,Instant::now())}
    fn push_at(&mut self,p:Packet,now:Instant)->Output {
        if p.payload.len()>65536 {self.reset_before_next_unit();return Output{units:Vec::new(),pli:true}}
        let next = *self.next.get_or_insert(p.seq);
        if p.seq.wrapping_sub(next) >= 32768 || self.pending.iter().any(|q| q.packet.seq == p.seq) { return Output::default() }
        self.last_packet=now;
        self.pending_bytes+=p.payload.len();self.pending.push(PendingPacket{packet:p,arrived:now});
        let mut out = Output::default();
        self.drain(&mut out);
        while self.pending.len() >= MAX_PENDING_PACKETS || self.pending_bytes >= MAX_PENDING_BYTES {
            super::desktop::diagnose_receiver_drop("reorder_capacity",&self.au,self.pending.len(),self.gap_since.map_or(0,|s|s.elapsed().as_millis()));self.skip_gap(&mut out);
        }
        self.refresh_gap();
        out
    }
    // A timer bounds latency even if the missing packet is the last packet sent.
    pub fn expire(&mut self) -> Output {
        self.expire_at(Instant::now())
    }
    fn expire_at(&mut self,now:Instant)->Output {
        let mut out=Output::default();
        while self.gap_since.is_some_and(|since|now.saturating_duration_since(since)>=REORDER_WAIT) {
            super::desktop::diagnose_receiver_drop("packet_gap_250ms",&self.au,self.pending.len(),self.gap_since.map_or(0,|s|now.duration_since(s).as_millis()));
            self.skip_gap(&mut out);self.refresh_gap();
        }
        if !self.au.is_empty() && now.duration_since(self.last_packet)>=REORDER_WAIT {
            super::desktop::diagnose_receiver_drop("incomplete_au_idle_250ms",&self.au,self.pending.len(),now.duration_since(self.last_packet).as_millis());
            self.au.clear();self.fragment=None;self.damaged=true;self.discontinuity(&mut out);
        }
        out
    }
    fn refresh_gap(&mut self){self.gap_since=self.pending.iter().map(|p|p.arrived).min();}
    fn skip_gap(&mut self, out: &mut Output) {
        let next = self.next.unwrap();
        self.next = self.pending.iter().min_by_key(|p| p.packet.seq.wrapping_sub(next)).map(|p| p.packet.seq);
        self.au.clear(); self.fragment = None; self.damaged = true; self.discontinuity(out);
        self.drain(out);
    }
    fn drain(&mut self, out: &mut Output) {
        while let Some(i) = self.pending.iter().position(|p| Some(p.packet.seq) == self.next) {
            let p = self.pending.remove(i).packet;self.pending_bytes-=p.payload.len(); self.next = Some(p.seq.wrapping_add(1));
            if self.timestamp != Some(p.timestamp) {
                // A timestamp transition without marker is an incomplete AU.
                if !self.au.is_empty() || self.fragment.is_some() { super::desktop::diagnose_receiver_drop("timestamp_without_marker",&self.au,self.pending.len(),0);self.discontinuity(out); }
                self.au.clear(); self.fragment = None; self.damaged = false; self.timestamp = Some(p.timestamp);
            }
            if !self.damaged && self.nal(&p.payload).is_err() { super::desktop::diagnose_receiver_drop("invalid_nal_or_fragment",&self.au,self.pending.len(),0);self.damaged = true; self.au.clear(); self.fragment = None; self.discontinuity(out); }
            if p.marker {
                if self.fragment.is_some() { super::desktop::diagnose_receiver_drop("marker_before_fragment_end",&self.au,self.pending.len(),0);self.discontinuity(out);self.damaged = true; }
                if !self.damaged && !self.au.is_empty() { out.units.push(AccessUnit{codec:self.codec,data:std::mem::take(&mut self.au),reset_before:std::mem::take(&mut self.reset_pending)}); }
                self.au.clear(); self.fragment = None;
            }
        }
    }
    fn append(&mut self, bytes: &[u8]) -> Result<(), ()> {
        if self.au.len() + bytes.len() > MAX_AU { return Err(()) }
        self.au.extend_from_slice(bytes); Ok(())
    }
    fn nal(&mut self, p: &[u8]) -> Result<(), ()> {
        if self.codec==Codec::H265 {return self.hevc(p)}
        let h = *p.first().ok_or(())?;
        if h & 0x80 != 0 { return Err(()) }
        match h & 31 {
            1..=23 if self.fragment.is_none() => { self.append(&[0,0,0,1])?; self.append(p) }
            24 if self.fragment.is_none() => {
                let mut rest = &p[1..]; if rest.is_empty() { return Err(()) }
                while !rest.is_empty() {
                    if rest.len() < 2 { return Err(()) }
                    let n = u16::from_be_bytes([rest[0], rest[1]]) as usize; rest = &rest[2..];
                    if n == 0 || rest.len() < n || rest[0] & 0x80 != 0 || !(1..=23).contains(&(rest[0] & 31)) { return Err(()) }
                    self.append(&[0,0,0,1])?; self.append(&rest[..n])?; rest = &rest[n..];
                } Ok(())
            }
            28 if p.len() > 2 => {
                let f = p[1]; let kind = f & 31; let start = f & 128 != 0; let end = f & 64 != 0;
                if f & 32 != 0 || kind == 0 || kind > 23 || (start && end) { return Err(()) }
                let header = (h & 0xe0) | kind;
                if start {
                    if self.fragment.is_some() { return Err(()) }
                    self.append(&[0,0,0,1,header])?; self.fragment = Some(u16::from(header));
                } else if self.fragment != Some(u16::from(header)) { return Err(()) }
                self.append(&p[2..])?;
                if end { self.fragment = None; } Ok(())
            }
            _ => Err(()),
        }
    }
    fn hevc_header(p:&[u8])->Result<u16,()> {
        if p.len()<2 || p[0]&0x80!=0 || p[1]&7==0 {return Err(())}
        Ok(u16::from_be_bytes([p[0],p[1]]))
    }
    fn hevc(&mut self,p:&[u8])->Result<(),()> {
        Self::hevc_header(p)?;
        match (p[0]>>1)&63 {
            0..=47 if self.fragment.is_none()=>{self.append(&[0,0,0,1])?;self.append(p)},
            48 if self.fragment.is_none()=>{
                let mut rest=&p[2..];if rest.is_empty(){return Err(())}
                while !rest.is_empty() {
                    if rest.len()<2 {return Err(())}
                    let n=u16::from_be_bytes([rest[0],rest[1]]) as usize;rest=&rest[2..];
                    if n<2 || rest.len()<n {return Err(())}
                    Self::hevc_header(&rest[..n])?;
                    if (rest[0]>>1)&63>=48 {return Err(())}
                    self.append(&[0,0,0,1])?;self.append(&rest[..n])?;rest=&rest[n..];
                }Ok(())
            },
            49 if p.len()>3=>{
                let f=p[2];let kind=f&63;let start=f&128!=0;let end=f&64!=0;
                if kind>=48 || (start&&end){return Err(())}
                // RFC 7798 4.4.3: preserve LayerId and TID, replacing only FU's NAL type.
                let header=[(p[0]&0x81)|(kind<<1),p[1]];let key=u16::from_be_bytes(header);
                if start {
                    if self.fragment.is_some(){return Err(())}
                    self.append(&[0,0,0,1])?;self.append(&header)?;self.fragment=Some(key);
                }else if self.fragment!=Some(key){return Err(())}
                self.append(&p[3..])?;if end{self.fragment=None;}Ok(())
            },
            _=>Err(()),
        }
    }
}
/// Drop the oldest item on overflow; never block the RTP reader on a decoder/UI.
pub struct Latest<T> { queue:Arc<Mutex<(VecDeque<T>,usize)>>, capacity:usize, byte_limit:usize, size:fn(&T)->usize }
impl<T> Clone for Latest<T> { fn clone(&self) -> Self { Self{queue:self.queue.clone(),capacity:self.capacity,byte_limit:self.byte_limit,size:self.size} } }
impl<T> Latest<T> {
    pub fn new(capacity:usize)->Self {Self::with_bytes(capacity,usize::MAX,|_|0)}
    pub fn with_bytes(capacity:usize,byte_limit:usize,size:fn(&T)->usize)->Self {
        assert!(capacity>0&&byte_limit>0);Self{queue:Arc::new(Mutex::new((VecDeque::new(),0))),capacity,byte_limit,size}
    }
    pub fn push(&self,value:T)->bool {
        let size=(self.size)(&value);if size>self.byte_limit{return true}
        let mut q=self.queue.lock().unwrap();let mut dropped=false;
        while q.0.len()>=self.capacity || q.1>self.byte_limit-size {
            if let Some(old)=q.0.pop_front(){q.1-=(self.size)(&old);dropped=true;}else{break}
        }
        q.1+=size;q.0.push_back(value);dropped
    }
    pub fn pop(&self)->Option<T> {let mut q=self.queue.lock().unwrap();let value=q.0.pop_front()?;q.1-=(self.size)(&value);Some(value)}
}
#[cfg(test)]
mod tests {
    use super::*;
    fn p(seq:u16, ts:u32, marker:bool, payload:&[u8])->Packet { Packet{seq,timestamp:ts,marker,payload:payload.into()} }
    #[test] fn single_stap_and_boundary() {
        let mut r=Receiver::default();
        assert!(r.push(p(1,1,false,&[0x67,1])).units.is_empty());
        assert_eq!(r.push(p(2,1,true,&[24,0,2,0x68,2,0,2,0x65,3])).units[0].data,vec![0,0,0,1,0x67,1,0,0,0,1,0x68,2,0,0,0,1,0x65,3]);
        r.push(p(3,2,false,&[0x61,1]));
        let o=r.push(p(4,3,true,&[0x65,4])); assert!(o.pli); assert_eq!(o.units.len(),1);
    }
    #[test] fn fu_reorder_wrap_duplicate_and_loss() {
        let mut r=Receiver::default(); r.push(p(65535,1,false,&[0x7c,0x85,1]));
        assert!(r.push(p(1,1,true,&[0x7c,0x45,3])).units.is_empty());
        let o=r.push(p(0,1,false,&[0x7c,5,2])); assert_eq!(o.units[0].data,vec![0,0,0,1,0x65,1,2,3]);
        assert!(r.push(p(0,1,false,&[0x61])).units.is_empty());
        r.push(p(2,2,false,&[0x7c,0x85,1]));r.push(p(4,2,true,&[0x7c,0x45,3]));
        let o=r.expire_at(Instant::now()+REORDER_WAIT);assert!(o.pli);assert!(o.units.is_empty());
        assert_eq!(r.push(p(5,3,true,&[0x65])).units.len(),1);
    }
    #[test] fn missing_tail_and_reorder_window_are_bounded() {
        let mut r=Receiver::default();r.push(p(0,1,false,&[0x7c,0x85,1]));
        assert!(!r.expire().pli);assert!(r.expire_at(Instant::now()+REORDER_WAIT).pli);
        let mut pli=false;for seq in 2..2+MAX_PENDING_PACKETS as u16{pli|=r.push(p(seq,seq as u32,true,&[0x65])).pli;}
        assert!(pli);assert!(r.pending.len()<MAX_PENDING_PACKETS);assert_eq!(r.pending_bytes,0);
    }
    #[test] fn delayed_retransmission_preserves_initial_parameter_sets_and_large_idr() {
        let mut r=Receiver::default();
        let prefix=[24,0,2,0x67,1,0,2,0x68,2];
        r.push(p(65532,1,false,&prefix));
        r.push(p(65533,1,false,&[0x7c,0x85,3]));
        // One missing middle fragment, then a burst longer than the old 32-packet cap.
        for offset in 3..=130u16 {
            let end=offset==130;
            let out=r.push(p(65532u16.wrapping_add(offset),1,end,&[0x7c,if end{0x45}else{5},4]));
            assert!(!out.pli);assert!(out.units.is_empty());
        }
        let since=r.gap_since.unwrap();
        assert!(!r.expire_at(since+Duration::from_millis(120)).pli);
        let out=r.push(p(65534,1,false,&[0x7c,5,5]));
        assert!(!out.pli);assert_eq!(out.units.len(),1);
        let mut expected=vec![0,0,0,1,0x67,1,0,0,0,1,0x68,2,0,0,0,1,0x65,3,5];
        expected.extend(std::iter::repeat_n(4,128));
        assert_eq!(out.units[0].data,expected);assert!(r.pending.is_empty());assert_eq!(r.pending_bytes,0);
    }
    #[test] fn reorder_byte_limit_bounds_large_packets() {
        let mut r=Receiver::default();r.push(p(0,1,true,&[0x65,1]));
        let data=vec![0x61;65536];let mut overflow=false;
        for seq in 2..=129 {overflow|=r.push(p(seq,seq as u32,true,&data)).pli;}
        assert!(overflow);assert!(r.pending_bytes<MAX_PENDING_BYTES);
        assert_eq!(r.pending_bytes,r.pending.iter().map(|p|p.packet.payload.len()).sum::<usize>());
    }
    #[test] fn multiple_expired_gaps_do_not_accumulate_playout_delay() {
        let now=Instant::now();let mut r=Receiver::default();
        r.push_at(p(0,0,true,&[0x65,0]),now);
        r.push_at(p(2,1,true,&[0x65,2]),now);
        r.push_at(p(4,2,true,&[0x65,4]),now);
        let out=r.expire_at(now+REORDER_WAIT);
        assert!(out.pli);assert_eq!(out.units.len(),2);
        assert!(r.pending.is_empty());assert_eq!(r.pending_bytes,0);assert!(r.gap_since.is_none());
    }
    #[test] fn each_expired_gap_resets_the_decoder_at_its_own_fifo_position() {
        use super::super::desktop::{Decoder,Desktop,Frame,FrameSink,KeyGate,pump};
        #[derive(Default)] struct Decode { seen:Vec<u8>, resets:usize }
        impl Decoder for Decode {
            fn set_codec(&mut self,_:Codec)->Result<(),String>{Ok(())}
            fn reset(&mut self){self.resets+=1;}
            fn decode(&mut self,data:&[u8])->Result<Vec<Frame>,String>{
                let id=*data.last().unwrap();self.seen.push(id);
                Ok(vec![Frame{width:1,height:1,rgb:vec![id;3],content:None}])
            }
        }
        struct Sink;impl FrameSink for Sink {fn present(&mut self,_:&Frame)->Result<(),String>{Ok(())}}
        for codec in [Codec::H264,Codec::H265] {
            let picture=|id:u16,key:bool|p(id,u32::from(id),true,&match codec {
                Codec::H264=>vec![if key{0x65}else{0x41},0x98,id as u8],
                Codec::H265=>vec![if key{0x26}else{0x02},1,id as u8],
            });
            let now=Instant::now();let mut receiver=Receiver::new(codec);let desktop=Desktop::default();
            let mut decoder=Decode::default();let mut gate=KeyGate::new();let mut sink=Sink;
            desktop.receive(receiver.push_at(picture(0,true),now));
            pump(&desktop,&mut decoder,&mut sink,&mut gate).unwrap();
            // The real receiver releases IDR 2 and P 4 in one expiry call, after losing 1 and 3.
            desktop.receive(receiver.push_at(picture(2,true),now));
            desktop.receive(receiver.push_at(picture(4,false),now));
            let output=receiver.expire_at(now+REORDER_WAIT);
            assert_eq!(output.units.len(),2);assert!(output.units.iter().all(|au|au.reset_before));
            desktop.receive(output);
            pump(&desktop,&mut decoder,&mut sink,&mut gate).unwrap();
            assert_eq!(decoder.seen,vec![0,2]);assert_eq!(decoder.resets,2);
            // A new output batch must retain the second gap's gate until an actual restart point.
            desktop.receive(receiver.push_at(picture(5,false),now+REORDER_WAIT));
            pump(&desktop,&mut decoder,&mut sink,&mut gate).unwrap();assert_eq!(decoder.seen,vec![0,2]);
            desktop.receive(receiver.push_at(picture(6,true),now+REORDER_WAIT));
            pump(&desktop,&mut decoder,&mut sink,&mut gate).unwrap();assert_eq!(decoder.seen,vec![0,2,6]);
        }
    }
    #[test] fn a_gap_without_output_marks_the_next_unit_not_already_queued_pictures() {
        let now=Instant::now();let mut receiver=Receiver::default();
        let first=receiver.push_at(p(0,0,true,&[0x65,0x98,0]),now);
        assert!(!first.units[0].reset_before);
        receiver.push_at(p(2,1,false,&[0x7c,0x85,2]),now);
        let lost=receiver.expire_at(now+REORDER_WAIT);
        assert!(lost.pli);assert!(lost.units.is_empty());
        let next=receiver.push_at(p(3,2,true,&[0x41,0x98,3]),now+REORDER_WAIT);
        assert_eq!(next.units.len(),1);assert!(next.units[0].reset_before);
        let after=receiver.push_at(p(4,3,true,&[0x65,0x98,4]),now+REORDER_WAIT);
        assert!(!after.units[0].reset_before);
    }
    #[test] fn a_new_gap_gets_its_own_arrival_deadline() {
        let now=Instant::now();let mut r=Receiver::default();
        r.push_at(p(0,0,true,&[0x65,0]),now);
        r.push_at(p(2,1,true,&[0x65,2]),now);
        r.push_at(p(4,2,true,&[0x65,4]),now+Duration::from_millis(200));
        let first=r.expire_at(now+REORDER_WAIT);
        assert_eq!(first.units.len(),1);assert_eq!(r.pending.len(),1);
        let next=r.expire_at(now+Duration::from_millis(200)+REORDER_WAIT);
        assert_eq!(next.units.len(),1);assert!(r.pending.is_empty());
    }
    #[test] fn byte_bounded_queue_tracks_pop_and_overflow() {
        let q=Latest::with_bytes(4,6,Vec::<u8>::len);
        assert!(!q.push(vec![1;2]));assert!(!q.push(vec![2;3]));assert!(q.push(vec![3;4]));
        assert_eq!(q.pop(),Some(vec![3;4]));assert!(q.pop().is_none());
        assert!(!q.push(vec![4;6]));assert!(q.push(vec![5;7]));assert_eq!(q.pop(),Some(vec![4;6]));
    }
    #[test] fn malformed_and_bounded() {
        for bytes in [vec![],vec![24,0,4,0x65],vec![0x7c,0xc5,1],vec![0xff]] {
            assert!(Receiver::default().push(p(1,1,true,&bytes)).pli);
        }
        let q=Latest::new(2);assert!(!q.push(1));q.push(2);assert!(q.push(3));assert_eq!(q.pop(),Some(2));assert_eq!(q.pop(),Some(3));
    }
}

#[cfg(test)] mod hevc_tests {
    use super::*;
    fn packet(seq:u16,ts:u32,marker:bool,payload:Vec<u8>)->Packet {Packet{seq,timestamp:ts,marker,payload}}
    fn sample()->Vec<u8>{
        let mut au=vec![0,0,0,1,64,1,9,0,0,0,1,66,1,8,0,0,0,1,68,1,7,0,0,0,1,0x27,0x2b];
        au.extend((0..2501).map(|i|(i%251+1)as u8));au
    }
    #[test] fn host_payloader_round_trip_single_fu_and_reorder(){
        for mtu in [4,5,7,1190,9000] {
            let au=sample();let payloads=crate::hevc::payload(mtu,&au).unwrap();let n=payloads.len();
            let mut packets:Vec<_>=payloads.into_iter().enumerate().map(|(i,b)|packet(65534u16.wrapping_add(i as u16),10,i+1==n,b.to_vec())).collect();
            // Start at the first sequence, then reorder adjacent packets across wraparound.
            for i in (1..n.saturating_sub(1)).step_by(2){packets.swap(i,i+1);}
            let mut r=Receiver::new(Codec::H265);let mut units=Vec::new();
            for p in packets {let o=r.push(p);assert!(!o.pli);units.extend(o.units.into_iter().map(|unit|unit.data));}
            assert_eq!(units,vec![au]);
        }
    }
    #[test] fn aggregation_and_malformed_packets(){
        let ap=vec![96,1,0,3,64,1,9,0,3,38,1,7];
        let mut r=Receiver::new(Codec::H265);
        assert_eq!(r.push(packet(0,0,true,ap)).units.into_iter().map(|unit|unit.data).collect::<Vec<_>>(),vec![vec![0,0,0,1,64,1,9,0,0,0,1,38,1,7]]);
        for payload in [vec![],vec![64],vec![128,1],vec![64,0],vec![96,1],vec![96,1,0,4,38,1,7],
            vec![96,1,0,2,96,1],vec![98,1,0xc1,3],vec![98,1,0x41,3],vec![98,1,0xb0,3],vec![100,1,7]] {
            let o=Receiver::new(Codec::H265).push(packet(1,1,true,payload));assert!(o.pli);assert!(o.units.is_empty());
        }
    }
    #[test] fn loss_duplicates_incomplete_tail_and_header_mismatch(){
        let payloads=crate::hevc::payload(1190,&sample()).unwrap();
        let mut r=Receiver::new(Codec::H265);
        // Parameter sets followed by a fragmented IDR; lose its middle fragment.
        for (i,p) in payloads.iter().enumerate().take(4){r.push(packet(i as u16,1,false,p.to_vec()));}
        let tail=packet(5,1,true,payloads[5].to_vec());
        assert!(r.push(tail.clone()).units.is_empty());assert!(r.push(tail).units.is_empty());
        let o=r.expire_at(Instant::now()+REORDER_WAIT);assert!(o.pli);assert!(o.units.is_empty());
        assert_eq!(r.push(packet(6,2,true,vec![38,1,9])).units.len(),1);
        r.push(packet(7,3,false,vec![98,1,0x93,7]));
        assert!(r.expire_at(Instant::now()+REORDER_WAIT).pli);
        let mut r=Receiver::new(Codec::H265);r.push(packet(0,0,false,vec![98,1,0x93,7]));
        let o=r.push(packet(1,0,true,vec![98,2,0x53,8]));assert!(o.pli);assert!(o.units.is_empty());
    }
}
