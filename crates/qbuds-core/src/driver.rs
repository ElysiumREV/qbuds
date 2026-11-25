//! The interface every chip-family driver implements.

use tokio::sync::broadcast;

use crate::model::{Family, Model};
use crate::transport::{BoxFuture, Link};
use crate::types::*;
use crate::{Error, Result};

/// A connected device. Methods check the model's [`crate::model::Features`] and return
/// [`Error::Unsupported`] for anything the model does not offer.
///
/// Writes are confirmed: if the reply is lost, the driver reads the setting back.
pub trait Driver: Send + Sync {
    fn model(&self) -> &'static Model;

    /// Read everything.
    fn refresh(&self) -> BoxFuture<'_, Result<DeviceState>>;

    /// Cheap read of what changes without notice (battery, noise mode, game mode),
    /// meant for polling every few seconds. Other fields are left empty.
    fn refresh_live(&self) -> BoxFuture<'_, Result<DeviceState>>;

    fn set_noise_mode(&self, mode: NoiseMode) -> BoxFuture<'_, Result<()>>;
    fn set_eq(&self, eq: EqSetting) -> BoxFuture<'_, Result<()>>;
    fn set_toggle(&self, toggle: Toggle, on: bool) -> BoxFuture<'_, Result<()>>;
    fn set_gesture(&self, slot: GestureSlot, function: GestureFunction) -> BoxFuture<'_, Result<()>>;
    /// Rename the earbuds (the Bluetooth name shown when pairing). Needs both buds out of the case.
    fn set_name(&self, name: &str) -> BoxFuture<'_, Result<()>>;
    /// Left/right volume balance, 0..=100 with 50 = centre.
    fn set_volume_balance(&self, balance: u8) -> BoxFuture<'_, Result<()>>;

    /// Unsolicited device events.
    fn subscribe(&self) -> broadcast::Receiver<DeviceEvent>;
}

/// Open the right driver for `model` over an already-connected `link`.
pub async fn connect(model: &'static Model, link: Link) -> Result<Box<dyn Driver>> {
    match model.family {
        Family::JieliClassic => {
            Ok(Box::new(crate::jieli::classic::JieliClassic::connect(model, link).await?))
        }
        Family::JieliCustom => Err(Error::Unsupported("the Jieli custom (TLV) protocol")),
    }
}
