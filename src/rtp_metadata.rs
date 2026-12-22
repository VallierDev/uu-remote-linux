//! UU capture-source metadata used by the official streaming core.
//! URI and big-endian uint16 layout are verified in the official ARM64 library.
//! Source index 0 is this implementation's sole primary capture source.
use webrtc::rtp::extension::HeaderExtension;
use webrtc::util::{Marshal, MarshalSize};

pub const CAPTURE_INDEX_URI: &str =
    "http://www.webrtc.org/experiments/rtp-hdrext/video-capture-index";
pub const NEW_FRAME_URI: &str =
    "http://www.webrtc.org/experiments/rtp-hdrext/video-frame-is-new-frame";
pub const PLAYOUT_DELAY_URI: &str =
    "http://www.webrtc.org/experiments/rtp-hdrext/playout-delay";

// WebRTC playout-delay: 12-bit min/max, each in 10ms units.
// https://webrtc.googlesource.com/src/+/main/docs/native-code/rtp-hdrext/playout-delay/README.md
#[derive(Debug)]
pub(crate) struct PlayoutDelay { pub min_ms: u16, pub max_ms: u16 }
impl MarshalSize for PlayoutDelay { fn marshal_size(&self) -> usize { 3 } }
impl Marshal for PlayoutDelay {
    fn marshal_to(&self, buffer: &mut [u8]) -> webrtc::util::Result<usize> {
        if self.min_ms>self.max_ms || self.max_ms>40_950 || self.min_ms%10!=0 || self.max_ms%10!=0 {
            return Err(webrtc::util::Error::Other("Invalid playout delay".into()));
        }
        let target=buffer.get_mut(..3).ok_or_else(||webrtc::util::Error::Other("Playout delay buffer too short".into()))?;
        let min=self.min_ms/10;
        let max=self.max_ms/10;
        target[0]=(min>>4) as u8;
        target[1]=((min<<4)|(max>>8)) as u8;
        target[2]=max as u8;
        Ok(3)
    }
}
pub(crate) fn playout_delay(max_ms:u16)->HeaderExtension {
    HeaderExtension::Custom {uri:PLAYOUT_DELAY_URI.into(),extension:Box::new(PlayoutDelay{min_ms:0,max_ms})}
}

pub(crate) fn register_playout_delay(media:&mut webrtc::api::media_engine::MediaEngine)->webrtc::error::Result<()> {
    media.register_header_extension(
        webrtc::rtp_transceiver::rtp_codec::RTCRtpHeaderExtensionCapability{uri:PLAYOUT_DELAY_URI.into()},
        webrtc::rtp_transceiver::rtp_codec::RTPCodecType::Video,None)
}


pub struct NewFrame(pub bool);
impl MarshalSize for NewFrame { fn marshal_size(&self) -> usize { 1 } }
impl Marshal for NewFrame {
    fn marshal_to(&self, buffer: &mut [u8]) -> webrtc::util::Result<usize> {
        let byte = buffer.first_mut().ok_or_else(|| webrtc::util::Error::Other("New frame buffer too short".into()))?;
        *byte = u8::from(self.0);
        Ok(1)
    }
}
pub fn new_frame() -> HeaderExtension {
    is_new_frame(true)
}
pub fn is_new_frame(is_new: bool) -> HeaderExtension {
    HeaderExtension::Custom { uri: NEW_FRAME_URI.into(), extension: Box::new(NewFrame(is_new)) }
}

#[derive(Debug)]
pub struct CaptureIndex(pub u16);

impl MarshalSize for CaptureIndex {
    fn marshal_size(&self) -> usize { 2 }
}

impl Marshal for CaptureIndex {
    fn marshal_to(&self, buffer: &mut [u8]) -> webrtc::util::Result<usize> {
        let target = buffer.get_mut(..2)
            .ok_or_else(|| webrtc::util::Error::Other("Capture index buffer too short".into()))?;
        target.copy_from_slice(&self.0.to_be_bytes());
        Ok(2)
    }
}

pub fn capture_index(index: u16) -> HeaderExtension {
    HeaderExtension::Custom {
        uri: CAPTURE_INDEX_URI.into(), extension: Box::new(CaptureIndex(index)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encodes_network_order_without_truncation() {
        let mut bytes = [0u8; 2];
        assert_eq!(CaptureIndex(0x1234).marshal_to(&mut bytes).unwrap(), 2);
        assert_eq!(bytes, [0x12, 0x34]);
        assert!(CaptureIndex(1).marshal_to(&mut [0u8; 1]).is_err());
    }
    #[test]
    fn playout_delay_has_two_packed_12bit_fields() {
        let mut bytes=[0;3];
        assert_eq!(PlayoutDelay{min_ms:0,max_ms:30}.marshal_to(&mut bytes).unwrap(),3);
        assert_eq!(bytes,[0,0,3]);
        PlayoutDelay{min_ms:0,max_ms:40_950}.marshal_to(&mut bytes).unwrap();
        assert_eq!(bytes,[0,0x0f,0xff]);
        PlayoutDelay{min_ms:0x123*10,max_ms:0x456*10}.marshal_to(&mut bytes).unwrap();
        assert_eq!(bytes,[0x12,0x34,0x56]);
        assert!(PlayoutDelay{min_ms:40,max_ms:30}.marshal_to(&mut bytes).is_err());
        assert!(PlayoutDelay{min_ms:0,max_ms:31}.marshal_to(&mut bytes).is_err());
        assert!(PlayoutDelay{min_ms:0,max_ms:41_000}.marshal_to(&mut bytes).is_err());
    }
    #[test]
    fn new_frame_is_one_byte_boolean() {
        let mut bytes = [0];
        NewFrame(true).marshal_to(&mut bytes).unwrap();
        assert_eq!(bytes, [1]);
        NewFrame(false).marshal_to(&mut bytes).unwrap();
        assert_eq!(bytes, [0]);
    }
}
