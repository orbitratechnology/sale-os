//! Photos for many products at once: a file named after a barcode, an SKU or a product finds its
//! product; the others are placed by hand.

use crate::till::photos::{self, Given};
use crate::till::state::{Till, till};
use crate::ui::{self, Holds, Kind, Slot, Width, icons};
use nsh_base::theme;
use nsh_core::element::{FileDropEvent, ImageSrc};
use nsh_core::prelude::*;
use pos_domain::ProductId;
use pos_domain::catalog::Look;
use pos_runtime::api;
use std::rc::Rc;

/// The product a photo goes to.
#[derive(Debug, Clone, PartialEq)]
struct Whose {
    id: ProductId,
    name: String,
    look: Look,
}

/// One photo, ready to be kept.
#[derive(Clone)]
struct Shot {
    at: usize,
    file: String,
    jpeg: Rc<Vec<u8>>,
    picture: ImageSrc,
    whose: Option<Whose>,
}

/// The same photo, of the same product.
impl PartialEq for Shot {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at && self.whose == other.whose
    }
}

#[derive(Clone, Copy)]
struct Many {
    till: Till,
    shots: Signal<Vec<Shot>>,
    /// How many of all were read, or kept.
    busy: Signal<Option<(usize, usize)>>,
}

impl Many {
    fn choose(self) {
        spawn(async move {
            let files = photos::choose(true).await;
            self.read(files).await;
        });
    }

    fn drop(self, event: &FileDropEvent) {
        let event = event.clone();
        spawn(async move {
            let files = photos::dropped(&event).await;
            if files.is_empty() {
                self.till
                    .notices
                    .problem(t!("catalog.that_file_is_not_a_picture"));
            }
            self.read(files).await;
        });
    }

    async fn read(self, files: Vec<Given>) {
        if files.is_empty() {
            return;
        }
        let total = files.len();
        self.busy.set(Some((0, total)));
        let names: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
        let found = match self
            .till
            .ask(move |s| async move { api::product_photos_match(&s, names).await })
            .await
        {
            Ok(found) => found,
            Err(e) => {
                self.till.report(&e);
                vec![None; total]
            }
        };
        let mut ready = self.shots.get_untracked();
        let mut spoilt = 0;
        for (i, ((file, bytes), whose)) in files.into_iter().zip(found).enumerate() {
            match photos::prepared(bytes).await {
                Ok(jpeg) => ready.push(Shot {
                    at: ready.len(),
                    file,
                    picture: photos::shown(&jpeg),
                    jpeg: Rc::new(jpeg),
                    whose: whose.map(|w| Whose {
                        id: w.product_id,
                        name: w.name,
                        look: w.look,
                    }),
                }),
                Err(_) => spoilt += 1,
            }
            self.busy.set(Some((i + 1, total)));
        }
        // What still needs a hand comes first.
        ready.sort_by_key(|s| (s.whose.is_some(), s.at));
        batch(|| {
            self.shots.set(ready);
            self.busy.set(None);
        });
        if spoilt > 0 {
            self.till
                .notices
                .problem(t!("catalog.n_photos_could_not_be_added", n = spoilt));
        }
    }

    fn placed(self) -> usize {
        self.shots
            .with(|all| all.iter().filter(|s| s.whose.is_some()).count())
    }

    fn place(self, at: usize, whose: Option<Whose>) {
        self.shots.update(|all| {
            if let Some(shot) = all.iter_mut().find(|s| s.at == at) {
                shot.whose = whose;
            }
        });
    }

    fn keep(self, done: impl Fn() + Copy + 'static) {
        let all: Vec<(ProductId, Vec<u8>)> = self
            .shots
            .get_untracked()
            .iter()
            .filter_map(|s| Some((s.whose.as_ref()?.id, s.jpeg.to_vec())))
            .collect();
        let total = all.len();
        self.busy.set(Some((0, total)));
        spawn(async move {
            let mut kept = 0;
            for (i, (id, jpeg)) in all.into_iter().enumerate() {
                let set = self
                    .till
                    .ask(move |s| async move { api::product_photo_set(&s, id, jpeg).await })
                    .await;
                match set {
                    Ok(()) => kept += 1,
                    Err(e) => tracing::warn!(error = %e, "a photo was not kept"),
                }
                self.busy.set(Some((i + 1, total)));
            }
            if kept > 0 {
                self.till.notices.done(t!("catalog.n_photos_added", n = kept));
            }
            if kept < total {
                self.till
                    .notices
                    .problem(t!("catalog.n_photos_could_not_be_added", n = total - kept));
            }
            done();
        });
    }
}

pub fn many(done: impl Fn() + Copy + 'static) -> impl IntoElement {
    let m = Many {
        till: till(),
        shots: signal(Vec::new()),
        busy: signal(None),
    };
    let none = move || m.shots.with(Vec::is_empty);
    ui::modal(
        || t!("catalog.add_many_photos_at_once"),
        Width::Medium,
        done,
        view()
            .gap_4()
            .child(when(none, move || start(m)).otherwise(move || {
                view()
                    .gap_3()
                    .child(ui::muted(move || {
                        t!(
                            "catalog.n_of_total_found_their_product",
                            n = m.placed(),
                            total = m.shots.with(Vec::len)
                        )
                    }))
                    .child(ui::scroller().h(px(360.0)).child(each(
                        move || m.shots.get(),
                        |s| s.at,
                        move |shot, _| line(m, shot),
                    )))
            }))
            .child(when(
                move || m.busy.with(Option::is_some),
                move || {
                    ui::progress(
                        || t!("catalog.reading_the_photos"),
                        move || {
                            m.busy
                                .get()
                                .map_or(0, |(at, of)| u32::try_from(at * 100 / of.max(1)).unwrap_or(100))
                        },
                    )
                },
            ))
            .child(ui::dialog_actions(
                done,
                when(none, move || {
                    ui::icon_button(
                        Kind::Primary,
                        icons::IMAGES,
                        || t!("catalog.choose_photos"),
                        move || m.choose(),
                    )
                    .disabled(move || m.busy.with(Option::is_some))
                })
                .otherwise(move || {
                    ui::button(
                        Kind::Primary,
                        move || t!("catalog.add_n_photos", n = m.placed()),
                        move || m.keep(done),
                    )
                    .disabled(move || m.busy.with(Option::is_some) || m.placed() == 0)
                }),
            )),
    )
}

/// What this does, and where files can be dropped.
fn start(m: Many) -> impl IntoElement {
    let over = signal(false);
    view()
        .items_center()
        .justify_center()
        .gap_3()
        .p_6()
        .min_h(px(200.0))
        .rounded(px(12.0))
        .border_2()
        .border_dashed()
        .border_color(move || if over.get() { theme().ring } else { theme().input })
        .bg(move || {
            if over.get() {
                ui::selected()
            } else {
                theme().popover
            }
        })
        .on_file_drag_enter(move || over.set(true))
        .on_file_drag_leave(move || over.set(false))
        .on_file_drop(move |e: &FileDropEvent| {
            over.set(false);
            m.drop(e);
        })
        .child(ui::mark(
            icons::IMAGES,
            pos_domain::catalog::Tint::Blue,
            Slot::Large,
        ))
        .child(
            ui::body(|| t!("catalog.name_each_file_after_its_product"))
                .text_center()
                .max_w(px(420.0)),
        )
        .children(
            os().is_desktop()
                .then(|| ui::caption(|| t!("catalog.or_drop_them_here"))),
        )
}

fn line(m: Many, shot: ReadSignal<Shot>) -> impl IntoElement {
    let whose = computed(move || shot.with(|s| s.whose.clone()));
    let shot = untracked(|| shot.get());
    let at = shot.at;
    let look = computed(move || whose.with(|w| w.as_ref().map_or_else(|| Look::from_name(""), |w| w.look)));
    let picture = shot.picture.clone();
    let file = shot.file.clone();
    ui::row()
        .items_start()
        .gap_3()
        .py_2()
        .border_b_1()
        .border_color(move || theme().border)
        .child(ui::portrait(look, move || Some(picture.clone()), Slot::Large))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap_1()
                .child(
                    when(
                        move || whose.with(Option::is_some),
                        move || {
                            ui::row()
                                .gap_2()
                                .child(ui::icon(icons::CIRCLE_CHECK, || ui::Tone::Good.ink()))
                                .child(
                                    ui::strong(move || {
                                        whose.with(|w| w.as_ref().map(|w| w.name.clone()).unwrap_or_default())
                                    })
                                    .flex_1()
                                    .number_of_lines(1),
                                )
                                .child(ui::tool_button(
                                    icons::PENCIL,
                                    || t!("catalog.choose_another_product"),
                                    move || m.place(at, None),
                                ))
                        },
                    )
                    .otherwise(move || finder(m.till, move |w| m.place(at, Some(w)))),
                )
                .child(ui::caption(file).number_of_lines(1)),
        )
}

/// Finds one product by a few letters.
fn finder(store: Till, found: impl Fn(Whose) + Copy + 'static) -> impl IntoElement {
    const MOST: u32 = 20;
    let typed = signal(String::new());
    let hits = signal(Vec::<Whose>::new());
    let settled = crate::till::records::settled(typed);
    let turn = stored(0_u32);
    effect(move || {
        let text = settled.get().trim().to_owned();
        let mine = turn.with(|t| {
            *t += 1;
            *t
        });
        if text.is_empty() {
            hits.set(Vec::new());
            return;
        }
        spawn(async move {
            let found = store
                .ask(move |s| async move { api::sale::catalog_search(&s, text, MOST).await })
                .await
                .unwrap_or_default();
            if turn.with(|t| *t) != mine {
                return;
            }
            // One line for a product, whatever its variants.
            let mut out: Vec<Whose> = Vec::new();
            for h in found {
                if out.len() < 4 && !out.iter().any(|w| w.id == h.product_id) {
                    out.push(Whose {
                        id: h.product_id,
                        name: h.name,
                        look: h.look,
                    });
                }
            }
            hits.set(out);
        });
    });
    view()
        .gap_1()
        .child(
            ui::text_input(|| t!("catalog.which_product_is_it"), Holds::Search, typed)
                .placeholder(|| t!("catalog.which_product_is_it")),
        )
        .child(each(
            move || hits.get(),
            |w| w.id,
            move |hit, _| {
                let look = computed(move || hit.with(|h| h.look));
                nsh_base::button()
                    .on_press(move || found(untracked(|| hit.get())))
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .min_h(ui::row_height())
                    .rounded(px(6.0))
                    .hover(|s| s.bg(move || theme().accent))
                    .focus_visible(|s| s.bg(move || theme().accent))
                    .child(ui::picture(move || look.get(), Slot::Small))
                    .child(
                        ui::body(move || hit.with(|h| h.name.clone()))
                            .flex_1()
                            .number_of_lines(1),
                    )
            },
        ))
}
