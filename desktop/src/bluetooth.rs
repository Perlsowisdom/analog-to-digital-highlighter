//! The connection to the pen on a computer.

use btleplug::api::{
    Central, CentralEvent, CentralState, ConnectionParameterPreset, Manager as _, Peripheral as _, ScanFilter,
    ValueNotification,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::{Stream, StreamExt};
use highlighter::pen::{self, Pen};
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::time::{sleep, timeout, Instant};

const LOOK_FOR: Duration = Duration::from_secs(10);
const CONNECT_WITHIN: Duration = Duration::from_secs(20);
const OFF: &str = "Bluetooth is off on this computer. Turn it on in Windows Settings.";
const GONE: &str = "The pen disconnected. Turn it on to go on.";

pub struct Link {
    pen: Weak<Pen>,
    running: Arc<Mutex<bool>>,
}

impl Link {
    pub fn new(pen: &Arc<Pen>) -> Self {
        Link { pen: Arc::downgrade(pen), running: Arc::default() }
    }
}

impl pen::Link for Link {
    fn start(&self) {
        let Some(pen) = self.pen.upgrade() else { return };
        if std::mem::replace(&mut *highlighter::lock(&self.running), true) {
            return; // it sees by itself that the pen is wanted again
        }
        let running = self.running.clone();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build();
            loop {
                {
                    let mut running = highlighter::lock(&running);
                    if !pen.wanted() {
                        *running = false;
                        return;
                    }
                }
                match &runtime {
                    Ok(runtime) => runtime.block_on(look(&pen)),
                    Err(e) => {
                        tell(&pen, "looking", &failed(e));
                        std::thread::sleep(Duration::from_secs(3));
                    }
                }
            }
        });
    }

    fn stop(&self) {} // the thread sees that the pen is no longer wanted
}

fn tell(pen: &Pen, state: &str, why: &str) {
    if pen.wanted() {
        pen.tell(state, why);
    }
}

fn failed(why: &dyn std::fmt::Display) -> String {
    let why: String = why.to_string().chars().take(120).collect();
    format!("The connection to the pen failed ({why}). Trying again.")
}

/// Looks for the pen once, and stays with it if it is found.
async fn look(pen: &Pen) {
    if let Err(why) = connect(pen).await {
        tell(pen, "looking", &why);
        let end = Instant::now() + Duration::from_secs(3);
        while pen.wanted() && Instant::now() < end {
            sleep(Duration::from_millis(200)).await;
        }
    }
}

async fn connect(pen: &Pen) -> Result<(), String> {
    let manager = Manager::new().await.map_err(|e| failed(&e))?;
    let adapter = manager.adapters().await.map_err(|e| failed(&e))?.into_iter().next().ok_or(OFF)?;
    if adapter.adapter_state().await.is_ok_and(|state| state == CentralState::PoweredOff) {
        return Err(OFF.into());
    }
    let mut events = adapter.events().await.map_err(|e| failed(&e))?;
    adapter.start_scan(ScanFilter::default()).await.map_err(|e| failed(&e))?;
    let found = find(pen, &adapter, &mut events).await;
    let _ = adapter.stop_scan().await;
    let Some(device) = found else {
        tell(pen, "looking", pen::NOT_FOUND);
        return Ok(());
    };
    let used = match timeout(CONNECT_WITHIN, open(&device)).await {
        Ok(Ok(notes)) => {
            tell(pen, "connected", "");
            stay(pen, &device, notes).await
        }
        Ok(Err(e)) => Err(failed(&e)),
        Err(_) => Err("The pen didn't answer. Trying again.".into()),
    };
    let _ = timeout(Duration::from_secs(5), device.disconnect()).await;
    used
}

async fn find(pen: &Pen, adapter: &Adapter, events: &mut (impl Stream<Item = CentralEvent> + Unpin)) -> Option<Peripheral> {
    let end = Instant::now() + LOOK_FOR;
    while pen.wanted() && Instant::now() < end {
        let id = match timeout(Duration::from_millis(500), events.next()).await {
            Ok(Some(CentralEvent::DeviceDiscovered(id) | CentralEvent::DeviceUpdated(id))) => id,
            Ok(None) => return None,
            _ => continue,
        };
        let Ok(device) = adapter.peripheral(&id).await else { continue };
        let Ok(Some(about)) = device.properties().await else { continue };
        let name = about.local_name.unwrap_or_default().to_lowercase();
        if name.contains("scanmarker") || about.services.iter().any(|s| s.to_string() == pen::SERVICE) {
            return Some(device);
        }
    }
    None
}

type Notes = Pin<Box<dyn Stream<Item = ValueNotification> + Send>>;

async fn open(device: &Peripheral) -> btleplug::Result<Notes> {
    device.connect().await?;
    device.discover_services().await?;
    let source = device.characteristics().into_iter().find(|c| c.uuid.to_string() == pen::FROM_PEN);
    let source = source.ok_or(btleplug::Error::NoSuchCharacteristic)?;
    // Scans arrive sooner this way. Before Windows 11 there is no way to ask for it.
    let _ = device.request_connection_parameters(ConnectionParameterPreset::ThroughputOptimized).await;
    let notes = device.notifications().await?;
    device.subscribe(&source).await?;
    Ok(notes)
}

async fn stay(pen: &Pen, device: &Peripheral, mut notes: Notes) -> Result<(), String> {
    while pen.wanted() {
        match timeout(Duration::from_millis(300), notes.next()).await {
            Ok(Some(note)) => {
                if note.uuid.to_string() == pen::FROM_PEN {
                    pen.take(&note.value);
                }
            }
            Ok(None) => return Err(GONE.into()),
            Err(_) => {
                if !device.is_connected().await.unwrap_or(false) {
                    return Err(GONE.into());
                }
            }
        }
    }
    Ok(())
}
