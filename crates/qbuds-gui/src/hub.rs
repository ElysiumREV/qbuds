//! App-wide connection state. It outlives the window, so the tray can show the battery and
//! reopen the window with everything in place.

use gpui_kit::*;
use qbuds_core::DeviceState;
use tokio::sync::mpsc::UnboundedSender;

use crate::backend::{Backend, Cmd, Conn, Update};

pub struct Hub {
    tx: UnboundedSender<Cmd>,
    pub conn: Conn,
    pub state: Option<DeviceState>,
    _updates: Task<()>,
}

/// Every backend update is re-emitted, for windows that are open.
impl EventEmitter<Update> for Hub {}

impl Hub {
    pub fn new(backend: Backend, cx: &mut Context<Self>) -> Self {
        let Backend { tx, mut rx } = backend;
        let updates = cx.spawn(async move |this, cx| {
            while let Some(update) = rx.recv().await {
                if this.update(cx, |hub, cx| hub.apply(update, cx)).is_err() {
                    break;
                }
            }
        });
        Hub { tx, conn: Conn::Searching, state: None, _updates: updates }
    }

    pub fn sender(&self) -> UnboundedSender<Cmd> {
        self.tx.clone()
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        match &update {
            Update::Conn(conn) => {
                if !matches!(conn, Conn::Connected { .. }) {
                    self.state = None;
                }
                self.conn = conn.clone();
            }
            Update::State(s) | Update::Resync(s) => self.state = Some(s.clone()),
            Update::Error(_) => {}
        }
        cx.emit(update);
        cx.notify();
    }
}
