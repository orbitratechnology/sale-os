//! The set-up of each kind of device. What is there is found and offered; only a printer that the
//! till cannot find is described by hand. What a form gives is the JSON that `pos-device-hw` reads.

use super::Bench;
use crate::till::errors::describe;
use crate::till::settings::categories;
use crate::ui::{self, Holds, Kind as Look, icons};
use nsh_base::radio_group;
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use pos_domain::CategoryId;
use pos_runtime::api::device::{DeviceDto, DiscoveryDto, LikelyDevice, PrinterProfileDto, SerialCandidate};
use pos_runtime::api::{config, device};
use serde_json::{Value, json};
use std::rc::Rc;

const BAUDS: [&str; 8] = [
    "1200", "2400", "4800", "9600", "19200", "38400", "57600", "115200",
];
const PROFILE: &str = "generic-escpos-80mm-48";

fn text_at(v: &Value, at: &str, or: &str) -> Signal<String> {
    signal(match v.pointer(at) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => or.to_owned(),
    })
}

pub(super) fn actions(
    bench: Bench,
    label: impl Fn() -> String + 'static,
    ready: impl Fn() -> bool + 'static,
    save: impl Fn() + 'static,
) -> View {
    ui::dialog_actions(
        move || bench.show(None),
        ui::button(Look::Primary, label, save).disabled(move || bench.desk.busy.get() || !ready()),
    )
}

fn pick(
    name: fn() -> String,
    items: impl Fn() -> Vec<(String, String)> + Clone + 'static,
    value: Signal<String>,
) -> View {
    ui::field(
        name,
        ui::none,
        ui::none,
        ui::choice(name, items, move || value.get(), move |v| value.set(v)),
    )
}

fn speeds() -> Vec<(String, String)> {
    BAUDS.iter().map(|b| ((*b).to_owned(), (*b).to_owned())).collect()
}

/// Two fields beside each other.
fn pair(a: View, b: View) -> View {
    view()
        .flex_row()
        .flex_wrap()
        .gap_3()
        .child(a.flex_1().min_w(px(180.0)))
        .child(b.flex_1().min_w(px(180.0)))
}

fn baud(v: Signal<String>) -> u32 {
    v.with_untracked(|b| b.parse().unwrap_or(9600))
}

/// What is seldom needed, behind a button.
fn more(rest: impl Fn() -> View + 'static) -> impl IntoElement {
    let open = signal(false);
    when(open, rest).otherwise(move || {
        ui::row().child(ui::button(
            Look::Ghost,
            || t!("settings.more_options"),
            move || open.set(true),
        ))
    })
}

// ---------- what is there ----------

/// A device the till found, and what choosing it sets.
#[derive(Clone)]
struct Found {
    /// The same as [`Printer::place`] gives for it, or the port of what is on a serial line.
    place: String,
    name: String,
    at: String,
    choose: Rc<dyn Fn()>,
}

/// It is always the same device at one place.
impl PartialEq for Found {
    fn eq(&self, other: &Self) -> bool {
        (&self.place, &self.name, &self.at) == (&other.place, &other.name, &other.at)
    }
}

/// The devices there are, one of which is chosen, and a button to look again. `nothing` says what
/// to do where there are none.
fn offered(
    icon: ImageAsset,
    found: impl Fn() -> Option<Vec<Found>> + Clone + 'static,
    chosen: impl Fn() -> String + Clone + 'static,
    nothing: impl Fn() -> String + 'static,
    again: impl Fn() + 'static,
) -> View {
    let (none, looking, rows) = (found.clone(), found.clone(), found);
    view()
        .gap_2()
        .child(
            radio_group()
                .gap_2()
                .accessibility_label(|| Some(SharedString::from(t!("settings.found_devices"))))
                .child(each(
                    move || rows().unwrap_or_default(),
                    |f| f.place.clone(),
                    move |f: ReadSignal<Found>, _| {
                        let (chosen, place) = (chosen.clone(), f.with_untracked(|f| f.place.clone()));
                        ui::pick_row(
                            icon,
                            move || f.with(|f| f.name.clone()),
                            move || f.with(|f| f.at.clone()),
                            computed(move || chosen() == place),
                            move || f.with_untracked(|f| f.choose.clone())(),
                        )
                    },
                )),
        )
        .child(when(
            move || none().is_some_and(|f| f.is_empty()),
            move || ui::banner(ui::Tone::Warning, nothing()),
        ))
        .child(
            ui::row().child(
                ui::icon_button(
                    Look::Ghost,
                    icons::REFRESH_CW,
                    {
                        let looking = looking.clone();
                        move || {
                            if looking().is_none() {
                                t!("settings.searching")
                            } else {
                                t!("settings.look_again")
                            }
                        }
                    },
                    again,
                )
                .disabled(move || looking().is_none()),
            ),
        )
}

/// Looks for devices, at once and whenever it is asked to. Nothing while it looks.
fn discover(bench: Bench, network: bool) -> (Signal<Option<Rc<DiscoveryDto>>>, impl Fn() + Copy + 'static) {
    let all = signal(None::<Rc<DiscoveryDto>>);
    let look = move || {
        all.set(None);
        spawn(async move {
            let answer = bench
                .desk
                .till
                .ask(move |s| async move { device::devices_discover(&s, network).await })
                .await;
            match answer {
                Ok(found) => {
                    all.try_set(Some(Rc::new(found)));
                }
                Err(e) => {
                    all.try_set(Some(Rc::default()));
                    bench.desk.problem.try_set(Some(describe(&e)));
                }
            }
        });
    };
    look();
    (all, look)
}

/// What is on the other end of a cable, as far as it says.
fn on_the_line(p: &SerialCandidate) -> String {
    let guess = match p.likely {
        LikelyDevice::Printer => Some(t!("settings.looks_like_a_printer")),
        LikelyDevice::Scanner => Some(t!("settings.looks_like_a_scanner")),
        _ => None,
    };
    let at = t!("settings.on_a_cable", at = p.port);
    guess.map_or(at.clone(), |g| format!("{at} · {g}"))
}

// ---------- the receipt printer ----------

fn connections() -> Vec<(String, String)> {
    let mut all = vec![("network".to_owned(), t!("settings.network_ethernet_wi_fi"))];
    if os().is_desktop() {
        all.extend([
            (
                "spooler".to_owned(),
                t!("settings.installed_printer_usb_bluetooth_any_driver"),
            ),
            ("serial".to_owned(), t!("settings.serial_com_port_rs_232_usb")),
        ]);
    }
    if os() == Os::Linux {
        all.push((
            "deviceFile".to_owned(),
            t!("settings.device_file_linux_usb_dev_usb"),
        ));
    }
    // Android has no printer drivers: the till writes to the printer itself. Apple gives apps no
    // way to do that.
    if os() == Os::Android {
        all.push(("usb".to_owned(), t!("settings.usb_cable")));
    }
    all
}

#[derive(Clone, Copy)]
struct Printer {
    bench: Bench,
    name: Signal<String>,
    connection: Signal<String>,
    host: Signal<String>,
    port: Signal<String>,
    serial: Signal<String>,
    baud: Signal<String>,
    flow: Signal<String>,
    path: Signal<String>,
    queue: Signal<String>,
    /// The USB printer chosen, as `pos-device-hw` keeps it; `Null` until one is.
    usb: Signal<Value>,
    profile: Signal<String>,
    columns: Signal<String>,
    cut: Signal<String>,
    pin: Signal<String>,
    barcode: Signal<String>,
    route: Route,
}

/// What a printer makes tickets for.
#[derive(Clone, Copy)]
struct Route {
    /// The till's own printer may do it too; the others do nothing else.
    on: Signal<bool>,
    categories: Signal<Vec<CategoryId>>,
    rest: Signal<bool>,
    names: Signal<String>,
}

impl Route {
    fn of(config: &Value, kitchen: bool) -> Self {
        let kept = config.get("kitchen");
        let at = |key: &str| kept.and_then(|k| k.get(key));
        Self {
            on: signal(kitchen || kept.is_some()),
            categories: signal(
                at("categories")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|c| c.as_str()?.parse().ok()).collect())
                    .unwrap_or_default(),
            ),
            // One printer for the whole kitchen is the most there is in many cafes.
            rest: signal(
                at("everythingElse")
                    .and_then(Value::as_bool)
                    .unwrap_or(kept.is_none()),
            ),
            names: signal(at("names").and_then(Value::as_str).unwrap_or("first").to_owned()),
        }
    }

    fn ready(self) -> bool {
        !self.on.get() || self.rest.get() || self.categories.with(|c| !c.is_empty())
    }

    fn kept(self) -> Option<Value> {
        self.on.get_untracked().then(|| {
            json!({
                "categories": self.categories.get_untracked(),
                "everythingElse": self.rest.get_untracked(),
                "names": self.names.get_untracked(),
            })
        })
    }
}

impl Printer {
    fn config(self) -> Value {
        let get = |s: Signal<String>| s.with_untracked(|s| s.trim().to_owned());
        let connection = match get(self.connection).as_str() {
            "serial" => {
                json!({ "kind": "serial", "port": get(self.serial), "baud": baud(self.baud), "flow": get(self.flow) })
            }
            "deviceFile" => json!({ "kind": "deviceFile", "path": get(self.path) }),
            "spooler" => json!({ "kind": "spooler", "queue": get(self.queue) }),
            "usb" => {
                let mut chosen = self.usb.get_untracked();
                if let Some(chosen) = chosen.as_object_mut() {
                    chosen.insert("kind".into(), "usb".into());
                }
                chosen
            }
            _ => {
                json!({ "kind": "network", "host": get(self.host), "port": get(self.port).parse::<u16>().unwrap_or(9100) })
            }
        };
        let own = |s: String| (!s.is_empty()).then_some(s);
        let mut config = json!({
            "connection": connection,
            "profileId": get(self.profile),
            "columnsOverride": get(self.columns).parse::<u16>().ok(),
            "cut": own(get(self.cut)),
            "drawerPin": get(self.pin),
            "barcode": own(get(self.barcode)).map(|b| b == "yes"),
        });
        if let Some(route) = self.route.kept() {
            config["kitchen"] = route;
        }
        config
    }

    /// Whether it says where the printer is.
    fn ready(self) -> bool {
        if !self.route.ready() {
            return false;
        }
        let at = match self.connection.get().as_str() {
            "serial" => self.serial,
            "deviceFile" => self.path,
            "spooler" => self.queue,
            "usb" => return self.usb.with(Value::is_object),
            _ => self.host,
        };
        at.with(|s| !s.trim().is_empty())
    }

    /// Where it is, in one word: what tells it from the others that are found.
    fn place(self) -> String {
        let kind = self.connection.get();
        let at = match kind.as_str() {
            "serial" => self.serial.get(),
            "deviceFile" => self.path.get(),
            "spooler" => self.queue.get(),
            "usb" => self.usb.with(usb_place),
            _ => self.host.get(),
        };
        format!("{kind} {}", at.trim())
    }

    /// What there is to choose from, the one in use first where it does not show itself.
    fn found(self, all: &DiscoveryDto) -> Vec<Found> {
        let mut found = Vec::new();
        let mut offer = |place: String, name: String, at: String, choose: Rc<dyn Fn()>| {
            found.push(Found {
                place,
                name,
                at,
                choose,
            });
        };
        let set = move |kind: &'static str| self.connection.set(kind.into());
        for n in &all.network {
            let (host, port) = (n.host.clone(), n.port.to_string());
            offer(
                format!("network {host}"),
                t!("settings.a_network_printer"),
                t!("settings.on_the_network_at", at = host),
                Rc::new(move || {
                    batch(|| {
                        set("network");
                        self.host.set(host.clone());
                        self.port.set(port.clone());
                    });
                    self.ask_who_it_is(host.clone());
                }),
            );
        }
        for u in &all.usb_printers {
            let (chosen, profile) = (json!(u.settings), u.profile_id.clone());
            offer(
                format!("usb {}", usb_place(&chosen)),
                u.settings
                    .name
                    .clone()
                    .unwrap_or_else(|| t!("settings.receipt_printer")),
                t!("settings.usb_cable"),
                Rc::new(move || {
                    batch(|| {
                        set("usb");
                        self.usb.set(chosen.clone());
                        if let Some(profile) = &profile {
                            self.profile.set(profile.clone());
                        }
                    });
                }),
            );
        }
        for queue in all.queues.iter().filter(|q| prints_on_paper(q)) {
            let chosen = queue.clone();
            offer(
                format!("spooler {queue}"),
                queue.clone(),
                t!("settings.installed_on_this_computer"),
                Rc::new(move || {
                    batch(|| {
                        set("spooler");
                        self.queue.set(chosen.clone());
                    });
                }),
            );
        }
        for p in all
            .serial_ports
            .iter()
            .filter(|p| may_be(p, LikelyDevice::Printer))
        {
            let port = p.port.clone();
            offer(
                format!("serial {port}"),
                p.vendor.clone().unwrap_or_else(|| t!("settings.receipt_printer")),
                on_the_line(p),
                Rc::new(move || {
                    batch(|| {
                        set("serial");
                        self.serial.set(port.clone());
                    });
                }),
            );
        }
        for path in &all.device_files {
            let chosen = path.clone();
            offer(
                format!("deviceFile {path}"),
                t!("settings.receipt_printer"),
                t!("settings.on_a_cable", at = path),
                Rc::new(move || {
                    batch(|| {
                        set("deviceFile");
                        self.path.set(chosen.clone());
                    });
                }),
            );
        }
        found
    }

    /// As it was before another was looked at.
    fn back_to(self, kept: &Value) {
        let word = |key: &str| match &kept[key] {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        let kind = word("kind");
        batch(|| {
            match kind.as_str() {
                "serial" => self.serial.set(word("port")),
                "deviceFile" => self.path.set(word("path")),
                "spooler" => self.queue.set(word("queue")),
                "usb" => self.usb.set(kept.clone()),
                _ => {
                    self.host.set(word("host"));
                    self.port.set(word("port"));
                }
            }
            self.connection.set(kind);
        });
    }

    /// Which model a printer in the network is: only the one that was chosen is asked.
    fn ask_who_it_is(self, host: String) {
        let till = self.bench.desk.till;
        spawn(async move {
            let at = host.clone();
            let answer = till
                .ask(move |s| async move { device::printer_identify(&s, at).await })
                .await;
            if let Ok(Some(there)) = answer
                && let Some(profile) = there.profile_id
                && untracked(|| self.host.try_get()).as_ref() == Some(&host)
            {
                self.profile.try_set(profile);
            }
        });
    }
}

/// Two printers of one model differ by their serial number.
fn usb_place(chosen: &Value) -> String {
    let part = |key: &str| chosen.get(key).map(Value::to_string).unwrap_or_default();
    format!(
        "{}:{}:{}",
        part("vendorId"),
        part("productId"),
        part("serialNumber")
    )
}

/// Windows lists programs that make files among its printers.
fn prints_on_paper(queue: &str) -> bool {
    let name = queue.to_lowercase();
    !["pdf", "xps", "onenote", "fax", "document writer"]
        .iter()
        .any(|not| name.contains(not))
}

/// Whether something on a serial line may be one of these: it says so, or says nothing.
fn may_be(p: &SerialCandidate, what: LikelyDevice) -> bool {
    p.likely == what || matches!(p.likely, LikelyDevice::Either)
}

/// `kitchen`: it only makes tickets.
pub(super) fn printer(
    bench: Bench,
    was: Option<&DeviceDto>,
    config: &Value,
    kitchen: bool,
) -> impl IntoElement {
    let plain = move || {
        if kitchen {
            t!("orders.kitchen")
        } else {
            t!("settings.receipt_printer")
        }
    };
    let kind = config
        .pointer("/connection/kind")
        .and_then(Value::as_str)
        .unwrap_or("network")
        .to_owned();
    // `port` is a number on the network and a name on a serial line.
    let port = |of: &str, or: &str| {
        if kind == of {
            text_at(config, "/connection/port", or)
        } else {
            signal(or.to_owned())
        }
    };
    let p = Printer {
        bench,
        name: signal(was.map_or_else(plain, |d| d.name.clone())),
        route: Route::of(config, kitchen),
        host: text_at(config, "/connection/host", ""),
        port: port("network", "9100"),
        serial: port("serial", ""),
        baud: text_at(config, "/connection/baud", "9600"),
        flow: text_at(config, "/connection/flow", "none"),
        path: text_at(config, "/connection/path", ""),
        queue: text_at(config, "/connection/queue", ""),
        profile: text_at(config, "/profileId", PROFILE),
        columns: text_at(config, "/columnsOverride", ""),
        cut: text_at(config, "/cut", ""),
        pin: text_at(config, "/drawerPin", "pin2"),
        barcode: signal(
            match config.get("barcode").and_then(Value::as_bool) {
                Some(true) => "yes",
                Some(false) => "no",
                None => "",
            }
            .to_owned(),
        ),
        usb: signal(if kind == "usb" {
            config["connection"].clone()
        } else {
            Value::Null
        }),
        connection: signal(kind),
    };
    let models = signal(Rc::new(Vec::<PrinterProfileDto>::new()));
    spawn(async move {
        if let Ok(all) = bench
            .desk
            .till
            .ask(|s| async move { device::printer_profiles(&s).await })
            .await
        {
            models.try_set(Rc::new(all));
        }
    });
    let (there, look) = discover(bench, true);
    let in_use = was.map(|d| (untracked(|| p.place()), d.name.clone()));
    let found = move || {
        let all = there.get()?;
        let mut found = p.found(&all);
        // The one in use may be off just now.
        if let Some((place, name)) = &in_use
            && !found.iter().any(|f| f.place == *place)
        {
            let again = Rc::new(untracked(|| p.config()["connection"].clone()));
            found.insert(
                0,
                Found {
                    place: place.clone(),
                    name: name.clone(),
                    at: t!("settings.the_one_in_use"),
                    choose: Rc::new(move || p.back_to(&again)),
                },
            );
        }
        Some(found)
    };
    let by_hand = signal(false);
    view()
        .gap_4()
        .child(
            view()
                .gap_2()
                .child(ui::strong(|| t!("settings.printers_found")))
                .child(offered(
                    icons::PRINTER,
                    found,
                    move || p.place(),
                    || t!("settings.no_printer_found"),
                    look,
                )),
        )
        .children(
            (os() == Os::Ios)
                .then(|| ui::caption(|| t!("settings.an_iphone_or_ipad_prints_over_the_network_only"))),
        )
        .children(
            (os() == Os::Android)
                .then(|| ui::caption(|| t!("settings.android_asks_before_it_lets_the_till_use"))),
        )
        .child(when(by_hand, move || described(p, there)).otherwise(move || {
            ui::row().child(ui::button(
                Look::Ghost,
                || t!("settings.it_is_not_in_the_list"),
                move || by_hand.set(true),
            ))
        }))
        .child(
            view()
                .gap_1()
                .child(pick(
                    || t!("settings.model"),
                    move || {
                        models
                            .get()
                            .iter()
                            .filter(|m| m.text_supported)
                            .map(|m| (m.id.clone(), model(m)))
                            .collect()
                    },
                    p.profile,
                ))
                .child(ui::caption(move || {
                    let id = p.profile.get();
                    models
                        .get()
                        .iter()
                        .find(|m| m.id == id)
                        .map(can)
                        .unwrap_or_default()
                })),
        )
        .children(kitchen.then(|| {
            // It stands on every ticket: "Kitchen", "Bar".
            ui::entry(|| t!("common.name"), Holds::Name(80), p.name).example(|| t!("orders.kitchen"))
        }))
        .child(when(
            move || kitchen || bench.desk.till.reads(|p| p.orders),
            move || tickets(bench, p.route, kitchen),
        ))
        .child(more(move || details(p, kitchen)))
        .child(actions(
            bench,
            || t!("settings.save_printer"),
            move || p.ready(),
            move || {
                let name = p.name.with_untracked(|n| n.trim().to_owned());
                let name = if name.is_empty() { plain() } else { name };
                bench.save(name, &p.config());
            },
        ))
}

/// Which products are ordered on it.
fn tickets(bench: Bench, r: Route, kitchen: bool) -> impl IntoElement {
    let all = signal(Vec::<(CategoryId, String)>::new());
    spawn(async move {
        if let Ok(found) = bench
            .desk
            .till
            .ask(|s| async move { config::categories_list(&s).await })
            .await
        {
            all.try_set(categories::named(&found));
        }
    });
    let toggle = move |id: CategoryId| {
        r.categories.update(|c| {
            if c.contains(&id) {
                c.retain(|x| *x != id);
            } else {
                c.push(id);
            }
        });
    };
    ui::inset()
        .p_4()
        .gap_3()
        .children((!kitchen).then(|| {
            ui::tick(
                || t!("orders.it_prints_tickets_too"),
                move || r.on.get(),
                move |on| r.on.set(on),
            )
        }))
        .child(when(r.on, move || {
            view()
                .gap_3()
                .child(ui::strong(|| t!("orders.what_it_prints")))
                .child(view().flex_row().flex_wrap().gap_x_5().child(each(
                    move || all.get(),
                    |(id, _)| *id,
                    move |c, _| {
                        let id = untracked(|| c.with(|c| c.0));
                        view().min_w(px(200.0)).child(ui::tick(
                            move || c.with(|c| c.1.clone()),
                            move || r.categories.with(|c| c.contains(&id)),
                            move |_| toggle(id),
                        ))
                    },
                )))
                .child(ui::tick(
                    || t!("orders.everything_else"),
                    move || r.rest.get(),
                    move |on| r.rest.set(on),
                ))
                .child(pick(
                    || t!("orders.names_on_the_tickets"),
                    || {
                        vec![
                            ("first".into(), t!("settings.the_first_name")),
                            ("second".into(), t!("settings.the_second_name")),
                            ("both".into(), t!("settings.both_names")),
                        ]
                    },
                    r.names,
                ))
        }))
}

fn model(m: &PrinterProfileDto) -> String {
    // Those of no maker are for every printer that is not in the list: by their paper.
    if m.vendor == "Generic" {
        let (mm, n) = (m.paper_width_mm.unwrap_or(80), m.columns);
        return match m.dialect.as_str() {
            "starLine" => t!("devices.another_star_printer", mm = mm),
            "plainText" => t!("devices.a_printer_for_text_only", n = n),
            _ if m.id.contains("impact") => t!("devices.another_needle_printer", mm = mm),
            _ if (mm, n) == (80, 48) || (mm, n) == (58, 32) => t!("devices.another_printer", mm = mm),
            _ => t!("devices.another_printer_n", mm = mm, n = n),
        };
    }
    let name = if m.name.starts_with(&m.vendor) {
        m.name.clone()
    } else {
        format!("{} {}", m.vendor, m.name)
    };
    if m.verified {
        name
    } else {
        format!("{name} ({})", t!("settings.not_yet_verified"))
    }
}

/// What a model can do, in a line.
fn can(m: &PrinterProfileDto) -> String {
    let mut all = vec![t!("settings.n_characters_per_line", n = m.columns)];
    all.push(if m.cutter {
        t!("settings.cutter")
    } else {
        t!("settings.no_cutter")
    });
    if m.drawer {
        all.push(t!("settings.cash_drawer_port"));
    }
    if m.barcode {
        all.push(t!("settings.barcodes"));
    }
    all.join(" · ")
}

/// A printer that the till did not find.
fn described(p: Printer, there: Signal<Option<Rc<DiscoveryDto>>>) -> View {
    let of_this_computer = move |f: fn(&DiscoveryDto) -> Vec<(String, String)>, now: Signal<String>| {
        move || {
            let mut all = there.get().map(|a| f(&a)).unwrap_or_default();
            let now = now.get();
            if !now.is_empty() && !all.iter().any(|(id, _)| *id == now) {
                all.insert(0, (now.clone(), now));
            }
            all
        }
    };
    ui::inset()
        .p_4()
        .gap_4()
        .child(pick(
            || t!("settings.how_it_is_connected"),
            connections,
            p.connection,
        ))
        .child(dynamic(move || {
            let kind = p.connection.get();
            let fields = untracked(|| match kind.as_str() {
                "serial" => {
                    let ports = of_this_computer(
                        |a| {
                            a.serial_ports
                                .iter()
                                .map(|p| (p.port.clone(), on_the_line(p)))
                                .collect()
                        },
                        p.serial,
                    );
                    let none = ports;
                    view()
                        .gap_4()
                        .child(pair(
                            pick(|| t!("settings.port"), ports, p.serial),
                            pick(|| t!("settings.speed_baud"), speeds, p.baud),
                        ))
                        .child(when(
                            move || there.with(Option::is_some) && none().is_empty(),
                            || ui::caption(|| t!("settings.nothing_is_plugged_in")),
                        ))
                        .child(pick(
                            || t!("settings.flow_control"),
                            || {
                                vec![
                                    ("none".into(), t!("common.no")),
                                    ("rtsCts".into(), t!("settings.hardware_rts_cts")),
                                    ("xonXoff".into(), t!("settings.software_xon_xoff")),
                                ]
                            },
                            p.flow,
                        ))
                }
                "deviceFile" => view().child(pick(
                    || t!("settings.port"),
                    of_this_computer(
                        |a| a.device_files.iter().map(|f| (f.clone(), f.clone())).collect(),
                        p.path,
                    ),
                    p.path,
                )),
                "spooler" => {
                    let queues = of_this_computer(
                        |a| a.queues.iter().map(|q| (q.clone(), q.clone())).collect(),
                        p.queue,
                    );
                    let none = queues;
                    view()
                        .gap_2()
                        .child(pick(|| t!("settings.printer"), queues, p.queue))
                        .child(when(
                            move || there.with(Option::is_some) && none().is_empty(),
                            || ui::caption(|| t!("settings.no_printer_is_installed")),
                        ))
                }
                "usb" => view().child(ui::body(|| t!("settings.plug_the_printer_in_and_find_it"))),
                _ => view().child(
                    ui::entry(|| t!("settings.ip_address_or_name"), Holds::Host, p.host)
                        .note(|| Some(t!("settings.its_address_is_on_its_test_page"))),
                ),
            });
            Some(fields.into_element())
        }))
}

fn details(p: Printer, kitchen: bool) -> View {
    let named = || {
        ui::entry(|| t!("common.name"), Holds::Name(80), p.name).example(|| t!("settings.receipt_printer"))
    };
    view()
        .gap_4()
        .children((!kitchen).then(named))
        .child(pair(
            ui::entry(
                || t!("settings.characters_per_line_optional"),
                Holds::Count(200),
                p.columns,
            )
            .example(|| t!("settings.as_the_model"))
            .show(),
            pick(
                || t!("settings.cut"),
                || {
                    vec![
                        (String::new(), t!("settings.as_the_model")),
                        ("partial".into(), t!("settings.partial")),
                        ("full".into(), t!("settings.full")),
                        ("none".into(), t!("settings.no_cutter_tear_off")),
                    ]
                },
                p.cut,
            ),
        ))
        .child(pair(
            pick(
                || t!("settings.cash_drawer_on_the_kick_port"),
                || {
                    vec![
                        ("pin2".into(), t!("settings.pin_2_most_drawers")),
                        ("pin5".into(), t!("settings.pin_5")),
                    ]
                },
                p.pin,
            ),
            pick(
                || t!("settings.receipt_number_barcode"),
                || {
                    vec![
                        (String::new(), t!("settings.as_the_model")),
                        ("yes".into(), t!("settings.print_it")),
                        ("no".into(), t!("settings.text_only")),
                    ]
                },
                p.barcode,
            ),
        ))
        .child(when(
            move || p.connection.with(|c| c == "network"),
            move || ui::entry(|| t!("settings.port_number"), Holds::Count(65_535), p.port),
        ))
}

// ---------- scanners ----------

/// The cables there are, one of which `port` is, and the speed behind "More options".
fn cables(
    bench: Bench,
    icon: ImageAsset,
    what: Option<LikelyDevice>,
    port: Signal<String>,
) -> impl IntoElement {
    let (there, look) = discover(bench, false);
    let in_use = port.get_untracked();
    let found = move || {
        let all = there.get()?;
        let mut found: Vec<Found> = all
            .serial_ports
            .iter()
            .filter(|p| what.is_none_or(|w| p.likely == LikelyDevice::Unknown || may_be(p, w)))
            .map(|p| {
                let at = p.port.clone();
                Found {
                    place: p.port.clone(),
                    name: p.vendor.clone().unwrap_or_else(|| p.port.clone()),
                    at: on_the_line(p),
                    choose: Rc::new(move || port.set(at.clone())),
                }
            })
            .collect();
        if !in_use.is_empty() && !found.iter().any(|f| f.place == in_use) {
            let back = in_use.clone();
            found.insert(
                0,
                Found {
                    place: in_use.clone(),
                    name: in_use.clone(),
                    at: t!("settings.the_one_in_use"),
                    choose: Rc::new(move || port.set(back.clone())),
                },
            );
        }
        // There is nothing to choose between.
        if let [only] = &found[..]
            && port.with_untracked(String::is_empty)
        {
            (only.choose)();
        }
        Some(found)
    };
    offered(
        icon,
        found,
        move || port.get(),
        || t!("settings.nothing_is_plugged_in"),
        look,
    )
}

pub(super) fn scanner(bench: Bench, config: &Value) -> impl IntoElement {
    let port = text_at(config, "/serial/port", "");
    let speed = text_at(config, "/serial/baud", "9600");
    view()
        .gap_4()
        .child(ui::body(|| t!("settings.most_usb_scanners_need_nothing_here")))
        .child(cables(
            bench,
            icons::SCAN_BARCODE,
            Some(LikelyDevice::Scanner),
            port,
        ))
        .child(more(move || pick(|| t!("settings.speed_baud"), speeds, speed)))
        .child(actions(
            bench,
            || t!("settings.save_scanner"),
            move || port.with(|p| !p.trim().is_empty()),
            move || {
                let at = port.with_untracked(|p| p.trim().to_owned());
                bench.save(
                    t!("settings.scanner_on", at = at),
                    &json!({ "serial": { "port": at, "baud": baud(speed) } }),
                );
            },
        ))
}

/// Scanners that send their codes to the till instead of typing them.
pub(super) fn usb(bench: Bench) -> impl IntoElement {
    let there = signal(None::<Vec<(String, Value)>>);
    let chosen = signal(String::new());
    let look = move || {
        there.set(None);
        spawn(async move {
            let answer = bench
                .desk
                .till
                .ask(|s| async move { device::hid_scanners_list(&s).await })
                .await;
            let all = match answer {
                Ok(all) => all,
                Err(e) => {
                    bench.desk.failed(&e);
                    Vec::new()
                }
            };
            let all: Vec<_> = all
                .into_iter()
                .map(|d| {
                    let said = [d.manufacturer.clone(), d.product.clone()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ");
                    let label = if said.trim().is_empty() {
                        t!("settings.scanner")
                    } else {
                        said
                    };
                    let config = json!({
                        "vendorId": d.vendor_id, "productId": d.product_id,
                        "serialNumber": d.serial_number, "path": d.path, "label": label,
                    });
                    (label, config)
                })
                .collect();
            chosen.try_set(if all.is_empty() { String::new() } else { "0".into() });
            there.try_set(Some(all));
        });
    };
    look();
    let found = move || {
        let all = there.get()?;
        let one = |(n, (name, _)): (usize, &(String, Value))| Found {
            place: n.to_string(),
            name: name.clone(),
            at: t!("settings.usb_cable"),
            choose: Rc::new(move || chosen.set(n.to_string())),
        };
        Some(all.iter().enumerate().map(one).collect())
    };
    view()
        .gap_4()
        .child(ui::body(|| t!("settings.for_a_usb_scanner_set_to")))
        .child(offered(
            icons::SCAN_BARCODE,
            found,
            move || chosen.get(),
            || t!("settings.no_hid_pos_scanner_found_check"),
            look,
        ))
        .child(actions(
            bench,
            || t!("settings.save_usb_scanner"),
            move || chosen.with(|c| !c.is_empty()),
            move || {
                let picked = there.with_untracked(|all| {
                    let n: usize = chosen.with_untracked(|c| c.parse().ok())?;
                    all.as_ref()?.get(n).cloned()
                });
                if let Some((label, config)) = picked {
                    bench.save(label, &json!({ "hidPos": config }));
                }
            },
        ))
}

// ---------- the customer display and the scale ----------

pub(super) fn display(bench: Bench, config: &Value) -> impl IntoElement {
    let port = text_at(config, "/serial/port", "");
    let speed = text_at(config, "/serial/baud", "9600");
    let protocol = text_at(config, "/protocol", "escPos");
    view()
        .gap_4()
        .child(ui::body(|| t!("settings.a_pole_display_facing_the_customer")))
        .child(cables(bench, icons::MONITOR, None, port))
        .child(pick(
            || t!("settings.command_set"),
            || {
                vec![
                    ("escPos".into(), t!("settings.epson_esc_pos_epson_dm_d")),
                    (
                        "cd5220".into(),
                        t!("settings.cd5220_many_unbranded_pole_displays"),
                    ),
                ]
            },
            protocol,
        ))
        .child(more(move || pick(|| t!("settings.speed_baud"), speeds, speed)))
        .child(actions(
            bench,
            || t!("settings.save_display"),
            move || port.with(|p| !p.trim().is_empty()),
            move || {
                let at = port.with_untracked(|p| p.trim().to_owned());
                bench.save(
                    t!("settings.display_on", at = at),
                    &json!({
                        "serial": { "port": at, "baud": baud(speed) },
                        "protocol": protocol.get_untracked(),
                    }),
                );
            },
        ))
}

/// Data bits and parity as scales write them.
const FORMATS: [(&str, &str, &str); 3] = [
    ("8N1", "eight", "none"),
    ("7E1", "seven", "even"),
    ("7O1", "seven", "odd"),
];

pub(super) fn scale(bench: Bench, config: &Value) -> impl IntoElement {
    let port = text_at(config, "/serial/port", "");
    let speed = text_at(config, "/serial/baud", "9600");
    let protocol = text_at(config, "/protocol", "toledo8217");
    let unit = text_at(config, "/unit", "kg");
    let parity = config.pointer("/serial/parity").and_then(Value::as_str);
    let format = signal(
        // The parity alone tells them apart.
        FORMATS
            .iter()
            .find(|(_, _, p)| Some(*p) == parity)
            .map_or("8N1", |f| f.0)
            .to_owned(),
    );
    view()
        .gap_4()
        .child(ui::body(|| t!("settings.a_counter_scale_on_a_com")))
        .child(cables(bench, icons::SCALE, None, port))
        .child(pair(
            pick(
                || t!("settings.protocol"),
                || {
                    vec![
                        ("toledo8217".into(), t!("settings.toledo_8217_the_till_asks_with")),
                        (
                            "continuousAscii".into(),
                            t!("settings.continuous_output_st_gs_plus_1"),
                        ),
                    ]
                },
                protocol,
            ),
            pick(
                || t!("settings.the_scale_weighs_in"),
                || {
                    vec![
                        ("kg".into(), t!("common.kilogram_kg")),
                        ("g".into(), t!("common.gram_g")),
                    ]
                },
                unit,
            ),
        ))
        .child(more(move || {
            pair(
                pick(|| t!("settings.speed_baud"), speeds, speed),
                pick(
                    || t!("settings.data_format"),
                    || {
                        FORMATS
                            .iter()
                            .map(|(f, ..)| ((*f).to_owned(), (*f).to_owned()))
                            .collect()
                    },
                    format,
                ),
            )
        }))
        .child(actions(
            bench,
            || t!("settings.save_scale"),
            move || port.with(|p| !p.trim().is_empty()),
            move || {
                let at = port.with_untracked(|p| p.trim().to_owned());
                let (_, bits, parity) = format.with_untracked(|f| {
                    FORMATS
                        .into_iter()
                        .find(|(name, ..)| name == f)
                        .unwrap_or(FORMATS[0])
                });
                bench.save(
                    t!("settings.scale_on", at = at),
                    &json!({
                        "serial": { "port": at, "baud": baud(speed), "dataBits": bits, "parity": parity },
                        "protocol": protocol.get_untracked(),
                        "unit": unit.get_untracked(),
                    }),
                );
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::prints_on_paper;

    #[test]
    fn programs_that_make_files_are_no_printers() {
        for real in ["EPSON TM-T20III Receipt", "XP-80C", "Star TSP100", "HP LaserJet"] {
            assert!(prints_on_paper(real), "{real}");
        }
        for file in [
            "Microsoft Print to PDF",
            "Microsoft XPS Document Writer",
            "OneNote (Desktop)",
            "Fax",
        ] {
            assert!(!prints_on_paper(file), "{file}");
        }
    }
}
