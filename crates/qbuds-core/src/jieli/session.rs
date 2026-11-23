//! RCSP request/response session over a [`Link`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use qbuds_proto::jieli::opcode;
use qbuds_proto::jieli::rcsp::{Decoder, Packet};
use tokio::sync::{Mutex as AsyncMutex, broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::transport::{Link, Transport};
use crate::{Error, Result};

/// How long to wait for a reply before giving up. The T13 answers in well under 200 ms.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// The device sent a command (already acknowledged if it asked for a reply).
    Request {
        opcode: u8,
        payload: Vec<u8>,
    },
    Closed,
}

type Pending = Arc<Mutex<HashMap<u8, oneshot::Sender<Packet>>>>;

pub struct Session {
    transport: Arc<dyn Transport>,
    pending: Pending,
    sn: AtomicU8,
    /// One request in flight at a time, like the official app's send queue.
    in_flight: AsyncMutex<()>,
    events: broadcast::Sender<SessionEvent>,
    timeout: Duration,
    reader: JoinHandle<()>,
}

impl Session {
    /// Start a session. Must be called inside a Tokio runtime.
    pub fn start(link: Link) -> Self {
        Self::with_timeout(link, DEFAULT_TIMEOUT)
    }

    pub fn with_timeout(link: Link, timeout: Duration) -> Self {
        let pending: Pending = Arc::default();
        let (events, _) = broadcast::channel(32);
        let reader =
            tokio::spawn(read_loop(link.incoming, link.transport.clone(), pending.clone(), events.clone()));
        Session {
            transport: link.transport,
            pending,
            sn: AtomicU8::new(0),
            in_flight: AsyncMutex::new(()),
            events,
            timeout,
            reader,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SessionEvent> {
        self.events.subscribe()
    }

    /// Send a command and wait for its reply. A non-zero status becomes [`Error::Status`].
    pub async fn request(&self, op: u8, payload: Vec<u8>) -> Result<Packet> {
        if opcode::is_destructive(op) {
            return Err(Error::Refused(op));
        }
        let _guard = self.in_flight.lock().await;
        let sn = self.sn.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(sn, tx);

        let bytes = Packet::command(op, sn, payload).encode();
        tracing::trace!(op, sn, ?bytes, "tx");
        if let Err(e) = self.transport.write(&bytes).await {
            self.pending.lock().unwrap().remove(&sn);
            return Err(e);
        }
        let reply = match tokio::time::timeout(self.timeout, rx).await {
            Ok(Ok(p)) => p,
            Ok(Err(_)) => return Err(Error::Disconnected),
            Err(_) => {
                self.pending.lock().unwrap().remove(&sn);
                tracing::debug!(op, sn, "reply timed out");
                return Err(Error::Timeout { opcode: op });
            }
        };
        match reply {
            Packet::Response { opcode: rop, status, .. } if rop != op || status != 0 => {
                if rop != op {
                    return Err(Error::Protocol(format!("reply opcode {rop:#04x} for request {op:#04x}")));
                }
                Err(Error::Status { opcode: op, status })
            }
            p => Ok(p),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

async fn read_loop(
    mut incoming: mpsc::Receiver<Vec<u8>>,
    transport: Arc<dyn Transport>,
    pending: Pending,
    events: broadcast::Sender<SessionEvent>,
) {
    let mut decoder = Decoder::new();
    while let Some(chunk) = incoming.recv().await {
        decoder.push(&chunk);
        while let Some(packet) = decoder.next_packet() {
            match packet {
                Ok(p @ Packet::Response { .. }) => {
                    let sn = p.sn();
                    match pending.lock().unwrap().remove(&sn) {
                        Some(tx) => {
                            let _ = tx.send(p);
                        }
                        None => tracing::debug!(sn, "late or unsolicited reply dropped"),
                    }
                }
                Ok(Packet::Command { opcode, sn, wants_response, payload }) => {
                    tracing::debug!(opcode, ?payload, "device request");
                    if wants_response {
                        if let Err(e) = transport.write(&Packet::ack(opcode, sn).encode()).await {
                            tracing::warn!(%e, "failed to acknowledge device request");
                        }
                    }
                    let _ = events.send(SessionEvent::Request { opcode, payload });
                }
                Err(e) => tracing::warn!(%e, "bad packet"),
            }
        }
    }
    pending.lock().unwrap().clear(); // wakes waiters with Disconnected
    let _ = events.send(SessionEvent::Closed);
}
