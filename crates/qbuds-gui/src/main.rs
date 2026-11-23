//! QBuds desktop app.
//!
//! `qbuds-gui --demo` runs against a simulated QCY T13 ANC, no hardware needed.

mod app;
mod assets;
mod backend;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

use crate::app::QBuds;
use crate::backend::{Backend, Cmd};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();
    let demo = std::env::args().any(|a| a == "--demo");
    let backend = Backend::spawn(demo);

    gpui_kit::application().with_assets(assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        Theme::sync_system_appearance(None, cx);
        if std::env::var("QBUDS_THEME").is_ok_and(|t| t == "dark") {
            Theme::change(ThemeMode::Dark, None, cx);
        }

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(480.), px(900.)), cx))),
            window_min_size: Some(size(px(400.), px(560.))),
            titlebar: Some(TitlebarOptions { title: Some("QBuds".into()), ..Default::default() }),
            app_id: Some("io.github.qbuds".into()),
            ..Default::default()
        };
        let (_, view) =
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| QBuds::new(backend, window, cx)))
                .expect("open window");

        // Leave the earbuds as we found them: release the control link qbuds opened.
        let tx = view.read(cx).sender();
        cx.on_app_quit(move |_| {
            let (done_tx, done_rx) = tokio::sync::oneshot::channel();
            let _ = tx.send(Cmd::Quit(done_tx));
            // GPUI caps how long quit handlers may take.
            async move {
                let _ = done_rx.await;
            }
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}
