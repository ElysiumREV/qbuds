//! "ADV" settings: the TWS settings block read with `GET_ADV_INFO` (`0xC1`) and
//! written with `SET_ADV_INFO` (`0xC0`).
//!
//! Both directions use LTV entries: `[len = 1 + n, type, data(n)]`.

/// ADV setting types. In `GET_ADV_INFO`, bit *n* of the mask selects type *n*.
pub mod kind {
    pub const BATTERY: u8 = 0;
    pub const NAME: u8 = 1;
    pub const GESTURES: u8 = 2;
    pub const LED: u8 = 3;
    pub const MIC_CHANNEL: u8 = 4;
    pub const WORK_MODE: u8 = 5;
    pub const IDS: u8 = 6;
    pub const IN_EAR: u8 = 8;
    pub const LANGUAGE: u8 = 9;
    pub const SLEEP: u8 = 10;
    pub const NOISE_MODE: u8 = 11;
    pub const VOLUME_BALANCE: u8 = 12;
}

/// Mask that selects every ADV setting.
pub const ALL: u32 = 0xFFFF_FFFF;

/// `GET_ADV_INFO` payload selecting the given setting types.
pub fn get_request(kinds: &[u8]) -> [u8; 4] {
    kinds.iter().fold(0u32, |m, &k| m | (1 << k)).to_be_bytes()
}

/// `GET_ADV_INFO` payload for every setting.
pub fn get_all_request() -> [u8; 4] {
    ALL.to_be_bytes()
}

/// `SET_ADV_INFO` payload writing one setting.
pub fn set_request(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + data.len());
    out.push(data.len() as u8 + 1);
    out.push(kind);
    out.extend_from_slice(data);
    out
}

/// Iterate the raw `(type, data)` entries of a `GET_ADV_INFO` response payload.
/// Stops at the first malformed entry.
pub fn entries(payload: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut rest = payload;
    std::iter::from_fn(move || {
        let (&len, tail) = rest.split_first()?;
        let len = len as usize;
        if len == 0 || tail.len() < len {
            rest = &[];
            return None;
        }
        let (entry, next) = tail.split_at(len);
        rest = next;
        Some((entry[0], &entry[1..]))
    })
}

pub use crate::battery::Level;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Battery {
    pub left: Option<Level>,
    pub right: Option<Level>,
    pub case: Option<Level>,
}

/// One gesture slot as stored by the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GestureEntry {
    /// `1` = left, `2` = right.
    pub key: u8,
    /// `1` single, `2` double, `3` triple, `5` long press. `4` and `0x81..` are hidden slots.
    pub action: u8,
    /// Function id. Its meaning depends on the model, see `qbuds-core`.
    pub function: u8,
}

/// Noise-control state (type 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoiseState {
    /// Mode byte exactly as reported. On the T13, ANC reads `0x41`.
    pub raw_mode: u8,
    /// `(min, max, current)` gain when the device reports one.
    pub gain: Option<(u16, u16, u16)>,
}

impl NoiseState {
    /// Mode with the status flag (`0x40`) stripped: `1` ANC, `2` off, `3` transparency.
    pub fn mode(&self) -> u8 {
        self.raw_mode & !0x40
    }

    fn parse(d: &[u8]) -> Option<Self> {
        let (&raw_mode, rest) = d.split_first()?;
        let len = rest.first().copied().unwrap_or(0) as usize;
        let g = rest.get(1..1 + len).filter(|g| g.len() >= 6);
        let gain = g.map(|g| {
            let u = |i: usize| u16::from_be_bytes([g[i], g[i + 1]]);
            (u(0), u(2), u(4))
        });
        Some(NoiseState { raw_mode, gain })
    }
}

/// `SET_ADV_INFO` payload that switches the noise mode.
///
/// The gain fields must be zero: with gains filled in, the T13 acknowledges the write
/// but does not switch (verified on hardware).
pub fn set_noise_mode_request(mode: u8) -> Vec<u8> {
    set_request(kind::NOISE_MODE, &[mode & !0x40, 0, 0, 0, 0, 0, 0, 0])
}

/// `SET_ADV_INFO` payload that changes one gesture slot.
pub fn set_gesture_request(entry: GestureEntry) -> Vec<u8> {
    set_request(kind::GESTURES, &[entry.key, entry.action, entry.function])
}

/// Decoded `GET_ADV_INFO` response. Fields the device did not include stay `None`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AdvInfo {
    pub battery: Option<Battery>,
    pub name: Option<String>,
    pub gestures: Option<Vec<GestureEntry>>,
    pub work_mode: Option<u8>,
    pub in_ear: Option<u8>,
    pub language: Option<String>,
    pub sleep: Option<u8>,
    pub noise: Option<NoiseState>,
    pub volume_balance: Option<u8>,
    /// Entries this crate does not decode yet, as `(type, data)`.
    pub other: Vec<(u8, Vec<u8>)>,
}

impl AdvInfo {
    pub fn parse(payload: &[u8]) -> Self {
        let mut info = AdvInfo::default();
        for (kind, d) in entries(payload) {
            let first = d.first().copied();
            match kind {
                kind::BATTERY => {
                    // 0 means "no reading": the case with no bud in it, or a bud sitting in the
                    // case. A battery that was really empty could not report anything.
                    let lvl = |i: usize| d.get(i).copied().filter(|&b| b != 0).map(Level::from_byte);
                    info.battery = Some(Battery { left: lvl(0), right: lvl(1), case: lvl(2) });
                }
                kind::NAME => info.name = Some(String::from_utf8_lossy(d).into_owned()),
                kind::GESTURES => {
                    info.gestures = Some(
                        d.chunks_exact(3)
                            .map(|c| GestureEntry { key: c[0], action: c[1], function: c[2] })
                            .collect(),
                    )
                }
                kind::WORK_MODE => info.work_mode = first,
                kind::IN_EAR => info.in_ear = first,
                kind::LANGUAGE => info.language = Some(String::from_utf8_lossy(d).into_owned()),
                kind::SLEEP => info.sleep = first,
                kind::NOISE_MODE => info.noise = NoiseState::parse(d),
                kind::VOLUME_BALANCE => info.volume_balance = first,
                _ => info.other.push((kind, d.to_vec())),
            }
        }
        info
    }

    /// Overlay the fields present in `newer` onto `self`.
    pub fn merge(&mut self, newer: AdvInfo) {
        macro_rules! take {
            ($($f:ident),*) => { $( if newer.$f.is_some() { self.$f = newer.$f; } )* };
        }
        take!(battery, name, gestures, work_mode, in_ear, language, sleep, noise, volume_balance);
        if !newer.other.is_empty() {
            self.other = newer.other;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
    }

    /// Payload of a real `GET_ADV_INFO(0xFFFFFFFF)` response from a T13 ANC.
    const T13_ALL: &str = "04 00 64 64 00 0c 01 51 43 59 2d 54 31 33 20 41 4e 43 02 05 01 09 0b 41 06 00 \
        00 40 00 40 00 02 0c 32 02 0a 02 3d 02 01 01 00 02 01 00 01 02 01 02 02 01 01 03 04 02 03 03 \
        01 04 00 02 04 00 01 05 07 02 05 0a 01 81 80 02 81 80 01 82 80 02 82 80 01 83 80 02 83 80 01 \
        84 80 02 84 80 01 85 80 02 85 80 02 08 00 05 09 4a 4c 30 30";

    #[test]
    fn parses_real_t13_response() {
        let info = AdvInfo::parse(&hex(T13_ALL));
        let full = Level { percent: 100, charging: false };
        assert_eq!(info.battery, Some(Battery { left: Some(full), right: Some(full), case: None }));
        assert_eq!(info.name.as_deref(), Some("QCY-T13 ANC"));
        assert_eq!(info.work_mode, Some(1));
        assert_eq!(info.sleep, Some(2));
        assert_eq!(info.in_ear, Some(0));
        assert_eq!(info.volume_balance, Some(50));
        assert_eq!(info.language.as_deref(), Some("JL00"));
        let noise = info.noise.unwrap();
        assert_eq!((noise.raw_mode, noise.mode()), (0x41, 1));
        assert_eq!(noise.gain, Some((0, 0x4000, 0x4000)));
        let g = info.gestures.unwrap();
        assert_eq!(g.len(), 20);
        assert_eq!(g[2], GestureEntry { key: 1, action: 2, function: 1 }); // L double = play/pause
        assert_eq!(g[9], GestureEntry { key: 2, action: 5, function: 10 }); // R long = ANC
        assert!(info.other.is_empty());
    }

    #[test]
    fn parses_noise_without_gain() {
        let info = AdvInfo::parse(&hex("03 0b 02 00"));
        assert_eq!(info.noise, Some(NoiseState { raw_mode: 2, gain: None }));
    }

    #[test]
    fn builds_requests_like_verified_on_hardware() {
        assert_eq!(get_request(&[kind::NOISE_MODE]), [0, 0, 0x08, 0]);
        assert_eq!(get_request(&[kind::BATTERY, kind::WORK_MODE, kind::NOISE_MODE]), [0, 0, 0x08, 0x21]);
        assert_eq!(set_noise_mode_request(0x41), hex("09 0b 01 00 00 00 00 00 00 00"));
        assert_eq!(set_request(kind::WORK_MODE, &[2]), hex("02 05 02"));
        assert_eq!(
            set_gesture_request(GestureEntry { key: 1, action: 1, function: 0x7F }),
            hex("04 02 01 01 7f")
        );
    }

    #[test]
    fn truncated_payload_stops_cleanly() {
        let info = AdvInfo::parse(&hex("04 00 64 64 00 0c 01 51 43"));
        assert!(info.battery.is_some());
        assert_eq!(info.name, None);
    }

    #[test]
    fn merge_keeps_old_fields() {
        let mut base = AdvInfo::parse(&hex(T13_ALL));
        base.merge(AdvInfo::parse(&hex("03 0b 03 00")));
        assert_eq!(base.noise.unwrap().mode(), 3);
        assert_eq!(base.name.as_deref(), Some("QCY-T13 ANC"));
    }
}
