//! QCY's BLE advertisement.
//!
//! The control address advertises a 24-byte manufacturer-data value (the bytes after the
//! 16-bit company id). It identifies the model and carries live battery levels, so the app
//! can show batteries before it connects.

use crate::battery::Level;

/// Minimum value length that holds the vendor id, batteries and the classic address.
const MIN_LEN: usize = 17;

/// Decoded QCY advertisement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Advert {
    /// Model id. Drivers are chosen by this value.
    pub vendor_id: u16,
    pub color_index: u8,
    pub left: Level,
    pub right: Level,
    pub case: Level,
    /// Classic (audio) address of this bud, most significant byte first.
    pub classic_addr: [u8; 6],
    /// Classic address of the other bud, when advertised.
    pub other_addr: Option<[u8; 6]>,
}

impl Advert {
    pub fn parse(v: &[u8]) -> Option<Self> {
        if v.len() < MIN_LEN {
            return None;
        }
        // The address bytes are shuffled on air. This order is the one QCY's app uses.
        let addr = |b: &[u8], o: usize| [b[o + 4], b[o + 3], b[o + 5], b[o + 8], b[o + 7], b[o + 6]];
        let other = (v.len() >= 24).then(|| addr(v, 15)).filter(|a| a != &[0; 6]);
        Some(Advert {
            vendor_id: u16::from_be_bytes([v[0], v[1]]),
            color_index: (v[3] & 0x0E) >> 1,
            left: Level::from_byte(v[5]),
            right: Level::from_byte(v[6]),
            case: Level::from_byte(v[7]),
            classic_addr: addr(v, 8),
            other_addr: other,
        })
    }

    pub fn classic_addr_string(&self) -> String {
        format_addr(&self.classic_addr)
    }
}

pub fn format_addr(a: &[u8; 6]) -> String {
    a.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
    }

    /// A real T13 ANC advertisement with its address replaced by 84:AC:60:11:22:33.
    const T13: &str = "47 72 ce 02 6e 64 64 00 33 22 11 ac 84 60 33 22 11 00 00 00 00 00 00 00";

    #[test]
    fn parses_t13_advert() {
        let a = Advert::parse(&hex(T13)).unwrap();
        assert_eq!(a.vendor_id, 0x4772);
        assert_eq!(a.color_index, 1);
        assert_eq!(a.left, Level { percent: 100, charging: false });
        assert_eq!(a.right, Level { percent: 100, charging: false });
        assert_eq!(a.case, Level { percent: 0, charging: false });
        assert_eq!(a.classic_addr_string(), "84:AC:60:11:22:33");
        assert_eq!(a.other_addr, None);
    }

    #[test]
    fn charging_bit() {
        let mut v = hex(T13);
        v[5] = 0x80 | 42;
        assert_eq!(Advert::parse(&v).unwrap().left, Level { percent: 42, charging: true });
    }

    #[test]
    fn too_short() {
        assert_eq!(Advert::parse(&[0x47, 0x72, 0, 0]), None);
    }
}
