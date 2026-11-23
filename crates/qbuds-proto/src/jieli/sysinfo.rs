//! System info (`GET_SYS_INFO` `0x07` / `SET_SYS_INFO` `0x08`): currently just the equalizer.
//!
//! Request: `function u8, mask u32 BE` (get) or `function u8, attrs…` (set). Each
//! attribute is `[len = 1 + n, type, data(n)]`. The EQ lives in the "public" function `0xFF`.

pub const FUNCTION_PUBLIC: u8 = 0xFF;
pub const ATTR_EQ: u8 = 4;
/// Number of EQ bands (31 Hz … 16 kHz).
pub const EQ_BANDS: usize = 10;
/// Band centre frequencies in Hz.
pub const EQ_FREQUENCIES: [u32; EQ_BANDS] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
/// EQ mode that holds user-defined gains.
pub const EQ_MODE_CUSTOM: u8 = 0xFF;
/// Gain value sent for every band when selecting a preset.
const PRESET_FILL: u8 = 0x7F;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EqState {
    pub mode: u8,
    /// Gains in dB as the device reports them (for presets, the preset's curve).
    pub gains: [i8; EQ_BANDS],
}

/// `GET_SYS_INFO` payload reading the EQ.
pub fn get_eq_request() -> [u8; 5] {
    let mask = 1u32 << ATTR_EQ;
    let m = mask.to_be_bytes();
    [FUNCTION_PUBLIC, m[0], m[1], m[2], m[3]]
}

/// `SET_SYS_INFO` payload selecting a built-in preset.
pub fn set_eq_preset_request(mode: u8) -> Vec<u8> {
    eq_payload(mode, [PRESET_FILL; EQ_BANDS])
}

/// `SET_SYS_INFO` payload storing and selecting a custom curve.
pub fn set_eq_custom_request(gains: [i8; EQ_BANDS]) -> Vec<u8> {
    eq_payload(EQ_MODE_CUSTOM, gains.map(|g| g as u8))
}

fn eq_payload(mode: u8, bands: [u8; EQ_BANDS]) -> Vec<u8> {
    let mut out = vec![FUNCTION_PUBLIC, (EQ_BANDS + 2) as u8, ATTR_EQ, mode];
    out.extend_from_slice(&bands);
    out
}

/// Extract the EQ from a `GET_SYS_INFO` response payload.
pub fn parse_eq(payload: &[u8]) -> Option<EqState> {
    let (_function, mut rest) = payload.split_first()?;
    while let Some((&len, tail)) = rest.split_first() {
        let len = len as usize;
        if len == 0 || tail.len() < len {
            return None;
        }
        let (attr, next) = tail.split_at(len);
        if attr[0] == ATTR_EQ && attr.len() > 1 {
            let mode = attr[1];
            let mut gains = [0i8; EQ_BANDS];
            for (g, &b) in gains.iter_mut().zip(attr.get(2..).unwrap_or(&[])) {
                *g = b as i8;
            }
            return Some(EqState { mode, gains });
        }
        rest = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
    }

    #[test]
    fn request_matches_capture() {
        assert_eq!(get_eq_request().to_vec(), hex("ff 00 00 00 10"));
    }

    #[test]
    fn parses_real_t13_eq() {
        // Payload of a real response: preset 1.
        let eq = parse_eq(&hex("ff 0c 04 01 f8 f9 fe 02 fd 00 02 00 00 00")).unwrap();
        assert_eq!(eq, EqState { mode: 1, gains: [-8, -7, -2, 2, -3, 0, 2, 0, 0, 0] });
    }

    #[test]
    fn builds_set_payloads() {
        assert_eq!(set_eq_preset_request(3), hex("ff 0c 04 03 7f 7f 7f 7f 7f 7f 7f 7f 7f 7f"));
        assert_eq!(
            set_eq_custom_request([-2, 0, 0, 0, 0, 0, 0, 0, 0, 5]),
            hex("ff 0c 04 ff fe 00 00 00 00 00 00 00 00 05")
        );
    }

    #[test]
    fn missing_eq_is_none() {
        assert_eq!(parse_eq(&hex("ff 02 05 01")), None);
        assert_eq!(parse_eq(&[]), None);
    }
}
