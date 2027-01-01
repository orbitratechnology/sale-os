//! The camera as a scanner, on phones and tablets: a live view that reads barcodes, and sends each
//! where a scan goes.

use super::checkout::cart::{Cart, cart, new_scan};
use super::checkout::{amount, full_name};
use super::native::native;
use super::state::{Till, till};
use crate::ui::{self, Kind, Tone, icons};
use nsh_base::theme;
use nsh_core::{LiveRegion, prelude::*};
use nsh_scanner::{BarcodeFormat, DENIED, DetectedBarcode, ScannerViewEvent, scan_area, scanner_view};
use pos_runtime::dto::ScanSourceDto;

/// What shops scan: retail codes, the codes of cartons and labels, and QR.
const FORMATS: [BarcodeFormat; 8] = [
    BarcodeFormat::Ean13,
    BarcodeFormat::Ean8,
    BarcodeFormat::UpcA,
    BarcodeFormat::UpcE,
    BarcodeFormat::Code128,
    BarcodeFormat::Code39,
    BarcodeFormat::Itf,
    BarcodeFormat::QrCode,
];

/// How long the view stays open.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Reads {
    /// Until one code is read, for a field that takes one.
    One,
    /// Until it is closed: each code is one more item of the sale.
    Many,
    /// Until one code is read, into the text of a field; also before the till is open.
    Into(Signal<String>),
}

/// `field` with a button beside it that scans with the camera, where there is one.
pub fn beside(field: impl IntoElement) -> View {
    ui::row()
        .flex_1()
        .min_w(px(200.0))
        .gap_2()
        .child(field)
        .child(button())
}

/// Scans one code with the camera; not there on a device without one.
pub fn button() -> impl IntoElement {
    button_for(|| ())
}

/// The same, for one of several places a scan could go: `choose` makes it this one.
pub fn button_for(choose: impl Fn() + Copy + 'static) -> impl IntoElement {
    opener(Reads::One, || false, choose)
}

/// `field` with a button beside it that scans a code into its text.
pub fn beside_text(field: impl IntoElement, text: Signal<String>) -> View {
    ui::row()
        .items_start()
        .gap_2()
        .child(view().flex_1().min_w(px(0.0)).child(field))
        .child(opener(Reads::Into(text), || false, || ()))
}

/// The checkout's: scans one item after another until it is closed.
pub fn selling_button() -> impl IntoElement {
    let cart = cart();
    // While money is taken the cart stays as it is.
    opener(Reads::Many, move || cart.paying() && !cart.done(), || ())
}

fn opener(
    reads: Reads,
    off: impl Fn() -> bool + Copy + 'static,
    choose: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    let here = native();
    when(
        move || here.has_camera(),
        move || {
            let open = signal(false);
            let press = move || {
                choose();
                open.set(true);
            };
            view()
                .child(
                    ui::tool_button(icons::CAMERA, || t!("common.scan_with_the_camera"), press)
                        .disabled(off)
                        .w(ui::tall_height())
                        .min_h(ui::tall_height())
                        .border_1()
                        .border_color(move || theme().border),
                )
                .child(when(
                    move || open.get(),
                    move || live(reads, move || open.set(false)),
                ))
        },
    )
}

/// The camera over the whole window. The bars are the app's own colours, so their words can be
/// read whatever the camera sees.
fn live(reads: Reads, close: impl Fn() + Copy + 'static) -> impl IntoElement {
    let store = till();
    // Before the till is open there is no bill.
    let cart = match reads {
        Reads::Into(_) => None,
        Reads::One | Reads::Many => Some(cart()),
    };
    let trouble = signal(None::<String>);
    let running = signal(true);
    let (has_light, light) = (signal(false), signal(false));
    let read_any = signal(false);

    let take = move |codes: &[DetectedBarcode]| {
        let Some(code) = pick(codes) else {
            return;
        };
        store.used();
        haptic(Haptic::Notification(HapticNotification::Success));
        read_any.set(true);
        if reads != Reads::Many {
            close();
        }
        match (reads, cart) {
            (Reads::Into(text), _) => text.set(code),
            (_, Some(cart)) if !store.heard(&code) => {
                cart.submit(code, new_scan(), ScanSourceDto::Scanner);
            }
            _ => {}
        }
    };
    // The camera tries again when it is turned off and on. Not in the button's own handler: the
    // button is gone as soon as it is pressed, and what it started with it.
    effect(move || {
        if !running.get() {
            spawn(async move {
                next_frame().await;
                running.try_set(true);
            });
        }
    });
    let retry = move || {
        trouble.set(None);
        running.set(false);
    };
    if let (Reads::Many, Some(cart)) = (reads, cart) {
        // A question of the checkout (a weight, a manager's PIN) is answered first. The view
        // closes for it, as a camera that starts again reads what is still before it again.
        effect(move || {
            if cart.asking().is_some() || store.waiting().is_some() || !store.at_till() {
                close();
            }
        });
    }

    let lamp = when(
        move || has_light.get() && trouble.with(Option::is_none),
        move || {
            when(
                move || light.get(),
                move || {
                    ui::tool_button(
                        icons::FLASHLIGHT_OFF,
                        || t!("common.turn_the_light_off"),
                        move || light.set(false),
                    )
                },
            )
            .otherwise(move || {
                ui::tool_button(
                    icons::FLASHLIGHT,
                    || t!("common.turn_the_light_on"),
                    move || light.set(true),
                )
            })
        },
    );
    let picture = scanner_view()
        .flex_1()
        .bg(move || theme().muted)
        .active(running)
        .formats(FORMATS.to_vec())
        .torch(light)
        .accessibility_label(|| Some(SharedString::from(t!("common.camera_view"))))
        .on_scan(move |event: &ScannerViewEvent| {
            if let ScannerViewEvent::Scan { codes, .. } = event {
                take(codes);
            }
        })
        .on_ready(move |event: &ScannerViewEvent| {
            if let ScannerViewEvent::Ready { torch, .. } = event {
                has_light.set(*torch);
                trouble.set(None);
            }
        })
        .on_error(move |event: &ScannerViewEvent| {
            if let ScannerViewEvent::Error { code, message, .. } = event {
                tracing::warn!(why = %code, error = %message, "the camera stopped");
                trouble.set(Some(code.clone()));
            }
        })
        // Always there: the scanner fails when it goes together with an area put in later.
        .child(frame());

    ui::whole_window(
        || t!("common.scan_with_the_camera"),
        close,
        lamp,
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(picture)
                    .child(dynamic(move || {
                        trouble
                            .get()
                            .map(|code| no_camera(code == DENIED, retry).into_element())
                    })),
            )
            .child(
                view()
                    .pt_3()
                    .px_4()
                    .pb_safe_area_plus(px(12.0))
                    .child(match (reads, cart) {
                        (Reads::Many, Some(cart)) => progress(cart, read_any, close).into_element(),
                        (Reads::Into(_), _) => {
                            ui::muted(|| t!("common.point_the_camera_at_the_code")).into_element()
                        }
                        _ => hint().into_element(),
                    }),
            ),
    )
}

/// Which code of a picture is meant. A product's barcode is, not the QR code of an advertisement
/// beside it.
fn pick(codes: &[DetectedBarcode]) -> Option<String> {
    codes
        .iter()
        .find(|c| c.format != BarcodeFormat::QrCode)
        .or_else(|| codes.first())
        .map(|c| c.raw_value.clone())
}

/// The part of the picture that is read, wide as barcodes are; the rest is dimmed.
fn frame() -> impl IntoElement {
    let dim = || view().bg(ui::scrim);
    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
        .child(dim().flex_1())
        .child(
            view()
                .flex_row()
                .h(relative(0.45))
                .max_h(px(280.0))
                .child(dim().flex_1())
                .child(
                    scan_area()
                        .w(relative(0.86))
                        .max_w(px(480.0))
                        .border_2()
                        .border_color(move || theme().primary),
                )
                .child(dim().flex_1()),
        )
        .child(dim().flex_1())
}

/// Why there is no picture, and what helps.
fn no_camera(denied: bool, retry: impl Fn() + Copy + 'static) -> impl IntoElement {
    view()
        .absolute()
        .inset_0()
        .items_center()
        .justify_center()
        .gap_4()
        .p_5()
        .bg(move || theme().background)
        .role(AccessibilityRole::Alert)
        .child(
            ui::body(move || {
                if denied {
                    t!("common.sale_os_may_not_use_the_camera")
                } else {
                    t!("common.the_camera_did_not_start")
                }
            })
            .max_w(px(420.0))
            .text_center(),
        )
        .child(if denied {
            // The camera starts by itself when the person is back from there.
            ui::button(
                Kind::Primary,
                || t!("common.open_the_settings"),
                || drop(open_app_settings()),
            )
        } else {
            ui::button(Kind::Primary, || t!("shell.try_again"), retry)
        })
}

fn hint() -> impl IntoElement {
    ui::muted(|| t!("common.point_the_camera_at_a_barcode"))
}

/// The checkout's: what the last scan did, what the sale comes to, and the way back to it.
fn progress(cart: Cart, read_any: Signal<bool>, close: impl Fn() + Copy + 'static) -> impl IntoElement {
    let store: Till = cart.till;
    view()
        .gap_3()
        .child(
            view()
                .min_h(px(44.0))
                .justify_center()
                .role(AccessibilityRole::Status)
                .accessibility_live_region(|| LiveRegion::Assertive)
                .child(dynamic(move || {
                    if !read_any.get() {
                        return Some(hint().into_element());
                    }
                    if let Some(message) = cart.message() {
                        let (tone, says) = message.says();
                        return Some(ui::body(says).text_color(move || tone.ink()).into_element());
                    }
                    let line = cart.chosen_line()?;
                    let look = line.look;
                    Some(
                        ui::row()
                            .gap_2()
                            .child(ui::picture(move || look, ui::Slot::Medium))
                            .child(
                                ui::body(full_name(&line.name, &line.label))
                                    .flex_1()
                                    .number_of_lines(2),
                            )
                            .child(ui::figure(format!("× {}", amount(&line))))
                            .child(ui::icon(icons::CIRCLE_CHECK, || Tone::Good.ink()))
                            .into_element(),
                    )
                })),
        )
        .child(
            ui::row()
                .gap_3()
                .child(
                    view()
                        .flex_1()
                        .child(ui::caption(|| t!("common.total")))
                        .child(ui::big(
                            move || cart.read(|c| store.money(c.total)).unwrap_or_default(),
                            30.0,
                        )),
                )
                .child(ui::main_button(|| t!("checkout.done"), close).min_w(px(148.0))),
        )
}
