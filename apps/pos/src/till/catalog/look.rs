//! Choosing how a product looks: a photo, or an icon and a colour.

use super::draft::Draft;
use crate::till::errors::describe;
use crate::till::photos::{self, Sitting};
use crate::till::state::{Till, till};
use crate::ui::{self, Kind, Slot, Tone, Width, icons};
use nsh_base::{radio, radio_group, theme};
use nsh_core::prelude::*;
use pos_domain::catalog::{Chosen, Glyph, Look, Tint, Tongue};
use pos_runtime::api::{config, sale};
use pos_runtime::dto::{CategoryDto, ProductRowDto};

/// The language the names of the icons are in.
fn tongue() -> Tongue {
    match crate::text::current() {
        "si" => Tongue::Sinhala,
        "ta" => Tongue::Tamil,
        _ => Tongue::English,
    }
}

fn tint_name(tint: Tint) -> String {
    match tint {
        Tint::Slate => t!("catalog.grey"),
        Tint::Blue => t!("catalog.blue"),
        Tint::Teal => t!("catalog.teal"),
        Tint::Green => t!("catalog.green"),
        Tint::Amber => t!("catalog.yellow"),
        Tint::Clay => t!("catalog.brown"),
        Tint::Rose => t!("catalog.pink"),
        Tint::Violet => t!("catalog.violet"),
    }
}

/// What was chosen on `id` and its parents, nearest first: what a product in it falls back on.
pub fn inherited(all: &[CategoryDto], id: Option<pos_domain::CategoryId>) -> Vec<(&str, Chosen)> {
    let mut out = Vec::new();
    let mut next = id;
    while let Some(c) = next.and_then(|id| all.iter().find(|c| c.category_id == id)) {
        out.push((
            c.name.as_str(),
            Chosen {
                icon: c.icon,
                colour: c.colour,
            },
        ));
        next = c.parent_id.filter(|_| out.len() < 3);
    }
    out
}

/// Icons to pick from and the eight colours. `look` is what the choice comes to.
pub fn picker(chosen: Signal<Chosen>, look: Memo<Look>) -> View {
    let typed = signal(String::new());
    let found = computed(move || {
        let typed = typed.get();
        Glyph::ALL
            .iter()
            .copied()
            .filter(|g| g.answers(&typed))
            .collect::<Vec<_>>()
    });
    view()
        .gap_4()
        .child(
            ui::row()
                .gap_3()
                .child(colours(chosen, look).flex_1())
                .child(when(
                    move || chosen.with(|c| *c != Chosen::default()),
                    move || {
                        ui::icon_button(
                            Kind::Ghost,
                            icons::WAND_SPARKLES,
                            || t!("catalog.automatic"),
                            move || chosen.set(Chosen::default()),
                        )
                    },
                )),
        )
        .child(ui::search(|| t!("catalog.find_an_icon"), typed))
        .child(
            when(
                move || found.with(Vec::is_empty),
                || {
                    view()
                        .py_4()
                        .child(ui::muted(|| t!("catalog.no_icon_matches")).text_center())
                },
            )
            .otherwise(move || {
                radio_group()
                    .accessibility_label(|| Some(SharedString::from(t!("catalog.icon"))))
                    .grid()
                    .grid_template_columns("repeat(auto-fill, minmax(76px, 1fr))")
                    .gap_1()
                    .child(each(
                        move || found.get(),
                        |g| *g,
                        move |glyph, _| option(chosen, look, untracked(|| glyph.get())),
                    ))
            }),
        )
}

fn option(chosen: Signal<Chosen>, look: Memo<Look>, glyph: Glyph) -> impl IntoElement {
    let on = computed(move || look.with(|l| l.icon == glyph));
    radio()
        .checked(on)
        .on_change(move |_: &bool| chosen.update(|c| c.icon = Some(glyph)))
        .accessibility_label(move || Some(SharedString::from(glyph.name(tongue()))))
        .items_center()
        .gap_1()
        .px_1()
        .py_2()
        .min_h(px(64.0))
        .rounded(px(8.0))
        .bg(move || if on.get() { ui::selected() } else { theme().popover })
        .hover(move |s| s.bg(move || if on.get() { ui::selected() } else { theme().accent }))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(
            ui::icon(ui::glyph(glyph), move || {
                ui::tint_ink(if on.get() {
                    look.with(|l| l.colour)
                } else {
                    glyph.tint()
                })
            })
            .size(px(24.0)),
        )
        .child(
            ui::caption(move || glyph.name(tongue()))
                .number_of_lines(1)
                .text_center(),
        )
}

fn colours(chosen: Signal<Chosen>, look: Memo<Look>) -> View {
    let side = if ui::touch() { 44.0 } else { 32.0 };
    view().child(
        radio_group()
            .accessibility_label(|| Some(SharedString::from(t!("catalog.colour"))))
            .flex_row()
            .flex_wrap()
            .gap_1()
            .children(Tint::ALL.map(move |tint| {
                let on = computed(move || look.with(|l| l.colour == tint));
                radio()
                    .checked(on)
                    .on_change(move |_: &bool| chosen.update(|c| c.colour = Some(tint)))
                    .accessibility_label(move || Some(SharedString::from(tint_name(tint))))
                    .size(px(side))
                    .items_center()
                    .justify_center()
                    .rounded(px(side / 2.0))
                    .border_2()
                    .border_color(move || {
                        if on.get() {
                            ui::tint_ink(tint)
                        } else {
                            ui::tint_soft(tint)
                        }
                    })
                    .bg(move || ui::tint_soft(tint))
                    .focus_visible(|s| {
                        s.outline(px(2.0))
                            .outline_offset(px(1.0))
                            .outline_color(move || theme().ring)
                    })
                    .child(when(on, move || {
                        ui::icon(icons::CHECK, move || ui::tint_ink(tint))
                    }))
            })),
    )
}

/// The picture with what can be done about it: the top of the product editor and of the dialog.
/// A photo can be dropped on it.
pub fn portrait(of: Sitting, look: Memo<Look>) -> View {
    let over = signal(false);
    ui::portrait(look, move || of.photo(), Slot::Huge)
        .border_2()
        .border_color(move || {
            if over.get() {
                theme().ring
            } else {
                ui::tint_soft(look.with(|l| l.colour))
            }
        })
        .on_file_drag_enter(move || over.set(true))
        .on_file_drag_leave(move || over.set(false))
        .on_file_drop(move |e: &nsh_core::element::FileDropEvent| {
            over.set(false);
            of.drop(e);
        })
}

/// The icon and colour of a product that is being edited.
pub fn choose(
    of: Sitting,
    name: impl Fn() -> String + Clone + 'static,
    look_with: impl Fn(Chosen) -> Look + 'static,
    now: Chosen,
    done: impl Fn(Option<Chosen>) + Copy + 'static,
) -> impl IntoElement {
    let chosen = signal(now);
    let look = computed(move || look_with(chosen.get()));
    dialog(
        of,
        name,
        chosen,
        look,
        || false,
        ui::button(
            Kind::Primary,
            || t!("checkout.done"),
            move || done(Some(chosen.get_untracked())),
        ),
        move || done(None),
    )
}

fn dialog(
    of: Sitting,
    name: impl Fn() -> String + Clone + 'static,
    chosen: Signal<Chosen>,
    look: Memo<Look>,
    loading: impl Fn() -> bool + 'static,
    action: impl IntoElement,
    close: impl Fn() + Copy + 'static,
) -> impl IntoElement {
    ui::modal(
        name,
        Width::Medium,
        close,
        view()
            .gap_4()
            .child(
                ui::row().gap_4().child(portrait(of, look)).child(
                    view()
                        .flex_1()
                        .gap_2()
                        .child(photos::buttons(of))
                        .child(ui::caption(|| {
                            if os().is_desktop() {
                                t!("catalog.a_photo_goes_over_the_icon_drop")
                            } else {
                                t!("catalog.a_photo_goes_over_the_icon")
                            }
                        })),
                ),
            )
            .child(
                when(loading, ui::loading)
                    .otherwise(move || ui::scroller().h(px(300.0)).child(picker(chosen, look))),
            )
            .child(ui::dialog_actions(close, action)),
    )
}

/// The same from the products' list, without opening the product: a photo is kept at once, an
/// icon and a colour with Save.
pub fn quick(row: ProductRowDto, done: impl Fn() + Copy + 'static) -> impl IntoElement {
    let store: Till = till();
    let id = row.product_id;
    let of = Sitting::new(store, Some(id));
    let exponent = untracked(|| store.workspace().currency_exponent);
    let draft = signal(None::<Draft>);
    let categories = signal(Vec::<CategoryDto>::new());
    let chosen = signal(Chosen::default());
    let problem = signal(None::<String>);
    let busy = signal(false);
    spawn(async move {
        let read = store
            .ask(move |s| async move {
                Ok((
                    sale::product_get(&s, id).await?,
                    config::categories_list(&s).await?,
                ))
            })
            .await;
        match read {
            Ok((product, all)) => batch(|| {
                let d = Draft::of(&product, exponent);
                chosen.set(d.chosen);
                categories.set(all);
                draft.set(Some(d));
            }),
            Err(e) => problem.set(Some(describe(&e))),
        }
    });
    let was = row.look;
    let look = computed(move || {
        draft.with(|d| {
            d.as_ref().map_or(was, |d| {
                categories.with(|all| Look::of(&d.name, d.kind, chosen.get(), &inherited(all, d.category)))
            })
        })
    });
    let save = move || {
        let Some(mut d) = draft.get_untracked() else {
            return;
        };
        let now = chosen.get_untracked();
        if d.chosen == now {
            return done();
        }
        d.chosen = now;
        let (Some((id, version)), Ok(input)) = (d.stored, d.input(exponent)) else {
            return;
        };
        busy.set(true);
        spawn(async move {
            let saved = store
                .ask(move |s| async move { sale::product_update(&s, id, version, input).await })
                .await;
            busy.set(false);
            match saved {
                Ok(_) => done(),
                Err(e) => problem.set(Some(describe(&e))),
            }
        });
    };
    let name = row.name;
    view()
        .child(dynamic(move || {
            problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
        }))
        .child(dialog(
            of,
            move || name.clone(),
            chosen,
            look,
            move || draft.with(Option::is_none) && problem.with(Option::is_none),
            ui::button(Kind::Primary, || t!("common.save"), save)
                .disabled(move || busy.get() || draft.with(Option::is_none)),
            done,
        ))
}
