//! Bluetooth LE transport for QBuds, one API on every platform.
//!
//! * Linux: BlueZ, through [`qbuds_bluez`].
//! * Windows (and, untested, macOS): `btleplug`, which uses WinRT / CoreBluetooth.
//!
//! [`Ble::scan`] finds QCY earbuds by their advertisement, [`Ble::open`] connects the control
//! channel and returns a [`Link`](qbuds_core::transport::Link) for a driver, [`Ble::release`]
//! drops it so the phone app can connect. Audio is unaffected by any of it.

#[cfg(target_os = "linux")]
pub use qbuds_bluez::{Bluez as Ble, BtAddress, Error, Found, Result};

#[cfg(not(target_os = "linux"))]
mod btle;
#[cfg(not(target_os = "linux"))]
pub use btle::{Ble, BtAddress, Error, Found, Result};
