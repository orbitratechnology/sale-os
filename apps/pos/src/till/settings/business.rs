//! The shop's details on receipts, its logo and this till's name.

use super::setup_file::next_shop;
use super::{Desk, fault};
use crate::places;
use crate::till::errors::describe;
use crate::ui::{self, Holds, Kind, Tone, part};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_runtime::ApiError;
use pos_runtime::api::config;
use pos_runtime::dto::{BusinessProfileDto, BusinessProfileInputDto};

const MOST_LINES: usize = 4;

/// What is typed, kept while other pages of the settings are looked at.
#[derive(Clone, Copy)]
pub struct Business {
    desk: Desk,
    /// As it is stored; `None` while it is read.
    kept: Signal<Option<BusinessProfileDto>>,
    logo: Signal<Option<String>>,
    name: Signal<String>,
    legal: Signal<String>,
    tax_no: Signal<String>,
    address: Signal<String>,
    phone: Signal<String>,
    email: Signal<String>,
    register: Signal<String>,
    /// The field that is wrong, and why.
    wrong: Signal<Option<(&'static str, String)>>,
}

fn filled(s: &str) -> Option<String> {
    Some(s.trim()).filter(|s| !s.is_empty()).map(str::to_owned)
}

impl Business {
    pub fn new() -> Self {
        let empty = || signal(String::new());
        let this = Self {
            desk: Desk::new(),
            kept: signal(None),
            logo: signal(None),
            name: empty(),
            legal: empty(),
            tax_no: empty(),
            address: empty(),
            phone: empty(),
            email: empty(),
            register: empty(),
            wrong: signal(None),
        };
        this.read();
        this
    }

    fn read(self) {
        self.desk.run(
            |s| async move { config::business_profile_get(&s).await },
            move |answer| match answer {
                Ok(p) => self.show(p),
                Err(e) => self.desk.failed(&e),
            },
        );
    }

    fn show(self, p: BusinessProfileDto) {
        batch(|| {
            self.name.set(p.name.clone());
            self.legal.set(p.legal_name.clone().unwrap_or_default());
            self.tax_no.set(p.tax_registration_no.clone().unwrap_or_default());
            self.address.set(p.address_lines.join("\n"));
            self.phone.set(p.phone.clone().unwrap_or_default());
            self.email.set(p.email.clone().unwrap_or_default());
            self.register.set(p.register_name.clone());
            self.wrong.set(None);
        });
        self.stored(p);
    }

    /// The logo changes at once, whatever is being typed.
    fn stored(self, p: BusinessProfileDto) {
        let has = p.has_logo;
        self.kept.set(Some(p));
        if !has {
            self.logo.set(None);
            return;
        }
        let till = self.desk.till;
        self.desk.start(async move {
            match till
                .ask(|s| async move { config::business_logo_get(&s).await })
                .await
            {
                Ok(picture) => self.logo.set(picture),
                Err(e) => tracing::warn!(code = e.code.as_str(), "the logo could not be read"),
            }
        });
    }

    fn input(self) -> BusinessProfileInputDto {
        BusinessProfileInputDto {
            name: self.name.get().trim().to_owned(),
            legal_name: filled(&self.legal.get()),
            tax_registration_no: filled(&self.tax_no.get()),
            address_lines: self
                .address
                .with(|a| a.lines().filter_map(filled).collect::<Vec<_>>()),
            phone: filled(&self.phone.get()),
            email: filled(&self.email.get()),
            register_name: self.register.get().trim().to_owned(),
        }
    }

    /// Whether something typed is not kept yet.
    pub fn changed(self) -> bool {
        self.kept.with(|k| {
            k.as_ref().is_some_and(|k| {
                self.input()
                    != BusinessProfileInputDto {
                        name: k.name.clone(),
                        legal_name: k.legal_name.clone(),
                        tax_registration_no: k.tax_registration_no.clone(),
                        address_lines: k.address_lines.clone(),
                        phone: k.phone.clone(),
                        email: k.email.clone(),
                        register_name: k.register_name.clone(),
                    }
            })
        })
    }

    fn versions(self) -> Option<(u32, u32)> {
        self.kept
            .with_untracked(|k| k.as_ref().map(|k| (k.business_version, k.register_version)))
    }

    fn save(self) {
        let Some((business, register)) = self.versions() else {
            return;
        };
        let input = untracked(|| self.input());
        self.wrong.set(None);
        if input.address_lines.len() > MOST_LINES {
            self.wrong
                .set(Some(("addressLines", t!("settings.at_most_4_address_lines"))));
            return;
        }
        self.desk.run(
            move |s| async move { config::business_profile_update(&s, input, business, register).await },
            move |answer| match answer {
                Ok(p) => {
                    self.show(p);
                    self.desk
                        .till
                        .notices
                        .done(t!("settings.saved_new_receipts_use_these_details"));
                    // The sidebar shows the shop's name.
                    self.desk.till.refresh();
                }
                Err(e) if e.code == ErrorCode::ConflictVersion => {
                    self.desk
                        .till
                        .notices
                        .problem(t!("settings.someone_changed_these_details_meanwhile_the"));
                    self.read();
                }
                Err(e) => match complaint(&e) {
                    Some(wrong) => self.wrong.set(Some(wrong)),
                    None => self.desk.failed(&e),
                },
            },
        );
    }

    fn picture(self, answer: Result<Option<BusinessProfileDto>, ApiError>) {
        match answer {
            Ok(Some(p)) => {
                self.stored(p);
                // The sidebar, the sign-in and the customer's screen show it.
                self.desk.till.read_brand();
            }
            Ok(None) => {}
            Err(e) => {
                let why = match (e.code, fault(&e)) {
                    (ErrorCode::ConflictVersion, _) => {
                        self.read();
                        t!("settings.someone_changed_the_business_details_meanwhile")
                    }
                    (_, (Some("logo"), Some("tooLarge"))) => t!("settings.that_file_is_larger_than_10"),
                    (_, (Some("logo"), Some("notAnImage"))) => t!("settings.that_file_is_not_a_png"),
                    (_, (Some("logo"), _)) => t!("settings.that_image_could_not_be_read"),
                    _ => describe(&e),
                };
                self.desk.till.notices.problem(why);
            }
        }
    }

    fn choose_logo(self) {
        if let Some((version, _)) = self.versions() {
            self.desk.run(
                move |s| async move { config::business_logo_choose(&s, version).await },
                move |answer| self.picture(answer),
            );
        }
    }

    fn clear_logo(self) {
        if let Some((version, _)) = self.versions() {
            self.desk.run(
                move |s| async move { config::business_logo_clear(&s, version).await },
                move |answer| self.picture(answer.map(Some)),
            );
        }
    }

    fn says(self, field: &'static str) -> impl Fn() -> Option<String> + Clone + 'static {
        move || {
            self.wrong.with(|w| {
                w.as_ref()
                    .filter(|(f, _)| *f == field)
                    .map(|(_, why)| why.clone())
            })
        }
    }
}

/// The runtime's name of each field, with its label.
const FIELDS: [(&str, &str); 7] = [
    ("name", "common.business_name"),
    ("legalName", "settings.legal_name"),
    ("taxRegistrationNo", "settings.tax_registration_number"),
    ("addressLines", "settings.address"),
    ("phone", "settings.phone"),
    ("email", "settings.email"),
    ("registerName", "settings.this_tills_name"),
];

fn complaint(e: &ApiError) -> Option<(&'static str, String)> {
    let (field, value) = fault(e);
    let (field, label) = FIELDS.into_iter().find(|(f, _)| Some(*f) == field)?;
    let label = t!(label);
    let why = match (field, value) {
        ("email", _) => t!("settings.that_is_not_an_email_address"),
        ("addressLines", None) => t!("settings.at_most_4_address_lines"),
        (_, Some(n)) => t!("settings.label_at_most_n_characters", label = label, n = n),
        (_, None) => t!("settings.label_is_required", label = label),
    };
    Some((field, why))
}

pub(super) fn form(b: Business) -> impl IntoElement {
    view().child(b.desk.trouble()).child(
        when(move || b.kept.with(Option::is_some), move || details(b))
            .otherwise(move || when(move || b.desk.problem.with(Option::is_none), ui::loading)),
    )
}

fn details(b: Business) -> impl IntoElement {
    let save = move || b.save();
    let line = move |field: &'static str, holds: Holds, value: Signal<String>, help: Option<&'static str>| {
        let label = FIELDS
            .into_iter()
            .find(|(f, _)| *f == field)
            .map_or("common.name", |(_, l)| l);
        ui::entry(move || t!(label), holds, value)
            .note(move || help.map(|h| t!(h)))
            .error(b.says(field))
    };
    on_key("mod+s", move |_| save());
    view()
        .gap_5()
        .child(
            ui::card()
                .p_5()
                .gap_4()
                .child(line(
                    "name",
                    Holds::Name(80),
                    b.name,
                    Some("settings.printed_at_the_top_of_every"),
                ))
                .child(line(
                    "legalName",
                    Holds::Name(80),
                    b.legal,
                    Some("settings.the_registered_company_name_if_it"),
                ))
                .child(line(
                    "taxRegistrationNo",
                    Holds::Code(40),
                    b.tax_no,
                    Some("settings.printed_on_receipts_e_g_a"),
                ))
                .child(ui::field(
                    || t!("settings.address"),
                    || Some(t!("settings.up_to_4_lines_printed_under")),
                    b.says("addressLines"),
                    ui::text_input(|| t!("settings.address"), Holds::Lines(MOST_LINES, 80), b.address)
                        .min_h(|| px(84.0)),
                ))
                .child(
                    view()
                        .gap_4()
                        .style_when(|| !ui::phone(), |s| s.flex_row())
                        .child(
                            line("phone", Holds::Phone, b.phone, None)
                                .show()
                                .flex_grow(1.0)
                                .basis(px(0.0)),
                        )
                        .child(
                            line("email", Holds::Email, b.email, None)
                                .show()
                                .flex_grow(1.0)
                                .basis(px(0.0)),
                        ),
                )
                .child(line(
                    "registerName",
                    Holds::Name(40),
                    b.register,
                    Some("settings.shown_on_receipts_and_reports_e"),
                )),
        )
        .child(
            ui::row().gap_3().child(
                ui::button(Kind::Primary, || t!("settings.save_details"), save)
                    .disabled(move || b.desk.busy.get() || !b.changed()),
            ),
        )
        .child(part(|| t!("settings.fixed_at_setup"), fixed(b)))
        .child(next_shop(b.desk))
}

/// The logo, as it is and to change.
pub(super) fn logo(b: Business) -> impl IntoElement {
    let has = move || b.kept.with(|k| k.as_ref().is_some_and(|k| k.has_logo));
    ui::card()
        .p_4()
        .gap_3()
        .child(dynamic(move || {
            b.logo.get().map(|picture| {
                // As it is everywhere else: on white, in the dark look too.
                ui::shop_mark(
                    move || Some(picture.clone()),
                    || t!("settings.the_business_logo"),
                    || 84.0,
                    false,
                )
                .into_element()
            })
        }))
        .child(ui::caption(|| t!("settings.a_png_or_jpeg_picture_shown")))
        .child(
            ui::row()
                .gap_2()
                .child(
                    ui::button(
                        Kind::Secondary,
                        move || {
                            if has() {
                                t!("settings.change_logo")
                            } else {
                                t!("settings.choose_a_logo")
                            }
                        },
                        move || b.choose_logo(),
                    )
                    .disabled(move || b.desk.busy.get()),
                )
                .child(when(has, move || {
                    ui::button(Kind::Ghost, || t!("settings.remove_logo"), move || b.clear_logo())
                })),
        )
}

fn fixed(b: Business) -> impl IntoElement {
    let say = move |read: fn(&BusinessProfileDto) -> String| {
        move || b.kept.with(|k| k.as_ref().map(read).unwrap_or_default())
    };
    ui::card()
        .p_4()
        .gap_2()
        .child(
            view()
                .child(ui::fact(
                    || t!("settings.country"),
                    say(|k| places::country(&k.country_code)),
                ))
                .child(ui::fact(
                    || t!("common.time_zone"),
                    say(|k| places::zone(&k.timezone)),
                ))
                .child(ui::fact(
                    || t!("common.currency"),
                    say(|k| places::currency(&k.currency_code)),
                ))
                .child(ui::fact(
                    || t!("settings.prices"),
                    say(|k| {
                        if k.prices_include_tax {
                            t!("settings.include_tax")
                        } else {
                            t!("settings.exclude_tax")
                        }
                    }),
                ))
                .child(ui::fact(
                    || t!("settings.till_code"),
                    say(|k| k.register_code.clone()),
                )),
        )
        .child(ui::toned(Tone::Neutral, || {
            t!("settings.chosen_when_the_till_was_set")
        }))
}
