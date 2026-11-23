//! Jieli RCSP ("remote control service protocol").
//!
//! Over BLE, packets travel on GATT service [`SERVICE_UUID`]: the host writes to
//! [`WRITE_UUID`] and the device notifies on [`NOTIFY_UUID`].

pub mod adv;
pub mod opcode;
pub mod rcsp;
pub mod sysinfo;

/// GATT service carrying RCSP (`0xA002`).
pub const SERVICE_UUID: &str = "0000a002-0000-1000-8000-00805f9b34fb";
/// Host → device, write without response.
pub const WRITE_UUID: &str = "00000001-0000-1000-8000-00805f9b34fb";
/// Device → host, notify.
pub const NOTIFY_UUID: &str = "00000002-0000-1000-8000-00805f9b34fb";
