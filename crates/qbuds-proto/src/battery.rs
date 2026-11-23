/// One battery reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    /// 0–100. A bud resting in the case may report 0.
    pub percent: u8,
    pub charging: bool,
}

impl Level {
    /// Decode the common `bit7 = charging, bits0..6 = percent` byte.
    pub fn from_byte(b: u8) -> Self {
        Level { percent: b & 0x7F, charging: b & 0x80 != 0 }
    }
}
