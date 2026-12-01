# QBuds

Unofficial, open-source desktop app for **QCY earbuds**: control ANC, EQ, gestures and more
from your computer, no phone needed.

> **Status:** early development (0.1). The protocol is reverse-engineered and verified on
> hardware. The desktop app (Rust + [GPUI](https://www.gpui.rs/)) and the `qbuds` command-line
> tool work on Linux, verified with a QCY T13 ANC, the only model supported so far. Windows builds
> and passes CI but has **not been tested on real earbuds yet**.

<p align="center">
  <img src="docs/screenshots/light_mode.png" alt="QBuds, light theme" width="49%">
  <img src="docs/screenshots/dark_mode.png" alt="QBuds, dark theme" width="49%">
</p>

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
- Device name and left/right volume balance

## Download

From the [releases page](https://github.com/ElysiumREV/qbuds/releases):

- **Linux:** `QBuds-x86_64.AppImage` (any distribution with glibc 2.35 or newer). Make it
  executable and run it. `./QBuds-x86_64.AppImage cli status` runs the command-line tool.
  Or the `qbuds-linux-x86_64.tar.gz` binaries.
- **Windows (untested):** `qbuds-windows-x86_64.zip`.

Or build from source: `scripts/install-linux.sh` installs QBuds for your user on Linux.

## Before you start

- Linux with BlueZ, or Windows 10/11 with Bluetooth LE. Pair the earbuds with your computer as
  usual.
- Close the QCY phone app: the earbuds accept only one controller at a time.
- Take **both** earbuds out of the case to connect. The earbuds only offer their control channel
  then; QBuds connects within seconds and keeps the connection while it runs (in the tray, too).
  After that you can put one back: every setting keeps working except noise control, which the
  earbuds only change with both buds out.

## Desktop app

```sh
cargo run --release -p qbuds-gui           # real earbuds
cargo run --release -p qbuds-gui -- --demo # simulated T13 ANC, no hardware needed
```

It finds the earbuds on its own, follows changes made on the buds (touch controls, battery) and
reconnects if they drop. **Hand over to phone** releases the control link so the phone app can
take it; closing the window does the same. Audio is never interrupted.

With a system tray (KDE, Waybar, GNOME with the AppIndicator extension…) QBuds lives there: the
icon shows the battery, its menu switches noise control, and clicking it opens or closes the
window. Closing the window keeps QBuds in the tray; quit from the tray menu. `--hidden` starts it
in the tray only (handy for autostart). On Windows the icon sits in the notification area.

**Windows (untested on hardware):** build on Windows with `cargo build --release -p qbuds-gui`,
or run the CI workflow by hand on GitHub ("Run workflow") and download the `qbuds-windows`
artifact. Reports welcome.

The app follows the system light/dark setting. `QBUDS_THEME=light` or `QBUDS_THEME=dark` forces
one.

## Command line

```sh
cargo run --release -p qbuds-cli -- status        # or build and use target/release/qbuds
qbuds scan                       # list QCY earbuds in range
qbuds status                     # battery, noise mode, EQ, toggles, gestures
qbuds noise anc|off|transparency
qbuds eq preset bass             # by name or number
qbuds eq custom -2 0 1 2 3 3 2 1 0 0   # 31 Hz … 16 kHz, in dB
qbuds game on|off
qbuds sleep on|off
qbuds gesture left triple next   # functions: none, play-pause, previous, next, assistant,
                                 # volume-up, volume-down, game-mode, noise-control
qbuds watch                      # follow battery / noise mode / device events
qbuds release                    # hand the control link back to the phone app
```

Every command accepts `--demo` (simulated T13 ANC, no hardware needed), `--device <BLE address>`
and `--keep` (stay connected afterwards; by default qbuds disconnects the control link it opened).
Audio is never interrupted.

## Project layout

| Crate | Purpose |
|-------|---------|
| `qbuds-proto` | Wire formats (RCSP framing, ADV/SysInfo payloads, QCY advertisement). No I/O. |
| `qbuds-core` | Model registry, chip-family drivers, simulator. Platform independent. |
| `qbuds-ble` | Bluetooth LE transport, one API: BlueZ on Linux, btleplug (WinRT) on Windows. |
| `qbuds-bluez` | The BlueZ backend (Linux only). |
| `qbuds-cli` | The `qbuds` command. |
| `qbuds-gui` | The desktop app (GPUI via gpui-kit). |

Adding a QCY model whose chip family is already supported means adding one entry to
`crates/qbuds-core/src/model.rs`.

## Protocol

Everything learned about the protocol is documented in [`docs/protocol.md`](docs/protocol.md).
[`research/rcsp.py`](research/rcsp.py) is the Python tool used to explore and verify it on Linux
(BlueZ + D-Bus).

## Disclaimer

QBuds is not affiliated with, endorsed by, or connected to QCY or Jieli. "QCY" is a trademark
of its respective owner, used here only to describe compatibility. Use at your own risk.
