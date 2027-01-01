//! The shop's payment QR code: shown to a camera or a scanner once, or pasted.

use super::Desk;
use crate::till::camera;
use crate::till::errors::describe;
use crate::till::qr::qr;
use crate::till::records;
use crate::ui::{self, Holds, Kind, Tone, icons};
use nsh_core::prelude::*;
use pos_domain::Money;
use pos_domain::payment_qr::QrError;
use pos_runtime::ApiError;
use pos_runtime::api::app;
use pos_runtime::dto::SettingDto;
use serde_json::Value;

const KEY: &str = "payments.qr_code";

pub(super) fn code() -> impl IntoElement {
    let desk = Desk::new();
    let all = records::load(
        desk.till,
        || (),
        |s, ()| async move { app::settings_get(&s).await },
    );
    all.show(move |settings: &Vec<SettingDto>| {
        let Some(setting) = settings.iter().find(|s| s.key == KEY) else {
            return view();
        };
        let version = setting.version;
        let problem = signal(None::<String>);
        let typed = signal(String::new());
        let keep = move |value: Value| {
            problem.set(None);
            desk.run(
                move |s| async move { app::settings_update(&s, KEY.into(), value, version).await },
                move |answer| match answer {
                    Ok(_) => {
                        desk.till.load_preferences();
                        all.again();
                    }
                    Err(e) => problem.set(Some(why(&e).unwrap_or_else(|| describe(&e)))),
                },
            );
        };
        let read = move |text: &str| {
            let text = text.trim().to_owned();
            if !text.is_empty() {
                keep(Value::from(text));
            }
        };
        desk.till.take_scans(move |code| read(&code));
        let has = !setting.value.is_null();
        ui::card()
            .p_5()
            .gap_4()
            .child(if has {
                kept(desk, keep).into_element()
            } else {
                view()
                    .gap_3()
                    .children(
                        (untracked(|| desk.till.workspace().country_code) == "LK")
                            .then(|| ui::logo(ui::Brand::LankaQr, 64.0)),
                    )
                    .child(ui::body(|| t!("payments.the_code_your_bank_gave_you")))
                    .child(
                        ui::row()
                            .gap_2()
                            .child(
                                ui::text_input(
                                    || t!("payments.scan_or_paste_the_code"),
                                    Holds::Words(512),
                                    typed,
                                )
                                .placeholder(|| t!("payments.scan_or_paste_the_code"))
                                .auto_correct(false)
                                .flex_1()
                                .on_submit(move |text: &str| read(text)),
                            )
                            .child(camera::button())
                            .child(ui::button(
                                Kind::Secondary,
                                || t!("common.save"),
                                move || read(&typed.get_untracked()),
                            )),
                    )
                    .into_element()
            })
            .child(dynamic(move || {
                problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
            }))
    })
}

/// Who is paid, with a code to try: a real payment of the smallest amount shows that it arrives.
fn kept(desk: Desk, keep: impl Fn(Value) + Copy + 'static) -> impl IntoElement {
    let store = desk.till;
    let code = move || store.payment_code();
    let name = move || code().map(|c| c.0.name().to_owned()).unwrap_or_default();
    let city = move || code().map(|c| c.0.city().to_owned()).unwrap_or_default();
    let one = move || {
        code().and_then(|(code, currency)| {
            let one = Money::from_minor(10_i64.pow(u32::from(currency.exponent)));
            code.for_payment(one, currency, "TEST").ok()
        })
    };
    let lanka = move || code().is_some_and(|c| c.0.is_lanka_qr());
    let try_it = signal(false);
    view()
        .gap_4()
        .child(
            ui::row()
                .flex_wrap()
                .gap_3()
                .child(ui::icon(icons::CIRCLE_CHECK, move || Tone::Good.ink()))
                .child(when(lanka, || ui::logo(ui::Brand::LankaQr, 44.0)))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(160.0))
                        .child(ui::strong(name))
                        .child(ui::caption(city)),
                )
                .child(ui::button(
                    Kind::Secondary,
                    || t!("payments.try_it"),
                    move || try_it.update(|t| *t = !*t),
                ))
                .child(ui::button(
                    Kind::Ghost,
                    || t!("common.remove"),
                    move || keep(Value::Null),
                )),
        )
        .child(when(try_it, move || {
            ui::row()
                .flex_wrap()
                .gap_4()
                .child(qr(|| t!("payments.try_it"), one, || 200.0))
                .child(
                    ui::body(|| t!("payments.scan_it_with_your_own_phone"))
                        .flex_1()
                        .min_w(px(180.0)),
                )
        }))
}

/// What was wrong with a code, in the person's language.
fn why(answer: &ApiError) -> Option<String> {
    let is = |e: QrError| answer.message == e.to_string();
    Some(if is(QrError::NotAPaymentCode) {
        t!("payments.that_is_not_a_shops_payment")
    } else if is(QrError::Damaged) {
        t!("payments.the_code_was_not_read_whole")
    } else if is(QrError::ForOnePayment) {
        t!("payments.that_code_is_for_one_payment")
    } else if is(QrError::OtherCurrency) {
        t!("payments.that_code_is_for_another_currency")
    } else {
        return None;
    })
}
