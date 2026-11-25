//! Driver for Jieli chips speaking standard RCSP ADV/SysInfo commands (QCY T13 ANC…).

use std::time::Duration;

use qbuds_proto::jieli::adv::{self, AdvInfo, GestureEntry, kind};
use qbuds_proto::jieli::opcode;
use qbuds_proto::jieli::rcsp::Packet;
use qbuds_proto::jieli::sysinfo;
use tokio::sync::broadcast;

use super::session::{Session, SessionEvent};
use crate::driver::Driver;
use crate::model::Model;
use crate::transport::{BoxFuture, Link};
use crate::types::*;
use crate::{Error, Result};

/// Read attempts before giving up. The first command after connecting is sometimes lost.
const READ_ATTEMPTS: usize = 3;
/// Pause before reading back a write whose reply was lost.
const VERIFY_DELAY: Duration = Duration::from_millis(300);
/// A T13 ANC with one bud in the case accepts a noise-mode change, then reverts it within ~250 ms.
const NOISE_SETTLE: Duration = Duration::from_millis(800);
/// The app writes `127` for "no action". Factory firmware stores `0`.
const FN_NONE_WRITE: u8 = 127;

pub struct JieliClassic {
    model: &'static Model,
    session: Session,
    events: broadcast::Sender<DeviceEvent>,
}

impl JieliClassic {
    pub async fn connect(model: &'static Model, link: Link) -> Result<Self> {
        let session = Session::start(link);
        let (events, _) = broadcast::channel(16);
        tokio::spawn(forward_events(session.subscribe(), events.clone()));
        let driver = JieliClassic { model, session, events };
        // Warm-up read. It also proves this really is an RCSP device.
        driver.read_adv(&[kind::BATTERY]).await?;
        Ok(driver)
    }

    async fn read(&self, op: u8, payload: &[u8]) -> Result<Packet> {
        let mut last = Error::Timeout { opcode: op };
        for attempt in 1..=READ_ATTEMPTS {
            match self.session.request(op, payload.to_vec()).await {
                Err(e @ Error::Timeout { .. }) => {
                    tracing::debug!(op, attempt, "read timed out, retrying");
                    last = e;
                }
                other => return other,
            }
        }
        Err(last)
    }

    async fn read_adv(&self, kinds: &[u8]) -> Result<AdvInfo> {
        let mask = if kinds.is_empty() { adv::get_all_request() } else { adv::get_request(kinds) };
        Ok(AdvInfo::parse(self.read(opcode::GET_ADV_INFO, &mask).await?.payload()))
    }

    async fn read_eq(&self) -> Result<Option<sysinfo::EqState>> {
        let p = self.read(opcode::GET_SYS_INFO, &sysinfo::get_eq_request()).await?;
        Ok(sysinfo::parse_eq(p.payload()))
    }

    /// Send a write. If the reply is lost, read back with `check` to decide whether it applied.
    async fn write<F, Fut>(&self, op: u8, payload: Vec<u8>, check: F) -> Result<()>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = Result<bool>>,
    {
        for _ in 0..2 {
            match self.session.request(op, payload.clone()).await {
                Ok(reply) => {
                    // SET_ADV_INFO replies with one result byte: 0 = accepted.
                    return match reply.payload().first() {
                        Some(0) | None => Ok(()),
                        Some(&status) => Err(Error::Status { opcode: op, status }),
                    };
                }
                Err(Error::Timeout { .. }) => {
                    tokio::time::sleep(VERIFY_DELAY).await;
                    if check().await? {
                        tracing::debug!(op, "reply lost, but read-back confirms the write");
                        return Ok(());
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Err(Error::NotApplied)
    }

    async fn write_adv(&self, kind: u8, payload: Vec<u8>, check: impl Fn(&AdvInfo) -> bool) -> Result<()> {
        self.write(opcode::SET_ADV_INFO, payload, || async { Ok(check(&self.read_adv(&[kind]).await?)) })
            .await
    }

    fn state_from(&self, info: &AdvInfo, eq: Option<sysinfo::EqState>) -> DeviceState {
        let b = info.battery.unwrap_or_default();
        DeviceState {
            name: info.name.clone(),
            battery: Battery { left: b.left, right: b.right, case: b.case },
            noise_mode: info.noise.and_then(|n| noise_from_wire(n.mode())),
            eq: eq.map(eq_from_wire),
            game_mode: info.work_mode.map(|m| m == 2),
            sleep: info.sleep.and_then(bool_from_wire),
            in_ear_detection: info.in_ear.and_then(bool_from_wire),
            volume_balance: info.volume_balance,
            gestures: info
                .gestures
                .iter()
                .flatten()
                .filter_map(|g| Some((slot_from_wire(g.key, g.action)?, function_from_wire(g.function))))
                .collect(),
        }
    }

    fn require<T: PartialEq>(&self, list: &[T], v: &T, what: &'static str) -> Result<()> {
        if list.contains(v) { Ok(()) } else { Err(Error::Unsupported(what)) }
    }
}

impl Driver for JieliClassic {
    fn model(&self) -> &'static Model {
        self.model
    }

    fn subscribe(&self) -> broadcast::Receiver<DeviceEvent> {
        self.events.subscribe()
    }

    fn refresh(&self) -> BoxFuture<'_, Result<DeviceState>> {
        Box::pin(async move {
            let info = self.read_adv(&[]).await?;
            let eq = self.read_eq().await?;
            Ok(self.state_from(&info, eq))
        })
    }

    fn refresh_live(&self) -> BoxFuture<'_, Result<DeviceState>> {
        Box::pin(async move {
            let info = self.read_adv(&[kind::BATTERY, kind::NOISE_MODE, kind::WORK_MODE]).await?;
            Ok(self.state_from(&info, None))
        })
    }

    fn set_noise_mode(&self, mode: NoiseMode) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.require(self.model.features.noise_modes, &mode, "this noise mode")?;
            let applied = |i: &AdvInfo| i.noise.and_then(|n| noise_from_wire(n.mode())) == Some(mode);
            self.write_adv(kind::NOISE_MODE, adv::set_noise_mode_request(noise_to_wire(mode)), applied)
                .await?;
            tokio::time::sleep(NOISE_SETTLE).await;
            if applied(&self.read_adv(&[kind::NOISE_MODE]).await?) {
                Ok(())
            } else {
                Err(Error::Reverted("noise control needs both earbuds out of the case"))
            }
        })
    }

    fn set_eq(&self, eq: EqSetting) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let f = &self.model.features;
            let payload = match eq {
                EqSetting::Preset(id) => {
                    if !f.eq_presets.is_empty() && !f.eq_presets.iter().any(|p| p.id == id) {
                        return Err(Error::InvalidValue(format!("unknown EQ preset {id}")));
                    }
                    sysinfo::set_eq_preset_request(id)
                }
                EqSetting::Custom(gains) => {
                    if !f.custom_eq {
                        return Err(Error::Unsupported("custom EQ"));
                    }
                    let (lo, hi) = f.eq_range;
                    if let Some(g) = gains.iter().find(|g| !(lo..=hi).contains(*g)) {
                        return Err(Error::InvalidValue(format!("gain {g} dB outside {lo}..={hi}")));
                    }
                    sysinfo::set_eq_custom_request(gains)
                }
            };
            self.write(opcode::SET_SYS_INFO, payload, || async {
                Ok(self.read_eq().await?.map(eq_from_wire).is_some_and(|s| s.setting == eq))
            })
            .await
        })
    }

    fn set_toggle(&self, toggle: Toggle, on: bool) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.require(self.model.features.toggles, &toggle, "this toggle")?;
            let (k, value) = match toggle {
                Toggle::GameMode => (kind::WORK_MODE, if on { 2 } else { 1 }),
                Toggle::Sleep => (kind::SLEEP, bool_to_wire(on)),
                Toggle::InEarDetection => (kind::IN_EAR, bool_to_wire(on)),
            };
            self.write_adv(k, adv::set_request(k, &[value]), |i| {
                self.state_from(i, None).toggle(toggle) == Some(on)
            })
            .await
        })
    }

    fn set_name(&self, name: &str) -> BoxFuture<'_, Result<()>> {
        let name = name.trim().to_owned();
        Box::pin(async move {
            let max = self.model.features.rename_max_bytes.ok_or(Error::Unsupported("renaming"))?;
            if name.is_empty() || name.len() > max {
                return Err(Error::InvalidValue(format!("the name must be 1 to {max} bytes")));
            }
            self.write_adv(kind::NAME, adv::set_request(kind::NAME, name.as_bytes()), |i| {
                i.name.as_deref() == Some(name.as_str())
            })
            .await
        })
    }

    fn set_volume_balance(&self, balance: u8) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            if !self.model.features.volume_balance {
                return Err(Error::Unsupported("volume balance"));
            }
            if balance > 100 {
                return Err(Error::InvalidValue(format!("balance {balance} outside 0..=100")));
            }
            self.write_adv(kind::VOLUME_BALANCE, adv::set_request(kind::VOLUME_BALANCE, &[balance]), |i| {
                i.volume_balance == Some(balance)
            })
            .await
        })
    }

    fn set_gesture(&self, slot: GestureSlot, function: GestureFunction) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let f = &self.model.features;
            self.require(f.gesture_slots, &slot, "changing this gesture")?;
            self.require(f.gesture_functions, &function, "this gesture function")?;
            let (key, action) = slot_to_wire(slot);
            let entry = GestureEntry { key, action, function: function_to_wire(function) };
            self.write_adv(kind::GESTURES, adv::set_gesture_request(entry), |i| {
                self.state_from(i, None).gesture(slot) == Some(function)
            })
            .await
        })
    }
}

async fn forward_events(mut rx: broadcast::Receiver<SessionEvent>, tx: broadcast::Sender<DeviceEvent>) {
    loop {
        match rx.recv().await {
            Ok(SessionEvent::Request {
                opcode: opcode::ADV_DEVICE_REQUEST | opcode::ADV_DEVICE_NOTIFY | opcode::SYS_INFO_AUTO_UPDATE,
                ..
            }) => {
                let _ = tx.send(DeviceEvent::Changed);
            }
            Ok(SessionEvent::Closed) | Err(broadcast::error::RecvError::Closed) => {
                let _ = tx.send(DeviceEvent::Disconnected);
                return;
            }
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
        }
    }
}

// --- wire mappings (verified on a T13 ANC) -------------------------------------------

fn noise_from_wire(mode: u8) -> Option<NoiseMode> {
    match mode {
        1 => Some(NoiseMode::Anc),
        2 => Some(NoiseMode::Off),
        3 => Some(NoiseMode::Transparency),
        _ => None,
    }
}

fn noise_to_wire(mode: NoiseMode) -> u8 {
    match mode {
        NoiseMode::Anc => 1,
        NoiseMode::Off => 2,
        NoiseMode::Transparency => 3,
    }
}

fn bool_from_wire(v: u8) -> Option<bool> {
    match v {
        1 => Some(true),
        2 => Some(false),
        _ => None, // 0 = never set
    }
}

fn bool_to_wire(on: bool) -> u8 {
    if on { 1 } else { 2 }
}

fn slot_from_wire(key: u8, action: u8) -> Option<GestureSlot> {
    let side = match key {
        1 => Side::Left,
        2 => Side::Right,
        _ => return None,
    };
    let action = match action {
        1 => TapAction::Single,
        2 => TapAction::Double,
        3 => TapAction::Triple,
        5 => TapAction::LongPress,
        _ => return None, // hidden slots
    };
    Some(GestureSlot::new(side, action))
}

fn slot_to_wire(slot: GestureSlot) -> (u8, u8) {
    let key = match slot.side {
        Side::Left => 1,
        Side::Right => 2,
    };
    let action = match slot.action {
        TapAction::Single => 1,
        TapAction::Double => 2,
        TapAction::Triple => 3,
        TapAction::LongPress => 5,
    };
    (key, action)
}

fn function_from_wire(id: u8) -> GestureFunction {
    use GestureFunction::*;
    match id {
        0 | FN_NONE_WRITE => None,
        1 => PlayPause,
        2 => Previous,
        3 => Next,
        4 => VoiceAssistant,
        5 => VolumeUp,
        6 => VolumeDown,
        7 => GameMode,
        10 => NoiseControl,
        n => Unknown(n),
    }
}

fn function_to_wire(f: GestureFunction) -> u8 {
    use GestureFunction::*;
    match f {
        None => FN_NONE_WRITE,
        PlayPause => 1,
        Previous => 2,
        Next => 3,
        VoiceAssistant => 4,
        VolumeUp => 5,
        VolumeDown => 6,
        GameMode => 7,
        NoiseControl => 10,
        Unknown(n) => n,
    }
}

fn eq_from_wire(e: sysinfo::EqState) -> EqState {
    let setting = if e.mode == sysinfo::EQ_MODE_CUSTOM {
        EqSetting::Custom(e.gains)
    } else {
        EqSetting::Preset(e.mode)
    };
    EqState { setting, gains: e.gains }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gesture_function_roundtrip() {
        for id in [1, 2, 3, 4, 5, 6, 7, 10, 42] {
            assert_eq!(function_to_wire(function_from_wire(id)), id);
        }
        assert_eq!(function_from_wire(0), GestureFunction::None);
        assert_eq!(function_to_wire(GestureFunction::None), 127);
    }
}
