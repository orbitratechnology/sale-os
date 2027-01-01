//! A till brought back on this device in place of setting up a new shop: from a stick, a folder or
//! a file, or from backups that are still here. The recovery key opens the backup, the person sees
//! whose till it is, and only then it takes its place.

use super::centred;
use super::key::{key_field, number, typed};
use super::restore::{account, restore};
use crate::clock;
use crate::till::drives;
use crate::till::errors::describe;
use crate::till::join;
use crate::till::state::{Till, till};
use crate::till::words::{file_size, restored, sales};
use crate::ui::{self, Kind, Tone, icons, setting, stack};
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_domain::catalog::Tint;
use pos_runtime::api::backup::{DriveAnswerDto, DriveCodeDto};
use pos_runtime::api::recover as api;
use pos_runtime::api::recover::{FoundBackupDto, RecoverWaysDto, TillInBackupDto};
use pos_runtime::api::restore::cloud_restore_sign_in;
use pos_runtime::api::shop::ShopPart;
use pos_runtime::drives::Company;
use pos_runtime::{ApiError, AppServices};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, PartialEq)]
enum At {
    Ways,
    List(Vec<FoundBackupDto>),
    /// The backup does not open with a key this device has.
    Key(FoundBackupDto),
    Sure(TillInBackupDto),
    /// The till was linked to the cloud, and the owner signs in there first.
    SignIn(TillInBackupDto),
    Cloud,
    /// The owner lets this device into their drive.
    Drive(DriveCodeDto),
}

/// Asking the runtime one thing at a time, with what went wrong.
#[derive(Clone, Copy)]
pub(in crate::till) struct Asking {
    pub store: Till,
    pub busy: Signal<bool>,
    pub problem: Signal<Option<String>>,
}

impl Asking {
    pub fn new() -> Self {
        Self {
            store: till(),
            busy: signal(false),
            problem: signal(None),
        }
    }

    pub fn ask<T, F>(
        self,
        ask: impl FnOnce(Arc<AppServices>) -> F + 'static,
        then: impl FnOnce(Result<T, ApiError>) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = Result<T, ApiError>> + Send + 'static,
    {
        if self.busy.get_untracked() {
            return;
        }
        batch(|| {
            self.busy.set(true);
            self.problem.set(None);
        });
        self.store.start(async move {
            let answer = self.store.ask(ask).await;
            batch(|| {
                self.busy.set(false);
                then(answer);
            });
        });
    }

    /// In the words for someone with a backup in their hand.
    pub fn failed(self, e: &ApiError) {
        self.problem.set(Some(match e.code {
            ErrorCode::StoreLocked | ErrorCode::ValidationFailed => {
                t!("setup.that_key_does_not_open_this_backup")
            }
            ErrorCode::StoreCorrupt => t!("recover.that_backup_is_damaged"),
            _ => describe(e),
        }));
    }

    pub fn trouble(self) -> impl IntoElement {
        when(
            move || self.problem.with(Option::is_some),
            move || ui::banner(Tone::Danger, move || self.problem.get().unwrap_or_default()),
        )
    }
}

#[derive(Clone, Copy)]
struct Back {
    asking: Asking,
    at: Signal<At>,
    /// Where "Back" leads from the backup that was chosen.
    list: Signal<Vec<FoundBackupDto>>,
    key: Signal<String>,
    email: Signal<String>,
    password: Signal<String>,
    done: Signal<bool>,
}

impl Back {
    fn listed(self, found: Vec<FoundBackupDto>) {
        if found.is_empty() {
            self.asking.problem.set(Some(t!("recover.no_backups_there")));
            return;
        }
        self.list.set(found.clone());
        self.at.set(At::List(found));
    }

    fn folder(self) {
        self.asking.ask(
            |s| async move { api::recover_choose_folder(&s).await },
            move |answer| match answer {
                Ok(Some(found)) => self.listed(found),
                Ok(None) => {}
                Err(e) => self.asking.problem.set(Some(describe(&e))),
            },
        );
    }

    fn file(self) {
        self.asking.ask(
            |s| async move { api::recover_choose_file(&s).await },
            move |answer| match answer {
                Ok(Some(found)) => {
                    self.list.set(Vec::new());
                    self.look(found, false);
                }
                Ok(None) => {}
                Err(e) => self.asking.problem.set(Some(describe(&e))),
            },
        );
    }

    fn here(self) {
        self.asking.ask(
            |s| async move { api::recover_look_here(&s).await },
            move |answer| match answer {
                Ok(found) => self.listed(found),
                Err(e) => self.asking.problem.set(Some(describe(&e))),
            },
        );
    }

    fn drive(self, company: Company) {
        self.asking.ask(
            move |s| async move { api::recover_drive_sign_in(&s, company).await },
            move |answer| match answer {
                Ok(code) => {
                    self.at.set(At::Drive(code.clone()));
                    self.wait_for_the_owner(code);
                }
                Err(e) => self.asking.problem.set(Some(drives::wrong(&e))),
            },
        );
    }

    /// Until the owner has answered on their phone, or goes back.
    fn wait_for_the_owner(self, code: DriveCodeDto) {
        let store = self.asking.store;
        store.start(async move {
            loop {
                let answer = store
                    .ask(|s| async move { api::recover_drive_signed_in(&s).await })
                    .await;
                let this = At::Drive(code.clone());
                if untracked(|| self.at.try_get()) != Some(this) {
                    return;
                }
                let trouble = match answer {
                    Ok(a) if a.answer == DriveAnswerDto::Waiting => continue,
                    Ok(a) if a.answer == DriveAnswerDto::Done && !a.found.is_empty() => {
                        self.listed(a.found);
                        return;
                    }
                    Ok(a) => drives::trouble(a.answer).or_else(|| Some(t!("drives.no_backups_there"))),
                    Err(e) => Some(drives::wrong(&e)),
                };
                batch(|| {
                    self.at.set(At::Ways);
                    self.asking.problem.set(trouble);
                });
                return;
            }
        });
    }

    /// Opens a backup: first with what this device has, then with the key that was typed.
    fn look(self, of: FoundBackupDto, typed: bool) {
        let key = typed.then(|| self.key.get_untracked());
        let id = of.id.clone();
        self.asking.ask(
            move |s| async move { api::recover_check(&s, id, key).await },
            move |answer| match answer {
                Ok(till) => self.at.set(At::Sure(till)),
                Err(e) if e.code == ErrorCode::StoreLocked && !typed => self.at.set(At::Key(of)),
                Err(e) => self.asking.failed(&e),
            },
        );
    }

    /// `code`: from the main till, for one that was among several.
    fn bring(self, of: TillInBackupDto, code: Option<String>) {
        let (id, key) = (of.backup.id.clone(), self.key.get_untracked());
        let with_a_code = code.is_some();
        self.asking.ask(
            move |s| async move { api::recover_here(&s, id, Some(key), code).await },
            move |answer| match answer {
                Ok(()) => self.done.set(true),
                Err(e) if e.code == ErrorCode::AuthRequired => self.at.set(At::SignIn(of)),
                Err(e) if with_a_code => self.asking.problem.set(Some(join::wrong(&e))),
                Err(e) => self.asking.failed(&e),
            },
        );
    }

    fn sign_in(self, of: TillInBackupDto) {
        let email = self.email.with_untracked(|e| e.trim().to_owned());
        let password = self.password.get_untracked();
        if email.is_empty() || password.is_empty() {
            return;
        }
        // Not kept once it has been sent.
        self.password.set(String::new());
        self.asking.ask(
            move |s| async move { cloud_restore_sign_in(&s, email, password).await },
            move |answer| match answer {
                Ok(_) => self.bring(of, None),
                Err(e) => self.asking.problem.set(Some(describe(&e))),
            },
        );
    }
}

pub fn back(ways: RecoverWaysDto, leave: impl Fn() + Copy + 'static) -> impl IntoElement {
    let b = Back {
        asking: Asking::new(),
        at: signal(At::Ways),
        list: signal(Vec::new()),
        key: signal(String::new()),
        email: signal(String::new()),
        password: signal(String::new()),
        done: signal(false),
    };
    let previous = move || {
        batch(|| {
            b.asking.problem.set(None);
            let list = b.list.get_untracked();
            match b.at.get_untracked() {
                At::Ways => leave(),
                At::Key(_) | At::Sure(_) if !list.is_empty() => b.at.set(At::List(list)),
                At::SignIn(of) => b.at.set(At::Sure(of)),
                _ => b.at.set(At::Ways),
            }
        });
    };
    when(
        move || b.at.with(|at| *at == At::Cloud),
        move || restore(move || b.at.set(At::Ways)),
    )
    .otherwise(move || {
        centred(
            view()
                .w(relative(1.0))
                .max_w(px(600.0))
                .gap_6()
                .child(ui::title(|| t!("recover.bring_a_till_back")).text_2xl())
                .child(
                    when(b.done, || ui::banner(Tone::Good, restored)).otherwise(move || {
                        view().gap_4().child(b.asking.trouble()).child(dynamic(move || {
                            let at = b.at.get();
                            Some(untracked(|| match at {
                                At::Ways => choose_way(b, ways, previous),
                                At::List(found) => choose(b, found, previous),
                                At::Key(of) => with_key(b, of, previous),
                                At::Sure(of) => sure(b, of, previous),
                                At::SignIn(of) => account(
                                    b.email,
                                    b.password,
                                    b.asking.busy,
                                    || t!("recover.it_was_linked_to_the_cloud"),
                                    move || b.sign_in(of.clone()),
                                    previous,
                                ),
                                At::Cloud => view(),
                                At::Drive(code) => ui::card()
                                    .p_6()
                                    .gap_5()
                                    .child(ui::heading(move || {
                                        t!("drives.sign_in_to", drive = code.company.drive())
                                    }))
                                    .child(drives::code(&code))
                                    .child(ui::row().child(leaving(b, previous))),
                            }))
                        }))
                    }),
                ),
        )
    })
}

fn leaving(b: Back, previous: impl Fn() + 'static) -> impl IntoElement {
    ui::button(Kind::Secondary, || t!("common.back"), previous).disabled(b.asking.busy)
}

fn drive_help() -> String {
    t!("drives.sign_in_on_your_phone")
}

fn choose_way(b: Back, ways: RecoverWaysDto, previous: impl Fn() + Copy + 'static) -> View {
    let way = move |name: fn() -> String, help: fn() -> String, act: fn(Back)| {
        let brand = ui::Brand::of_folder(&name()).map(|b| ui::logo(b, 32.0));
        let choose = setting(
            name,
            help,
            ui::button(Kind::Secondary, || t!("setup.choose"), move || act(b))
                .accessibility_label(move || Some(SharedString::from(name())))
                .disabled(b.asking.busy),
        );
        match brand {
            Some(logo) => ui::row().pl_5().child(logo).child(choose.flex_1().min_w(px(0.0))),
            None => choose,
        }
    };
    let ways = [
        ways.here.then(|| {
            way(
                || t!("recover.this_device"),
                || t!("recover.this_device_help"),
                Back::here,
            )
        }),
        Some(way(
            || t!("recover.a_stick_or_folder"),
            || {
                if os().is_desktop() {
                    t!("recover.a_stick_or_folder_help")
                } else {
                    t!("recover.a_stick_or_folder_help_phone")
                }
            },
            Back::folder,
        )),
        Some(way(
            || t!("recover.one_file"),
            || t!("recover.one_file_help"),
            Back::file,
        )),
        ways.google.then(|| {
            way(
                || Company::Google.drive().into(),
                drive_help,
                |b| b.drive(Company::Google),
            )
        }),
        ways.microsoft.then(|| {
            way(
                || Company::Microsoft.drive().into(),
                drive_help,
                |b| b.drive(Company::Microsoft),
            )
        }),
        ways.cloud.then(|| {
            way(
                || t!("common.cloud"),
                || t!("recover.the_cloud_help"),
                |b| b.at.set(At::Cloud),
            )
        }),
    ];
    view()
        .gap_4()
        .child(ui::muted(|| t!("recover.where_is_the_backup")))
        .child(stack(ways.into_iter().flatten().map(IntoElement::into_element)))
        .child(ui::row().child(leaving(b, previous)))
}

fn choose(b: Back, found: Vec<FoundBackupDto>, previous: impl Fn() + Copy + 'static) -> View {
    /// As many as anyone reads through.
    const MOST: usize = 40;
    let rows = found.into_iter().take(MOST).map(move |of| {
        let made = clock::moment(&of.created_at);
        let (named, about, kb) = (made.clone(), of.sales, of.size_kb);
        setting(
            made,
            move || match about {
                Some(n) => format!("{} · {}", sales(n), file_size(kb)),
                None => file_size(kb),
            },
            ui::button(
                Kind::Secondary,
                || t!("setup.choose"),
                move || {
                    b.key.set(String::new());
                    b.look(of.clone(), false);
                },
            )
            .accessibility_label(move || {
                Some(SharedString::from(t!("setup.choose_the_backup_of", when = named)))
            })
            .disabled(b.asking.busy),
        )
        .into_element()
    });
    view()
        .gap_4()
        .child(ui::muted(|| t!("setup.choose_the_backup_to_restore")))
        .child(stack(rows))
        .child(when(b.asking.busy, || {
            ui::muted(|| t!("recover.checking_the_backup"))
        }))
        .child(ui::row().child(leaving(b, previous)))
}

fn with_key(b: Back, of: FoundBackupDto, previous: impl Fn() + Copy + 'static) -> View {
    let made = clock::moment(&of.created_at);
    let typed = typed(b.key);
    ui::card()
        .p_6()
        .gap_4()
        .child(ui::marked(
            icons::KEY_ROUND,
            Tint::Amber,
            ui::heading(move || t!("recover.backup_of", when = made)).flex_1(),
        ))
        .child(ui::body(|| {
            t!("recover.type_the_key", key = t!("common.recovery_key"))
        }))
        .children(number(of.key.as_ref()))
        .child(key_field(b.key, ui::none))
        .child(when(b.asking.busy, || {
            ui::muted(|| t!("recover.checking_the_backup"))
        }))
        .child(
            ui::row()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .child(leaving(b, previous))
                .child(
                    ui::button(
                        Kind::Primary,
                        || t!("common.next"),
                        move || b.look(of.clone(), true),
                    )
                    .disabled(move || b.asking.busy.get() || !typed.get().whole),
                ),
        )
}

/// Whose till it is.
pub(super) fn facts(of: &TillInBackupDto) -> View {
    let (made, till) = (
        clock::moment(&of.backup.created_at),
        format!("{} ({})", of.register, of.code),
    );
    let (shop, n) = (of.business.clone(), of.sales);
    let last = match (&of.last_receipt, &of.last_sale_at) {
        (Some(number), Some(at)) => format!("{number} · {}", clock::moment(at)),
        _ => "–".to_owned(),
    };
    view()
        .gap_2()
        .child(ui::fact(|| t!("common.business"), shop))
        .child(ui::fact(|| t!("recover.till"), till))
        .child(ui::fact(|| t!("recover.backup_made"), made))
        .child(ui::fact(|| t!("recover.sales_in_it"), n.to_string()))
        .child(ui::fact(|| t!("recover.last_sale"), last))
}

fn sure(b: Back, of: TillInBackupDto, previous: impl Fn() + Copy + 'static) -> View {
    let (part, whole, alone) = (of.part, of.clone(), of.clone());
    // One of several takes its place again with a code.
    let joined = part == ShopPart::Joined;
    let code = signal(String::new());
    let ready = element_ref();
    if !joined {
        ui::focus_as_it_appears(ready);
    }
    let go: Rc<dyn Fn()> = Rc::new(move || {
        let typed = code.with_untracked(|c| c.trim().to_owned());
        if !joined || !typed.is_empty() {
            b.bring(whole.clone(), joined.then_some(typed));
        }
    });
    let entered = go.clone();
    ui::card()
        .p_6()
        .gap_4()
        .child(ui::marked(
            icons::STORE,
            Tint::Blue,
            ui::heading(|| t!("recover.is_this_the_till")).flex_1(),
        ))
        .child(facts(&of))
        .child(ui::banner(Tone::Warning, || t!("recover.use_only_one_of_them")))
        .children((part == ShopPart::Main).then(|| {
            ui::banner(Tone::Neutral, || {
                if os().is_desktop() {
                    t!("tills.it_was_the_main_till")
                } else {
                    t!("tills.only_a_computer_is_the_main_till")
                }
            })
        }))
        .children(joined.then(|| {
            view()
                .gap_3()
                .child(ui::body(|| t!("tills.it_was_one_of_several")))
                .child(join::code_field(code, move || entered()))
                .child(ui::caption(|| t!("tills.alone_help")))
        }))
        .child(when(b.asking.busy, || {
            ui::muted(|| t!("setup.bringing_the_till_back"))
        }))
        .child(
            ui::row()
                .flex_wrap()
                .justify_end()
                .gap_2()
                .child(leaving(b, previous))
                .children(joined.then(|| {
                    ui::button(
                        Kind::Secondary,
                        || t!("tills.bring_it_back_alone"),
                        move || b.bring(alone.clone(), None),
                    )
                    .disabled(b.asking.busy)
                }))
                .child(
                    ui::button(Kind::Primary, || t!("recover.bring_it_back"), move || go())
                        .element_ref(&ready)
                        .disabled(move || {
                            b.asking.busy.get() || joined && code.with(|c| c.trim().is_empty())
                        }),
                ),
        )
}
