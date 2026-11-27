//! System tray icon: battery and noise mode at a glance, open/close the window, quit.
//!
//! Linux uses the StatusNotifierItem D-Bus protocol (KDE, Waybar, GNOME with the AppIndicator
//! extension…) through `ksni`. Without a tray host, `Tray::spawn` returns `None` and the app
//! quits when its window closes, as before.

use qbuds_core::NoiseMode;

#[derive(Clone, Copy, Debug)]
pub enum TrayAction {
    /// Left click: show the window if hidden, otherwise close it.
    Toggle,
    Noise(NoiseMode),
    Quit,
}

/// What the tray shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayInfo {
    pub title: String,
    /// One line under the title: battery, or the connection state.
    pub detail: String,
    pub noise: Option<NoiseMode>,
    /// Noise modes to offer; empty when not connected.
    pub noise_modes: Vec<NoiseMode>,
    pub window_open: bool,
}

pub struct Tray {
    #[cfg(target_os = "linux")]
    tx: tokio::sync::mpsc::UnboundedSender<TrayInfo>,
}

impl Tray {
    #[cfg(not(target_os = "linux"))]
    pub fn spawn(_actions: tokio::sync::mpsc::UnboundedSender<TrayAction>) -> Option<Tray> {
        None
    }

    #[cfg(not(target_os = "linux"))]
    pub fn set(&self, _info: TrayInfo) {}
}

pub fn noise_label(m: NoiseMode) -> &'static str {
    match m {
        NoiseMode::Anc => "Noise cancelling",
        NoiseMode::Off => "Off",
        NoiseMode::Transparency => "Transparency",
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::time::Duration;

    use ksni::ToolTip;
    use ksni::blocking::TrayMethods as _;
    use ksni::menu::{MenuItem, RadioGroup, RadioItem, StandardItem};
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    use super::{Tray, TrayAction, TrayInfo, noise_label};

    struct Item {
        info: TrayInfo,
        actions: UnboundedSender<TrayAction>,
        icon: Vec<ksni::Icon>,
    }

    const TRAY_SVG: &[u8] = include_bytes!("../../../assets/icons/qbuds-tray.svg");

    /// The tray icon at the sizes panels ask for, as ARGB32 (network byte order) pixmaps.
    fn render_icon() -> Vec<ksni::Icon> {
        use resvg::{tiny_skia, usvg};
        let Ok(tree) = usvg::Tree::from_data(TRAY_SVG, &usvg::Options::default()) else {
            return Vec::new();
        };
        [16u32, 22, 24, 32, 48, 64]
            .into_iter()
            .filter_map(|size| {
                let mut pixmap = tiny_skia::Pixmap::new(size, size)?;
                let scale = size as f32 / tree.size().width().max(tree.size().height());
                resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
                let data = pixmap
                    .pixels()
                    .iter()
                    .flat_map(|p| {
                        let c = p.demultiply();
                        [c.alpha(), c.red(), c.green(), c.blue()]
                    })
                    .collect();
                Some(ksni::Icon { width: size as i32, height: size as i32, data })
            })
            .collect()
    }

    impl ksni::Tray for Item {
        fn id(&self) -> String {
            "qbuds".into()
        }

        fn title(&self) -> String {
            "QBuds".into()
        }

        fn icon_name(&self) -> String {
            // Only if our own icon failed to render.
            if self.icon.is_empty() { "audio-headphones".into() } else { String::new() }
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }

        fn tool_tip(&self) -> ToolTip {
            ToolTip {
                title: self.info.title.clone(),
                description: self.info.detail.clone(),
                ..Default::default()
            }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            tracing::debug!("tray activate");
            let _ = self.actions.send(TrayAction::Toggle);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let info = &self.info;
            let mut items: Vec<MenuItem<Self>> = vec![
                StandardItem { label: info.title.clone(), enabled: false, ..Default::default() }.into(),
                StandardItem { label: info.detail.clone(), enabled: false, ..Default::default() }.into(),
            ];
            if !info.noise_modes.is_empty() {
                items.push(MenuItem::Separator);
                items.push(
                    RadioGroup {
                        selected: info
                            .noise
                            .and_then(|n| info.noise_modes.iter().position(|m| *m == n))
                            .unwrap_or(usize::MAX),
                        select: Box::new(|this: &mut Self, ix| {
                            if let Some(&m) = this.info.noise_modes.get(ix) {
                                this.info.noise = Some(m);
                                let _ = this.actions.send(TrayAction::Noise(m));
                            }
                        }),
                        options: info
                            .noise_modes
                            .iter()
                            .map(|m| RadioItem { label: noise_label(*m).into(), ..Default::default() })
                            .collect(),
                    }
                    .into(),
                );
            }
            items.push(MenuItem::Separator);
            items.push(
                StandardItem {
                    label: if info.window_open { "Close window" } else { "Open QBuds" }.into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.actions.send(TrayAction::Toggle);
                    }),
                    ..Default::default()
                }
                .into(),
            );
            items.push(
                StandardItem {
                    label: "Quit".into(),
                    icon_name: "application-exit".into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.actions.send(TrayAction::Quit);
                    }),
                    ..Default::default()
                }
                .into(),
            );
            items
        }
    }

    impl Tray {
        pub fn spawn(actions: UnboundedSender<TrayAction>) -> Option<Tray> {
            let (tx, mut rx) = unbounded_channel::<TrayInfo>();
            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            std::thread::Builder::new()
                .name("qbuds-tray".into())
                .spawn(move || {
                    // ksni's blocking API runs its own async-io executor; it must not use Tokio,
                    // which would switch zbus (shared with GPUI) to Tokio mode.
                    let item = Item { info: TrayInfo::default(), actions, icon: render_icon() };
                    let handle = match item.spawn() {
                        Ok(h) => h,
                        Err(e) => {
                            tracing::info!(%e, "no system tray");
                            let _ = ready_tx.send(false);
                            return;
                        }
                    };
                    let _ = ready_tx.send(true);
                    while let Some(info) = rx.blocking_recv() {
                        handle.update(|item| item.info = info);
                    }
                })
                .ok()?;
            ready_rx.recv_timeout(Duration::from_secs(3)).unwrap_or(false).then_some(Tray { tx })
        }

        pub fn set(&self, info: TrayInfo) {
            let _ = self.tx.send(info);
        }
    }
}
