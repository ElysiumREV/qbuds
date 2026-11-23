//! What a platform backend must provide.
//!
//! A backend (BlueZ on Linux, WinRT on Windows…) opens the control channel and hands
//! the core a [`Link`]: something to write bytes to, and a stream of received bytes.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio::sync::mpsc;

use crate::Result;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait Transport: Send + Sync + 'static {
    /// Send one chunk (for BLE: one write-without-response).
    fn write<'a>(&'a self, data: &'a [u8]) -> BoxFuture<'a, Result<()>>;
}

/// An open control channel.
pub struct Link {
    pub transport: Arc<dyn Transport>,
    /// Bytes received from the device, in order. Closing it means disconnected.
    pub incoming: mpsc::Receiver<Vec<u8>>,
}
