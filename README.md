# QBuds

Unofficial, open-source desktop app for **QCY earbuds**: control ANC, EQ, gestures and more
from your computer, no phone needed.

> **Status:** early development. The protocol is reverse-engineered and verified on hardware.
> The desktop app (Rust + [GPUI](https://www.gpui.rs/)) is next. Linux first, then Windows.

## Supported devices

| Model | Chip family | Status |
|-------|-------------|--------|
| QCY T13 ANC | Jieli (RCSP over BLE) | protocol verified |

Support for more QCY models is planned through per-model drivers.

## What works (verified on a T13 ANC)

- Battery (left / right / case)
- Noise control: ANC, off, transparency
- Equalizer: 6 built-in presets and a 10-band custom EQ
- Game (low-latency) mode, sleep mode, in-ear detection
- Touch gestures (single / double / triple tap per bud)

## Protocol

Everything learned about the protocol is documented in [`docs/protocol.md`](docs/protocol.md).
[`research/rcsp.py`](research/rcsp.py) is the Python tool used to explore and verify it on Linux
(BlueZ + D-Bus).

## Disclaimer

QBuds is not affiliated with, endorsed by, or connected to QCY or Jieli. "QCY" is a trademark
of its respective owner, used here only to describe compatibility. Use at your own risk.
