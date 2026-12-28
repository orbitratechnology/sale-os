//! Sales of every register, from the cloud (E14-T05). It says how complete the figures are, or
//! that they are the last ones fetched while the cloud is out of reach.

use super::{Named, body, off, range};
use crate::clock;
use crate::till::records::load;
use crate::till::state::Till;
use crate::till::{money, words};
use crate::ui::{self, Brief, Period, Tone, icons};
use nsh_core::prelude::*;
use pos_runtime::api;
use pos_runtime::dto::{CloudGroupByDto, CloudRegisterDto, CloudReportRowDto, CloudSalesReportDto};

pub fn everywhere(store: Till, period: Signal<Period>, days: impl IntoElement) -> impl IntoElement {
    let by = signal(CloudGroupByDto::Day);
    let sales = load(
        store,
        move || (range(period.get()), by.get()),
        |s, (r, by)| async move { api::report::reports_cloud_sales(&s, r, by).await },
    );
    let parts: Vec<Named<CloudGroupByDto>> = vec![
        (CloudGroupByDto::Day, Box::new(|| t!("reports.by_day"))),
        (CloudGroupByDto::Register, Box::new(|| t!("reports.by_register"))),
        (CloudGroupByDto::Tender, Box::new(|| t!("reports.by_payment"))),
    ];
    body(
        ui::row()
            .flex_wrap()
            .gap_2()
            .child(ui::segmented(move || by.get(), parts, move |b| by.set(b)))
            .child(days)
            .child(when(
                move || sales.busy(),
                || ui::muted(|| t!("reports.asking_the_cloud")),
            )),
        sales.show(shown),
    )
}

/// How far the figures can be trusted (PRD §15, §11.6), and whether they are old.
fn completeness(r: &CloudSalesReportDto) -> (bool, String) {
    let missing = |n: u32| {
        if n == 1 {
            t!("reports.1_register_has_unsynced_data")
        } else {
            t!("reports.n_registers_have_unsynced_data", n = n)
        }
    };
    let partial = match (&r.last_synced_at, r.unsynced_registers) {
        (_, 0) => t!("reports.fully_synchronized"),
        (Some(at), n) => t!(
            "reports.last_synced_time_registers",
            time = clock::moment(at),
            registers = missing(n)
        ),
        (None, n) => missing(n),
    };
    if r.freshness == "stale" {
        let time = clock::moment(&r.fetched_at);
        let says = t!(
            "reports.stale_the_cloud_cant_be_reached",
            time = time,
            partial = partial
        );
        (true, says)
    } else {
        (false, partial)
    }
}

fn shown(r: &CloudSalesReportDto) -> View {
    let e = r.currency_exponent;
    let (stale, status) = completeness(r);
    let status = t!("reports.all_registers_cloud_status", status = status);
    let tender = r.group_by == "tender";
    let by_tender = move |x: &CloudReportRowDto| {
        words::TENDERS
            .into_iter()
            .find(|k| tender && k.as_str() == x.key)
            .map(words::tender)
    };
    let named = move |x: &CloudReportRowDto| {
        if x.key == "total" {
            t!("common.total")
        } else {
            by_tender(x).unwrap_or_else(|| x.label.clone())
        }
    };
    let sold = move |x: &CloudReportRowDto| format!("{} ({})", money::amount(x.sales, e), x.sales_count);
    let back = move |x: &CloudReportRowDto| {
        if x.returns_count == 0 {
            off(x.refunds, e)
        } else {
            format!("{} ({})", off(x.refunds, e), x.returns_count)
        }
    };
    let (name, first) = match r.group_by.as_str() {
        "register" => (t!("reports.all_registers_by_register"), t!("reports.register")),
        "tender" => (t!("reports.all_registers_by_payment"), t!("common.payment")),
        _ => (t!("reports.all_registers_by_day"), t!("reports.day")),
    };
    let mut rows = r.rows.clone();
    let any = !rows.is_empty();
    rows.push(r.total.clone());
    view()
        .gap_4()
        .child(ui::banner(
            if stale { Tone::Warning } else { Tone::Neutral },
            status,
        ))
        .child(if any {
            ui::short_table(
                move || name.clone(),
                rows,
                vec![
                    ui::column(move || first.clone(), 120.0, named).grow(),
                    ui::column(
                        move || {
                            if tender {
                                t!("reports.taken")
                            } else {
                                t!("common.sales")
                            }
                        },
                        160.0,
                        sold,
                    )
                    .figures(),
                    ui::column(
                        || t!("reports.discounts"),
                        120.0,
                        move |x: &CloudReportRowDto| off(x.discount, e),
                    )
                    .figures()
                    .only_when(move || !tender),
                    ui::column(
                        || t!("common.tax"),
                        120.0,
                        move |x: &CloudReportRowDto| money::amount(x.tax, e),
                    )
                    .figures()
                    .only_when(move || !tender),
                    ui::column(|| t!("common.refunds"), 150.0, back).figures(),
                    ui::column(
                        || t!("reports.net"),
                        140.0,
                        move |x: &CloudReportRowDto| money::amount(x.net, e),
                    )
                    .figures(),
                ],
                move |x| Brief {
                    mark: None,
                    title: named(x),
                    detail: words::joined([sold(x), back(x)]),
                    value: money::amount(x.net, e),
                    state: None,
                },
                true,
            )
        } else {
            ui::empty(
                icons::CLOUD,
                || t!("reports.no_sales_from_any_register_in"),
                || t!("reports.choose_other_dates"),
            )
        })
        .children((!r.registers.is_empty()).then(|| {
            view()
                .gap_1()
                .max_w(px(560.0))
                .child(ui::heading(|| t!("reports.registers")))
                .child(ui::lines(
                    || t!("reports.registers"),
                    r.registers.iter().map(register).collect(),
                ))
        }))
        .child(ui::muted(|| t!("reports.live_sales_only_refunds_are_of")))
}

fn register(g: &CloudRegisterDto) -> Brief {
    let (tone, says) = if g.current {
        (Tone::Good, t!("reports.up_to_date"))
    } else if g.pending_known {
        (Tone::Warning, t!("reports.has_data_not_yet_sent"))
    } else if let Some(at) = &g.last_ack_at {
        let time = clock::moment(at);
        (Tone::Neutral, t!("reports.last_heard_from_time", time = time))
    } else {
        (Tone::Neutral, t!("reports.not_heard_from_yet"))
    };
    Brief {
        mark: Some(ui::Mark::Icon(icons::STORE, pos_domain::catalog::Tint::Slate)),
        title: g.code.clone(),
        detail: g.name.clone(),
        value: String::new(),
        state: Some((tone, says)),
    }
}
