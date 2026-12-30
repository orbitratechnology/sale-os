//! The categories, up to three levels deep.

use super::look::{inherited, picker};
use super::{choices, tree};
use crate::till::errors::describe;
use crate::till::state::{Screen, Till, till};
use crate::ui::{self, Kind, Slot, Tone, Width, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::ErrorCode;
use pos_domain::catalog::{Chosen, Look, ProductType};
use pos_runtime::api::config;
use pos_runtime::dto::CategoryDto;

const DEEPEST: usize = 3;
const LONGEST: u32 = 80;

#[derive(Clone, Copy)]
struct Shelf {
    till: Till,
    /// The screen: its work goes on when the dialog that started it closes.
    owner: Owner,
    all: Signal<Option<Vec<CategoryDto>>>,
    problem: Signal<Option<String>>,
    /// The category being edited: `Some(None)` is a new one.
    open: Signal<Option<Option<CategoryDto>>>,
}

impl Shelf {
    fn start(self, work: impl Future<Output = ()> + 'static) {
        self.owner.run(|| {
            spawn(work);
        });
    }

    fn read(self) {
        self.start(async move {
            match self
                .till
                .ask(|s| async move { config::categories_list(&s).await })
                .await
            {
                Ok(all) => batch(|| {
                    self.all.set(Some(all));
                    self.problem.set(None);
                }),
                Err(e) => self.problem.set(Some(describe(&e))),
            }
        });
    }
}

pub fn categories() -> impl IntoElement {
    let store = till();
    let shelf = Shelf {
        till: store,
        owner: Owner::current(),
        all: signal(None),
        problem: signal(None),
        open: signal(None),
    };
    shelf.read();
    let rows = computed(move || shelf.all.with(|a| a.as_deref().map(tree).unwrap_or_default()));
    ui::page_under(
        || t!("common.categories"),
        || t!("catalog.back_to_products"),
        move || store.go(Screen::Products),
        ui::icon_button(
            Kind::Primary,
            icons::PLUS,
            || t!("catalog.new_category"),
            move || shelf.open.set(Some(None)),
        ),
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(dynamic(move || {
                shelf
                    .problem
                    .get()
                    .map(|p| view().p_4().child(ui::banner(Tone::Danger, p)).into_element())
            }))
            .child(
                when(
                    move || shelf.all.with(Option::is_none),
                    move || when(move || shelf.problem.with(Option::is_none), ui::loading),
                )
                .otherwise(move || {
                    when(
                        move || rows.with(Vec::is_empty),
                        || {
                            ui::empty(
                                icons::FOLDER_TREE,
                                || t!("catalog.no_categories_yet"),
                                || t!("catalog.categories_sort_your_products"),
                            )
                        },
                    )
                    .otherwise(move || {
                        ui::scroller().flex_1().child(
                            view()
                                .role(AccessibilityRole::List)
                                .label(|| SharedString::from(t!("catalog.category_tree")))
                                .px(ui::edge)
                                .py_3()
                                .w_full()
                                .max_w(px(720.0))
                                .child(each(
                                    move || rows.get(),
                                    |(c, _)| c.category_id,
                                    move |row, _| line(shelf, row),
                                )),
                        )
                    })
                }),
            )
            .child(dynamic(move || {
                shelf
                    .open
                    .get()
                    .map(|which| untracked(|| edit(shelf, which)).into_element())
            })),
    )
}

fn line(shelf: Shelf, row: ReadSignal<(CategoryDto, usize)>) -> impl IntoElement {
    let depth = computed(move || row.with(|r| r.1));
    nsh_base::button()
        .on_press(move || shelf.open.set(Some(Some(row.with_untracked(|r| r.0.clone())))))
        .accessibility_label(move || Some(SharedString::from(row.with(|r| r.0.name.clone()))))
        .flex_row()
        .items_center()
        .gap_3()
        .min_h(ui::row_height())
        .pr_2()
        .pl(move || px(8.0 + 24.0 * f32::from(u8::try_from(depth.get()).unwrap_or(0))))
        .border_b_1()
        .border_color(move || theme().border)
        .hover(|s| s.bg(move || theme().accent))
        .focus_visible(|s| s.bg(move || theme().accent))
        .child(ui::picture(
            move || row.with(|r| look_of(shelf, &r.0)),
            Slot::Small,
        ))
        .child(
            ui::body(move || row.with(|r| r.0.name.clone()))
                .flex_1()
                .number_of_lines(1)
                .style_when(move || depth.get() == 0, |s| s.font_weight(FontWeight::MEDIUM)),
        )
        .child(ui::quiet_icon(icons::PENCIL))
}

/// What a category shows: the same rules as its products.
fn look_of(shelf: Shelf, c: &CategoryDto) -> Look {
    let own = Chosen {
        icon: c.icon,
        colour: c.colour,
    };
    shelf.all.with(|all| {
        let all = all.as_deref().unwrap_or_default();
        Look::of(&c.name, ProductType::Stock, own, &inherited(all, c.parent_id))
    })
}

fn edit(shelf: Shelf, which: Option<CategoryDto>) -> impl IntoElement {
    let store = shelf.till;
    let name = signal(which.as_ref().map(|c| c.name.clone()).unwrap_or_default());
    let parent = signal(
        which
            .as_ref()
            .and_then(|c| c.parent_id)
            .map(|p| p.to_string())
            .unwrap_or_default(),
    );
    let chosen = signal(which.as_ref().map_or_else(Chosen::default, |c| Chosen {
        icon: c.icon,
        colour: c.colour,
    }));
    let look = computed(move || {
        shelf.all.with(|all| {
            let all = all.as_deref().unwrap_or_default();
            let above = inherited(all, parent.with(|p| p.parse().ok()));
            name.with(|n| Look::of(n, ProductType::Stock, chosen.get(), &above))
        })
    });
    let problem = signal(None::<String>);
    let busy = signal(false);
    let was = which.is_some();
    let which = stored(which);
    let close = move || shelf.open.set(None);
    let done = move |outcome: Result<(), pos_runtime::ApiError>| {
        busy.set(false);
        match outcome {
            Ok(()) => {
                close();
                shelf.read();
            }
            Err(e) => {
                problem.set(Some(explain(&e)));
                if e.code == ErrorCode::ConflictVersion {
                    shelf.read();
                }
            }
        }
    };
    let save = move || {
        if busy.get_untracked() {
            return;
        }
        let named = name.get_untracked().trim().to_owned();
        if named.is_empty() {
            problem.set(Some(t!("common.enter_a_name")));
            return;
        }
        let parent = parent.with_untracked(|p| p.parse().ok());
        let Chosen { icon, colour } = chosen.get_untracked();
        let (id, version) =
            which.with(|c| (c.as_ref().map(|c| c.category_id), c.as_ref().map(|c| c.version)));
        busy.set(true);
        problem.set(None);
        spawn(async move {
            let saved = store
                .ask(move |s| async move {
                    config::category_save(&s, id, named, parent, icon, colour, version).await
                })
                .await;
            done(saved.map(|_| ()));
        });
    };
    let archive = move || {
        let Some((id, version)) = which.with(|c| c.as_ref().map(|c| (c.category_id, c.version))) else {
            return;
        };
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        problem.set(None);
        spawn(async move {
            done(
                store
                    .ask(move |s| async move { config::category_archive(&s, id, version).await })
                    .await,
            );
        });
    };
    // Where it can go: not into itself or what it holds, nor deeper than a tree may be.
    let places = move || {
        let me = which.with(|c| c.as_ref().map(|c| c.category_id));
        let all = shelf.all.with(|a| a.clone().unwrap_or_default());
        let mut out = vec![(String::new(), t!("catalog.top_level"))];
        let mut skip = None;
        let mut fits = Vec::new();
        for (c, depth) in tree(&all) {
            if skip.is_some_and(|s| depth > s) {
                continue;
            }
            skip = (Some(c.category_id) == me).then_some(depth);
            if skip.is_none() && depth + 1 < DEEPEST {
                fits.push(c.category_id.to_string());
            }
        }
        out.extend(choices(&all).into_iter().filter(|(id, _)| fits.contains(id)));
        out
    };
    ui::modal(
        move || {
            if was {
                t!("catalog.edit_category")
            } else {
                t!("catalog.new_category")
            }
        },
        Width::Medium,
        close,
        view()
            .gap_4()
            .child(
                ui::row()
                    .items_start()
                    .gap_4()
                    .child(ui::picture(move || look.get(), Slot::Large))
                    .child(
                        ui::field(
                            || t!("common.name"),
                            ui::none,
                            move || problem.get(),
                            ui::text_input(|| t!("common.name"), name)
                                .auto_focus(true)
                                .max_length(LONGEST)
                                .on_submit(ui::entered(move |_| save())),
                        )
                        .flex_1(),
                    ),
            )
            .child(ui::field(
                || t!("catalog.inside"),
                ui::none,
                ui::none,
                ui::choice(
                    || t!("catalog.inside"),
                    places,
                    move || parent.get(),
                    move |v| parent.set(v),
                ),
            ))
            .child(ui::field(
                || t!("catalog.icon_and_colour"),
                || Some(t!("catalog.products_in_it_show_this_too")),
                ui::none,
                ui::scroller().h(px(260.0)).child(picker(chosen, look)),
            ))
            .child(
                ui::row()
                    .gap_2()
                    .children(was.then(|| {
                        ui::button(Kind::Ghost, || t!("common.archive"), archive).disabled(move || busy.get())
                    }))
                    .child(ui::spacer())
                    .child(ui::button(Kind::Ghost, || t!("common.cancel"), close))
                    .child(
                        ui::button(Kind::Primary, || t!("common.save"), save).disabled(move || busy.get()),
                    ),
            ),
    )
}

fn explain(e: &pos_runtime::ApiError) -> String {
    let field = e.details.as_ref().and_then(|d| d.field.as_deref());
    match (e.code, field) {
        (_, Some("parent")) => t!("catalog.that_would_put_categories_more_than"),
        (_, Some("name")) => t!("common.enter_a_name"),
        (ErrorCode::ConflictVersion, _) => t!("catalog.it_was_changed_meanwhile_the_current"),
        (ErrorCode::ValidationFailed, _) => t!("catalog.move_or_archive_its_subcategories_first"),
        _ => describe(e),
    }
}
