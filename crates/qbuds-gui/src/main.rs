//! QBuds desktop app.
//!
//! `qbuds-gui --demo` runs against a simulated QCY T13 ANC, no hardware needed.

// No console window behind the app in Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod assets;
mod autostart;
mod backend;
mod hub;
mod theme;
mod tray;

use gpui_kit::*;
use qbuds_core::Level;

use crate::app::QBuds;
use crate::backend::{Backend, Cmd, Conn};
use crate::hub::Hub;
use crate::tray::{Tray, TrayAction, TrayInfo};

/// Things the whole app reaches for: the connection and, if there is one, the tray icon.
struct Shell {
    hub: Entity<Hub>,
    tray: Option<Tray>,
}

impl Global for Shell {}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();
    let args: Vec<String> = std::env::args().collect();
    let demo = args.iter().any(|a| a == "--demo");
    // Start hidden in the tray (e.g. on login); ignored when there is no tray.
    let hidden = args.iter().any(|a| a == "--hidden");
    let backend = Backend::spawn(demo);

    gpui_kit::application().with_assets(assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        theme::init(cx);

        let hub = cx.new(|cx| Hub::new(backend, cx));
        let (actions_tx, mut actions) = tokio::sync::mpsc::unbounded_channel();
        let tray = Tray::spawn(actions_tx);
        let has_tray = tray.is_some();
        if has_tray {
            // Keep running in the tray when the window closes; quit from the tray menu.
            cx.set_quit_mode(QuitMode::Explicit);
        }
        cx.set_global(Shell { hub: hub.clone(), tray });
        cx.observe(&hub, |_, cx| sync_tray(cx)).detach();
        cx.spawn(async move |cx| {
            while let Some(action) = actions.recv().await {
                cx.update(|cx| on_tray_action(action, cx));
            }
        })
        .detach();

        if !(hidden && has_tray) {
            open_main_window(cx);
        }
        sync_tray(cx);

        // Leave the earbuds as we found them: release the control link qbuds opened.
        let tx = hub.read(cx).sender();
        cx.on_app_quit(move |_| {
            let (done_tx, done_rx) = tokio::sync::oneshot::channel();
            let _ = tx.send(Cmd::Quit(done_tx));
            // GPUI caps how long quit handlers may take.
            async move {
                let _ = done_rx.await;
            }
        })
        .detach();
        cx.on_window_closed(move |cx, _| {
            if cx.windows().is_empty() && !has_tray {
                cx.quit();
            }
            sync_tray(cx);
        })
        .detach();
    });
}

fn open_main_window(cx: &mut App) {
    let hub = cx.global::<Shell>().hub.clone();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(480.), px(900.)), cx))),
        window_min_size: Some(size(px(400.), px(560.))),
        titlebar: Some(TitlebarOptions { title: Some("QBuds".into()), ..Default::default() }),
        app_id: Some("io.github.qbuds".into()),
        ..Default::default()
    };
    if let Err(e) = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| QBuds::new(&hub, window, cx)))
    {
        tracing::error!(%e, "could not open the window");
    }
}

fn on_tray_action(action: TrayAction, cx: &mut App) {
    tracing::debug!(?action, "tray");
    match action {
        TrayAction::Toggle => {
            let windows = cx.windows();
            if windows.is_empty() {
                open_main_window(cx);
            } else {
                for w in windows {
                    let _ = w.update(cx, |_, window, _| window.remove_window());
                }
            }
            sync_tray(cx);
        }
        TrayAction::Noise(mode) => cx.global::<Shell>().hub.read(cx).send(Cmd::SetNoise(mode)),
        TrayAction::Quit => cx.quit(),
    }
}

/// Push the current connection state to the tray icon.
fn sync_tray(cx: &mut App) {
    let shell = cx.global::<Shell>();
    let Some(tray) = &shell.tray else { return };
    let hub = shell.hub.read(cx);
    let mut info = TrayInfo { window_open: !cx.windows().is_empty(), ..Default::default() };
    match &hub.conn {
        Conn::Connected { model, name, demo } => {
            info.title = if *demo { format!("{name} (demo)") } else { name.clone() };
            if let Some(state) = &hub.state {
                let b = &state.battery;
                info.detail = [("L", b.left), ("R", b.right), ("Case", b.case)]
                    .iter()
                    .filter_map(|(k, l)| {
                        l.map(|l: Level| format!("{k} {}%{}", l.percent, if l.charging { "⚡" } else { "" }))
                    })
                    .collect::<Vec<_>>()
                    .join("  ");
                info.noise = state.noise_mode;
            }
            info.noise_modes = model.features.noise_modes.to_vec();
        }
        Conn::Searching => (info.title, info.detail) = ("QBuds".into(), "Looking for your earbuds…".into()),
        Conn::Connecting { name } => (info.title, info.detail) = (name.clone(), "Connecting…".into()),
        Conn::Lost { reason } => (info.title, info.detail) = ("QBuds".into(), reason.clone()),
        Conn::Released => (info.title, info.detail) = ("QBuds".into(), "Handed over to the phone".into()),
    }
    tray.set(info);
}
