//! The main window.

use gpui_kit::assets::IconName as Ic;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use qbuds_core::model::Model;
use qbuds_core::{
    Battery, DeviceState, EqSetting, GestureFunction, GestureSlot, Level, NoiseMode, Side, TapAction, Toggle,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::backend::{Cmd, Conn, Update};
use crate::hub::Hub;
use crate::tray::noise_label;

const EQ_LABELS: [&str; 10] = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];

type FunctionSelect = SelectState<Vec<SharedString>>;

struct GestureControl {
    slot: GestureSlot,
    select: Entity<FunctionSelect>,
}

pub struct QBuds {
    tx: UnboundedSender<Cmd>,
    conn: Conn,
    state: Option<DeviceState>,
    model: Option<&'static Model>,
    eq_sliders: Vec<Entity<SliderState>>,
    name_input: Entity<InputState>,
    balance: Entity<SliderState>,
    gestures: Vec<GestureControl>,
    _subscriptions: Vec<Subscription>,
}

impl QBuds {
    pub fn new(hub: &Entity<Hub>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tx = hub.read(cx).sender();
        let mut subscriptions = vec![
            cx.observe_window_appearance(window, |_, window, cx| {
                crate::theme::apply(Some(window), cx);
            }),
            cx.subscribe_in(hub, window, |this, _, update: &Update, window, cx| {
                this.apply(update.clone(), window, cx)
            }),
        ];
        let eq_sliders: Vec<_> = (0..10)
            .map(|_| {
                let s = cx.new(|_| SliderState::new().min(-12.).max(12.).step(1.).default_value(0.));
                subscriptions.push(cx.subscribe_in(
                    &s,
                    window,
                    |this: &mut Self, _, ev: &SliderEvent, _, cx| match ev {
                        SliderEvent::Change(_) => cx.notify(),
                        SliderEvent::Release(_) => this.send_custom_eq(cx),
                    },
                ));
                s
            })
            .collect();
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Earbuds name"));
        subscriptions.push(cx.subscribe_in(
            &name_input,
            window,
            |this: &mut Self, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.send_name(cx);
                }
            },
        ));
        let balance = cx.new(|_| SliderState::new().min(0.).max(100.).step(1.).default_value(50.));
        subscriptions.push(cx.subscribe_in(
            &balance,
            window,
            |this: &mut Self, _, ev: &SliderEvent, _, cx| match ev {
                SliderEvent::Change(_) => cx.notify(),
                SliderEvent::Release(_) => this.send_balance(cx),
            },
        ));
        let mut this = QBuds {
            tx,
            conn: Conn::Searching,
            state: None,
            model: None,
            eq_sliders,
            name_input,
            balance,
            gestures: Vec::new(),
            _subscriptions: subscriptions,
        };
        // Catch up with what happened before this window opened.
        let (conn, state) = {
            let hub = hub.read(cx);
            (hub.conn.clone(), hub.state.clone())
        };
        this.apply(Update::Conn(conn), window, cx);
        if let Some(state) = state {
            this.apply(Update::State(state), window, cx);
        }
        this
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    fn apply(&mut self, update: Update, window: &mut Window, cx: &mut Context<Self>) {
        let resync = matches!(update, Update::Resync(_));
        match update {
            Update::Conn(conn) => {
                if let Conn::Connected { model, .. } = &conn {
                    if self.model != Some(*model) {
                        self.model = Some(model);
                        self.build_gestures(model, window, cx);
                    }
                } else {
                    self.state = None;
                }
                self.conn = conn;
            }
            Update::State(state) | Update::Resync(state) => {
                let old = self.state.take().filter(|_| !resync);
                if old.as_ref().map(|s| s.eq) != Some(state.eq)
                    && let Some(eq) = state.eq
                {
                    for (slider, gain) in self.eq_sliders.iter().zip(eq.gains) {
                        slider.update(cx, |s, cx| s.set_value(gain as f32, window, cx));
                    }
                }
                if (old.as_ref().and_then(|s| s.name.clone()) != state.name || old.is_none())
                    && let Some(name) = state.name.clone()
                {
                    self.name_input.update(cx, |s, cx| s.set_value(name, window, cx));
                }
                if (old.as_ref().and_then(|s| s.volume_balance) != state.volume_balance || old.is_none())
                    && let Some(b) = state.volume_balance
                {
                    self.balance.update(cx, |s, cx| s.set_value(b as f32, window, cx));
                }
                for g in &self.gestures {
                    let new = state.gesture(g.slot);
                    if old.as_ref().and_then(|s| s.gesture(g.slot)) != new || old.is_none() {
                        let ix = new.and_then(|f| self.function_index(f)).map(IndexPath::new);
                        g.select.update(cx, |s, cx| s.set_selected_index(ix, window, cx));
                    }
                }
                self.state = Some(state);
            }
            Update::Error(msg) => window.push_notification(Notification::error(msg), cx),
        }
        cx.notify();
    }

    fn functions(&self) -> &'static [GestureFunction] {
        self.model.map_or(&[], |m| m.features.gesture_functions)
    }

    fn function_index(&self, f: GestureFunction) -> Option<usize> {
        // The firmware stores "no action" as 0 or 127; both decode to `None`.
        self.functions().iter().position(|x| *x == f)
    }

    fn build_gestures(&mut self, model: &'static Model, window: &mut Window, cx: &mut Context<Self>) {
        let labels: Vec<SharedString> =
            model.features.gesture_functions.iter().map(|f| function_label(*f).into()).collect();
        self.gestures = model
            .features
            .gesture_slots
            .iter()
            .map(|&slot| {
                let select = cx.new(|cx| SelectState::new(labels.clone(), None, window, cx));
                let sub = cx.subscribe_in(
                    &select,
                    window,
                    move |this: &mut Self, _, ev: &SelectEvent<Vec<SharedString>>, _, cx| {
                        let SelectEvent::Confirm(Some(label)) = ev else { return };
                        let f = this.functions().iter().find(|f| function_label(**f) == label.as_ref());
                        if let Some(&f) = f
                            && this.state.as_ref().and_then(|s| s.gesture(slot)) != Some(f)
                        {
                            this.send(Cmd::SetGesture(slot, f));
                            cx.notify();
                        }
                    },
                );
                self._subscriptions.push(sub);
                GestureControl { slot, select }
            })
            .collect();
    }

    fn send_custom_eq(&mut self, cx: &mut Context<Self>) {
        let mut gains = [0i8; 10];
        for (g, s) in gains.iter_mut().zip(&self.eq_sliders) {
            *g = s.read(cx).value().start().round() as i8;
        }
        if let Some(eq) = self.state.as_mut().and_then(|s| s.eq.as_mut()) {
            if eq.gains == gains && matches!(eq.setting, EqSetting::Custom(_)) {
                return;
            }
            // Show it right away; the device's answer follows.
            eq.setting = EqSetting::Custom(gains);
            eq.gains = gains;
        }
        self.send(Cmd::SetEq(EqSetting::Custom(gains)));
        cx.notify();
    }

    fn send_name(&mut self, cx: &mut Context<Self>) {
        let name = self.name_input.read(cx).value().trim().to_string();
        let current = self.state.as_ref().and_then(|s| s.name.clone());
        if name.is_empty() || current.as_deref() == Some(name.as_str()) {
            return;
        }
        self.send(Cmd::SetName(name));
        cx.notify();
    }

    fn send_balance(&mut self, cx: &mut Context<Self>) {
        let value = self.balance.read(cx).value().start().round().clamp(0., 100.) as u8;
        if let Some(s) = &mut self.state {
            if s.volume_balance == Some(value) {
                return;
            }
            s.volume_balance = Some(value);
        }
        self.send(Cmd::SetBalance(value));
        cx.notify();
    }

    fn set_noise(&mut self, mode: NoiseMode, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.state {
            s.noise_mode = Some(mode);
        }
        self.send(Cmd::SetNoise(mode));
        cx.notify();
    }

    fn set_toggle(&mut self, t: Toggle, on: bool, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.state {
            match t {
                Toggle::GameMode => s.game_mode = Some(on),
                Toggle::Sleep => s.sleep = Some(on),
                Toggle::InEarDetection => s.in_ear_detection = Some(on),
            }
        }
        self.send(Cmd::SetToggle(t, on));
        cx.notify();
    }

    // ---- rendering ----

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (title, subtitle, dot) = match &self.conn {
            Conn::Connected { model, name, demo } => (
                name.clone(),
                if *demo { format!("{} · demo", model.name) } else { model.name.to_string() },
                theme.success,
            ),
            Conn::Connecting { name } => (name.clone(), "Connecting…".into(), theme.warning),
            Conn::Searching => ("QBuds".into(), "Looking for earbuds…".into(), theme.warning),
            Conn::Lost { .. } => ("QBuds".into(), "Not connected".into(), theme.danger),
            Conn::Released => ("QBuds".into(), "Released to phone".into(), theme.muted_foreground),
        };
        h_flex()
            .gap_3()
            .px_5()
            .pt_5()
            .pb_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size_11()
                    .rounded_full()
                    .bg(theme.secondary)
                    .child(Icon::new(Ic::Headphones).size_5()),
            )
            .child(
                v_flex()
                    .flex_1()
                    .overflow_hidden()
                    .child(div().text_lg().font_semibold().truncate().child(title))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(div().size_2().rounded_full().bg(dot))
                            .child(subtitle),
                    ),
            )
    }

    fn render_battery(&self, battery: &Battery, cx: &mut Context<Self>) -> impl IntoElement {
        let cell = |label: &'static str, level: Option<Level>, cx: &mut Context<Self>| {
            let theme = cx.theme();
            let (icon, color) = match level {
                Some(l) if l.charging => (Ic::BatteryCharging, theme.success),
                Some(l) if l.percent <= 15 => (Ic::BatteryLow, theme.danger),
                Some(l) if l.percent <= 50 => (Ic::BatteryMedium, theme.foreground),
                Some(_) => (Ic::BatteryFull, theme.foreground),
                None => (Ic::Battery, theme.muted_foreground),
            };
            v_flex()
                .flex_1()
                .items_center()
                .gap_1()
                .py_3()
                .rounded(theme.radius_lg)
                .bg(theme.secondary)
                .child(Icon::new(icon).size_5().text_color(color))
                .child(
                    div()
                        .text_lg()
                        .font_semibold()
                        .child(level.map_or("–".to_string(), |l| format!("{}%", l.percent))),
                )
                .child(div().text_xs().text_color(theme.muted_foreground).child(label))
        };
        h_flex()
            .gap_2()
            .child(cell("Left", battery.left, cx))
            .child(cell("Right", battery.right, cx))
            .child(cell("Case", battery.case, cx))
    }

    fn render_noise(&self, model: &Model, state: &DeviceState, cx: &mut Context<Self>) -> AnyElement {
        let modes = model.features.noise_modes;
        if modes.is_empty() {
            return div().into_any_element();
        }
        let current = state.noise_mode;
        let group = ButtonGroup::new("noise")
            .w_full()
            .children(modes.iter().map(|&m| {
                Button::new(noise_label(m))
                    .flex_1()
                    .label(noise_label(m))
                    .selected(current == Some(m))
                    .when(current == Some(m), |b| b.primary())
            }))
            .on_click(cx.listener(move |this, ixs: &Vec<usize>, _, cx| {
                if let Some(&ix) = ixs.first()
                    && let Some(&m) = modes.get(ix)
                {
                    this.set_noise(m, cx);
                }
            }));
        section("Noise control", cx).child(group).into_any_element()
    }

    fn render_eq(&self, model: &Model, state: &DeviceState, cx: &mut Context<Self>) -> AnyElement {
        let f = &model.features;
        let Some(eq) = state.eq else { return div().into_any_element() };
        let custom = matches!(eq.setting, EqSetting::Custom(_));
        let presets = h_flex()
            .flex_wrap()
            .gap_2()
            .children(f.eq_presets.iter().map(|p| {
                let selected = eq.setting == EqSetting::Preset(p.id);
                let id = p.id;
                Button::new(("preset", id as usize))
                    .small()
                    .label(p.label)
                    .when(selected, |b| b.primary())
                    .when(!selected, |b| b.outline())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send(Cmd::SetEq(EqSetting::Preset(id)));
                        if let Some(eq) = this.state.as_mut().and_then(|s| s.eq.as_mut()) {
                            eq.setting = EqSetting::Preset(id);
                        }
                        cx.notify();
                    }))
            }))
            .when(f.custom_eq, |row| {
                row.child(
                    Button::new("preset-custom")
                        .small()
                        .label("Custom")
                        .when(custom, |b| b.primary())
                        .when(!custom, |b| b.outline())
                        .on_click(cx.listener(|this, _, _, cx| this.send_custom_eq(cx))),
                )
            });

        let theme = cx.theme();
        let bands =
            h_flex().justify_between().pt_2().children(self.eq_sliders.iter().enumerate().map(|(i, s)| {
                let value = s.read(cx).value().start().round() as i8;
                v_flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_xs().font_medium().child(format!("{value:+}")))
                    .child(
                        // The slider grows along the parent's main axis; give it a fixed-height row.
                        div()
                            .flex()
                            .h(px(150.))
                            .child(Slider::new(s).vertical().h_full().disabled(!f.custom_eq)),
                    )
                    .child(div().text_xs().text_color(theme.muted_foreground).child(EQ_LABELS[i]))
            }));

        section("Equalizer", cx)
            .child(presets)
            .child(bands)
            .when(f.custom_eq, |s| {
                s.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Drag a band to make your own curve (dB)."),
                )
            })
            .into_any_element()
    }

    fn render_toggles(&self, model: &Model, state: &DeviceState, cx: &mut Context<Self>) -> AnyElement {
        let toggles = model.features.toggles;
        if toggles.is_empty() {
            return div().into_any_element();
        }
        let muted = cx.theme().muted_foreground;
        let rows: Vec<_> = toggles
            .iter()
            .map(|&t| {
                let (title, hint) = toggle_text(t);
                let on = state.toggle(t).unwrap_or(false);
                h_flex()
                    .gap_3()
                    .py_1()
                    .child(
                        v_flex()
                            .flex_1()
                            .child(div().text_sm().font_medium().child(title))
                            .child(div().text_xs().text_color(muted).child(hint)),
                    )
                    .child(
                        Switch::new(toggle_id(t))
                            .checked(on)
                            .on_click(cx.listener(move |this, on: &bool, _, cx| this.set_toggle(t, *on, cx))),
                    )
            })
            .collect();
        section("Modes", cx).children(rows).into_any_element()
    }

    fn render_device(&self, model: &Model, state: &DeviceState, cx: &mut Context<Self>) -> AnyElement {
        let f = &model.features;
        let can_rename = f.rename_max_bytes.is_some() && state.name.is_some();
        let balance = state.volume_balance.filter(|_| f.volume_balance);
        if !can_rename && balance.is_none() {
            return div().into_any_element();
        }
        let muted = cx.theme().muted_foreground;
        let mut section = section("Earbuds", cx);
        if can_rename {
            section = section.child(
                v_flex()
                    .gap_2()
                    .child(div().text_sm().font_medium().child("Name"))
                    .child(
                        h_flex().gap_2().child(div().flex_1().child(Input::new(&self.name_input))).child(
                            Button::new("rename")
                                .outline()
                                .label("Rename")
                                .on_click(cx.listener(|this, _, _, cx| this.send_name(cx))),
                        ),
                    )
                    .child(div().text_xs().text_color(muted).child(
                        "Shown when pairing. Both earbuds must be out of the case; devices that \
                         already know them may keep the old name until they pair again.",
                    )),
            );
        }
        if balance.is_some() {
            let value = self.balance.read(cx).value().start().round() as i32;
            let label = match value {
                50 => "Centre".to_string(),
                v if v < 50 => format!("Left +{}", 50 - v),
                v => format!("Right +{}", v - 50),
            };
            section = section.child(
                v_flex()
                    .gap_2()
                    .pt_2()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(div().text_sm().font_medium().child("Balance"))
                            .child(div().text_xs().text_color(muted).child(label)),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().text_xs().text_color(muted).child("L"))
                            .child(div().flex_1().child(Slider::new(&self.balance)))
                            .child(div().text_xs().text_color(muted).child("R")),
                    ),
            );
        }
        section.into_any_element()
    }

    fn render_app_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        if !crate::autostart::supported() {
            return div().into_any_element();
        }
        let muted = cx.theme().muted_foreground;
        section("App", cx)
            .child(
                h_flex()
                    .gap_3()
                    .py_1()
                    .child(
                        v_flex()
                            .flex_1()
                            .child(div().text_sm().font_medium().child("Start with the system"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("Opens QBuds in the tray when you log in."),
                            ),
                    )
                    .child(Switch::new("autostart").checked(crate::autostart::enabled()).on_click(
                        cx.listener(|_, on: &bool, window, cx| {
                            if let Err(e) = crate::autostart::set(*on) {
                                window.push_notification(
                                    Notification::error(format!("Could not change autostart: {e}")),
                                    cx,
                                );
                            }
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
    }

    fn render_gestures(&self, model: &Model, state: &DeviceState, cx: &mut Context<Self>) -> AnyElement {
        let f = &model.features;
        if f.gesture_slots.is_empty() && f.fixed_gesture_slots.is_empty() {
            return div().into_any_element();
        }
        let muted = cx.theme().muted_foreground;
        let mut actions: Vec<TapAction> = Vec::new();
        for s in f.gesture_slots.iter().chain(f.fixed_gesture_slots) {
            if !actions.contains(&s.action) {
                actions.push(s.action);
            }
        }
        let cell = |slot: GestureSlot| -> AnyElement {
            if let Some(g) = self.gestures.iter().find(|g| g.slot == slot) {
                let unknown = match state.gesture(slot) {
                    Some(func) if self.function_index(func).is_none() => Some(function_label(func)),
                    _ => None,
                };
                Select::new(&g.select)
                    .small()
                    .w_full()
                    .placeholder(SharedString::from(unknown.unwrap_or_else(|| "–".into())))
                    .into_any_element()
            } else if f.fixed_gesture_slots.contains(&slot) {
                h_flex()
                    .gap_1()
                    .h_7()
                    .px_2()
                    .text_sm()
                    .text_color(muted)
                    .child(Icon::new(Ic::Lock).size_3())
                    .child(state.gesture(slot).map_or("–".into(), function_label))
                    .into_any_element()
            } else {
                div().into_any_element()
            }
        };
        let header = h_flex()
            .gap_2()
            .text_xs()
            .text_color(muted)
            .child(div().w(px(84.)))
            .child(div().flex_1().child("Left"))
            .child(div().flex_1().child("Right"));
        let rows: Vec<_> = actions
            .iter()
            .map(|&a| {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(px(84.)).text_sm().child(action_label(a)))
                    .child(div().flex_1().min_w_0().child(cell(GestureSlot::new(Side::Left, a))))
                    .child(div().flex_1().min_w_0().child(cell(GestureSlot::new(Side::Right, a))))
            })
            .collect();
        let note = (!f.fixed_gesture_slots.is_empty())
            .then(|| div().text_xs().text_color(muted).child("Locked gestures are fixed in the firmware."));
        section("Touch controls", cx).child(header).children(rows).children(note).into_any_element()
    }

    fn render_footer(&self, demo: bool, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_2()
            .px_5()
            .py_3()
            .child(
                Button::new("refresh")
                    .ghost()
                    .small()
                    .icon(Ic::RefreshCw)
                    .label("Refresh")
                    .on_click(cx.listener(|this, _, _, _| this.send(Cmd::Refresh))),
            )
            .child(div().flex_1())
            .when(!demo, |row| {
                row.child(
                    Button::new("release")
                        .outline()
                        .small()
                        .icon(Ic::Smartphone)
                        .label("Hand over to phone")
                        .tooltip(
                            "Disconnect the control link so the QCY app can connect. Audio keeps playing.",
                        )
                        .on_click(cx.listener(|this, _, _, _| this.send(Cmd::Release))),
                )
            })
    }

    fn render_waiting(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (icon, busy, title, body, action): (Ic, bool, String, String, Option<&str>) = match &self.conn {
            Conn::Searching => (
                Ic::BluetoothSearching,
                true,
                "Looking for your earbuds".into(),
                "Take both earbuds out of the case (one alone is not enough). They need to be paired with this computer.".into(),
                None,
            ),
            Conn::Connecting { name } => {
                (Ic::Bluetooth, true, format!("Connecting to {name}"), String::new(), None)
            }
            Conn::Lost { reason } => (
                Ic::BluetoothOff,
                false,
                "Earbuds not connected".into(),
                format!("{reason} Trying again shortly."),
                Some("Try now"),
            ),
            Conn::Released => (
                Ic::Smartphone,
                false,
                "Handed over to the phone".into(),
                "The QCY app can connect now. Close it before connecting here again.".into(),
                Some("Connect"),
            ),
            Conn::Connected { .. } => (Ic::Bluetooth, true, "Reading settings…".into(), String::new(), None),
        };
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_3()
            .px_8()
            .child(Icon::new(icon).size_10().text_color(theme.muted_foreground))
            .child(div().text_lg().font_semibold().text_center().child(title))
            .when(!body.is_empty(), |c| {
                c.child(div().text_sm().text_center().text_color(theme.muted_foreground).child(body))
            })
            .when(busy, |c| c.child(Spinner::new()))
            .children(action.map(|label| {
                Button::new("connect")
                    .primary()
                    .label(label)
                    .on_click(cx.listener(|this, _, _, _| this.send(Cmd::Connect)))
            }))
    }
}

/// From this window width on, the sections are laid out in two columns.
const WIDE_FROM: f32 = 1080.;
/// Content width: one column, two columns.
const NARROW_MAX: f32 = 760.;
const WIDE_MAX: f32 = 1320.;

impl Render for QBuds {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = window.viewport_size().width >= px(WIDE_FROM);
        let max_w = px(if wide { WIDE_MAX } else { NARROW_MAX });
        let theme = cx.theme();
        let root = v_flex().size_full().bg(theme.background).text_color(theme.foreground);
        let root = root.child(div().w_full().max_w(max_w).mx_auto().child(self.render_header(cx)));
        let (Conn::Connected { demo, .. }, Some(model), Some(state)) =
            (&self.conn, self.model, self.state.clone())
        else {
            return root.child(self.render_waiting(cx));
        };
        let demo = *demo;
        let column = || v_flex().gap_3().min_w_0();
        let content = if wide {
            // The equalizer and touch controls are the tallest sections; they get a column of
            // their own so both columns end up about the same height.
            h_flex()
                .items_start()
                .gap_3()
                .child(
                    column()
                        .flex_1()
                        .child(self.render_battery(&state.battery, cx))
                        .child(self.render_noise(model, &state, cx))
                        .child(self.render_toggles(model, &state, cx))
                        .child(self.render_device(model, &state, cx))
                        .child(self.render_app_settings(cx)),
                )
                .child(
                    column()
                        .flex_1()
                        .child(self.render_eq(model, &state, cx))
                        .child(self.render_gestures(model, &state, cx)),
                )
                .into_any_element()
        } else {
            column()
                .child(self.render_battery(&state.battery, cx))
                .child(self.render_noise(model, &state, cx))
                .child(self.render_eq(model, &state, cx))
                .child(self.render_toggles(model, &state, cx))
                .child(self.render_gestures(model, &state, cx))
                .child(self.render_device(model, &state, cx))
                .child(self.render_app_settings(cx))
                .into_any_element()
        };
        root.child(
            div()
                .id("content")
                .flex_1()
                .overflow_y_scroll()
                .child(div().w_full().max_w(max_w).mx_auto().px_5().pb_5().child(content)),
        )
        .child(
            div()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(div().w_full().max_w(max_w).mx_auto().child(self.render_footer(demo, cx))),
        )
    }
}

fn section(title: &'static str, cx: &mut Context<QBuds>) -> Div {
    let theme = cx.theme();
    v_flex()
        .gap_3()
        .p_4()
        .rounded(theme.radius_lg)
        .bg(theme.group_box)
        .border_1()
        .border_color(theme.border)
        .child(div().text_sm().font_semibold().child(title))
}

fn toggle_text(t: Toggle) -> (&'static str, &'static str) {
    match t {
        Toggle::GameMode => ("Game mode", "Lower audio latency for games and video."),
        Toggle::Sleep => ("Sleep mode", "Ignores touches and lowers prompts while you sleep."),
        Toggle::InEarDetection => ("In-ear detection", "Pause when you take an earbud out."),
    }
}

fn toggle_id(t: Toggle) -> &'static str {
    match t {
        Toggle::GameMode => "toggle-game",
        Toggle::Sleep => "toggle-sleep",
        Toggle::InEarDetection => "toggle-in-ear",
    }
}

fn action_label(a: TapAction) -> &'static str {
    match a {
        TapAction::Single => "Single tap",
        TapAction::Double => "Double tap",
        TapAction::Triple => "Triple tap",
        TapAction::LongPress => "Long press",
    }
}

fn function_label(f: GestureFunction) -> String {
    match f {
        GestureFunction::None => "No action".into(),
        GestureFunction::PlayPause => "Play / pause".into(),
        GestureFunction::Previous => "Previous track".into(),
        GestureFunction::Next => "Next track".into(),
        GestureFunction::VoiceAssistant => "Voice assistant".into(),
        GestureFunction::VolumeUp => "Volume up".into(),
        GestureFunction::VolumeDown => "Volume down".into(),
        GestureFunction::GameMode => "Game mode".into(),
        GestureFunction::NoiseControl => "Noise control".into(),
        GestureFunction::Unknown(id) => format!("Unknown ({id})"),
    }
}
