//! Linux (BlueZ) transport for QBuds.
//!
//! * [`Bluez::scan`] finds QCY earbuds through their BLE advertisement, including ones BlueZ
//!   already knows (a connected BLE device stops advertising, but BlueZ keeps its last data).
//! * [`Bluez::open`] connects the BLE control channel and returns a [`Link`] for a driver.
//! * [`Bluez::release`] drops the BLE link so the phone app can connect. Audio is unaffected.
#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::time::Duration;

use bluer::gatt::WriteOp;
use bluer::gatt::remote::{Characteristic, CharacteristicWriteRequest};
use bluer::{Adapter, Address, Session, Uuid};
use futures_util::{StreamExt, pin_mut};
use qbuds_core::model::identify_by_name;
use qbuds_core::transport::{BoxFuture, Link, Transport};
use qbuds_core::{Identified, identify};
use qbuds_proto::{jieli, qcy};
use tokio::sync::mpsc;

pub use bluer::Address as BtAddress;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Bluetooth: {0}")]
    Bluez(#[from] bluer::Error),
    #[error("Bluetooth (LE): {0}")]
    Dbus(#[from] dbus::Error),
    #[error("{0} does not expose the QCY control service")]
    NoControlService(Address),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// A QCY device seen by the adapter.
#[derive(Debug, Clone)]
pub struct Found {
    /// BLE (control) address. Different from the audio address.
    pub address: Address,
    pub name: Option<String>,
    /// Last advertisement, if BlueZ still has it.
    pub advert: Option<qcy::Advert>,
    pub identified: Identified,
    pub rssi: Option<i16>,
    pub connected: bool,
}

pub struct Bluez {
    session: Session,
    adapter: Adapter,
}

impl Bluez {
    pub async fn new() -> Result<Self> {
        let session = Session::new().await?;
        let adapter = session.default_adapter().await?;
        adapter.set_powered(true).await?;
        Ok(Bluez { session, adapter })
    }

    /// Known QCY devices, plus anything discovered during `duration` (zero = cache only).
    pub async fn scan(&self, duration: Duration) -> Result<Vec<Found>> {
        self.scan_inner(duration, false).await
    }

    /// With `early`, discovery stops as soon as a QCY device shows up instead of running for the
    /// whole `duration`.
    async fn scan_inner(&self, duration: Duration, early: bool) -> Result<Vec<Found>> {
        if !duration.is_zero() {
            // Discovery refreshes the advertisement data of devices BlueZ already knows
            // without announcing them again, so everything is inspected once it is over.
            // The control address is not bonded, so BlueZ drops it while it is silent and
            // announces it again when it comes back: that is what `early` waits for.
            let events = self.adapter.discover_devices().await?;
            pin_mut!(events);
            let deadline = tokio::time::sleep(duration);
            pin_mut!(deadline);
            loop {
                tokio::select! {
                    _ = &mut deadline => break,
                    ev = events.next() => match ev {
                        None => break,
                        Some(bluer::AdapterEvent::DeviceAdded(addr)) if early => {
                            if let Ok(Some(f)) = self.inspect(addr).await
                                && f.advert.is_some()
                            {
                                break;
                            }
                        }
                        Some(_) => {}
                    },
                }
            }
        }
        let mut found = Vec::new();
        for addr in self.adapter.device_addresses().await? {
            // A device can vanish between listing and inspecting it.
            match self.inspect(addr).await {
                Ok(Some(f)) => found.push(f),
                Ok(None) => {}
                Err(e) => tracing::debug!(%addr, %e, "skipping device"),
            }
        }
        let mut list = found;
        list.sort_by_key(|f| (!f.connected, f.identified.model().is_none(), f.address));
        Ok(list)
    }

    /// The earbuds to talk to: `address` if given, else the best known device, else the first one
    /// that shows up within `scan_for`. `None` if nothing was found.
    pub async fn find(&self, address: Option<Address>, scan_for: Duration) -> Result<Option<Found>> {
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
    ///
    /// The model comes from the advertisement. BlueZ forgets advertisement data after a
    /// while and connected buds stop advertising, so a device that exposes the control
    /// service is also accepted and identified by its name.
    pub async fn inspect(&self, addr: Address) -> Result<Option<Found>> {
        let dev = self.adapter.device(addr)?;
        let name = dev.name().await?;
        let named_qcy = name.as_deref().is_some_and(|n| n.to_ascii_uppercase().starts_with("QCY"));
        let advert = dev
            .manufacturer_data()
            .await?
            .into_iter()
            .flat_map(|data| data.into_values())
            .filter_map(|v| qcy::Advert::parse(&v))
            .find(|a| named_qcy || identify(a.vendor_id) != Identified::Unknown);
        let identified = match &advert {
            Some(a) => identify(a.vendor_id),
            None => {
                let service: Uuid = jieli::SERVICE_UUID.parse().expect("valid uuid");
                let has_service = dev.uuids().await?.is_some_and(|u| u.contains(&service));
                if !(named_qcy && has_service) {
                    return Ok(None);
                }
                name.as_deref().and_then(identify_by_name).map_or(Identified::Unknown, Identified::Known)
            }
        };
        Ok(Some(Found {
            address: addr,
            name,
            advert,
            identified,
            rssi: dev.rssi().await?,
            connected: dev.is_connected().await?,
        }))
    }

    /// Connect the BLE control channel and open a [`Link`].
    pub async fn open(&self, addr: Address) -> Result<Link> {
        let dev = self.adapter.device(addr)?;
        if !dev.is_connected().await? {
            let mut attempt = 0;
            loop {
                attempt += 1;
                match connect(&dev).await {
                    Ok(()) => break,
                    Err(e) if attempt < 3 => {
                        tracing::debug!(%e, attempt, "BLE connect failed, retrying");
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    Err(e) => return Err(e),
                }
            }
        }

        let service_uuid: Uuid = jieli::SERVICE_UUID.parse().expect("valid uuid");
        let write_uuid: Uuid = jieli::WRITE_UUID.parse().expect("valid uuid");
        let notify_uuid: Uuid = jieli::NOTIFY_UUID.parse().expect("valid uuid");
        let (mut write, mut notify) = (None, None);
        for service in dev.services().await? {
            if service.uuid().await? != service_uuid {
                continue;
            }
            for ch in service.characteristics().await? {
                let uuid = ch.uuid().await?;
                if uuid == write_uuid {
                    write = Some(ch);
                } else if uuid == notify_uuid {
                    notify = Some(ch);
                }
            }
        }
        let (Some(write), Some(notify)) = (write, notify) else { return Err(Error::NoControlService(addr)) };

        let stream = notify.notify().await?;
        let (tx, rx) = mpsc::channel(64);
        tokio::spawn(async move {
            pin_mut!(stream);
            while let Some(chunk) = stream.next().await {
                if tx.send(chunk).await.is_err() {
                    break;
                }
            }
            tracing::debug!("notification stream ended");
        });

        let transport = BluezTransport { write, _session: self.session.clone() };
        Ok(Link { transport: Arc::new(transport), incoming: rx })
    }

    /// Disconnect the BLE control link (hand it over to the phone app).
    pub async fn release(&self, addr: Address) -> Result<()> {
        Ok(self.adapter.device(addr)?.disconnect().await?)
    }
}

struct BluezTransport {
    write: Characteristic,
    /// Keeps the D-Bus session alive as long as the link exists.
    _session: Session,
}

impl Transport for BluezTransport {
    fn write<'a>(&'a self, data: &'a [u8]) -> BoxFuture<'a, qbuds_core::Result<()>> {
        Box::pin(async move {
            let req = CharacteristicWriteRequest { op_type: WriteOp::Command, ..Default::default() };
            self.write.write_ext(data, &req).await.map_err(|e| qbuds_core::Error::Transport(e.to_string()))
        })
    }
}

/// Connect over LE. `Device1.Connect` lets BlueZ pick the bearer, and when it has also seen the
/// address over BR/EDR it may try that and fail with `br-connection-*` (BlueZ 5.88). Then ask for
/// the LE bearer explicitly (`org.bluez.Bearer.LE1`, BlueZ ≥ 5.81).
async fn connect(dev: &bluer::Device) -> Result<()> {
    match dev.connect().await {
        Ok(()) => Ok(()),
        Err(e) if e.message.contains("br-connection") => {
            tracing::debug!(%e, "BlueZ tried BR/EDR; connecting the LE bearer");
            let (resource, conn) = dbus_tokio::connection::new_system_sync()?;
            let watch = tokio::spawn(async move {
                let _ = resource.await;
            });
            let path = format!(
                "/org/bluez/{}/dev_{}",
                dev.adapter_name(),
                dev.address().to_string().replace(':', "_")
            );
            let proxy = dbus::nonblock::Proxy::new("org.bluez", path, Duration::from_secs(30), conn);
            let res: Result<(), dbus::Error> = proxy.method_call("org.bluez.Bearer.LE1", "Connect", ()).await;
            watch.abort();
            Ok(res?)
        }
        Err(e) => Err(e.into()),
    }
}
