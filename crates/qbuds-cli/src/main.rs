//! `qbuds`: command-line control for QCY earbuds.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand, ValueEnum};
use qbuds_bluez::{Bluez, BtAddress, Found};
use qbuds_core::model::{Identified, Model, T13_ANC};
use qbuds_core::{
    Battery, DeviceEvent, DeviceState, Driver, EqSetting, GestureFunction, GestureSlot, Level, NoiseMode,
    Side, TapAction, Toggle,
};
use qbuds_proto::jieli::sysinfo::EQ_FREQUENCIES;

#[derive(Parser)]
#[command(name = "qbuds", version, about = "Control QCY earbuds from the command line")]
struct Cli {
    /// Use a simulated QCY T13 ANC instead of real earbuds.
    #[arg(long, global = true)]
    demo: bool,

    /// BLE (control) address of the earbuds. Found automatically when omitted.
    #[arg(long, short, global = true, value_parser = parse_address)]
    device: Option<BtAddress>,

    /// Leave the BLE control link connected when done (otherwise it is released if qbuds
    /// opened it, so the phone app can connect).
    #[arg(long, global = true)]
    keep: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List QCY earbuds the adapter knows or can see.
    Scan {
        /// How long to listen for advertisements, in seconds (0 = known devices only).
        #[arg(long, default_value_t = 5)]
        seconds: u64,
    },
    /// Show every setting.
    Status,
    /// Set the noise mode.
    #[command(alias = "anc")]
    Noise { mode: NoiseArg },
    /// Equalizer.
    #[command(subcommand)]
    Eq(EqCommand),
    /// Game (low latency) mode.
    Game { state: OnOff },
    /// Sleep mode.
    Sleep { state: OnOff },
    /// In-ear detection (only on models with a wear sensor).
    InEar { state: OnOff },
    /// Rename the earbuds (both buds must be out of the case). Re-pair to see the new name.
    Rename { name: String },
    /// Left/right volume balance: 0 = left only, 50 = centre, 100 = right only.
    Balance {
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        value: u8,
    },
    /// Change what a touch gesture does.
    Gesture { side: SideArg, action: ActionArg, function: FunctionArg },
    /// Print device events and live changes (battery, noise mode) until Ctrl+C.
    Watch,
    /// Drop the BLE control link so the phone app can connect. Audio keeps playing.
    Release,
}

#[derive(Subcommand)]
enum EqCommand {
    /// Pick a built-in preset by number or name (see `qbuds status`).
    Preset { preset: String },
    /// Set a custom curve: ten gains in dB, 31 Hz to 16 kHz.
    #[command(allow_negative_numbers = true)]
    Custom {
        #[arg(num_args = 10, required = true)]
        gains: Vec<i8>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum NoiseArg {
    Anc,
    Off,
    Transparency,
}

#[derive(Clone, Copy, ValueEnum)]
enum OnOff {
    On,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum SideArg {
    Left,
    Right,
}

#[derive(Clone, Copy, ValueEnum)]
enum ActionArg {
    Single,
    Double,
    Triple,
    Long,
}

#[derive(Clone, Copy, ValueEnum)]
enum FunctionArg {
    None,
    PlayPause,
    Previous,
    Next,
    Assistant,
    VolumeUp,
    VolumeDown,
    GameMode,
    NoiseControl,
}

impl From<NoiseArg> for NoiseMode {
    fn from(a: NoiseArg) -> Self {
        match a {
            NoiseArg::Anc => NoiseMode::Anc,
            NoiseArg::Off => NoiseMode::Off,
            NoiseArg::Transparency => NoiseMode::Transparency,
        }
    }
}

impl From<FunctionArg> for GestureFunction {
    fn from(a: FunctionArg) -> Self {
        match a {
            FunctionArg::None => GestureFunction::None,
            FunctionArg::PlayPause => GestureFunction::PlayPause,
            FunctionArg::Previous => GestureFunction::Previous,
            FunctionArg::Next => GestureFunction::Next,
            FunctionArg::Assistant => GestureFunction::VoiceAssistant,
            FunctionArg::VolumeUp => GestureFunction::VolumeUp,
            FunctionArg::VolumeDown => GestureFunction::VolumeDown,
            FunctionArg::GameMode => GestureFunction::GameMode,
            FunctionArg::NoiseControl => GestureFunction::NoiseControl,
        }
    }
}

fn parse_address(s: &str) -> Result<BtAddress, String> {
    s.parse().map_err(|_| format!("`{s}` is not a Bluetooth address (expected AA:BB:CC:DD:EE:FF)"))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();

    if cli.demo {
        let (link, _sim) = qbuds_core::sim::t13();
        let driver = qbuds_core::connect(&T13_ANC, link).await?;
        eprintln!("(demo mode: simulated {})\n", T13_ANC.name);
        return match cli.command {
            Command::Scan { .. } | Command::Release => {
                println!("Nothing to do in demo mode.");
                Ok(())
            }
            cmd => run(driver.as_ref(), cmd).await,
        };
    }

    let bluez = Bluez::new().await.context("cannot reach BlueZ (is bluetoothd running?)")?;
    match cli.command {
        Command::Scan { seconds } => scan(&bluez, Duration::from_secs(seconds)).await,
        Command::Release => {
            let found = find(&bluez, cli.device).await?;
            bluez.release(found.address).await?;
            println!("Released {}. The phone app can connect now.", found.address);
            Ok(())
        }
        cmd => {
            let found = find(&bluez, cli.device).await?;
            let model = match found.identified {
                Identified::Known(m) => m,
                Identified::Generic(m) => {
                    eprintln!(
                        "note: this model is not in the registry yet, using generic {} support",
                        m.name
                    );
                    m
                }
                Identified::UnsupportedFamily(f) => {
                    bail!("{} uses {f:?}, which QBuds does not support yet", vendor(&found))
                }
                Identified::Unknown => bail!(
                    "cannot tell which model {} is ({}). Put the earbuds back in the case for a few \
                     seconds, then run `qbuds scan` so their advertisement is seen.",
                    found.address,
                    vendor(&found)
                ),
            };
            let link = bluez.open(found.address).await?;
            let result = match qbuds_core::connect(model, link).await {
                Ok(driver) => run(driver.as_ref(), cmd).await,
                Err(e) => Err(e.into()),
            };
            if !found.connected && !cli.keep {
                if let Err(e) = bluez.release(found.address).await {
                    eprintln!("warning: could not release the BLE link: {e}");
                }
            }
            result
        }
    }
}

/// Pick the earbuds to talk to: `--device`, else the best known one, else scan a few seconds.
async fn find(bluez: &Bluez, device: Option<BtAddress>) -> Result<Found> {
    if device.is_none() {
        let known = bluez.scan(Duration::ZERO).await?;
        if known.len() > 1 {
            eprintln!(
                "{} QCY devices found, using {}. Pick one with --device.",
                known.len(),
                known[0].address
            );
        }
    }
    bluez.find(device, Duration::from_secs(10)).await?.ok_or_else(|| match device {
        Some(addr) => anyhow!("{addr} was not found. Run `qbuds scan` to see what the adapter finds."),
        None => anyhow!(
            "no QCY earbuds found. Close the phone app, take both earbuds out of the case and try again."
        ),
    })
}

async fn scan(bluez: &Bluez, duration: Duration) -> Result<()> {
    if !duration.is_zero() {
        eprintln!("Scanning for {} s…", duration.as_secs());
    }
    let list = bluez.scan(duration).await?;
    if list.is_empty() {
        println!("No QCY earbuds found.");
    }
    for f in list {
        let model = match f.identified {
            Identified::Known(m) => m.name.to_string(),
            Identified::Generic(_) => "unknown Jieli model (generic support)".into(),
            Identified::UnsupportedFamily(fam) => format!("unsupported ({fam:?})"),
            Identified::Unknown => "unknown".into(),
        };
        println!(
            "{}  {:<20} {}  {}{}{}",
            f.address,
            f.name.as_deref().unwrap_or("?"),
            model,
            vendor(&f),
            if f.connected { "  [connected]" } else { "" },
            f.rssi.map(|r| format!("  {r} dBm")).unwrap_or_default(),
        );
        if let Some(a) = &f.advert {
            println!(
                "    battery L {}  R {}  case {}   (from advertisement, may be stale)",
                level(Some(a.left)),
                level(Some(a.right)),
                level(Some(a.case))
            );
        }
    }
    Ok(())
}

fn vendor(f: &Found) -> String {
    match &f.advert {
        Some(a) => format!("vendor {:#06x}", a.vendor_id),
        None => "no advertisement, identified by name".into(),
    }
}

async fn run(driver: &dyn Driver, cmd: Command) -> Result<()> {
    let model = driver.model();
    match cmd {
        Command::Status => print_status(model, &driver.refresh().await?),
        Command::Noise { mode } => {
            driver.set_noise_mode(mode.into()).await?;
            println!("Noise mode: {}", noise_name(mode.into()));
        }
        Command::Eq(EqCommand::Preset { preset }) => {
            let p = model
                .features
                .eq_presets
                .iter()
                .find(|p| p.label.eq_ignore_ascii_case(&preset) || p.id.to_string() == preset);
            let id = match (p, preset.parse::<u8>()) {
                (Some(p), _) => p.id,
                (None, Ok(id)) if model.features.eq_presets.is_empty() => id,
                _ => bail!("unknown preset `{preset}`. Choices: {}", preset_list(model)),
            };
            driver.set_eq(EqSetting::Preset(id)).await?;
            println!("EQ preset: {}", p.map_or_else(|| id.to_string(), |p| p.label.to_string()));
        }
        Command::Eq(EqCommand::Custom { gains }) => {
            let gains: [i8; 10] = gains.try_into().map_err(|_| anyhow!("exactly 10 gains are needed"))?;
            driver.set_eq(EqSetting::Custom(gains)).await?;
            println!("EQ custom: {}", curve(&gains));
        }
        Command::Game { state } => set_toggle(driver, Toggle::GameMode, state).await?,
        Command::Sleep { state } => set_toggle(driver, Toggle::Sleep, state).await?,
        Command::InEar { state } => set_toggle(driver, Toggle::InEarDetection, state).await?,
        Command::Rename { name } => {
            driver.set_name(&name).await?;
            println!("Name: {}", name.trim());
        }
        Command::Balance { value } => {
            driver.set_volume_balance(value).await?;
            println!("Balance: {value} (50 = centre)");
        }
        Command::Gesture { side, action, function } => {
            let slot = GestureSlot::new(
                match side {
                    SideArg::Left => Side::Left,
                    SideArg::Right => Side::Right,
                },
                match action {
                    ActionArg::Single => TapAction::Single,
                    ActionArg::Double => TapAction::Double,
                    ActionArg::Triple => TapAction::Triple,
                    ActionArg::Long => TapAction::LongPress,
                },
            );
            if model.features.fixed_gesture_slots.contains(&slot) {
                bail!("{} is fixed in the firmware on the {}", slot_name(slot), model.name);
            }
            driver.set_gesture(slot, function.into()).await?;
            println!("{}: {}", slot_name(slot), function_name(function.into()));
        }
        Command::Watch => watch(driver).await?,
        Command::Scan { .. } | Command::Release => unreachable!("handled before connecting"),
    }
    Ok(())
}

async fn set_toggle(driver: &dyn Driver, toggle: Toggle, state: OnOff) -> Result<()> {
    let on = matches!(state, OnOff::On);
    driver.set_toggle(toggle, on).await?;
    println!("{}: {}", toggle_name(toggle), on_off(Some(on)));
    Ok(())
}

async fn watch(driver: &dyn Driver) -> Result<()> {
    let mut events = driver.subscribe();
    let mut state = driver.refresh().await?;
    print_status(driver.model(), &state);
    println!("\nWatching for changes (Ctrl+C to stop)…");
    let mut live = tokio::time::interval(Duration::from_secs(2));
    live.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let fresh = tokio::select! {
            _ = tokio::signal::ctrl_c() => return Ok(()),
            ev = events.recv() => match ev {
                Ok(DeviceEvent::Changed) => {
                    println!("[event] device reported a change");
                    driver.refresh().await
                }
                Ok(DeviceEvent::Disconnected) | Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    println!("[event] disconnected");
                    return Ok(());
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            },
            _ = live.tick() => driver.refresh_live().await.map(|live| DeviceState {
                battery: live.battery,
                noise_mode: live.noise_mode.or(state.noise_mode),
                game_mode: live.game_mode.or(state.game_mode),
                ..state.clone()
            }),
        };
        let fresh = match fresh {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[warn] read failed: {e}");
                continue;
            }
        };
        for line in diff(&state, &fresh) {
            println!("{line}");
        }
        state = fresh;
    }
}

fn diff(old: &DeviceState, new: &DeviceState) -> Vec<String> {
    let mut out = Vec::new();
    let mut field = |name: &str, a: String, b: String| {
        if a != b {
            out.push(format!("  {name}: {a} → {b}"));
        }
    };
    field("battery", battery(&old.battery), battery(&new.battery));
    field("noise mode", noise_opt(old.noise_mode), noise_opt(new.noise_mode));
    field("game mode", on_off(old.game_mode), on_off(new.game_mode));
    field("sleep", on_off(old.sleep), on_off(new.sleep));
    field("in-ear detection", on_off(old.in_ear_detection), on_off(new.in_ear_detection));
    field("EQ", format!("{:?}", old.eq), format!("{:?}", new.eq));
    field("gestures", format!("{:?}", old.gestures), format!("{:?}", new.gestures));
    field("name", format!("{:?}", old.name), format!("{:?}", new.name));
    out
}

fn print_status(model: &Model, s: &DeviceState) {
    let f = &model.features;
    println!("{}{}", model.name, if model.verified { "" } else { "  (unverified support)" });
    if let Some(name) = &s.name {
        println!("  Name          {name}");
    }
    println!("  Battery       {}", battery(&s.battery));
    if !f.noise_modes.is_empty() {
        println!("  Noise mode    {}", noise_opt(s.noise_mode));
    }
    if let Some(eq) = &s.eq {
        let setting = match eq.setting {
            EqSetting::Preset(id) => {
                let label = f.eq_presets.iter().find(|p| p.id == id).map_or("?", |p| p.label);
                format!("preset {id} ({label})")
            }
            EqSetting::Custom(_) => "custom".into(),
        };
        println!("  EQ            {setting}");
        println!("                {}", curve(&eq.gains));
    }
    for &t in f.toggles {
        println!("  {:<13} {}", toggle_name(t), on_off(s.toggle(t)));
    }
    if let Some(b) = s.volume_balance {
        println!("  Balance       {b} (50 = centre)");
    }
    if !f.eq_presets.is_empty() {
        println!("  EQ presets    {}", preset_list(model));
    }
    let slots =
        f.gesture_slots.iter().map(|s| (s, false)).chain(f.fixed_gesture_slots.iter().map(|s| (s, true)));
    let mut first = true;
    for (&slot, fixed) in slots {
        let func = s.gesture(slot).map_or("?".to_string(), |g| function_name(g).to_string());
        let label = if first { "Gestures" } else { "" };
        first = false;
        println!("  {label:<13} {:<20} {func}{}", slot_name(slot), if fixed { "  (fixed)" } else { "" });
    }
}

fn preset_list(model: &Model) -> String {
    model.features.eq_presets.iter().map(|p| format!("{} {}", p.id, p.label)).collect::<Vec<_>>().join(", ")
}

fn curve(gains: &[i8; 10]) -> String {
    EQ_FREQUENCIES
        .iter()
        .zip(gains)
        .map(|(f, g)| {
            let f = if *f >= 1000 { format!("{}k", f / 1000) } else { f.to_string() };
            format!("{f}:{g:+}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn level(l: Option<Level>) -> String {
    match l {
        Some(l) => format!("{}%{}", l.percent, if l.charging { " ⚡" } else { "" }),
        None => "–".into(),
    }
}

fn battery(b: &Battery) -> String {
    format!("L {}  R {}  case {}", level(b.left), level(b.right), level(b.case))
}

fn noise_name(m: NoiseMode) -> &'static str {
    match m {
        NoiseMode::Anc => "ANC",
        NoiseMode::Off => "off",
        NoiseMode::Transparency => "transparency",
    }
}

fn noise_opt(m: Option<NoiseMode>) -> String {
    m.map_or("?".into(), |m| noise_name(m).into())
}

fn on_off(v: Option<bool>) -> String {
    match v {
        Some(true) => "on".into(),
        Some(false) => "off".into(),
        None => "?".into(),
    }
}

fn toggle_name(t: Toggle) -> &'static str {
    match t {
        Toggle::GameMode => "Game mode",
        Toggle::Sleep => "Sleep mode",
        Toggle::InEarDetection => "In-ear detect",
    }
}

fn slot_name(s: GestureSlot) -> String {
    let side = match s.side {
        Side::Left => "left",
        Side::Right => "right",
    };
    let action = match s.action {
        TapAction::Single => "single tap",
        TapAction::Double => "double tap",
        TapAction::Triple => "triple tap",
        TapAction::LongPress => "long press",
    };
    format!("{side} {action}")
}

fn function_name(g: GestureFunction) -> String {
    match g {
        GestureFunction::None => "none".into(),
        GestureFunction::PlayPause => "play/pause".into(),
        GestureFunction::Previous => "previous track".into(),
        GestureFunction::Next => "next track".into(),
        GestureFunction::VoiceAssistant => "voice assistant".into(),
        GestureFunction::VolumeUp => "volume up".into(),
        GestureFunction::VolumeDown => "volume down".into(),
        GestureFunction::GameMode => "game mode".into(),
        GestureFunction::NoiseControl => "noise control (cycle)".into(),
        GestureFunction::Unknown(id) => format!("unknown ({id})"),
    }
}
