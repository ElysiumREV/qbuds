//! Model-independent settings. Drivers translate these to and from wire codes.

pub use qbuds_proto::battery::Level;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoiseMode {
    Anc,
    Off,
    Transparency,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TapAction {
    Single,
    Double,
    Triple,
    LongPress,
}

/// One configurable gesture: which bud, which action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GestureSlot {
    pub side: Side,
    pub action: TapAction,
}

impl GestureSlot {
    pub const fn new(side: Side, action: TapAction) -> Self {
        GestureSlot { side, action }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GestureFunction {
    None,
    PlayPause,
    Previous,
    Next,
    VoiceAssistant,
    VolumeUp,
    VolumeDown,
    GameMode,
    NoiseControl,
    /// A function id this version does not know yet.
    Unknown(u8),
}

/// One built-in EQ preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EqPreset {
    /// Wire id.
    pub id: u8,
    /// Our own descriptive name. QCY's official names are server-side.
    pub label: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqSetting {
    Preset(u8),
    /// Gains in dB for each band, low to high.
    Custom([i8; 10]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EqState {
    pub setting: EqSetting,
    /// The curve currently applied (for presets, the device's built-in curve).
    pub gains: [i8; 10],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Toggle {
    GameMode,
    Sleep,
    InEarDetection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Battery {
    pub left: Option<Level>,
    pub right: Option<Level>,
    pub case: Option<Level>,
}

/// Snapshot of everything a driver could read. `None` = not reported or not supported.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceState {
    pub name: Option<String>,
    pub battery: Battery,
    pub noise_mode: Option<NoiseMode>,
    pub eq: Option<EqState>,
    pub game_mode: Option<bool>,
    pub sleep: Option<bool>,
    pub in_ear_detection: Option<bool>,
    pub volume_balance: Option<u8>,
    pub gestures: Vec<(GestureSlot, GestureFunction)>,
}

impl DeviceState {
    pub fn toggle(&self, t: Toggle) -> Option<bool> {
        match t {
            Toggle::GameMode => self.game_mode,
            Toggle::Sleep => self.sleep,
            Toggle::InEarDetection => self.in_ear_detection,
        }
    }

    pub fn gesture(&self, slot: GestureSlot) -> Option<GestureFunction> {
        self.gestures.iter().find(|(s, _)| *s == slot).map(|(_, f)| *f)
    }
}

/// Something happened on the device without us asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceEvent {
    /// Settings or bud placement changed. Call `refresh`.
    Changed,
    Disconnected,
}
