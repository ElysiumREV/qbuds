//! RCSP packet framing.
//!
//! ```text
//! FE DC BA | flags | opcode | len (u16 BE) | body | EF
//! flags: bit7 = command (1) / response (0), bit6 = response wanted
//! command body:  sn, payload
//! response body: status, sn, payload
//! ```
//!
//! For opcode `0x01` (data) the body carries one more sub-opcode byte. It is kept at the
//! start of `payload` here, which keeps framing uniform.

use thiserror::Error;

const HEAD: [u8; 3] = [0xFE, 0xDC, 0xBA];
const TAIL: u8 = 0xEF;
/// Header (3) + flags + opcode + len (2) + tail.
const OVERHEAD: usize = 8;
/// Longest body accepted while decoding. Anything bigger is treated as garbage.
pub const MAX_BODY: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Packet {
    Command { opcode: u8, sn: u8, wants_response: bool, payload: Vec<u8> },
    Response { opcode: u8, sn: u8, status: u8, payload: Vec<u8> },
}

impl Packet {
    /// A host command that expects a response.
    pub fn command(opcode: u8, sn: u8, payload: impl Into<Vec<u8>>) -> Self {
        Packet::Command { opcode, sn, wants_response: true, payload: payload.into() }
    }

    /// Successful acknowledgement of a device-initiated command.
    pub fn ack(opcode: u8, sn: u8) -> Self {
        Packet::Response { opcode, sn, status: 0, payload: Vec::new() }
    }

    pub fn opcode(&self) -> u8 {
        match self {
            Packet::Command { opcode, .. } | Packet::Response { opcode, .. } => *opcode,
        }
    }

    pub fn sn(&self) -> u8 {
        match self {
            Packet::Command { sn, .. } | Packet::Response { sn, .. } => *sn,
        }
    }

    pub fn payload(&self) -> &[u8] {
        match self {
            Packet::Command { payload, .. } | Packet::Response { payload, .. } => payload,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut body = Vec::with_capacity(2 + self.payload().len());
        let flags = match self {
            Packet::Command { sn, wants_response, .. } => {
                body.push(*sn);
                0x80 | if *wants_response { 0x40 } else { 0 }
            }
            Packet::Response { status, sn, .. } => {
                body.extend_from_slice(&[*status, *sn]);
                0x00
            }
        };
        body.extend_from_slice(self.payload());
        let opcode = self.opcode();

        let mut out = Vec::with_capacity(OVERHEAD + body.len());
        out.extend_from_slice(&HEAD);
        out.push(flags);
        out.push(opcode);
        out.extend_from_slice(&(body.len() as u16).to_be_bytes());
        out.extend_from_slice(&body);
        out.push(TAIL);
        out
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DecodeError {
    #[error("packet body too short for its kind ({0} bytes)")]
    ShortBody(usize),
}

/// Incremental decoder: feed it notification chunks, take complete packets out.
///
/// It resynchronises on the next `FE DC BA` header after garbage, a bad tail or an
/// absurd length, so one corrupt chunk never wedges the stream.
#[derive(Debug, Default)]
pub struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: &[u8]) {
        self.buf.extend_from_slice(chunk);
    }

    /// Next complete packet, if any. `Some(Err(_))` means a well-framed packet with an
    /// invalid body. It has already been dropped, so keep calling.
    pub fn next_packet(&mut self) -> Option<Result<Packet, DecodeError>> {
        loop {
            let Some(start) = self.buf.windows(3).position(|w| w == HEAD) else {
                // No header: keep only bytes that might begin one in the next chunk.
                let cut = self.buf.len() - partial_head_suffix(&self.buf);
                self.buf.drain(..cut);
                return None;
            };
            self.buf.drain(..start);
            if self.buf.len() < OVERHEAD {
                return None;
            }
            let len = u16::from_be_bytes([self.buf[5], self.buf[6]]) as usize;
            if len > MAX_BODY {
                self.buf.drain(..1); // not a real header; rescan
                continue;
            }
            let total = OVERHEAD + len;
            if self.buf.len() < total {
                return None;
            }
            if self.buf[total - 1] != TAIL {
                self.buf.drain(..1);
                continue;
            }
            let frame: Vec<u8> = self.buf.drain(..total).collect();
            return Some(parse_frame(&frame));
        }
    }
}

impl Iterator for Decoder {
    type Item = Result<Packet, DecodeError>;
    fn next(&mut self) -> Option<Self::Item> {
        self.next_packet()
    }
}

/// Length of the longest suffix of `buf` that could be the start of a header.
fn partial_head_suffix(buf: &[u8]) -> usize {
    (1..=2.min(buf.len())).rev().find(|&n| buf.ends_with(&HEAD[..n])).unwrap_or(0)
}

fn parse_frame(frame: &[u8]) -> Result<Packet, DecodeError> {
    let flags = frame[3];
    let opcode = frame[4];
    let body = &frame[7..frame.len() - 1];
    if flags & 0x80 != 0 {
        let (&sn, payload) = body.split_first().ok_or(DecodeError::ShortBody(body.len()))?;
        Ok(Packet::Command { opcode, sn, wants_response: flags & 0x40 != 0, payload: payload.to_vec() })
    } else {
        if body.len() < 2 {
            return Err(DecodeError::ShortBody(body.len()));
        }
        Ok(Packet::Response { opcode, status: body[0], sn: body[1], payload: body[2..].to_vec() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
    }

    #[test]
    fn encodes_get_adv_info_like_the_device_expects() {
        // Captured from a working session with a T13 ANC.
        let p = Packet::command(0xC1, 1, [0xFF, 0xFF, 0xFF, 0xFF]);
        assert_eq!(p.encode(), hex("fe dc ba c0 c1 00 05 01 ff ff ff ff ef"));
    }

    #[test]
    fn encodes_ack() {
        assert_eq!(Packet::ack(0xC4, 0x0E).encode(), hex("fe dc ba 00 c4 00 02 00 0e ef"));
    }

    #[test]
    fn decodes_response() {
        let mut d = Decoder::new();
        d.push(&hex("fe dc ba 00 c0 00 03 00 01 00 ef"));
        assert_eq!(
            d.next_packet(),
            Some(Ok(Packet::Response { opcode: 0xC0, sn: 1, status: 0, payload: vec![0] }))
        );
        assert_eq!(d.next_packet(), None);
    }

    #[test]
    fn decodes_device_command() {
        let mut d = Decoder::new();
        d.push(&hex("fe dc ba c0 c4 00 02 0e 02 ef"));
        assert_eq!(
            d.next_packet(),
            Some(Ok(Packet::Command { opcode: 0xC4, sn: 0x0E, wants_response: true, payload: vec![2] }))
        );
    }

    #[test]
    fn roundtrip() {
        for p in [
            Packet::command(0x08, 7, vec![0xFF, 0x0C, 0x04, 0x01]),
            Packet::Response { opcode: 0x07, sn: 9, status: 0, payload: vec![1, 2, 3] },
            Packet::ack(0xC4, 200),
        ] {
            let mut d = Decoder::new();
            d.push(&p.encode());
            assert_eq!(d.next_packet(), Some(Ok(p)));
        }
    }

    #[test]
    fn reassembles_fragments_and_skips_garbage() {
        let a = Packet::command(0xC1, 1, [0, 0, 8, 0]).encode();
        let b = Packet::ack(0xC4, 3).encode();
        let mut stream = vec![0x00, 0x13, 0xFE, 0xDC]; // junk, including a fake partial header
        stream.extend_from_slice(&a);
        stream.extend_from_slice(&b);
        let mut d = Decoder::new();
        let mut got = Vec::new();
        for chunk in stream.chunks(3) {
            d.push(chunk);
            got.extend(d.by_ref().map(Result::unwrap));
        }
        assert_eq!(got, vec![Packet::command(0xC1, 1, [0, 0, 8, 0]), Packet::ack(0xC4, 3)]);
    }

    #[test]
    fn resyncs_after_bad_tail() {
        let mut bad = Packet::ack(0xC0, 1).encode();
        *bad.last_mut().unwrap() = 0x00;
        let good = Packet::ack(0xC0, 2).encode();
        let mut d = Decoder::new();
        d.push(&bad);
        d.push(&good);
        assert_eq!(d.next_packet(), Some(Ok(Packet::ack(0xC0, 2))));
    }

    #[test]
    fn garbage_does_not_accumulate() {
        let mut d = Decoder::new();
        d.push(&[0x11; 500]);
        d.push(&[0xFE, 0xDC]);
        assert_eq!(d.next_packet(), None);
        assert_eq!(d.buf, vec![0xFE, 0xDC]);
        d.push(&Packet::ack(0xC0, 5).encode()[2..]);
        assert_eq!(d.next_packet(), Some(Ok(Packet::ack(0xC0, 5))));
    }

    #[test]
    fn rejects_short_response_body() {
        let mut d = Decoder::new();
        d.push(&hex("fe dc ba 00 c0 00 01 00 ef"));
        assert_eq!(d.next_packet(), Some(Err(DecodeError::ShortBody(1))));
    }
}
