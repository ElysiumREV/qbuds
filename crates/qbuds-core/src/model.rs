//! Registry of known earbuds.
//!
//! **To add a QCY model whose chip family is already supported**, add a [`Model`] to
//! [`MODELS`] with its vendor id (from the BLE advertisement, e.g. `qbuds scan`) and the
//! features you verified on the hardware.

use crate::types::{EqPreset, GestureFunction, GestureSlot, NoiseMode, Side, TapAction, Toggle};

/// Protocol families. Each one has a driver in this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// Jieli chips speaking standard RCSP ADV/SysInfo commands (e.g. T13 ANC).
    JieliClassic,
    /// Jieli chips speaking QCY's custom TLV commands. Not implemented yet.
    JieliCustom,
}

#[derive(Debug)]
pub struct Model {
    pub name: &'static str,
    pub vendor_ids: &'static [u16],
    pub family: Family,
    /// `true` once someone checked every listed feature on real hardware.
    pub verified: bool,
    pub features: Features,
}

#[derive(Debug)]
pub struct Features {
    pub noise_modes: &'static [NoiseMode],
    pub eq_presets: &'static [EqPreset],
    pub custom_eq: bool,
    /// Gain range offered for the custom EQ, in dB.
    pub eq_range: (i8, i8),
    pub toggles: &'static [Toggle],
    /// Slots the user may change.
    pub gesture_slots: &'static [GestureSlot],
    /// Slots shown but fixed in firmware (e.g. T13 long press).
    pub fixed_gesture_slots: &'static [GestureSlot],
    pub gesture_functions: &'static [GestureFunction],
    /// Longest name the earbuds accept, in UTF-8 bytes; `None` if they cannot be renamed.
    pub rename_max_bytes: Option<usize>,
    /// Left/right volume balance (0..=100, 50 = centre).
    pub volume_balance: bool,
}

impl Features {
    pub fn has_toggle(&self, t: Toggle) -> bool {
        self.toggles.contains(&t)
    }
}

const fn slot(side: Side, action: TapAction) -> GestureSlot {
    GestureSlot::new(side, action)
}

const TAPS_1_2_3: &[GestureSlot] = &[
    slot(Side::Left, TapAction::Single),
    slot(Side::Right, TapAction::Single),
    slot(Side::Left, TapAction::Double),
    slot(Side::Right, TapAction::Double),
    slot(Side::Left, TapAction::Triple),
    slot(Side::Right, TapAction::Triple),
];

const LONG_PRESS: &[GestureSlot] =
    &[slot(Side::Left, TapAction::LongPress), slot(Side::Right, TapAction::LongPress)];

const JIELI_FUNCTIONS: &[GestureFunction] = &[
    GestureFunction::PlayPause,
    GestureFunction::Previous,
    GestureFunction::Next,
    GestureFunction::VoiceAssistant,
    GestureFunction::VolumeUp,
    GestureFunction::VolumeDown,
    GestureFunction::GameMode,
    GestureFunction::NoiseControl,
    GestureFunction::None,
];

const ALL_NOISE: &[NoiseMode] = &[NoiseMode::Anc, NoiseMode::Off, NoiseMode::Transparency];

pub static T13_ANC: Model = Model {
    name: "QCY T13 ANC",
    vendor_ids: &[0x4772],
    family: Family::JieliClassic,
    verified: true,
    features: Features {
        noise_modes: ALL_NOISE,
        eq_presets: &[
            EqPreset { id: 1, label: "Default" },
            EqPreset { id: 2, label: "Pop" },
            EqPreset { id: 3, label: "Bass" },
            EqPreset { id: 4, label: "Rock" },
            EqPreset { id: 5, label: "Soft" },
            EqPreset { id: 6, label: "Classical" },
        ],
        custom_eq: true,
        eq_range: (-12, 12),
        // In-ear detection is stored by the firmware, but the T13 has no wear sensor.
        toggles: &[Toggle::GameMode, Toggle::Sleep],
        gesture_slots: TAPS_1_2_3,
        fixed_gesture_slots: LONG_PRESS,
        gesture_functions: JIELI_FUNCTIONS,
        // The official app allows 32 bytes by default.
        rename_max_bytes: Some(32),
        volume_balance: true,
    },
};

/// Fallback for unknown Jieli models: everything the family can do, marked unverified.
pub static GENERIC_JIELI_CLASSIC: Model = Model {
    name: "QCY (Jieli, untested model)",
    vendor_ids: &[],
    family: Family::JieliClassic,
    verified: false,
    features: Features {
        noise_modes: ALL_NOISE,
        eq_presets: &[],
        custom_eq: true,
        eq_range: (-12, 12),
        toggles: &[Toggle::GameMode, Toggle::Sleep, Toggle::InEarDetection],
        gesture_slots: TAPS_1_2_3,
        fixed_gesture_slots: LONG_PRESS,
        gesture_functions: JIELI_FUNCTIONS,
        rename_max_bytes: Some(32),
        volume_balance: true,
    },
};

pub static MODELS: &[&Model] = &[&T13_ANC];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Identified {
    /// A model in [`MODELS`].
    Known(&'static Model),
    /// Not in the registry, but the chip family is recognisable.
    Generic(&'static Model),
    /// Recognised family without a driver yet.
    UnsupportedFamily(Family),
    Unknown,
}

impl Identified {
    pub fn model(&self) -> Option<&'static Model> {
        match self {
            Identified::Known(m) | Identified::Generic(m) => Some(m),
            _ => None,
        }
    }
}

/// Identify a device from the vendor id in its QCY advertisement.
pub fn identify(vendor_id: u16) -> Identified {
    if let Some(m) = MODELS.iter().find(|m| m.vendor_ids.contains(&vendor_id)) {
        return Identified::Known(m);
    }
    // Same rules the official app uses to pick its Jieli code paths.
    let jieli = vendor_id & 0x00F0 == 0x0070 || vendor_id == 0x0200;
    if !jieli {
        return Identified::Unknown;
    }
    if vendor_id & 0x80F0 == 0x8070 {
        Identified::UnsupportedFamily(Family::JieliCustom)
    } else {
        Identified::Generic(&GENERIC_JIELI_CLASSIC)
    }
}

/// Identify a device from its Bluetooth name (e.g. `QCY-T13 ANC`), when no advertisement is
/// available. Less reliable than [`identify`]: users can rename their earbuds.
pub fn identify_by_name(name: &str) -> Option<&'static Model> {
    let norm =
        |s: &str| s.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase();
    let name = norm(name);
    MODELS.iter().copied().find(|m| norm(m.name) == name)
}

impl PartialEq for Model {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
impl Eq for Model {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_t13() {
        assert_eq!(identify(0x4772), Identified::Known(&T13_ANC));
    }

    #[test]
    fn falls_back_by_family() {
        assert_eq!(identify(0x1171), Identified::Generic(&GENERIC_JIELI_CLASSIC));
        assert_eq!(identify(0x8071), Identified::UnsupportedFamily(Family::JieliCustom));
        assert_eq!(identify(0x1234), Identified::Unknown);
    }

    #[test]
    fn identifies_by_name() {
        assert_eq!(identify_by_name("QCY-T13 ANC"), Some(&T13_ANC));
        assert_eq!(identify_by_name("qcy t13 anc"), Some(&T13_ANC));
        assert_eq!(identify_by_name("QCY-T13"), None);
    }

    #[test]
    fn registry_is_consistent() {
        for m in MODELS {
            assert!(!m.vendor_ids.is_empty(), "{}", m.name);
            for s in m.features.gesture_slots {
                assert!(
                    !m.features.fixed_gesture_slots.contains(s),
                    "{} slot both editable and fixed",
                    m.name
                );
            }
        }
    }
}
