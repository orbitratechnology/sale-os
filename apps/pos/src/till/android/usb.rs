//! Android's USB ports, for receipt printers on a cable. Android has no driver for them, so the
//! till writes to the printer itself, through `UsbManager`.
//!
//! Android asks the user before an app may use a device. It is asked once for each time the
//! printer is plugged in: a till looks at its printer every few seconds, and a question that
//! comes back every few seconds would stop the shop. Looking for printers in the settings asks
//! again.

use super::application;
use nsh::jni::JNIEnv;
use nsh::jni::errors::{Error, Result as Jni};
use nsh::jni::objects::{GlobalRef, JByteArray, JObject, JObjectArray, JString, JValue};
use pos_runtime::usb::{
    TransportError, UsbBus, UsbInterface, UsbPipe, UsbPrinter, UsbSettings, choose_channel,
};
use std::collections::HashMap;
use std::io;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const ASKED: &str = "dev.saleos.pos.USB_ALLOWED";
/// How long a question is taken to be still on the screen.
const DECIDING: Duration = Duration::from_secs(60);
const LOOK_AGAIN: Duration = Duration::from_millis(100);

// `UsbConstants` and `PendingIntent`.
const TRANSFER_BULK: i32 = 2;
const DIRECTION_IN: i32 = 0x80;
const FLAG_IMMUTABLE: i32 = 0x0400_0000;

#[derive(Debug, Default)]
pub struct AndroidUsb {
    /// When the user was asked about each device plugged in.
    asked: Mutex<HashMap<i32, Instant>>,
}

/// A printer plugged in now.
struct Found {
    device: GlobalRef,
    /// Android's number for it. Plugged in again, it gets another.
    id: i32,
    channel: UsbInterface,
    about: UsbPrinter,
    allowed: bool,
}

fn failed(e: &Error) -> TransportError {
    TransportError::Io {
        sent: 0,
        message: format!("Android's USB service: {e}"),
    }
}

/// `UsbManager`; `None` on a device without USB host mode.
fn manager<'a>(env: &mut JNIEnv<'a>, context: &JObject<'_>) -> Jni<Option<JObject<'a>>> {
    let name = env.new_string("usb")?;
    let service = env
        .call_method(
            context,
            "getSystemService",
            "(Ljava/lang/String;)Ljava/lang/Object;",
            &[JValue::Object(&name)],
        )?
        .l()?;
    Ok((!service.is_null()).then_some(service))
}

fn number(env: &mut JNIEnv<'_>, of: &JObject<'_>, method: &str) -> Jni<i32> {
    env.call_method(of, method, "()I", &[])?.i()
}

fn words(env: &mut JNIEnv<'_>, of: &JObject<'_>, method: &str) -> Jni<Option<String>> {
    let said = env.call_method(of, method, "()Ljava/lang/String;", &[])?.l()?;
    if said.is_null() {
        return Ok(None);
    }
    let said = JString::from(said);
    let said = env.get_string(&said)?;
    Ok(Some(said.into()))
}

fn part<'a>(env: &mut JNIEnv<'a>, of: &JObject<'_>, method: &str, kind: &str, at: usize) -> Jni<JObject<'a>> {
    let at = i32::try_from(at).unwrap_or(i32::MAX);
    env.call_method(of, method, format!("(I){kind}"), &[JValue::Int(at)])?
        .l()
}

const INTERFACE: &str = "Landroid/hardware/usb/UsbInterface;";
const ENDPOINT: &str = "Landroid/hardware/usb/UsbEndpoint;";

fn interfaces(env: &mut JNIEnv<'_>, device: &JObject<'_>) -> Jni<Vec<UsbInterface>> {
    let count = number(env, device, "getInterfaceCount")?;
    (0..usize::try_from(count).unwrap_or(0))
        .map(|index| {
            env.with_local_frame(16, |env| {
                let one = part(env, device, "getInterface", INTERFACE, index)?;
                let mut found = UsbInterface {
                    index,
                    class: u8::try_from(number(env, &one, "getInterfaceClass")?).unwrap_or(0),
                    protocol: u8::try_from(number(env, &one, "getInterfaceProtocol")?).unwrap_or(0),
                    bulk_out: None,
                    bulk_in: None,
                };
                let ends = number(env, &one, "getEndpointCount")?;
                for at in 0..usize::try_from(ends).unwrap_or(0) {
                    let end = part(env, &one, "getEndpoint", ENDPOINT, at)?;
                    if number(env, &end, "getType")? != TRANSFER_BULK {
                        continue;
                    }
                    let way = if number(env, &end, "getDirection")? == DIRECTION_IN {
                        &mut found.bulk_in
                    } else {
                        &mut found.bulk_out
                    };
                    way.get_or_insert(at);
                }
                Ok(found)
            })
        })
        .collect()
}

fn allowed(env: &mut JNIEnv<'_>, manager: &JObject<'_>, device: &JObject<'_>) -> Jni<bool> {
    env.call_method(
        manager,
        "hasPermission",
        "(Landroid/hardware/usb/UsbDevice;)Z",
        &[JValue::Object(device)],
    )?
    .z()
}

/// Everything on the USB ports, printers or not, as Android lists it.
fn plugged_in<'a>(env: &mut JNIEnv<'a>, manager: &JObject<'_>) -> Jni<JObjectArray<'a>> {
    let all = env
        .call_method(manager, "getDeviceList", "()Ljava/util/HashMap;", &[])?
        .l()?;
    let all = env
        .call_method(&all, "values", "()Ljava/util/Collection;", &[])?
        .l()?;
    let all = env
        .call_method(&all, "toArray", "()[Ljava/lang/Object;", &[])?
        .l()?;
    Ok(all.into())
}

fn printer(env: &mut JNIEnv<'_>, manager: &JObject<'_>, device: &JObject<'_>) -> Jni<Option<Found>> {
    let id16 = |n: i32| u16::try_from(n).unwrap_or(0);
    let vendor_id = id16(number(env, device, "getVendorId")?);
    let Some(channel) = choose_channel(vendor_id, &interfaces(env, device)?) else {
        return Ok(None);
    };
    let allowed = allowed(env, manager, device)?;
    let about = UsbPrinter {
        vendor_id,
        product_id: id16(number(env, device, "getProductId")?),
        manufacturer: words(env, device, "getManufacturerName")?,
        product: words(env, device, "getProductName")?,
        // Android tells it only to an app that may use the device.
        serial_number: if allowed {
            words(env, device, "getSerialNumber")?
        } else {
            None
        },
    };
    Ok(Some(Found {
        device: env.new_global_ref(device)?,
        id: number(env, device, "getDeviceId")?,
        channel,
        about,
        allowed,
    }))
}

fn printers() -> Jni<Vec<Found>> {
    nsh::with_env(|env| {
        let context = application(env)?;
        let Some(manager) = manager(env, &context)? else {
            return Ok(Vec::new());
        };
        let all = plugged_in(env, &manager)?;
        let mut found = Vec::new();
        for at in 0..env.get_array_length(&all)? {
            let one = env.with_local_frame(32, |env| {
                let device = env.get_object_array_element(&all, at)?;
                printer(env, &manager, &device)
            })?;
            found.extend(one);
        }
        Ok(found)
    })
}

/// Puts Android's question on the screen.
fn ask(device: &GlobalRef) -> Jni<()> {
    nsh::with_env(|env| {
        let context = application(env)?;
        let Some(manager) = manager(env, &context)? else {
            return Ok(());
        };
        let action = env.new_string(ASKED)?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&action)],
        )?;
        let package = env
            .call_method(&context, "getPackageName", "()Ljava/lang/String;", &[])?
            .l()?;
        env.call_method(
            &intent,
            "setPackage",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&package)],
        )?;
        // Android wants an answer to send. Nobody listens for it: `hasPermission` tells the same,
        // also when the user allowed the printer another way.
        let answer = env
            .call_static_method(
                "android/app/PendingIntent",
                "getBroadcast",
                "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;",
                &[
                    JValue::Object(&context),
                    JValue::Int(0),
                    JValue::Object(&intent),
                    JValue::Int(FLAG_IMMUTABLE),
                ],
            )?
            .l()?;
        env.call_method(
            &manager,
            "requestPermission",
            "(Landroid/hardware/usb/UsbDevice;Landroid/app/PendingIntent;)V",
            &[JValue::Object(device.as_obj()), JValue::Object(&answer)],
        )?;
        Ok(())
    })
}

fn is_allowed(device: &GlobalRef) -> Jni<bool> {
    nsh::with_env(|env| {
        let context = application(env)?;
        match manager(env, &context)? {
            Some(manager) => allowed(env, &manager, device.as_obj()),
            None => Ok(false),
        }
    })
}

/// Whether device `id` is still on its cable.
fn is_plugged_in(id: i32) -> Jni<bool> {
    nsh::with_env(|env| {
        let context = application(env)?;
        let Some(manager) = manager(env, &context)? else {
            return Ok(false);
        };
        let all = plugged_in(env, &manager)?;
        for at in 0..env.get_array_length(&all)? {
            let device = env.get_object_array_element(&all, at)?;
            let its = number(env, &device, "getDeviceId")?;
            env.delete_local_ref(device)?;
            if its == id {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

/// Opens the device and takes its printing channel; `None` when Android does not give it.
fn connect(found: &Found) -> Jni<Option<Cable>> {
    nsh::with_env(|env| {
        let context = application(env)?;
        let Some(manager) = manager(env, &context)? else {
            return Ok(None);
        };
        let device = found.device.as_obj();
        let interface = part(env, device, "getInterface", INTERFACE, found.channel.index)?;
        let end = |env: &mut JNIEnv<'_>, at: Option<usize>| -> Jni<Option<GlobalRef>> {
            let Some(at) = at else { return Ok(None) };
            let end = part(env, &interface, "getEndpoint", ENDPOINT, at)?;
            env.new_global_ref(end).map(Some)
        };
        let Some(out) = end(env, found.channel.bulk_out)? else {
            return Ok(None);
        };
        let back = end(env, found.channel.bulk_in)?;
        let packet = match &back {
            Some(back) => number(env, back.as_obj(), "getMaxPacketSize")?,
            None => 0,
        };
        let connection = env
            .call_method(
                &manager,
                "openDevice",
                "(Landroid/hardware/usb/UsbDevice;)Landroid/hardware/usb/UsbDeviceConnection;",
                &[JValue::Object(device)],
            )?
            .l()?;
        if connection.is_null() {
            return Ok(None);
        }
        // From here on, dropping it closes the device.
        let mut cable = Cable {
            id: found.id,
            connection: env.new_global_ref(connection)?,
            interface: env.new_global_ref(&interface)?,
            claimed: false,
            out,
            back,
            packet: usize::try_from(packet).unwrap_or(0),
        };
        cable.claimed = env
            .call_method(
                cable.connection.as_obj(),
                "claimInterface",
                format!("({INTERFACE}Z)Z"),
                &[JValue::Object(&interface), JValue::Bool(1)],
            )?
            .z()?;
        if !cable.claimed {
            return Ok(None);
        }
        // Only when the channel is not the one in use already: some printers do not know the
        // request.
        if number(env, &interface, "getAlternateSetting")? != 0 {
            env.call_method(
                cable.connection.as_obj(),
                "setInterface",
                format!("({INTERFACE})Z"),
                &[JValue::Object(&interface)],
            )?;
        }
        Ok(Some(cable))
    })
}

impl AndroidUsb {
    fn questions(&self) -> std::sync::MutexGuard<'_, HashMap<i32, Instant>> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the user allows the printer, asking when they were not asked yet, for as long as
    /// `timeout`.
    fn may_use(&self, found: &Found, timeout: Duration) -> Jni<bool> {
        if found.allowed {
            return Ok(true);
        }
        let asked = {
            let mut questions = self.questions();
            match questions.get(&found.id) {
                Some(at) => *at,
                None => {
                    let now = Instant::now();
                    questions.insert(found.id, now);
                    drop(questions);
                    ask(&found.device)?;
                    now
                }
            }
        };
        let deadline = Instant::now() + timeout;
        while asked.elapsed() < DECIDING && Instant::now() < deadline {
            std::thread::sleep(LOOK_AGAIN);
            if is_allowed(&found.device)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl UsbBus for AndroidUsb {
    fn printers(&self) -> Result<Vec<UsbPrinter>, TransportError> {
        self.questions().clear();
        let found = printers().map_err(|e| failed(&e))?;
        Ok(found.into_iter().map(|f| f.about).collect())
    }

    fn open(&self, which: &UsbSettings, timeout: Duration) -> Result<Box<dyn UsbPipe>, TransportError> {
        let name = which.describe();
        let found = printers()
            .map_err(|e| failed(&e))?
            .into_iter()
            .find(|f| which.is(&f.about))
            .ok_or_else(|| TransportError::Unreachable(format!("{name} is not plugged in, or off")))?;
        if !self.may_use(&found, timeout).map_err(|e| failed(&e))? {
            return Err(TransportError::Unreachable(format!(
                "Android was not told that Sale OS may use {name}"
            )));
        }
        match connect(&found).map_err(|e| failed(&e))? {
            Some(cable) => Ok(Box::new(cable)),
            None => Err(TransportError::Busy(format!("{name} is used by another app"))),
        }
    }
}

/// An open printer. Its transfers block, up to their time.
struct Cable {
    id: i32,
    connection: GlobalRef,
    interface: GlobalRef,
    claimed: bool,
    out: GlobalRef,
    back: Option<GlobalRef>,
    /// The most in one packet from the printer.
    packet: usize,
}

/// `UsbDeviceConnection.bulkTransfer`: how many bytes went, negative when it failed or its time
/// was over.
fn transfer(
    env: &mut JNIEnv<'_>,
    connection: &GlobalRef,
    end: &GlobalRef,
    bytes: &JByteArray<'_>,
    timeout: Duration,
) -> Jni<i32> {
    let length = env.get_array_length(bytes)?;
    // 0 would wait for ever.
    let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX).max(1);
    env.call_method(
        connection.as_obj(),
        "bulkTransfer",
        format!("({ENDPOINT}[BII)I"),
        &[
            JValue::Object(end.as_obj()),
            JValue::Object(bytes),
            JValue::Int(length),
            JValue::Int(ms),
        ],
    )?
    .i()
}

impl Cable {
    /// Why a transfer started at `started` gave nothing, as Android does not tell.
    fn why(&self, started: Instant, timeout: Duration) -> io::Error {
        if !is_plugged_in(self.id).unwrap_or(false) {
            io::Error::new(
                io::ErrorKind::NotConnected,
                "the printer was unplugged or switched off",
            )
        } else if started.elapsed() + LOOK_AGAIN >= timeout {
            io::ErrorKind::TimedOut.into()
        } else {
            io::Error::other("the printer did not take the data")
        }
    }
}

impl UsbPipe for Cable {
    fn answers(&self) -> bool {
        self.back.is_some()
    }

    fn write(&mut self, bytes: &[u8], timeout: Duration) -> io::Result<usize> {
        let started = Instant::now();
        let went = nsh::with_env(|env| {
            let data = env.byte_array_from_slice(bytes)?;
            transfer(env, &self.connection, &self.out, &data, timeout)
        })
        .map_err(|e| io::Error::other(e.to_string()))?;
        usize::try_from(went).map_err(|_| self.why(started, timeout))
    }

    fn read(&mut self, room: usize, timeout: Duration) -> io::Result<Vec<u8>> {
        let Some(back) = &self.back else {
            return Ok(Vec::new());
        };
        let started = Instant::now();
        let room = i32::try_from(room.max(self.packet)).unwrap_or(i32::MAX);
        let got = nsh::with_env(|env| {
            let data = env.new_byte_array(room)?;
            let came = transfer(env, &self.connection, back, &data, timeout)?;
            let Ok(came) = usize::try_from(came) else {
                return Ok(None);
            };
            let mut data = env.convert_byte_array(&data)?;
            data.truncate(came);
            Ok(Some(data))
        })
        .map_err(|e| io::Error::other(e.to_string()))?;
        match got {
            Some(data) => Ok(data),
            // Mostly a printer with nothing to say.
            None => match self.why(started, timeout) {
                e if e.kind() == io::ErrorKind::NotConnected => Err(e),
                _ => Ok(Vec::new()),
            },
        }
    }
}

impl Drop for Cable {
    fn drop(&mut self) {
        let closed = nsh::with_env(|env| {
            if self.claimed {
                env.call_method(
                    self.connection.as_obj(),
                    "releaseInterface",
                    format!("({INTERFACE})Z"),
                    &[JValue::Object(self.interface.as_obj())],
                )?;
            }
            env.call_method(self.connection.as_obj(), "close", "()V", &[])?;
            Ok(())
        });
        if let Err(e) = closed {
            tracing::warn!("the USB printer was not closed: {e}");
        }
    }
}
