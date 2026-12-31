//! What is connected to this till: the receipt printer with its drawer, scanners that do not
//! type, the customer display, the scale and the card terminal.

mod forms;

use super::{Desk, categories};
use crate::till::receipts::failure;
use crate::till::records::{self, Loaded};
use crate::ui::{self, Kind as Look, Tone, Width, icons, stack};
use nsh_core::prelude::*;
use pos_domain::catalog::Tint;
use pos_domain::{CategoryId, DeviceId};
use pos_runtime::api::device::{
    DeviceDto, DeviceInputDto, DisplayStatusDto, PrinterStatusDto, ScaleStatusDto, ScannerStatusDto,
};
use pos_runtime::api::{config, device, orders};
use pos_runtime::{ApiError, AppServices};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// USB scanners in HID-POS mode have a role of their own beside the serial one.
const HID: &str = "hidpos";
/// The printer that prints the receipts. The others make tickets for the kitchen.
const MAIN: &str = "main";
/// How often the page looks whether something was plugged in or switched off.
const LOOK: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Printer,
    /// Of the kitchen or the bar. There can be several.
    Kitchen,
    Serial,
    Usb,
    Display,
    Scale,
    Terminal,
}

const KINDS: [Kind; 6] = [
    Kind::Printer,
    Kind::Serial,
    Kind::Usb,
    Kind::Display,
    Kind::Scale,
    Kind::Terminal,
];

impl Kind {
    fn name(self) -> String {
        match self {
            Kind::Printer => t!("settings.receipt_printer"),
            Kind::Kitchen => t!("orders.kitchen_printer"),
            Kind::Serial => t!("settings.serial_scanner"),
            Kind::Usb => t!("settings.usb_hid_pos_scanner"),
            Kind::Display => t!("settings.customer_display"),
            Kind::Scale => t!("settings.scale"),
            Kind::Terminal => t!("settings.card_terminal"),
        }
    }

    /// What it is without one.
    fn without(self) -> String {
        match self {
            Kind::Printer => t!("settings.no_printer_receipts_can_be_previewed"),
            Kind::Kitchen => t!("orders.prints_what_is_ordered"),
            Kind::Serial => t!("settings.only_for_a_scanner_on_a"),
            Kind::Usb => t!("settings.only_for_a_scanner_set_to"),
            Kind::Display => t!("settings.shows_the_customer_each_item_and"),
            Kind::Scale => t!("settings.weighs_what_is_sold_by_weight"),
            Kind::Terminal => t!("settings.a_card_machine_of_its_own"),
        }
    }

    fn icon(self) -> ImageAsset {
        match self {
            Kind::Printer => icons::PRINTER,
            Kind::Kitchen => icons::CHEF_HAT,
            Kind::Serial | Kind::Usb => icons::SCAN_BARCODE,
            Kind::Display => icons::MONITOR,
            Kind::Scale => icons::SCALE,
            Kind::Terminal => icons::CREDIT_CARD,
        }
    }

    fn tint(self) -> Tint {
        match self {
            Kind::Printer => Tint::Blue,
            Kind::Kitchen => Tint::Clay,
            Kind::Serial | Kind::Usb => Tint::Teal,
            Kind::Display => Tint::Violet,
            Kind::Scale => Tint::Amber,
            Kind::Terminal => Tint::Green,
        }
    }

    /// The runtime's names of its kind and role.
    fn stored(self) -> (&'static str, Option<&'static str>) {
        match self {
            Kind::Printer | Kind::Kitchen => ("receipt_printer", None),
            Kind::Serial => ("scanner", None),
            Kind::Usb => ("scanner", Some(HID)),
            Kind::Display => ("customer_display", None),
            Kind::Scale => ("scale", None),
            Kind::Terminal => ("payment_terminal", None),
        }
    }

    fn is(self, d: &DeviceDto) -> bool {
        let (kind, role) = self.stored();
        d.kind == kind
            && (d.role == HID) == (role == Some(HID))
            && (kind != "receipt_printer" || (d.role == MAIN) == (self == Kind::Printer))
    }

    /// Phones and tablets have no serial or raw USB ports.
    fn offered(self) -> bool {
        os().is_desktop() || matches!(self, Kind::Printer | Kind::Kitchen | Kind::Terminal)
    }
}

/// How each device is doing. Asking can take seconds: a printer that is switched off does not
/// refuse, it just never answers. So the list of devices never waits for this.
#[derive(PartialEq)]
struct Live {
    printer: PrinterStatusDto,
    scanners: Vec<ScannerStatusDto>,
    display: DisplayStatusDto,
    scale: ScaleStatusDto,
}

async fn look(s: Arc<AppServices>) -> Result<Live, ApiError> {
    let (printer, scanners, display, scale) = tokio::try_join!(
        device::printer_status(&s),
        device::scanner_status(&s),
        device::display_status(&s),
        device::scale_status(&s),
    )?;
    Ok(Live {
        printer,
        scanners,
        display,
        scale,
    })
}

/// The state of a device that has not answered yet.
const ASKING: &str = "asking";

impl Live {
    /// Where it is, and its state as the runtime names it, with why.
    fn state(&self, kind: Kind, device: Option<&DeviceDto>) -> (Option<String>, String, Option<String>) {
        match kind {
            Kind::Printer => (
                self.printer.target.clone(),
                self.printer.state.clone(),
                self.printer.message.clone(),
            ),
            Kind::Display => (
                self.display.target.clone(),
                self.display.state.clone(),
                self.display.message.clone(),
            ),
            Kind::Scale => (
                self.scale.target.clone(),
                self.scale.state.clone(),
                self.scale.message.clone(),
            ),
            Kind::Serial | Kind::Usb => device
                .and_then(|d| self.scanners.iter().find(|s| s.device_id == d.device_id))
                .map(|s| (Some(s.target.clone()), s.state.clone(), s.message.clone()))
                .unwrap_or_default(),
            Kind::Terminal | Kind::Kitchen => (None, "ready".into(), None),
        }
    }
}

#[derive(Clone, Copy)]
struct Bench {
    desk: Desk,
    devices: Loaded<Vec<DeviceDto>>,
    live: Loaded<Live>,
    /// The device being set up, with what is stored of it.
    open: Signal<Option<(Kind, Option<DeviceDto>)>>,
    /// Which one a test is running for.
    testing: Signal<Option<Kind>>,
    /// What the last test said.
    result: Signal<Option<(Kind, Tone, String)>>,
}

impl Bench {
    /// A device was added, changed or removed: what was known of its state is no longer true.
    fn changed(self) {
        self.result.set(None);
        self.devices.again();
        self.live.afresh();
        // Whether anything prints for the kitchen decides what the checkout offers.
        self.desk.till.load_preferences();
    }

    fn show(self, what: Option<(Kind, Option<DeviceDto>)>) {
        batch(|| {
            self.desk.problem.set(None);
            self.open.set(what);
        });
    }

    /// Keeps the device that is open.
    fn save(self, name: String, config: &Value) {
        let Some((kind, was)) = self.open.get_untracked() else {
            return;
        };
        let (stored, role) = kind.stored();
        let role = match (&was, kind) {
            (Some(d), _) => Some(d.role.clone()),
            (None, Kind::Kitchen) => Some(self.free_role()),
            _ => role.map(str::to_owned),
        };
        let input = DeviceInputDto {
            device_id: was.as_ref().map(|d| d.device_id),
            kind: stored.into(),
            role,
            name: name.clone(),
            config: config.clone(),
            enabled: true,
            base_version: was.as_ref().map(|d| d.version),
        };
        self.desk.run(
            move |s| async move { device::device_save(&s, input).await },
            move |answer| match answer {
                Ok(_) => {
                    self.show(None);
                    self.changed();
                    self.desk.till.notices.done(match kind {
                        Kind::Printer => t!("settings.saved_the_next_receipt_prints_here"),
                        Kind::Kitchen => t!("orders.saved_orders_print_here", name = name),
                        Kind::Serial => t!("settings.saved_scans_from_this_port_go"),
                        Kind::Usb => t!("settings.saved_scans_from_name_go_to", name = name),
                        Kind::Display => t!("settings.saved_the_display_greets_customers_and"),
                        Kind::Scale => t!("settings.saved_items_sold_by_weight_are"),
                        Kind::Terminal => t!("settings.saved_card_terminal_appears_at_payment"),
                    });
                }
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    /// "kitchen", "kitchen-2", …
    fn free_role(self) -> String {
        let taken: Vec<String> = untracked(|| self.devices.get())
            .map(|all| all.iter().map(|d| d.role.clone()).collect())
            .unwrap_or_default();
        std::iter::once("kitchen".to_owned())
            .chain((2..).map(|n| format!("kitchen-{n}")))
            .find(|r| !taken.contains(r))
            .unwrap_or_default()
    }

    fn remove(self, d: &DeviceDto) {
        let id = d.device_id;
        self.desk.run(
            move |s| async move { device::device_remove(&s, id).await },
            move |answer| {
                if let Err(e) = answer {
                    self.desk.till.report(&e);
                }
                self.changed();
            },
        );
    }

    fn test(self, kind: Kind) {
        batch(|| {
            self.testing.set(Some(kind));
            self.result.set(None);
        });
        self.desk.run(
            move |s| async move { try_out(&s, kind).await },
            move |answer| {
                self.testing.set(None);
                self.live.again();
                match answer {
                    Ok(said) => {
                        let (good, says) = said.says();
                        let tone = if good { Tone::Good } else { Tone::Warning };
                        self.result.set(Some((kind, tone, says)));
                    }
                    Err(e) => self.desk.till.report(&e),
                }
            },
        );
    }
}

/// What came of a test.
enum Tried {
    Print { good: bool, says: String },
    Display { good: bool, says: String },
    Scale(device::ScaleTestDto),
}

async fn try_out(s: &AppServices, kind: Kind) -> Result<Tried, ApiError> {
    Ok(match kind {
        Kind::Display => {
            let t = device::display_test(s).await?;
            Tried::Display {
                good: t.outcome == "shown",
                says: t.message,
            }
        }
        Kind::Scale => Tried::Scale(device::scale_test(s).await?),
        _ => {
            let t = device::printer_test(s).await?;
            Tried::Print {
                good: t.outcome == "printed",
                says: t.message,
            }
        }
    })
}

impl Tried {
    fn says(self) -> (bool, String) {
        match self {
            Tried::Print { good: true, .. } => (true, t!("settings.printed_check_that_the_ruler")),
            // Why not is the printer's own word for it.
            Tried::Print { says, .. } => {
                let reason = says.split_once(": ").map_or(says.as_str(), |(_, why)| why);
                (false, t!("settings.the_printer_did_not_confirm", reason = reason))
            }
            Tried::Display { good: true, .. } => (true, t!("settings.sent_the_display_should_show_sale")),
            Tried::Display { says, .. } => (false, t!("settings.the_display_did_not_take_it", reason = says)),
            Tried::Scale(t) => {
                let weight = t.weight_grams.as_deref().map(grams);
                match (t.outcome.as_str(), weight) {
                    ("stable", Some(w)) => (true, t!("settings.the_scale_reads_weight_stable", weight = w)),
                    ("moving", Some(w)) => (true, t!("settings.the_scale_reads_weight_and_is", weight = w)),
                    ("moving", None) => (true, t!("settings.the_scale_is_still_moving")),
                    ("overload", _) => (false, t!("settings.the_scale_says_it_is_overloaded")),
                    ("underload", _) => (false, t!("settings.the_scale_reads_below_its_range")),
                    _ => (
                        false,
                        t!(
                            "settings.the_scale_did_not_answer_reason",
                            reason = t.message.unwrap_or_default()
                        ),
                    ),
                }
            }
        }
    }
}

/// `1250.5` grams as `1.2505 kg`, `250` as `250 g`.
fn grams(g: &str) -> String {
    let (sign, digits) = g.strip_prefix('-').map_or(("", g), |d| ("−", d));
    let (whole, rest) = digits.split_once('.').unwrap_or((digits, ""));
    match whole.parse::<u64>() {
        Ok(n) if n >= 1000 => {
            let part = format!("{:03}{rest}", n % 1000);
            match part.trim_end_matches('0') {
                "" => format!("{sign}{} kg", n / 1000),
                part => format!("{sign}{}.{part} kg", n / 1000),
            }
        }
        _ => format!("{sign}{digits} g"),
    }
}

pub(super) fn devices() -> impl IntoElement {
    let desk = Desk::new();
    let bench = Bench {
        desk,
        devices: records::load(
            desk.till,
            || (),
            |s, ()| async move { device::devices_list(&s).await },
        ),
        live: records::load(desk.till, || (), |s, ()| look(s)),
        open: signal(None),
        testing: signal(None),
        result: signal(None),
    };
    set_interval(LOOK, move || {
        // Asking again would throw away an answer that is still on its way.
        if bench.testing.with_untracked(Option::is_none) && !untracked(|| bench.live.busy()) {
            bench.live.again();
        }
    });
    view()
        .gap_3()
        .child(bench.devices.show(move |devices| {
            let devices = devices.clone();
            dynamic(move || {
                let live = bench.live.get();
                untracked(|| {
                    let lines = KINDS.into_iter().filter(|k| k.offered()).map(|kind| {
                        let device = devices.iter().find(|d| kind.is(d));
                        line(bench, device.cloned(), live.as_deref(), kind)
                    });
                    Some(stack(lines).into_element())
                })
            })
        }))
        .child(when(
            move || desk.till.reads(|p| p.orders),
            move || kitchens(bench),
        ))
        .child(ui::caption(|| t!("settings.scanners_that_type_need_nothing")))
        .child(dynamic(move || {
            bench
                .open
                .get()
                .map(|(kind, was)| untracked(|| set_up(bench, kind, was.as_ref())))
        }))
}

/// The printers of the kitchen and the bar, with what each prints.
fn kitchens(bench: Bench) -> impl IntoElement {
    let names = signal(Vec::new());
    spawn(async move {
        if let Ok(found) = bench
            .desk
            .till
            .ask(|s| async move { config::categories_list(&s).await })
            .await
        {
            names.try_set(categories::named(&found));
        }
    });
    let result = signal(None::<(DeviceId, Tone, String)>);
    let test = move |id: DeviceId| {
        result.set(None);
        bench.desk.run(
            move |s| async move { orders::kitchen_printer_test(&s, id).await },
            move |answer| match answer {
                Ok(device::PrintedDto::Printed) => {
                    result.set(Some((id, Tone::Good, t!("receipts.printed_2"))));
                }
                Ok(device::PrintedDto::Failed { why }) => {
                    result.set(Some((id, Tone::Warning, failure(Some(&why)))));
                }
                Ok(device::PrintedDto::Uncertain) => result.set(Some((
                    id,
                    Tone::Warning,
                    t!("receipts.print_status_unknown_did_it_print"),
                ))),
                Err(e) => bench.desk.till.report(&e),
            },
        );
    };
    ui::part(
        || t!("orders.kitchen_and_bar"),
        view()
            .gap_3()
            .child(bench.devices.show(move |all| {
                let rows = all
                    .iter()
                    .filter(|d| d.kind == "receipt_printer")
                    .filter_map(|d| {
                        let kind = if d.role == MAIN {
                            Kind::Printer
                        } else {
                            Kind::Kitchen
                        };
                        // The receipt printer only where it does this too.
                        let route = d.config.get("kitchen")?.clone();
                        Some(kitchen(bench, d.clone(), kind, route, names, result, test))
                    });
                stack(rows)
            }))
            .child(ui::muted(|| t!("orders.each_printer_prints_its_categories")))
            .child(ui::row().child(ui::icon_button(
                Look::Secondary,
                icons::PLUS,
                || t!("orders.add_a_kitchen_printer"),
                move || bench.show(Some((Kind::Kitchen, None))),
            ))),
    )
}

fn kitchen(
    bench: Bench,
    d: DeviceDto,
    kind: Kind,
    route: Value,
    names: Signal<Vec<(CategoryId, String)>>,
    result: Signal<Option<(DeviceId, Tone, String)>>,
    test: impl Fn(DeviceId) + Copy + 'static,
) -> AnyElement {
    let id = d.device_id;
    let name = d.name.clone();
    let spoken = name.clone();
    let takes: Vec<CategoryId> = route
        .get("categories")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|c| c.as_str()?.parse().ok()).collect())
        .unwrap_or_default();
    let rest = route["everythingElse"].as_bool().unwrap_or_default();
    let prints = move || {
        let mut all: Vec<String> = names.with(|n| {
            n.iter()
                .filter(|(id, _)| takes.contains(id))
                .map(|(_, name)| name.clone())
                .collect()
        });
        if rest {
            all.push(t!("orders.everything_else"));
        }
        all.join(", ")
    };
    let stored = stored(d);
    view()
        .role(AccessibilityRole::Group)
        .label(SharedString::from(spoken))
        .child(
            ui::row()
                .flex_wrap()
                .gap_x_3()
                .gap_y_2()
                .px_5()
                .py_3()
                .child(ui::mark(icons::CHEF_HAT, Tint::Clay, ui::Slot::Small))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(200.0))
                        .child(ui::strong(name.clone()))
                        .child(ui::caption(prints)),
                )
                .child(
                    ui::button(Look::Secondary, || t!("settings.test_print"), move || test(id))
                        .disabled(move || bench.desk.busy.get()),
                )
                .child(
                    ui::more_menu(move || t!("settings.actions_for_name", name = name.clone()))
                        .child(ui::menu_action(
                            icons::PENCIL,
                            || t!("settings.change"),
                            || false,
                            move || bench.show(Some((kind, stored.with(|d| Some(d.clone()))))),
                        ))
                        .children((kind == Kind::Kitchen).then(|| {
                            ui::menu_action(
                                icons::TRASH_2,
                                || t!("common.remove"),
                                || false,
                                move || stored.with(|d| bench.remove(d)),
                            )
                        })),
                ),
        )
        .child(dynamic(move || {
            let (_, tone, says) = result.get().filter(|(of, ..)| *of == id)?;
            Some(view().px_5().pb_3().child(ui::banner(tone, says)).into_element())
        }))
        .into_element()
}

fn line(bench: Bench, device: Option<DeviceDto>, live: Option<&Live>, kind: Kind) -> AnyElement {
    let set = device.is_some();
    let (target, state, why) = live
        .map(|l| l.state(kind, device.as_ref()))
        .unwrap_or_else(|| (None, ASKING.into(), None));
    let named = device.as_ref().map(|d| d.name.clone());
    let detail = move || match (&named, &target) {
        (Some(name), Some(at)) if !name.contains(at.as_str()) => format!("{name} · {at}"),
        (Some(name), _) => name.clone(),
        (None, _) => kind.without(),
    };
    let drawer = kind == Kind::Printer && set && live.is_some_and(|l| l.printer.drawer);
    let (tone, word) = match state.as_str() {
        "ready" => (Tone::Good, "settings.ready"),
        "warning" => (Tone::Warning, "settings.needs_attention"),
        "offline" => (Tone::Danger, "settings.not_working"),
        // A printer that cannot be asked prints all the same.
        ASKING => (Tone::Neutral, "settings.waiting_for_it"),
        _ if kind == Kind::Printer => (Tone::Neutral, "settings.connected_one_way"),
        _ => (Tone::Neutral, "settings.waiting_for_it"),
    };
    let tests = matches!(kind, Kind::Printer | Kind::Display | Kind::Scale);
    let stored = stored(device);
    view()
        .role(AccessibilityRole::Group)
        .label(move || SharedString::from(kind.name()))
        .child(
            ui::row()
                .flex_wrap()
                .content_center()
                .gap_x_3()
                .gap_y_2()
                .px_5()
                .py_3()
                .child(ui::mark(kind.icon(), kind.tint(), ui::Slot::Small))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(220.0))
                        .child(ui::strong(move || kind.name()))
                        .child(ui::caption(detail))
                        .children(
                            drawer.then(|| ui::caption(|| t!("settings.the_cash_drawer_opens_through_it"))),
                        )
                        .children(
                            why.filter(|_| set && tone != Tone::Good)
                                .map(|why| ui::toned(tone, why)),
                        ),
                )
                .children(set.then(|| ui::badge(tone, move || t!(word))))
                .children((set && tests).then(|| {
                    ui::button(
                        Look::Secondary,
                        move || {
                            if bench.testing.get() == Some(kind) {
                                t!("settings.testing")
                            } else {
                                match kind {
                                    Kind::Printer | Kind::Kitchen => t!("settings.test_print"),
                                    Kind::Display => t!("settings.test_display"),
                                    _ => t!("settings.test_scale"),
                                }
                            }
                        },
                        move || bench.test(kind),
                    )
                    .disabled(move || bench.desk.busy.get())
                }))
                .child(if set {
                    ui::more_menu(move || t!("settings.actions_for_name", name = kind.name()))
                        .children((kind != Kind::Terminal).then(|| {
                            ui::menu_action(
                                icons::PENCIL,
                                || t!("settings.change"),
                                || false,
                                move || bench.show(Some((kind, stored.with(|d| d.clone())))),
                            )
                        }))
                        .child(ui::menu_action(
                            icons::TRASH_2,
                            || t!("common.remove"),
                            || false,
                            move || {
                                if let Some(d) = stored.with(|d| d.clone()) {
                                    bench.remove(&d);
                                }
                            },
                        ))
                        .into_element()
                } else {
                    ui::button(
                        Look::Secondary,
                        || t!("settings.set_up"),
                        move || bench.show(Some((kind, None))),
                    )
                    .accessibility_label(move || {
                        Some(SharedString::from(t!("settings.set_up_name", name = kind.name())))
                    })
                    .into_element()
                }),
        )
        .child(dynamic(move || {
            bench
                .result
                .get()
                .filter(|(k, ..)| *k == kind)
                .map(|(_, tone, says)| view().px_5().pb_3().child(ui::banner(tone, says)).into_element())
        }))
        .into_element()
}

fn set_up(bench: Bench, kind: Kind, was: Option<&DeviceDto>) -> AnyElement {
    // What is stored may be from an older version: anything not understood starts afresh.
    let config = was.map_or(Value::Null, |d| d.config.clone());
    let form = match kind {
        Kind::Printer | Kind::Kitchen => {
            forms::printer(bench, was, &config, kind == Kind::Kitchen).into_element()
        }
        Kind::Serial => forms::scanner(bench, &config).into_element(),
        Kind::Usb => forms::usb(bench).into_element(),
        Kind::Display => forms::display(bench, &config).into_element(),
        Kind::Scale => forms::scale(bench, &config).into_element(),
        Kind::Terminal => view()
            .gap_4()
            .child(ui::body(|| t!("settings.a_card_machine_that_is_not")))
            .child(forms::actions(
                bench,
                || t!("settings.use_the_sandbox_terminal_practice_mode"),
                || true,
                move || {
                    bench.save("Sandbox card terminal".into(), &json!({ "provider": "sandbox" }));
                },
            ))
            .into_element(),
    };
    ui::modal(
        move || kind.name(),
        Width::Medium,
        move || bench.show(None),
        view().gap_4().child(bench.desk.trouble()).child(form),
    )
    .into_element()
}

#[cfg(test)]
mod tests {
    use super::grams;

    #[test]
    fn a_weight_reads_in_kilograms_from_one_kilogram() {
        assert_eq!(grams("250"), "250 g");
        assert_eq!(grams("1000"), "1 kg");
        assert_eq!(grams("1050.5"), "1.0505 kg");
        assert_eq!(grams("-1250"), "−1.25 kg");
    }
}
