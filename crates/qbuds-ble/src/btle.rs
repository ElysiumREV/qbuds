//! `btleplug` backend (WinRT on Windows). Mirrors `qbuds-bluez` so callers do not care.

use std::sync::Arc;
use std::time::Duration;

use btleplug::api::{BDAddr, Central, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures_util::StreamExt;
use qbuds_core::model::identify_by_name;
use qbuds_core::transport::{BoxFuture, Link, Transport};
use qbuds_core::{Identified, identify};
use qbuds_proto::{jieli, qcy};
use tokio::sync::mpsc;
use uuid::Uuid;

pub type BtAddress = BDAddr;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Bluetooth: {0}")]
    Ble(#[from] btleplug::Error),
    #[error("no Bluetooth adapter")]
    NoAdapter,
    #[error("{0} was not found")]
    NotFound(BDAddr),
    #[error("{0} does not expose the QCY control service")]
    NoControlService(BDAddr),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// A QCY device seen by the adapter.
#[derive(Debug, Clone)]
pub struct Found {
    /// BLE (control) address. Different from the audio address.
    pub address: BDAddr,
    pub name: Option<String>,
    /// Last advertisement, if the OS still has it.
    pub advert: Option<qcy::Advert>,
    pub identified: Identified,
    pub rssi: Option<i16>,
    pub connected: bool,
}

pub struct Ble {
    adapter: Adapter,
    _manager: Manager,
}

fn uuid(s: &str) -> Uuid {
    s.parse().expect("valid uuid")
}

impl Ble {
    pub async fn new() -> Result<Self> {
        let manager = Manager::new().await?;
        let adapter = manager.adapters().await?.into_iter().next().ok_or(Error::NoAdapter)?;
        Ok(Ble { adapter, _manager: manager })
    }

    /// Devices seen so far, plus anything discovered during `duration` (zero = cache only).
    pub async fn scan(&self, duration: Duration) -> Result<Vec<Found>> {
        self.scan_inner(duration, false).await
    }

    /// With `early`, scanning stops as soon as a QCY advertisement is seen.
    async fn scan_inner(&self, duration: Duration, early: bool) -> Result<Vec<Found>> {
        if !duration.is_zero() {
            self.adapter.start_scan(ScanFilter::default()).await?;
            let deadline = tokio::time::Instant::now() + duration;
            while tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(500)).await;
                if early && self.seen_advert().await {
                    break;
                }
            }
            if let Err(e) = self.adapter.stop_scan().await {
                tracing::debug!(%e, "stop_scan");
            }
        }
        let mut found = Vec::new();
        for p in self.adapter.peripherals().await? {
            match inspect(&p).await {
                Ok(Some(f)) => found.push(f),
                Ok(None) => {}
                Err(e) => tracing::debug!(addr = %p.address(), %e, "skipping device"),
            }
        }
        found.sort_by_key(|f| (!f.connected, f.identified.model().is_none(), f.address));
        Ok(found)
    }

    async fn seen_advert(&self) -> bool {
        for p in self.adapter.peripherals().await.unwrap_or_default() {
            if let Ok(Some(f)) = inspect(&p).await
                && f.advert.is_some()
            {
                return true;
            }
        }
        false
    }

    /// The earbuds to talk to: `address` if given, else the best known device, else the first one
    /// that shows up within `scan_for`. `None` if nothing was found.
    pub async fn find(&self, address: Option<BDAddr>, scan_for: Duration) -> Result<Option<Found>> {
        if let Some(addr) = address {
            if let Some(f) = self.inspect(addr).await.ok().flatten() {
                return Ok(Some(f));
            }
            let list = self.scan(scan_for).await?;
            return Ok(list.into_iter().find(|f| f.address == addr));
        }
        let mut list = self.scan(Duration::ZERO).await?;
        if list.is_empty() {
            list = self.scan_inner(scan_for, true).await?;
        }
        Ok(list.into_iter().next())
    }

    /// Look at one device and return it if it is a QCY device.
    pub async fn inspect(&self, addr: BDAddr) -> Result<Option<Found>> {
        inspect(&self.peripheral(addr).await?).await
    }

    async fn peripheral(&self, addr: BDAddr) -> Result<Peripheral> {
        if let Some(p) = self.adapter.peripherals().await?.into_iter().find(|p| p.address() == addr) {
            return Ok(p);
        }
        // WinRT can open a device by address without having seen it advertise.
        #[cfg(windows)]
        if let Ok(p) = self.adapter.add_peripheral(&addr.into()).await {
            return Ok(p);
        }
        Err(Error::NotFound(addr))
    }

    /// Connect the BLE control channel and open a [`Link`].
    pub async fn open(&self, addr: BDAddr) -> Result<Link> {
        let p = self.peripheral(addr).await?;
        if !p.is_connected().await? {
            let mut attempt = 0;
            loop {
                attempt += 1;
                match p.connect().await {
                    Ok(()) => break,
                    Err(e) if attempt < 3 => {
                        tracing::debug!(%e, attempt, "BLE connect failed, retrying");
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }
        p.discover_services().await?;

        let (service, write_uuid, notify_uuid) =
            (uuid(jieli::SERVICE_UUID), uuid(jieli::WRITE_UUID), uuid(jieli::NOTIFY_UUID));
        let chars = p.characteristics();
        let pick = |u: Uuid| chars.iter().find(|c| c.service_uuid == service && c.uuid == u).cloned();
        let (Some(write), Some(notify)) = (pick(write_uuid), pick(notify_uuid)) else {
            return Err(Error::NoControlService(addr));
        };

        let mut stream = p.notifications().await?;
        p.subscribe(&notify).await?;
        let (tx, rx) = mpsc::channel(64);
        tokio::spawn(async move {
            while let Some(n) = stream.next().await {
                if n.uuid == notify_uuid && tx.send(n.value).await.is_err() {
                    break;
                }
            }
            tracing::debug!("notification stream ended");
        });

        Ok(Link { transport: Arc::new(BtleTransport { peripheral: p, write }), incoming: rx })
    }

    /// Disconnect the BLE control link (hand it over to the phone app).
    pub async fn release(&self, addr: BDAddr) -> Result<()> {
        Ok(self.peripheral(addr).await?.disconnect().await?)
    }
}

/// The model comes from the advertisement. Connected buds stop advertising, so a device named
/// QCY… that exposes the control service is also accepted and identified by its name.
async fn inspect(p: &Peripheral) -> Result<Option<Found>> {
    let Some(props) = p.properties().await? else { return Ok(None) };
    let name = props.local_name.clone().or(props.advertisement_name.clone());
    let named_qcy = name.as_deref().is_some_and(|n| n.to_ascii_uppercase().starts_with("QCY"));
    let advert = props
        .manufacturer_data
        .values()
        .filter_map(|v| qcy::Advert::parse(v))
        .find(|a| named_qcy || identify(a.vendor_id) != Identified::Unknown);
    let identified = match &advert {
        Some(a) => identify(a.vendor_id),
        None => {
            let service = uuid(jieli::SERVICE_UUID);
            let has_service =
                props.services.contains(&service) || p.services().iter().any(|s| s.uuid == service);
            if !(named_qcy && has_service) {
                return Ok(None);
            }
            name.as_deref().and_then(identify_by_name).map_or(Identified::Unknown, Identified::Known)
        }
    };
    Ok(Some(Found {
        address: p.address(),
        name,
        advert,
        identified,
        rssi: props.rssi,
        connected: p.is_connected().await?,
    }))
}

struct BtleTransport {
    peripheral: Peripheral,
    write: Characteristic,
}

impl Transport for BtleTransport {
    fn write<'a>(&'a self, data: &'a [u8]) -> BoxFuture<'a, qbuds_core::Result<()>> {
        Box::pin(async move {
            self.peripheral
                .write(&self.write, data, WriteType::WithoutResponse)
                .await
                .map_err(|e| qbuds_core::Error::Transport(e.to_string()))
        })
    }
}
