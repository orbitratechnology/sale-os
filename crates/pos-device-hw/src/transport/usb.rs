//! USB printers driven directly, for systems without a printer driver or a device file: Android
//! in USB host (OTG) mode.
//!
//! What touches the system is behind [`UsbBus`] and [`UsbPipe`], so the app supplies Android's
//! `UsbManager` and tests supply a printer of their own. This module owns the rules: which
//! interface of a device prints ([`choose_channel`]), how a job is cut into transfers, and what
//! counts as sent.
//!
//! **What counts as sent.** Android answers a transfer that failed with "-1", not with how much
//! of it arrived. So once a transfer was tried, all of it counts as handed over: a job is then
//! reported as "may have printed", never as "failed, print it again".

use super::{Link, SendOutcome, Transport, TransportError};
use crate::discovery::{LikelyDevice, known_vendor};
use crate::escpos;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// The most in one transfer. Before Android 9 the system cut longer ones off here, silently.
pub const MAX_TRANSFER: usize = 16 * 1024;
/// The least room for one read: a packet that does not fit is lost. High-speed packets are 512.
const READ_ROOM: usize = 512;
const GRACE: Duration = Duration::from_millis(500);
const PAUSE: Duration = Duration::from_millis(10);
const PROBE_TIMEOUT: Duration = Duration::from_millis(400);

const PRINTER_CLASS: u8 = 7;
const VENDOR_CLASS: u8 = 0xFF;
const BIDIRECTIONAL: u8 = 2;

const UNKNOWN: u8 = 0;
const YES: u8 = 1;
const NO: u8 = 2;

/// Which printer, in the settings of a till. A port number would change with every plugging in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbSettings {
    pub vendor_id: u16,
    pub product_id: u16,
    /// Tells two printers of one model apart, where they have one.
    #[serde(default)]
    pub serial_number: Option<String>,
    /// For people: `EPSON TM-T20III`.
    #[serde(default)]
    pub name: Option<String>,
}

impl UsbSettings {
    /// Whether `device` is the printer meant. A serial number decides only when both are known:
    /// Android tells it only once the user allowed the device.
    pub fn is(&self, device: &UsbPrinter) -> bool {
        self.vendor_id == device.vendor_id
            && self.product_id == device.product_id
            && match (&self.serial_number, &device.serial_number) {
                (Some(mine), Some(its)) => mine == its,
                _ => true,
            }
    }

    pub fn describe(&self) -> String {
        let id = format!("{:04x}:{:04x}", self.vendor_id, self.product_id);
        match self.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(name) => format!("{name} (USB {id})"),
            None => format!("USB {id}"),
        }
    }
}

/// A printer plugged in now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbPrinter {
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial_number: Option<String>,
}

/// One interface of a USB device, as the system describes it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct UsbInterface {
    /// Its place in the system's list.
    pub index: usize,
    pub class: u8,
    pub protocol: u8,
    /// The places of its bulk endpoints in its list: to the printer, and from it.
    pub bulk_out: Option<usize>,
    pub bulk_in: Option<usize>,
}

/// The interface that prints: one of the printer class, two-way before one-way. Some printers
/// call themselves "vendor specific"; those are taken only from makers of printers.
pub fn choose_channel(vendor_id: u16, interfaces: &[UsbInterface]) -> Option<UsbInterface> {
    let maker_of_printers = known_vendor(vendor_id).is_some_and(|v| v.likely == LikelyDevice::Printer);
    interfaces
        .iter()
        .filter(|i| i.bulk_out.is_some())
        .filter(|i| i.class == PRINTER_CLASS || (i.class == VENDOR_CLASS && maker_of_printers))
        // The first of the best: `max_by_key` would take the last.
        .min_by_key(|i| {
            (
                i.class != PRINTER_CLASS,
                i.protocol != BIDIRECTIONAL,
                i.bulk_in.is_none(),
            )
        })
        .copied()
}

/// The USB ports of this device. Every call may block; they run on threads made for that.
pub trait UsbBus: Send + Sync + fmt::Debug {
    /// The printers plugged in now.
    fn printers(&self) -> Result<Vec<UsbPrinter>, TransportError>;

    /// Opens a printer for one exchange, asking the user to allow it when the system wants that.
    fn open(&self, which: &UsbSettings, timeout: Duration) -> Result<Box<dyn UsbPipe>, TransportError>;
}

/// An open printer. Dropping it closes it.
pub trait UsbPipe: Send {
    /// Whether it has a channel back.
    fn answers(&self) -> bool;

    /// Sends at most [`MAX_TRANSFER`] bytes in one transfer; how many went. After an error any
    /// of them may have gone.
    fn write(&mut self, bytes: &[u8], timeout: Duration) -> io::Result<usize>;

    /// Takes in one transfer of at most `room` bytes; empty when nothing came in `timeout`.
    fn read(&mut self, room: usize, timeout: Duration) -> io::Result<Vec<u8>>;
}

/// No USB printers here: the system prints on them through its own driver, or not at all.
#[derive(Debug, Default)]
pub struct NoUsb;

impl UsbBus for NoUsb {
    fn printers(&self) -> Result<Vec<UsbPrinter>, TransportError> {
        Ok(Vec::new())
    }

    fn open(&self, _: &UsbSettings, _: Duration) -> Result<Box<dyn UsbPipe>, TransportError> {
        Err(TransportError::Unsupported(
            "this device cannot print over a USB cable directly".into(),
        ))
    }
}

#[derive(Debug)]
pub struct UsbTransport {
    bus: Arc<dyn UsbBus>,
    which: UsbSettings,
    /// 0 not probed yet, 1 answers, 2 one-way.
    bidirectional: Arc<AtomicU8>,
}

impl UsbTransport {
    /// `probe`: find out on first open whether the printer answers ESC/POS status. Without it
    /// the link is treated as one-way.
    pub fn new(bus: Arc<dyn UsbBus>, which: UsbSettings, probe: bool) -> Self {
        Self {
            bus,
            which,
            bidirectional: Arc::new(AtomicU8::new(if probe { UNKNOWN } else { NO })),
        }
    }
}

fn write_blocking(
    pipe: &mut dyn UsbPipe,
    data: &[u8],
    deadline: Instant,
    progress: &AtomicUsize,
) -> Result<(), TransportError> {
    let mut sent = 0;
    while sent < data.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(TransportError::Timeout { sent });
        }
        let end = data.len().min(sent + MAX_TRANSFER);
        // Tried is as good as sent, also for whoever reads `progress` while this waits.
        progress.store(end, Ordering::SeqCst);
        match pipe.write(&data[sent..end], left) {
            Ok(0) => std::thread::sleep(PAUSE.min(left)),
            Ok(n) => sent += n.min(end - sent),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                return Err(TransportError::Timeout { sent: end });
            }
            Err(e) => {
                return Err(TransportError::Io {
                    sent: end,
                    message: e.to_string(),
                });
            }
        }
    }
    Ok(())
}

/// What comes within `timeout`. A printer with nothing to say may answer with empty packets at
/// once, so this waits between them.
fn read_blocking(pipe: &mut dyn UsbPipe, timeout: Duration) -> Result<Vec<u8>, TransportError> {
    let deadline = Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(Vec::new());
        }
        let got = pipe.read(READ_ROOM, left).map_err(|e| TransportError::Io {
            sent: 0,
            message: e.to_string(),
        })?;
        if !got.is_empty() {
            return Ok(got);
        }
        std::thread::sleep(PAUSE.min(deadline.saturating_duration_since(Instant::now())));
    }
}

fn probe(pipe: &mut dyn UsbPipe) -> bool {
    let deadline = Instant::now() + PROBE_TIMEOUT;
    write_blocking(pipe, &escpos::DLE_EOT_PRINTER, deadline, &AtomicUsize::new(0)).is_ok()
        && matches!(read_blocking(pipe, PROBE_TIMEOUT), Ok(r) if r.iter().any(|b| escpos::is_status_byte(*b)))
}

#[async_trait::async_trait]
impl Transport for UsbTransport {
    fn adapter(&self) -> &'static str {
        "escpos_usb"
    }

    fn describe(&self) -> String {
        self.which.describe()
    }

    fn bidirectional(&self) -> bool {
        self.bidirectional.load(Ordering::SeqCst) == YES
    }

    async fn open(&self, timeout: Duration) -> Result<Box<dyn Link>, TransportError> {
        let (bus, which) = (Arc::clone(&self.bus), self.which.clone());
        let state = Arc::clone(&self.bidirectional);
        let task = tokio::task::spawn_blocking(move || {
            let mut pipe = bus.open(&which, timeout)?;
            if state.load(Ordering::SeqCst) == UNKNOWN {
                let answers = pipe.answers() && probe(pipe.as_mut());
                tracing::info!(target: "pos_device_hw", printer = %which.describe(), answers, "USB printer probed");
                state.store(if answers { YES } else { NO }, Ordering::SeqCst);
            }
            Ok::<_, TransportError>(pipe)
        });
        let pipe = match tokio::time::timeout(timeout + 2 * PROBE_TIMEOUT + GRACE, task).await {
            Err(_) => {
                return Err(TransportError::Unreachable(format!(
                    "{} did not open in time",
                    self.which.describe()
                )));
            }
            Ok(Err(e)) => {
                return Err(TransportError::Io {
                    sent: 0,
                    message: e.to_string(),
                });
            }
            Ok(Ok(opened)) => opened?,
        };
        Ok(Box::new(UsbLink {
            readable: pipe.answers(),
            pipe: Some(pipe),
            early: VecDeque::new(),
            name: self.which.describe(),
        }))
    }
}

struct UsbLink {
    pipe: Option<Box<dyn UsbPipe>>,
    readable: bool,
    /// Bytes that came with others and were not asked for yet.
    early: VecDeque<u8>,
    name: String,
}

impl UsbLink {
    fn take(&mut self) -> Result<Box<dyn UsbPipe>, TransportError> {
        self.pipe.take().ok_or_else(|| TransportError::Io {
            sent: 0,
            message: format!("{}: the link was lost after a timeout", self.name),
        })
    }
}

#[async_trait::async_trait]
impl Link for UsbLink {
    async fn write_all(&mut self, bytes: &[u8], timeout: Duration) -> Result<(), TransportError> {
        let mut pipe = self.take()?;
        let data = bytes.to_vec();
        let sent = Arc::new(AtomicUsize::new(0));
        let progress = Arc::clone(&sent);
        let task = tokio::task::spawn_blocking(move || {
            let result = write_blocking(pipe.as_mut(), &data, Instant::now() + timeout, &progress);
            (pipe, result)
        });
        match tokio::time::timeout(timeout + GRACE, task).await {
            Err(_) => Err(TransportError::Timeout {
                sent: sent.load(Ordering::SeqCst),
            }),
            Ok(Err(e)) => Err(TransportError::Io {
                sent: sent.load(Ordering::SeqCst),
                message: e.to_string(),
            }),
            Ok(Ok((pipe, result))) => {
                self.pipe = Some(pipe);
                result
            }
        }
    }

    async fn read(&mut self, max: usize, timeout: Duration) -> Result<Vec<u8>, TransportError> {
        if self.early.is_empty() && self.readable {
            let mut pipe = self.take()?;
            let task = tokio::task::spawn_blocking(move || {
                let result = read_blocking(pipe.as_mut(), timeout);
                (pipe, result)
            });
            match tokio::time::timeout(timeout + GRACE, task).await {
                Err(_) => return Ok(Vec::new()),
                Ok(Err(e)) => {
                    return Err(TransportError::Io {
                        sent: 0,
                        message: e.to_string(),
                    });
                }
                Ok(Ok((pipe, result))) => {
                    self.pipe = Some(pipe);
                    self.early.extend(result?);
                }
            }
        }
        let n = max.max(1).min(self.early.len());
        Ok(self.early.drain(..n).collect())
    }

    async fn finish(mut self: Box<Self>, _timeout: Duration) -> Result<SendOutcome, TransportError> {
        // A transfer that ended was taken by the printer: there is nothing left to push out.
        // Closing waits, so that the next exchange finds the printer free.
        if let Some(pipe) = self.pipe.take() {
            let _ = tokio::time::timeout(GRACE, tokio::task::spawn_blocking(move || drop(pipe))).await;
        }
        Ok(SendOutcome::Delivered)
    }
}
