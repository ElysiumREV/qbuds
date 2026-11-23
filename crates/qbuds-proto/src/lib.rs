//! Wire protocols spoken by QCY earbuds.
//!
//! This crate is pure: it only turns bytes into values and back. Bluetooth transports
//! live elsewhere, so everything here can be unit-tested without hardware.
//!
//! * [`qcy`]: QCY's BLE advertisement (model id, batteries, classic address).
//! * [`jieli`]: Jieli RCSP, used by Jieli-based QCY models such as the T13 ANC.
//!
//! The protocol is documented in `docs/protocol.md` at the repository root.

pub mod battery;
pub mod jieli;
pub mod qcy;
