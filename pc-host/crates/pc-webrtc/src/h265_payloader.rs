use bytes::Bytes;
use webrtc::rtp::packetizer::Payloader;

const H265_NAL_HEADER_SIZE: usize = 2;
const H265_FU_TYPE: u8 = 49;

/// RFC 7798 compliant H.265 (HEVC) RTP Payloader.
/// Supports Single NAL Unit packets and Fragmentation Units (FU, type 49).
#[derive(Debug, Default, Clone)]
pub struct H265Payloader;

impl Payloader for H265Payloader {
    fn payload(
        &mut self,
        mtu: usize,
        payload: &Bytes,
    ) -> std::result::Result<Vec<Bytes>, webrtc::rtp::Error> {
        if payload.is_empty() || mtu <= H265_NAL_HEADER_SIZE + 1 {
            return Ok(Vec::new());
        }

        let mut packets = Vec::new();
        for nal in extract_annex_b_nals(payload) {
            if nal.len() < H265_NAL_HEADER_SIZE {
                continue;
            }
            if nal.len() <= mtu {
                packets.push(Bytes::copy_from_slice(nal));
                continue;
            }

            // Fragmentation Unit (FU) per RFC 7798 Section 4.4.3:
            // [PayloadHdr (2B, Type=49)] [FU header (1B: S|E|FuType)] [FU payload...]
            let b0 = nal[0];
            let b1 = nal[1];
            let orig_nal_type = (b0 >> 1) & 0x3F;
            let fu_hdr_b0 = (b0 & 0x81) | (H265_FU_TYPE << 1);
            let max_frag = mtu - (H265_NAL_HEADER_SIZE + 1);

            let body = &nal[H265_NAL_HEADER_SIZE..];
            let mut offset = 0usize;
            while offset < body.len() {
                let end = (offset + max_frag).min(body.len());
                let is_first = offset == 0;
                let is_last = end == body.len();

                let mut fu_header = orig_nal_type & 0x3F;
                if is_first {
                    fu_header |= 0x80; // S bit
                }
                if is_last {
                    fu_header |= 0x40; // E bit
                }

                let mut buf = Vec::with_capacity(3 + (end - offset));
                buf.push(fu_hdr_b0);
                buf.push(b1);
                buf.push(fu_header);
                buf.extend_from_slice(&body[offset..end]);
                packets.push(Bytes::from(buf));

                offset = end;
            }
        }
        Ok(packets)
    }

    fn clone_to(&self) -> Box<dyn Payloader + Send + Sync> {
        Box::new(self.clone())
    }
}

/// Splits an Annex-B byte stream (0x000001 / 0x00000001 start codes) into raw NAL slices.
pub fn extract_annex_b_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut nals = Vec::new();
    let mut i = 0usize;
    let mut nal_start: Option<usize> = None;

    while i < data.len() {
        let start_code_len = if i + 3 <= data.len() && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            Some(3)
        } else if i + 4 <= data.len()
            && data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0
            && data[i + 3] == 1
        {
            Some(4)
        } else {
            None
        };

        if let Some(sc_len) = start_code_len {
            if let Some(start) = nal_start {
                if i > start {
                    nals.push(&data[start..i]);
                }
            }
            i += sc_len;
            nal_start = Some(i);
        } else {
            i += 1;
        }
    }

    if let Some(start) = nal_start {
        if data.len() > start {
            nals.push(&data[start..]);
        }
    } else if !data.is_empty() {
        nals.push(data);
    }

    nals
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_and_fragmented_h265_nals() {
        // Construct VPS (type 32 -> b0 = 32<<1 = 0x40), SPS (type 33 -> 0x42), and large IDR_W_RADL (type 19 -> 0x26)
        let mut bitstream = Vec::new();
        bitstream.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x40, 0x01, 0xAA, 0xBB]);
        bitstream.extend_from_slice(&[0x00, 0x00, 0x01, 0x42, 0x01, 0xCC, 0xDD]);
        bitstream.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, 0x26, 0x01]);
        bitstream.extend(vec![0x77; 2500]);

        let mut payloader = H265Payloader;
        let rtp_payloads = payloader.payload(1000, &Bytes::from(bitstream)).unwrap();

        // Expect: 1 VPS + 1 SPS + 3 FU packets for 2500B IDR body (997 + 997 + 506)
        assert_eq!(rtp_payloads.len(), 5);
        assert_eq!(rtp_payloads[0].as_ref(), &[0x40, 0x01, 0xAA, 0xBB]);
        assert_eq!(rtp_payloads[1].as_ref(), &[0x42, 0x01, 0xCC, 0xDD]);

        // Check FU headers: type=49 ((0x62)), S=1 on first, S=0/E=0 on middle, E=1 on last
        assert_eq!((rtp_payloads[2][0] >> 1) & 0x3F, H265_FU_TYPE);
        assert_eq!(rtp_payloads[2][2], 0x80 | 19);
        assert_eq!(rtp_payloads[3][2], 19);
        assert_eq!(rtp_payloads[4][2], 0x40 | 19);

        // Reassemble IDR payload and verify exact byte length
        let mut reassembled = Vec::new();
        for p in &rtp_payloads[2..] {
            reassembled.extend_from_slice(&p[3..]);
        }
        assert_eq!(reassembled.len(), 2500);
        assert!(reassembled.iter().all(|&b| b == 0x77));
    }
}
