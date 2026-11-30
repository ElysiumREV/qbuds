# AGENTS.md

Notes for AI agents and contributors working on QBuds.

## What this is

An unofficial desktop controller for QCY earbuds (first target: QCY T13 ANC), written in Rust.
Linux (BlueZ) and Windows (WinRT via btleplug, not yet tested on hardware). GPL-3.0-or-later.

| Crate | Role |
|-------|------|
| `qbuds-proto` | Wire formats only (RCSP framing, ADV/SysInfo payloads, QCY advertisement). No I/O. |
| `qbuds-core` | Model registry (`model.rs`), chip-family drivers (`jieli/`), simulator (`sim.rs`). Platform independent. |
| `qbuds-ble` | Transport facade used by the CLI and GUI: re-exports `qbuds-bluez` on Linux, its own btleplug backend (`btle.rs`) elsewhere. Keep both backends' APIs identical. |
| `qbuds-bluez` | Linux transport: scan, connect, GATT link. Empty on other platforms. |
| `qbuds-cli` | The `qbuds` command. |
| `qbuds-gui` | Desktop app: `backend.rs` (Tokio worker owning the driver), `hub.rs` (app-wide state, outlives the window), `app.rs` (window view), `tray.rs` (tray icon), `theme.rs`, `assets.rs`. |

Everything known about the protocol is in `docs/protocol.md`. Keep it updated when you learn
something on hardware.

## Build and test

```sh
cargo build --workspace
cargo test --workspace
cargo run -p qbuds-gui -- --demo     # GUI against the simulator
cargo run -p qbuds-cli -- --demo status
```

Use `--demo` for anything that does not need real hardware.

CI (`.github/workflows/ci.yml`) runs `cargo fmt --check`, `cargo clippy --all-targets` and
`cargo test` with warnings as errors, on Linux and Windows; run them before pushing. Check the
Windows build locally with `rustup target add x86_64-pc-windows-msvc` and
`cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc` (no linking needed).
Releases: push a `v*` tag and `.github/workflows/release.yml` publishes the AppImage
(`scripts/build-appimage.sh`, built on Ubuntu 22.04 for an old glibc), a Linux tarball and a
Windows zip. Running it by hand only uploads them as artifacts.

## Hard rules

- **Never send destructive opcodes.** `0xC5`, `0xE7`, `0xD0`–`0xE6` (reset, reboot, OTA, erase)
  and the QCY custom commands `{1,0}`, `{2,0}`, `{3,0}`. The driver refuses them (`Error::Refused`);
  do not weaken that.
- **Never commit the official APK or anything under `decompiled/`** (proprietary, git-ignored).
  Reading it for research is fine; copying code from it is not.
- **No real Bluetooth addresses in committed files.** Use `84:AC:60:xx:xx:xx` style placeholders.
- **On real earbuds, restore the user's settings after testing** (read `qbuds status` first, put
  everything back at the end) and release the control link when done.

## Hardware facts that bite

- The BLE control address advertises only while **both** buds are out of the case and no phone
  holds the link. It may take more than 5 s to show up. If it never does, put both buds in the
  case and take them out again.
- An open link survives one bud going back in the case. Noise-mode writes are then accepted and
  silently reverted ~250 ms later; the driver re-reads to detect it.
- Writes sometimes get no reply even though they applied. The driver verifies by reading back.
- The device pushes only `0xC4` change notifications; the GUI polls (live state every 2 s, full
  state every 15 s).
- The classic (audio) address exposes a Jieli vendor RFCOMM service (`fe010000-…`); it is
  unexplored (it echoes data before authentication).

## Working on the GUI

- gpui-kit 0.11 (bundles gpui-component 0.11 and gpui-pre). Check the sources in
  `~/.cargo/registry/src/*/gpui-component-0.11*` instead of guessing APIs.
- Colours come only from the theme (`cx.theme()`); define new ones in `theme.rs`, never inline.
- Extra Lucide icons must be listed in `assets.rs` (`icon_assets!`).
- Do not screenshot the user's desktop or move their windows to check the UI. Ask them for a
  screenshot, or use an isolated headless compositor.
- The tray (`ksni`) must use its `blocking`/`async-io` features, never `tokio`: that feature
  switches the shared `zbus` to Tokio mode and GPUI panics ("no reactor running").
- With a tray, the app uses `QuitMode::Explicit`; otherwise GPUI quits when the last window closes.
- The tray can be exercised without clicking: `busctl --user` on the item's `Activate` and on
  `/MenuBar` `com.canonical.dbusmenu` `Event <id> clicked`.
- Killing it from a script: `pkill -x qbuds-gui` (not `-f`).
- Windows tray: `tray-icon`, created on the UI thread (it lives on GPUI's message loop); its
  event handlers forward to the same `TrayAction` channel. Autostart uses `HKCU\…\Run`.

## Adding a model

If its chip family is already supported, add one `Model` entry in `crates/qbuds-core/src/model.rs`
(vendor id, features, EQ presets, gesture slots). New chip families get a new driver module next
to `jieli/`.
