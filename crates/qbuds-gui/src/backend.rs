//! Device worker: owns the Bluetooth connection on its own Tokio thread and talks to the UI
//! through channels. The UI sends [`Cmd`]s and renders the [`Update`]s it gets back.

use std::time::Duration;

use qbuds_core::model::{Identified, Model};
use qbuds_core::{
    DeviceEvent, DeviceState, Driver, EqSetting, GestureFunction, GestureSlot, NoiseMode, Toggle,
};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until};

/// How often battery, noise mode and game mode are re-read (the buds do not report them).
const LIVE_POLL: Duration = Duration::from_secs(2);
/// Full re-read, to catch changes made elsewhere (phone app, CLI) the device does not announce.
const FULL_POLL: Duration = Duration::from_secs(15);
/// Wait before searching again after the earbuds went away.
const RETRY: Duration = Duration::from_secs(5);
/// Consecutive failed polls before the link is considered lost.
const MAX_POLL_FAILURES: u32 = 3;

pub enum Cmd {
    Connect,
    /// Hand the control link back to the phone app.
    Release,
    Refresh,
    SetNoise(NoiseMode),
    SetEq(EqSetting),
    SetToggle(Toggle, bool),
    SetGesture(GestureSlot, GestureFunction),
    SetName(String),
    SetBalance(u8),
    /// Release the link if we opened it, then stop.
    Quit(oneshot::Sender<()>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Conn {
    Searching,
    Connecting {
        name: String,
    },
    Connected {
        model: &'static Model,
        name: String,
        demo: bool,
    },
    /// Nothing found or the link dropped; retrying on its own.
    Lost {
        reason: String,
    },
    /// The user handed the link to the phone; waits for [`Cmd::Connect`].
    Released,
}

#[derive(Clone, Debug)]
pub enum Update {
    Conn(Conn),
    State(DeviceState),
    /// A command failed. The `Resync` that follows shows what the device really has.
    Error(String),
    /// The device state after a failed write: controls must drop whatever the user picked.
    Resync(DeviceState),
}

pub struct Backend {
    pub tx: mpsc::UnboundedSender<Cmd>,
    pub rx: mpsc::UnboundedReceiver<Update>,
}

impl Backend {
    pub fn spawn(demo: bool) -> Backend {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (up_tx, up_rx) = mpsc::unbounded_channel();
        std::thread::Builder::new()
            .name("qbuds-device".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("tokio runtime");
                rt.block_on(Worker::new(demo, up_tx).run(cmd_rx));
            })
            .expect("spawn device thread");
        Backend { tx: cmd_tx, rx: up_rx }
    }
}

struct Worker {
    demo: bool,
    up: mpsc::UnboundedSender<Update>,
    driver: Option<Box<dyn Driver>>,
    events: Option<broadcast::Receiver<DeviceEvent>>,
    state: DeviceState,
    /// Where to search again; `None` while connected or released.
    retry_at: Option<Instant>,
    poll_failures: u32,
    #[cfg(target_os = "linux")]
    linux: linux::Linux,
    _sim: Option<qbuds_core::sim::SimHandle>,
}

impl Worker {
    fn new(demo: bool, up: mpsc::UnboundedSender<Update>) -> Self {
        Worker {
            demo,
            up,
            driver: None,
            events: None,
            state: DeviceState::default(),
            retry_at: Some(Instant::now()),
            poll_failures: 0,
            #[cfg(target_os = "linux")]
            linux: linux::Linux::default(),
            _sim: None,
        }
    }

    fn send(&self, u: Update) {
        let _ = self.up.send(u);
    }

    async fn run(mut self, mut cmds: mpsc::UnboundedReceiver<Cmd>) {
        let mut live = interval(LIVE_POLL);
        live.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut full = interval(FULL_POLL);
        full.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let retry_at = self.retry_at;
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    Some(Cmd::Quit(done)) => {
                        self.disconnect(OnDrop::IfOpened).await;
                        let _ = done.send(());
                        return;
                    }
                    Some(cmd) => self.handle(cmd).await,
                    None => {
                        self.disconnect(OnDrop::IfOpened).await;
                        return;
                    }
                },
                ev = next_event(&mut self.events) => match ev {
                    Some(DeviceEvent::Changed) => self.refresh().await,
                    Some(DeviceEvent::Disconnected) | None => self.lost("The earbuds disconnected.").await,
                },
                _ = live.tick(), if self.driver.is_some() => self.poll_live().await,
                _ = full.tick(), if self.driver.is_some() => self.refresh().await,
                _ = sleep_until(retry_at.unwrap_or_else(Instant::now)), if retry_at.is_some() => {
                    self.connect().await;
                }
            }
        }
    }

    async fn handle(&mut self, cmd: Cmd) {
        let Some(driver) = self.driver.as_deref() else {
            match cmd {
                Cmd::Connect => self.connect().await,
                Cmd::Release => {
                    self.retry_at = None;
                    self.send(Update::Conn(Conn::Released));
                }
                _ => self.send(Update::Error("Not connected.".into())),
            }
            return;
        };
        let result = match cmd {
            Cmd::Connect | Cmd::Refresh => {
                self.refresh().await;
                return;
            }
            Cmd::Release => {
                self.disconnect(OnDrop::Always).await;
                self.send(Update::Conn(Conn::Released));
                return;
            }
            Cmd::SetNoise(m) => driver.set_noise_mode(m).await,
            Cmd::SetEq(eq) => driver.set_eq(eq).await,
            Cmd::SetToggle(t, on) => driver.set_toggle(t, on).await,
            Cmd::SetGesture(slot, f) => driver.set_gesture(slot, f).await,
            Cmd::SetName(name) => driver.set_name(&name).await,
            Cmd::SetBalance(v) => driver.set_volume_balance(v).await,
            Cmd::Quit(_) => unreachable!("handled by run"),
        };
        if let Err(e) = result {
            self.send(Update::Error(format!("The earbuds did not accept the change: {e}")));
            self.resync().await;
        } else {
            self.refresh().await;
        }
    }

    async fn connect(&mut self) {
        self.retry_at = None;
        self.send(Update::Conn(Conn::Searching));
        let result = if self.demo { self.open_demo().await } else { self.open_real().await };
        match result {
            Ok((driver, name)) => {
                self.events = Some(driver.subscribe());
                let model = driver.model();
                self.driver = Some(driver);
                self.poll_failures = 0;
                self.send(Update::Conn(Conn::Connected { model, name, demo: self.demo }));
                self.refresh().await;
            }
            Err(reason) => {
                self.retry_at = Some(Instant::now() + RETRY);
                self.send(Update::Conn(Conn::Lost { reason }));
            }
        }
    }

    async fn open_demo(&mut self) -> Result<(Box<dyn Driver>, String), String> {
        let (link, sim) = qbuds_core::sim::t13();
        self._sim = Some(sim);
        let model = &qbuds_core::model::T13_ANC;
        let driver = qbuds_core::connect(model, link).await.map_err(|e| e.to_string())?;
        Ok((driver, model.name.into()))
    }

    #[cfg(target_os = "linux")]
    async fn open_real(&mut self) -> Result<(Box<dyn Driver>, String), String> {
        let found = self.linux.find().await?;
        let model = match found.identified {
            Identified::Known(m) | Identified::Generic(m) => m,
            Identified::UnsupportedFamily(_) | Identified::Unknown => {
                return Err(format!(
                    "{} is not supported yet.",
                    found.name.as_deref().unwrap_or("This QCY model")
                ));
            }
        };
        let name = found.name.clone().unwrap_or_else(|| model.name.into());
        self.send(Update::Conn(Conn::Connecting { name: name.clone() }));
        let link = self.linux.open(&found).await?;
        match qbuds_core::connect(model, link).await {
            Ok(d) => Ok((d, name)),
            Err(e) => {
                self.linux.release(false).await;
                Err(format!("Could not talk to the earbuds: {e}"))
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    async fn open_real(&mut self) -> Result<(Box<dyn Driver>, String), String> {
        Err("Bluetooth is not supported on this platform yet. Try --demo.".into())
    }

    async fn refresh(&mut self) {
        let Some(driver) = self.driver.as_deref() else { return };
        match driver.refresh().await {
            Ok(s) => {
                self.poll_failures = 0;
                if s != self.state {
                    self.state = s.clone();
                    self.send(Update::State(s));
                }
            }
            Err(e) => tracing::warn!(%e, "refresh failed"),
        }
    }

    /// Re-read everything and make the UI show it even if nothing changed.
    async fn resync(&mut self) {
        let Some(driver) = self.driver.as_deref() else { return };
        match driver.refresh().await {
            Ok(s) => {
                self.state = s.clone();
                self.send(Update::Resync(s));
            }
            Err(e) => tracing::warn!(%e, "resync failed"),
        }
    }

    async fn poll_live(&mut self) {
        let Some(driver) = self.driver.as_deref() else { return };
        match driver.refresh_live().await {
            Ok(live) => {
                self.poll_failures = 0;
                let merged = DeviceState {
                    battery: live.battery,
                    noise_mode: live.noise_mode.or(self.state.noise_mode),
                    game_mode: live.game_mode.or(self.state.game_mode),
                    ..self.state.clone()
                };
                if merged != self.state {
                    self.state = merged.clone();
                    self.send(Update::State(merged));
                }
            }
            Err(e) => {
                self.poll_failures += 1;
                tracing::debug!(%e, failures = self.poll_failures, "live poll failed");
                if self.poll_failures >= MAX_POLL_FAILURES {
                    self.lost("The earbuds stopped answering.").await;
                }
            }
        }
    }

    async fn lost(&mut self, reason: &str) {
        self.disconnect(OnDrop::No).await;
        self.retry_at = Some(Instant::now() + RETRY);
        self.send(Update::Conn(Conn::Lost { reason: reason.into() }));
    }

    /// Drop the driver and, depending on `link`, the BLE link too.
    async fn disconnect(&mut self, link: OnDrop) {
        self.driver = None;
        self.events = None;
        self._sim = None;
        #[cfg(target_os = "linux")]
        if !self.demo {
            match link {
                OnDrop::No => self.linux.forget(),
                OnDrop::IfOpened => self.linux.release(false).await,
                OnDrop::Always => self.linux.release(true).await,
            }
        }
        let _ = link;
    }
}

/// What to do with the BLE link when dropping the driver.
#[derive(Clone, Copy)]
enum OnDrop {
    /// Leave it (it is already gone).
    No,
    /// Release it only if qbuds opened it (on quit: leave things as found).
    IfOpened,
    /// Release it (the user asked to hand it to the phone).
    Always,
}

async fn next_event(events: &mut Option<broadcast::Receiver<DeviceEvent>>) -> Option<DeviceEvent> {
    let Some(rx) = events else { return std::future::pending().await };
    loop {
        match rx.recv().await {
            Ok(ev) => return Some(ev),
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => return None,
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::time::Duration;

    use qbuds_bluez::{Bluez, BtAddress, Found};
    use qbuds_core::transport::Link;

    const SCAN_FOR: Duration = Duration::from_secs(10);

    #[derive(Default)]
    pub struct Linux {
        bluez: Option<Bluez>,
        /// The current link, and whether qbuds opened it.
        current: Option<(BtAddress, bool)>,
    }

    impl Linux {
        async fn bluez(&mut self) -> Result<&Bluez, String> {
            if self.bluez.is_none() {
                let b = Bluez::new().await.map_err(|e| format!("Bluetooth is not available: {e}"))?;
                self.bluez = Some(b);
            }
            Ok(self.bluez.as_ref().expect("just set"))
        }

        pub async fn find(&mut self) -> Result<Found, String> {
            let bluez = self.bluez().await?;
            match bluez.find(None, SCAN_FOR).await {
                Ok(Some(f)) => Ok(f),
                Ok(None) => Err("No QCY earbuds found. Close the QCY phone app and take both earbuds \
                                 out of the case."
                    .into()),
                Err(e) => Err(e.to_string()),
            }
        }

        pub async fn open(&mut self, found: &Found) -> Result<Link, String> {
            let bluez = self.bluez().await?;
            let link = bluez
                .open(found.address)
                .await
                .map_err(|e| format!("Could not connect: {e}. Is the QCY phone app holding the earbuds?"))?;
            self.current = Some((found.address, !found.connected));
            Ok(link)
        }

        pub fn forget(&mut self) {
            self.current = None;
        }

        /// Disconnect the BLE link: always with `force`, else only if qbuds opened it.
        pub async fn release(&mut self, force: bool) {
            let Some((addr, opened)) = self.current.take() else { return };
            if !(force || opened) {
                return;
            }
            if let Some(b) = &self.bluez
                && let Err(e) = b.release(addr).await
            {
                tracing::warn!(%e, "could not release the BLE link");
            }
        }
    }
}
