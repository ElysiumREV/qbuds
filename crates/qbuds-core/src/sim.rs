//! An in-memory QCY T13 ANC, faithful to the quirks observed on real hardware.
//!
//! Used by tests and by demo mode (UI work without earbuds).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use qbuds_proto::jieli::adv::kind;
use qbuds_proto::jieli::opcode;
use qbuds_proto::jieli::rcsp::{Decoder, Packet};
use tokio::sync::mpsc;

use crate::Result;
use crate::transport::{BoxFuture, Link, Transport};

/// The T13 vendor id, for building a matching advertisement.
pub const VENDOR_ID: u16 = 0x4772;

const PRESETS: [[i8; 10]; 6] = [
    [-8, -7, -2, 2, -3, 0, 2, 0, 0, 0],
    [-6, 5, -3, -2, 5, 4, -4, -3, 6, 4],
    [8, 7, 6, 4, 0, 0, 0, 0, 0, 0],
    [7, 6, 2, 1, -3, -4, 2, 1, 4, 5],
    [5, -5, -4, -4, 3, 2, 4, 4, 0, 0],
    [6, 7, 1, 2, -1, 1, -4, -6, -7, -8],
];

/// Simulated device state, factory defaults of a T13 ANC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimState {
    pub name: String,
    /// Raw battery bytes L/R/case (`bit7` = charging).
    pub battery: [u8; 3],
    /// Wire mode: 1 ANC, 2 off, 3 transparency.
    pub noise: u8,
    pub work_mode: u8,
    pub sleep: u8,
    pub in_ear: u8,
    pub volume_balance: u8,
    /// `(key, action, function)` entries, including hidden slots.
    pub gestures: Vec<[u8; 3]>,
    pub eq_mode: u8,
    pub custom_eq: [i8; 10],
}

impl Default for SimState {
    fn default() -> Self {
        let mut gestures = vec![
            [1, 1, 0],
            [2, 1, 0],
            [1, 2, 1],
            [2, 2, 1],
            [1, 3, 4],
            [2, 3, 3],
            [1, 4, 0],
            [2, 4, 0],
            [1, 5, 7],
            [2, 5, 10],
        ];
        for a in 0x81..=0x85 {
            gestures.push([1, a, 0x80]);
            gestures.push([2, a, 0x80]);
        }
        SimState {
            name: "QCY-T13 ANC".into(),
            battery: [100, 100, 0],
            noise: 1,
            work_mode: 1,
            sleep: 2,
            in_ear: 0,
            volume_balance: 50,
            gestures,
            eq_mode: 1,
            custom_eq: [0; 10],
        }
    }
}

struct Inner {
    state: Mutex<SimState>,
    decoder: Mutex<Decoder>,
    tx: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
    /// Number of upcoming replies to swallow (the command is still applied).
    drop_replies: AtomicUsize,
    sn: AtomicUsize,
}

/// Test/demo handle to poke the simulated device.
#[derive(Clone)]
pub struct SimHandle(Arc<Inner>);

impl SimHandle {
    pub fn state(&self) -> SimState {
        self.0.state.lock().unwrap().clone()
    }

    /// Lose the next `n` replies, like the real device sometimes does.
    pub fn drop_next_replies(&self, n: usize) {
        self.0.drop_replies.store(n, Ordering::SeqCst);
    }

    /// Long-press the right bud: cycles ANC → off → transparency. Like the real T13,
    /// this sends no notification.
    pub fn press_noise_button(&self) {
        let mut s = self.0.state.lock().unwrap();
        s.noise = match s.noise {
            1 => 2,
            2 => 3,
            _ => 1,
        };
    }

    /// Put a bud in the case (its level reads 0) or take it out. Sends `0xC4` like the T13.
    pub fn set_in_case(&self, left: bool, in_case: bool) {
        self.0.state.lock().unwrap().battery[if left { 0 } else { 1 }] = if in_case { 0 } else { 100 };
        let sn = self.0.sn.fetch_add(1, Ordering::Relaxed) as u8;
        let cmd = Packet::Command {
            opcode: opcode::ADV_DEVICE_REQUEST,
            sn,
            wants_response: true,
            payload: vec![2],
        };
        self.0.send(cmd.encode());
    }

    /// Drop the link, as if the buds went out of range.
    pub fn disconnect(&self) {
        self.0.tx.lock().unwrap().take();
    }
}

impl Inner {
    fn send(&self, bytes: Vec<u8>) {
        if let Some(tx) = self.tx.lock().unwrap().as_ref() {
            let _ = tx.try_send(bytes);
        }
    }
}

struct SimTransport(Arc<Inner>);

impl Transport for SimTransport {
    fn write<'a>(&'a self, data: &'a [u8]) -> BoxFuture<'a, Result<()>> {
        let inner = self.0.clone();
        let data = data.to_vec();
        Box::pin(async move {
            let packets: Vec<_> = {
                let mut d = inner.decoder.lock().unwrap();
                d.push(&data);
                d.by_ref().filter_map(|p| p.ok()).collect()
            };
            for p in packets {
                let Packet::Command { opcode, sn, payload, .. } = p else { continue };
                let reply = handle(&mut inner.state.lock().unwrap(), opcode, &payload);
                let swallow = take_one(&inner.drop_replies);
                if swallow {
                    continue;
                }
                let (status, payload) = reply;
                let bytes = Packet::Response { opcode, sn, status, payload }.encode();
                for chunk in bytes.chunks(20) {
                    inner.send(chunk.to_vec()); // MTU-sized like real notifications
                }
            }
            Ok(())
        })
    }
}

/// Create a simulated T13 ANC. Must be called inside a Tokio runtime.
pub fn t13() -> (Link, SimHandle) {
    let (tx, rx) = mpsc::channel(64);
    let inner = Arc::new(Inner {
        state: Mutex::new(SimState::default()),
        decoder: Mutex::new(Decoder::new()),
        tx: Mutex::new(Some(tx)),
        drop_replies: AtomicUsize::new(0),
        sn: AtomicUsize::new(0x10),
    });
    (Link { transport: Arc::new(SimTransport(inner.clone())), incoming: rx }, SimHandle(inner))
}

/// Process one command. Returns `(status, payload)` of the reply.
fn handle(s: &mut SimState, op: u8, p: &[u8]) -> (u8, Vec<u8>) {
    match op {
        opcode::GET_ADV_INFO if p.len() == 4 => {
            let mask = u32::from_be_bytes([p[0], p[1], p[2], p[3]]);
            (0, adv_entries(s, mask))
        }
        opcode::SET_ADV_INFO if p.len() >= 3 => {
            let (kind, d) = (p[1], &p[2..]);
            match kind {
                kind::NOISE_MODE => {
                    // Quirk: filled-in gain fields make the device ignore the switch.
                    if d[1..].iter().all(|&b| b == 0) && matches!(d[0], 1..=3) {
                        s.noise = d[0];
                    }
                }
                kind::WORK_MODE => s.work_mode = d[0],
                kind::SLEEP => s.sleep = d[0],
                kind::IN_EAR => s.in_ear = d[0],
                kind::VOLUME_BALANCE => s.volume_balance = d[0],
                kind::NAME => s.name = String::from_utf8_lossy(d).into_owned(),
                kind::GESTURES if d.len() == 3 => {
                    if let Some(g) = s.gestures.iter_mut().find(|g| g[0] == d[0] && g[1] == d[1]) {
                        g[2] = d[2];
                    }
                }
                _ => return (0, vec![1]),
            }
            (0, vec![0])
        }
        opcode::GET_SYS_INFO if p.first() == Some(&0xFF) => (0, eq_payload(s)),
        opcode::SET_SYS_INFO if p.len() >= 14 && p[0] == 0xFF && p[2] == 4 => {
            let mode = p[3];
            match mode {
                1..=6 => s.eq_mode = mode,
                7 => s.eq_mode = 0xFF,
                0xFF => {
                    s.eq_mode = 0xFF;
                    for (g, &b) in s.custom_eq.iter_mut().zip(&p[4..14]) {
                        *g = b as i8;
                    }
                }
                _ => s.eq_mode = 1, // invalid modes fall back to the default preset
            }
            (0, vec![])
        }
        _ => (1, vec![]),
    }
}

fn adv_entries(s: &SimState, mask: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut put = |k: u8, d: &[u8]| {
        if mask & (1 << k) != 0 {
            out.push(d.len() as u8 + 1);
            out.push(k);
            out.extend_from_slice(d);
        }
    };
    put(kind::BATTERY, &s.battery);
    put(kind::NAME, s.name.as_bytes());
    put(kind::WORK_MODE, &[s.work_mode]);
    let noise: &[u8] = match s.noise {
        1 => &[0x41, 6, 0, 0, 0x40, 0, 0x40, 0],
        3 => &[3, 6, 0, 0, 0x40, 0, 0x40, 0],
        _ => &[2, 0],
    };
    put(kind::NOISE_MODE, noise);
    put(kind::VOLUME_BALANCE, &[s.volume_balance]);
    put(kind::SLEEP, &[s.sleep]);
    put(kind::GESTURES, &s.gestures.concat());
    put(kind::IN_EAR, &[s.in_ear]);
    put(kind::LANGUAGE, b"JL00");
    out
}

fn eq_payload(s: &SimState) -> Vec<u8> {
    let gains = match s.eq_mode {
        m @ 1..=6 => PRESETS[m as usize - 1],
        _ => s.custom_eq,
    };
    let mut out = vec![0xFF, 12, 4, s.eq_mode];
    out.extend(gains.iter().map(|&g| g as u8));
    out
}

/// Decrement `n` unless it is zero; true if it was decremented.
fn take_one(n: &std::sync::atomic::AtomicUsize) -> bool {
    let mut cur = n.load(Ordering::SeqCst);
    while cur > 0 {
        match n.compare_exchange_weak(cur, cur - 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(actual) => cur = actual,
        }
    }
    false
}
