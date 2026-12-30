//! Who can sign in to this till and what they may do. Each person has their own PIN, and a card or
//! tag if the owner gives them one; nobody shares the owner's. Someone deactivated keeps their history.

use super::{Desk, fault};
use crate::till::errors::describe;
use crate::till::records::{self, Loaded};
use crate::till::start::{is_pin, pin_field};
use crate::till::state::role_name;
use crate::ui::{self, Kind, Tone, Width, icons, part, stack};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_domain::access::Role;
use pos_runtime::ApiError;
use pos_runtime::api::app;
use pos_runtime::dto::{NewStaffInput, StaffDto, StaffUpdateInput};

const LONGEST: u32 = 80;
const ROLES: [(&str, Role); 3] = [
    ("cashier", Role::Cashier),
    ("manager", Role::Manager),
    ("owner", Role::Owner),
];

fn title(role: Role) -> String {
    match role {
        Role::Cashier => t!("common.cashier"),
        Role::Manager => t!("settings.manager"),
        Role::Owner => t!("common.owner"),
    }
}

fn may(role: Role) -> String {
    match role {
        Role::Cashier => t!("settings.cashiers_can_sell_make_returns_with"),
        Role::Manager => t!("settings.managers_can_do_everything_a_cashier"),
        Role::Owner => t!("settings.owners_can_do_everything_including_staff"),
    }
}

/// The dialog that is open.
#[derive(Clone, PartialEq)]
enum Open {
    New,
    Edit(StaffDto),
    Pin(StaffDto),
    Card(StaffDto),
    Deactivate(StaffDto),
}

#[derive(Clone, Copy)]
struct Team {
    desk: Desk,
    all: Loaded<Vec<StaffDto>>,
    open: Signal<Option<Open>>,
    /// The field that is wrong, and why.
    wrong: Signal<Option<(&'static str, String)>>,
}

impl Team {
    fn show(self, what: Option<Open>) {
        batch(|| {
            self.desk.problem.set(None);
            self.wrong.set(None);
            self.open.set(what);
        });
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

    /// Hears what came of a change; `said` is what it did.
    fn done(self, answer: Result<StaffDto, ApiError>, said: impl FnOnce(&StaffDto) -> String) {
        match answer {
            Ok(person) => {
                self.show(None);
                self.desk.till.notices.done(said(&person));
                self.all.again();
            }
            Err(e) if e.code == ErrorCode::ConflictVersion => {
                self.show(None);
                self.desk
                    .till
                    .notices
                    .problem(t!("settings.someone_changed_this_staff_member_meanwhile"));
                self.all.again();
            }
            Err(e) => match complaint(&e) {
                Some(wrong) => self.wrong.set(Some(wrong)),
                // Without a dialog there is nowhere to say it but in passing.
                None if self.open.with_untracked(Option::is_none) => self.desk.till.report(&e),
                None => self.desk.problem.set(Some(describe(&e))),
            },
        }
    }

    fn reactivate(self, p: &StaffDto) {
        let (id, version) = (p.user_id, p.version);
        self.desk.run(
            move |s| async move { app::staff_reactivate(&s, id, version).await },
            move |answer| {
                self.done(answer, |p| {
                    t!("settings.name_can_sign_in_again_with", name = p.display_name)
                });
            },
        );
    }
}

fn complaint(e: &ApiError) -> Option<(&'static str, String)> {
    if e.code != ErrorCode::ValidationFailed {
        return None;
    }
    Some(match fault(e) {
        (Some("displayName"), Some("taken")) => {
            ("name", t!("settings.another_active_staff_member_already_has"))
        }
        (Some("displayName"), Some(n)) => ("name", t!("settings.names_can_be_at_most_n", n = n)),
        (Some("displayName"), None) => ("name", t!("common.enter_a_name")),
        (Some("pin"), Some("same")) => ("pin", t!("settings.the_new_pin_must_differ_from")),
        (Some("pin"), _) => ("pin", t!("settings.a_pin_is_4_to_8")),
        (Some("card"), Some("taken")) => ("card", t!("settings.someone_else_has_this_card")),
        (Some("card"), _) => ("card", t!("settings.this_card_cannot_be_used")),
        (Some("role"), _) => ("role", t!("settings.the_business_must_keep_at_least")),
        _ => return None,
    })
}

pub(super) fn staff() -> impl IntoElement {
    let desk = Desk::new();
    let team = Team {
        desk,
        all: records::load(desk.till, || (), |s, ()| async move { app::staff_list(&s).await }),
        open: signal(None),
        wrong: signal(None),
    };
    view()
        .gap_5()
        .child(ui::row().child(ui::icon_button(
            Kind::Primary,
            icons::USER_PLUS,
            || t!("settings.add_a_staff_member"),
            move || team.show(Some(Open::New)),
        )))
        .child(team.all.show(move |all| {
            let rows = |active: bool| {
                all.iter()
                    .filter(|p| p.active == active)
                    .map(|p| person(team, p.clone()))
                    .collect::<Vec<_>>()
            };
            let gone = rows(false);
            view()
                .gap_5()
                .child(part(|| t!("settings.people_who_can_sign_in"), stack(rows(true))))
                .children((!gone.is_empty()).then(|| part(|| t!("settings.deactivated_staff"), stack(gone))))
        }))
        .child(dynamic(move || {
            team.open.get().map(|what| untracked(|| dialog(team, what)))
        }))
}

fn person(team: Team, p: StaffDto) -> AnyElement {
    let (name, role) = (p.display_name.clone(), p.role);
    let (about, who) = (name.clone(), name.clone());
    let has_card = p.has_card;
    let which = stored(p.clone());
    let show = move |open: fn(StaffDto) -> Open| move || team.show(Some(open(which.with(|p| p.clone()))));
    ui::row()
        .gap_3()
        .px_5()
        .py_2()
        .min_h(px(56.0))
        .child(ui::initials(move || who.clone(), ui::Slot::Small))
        .child(
            view()
                .flex_1()
                .child(ui::strong(name).number_of_lines(1))
                .children(
                    (p.active && p.must_change_pin)
                        .then(|| ui::caption(|| t!("settings.new_pin_at_next_sign_in"))),
                )
                .children((p.active && p.has_card).then(|| ui::caption(|| t!("settings.has_a_card")))),
        )
        .child(ui::badge(Tone::Neutral, move || title(role)))
        .child(if p.active {
            ui::more_menu(move || t!("settings.actions_for_name", name = about))
                .child(ui::menu_action(
                    icons::PENCIL,
                    || t!("common.edit"),
                    || false,
                    show(Open::Edit),
                ))
                .child(ui::menu_action(
                    icons::KEY_ROUND,
                    || t!("settings.reset_pin"),
                    || false,
                    show(Open::Pin),
                ))
                .child(ui::menu_action(
                    icons::ID_CARD,
                    move || {
                        if has_card {
                            t!("settings.change_or_remove_the_card")
                        } else {
                            t!("settings.give_a_card")
                        }
                    },
                    || false,
                    show(Open::Card),
                ))
                .child(ui::menu_action(
                    icons::BAN,
                    || t!("settings.deactivate"),
                    || false,
                    show(Open::Deactivate),
                ))
                .into_element()
        } else {
            ui::button(
                Kind::Secondary,
                || t!("settings.reactivate"),
                move || which.with(|p| team.reactivate(p)),
            )
            .accessibility_label(move || {
                Some(SharedString::from(t!("settings.reactivate_name", name = about)))
            })
            .disabled(move || team.desk.busy.get())
            .into_element()
        })
        .into_element()
}

fn dialog(team: Team, what: Open) -> AnyElement {
    match what {
        Open::New => add(team).into_element(),
        Open::Edit(p) => edit(team, p).into_element(),
        Open::Pin(p) => reset(team, p).into_element(),
        Open::Card(p) => card(team, p).into_element(),
        Open::Deactivate(p) => deactivate(team, p).into_element(),
    }
}

fn role_field(team: Team, role: Signal<Role>) -> View {
    ui::field(
        || t!("settings.role"),
        ui::none,
        team.says("role"),
        view()
            .gap_2()
            .child(ui::segmented(
                move || role.get(),
                ROLES
                    .into_iter()
                    .map(|(_, r)| (r, Box::new(move || title(r)) as Box<dyn Fn() -> String>))
                    .collect(),
                move |r| role.set(r),
            ))
            .child(ui::caption(move || may(role.get()))),
    )
}

fn name_field(team: Team, name: Signal<String>, submit: impl Fn() + 'static) -> View {
    ui::field(
        || t!("common.name"),
        || Some(t!("settings.the_name_is_shown_on_the")),
        team.says("name"),
        ui::text_input(|| t!("common.name"), name)
            .auto_focus(true)
            .max_length(LONGEST)
            .on_submit(ui::entered(move |_| submit())),
    )
}

/// Checked here first, so that a slip is answered at once.
fn good_pin(team: Team, pin: Signal<String>, again: Signal<String>) -> Option<String> {
    let chosen = pin.get_untracked();
    let why = if !is_pin(&chosen) {
        t!("settings.a_pin_is_4_to_8")
    } else if chosen != again.get_untracked() {
        t!("settings.the_two_pins_differ")
    } else {
        return Some(chosen);
    };
    team.wrong.set(Some(("pin", why)));
    None
}

fn save(team: Team, label: impl Fn() -> String + 'static, act: impl Fn() + 'static) -> View {
    ui::dialog_actions(
        move || team.show(None),
        ui::button(Kind::Primary, label, act).disabled(move || team.desk.busy.get()),
    )
}

fn add(team: Team) -> impl IntoElement {
    let (name, role) = (signal(String::new()), signal(Role::Cashier));
    let (pin, again) = (signal(String::new()), signal(String::new()));
    let go = move || {
        team.wrong.set(None);
        let display_name = name.get_untracked().trim().to_owned();
        if display_name.is_empty() {
            team.wrong.set(Some(("name", t!("common.enter_a_name"))));
            return;
        }
        let Some(pin) = good_pin(team, pin, again) else {
            return;
        };
        let input = NewStaffInput {
            display_name,
            role: role.get_untracked(),
            pin,
        };
        team.desk.run(
            move |s| async move { app::staff_create(&s, input).await },
            move |answer| {
                team.done(answer, |p| {
                    t!(
                        "settings.name_can_now_sign_in_as",
                        name = p.display_name,
                        role = role_name(p.role)
                    )
                });
            },
        );
    };
    ui::modal(
        || t!("settings.add_a_staff_member"),
        Width::Small,
        move || team.show(None),
        view()
            .gap_4()
            .child(team.desk.trouble())
            .child(name_field(team, name, go))
            .child(role_field(team, role))
            .child(pin_field(
                || t!("settings.pin_4_8_digits"),
                pin,
                team.says("pin"),
                false,
                go,
            ))
            .child(pin_field(|| t!("common.pin_again"), again, ui::none, false, go))
            .child(save(team, || t!("common.add"), go)),
    )
}

fn edit(team: Team, p: StaffDto) -> impl IntoElement {
    let (name, role) = (signal(p.display_name.clone()), signal(p.role));
    let heading = p.display_name.clone();
    let p = stored(p);
    let go = move || {
        team.wrong.set(None);
        let typed = name.get_untracked().trim().to_owned();
        let input = p.with(|p| StaffUpdateInput {
            user_id: p.user_id,
            base_version: p.version,
            display_name: (typed != p.display_name).then_some(typed),
            role: Some(role.get_untracked()).filter(|r| *r != p.role),
        });
        if input.display_name.is_none() && input.role.is_none() {
            team.show(None);
            return;
        }
        team.desk.run(
            move |s| async move { app::staff_update(&s, input).await },
            move |answer| team.done(answer, |_| t!("settings.saved")),
        );
    };
    ui::modal(
        move || t!("settings.edit_name", name = heading),
        Width::Small,
        move || team.show(None),
        view()
            .gap_4()
            .child(team.desk.trouble())
            .child(name_field(team, name, go))
            .child(role_field(team, role))
            .child(save(team, || t!("common.save"), go)),
    )
}

fn reset(team: Team, p: StaffDto) -> impl IntoElement {
    let (pin, again) = (signal(String::new()), signal(String::new()));
    let (id, version) = (p.user_id, p.version);
    let go = move || {
        team.wrong.set(None);
        let Some(pin) = good_pin(team, pin, again) else {
            return;
        };
        team.desk.run(
            move |s| async move { app::staff_reset_pin(&s, id, version, pin).await },
            move |answer| {
                team.done(answer, |p| {
                    t!("settings.name_chooses_a_new_pin_at", name = p.display_name)
                });
            },
        );
    };
    ui::modal(
        move || t!("settings.new_pin_for_name", name = p.display_name),
        Width::Small,
        move || team.show(None),
        view()
            .gap_4()
            .child(team.desk.trouble())
            .child(ui::body(|| t!("settings.tell_them_the_temporary_pin_the")))
            .child(pin_field(
                || t!("common.temporary_pin"),
                pin,
                team.says("pin"),
                true,
                go,
            ))
            .child(pin_field(
                || t!("settings.temporary_pin_again"),
                again,
                ui::none,
                false,
                go,
            ))
            .child(save(team, || t!("settings.set_pin"), go)),
    )
}

/// Whatever a reader types when a card or tag is held to it, or a barcode; from a reader on a port
/// or a USB device it comes by itself.
fn card(team: Team, p: StaffDto) -> impl IntoElement {
    let (id, version, had) = (p.user_id, p.version, p.has_card);
    let code = signal(String::new());
    let set = move |card: Option<String>| {
        team.wrong.set(None);
        let given = card.is_some();
        team.desk.run(
            move |s| async move { app::staff_set_card(&s, id, version, card).await },
            move |answer| {
                // Not one that can be used: the next one starts afresh.
                code.set(String::new());
                team.done(answer, |p| {
                    if given {
                        t!("settings.name_can_use_the_card_now", name = p.display_name)
                    } else {
                        t!("settings.the_card_of_name_no_longer", name = p.display_name)
                    }
                });
            },
        );
    };
    let go = move || {
        let typed = code.get_untracked();
        if !typed.trim().is_empty() {
            set(Some(typed));
        }
    };
    team.desk.till.take_cards(move |card| {
        if !team.desk.busy.get_untracked() {
            set(Some(card));
        }
    });
    let mut actions = ui::row().justify_end().flex_wrap().gap_2();
    if had {
        actions = actions.child(
            ui::button(Kind::Danger, || t!("settings.remove_the_card"), move || set(None))
                .disabled(move || team.desk.busy.get()),
        );
    }
    ui::modal(
        move || t!("settings.card_for_name", name = p.display_name),
        Width::Small,
        move || team.show(None),
        view()
            .gap_4()
            .child(team.desk.trouble())
            .child(ui::body(|| t!("settings.whoever_holds_this_card_signs_in")))
            .child(ui::field(
                || t!("settings.card"),
                || Some(t!("settings.hold_it_to_the_reader_or")),
                team.says("card"),
                ui::text_input(|| t!("settings.card"), code)
                    .masked(true)
                    .auto_focus(true)
                    .on_submit(ui::entered(move |_| go())),
            ))
            .child(
                actions
                    .child(ui::button(
                        Kind::Ghost,
                        || t!("common.cancel"),
                        move || {
                            team.show(None);
                        },
                    ))
                    .child(
                        ui::button(Kind::Primary, || t!("common.save"), go)
                            .disabled(move || team.desk.busy.get() || code.with(|c| c.trim().is_empty())),
                    ),
            ),
    )
}

fn deactivate(team: Team, p: StaffDto) -> impl IntoElement {
    let (id, version) = (p.user_id, p.version);
    let (heading, name) = (p.display_name.clone(), p.display_name);
    let go = move || {
        team.desk.run(
            move |s| async move { app::staff_deactivate(&s, id, version).await },
            move |answer| {
                // The last owner cannot go: said here, as there is no field for it.
                let answer = answer.inspect_err(|e| {
                    if let Some((_, why)) = complaint(e) {
                        team.desk.problem.set(Some(why));
                    }
                });
                team.done(answer, |p| {
                    t!("settings.name_can_no_longer_sign_in", name = p.display_name)
                });
            },
        );
    };
    ui::modal(
        move || t!("settings.deactivate_name", name = heading),
        Width::Small,
        move || team.show(None),
        view()
            .gap_4()
            .child(team.desk.trouble())
            .child(ui::body(move || {
                t!("settings.deactivate_name_they_can_no_longer", name = name)
            }))
            .child(ui::dialog_actions(
                move || team.show(None),
                ui::button(Kind::Danger, || t!("settings.deactivate"), go)
                    .disabled(move || team.desk.busy.get()),
            )),
    )
}
