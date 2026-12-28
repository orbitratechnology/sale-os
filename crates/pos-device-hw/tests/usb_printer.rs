//! USB printers driven directly, against a printer made here: jobs, long jobs in transfers,
//! status, a cable pulled out while printing, and a user who does not allow the printer.

use pos_device_hw::discovery::{describe_usb, usb_printers};
use pos_device_hw::transport::usb::{MAX_TRANSFER, UsbInterface, choose_channel};
use pos_device_hw::{
    NoUsb, PrinterConfig, PrinterConnection, TransportError, UsbBus, UsbPipe, UsbPrinter, UsbSettings,
    build_printer, build_printer_on,
};
use pos_device_ports::{CashDrawerPort, DrawerPin, PrintFailure, PrintResult, ReceiptOutputPort};
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Default)]
struct State {
    /// Every byte that arrived, and how the last ones were cut.
    got: Vec<u8>,
    transfers: Vec<usize>,
    replies: VecDeque<u8>,
    open: usize,
    /// Answers status questions.
    talks: bool,
    refused: bool,
    unplugged: bool,
    /// The cable comes out once this many bytes arrived.
    pull_at: Option<usize>,
    /// Takes nothing more once this many bytes arrived: out of paper, with a full buffer.
    stuck_at: Option<usize>,
}

/// A printer on a USB port, with its cable.
#[derive(Clone, Debug, Default)]
struct Port(Arc<Mutex<State>>);

impl Port {
    fn new(talks: bool) -> Self {
        let port = Self::default();
        port.with(|s| s.talks = talks);
        port
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }

    fn device() -> UsbPrinter {
        UsbPrinter {
            vendor_id: 0x04B8,
            product_id: 0x0E15,
            manufacturer: Some("EPSON".into()),
            product: Some("TM-T88V".into()),
            serial_number: None,
        }
    }
}

impl UsbBus for Port {
    fn printers(&self) -> Result<Vec<UsbPrinter>, TransportError> {
        Ok(if self.with(|s| s.unplugged) {
            Vec::new()
        } else {
            vec![Self::device()]
        })
    }

    fn open(&self, which: &UsbSettings, _: Duration) -> Result<Box<dyn UsbPipe>, TransportError> {
        self.with(|s| {
            if s.unplugged || !which.is(&Self::device()) {
                return Err(TransportError::Unreachable("not plugged in".into()));
            }
            if s.refused {
                return Err(TransportError::Unreachable("not allowed".into()));
            }
            assert_eq!(s.open, 0, "one exchange at a time");
            s.open += 1;
            Ok(())
        })?;
        Ok(Box::new(Cable(self.clone())))
    }
}

struct Cable(Port);

impl Drop for Cable {
    fn drop(&mut self) {
        self.0.with(|s| s.open -= 1);
    }
}

impl UsbPipe for Cable {
    fn answers(&self) -> bool {
        true
    }

    fn write(&mut self, bytes: &[u8], timeout: Duration) -> io::Result<usize> {
        assert!(bytes.len() <= MAX_TRANSFER);
        let stuck = self.0.with(|s| {
            if s.stuck_at.is_some_and(|n| s.got.len() + bytes.len() > n) {
                return Ok(true);
            }
            if s.pull_at.is_some_and(|n| s.got.len() + bytes.len() > n) {
                s.unplugged = true;
            }
            if s.unplugged {
                return Err(io::Error::other("the cable is out"));
            }
            s.got.extend_from_slice(bytes);
            s.transfers.push(bytes.len());
            if s.talks {
                // DLE EOT n: "all is well", as a printer with paper says it.
                for asked in bytes.windows(3).filter(|w| w[..2] == [0x10, 0x04]) {
                    let _ = asked;
                    s.replies.push_back(0x12);
                }
            }
            Ok(false)
        })?;
        if stuck {
            std::thread::sleep(timeout);
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(bytes.len())
    }

    fn read(&mut self, room: usize, timeout: Duration) -> io::Result<Vec<u8>> {
        assert!(room >= 64, "a packet must fit");
        // All that waits comes at once, as in a real packet.
        let got: Vec<u8> = self.0.with(|s| s.replies.drain(..).collect());
        if got.is_empty() {
            std::thread::sleep(timeout.min(Duration::from_millis(20)));
        }
        Ok(got)
    }
}

fn settings() -> UsbSettings {
    describe_usb(&Port::device()).settings
}

fn config() -> PrinterConfig {
    let mut c = PrinterConfig::new(PrinterConnection::Usb(settings()), "generic-escpos-80mm-48");
    c.timeouts.write_ms = 600;
    c
}

#[tokio::test]
async fn a_receipt_prints_and_the_printer_is_free_again() {
    let port = Port::new(false);
    let p = build_printer_on(&config(), Arc::new(port.clone())).unwrap();
    assert_eq!(p.adapter(), "escpos_usb");
    assert_eq!(p.target(), "EPSON TM-T88V (USB 04b8:0e15)");
    assert_eq!(p.submit("R1", b"FIRST\n").await, PrintResult::Printed);
    assert_eq!(p.submit("R2", b"SECOND\n").await, PrintResult::Printed);
    let got = port.with(|s| s.got.clone());
    assert!(got.ends_with(b"FIRST\nSECOND\n"), "{got:?}");
    assert_eq!(port.with(|s| s.open), 0);
    p.open(DrawerPin::Pin2).await.unwrap();
    assert!(port.with(|s| s.got.ends_with(&[0x1B, 0x70, 0, 25, 250])));
}

#[tokio::test]
async fn a_printer_that_answers_is_asked_before_and_after() {
    let port = Port::new(true);
    let p = build_printer_on(&config(), Arc::new(port.clone())).unwrap();
    assert!(!p.transport().bidirectional(), "unknown until probed");
    assert_eq!(p.submit("R1", b"JOB\n").await, PrintResult::Printed);
    assert!(p.transport().bidirectional());
    let got = port.with(|s| s.got.clone());
    let job = got.windows(4).position(|w| w == b"JOB\n").unwrap();
    assert!(
        got[..job].contains(&0x04) && got[job + 4..].contains(&0x04),
        "{got:?}"
    );
}

#[tokio::test]
async fn a_long_receipt_is_cut_into_transfers() {
    let port = Port::new(false);
    let p = build_printer_on(&config(), Arc::new(port.clone())).unwrap();
    let job: Vec<u8> = (0..MAX_TRANSFER * 2 + 100)
        .map(|i| b'a' + (i % 26) as u8)
        .collect();
    assert_eq!(p.submit("LOGO", &job).await, PrintResult::Printed);
    assert!(port.with(|s| s.got.ends_with(&job)));
    assert!(port.with(|s| s.transfers.ends_with(&[MAX_TRANSFER, MAX_TRANSFER, 100])));
}

#[tokio::test]
async fn a_cable_pulled_out_while_printing_is_uncertain_never_failed() {
    // In the first transfer already: it cannot be known how much of it arrived.
    for pull_at in [5, MAX_TRANSFER + 10] {
        let port = Port::new(false);
        let p = build_printer_on(&config(), Arc::new(port.clone())).unwrap();
        port.with(|s| s.pull_at = Some(pull_at));
        let job = vec![b'x'; MAX_TRANSFER * 2];
        let result = p.submit("R1", &job).await;
        assert!(
            matches!(result, PrintResult::Uncertain(_)),
            "{pull_at}: {result:?}"
        );
        // Now it is known to be gone: nothing is sent, so the next one may be printed again.
        assert_eq!(
            p.submit("R2", b"NEXT").await,
            PrintResult::Failed(PrintFailure::Disconnected)
        );
        port.with(|s| (s.unplugged, s.pull_at) = (false, None));
        assert_eq!(p.submit("R2", b"NEXT").await, PrintResult::Printed);
    }
}

#[tokio::test]
async fn a_printer_that_stops_reading_does_not_hold_the_till() {
    let port = Port::new(false);
    let p = build_printer_on(&config(), Arc::new(port.clone())).unwrap();
    port.with(|s| s.stuck_at = Some(MAX_TRANSFER + 10));
    let started = std::time::Instant::now();
    let result = p.submit("R1", &vec![b'x'; MAX_TRANSFER * 2]).await;
    assert!(matches!(result, PrintResult::Uncertain(_)), "{result:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn a_printer_the_user_did_not_allow_prints_nothing() {
    let port = Port::new(false);
    port.with(|s| s.refused = true);
    let p = build_printer_on(&config(), Arc::new(port.clone())).unwrap();
    assert_eq!(
        p.submit("R1", b"X").await,
        PrintResult::Failed(PrintFailure::Disconnected)
    );
    assert!(port.with(|s| s.got.is_empty()));
}

#[tokio::test]
async fn where_the_system_drives_usb_there_are_none_to_find_and_none_to_open() {
    assert!(
        usb_printers(Arc::new(NoUsb), Duration::from_secs(1))
            .await
            .is_empty()
    );
    let p = build_printer(&config()).unwrap();
    assert!(matches!(
        p.submit("R1", b"X").await,
        PrintResult::Failed(PrintFailure::Rejected(_))
    ));
}

#[tokio::test]
async fn found_printers_are_named_and_matched_to_their_model() {
    let found = usb_printers(Arc::new(Port::new(false)), Duration::from_secs(1)).await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].settings.name.as_deref(), Some("EPSON TM-T88V"));
    assert_eq!(found[0].profile_id.as_deref(), Some("TM-T88V"));

    let name = |maker: Option<&str>, model: Option<&str>| {
        let found = describe_usb(&UsbPrinter {
            manufacturer: maker.map(str::to_owned),
            product: model.map(str::to_owned),
            ..Port::device()
        });
        found.settings.name.unwrap()
    };
    assert_eq!(name(Some("EPSON"), Some("EPSON TM-X")), "EPSON TM-X");
    assert_eq!(name(None, Some("TM-X\0")), "Epson TM-X");
    assert_eq!(name(None, None), "Epson");
}

#[test]
fn a_serial_number_decides_only_when_both_are_known() {
    let mut mine = settings();
    let mut other = Port::device();
    mine.serial_number = Some("A".into());
    assert!(mine.is(&other));
    other.serial_number = Some("B".into());
    assert!(!mine.is(&other));
    other.serial_number = Some("A".into());
    assert!(mine.is(&other));
    other.product_id += 1;
    assert!(!mine.is(&other));
}

#[test]
fn the_channel_that_prints_is_chosen() {
    let at = |index, class, protocol, out: Option<usize>, back: Option<usize>| UsbInterface {
        index,
        class,
        protocol,
        bulk_out: out,
        bulk_in: back,
    };
    let chosen = |vendor, all: &[UsbInterface]| choose_channel(vendor, all).map(|i| i.index);
    // Two-way before one-way, whatever their order.
    let one_way = at(0, 7, 1, Some(0), None);
    let two_way = at(1, 7, 2, Some(0), Some(1));
    assert_eq!(chosen(0x1234, &[one_way, two_way]), Some(1));
    assert_eq!(chosen(0x1234, &[one_way]), Some(0));
    // A keyboard, a disk, and a printer interface without a way in are not printers.
    assert_eq!(
        chosen(
            0x04B8,
            &[
                at(0, 3, 1, None, None),
                at(1, 8, 80, Some(0), Some(1)),
                at(2, 7, 2, None, Some(0))
            ]
        ),
        None
    );
    // "Vendor specific" only from a maker of printers, and only when nothing says "printer".
    let own = at(0, 0xFF, 0, Some(0), Some(1));
    assert_eq!(chosen(0x04B8, &[own]), Some(0));
    assert_eq!(chosen(0x0403, &[own]), None);
    assert_eq!(chosen(0x04B8, &[own, two_way]), Some(1));
}

#[test]
fn the_settings_are_kept_as_camel_case_and_checked() {
    let json = serde_json::to_value(config()).unwrap();
    assert_eq!(json["connection"]["kind"], "usb");
    assert_eq!(json["connection"]["vendorId"], 0x04B8);
    let back: PrinterConfig = serde_json::from_value(json).unwrap();
    assert_eq!(back, config());

    let none: PrinterConfig = serde_json::from_str(
        r#"{"connection":{"kind":"usb","vendorId":0,"productId":0},"profileId":"generic-escpos-80mm-48"}"#,
    )
    .unwrap();
    assert_eq!(none.validate().unwrap_err()[0].field, "connection.vendorId");
}
