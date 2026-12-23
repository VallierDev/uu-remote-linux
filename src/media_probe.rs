//! Bounded active bandwidth probes using existing complete video frames.
//! No wire-specific probe extension, padding or additional media bytes.
use std::time::{Duration,Instant};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) struct Request {
    pub id:u64,
    pub base_kbps:u32,
    pub target_kbps:u32,
    pub deadline:Instant,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Outcome { Success(u32), Failed, Unavailable }
#[derive(Clone,Copy,Debug)]
pub(crate) struct Result {
    pub request:Request,
    pub outcome:Outcome,
    pub sent:u32,
    pub received:u32,
    pub send_kbps:u32,
    pub receive_kbps:u32,
}
#[derive(Debug)]
pub(crate) struct Pacing { delays:Vec<Duration> }
impl Pacing {
    pub fn new(base_kbps:u32, packet_bytes:&[usize], span_ms:u32)->Option<Self> {
        if base_kbps<800 || packet_bytes.len()<4 || span_ms>40 {return None;}
        // Probe using natural media at no more than the existing 2x-cap
        // frame burst rate. Never add payload bytes or exceed 20ms span.
        let rate=u64::from(base_kbps)*2;
        let limit=u64::from(span_ms.min(20))*1000;
        let mut delays=Vec::with_capacity(12);
        let mut micros=0u64;
        for &bytes in packet_bytes.iter().take(12) {
            if micros>limit {break;}
            delays.push(Duration::from_micros(micros));
            micros+=((bytes as u64)*8000).div_ceil(rate);
        }
        (delays.len()>=4 && delays.last().is_some_and(|d|*d>=Duration::from_millis(2))).then_some(Self{delays})
    }
    pub fn count(&self)->usize {self.delays.len()}
    pub fn delay(&self,i:usize)->Duration {self.delays[i.min(self.delays.len()-1)]}
}
#[derive(Clone,Copy,Debug)]
struct Packet {transport:u64,send_us:i64,bytes:u32,received:Option<Option<i64>>}
struct Cluster {request:Request,first:u16,timestamp:u32,packets:Vec<Option<Packet>>,sealed:bool}
impl Cluster {
    fn result(&self,now:Instant)->Option<Result> {
        let sent=self.packets.iter().flatten().count() as u32;
        let received=self.packets.iter().flatten().filter(|p|p.received.is_some_and(|r|r.is_some())).count() as u32;
        let all_status=self.packets.iter().all(|p|p.is_some_and(|p|p.received.is_some()));
        if !(self.sealed && all_status) && now<self.request.deadline {return None;}
        let mut result=Result{request:self.request,outcome:Outcome::Failed,sent,received,send_kbps:0,receive_kbps:0};
        if sent==0 {result.outcome=Outcome::Unavailable;return Some(result);}
        // Incomplete/cancelled access unit or missing/untimed status cannot
        // establish safe extra bandwidth. Require complete timed feedback.
        if !self.sealed || received!=self.packets.len() as u32 || sent<4 {return Some(result);}
        let packets:Vec<_>=self.packets.iter().flatten().collect();
        let first=packets.iter().min_by_key(|p|p.send_us)?;
        let last=packets.iter().max_by_key(|p|p.send_us)?;
        let earliest=packets.iter().min_by_key(|p|p.received.flatten().unwrap())?;
        let latest=packets.iter().max_by_key(|p|p.received.flatten().unwrap())?;
        let send_span=last.send_us-first.send_us;
        let receive_span=latest.received.flatten()? - earliest.received.flatten()?;
        if !(2_000..=25_000).contains(&send_span) || !(1_000..=150_000).contains(&receive_span) {return Some(result);}
        let bytes:u64=packets.iter().map(|p|u64::from(p.bytes)).sum();
        let rate=|bytes:u64,us:i64| (bytes*8000/us as u64).min(u64::from(u32::MAX)) as u32;
        // One packet's transmission falls outside each observed interval.
        result.send_kbps=rate(bytes-u64::from(last.bytes),send_span);
        result.receive_kbps=rate(bytes-u64::from(earliest.bytes),receive_span);
        let estimate=result.send_kbps.min(result.receive_kbps);
        if result.send_kbps<self.request.target_kbps {result.outcome=Outcome::Unavailable;}
        else if u64::from(result.receive_kbps)<=2*u64::from(result.send_kbps) &&
            u64::from(estimate)*100>=u64::from(self.request.target_kbps)*105 {
            result.outcome=Outcome::Success(estimate);
        }
        Some(result)
    }
}
#[derive(Default)]
pub(crate) struct Tracker {queued:Option<Request>,active:Option<Cluster>}
impl Tracker {
    pub fn request(&mut self,r:Request)->bool {
        if self.queued.is_some() || self.active.is_some() {return false;}
        self.queued=Some(r);true
    }
    pub fn begin(&mut self,now:Instant,base_kbps:u32,sequence:u16,timestamp:u32,
        sizes:&[usize],span_ms:u32)->Option<Pacing> {
        let r=self.queued?;
        if now>=r.deadline || r.base_kbps!=base_kbps {return None;}
        let plan=Pacing::new(base_kbps,sizes,span_ms)?;
        self.queued=None;
        self.active=Some(Cluster{request:r,first:sequence,timestamp,packets:vec![None;plan.count()],sealed:false});
        Some(plan)
    }
    pub fn record(&mut self,seq:u16,timestamp:u32,transport:u64,send_us:i64,bytes:u32) {
        let Some(c)=self.active.as_mut() else {return;};
        if timestamp!=c.timestamp {return;}
        let index=usize::from(seq.wrapping_sub(c.first));
        if let Some(slot)=c.packets.get_mut(index) {
            // Retransmission uses a fresh transport sequence but must not
            // overwrite the original cluster member.
            if slot.is_none() {*slot=Some(Packet{transport,send_us,bytes,received:None});}
        }
    }
    pub fn status(&mut self,transport:u64,arrival:Option<i64>) {
        if let Some(p)=self.active.as_mut().and_then(|c|c.packets.iter_mut().flatten().find(|p|p.transport==transport)) {
            if p.received.is_none() {p.received=Some(arrival);}
        }
    }
    pub fn seal(&mut self) {if let Some(c)=self.active.as_mut(){c.sealed=true;}}
    pub fn take(&mut self,now:Instant)->Option<Result> {
        if let Some(r)=self.queued.filter(|r|now>=r.deadline) {
            self.queued=None;
            return Some(Result{request:r,outcome:Outcome::Unavailable,sent:0,received:0,send_kbps:0,receive_kbps:0});
        }
        let result=self.active.as_ref()?.result(now)?;
        self.active=None;
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(t:Instant)->Request {Request{id:1,base_kbps:2000,target_kbps:2200,deadline:t+Duration::from_secs(2)}}
    #[test]
    fn probe_spans_small_media_cluster_with_no_extra_packets() {
        let p=Pacing::new(2000,&[1188;30],20).unwrap();
        assert!((4..=12).contains(&p.count()));
        assert!(p.delay(p.count()-1)<=Duration::from_millis(20));
        assert!(Pacing::new(2000,&[100;3],20).is_none());
        assert!(Pacing::new(2000,&[1188;20],80).is_none());
    }
    #[test]
    fn measured_cluster_recovers_only_with_valid_timed_arrivals() {
        let t=Instant::now();
        for (receive_spacing,loss,expected) in [(2400,false,true),(7000,false,false),(2400,true,false),(100,false,false)] {
            let mut a=Tracker::default();
            assert!(a.request(request(t)));
            let p=a.begin(t,2000,65534,42,&[1200;20],20).unwrap();
            for i in 0..p.count() {
                a.record(65534u16.wrapping_add(i as u16),42,100+i as u64,p.delay(i).as_micros() as i64,1200);
                // A second arrival on another transport sequence is not the original.
                a.record(65534u16.wrapping_add(i as u16),42,1000+i as u64,99999,1200);
                a.status(100+i as u64,(!(loss&&i==2)).then_some(5000+i as i64*receive_spacing));
            }
            a.seal();
            let r=a.take(t+Duration::from_millis(100)).unwrap();
            assert_eq!(matches!(r.outcome,Outcome::Success(_)),expected,"{r:?}");
        }
        let mut a=Tracker::default();a.request(request(t));
        assert!(a.take(t).is_none());
        assert_eq!(a.take(t+Duration::from_secs(3)).unwrap().outcome,Outcome::Unavailable);
    }
}
