//! Icons: the component library's defaults plus the few Lucide icons QBuds adds.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    Extra,
    [
        Headphones,
        Bluetooth,
        BluetoothOff,
        BluetoothSearching,
        Smartphone,
        Lock,
        Battery,
        BatteryFull,
        BatteryMedium,
        BatteryLow,
        BatteryCharging,
        RefreshCw,
    ]
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match Extra.load(path)? {
            Some(data) => Ok(Some(data)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = Extra.list(path)?;
        all.extend(gpui_kit::assets::Assets.list(path)?);
        all.sort();
        all.dedup();
        Ok(all)
    }
}
