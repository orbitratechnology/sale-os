//! The set-up of each kind of device. What a form gives is the JSON that `pos-device-hw` reads.

use super::Bench;
use crate::till::errors::describe;
use crate::till::settings::categories;
use crate::ui::{self, Kind as Look};
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use pos_domain::CategoryId;
use pos_runtime::api::device::{DeviceDto, DiscoveryDto, PrinterProfileDto};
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

fn labelled(name: fn() -> String, value: Signal<String>, eg: fn() -> String) -> View {
    ui::field(
        name,
        ui::none,
        ui::none,
        ui::text_input(name, value).placeholder(eg),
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
            (
                "deviceFile".to_owned(),
                t!("settings.device_file_linux_usb_dev_usb"),
            ),
        ]);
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
        path: text_at(config, "/connection/path", "/dev/usb/lp0"),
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
            models.set(Rc::new(all));
        }
    });
    let more = signal(false);
    view()
        .gap_4()
        .child(find(p))
        .child(pick(|| t!("settings.connection"), connections, p.connection))
        .children(
            (os() == Os::Ios)
                .then(|| ui::caption(|| t!("settings.an_iphone_or_ipad_prints_over_the_network_only"))),
        )
        .child(dynamic(move || {
            let kind = p.connection.get();
            Some(untracked(|| place(p, &kind)).into_element())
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
            labelled(|| t!("common.name"), p.name, || t!("orders.kitchen"))
        }))
        .child(when(
            move || kitchen || bench.desk.till.reads(|p| p.orders),
            move || tickets(bench, p.route, kitchen),
        ))
        .child(when(more, move || details(p)).otherwise(move || {
            ui::row().child(ui::button(
                Look::Ghost,
                || t!("settings.more_options"),
                move || more.set(true),
            ))
        }))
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

fn place(p: Printer, kind: &str) -> View {
    let help = match kind {
        "serial" => "settings.for_older_serial_printers_and_usb",
        "deviceFile" => "settings.writes_straight_to_the_device_dev",
        "spooler" => "settings.sends_receipts_raw_through_the_system",
        "usb" => "settings.android_asks_before_it_lets_the_till_use",
        _ => "settings.raw_tcp_usually_port_9100_works",
    };
    let fields = match kind {
        "serial" => view()
            .gap_4()
            .child(pair(
                labelled(
                    || t!("settings.port"),
                    p.serial,
                    || t!("settings.com3_or_dev_ttyusb0"),
                ),
                pick(|| t!("settings.speed_baud"), speeds, p.baud),
            ))
            .child(pick(
                || t!("settings.flow_control"),
                || {
                    vec![
                        ("none".into(), t!("common.none")),
                        ("rtsCts".into(), t!("settings.hardware_rts_cts")),
                        ("xonXoff".into(), t!("settings.software_xon_xoff")),
                    ]
                },
                p.flow,
            )),
        "deviceFile" => labelled(|| t!("settings.device"), p.path, || "/dev/usb/lp0".into()),
        "spooler" => labelled(|| t!("settings.printer"), p.queue, || "EPSON TM-T20III".into()),
        "usb" => view().child(ui::body(move || {
            p.usb.with(|chosen| match chosen {
                Value::Null => t!("settings.plug_the_printer_in_and_find_it"),
                chosen => match chosen["name"].as_str() {
                    Some(name) => name.to_owned(),
                    None => t!("settings.usb_cable"),
                },
            })
        })),
        _ => pair(
            labelled(
                || t!("settings.ip_address_or_name"),
                p.host,
                || "192.168.1.50".into(),
            ),
            labelled(|| t!("settings.port"), p.port, || "9100".into()),
        ),
    };
    view().gap_2().child(fields).child(ui::caption(move || t!(help)))
}

fn details(p: Printer) -> View {
    view()
        .gap_4()
        .child(labelled(
            || t!("common.name"),
            p.name,
            || t!("settings.receipt_printer"),
        ))
        .child(pair(
            labelled(
                || t!("settings.characters_per_line_optional"),
                p.columns,
                || t!("settings.as_the_model"),
            ),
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
}

/// Looks for printers on this machine and, when asked, on the network.
fn find(p: Printer) -> impl IntoElement {
    let subnet = signal(String::new());
    let looking = signal(false);
    let found = signal(None::<Result<Rc<DiscoveryDto>, String>>);
    let search = move || {
        if looking.get_untracked() {
            return;
        }
        looking.set(true);
        let net = subnet.with_untracked(|s| Some(s.trim().to_owned()).filter(|s| !s.is_empty()));
        spawn(async move {
            let answer = p
                .bench
                .desk
                .till
                .ask(move |s| async move { device::devices_discover(&s, net, None).await })
                .await;
            batch(|| {
                looking.set(false);
                found.set(Some(answer.map(Rc::new).map_err(|e| describe(&e))));
            });
        });
    };
    let field = ui::text_input(|| t!("settings.also_search_the_network_e_g"), subnet)
        .placeholder(|| t!("settings.also_search_the_network_e_g"))
        .on_submit(ui::entered(move |_| search()));
    ui::card()
        .p_3()
        .gap_2()
        .child(
            ui::row()
                .flex_wrap()
                .content_center()
                .gap_2()
                .child(view().flex_1().min_w(px(200.0)).child(field))
                .child(
                    ui::button(
                        Look::Secondary,
                        move || {
                            if looking.get() {
                                t!("settings.searching")
                            } else {
                                t!("settings.find_printers_and_ports")
                            }
                        },
                        search,
                    )
                    .disabled(move || looking.get()),
                ),
        )
        .child(dynamic(move || {
            Some(match found.get()? {
                Err(why) => ui::toned(ui::Tone::Danger, why).into_element(),
                Ok(all) => untracked(|| results(p, &all)).into_element(),
            })
        }))
}

fn results(p: Printer, all: &DiscoveryDto) -> View {
    let mut rows = Vec::new();
    let mut offer = |what: String, choose: Box<dyn Fn()>| {
        let name = what.clone();
        rows.push(ui::row().gap_2().child(ui::body(what).flex_1()).child(
            ui::button(Look::Ghost, || t!("settings.use"), choose).accessibility_label(move || {
                Some(SharedString::from(format!("{} {name}", t!("settings.use"))))
            }),
        ));
    };
    for n in &all.network {
        let (host, port, profile) = (n.host.clone(), n.port.to_string(), n.profile_id.clone());
        let maker = n
            .identified
            .as_ref()
            .map(|i| {
                [i.maker.as_ref(), i.model.as_ref()]
                    .into_iter()
                    .flatten()
                    .map(|part| format!(" · {part}"))
                    .collect::<String>()
            })
            .unwrap_or_default();
        offer(
            format!("{host}:{port}{maker}"),
            Box::new(move || {
                batch(|| {
                    p.connection.set("network".into());
                    p.host.set(host.clone());
                    p.port.set(port.clone());
                    if let Some(profile) = &profile {
                        p.profile.set(profile.clone());
                    }
                });
            }),
        );
    }
    for u in &all.usb_printers {
        let (chosen, profile) = (json!(u.settings), u.profile_id.clone());
        offer(
            format!("USB · {}", u.settings.name.as_deref().unwrap_or("?")),
            Box::new(move || {
                batch(|| {
                    p.connection.set("usb".into());
                    p.usb.set(chosen.clone());
                    if let Some(profile) = &profile {
                        p.profile.set(profile.clone());
                    }
                });
            }),
        );
    }
    for q in &all.queues {
        let queue = q.clone();
        offer(
            t!("settings.printer_queue_queue", queue = q),
            Box::new(move || {
                batch(|| {
                    p.connection.set("spooler".into());
                    p.queue.set(queue.clone());
                });
            }),
        );
    }
    for s in &all.serial_ports {
        let port = s.port.clone();
        offer(
            s.label.clone(),
            Box::new(move || {
                batch(|| {
                    p.connection.set("serial".into());
                    p.serial.set(port.clone());
                });
            }),
        );
    }
    for f in &all.device_files {
        let path = f.clone();
        offer(
            t!("settings.device_path", path = f),
            Box::new(move || {
                batch(|| {
                    p.connection.set("deviceFile".into());
                    p.path.set(path.clone());
                });
            }),
        );
    }
    let nothing = rows.is_empty();
    view()
        .role(AccessibilityRole::List)
        .label(|| SharedString::from(t!("settings.found_devices")))
        .children(nothing.then(|| ui::muted(|| t!("settings.nothing_found"))))
        .children(rows)
        .children(
            all.network_problem
                .clone()
                .map(|why| ui::toned(ui::Tone::Warning, why)),
        )
}

// ---------- scanners ----------

/// The port and speed of what is on a serial line, with the ports this machine has to pick from.
fn line(bench: Bench, port: Signal<String>, speed: Signal<String>, eg: fn() -> String) -> View {
    let ports = signal(Vec::<(String, String)>::new());
    spawn(async move {
        if let Ok(all) = bench
            .desk
            .till
            .ask(|s| async move { device::devices_discover(&s, None, None).await })
            .await
        {
            ports.set(all.serial_ports.into_iter().map(|p| (p.port, p.label)).collect());
        }
    });
    view()
        .gap_3()
        .child(pair(
            labelled(|| t!("settings.port"), port, eg),
            pick(|| t!("settings.speed_baud"), speeds, speed),
        ))
        .child(when(
            move || ports.with(|p| !p.is_empty()),
            move || {
                ui::choice(
                    || t!("settings.found_devices"),
                    move || {
                        let mut all = ports.get();
                        if !port.with(|now| all.iter().any(|(p, _)| p == now)) {
                            all.insert(0, (port.get(), t!("settings.ports_of_this_computer")));
                        }
                        all
                    },
                    move || port.get(),
                    move |p| port.set(p),
                )
            },
        ))
}

pub(super) fn scanner(bench: Bench, config: &Value) -> impl IntoElement {
    let port = text_at(config, "/serial/port", "");
    let speed = text_at(config, "/serial/baud", "9600");
    view()
        .gap_4()
        .child(ui::body(|| t!("settings.most_usb_scanners_need_nothing_here")))
        .child(line(bench, port, speed, || t!("settings.com4_or_dev_ttyacm0")))
        .child(actions(
            bench,
            || t!("settings.save_scanner"),
            move || port.with(|p| !p.trim().is_empty()),
            move || {
                let at = port.with_untracked(|p| p.trim().to_owned());
                bench.save(
                    format!("Scanner on {at}"),
                    &json!({ "serial": { "port": at, "baud": baud(speed) } }),
                );
            },
        ))
}

pub(super) fn usb(bench: Bench) -> impl IntoElement {
    let found = signal(None::<Vec<(String, Value)>>);
    let chosen = signal(String::new());
    let looking = signal(false);
    let search = move || {
        looking.set(true);
        spawn(async move {
            let answer = bench
                .desk
                .till
                .ask(|s| async move { device::hid_scanners_list(&s).await })
                .await;
            looking.set(false);
            match answer {
                Ok(all) => {
                    let all: Vec<_> = all
                        .into_iter()
                        .map(|d| {
                            let label = [d.manufacturer.clone(), d.product.clone()]
                                .into_iter()
                                .flatten()
                                .collect::<Vec<_>>()
                                .join(" ");
                            let label = if label.trim().is_empty() {
                                format!("USB {:04x}:{:04x}", d.vendor_id, d.product_id)
                            } else {
                                label
                            };
                            let config = json!({
                                "vendorId": d.vendor_id, "productId": d.product_id,
                                "serialNumber": d.serial_number, "path": d.path, "label": label,
                            });
                            (label, config)
                        })
                        .collect();
                    chosen.set(if all.is_empty() { String::new() } else { "0".into() });
                    found.set(Some(all));
                }
                Err(e) => bench.desk.failed(&e),
            }
        });
    };
    search();
    view()
        .gap_4()
        .child(ui::body(|| t!("settings.for_a_usb_scanner_set_to")))
        .child(dynamic(move || {
            let all = found.get()?;
            Some(if all.is_empty() {
                ui::banner(ui::Tone::Warning, || {
                    t!("settings.no_hid_pos_scanner_found_check")
                })
                .into_element()
            } else {
                let items: Vec<_> = all
                    .iter()
                    .enumerate()
                    .map(|(n, (label, _))| (n.to_string(), label.clone()))
                    .collect();
                pick(|| t!("settings.scanner"), move || items.clone(), chosen).into_element()
            })
        }))
        .child(
            ui::row().child(
                ui::button(
                    Look::Secondary,
                    move || {
                        if looking.get() {
                            t!("settings.searching")
                        } else {
                            t!("settings.find_usb_scanners")
                        }
                    },
                    search,
                )
                .disabled(move || looking.get()),
            ),
        )
        .child(actions(
            bench,
            || t!("settings.save_usb_scanner"),
            move || chosen.with(|c| !c.is_empty()),
            move || {
                let picked = found.with_untracked(|all| {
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
        .child(line(bench, port, speed, || t!("settings.com6_or_dev_ttyusb1")))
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
        .child(actions(
            bench,
            || t!("settings.save_display"),
            move || port.with(|p| !p.trim().is_empty()),
            move || {
                let at = port.with_untracked(|p| p.trim().to_owned());
                bench.save(
                    format!("Customer display on {at}"),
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
        .child(line(bench, port, speed, || t!("settings.com3_or_dev_ttyusb2")))
        .child(pick(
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
        ))
        .child(pair(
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
                    format!("Scale on {at}"),
                    &json!({
                        "serial": { "port": at, "baud": baud(speed), "dataBits": bits, "parity": parity },
                        "protocol": protocol.get_untracked(),
                        "unit": unit.get_untracked(),
                    }),
                );
            },
        ))
}
