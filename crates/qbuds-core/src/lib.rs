//! Transport-agnostic core of QBuds.
//!
//! * [`types`]: model-independent settings (noise mode, EQ, gestures…) the UI works with.
//! * [`model`]: the registry of known earbuds. Adding a QCY model that uses an already
//!   supported chip family means adding one [`model::Model`] entry.
//! * [`driver`]: the [`driver::Driver`] trait and [`driver::connect`], which picks the right
//!   chip-family driver for a model.
//! * [`transport`]: what a platform backend (BlueZ, WinRT…) must provide.
//! * [`sim`]: an in-memory simulated T13 ANC for tests and demo mode.

pub mod driver;
pub mod error;
pub mod jieli;
pub mod model;
pub mod sim;
pub mod transport;
pub mod types;

pub use driver::{Driver, connect};
pub use error::{Error, Result};
pub use model::{Identified, Model, identify};
pub use types::*;
