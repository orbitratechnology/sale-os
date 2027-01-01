//! One product: its details, its variants with their prices and codes. A scan while it is open
//! adds the barcode to the chosen variant.

use super::choices;
use super::draft::{Axis, Draft, Place, Problem, Variant};
use super::look;
use crate::till::camera;
use crate::till::checkout::cart::{Cart, cart, new_scan};
use crate::till::errors::describe;
use crate::till::photos::{self, Sitting};
use crate::till::state::{Return, Screen, Till, till};
use crate::ui::{self, Holds, Kind, Tone, Width, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::catalog::{BarcodeQualifier, Chosen, Look, ProductType, Unit};
use pos_domain::{ApprovalId, ErrorCode, ProductId};
use pos_runtime::api::{config, sale};
use pos_runtime::dto::{CategoryDto, ProductDto, ScanSourceDto, TaxCategoryDto};
use pos_runtime::{ApiError, AppServices};
use std::rc::Rc;
use std::sync::Arc;

const UNITS: [Unit; 9] = [
    Unit::Ea,
    Unit::Kg,
    Unit::G,
    Unit::L,
    Unit::Ml,
    Unit::M,
    Unit::Cm,
    Unit::Box,
    Unit::Pack,
];

fn unit_name(unit: Unit) -> String {
    match unit {
        Unit::Ea => t!("common.each_ea"),
        Unit::Kg => t!("common.kilogram_kg"),
        Unit::G => t!("common.gram_g"),
        Unit::L => t!("common.litre_l"),
        Unit::Ml => t!("common.millilitre_ml"),
        Unit::M => t!("common.metre_m"),
        Unit::Cm => t!("common.centimetre_cm"),
        Unit::Box => t!("common.box"),
        Unit::Pack => t!("common.pack"),
    }
}

const KINDS: [(ProductType, &str); 3] = [
    (ProductType::Stock, "stock"),
    (ProductType::NonStock, "non_stock"),
    (ProductType::Service, "service"),
];

fn kind_name(kind: ProductType) -> String {
    match kind {
        ProductType::Stock => t!("catalog.stock_item_counted"),
        ProductType::NonStock => t!("catalog.non_stock_item"),
        ProductType::Service => t!("catalog.service"),
    }
}

/// How the editor was opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Opening {
    pub product: Option<ProductId>,
    pub barcode: Option<String>,
    pub approval: Option<ApprovalId>,
    pub back: Return,
}

struct Loaded {
    taxes: Vec<TaxCategoryDto>,
    categories: Vec<CategoryDto>,
    product: Option<ProductDto>,
    unit: Unit,
    track: bool,
}

async fn load(s: Arc<AppServices>, product: Option<ProductId>) -> Result<Loaded, ApiError> {
    let taxes = sale::tax_list(&s).await?;
    let categories = config::categories_list(&s).await?;
    let (mut unit, mut track) = (Unit::Ea, true);
    let product = match product {
        Some(id) => Some(sale::product_get(&s, id).await?),
        None => {
            let start = sale::catalog_new_product_defaults(&s).await?;
            unit = UNITS
                .into_iter()
                .find(|u| u.code() == start.unit)
                .unwrap_or(Unit::Ea);
            track = start.track_stock;
            None
        }
    };
    Ok(Loaded {
        taxes,
        categories,
        product,
        unit,
        track,
    })
}

#[derive(Clone, Copy)]
struct Editor {
    till: Till,
    cart: Cart,
    /// The editor itself: its work goes on when the dialog that started it closes.
    owner: Owner,
    opening: Stored<Opening>,
    /// `None` while it is read.
    draft: Signal<Option<Draft>>,
    saved: Signal<Option<Draft>>,
    taxes: Signal<Vec<TaxCategoryDto>>,
    categories: Signal<Vec<CategoryDto>>,
    /// The variant that scans go to.
    chosen: Signal<usize>,
    problem: Signal<Option<Problem>>,
    failure: Signal<Option<String>>,
    busy: Signal<bool>,
    photo: Sitting,
    /// The icon and colour are being picked.
    dressing: Signal<bool>,
    /// It was opened to be read only.
    fixed: bool,
    exponent: u8,
}

impl Editor {
    fn read<R: Default>(self, f: impl FnOnce(&Draft) -> R) -> R {
        self.draft.with(|d| d.as_ref().map(f).unwrap_or_default())
    }

    fn edit(self, change: impl FnOnce(&mut Draft)) {
        self.draft.update(|d| {
            if let Some(d) = d {
                change(d);
            }
        });
    }

    fn says(self, at: Place) -> Option<String> {
        self.problem
            .with(|p| p.as_ref().filter(|p| p.at == at).map(|p| p.says.clone()))
    }

    /// Said beside a price that is under what the variant costs. It may be meant: nothing stops it.
    fn below_cost(self, i: usize, price: fn(&Variant) -> &String) -> Option<String> {
        self.draft.with(|d| {
            let v = d.as_ref()?.variants.get(i)?;
            let price = self.till.typed_money(price(v))?;
            let cost = self.till.typed_money(&v.cost)?;
            (price < cost).then(|| t!("checkout.below_cost"))
        })
    }

    fn changed(self) -> bool {
        self.draft.with(|d| {
            self.saved
                .with(|s| matches!((d, s), (Some(d), Some(s)) if d.differs(s)))
        })
    }

    fn start(self, work: impl Future<Output = ()> + 'static) {
        self.owner.run(|| {
            spawn(work);
        });
    }

    fn close(self) {
        self.till.go(self.opening.with(|o| o.back).screen());
    }

    fn save(self) {
        if self.fixed || self.busy.get_untracked() {
            return;
        }
        let Some(draft) = self.draft.get_untracked() else {
            return;
        };
        let input = match draft.input(self.exponent) {
            Ok(input) => input,
            Err(at) => {
                self.wrong(draft.complaint(at));
                return;
            }
        };
        batch(|| {
            self.problem.set(None);
            self.failure.set(None);
            self.busy.set(true);
        });
        let stored = draft.stored;
        let (barcode, approval) = self.opening.with(|o| (o.barcode.clone(), o.approval));
        let scanned = barcode.clone();
        self.start(async move {
            let outcome = self
                .till
                .ask(move |s| async move {
                    match (stored, barcode) {
                        (Some((id, version)), _) => sale::product_update(&s, id, version, input).await,
                        (None, Some(code)) => sale::product_create_from_scan(&s, input, code, approval).await,
                        (None, None) => sale::product_create(&s, input).await,
                    }
                })
                .await;
            self.busy.set(false);
            match outcome {
                Ok(product) => self.kept(&product, stored.is_none(), scanned),
                Err(e) => match draft.problem(&e) {
                    Some(problem) => self.wrong(problem),
                    None if e.code == ErrorCode::ConflictVersion => {
                        self.failure
                            .set(Some(t!("catalog.this_product_was_changed_elsewhere")));
                    }
                    None => self.failure.set(Some(describe(&e))),
                },
            }
        });
    }

    fn wrong(self, problem: Problem) {
        announce_for_accessibility(&problem.says);
        if let Place::Price(i)
        | Place::Cost(i)
        | Place::Sku(i)
        | Place::Codes(i)
        | Place::Low(i)
        | Place::PerScan(i) = problem.at
        {
            self.chosen.set(i);
        }
        self.problem.set(Some(problem));
    }

    fn kept(self, product: &ProductDto, created: bool, barcode: Option<String>) {
        let draft = Draft::of(product, self.exponent);
        batch(|| {
            self.draft.set(Some(draft.clone()));
            self.saved.set(Some(draft));
        });
        self.photo.saved(product.product_id);
        self.till
            .notices
            .done(t!("catalog.saved_name", name = product.name.clone()));
        // Made for a barcode the till did not know: it goes into the cart it was scanned for.
        if let (true, Some(code), Return::Till) = (created, barcode, self.opening.with(|o| o.back)) {
            self.till.go(Screen::Till);
            self.cart.submit(code, new_scan(), ScanSourceDto::Manual);
        } else if created {
            self.close();
        }
    }

    fn archive(self) {
        let Some((id, version)) = self.draft.with_untracked(|d| d.as_ref().and_then(|d| d.stored)) else {
            return;
        };
        self.start(async move {
            match self
                .till
                .ask(move |s| async move { sale::product_archive(&s, id, version).await })
                .await
            {
                Ok(p) => {
                    self.saved.set(self.draft.get_untracked());
                    self.till
                        .notices
                        .done(t!("catalog.archived_name", name = p.name.clone()));
                    self.close();
                }
                Err(e) => self.failure.set(Some(describe(&e))),
            }
        });
    }
}

pub fn editor(opening: Opening) -> impl IntoElement {
    let store = till();
    let product = opening.product;
    let e = Editor {
        till: store,
        cart: cart(),
        owner: Owner::current(),
        fixed: untracked(|| !store.manages()) && opening.approval.is_none(),
        exponent: untracked(|| store.workspace().currency_exponent),
        opening: stored(opening),
        draft: signal(None),
        saved: signal(None),
        taxes: signal(Vec::new()),
        categories: signal(Vec::new()),
        chosen: signal(0),
        problem: signal(None),
        failure: signal(None),
        busy: signal(false),
        photo: Sitting::new(store, product),
        dressing: signal(false),
    };
    let archiving = signal(false);
    spawn(async move {
        let (product, barcode) = e.opening.with(|o| (o.product, o.barcode.clone()));
        match store.ask(move |s| load(s, product)).await {
            Ok(l) => {
                let draft = match &l.product {
                    Some(p) => Draft::of(p, e.exponent),
                    None => {
                        let tax = l.taxes.iter().find(|t| t.is_default).or(l.taxes.first());
                        Draft::blank(tax.map(|t| t.tax_category_id), barcode, l.unit, l.track)
                    }
                };
                batch(|| {
                    e.taxes.set(l.taxes);
                    e.categories.set(l.categories);
                    e.saved.set(Some(draft.clone()));
                    e.draft.set(Some(draft));
                });
            }
            Err(why) => e.failure.set(Some(describe(&why))),
        }
    });
    store.guard(move || e.changed());
    if !e.fixed {
        store.take_scans(move |code| {
            let at = e.chosen.get_untracked();
            e.edit(|d| d.add_code(at, &code));
        });
        on_key("mod+s", move |_| e.save());
    }

    let name = move || {
        e.draft.with(|d| match d {
            Some(d) if d.stored.is_none() => t!("catalog.new_product"),
            Some(d) if !d.name.trim().is_empty() => d.name.clone(),
            _ => t!("common.product"),
        })
    };
    ui::page_under(
        name,
        || t!("common.back"),
        move || e.close(),
        ui::row()
            .gap_3()
            .child(when(
                move || e.changed(),
                || ui::caption(|| t!("catalog.not_saved_yet")),
            ))
            .children((!e.fixed).then(|| {
                ui::button(Kind::Primary, || t!("common.save"), move || e.save())
                    .children(ui::hint("mod+s"))
                    .disabled(move || e.busy.get() || e.draft.with(Option::is_none))
            })),
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(dynamic(move || {
                e.failure.get().map(|f| {
                    view()
                        .px(ui::edge)
                        .pb_3()
                        .child(ui::banner(Tone::Danger, f))
                        .into_element()
                })
            }))
            .child(
                when(
                    move || e.draft.with(Option::is_some),
                    move || {
                        ui::scroller().flex_1().child(
                            view()
                                .w_full()
                                .max_w(px(960.0))
                                .px(ui::edge)
                                .pt_4()
                                .pb_8()
                                .gap_4()
                                .child(details(e))
                                .child(variants(e))
                                .child(when(
                                    move || !e.fixed || e.read(|d| !d.axes.is_empty()),
                                    move || options(e),
                                ))
                                .child(when(
                                    move || !e.fixed && e.read(|d| d.stored.is_some()),
                                    move || {
                                        ui::row().child(ui::icon_button(
                                            Kind::Ghost,
                                            icons::TRASH_2,
                                            || t!("catalog.archive_product"),
                                            move || archiving.set(true),
                                        ))
                                    },
                                )),
                        )
                    },
                )
                .otherwise(move || when(move || e.failure.with(Option::is_none), ui::loading)),
            )
            .child(when(e.dressing, move || dress(e)))
            .child(when(archiving, move || {
                ui::modal(
                    move || t!("catalog.archive_name", name = e.read(|d| d.name.clone())),
                    Width::Small,
                    move || archiving.set(false),
                    view()
                        .gap_4()
                        .child(ui::body(|| t!("catalog.it_disappears_from_search_and_the")))
                        .child(ui::dialog_actions(
                            move || archiving.set(false),
                            ui::button(
                                Kind::Danger,
                                || t!("common.archive"),
                                move || {
                                    archiving.set(false);
                                    e.archive();
                                },
                            ),
                        )),
                )
            })),
    )
}

/// The longest name of a product.
const NAME: u32 = 120;

/// A field of the draft.
fn typed(
    e: Editor,
    holds: Holds,
    name: impl Fn() -> String + 'static,
    get: impl Fn(&Draft) -> String + 'static,
    set: impl Fn(&mut Draft, String) + 'static,
) -> Input {
    let (get, set) = (Rc::new(get), Rc::new(set));
    ui::told_box(
        name,
        holds,
        move || e.read(&*get),
        move |next| e.edit(|d| set(d, next)),
    )
    .readonly(e.fixed)
}

/// Fields side by side, as many as fit.
fn fields() -> View {
    view()
        .grid()
        .grid_template_columns("repeat(auto-fill, minmax(200px, 1fr))")
        .gap_4()
}

/// What the product looks like as it is being edited: its name may be giving it another icon.
fn look(e: Editor, chosen: impl Fn(&Draft) -> Chosen) -> Look {
    e.draft.with(|d| {
        d.as_ref().map_or_else(
            || Look::from_name(""),
            |d| {
                e.categories
                    .with(|all| Look::of(&d.name, d.kind, chosen(d), &look::inherited(all, d.category)))
            },
        )
    })
}

fn dress(e: Editor) -> impl IntoElement {
    look::choose(
        e.photo,
        || t!("catalog.icon_and_colour"),
        move |chosen| look(e, |_| chosen),
        untracked(|| e.read(|d| d.chosen)),
        move |picked| {
            if let Some(chosen) = picked {
                e.edit(|d| d.chosen = chosen);
            }
            e.dressing.set(false);
        },
    )
}

/// The picture, and beside it the name and what can be done about the picture.
fn face(e: Editor) -> impl IntoElement {
    let shown = computed(move || look(e, |d| d.chosen));
    view()
        .flex_row()
        .items_start()
        .gap_4()
        .child(look::portrait(e.photo, shown))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap_3()
                .child(
                    ui::row()
                        .items_start()
                        .flex_wrap()
                        .gap_4()
                        .child(
                            ui::field(
                                || t!("common.name"),
                                ui::none,
                                move || e.says(Place::Name),
                                typed(
                                    e,
                                    Holds::Name(NAME),
                                    || t!("common.name"),
                                    |d| d.name.clone(),
                                    |d, v| d.name = v,
                                )
                                .auto_focus(!e.fixed && e.opening.with(|o| o.product.is_none())),
                            )
                            .flex_grow(2.0)
                            .basis(px(240.0)),
                        )
                        .child(
                            ui::field(
                                || t!("catalog.second_name"),
                                ui::none,
                                ui::none,
                                typed(
                                    e,
                                    Holds::Name(NAME),
                                    || t!("catalog.second_name"),
                                    |d| d.other_name.clone(),
                                    |d, v| d.other_name = v,
                                )
                                .placeholder(|| t!("catalog.in_another_language")),
                            )
                            .flex_1()
                            .basis(px(160.0)),
                        ),
                )
                .children((!e.fixed).then(|| {
                    photos::buttons(e.photo).child(ui::icon_button(
                        Kind::Secondary,
                        icons::PALETTE,
                        || t!("catalog.icon_and_colour"),
                        move || e.dressing.set(true),
                    ))
                }))
                .child(when(
                    move || e.photo.waits(),
                    || ui::caption(|| t!("catalog.the_photo_is_kept_when_you_save")),
                )),
        )
}

fn details(e: Editor) -> impl IntoElement {
    ui::card()
        .p_5()
        .gap_4()
        .child(face(e))
        .child(
            fields()
                .child(ui::field(
                    || t!("catalog.category"),
                    ui::none,
                    ui::none,
                    ui::choice(
                        || t!("catalog.category"),
                        move || categories(e),
                        move || e.read(|d| d.category.map(|c| c.to_string()).unwrap_or_default()),
                        move |v| e.edit(|d| d.category = v.parse().ok()),
                    )
                    .disabled(e.fixed),
                ))
                .child(ui::field(
                    || t!("common.tax"),
                    ui::none,
                    ui::none,
                    ui::choice(
                        || t!("common.tax"),
                        move || e.taxes.with(|all| all.iter().map(tax).collect()),
                        move || e.read(|d| d.tax.map(|t| t.to_string()).unwrap_or_default()),
                        move |v| e.edit(|d| d.tax = v.parse().ok()),
                    )
                    .disabled(e.fixed),
                ))
                .child(ui::field(
                    || t!("catalog.type"),
                    ui::none,
                    ui::none,
                    ui::choice(
                        || t!("catalog.type"),
                        || {
                            KINDS
                                .iter()
                                .map(|(k, id)| ((*id).to_owned(), kind_name(*k)))
                                .collect()
                        },
                        move || {
                            let kind = e.draft.with(|d| d.as_ref().map(|d| d.kind));
                            KINDS
                                .iter()
                                .find(|(k, _)| Some(*k) == kind)
                                .map(|(_, id)| (*id).to_owned())
                                .unwrap_or_default()
                        },
                        move |v| {
                            if let Some(kind) = ProductType::from_code(&v) {
                                e.edit(|d| d.kind = kind);
                            }
                        },
                    )
                    .disabled(e.fixed),
                ))
                .child(ui::field(
                    || t!("catalog.unit"),
                    ui::none,
                    ui::none,
                    ui::choice(
                        || t!("catalog.unit"),
                        || {
                            UNITS
                                .iter()
                                .map(|u| (u.code().to_owned(), unit_name(*u)))
                                .collect()
                        },
                        move || e.read(|d| d.unit.code().to_owned()),
                        move |v| {
                            if let Some(unit) = UNITS.into_iter().find(|u| u.code() == v) {
                                e.edit(|d| d.unit = unit);
                            }
                        },
                    )
                    .disabled(e.fixed),
                )),
        )
        .children((!e.fixed).then(|| {
            ui::toggle_row(
                || t!("catalog.show_with_the_quick_items"),
                || t!("catalog.for_items_without_a_barcode"),
                move || e.read(|d| d.quick),
                move |on| e.edit(|d| d.quick = on),
            )
        }))
}

fn tax(t: &TaxCategoryDto) -> (String, String) {
    let rates = if t.rates.is_empty() {
        t!("catalog.no_tax")
    } else {
        t.rates
            .iter()
            .map(|r| r.name.clone())
            .collect::<Vec<_>>()
            .join(", ")
    };
    (t.tax_category_id.to_string(), format!("{} ({rates})", t.name))
}

/// The tree, "none", and the category it is in when that is archived.
fn categories(e: Editor) -> Vec<(String, String)> {
    let mut out = vec![(String::new(), t!("common.none_2"))];
    let mine = e.draft.with(|d| d.as_ref().and_then(|d| d.category));
    e.categories.with(|all| {
        let active = choices(all);
        if let Some(mine) = mine.map(|m| m.to_string())
            && !active.iter().any(|(id, _)| *id == mine)
        {
            let name = all
                .iter()
                .find(|c| c.category_id.to_string() == mine)
                .map_or_else(|| t!("catalog.archived_category"), |c| c.name.clone());
            out.push((mine, name));
        }
        out.extend(active);
    });
    out
}

fn variants(e: Editor) -> impl IntoElement {
    let many = computed(move || e.read(Draft::has_options));
    ui::card()
        .p_5()
        .gap_4()
        .child(
            view()
                .gap_1()
                .child(ui::heading(move || {
                    if many.get() {
                        t!("catalog.variants_n", n = e.read(|d| d.variants.len()))
                    } else {
                        t!("catalog.price_and_codes")
                    }
                }))
                .children((!e.fixed).then(|| {
                    ui::muted(move || {
                        if many.get() {
                            t!("catalog.scan_a_barcode_now_to_add_it_to")
                        } else {
                            t!("catalog.scan_a_barcode_now_to_add")
                        }
                    })
                })),
        )
        .child(each(
            move || (0..e.read(|d| d.variants.len())).collect::<Vec<_>>(),
            |i| *i,
            move |i, _| variant(e, many, i.get_untracked()),
        ))
}

fn variant(e: Editor, many: Memo<bool>, i: usize) -> impl IntoElement {
    let chosen = move || many.get() && e.chosen.get() == i;
    let currency = untracked(|| e.till.workspace().currency_code);
    let (cost, wholesale) = (currency.clone(), currency.clone());
    let called = move || e.read(|d| d.called(i));
    let get = move |f: fn(&super::draft::Variant) -> &String| {
        move |d: &Draft| d.variants.get(i).map(|v| f(v).clone()).unwrap_or_default()
    };
    let set = move |f: fn(&mut super::draft::Variant) -> &mut String| {
        move |d: &mut Draft, next: String| {
            if let Some(v) = d.variants.get_mut(i) {
                *f(v) = next;
            }
        }
    };
    let choose = move || e.chosen.set(i);
    view()
        .gap_3()
        .rounded(move || theme().radius)
        .style_when(many, |s| s.p_3().border_1().border_color(move || theme().border))
        .style_when(chosen, |s| s.border_color(move || theme().foreground))
        .child(when(many, move || {
            nsh_base::button()
                // The keyboard leaves the text field, or the next scan would be typed into it.
                .on_press(move || {
                    choose();
                    e.cart.rest();
                })
                .accessibility_label(move || Some(SharedString::from(e.read(|d| d.label(i)))))
                .flex_row()
                .items_center()
                .gap_2()
                .min_h(px(24.0))
                .child(ui::strong(move || e.read(|d| d.label(i))).flex_1())
                .child(when(chosen, move || {
                    ui::row()
                        .gap_1()
                        .child(ui::quiet_icon(icons::SCAN_BARCODE))
                        .child(ui::caption(|| t!("catalog.scans_go_here")))
                }))
        }))
        .child(
            fields()
                .grid_template_columns("repeat(auto-fill, minmax(150px, 1fr))")
                .child(ui::field(
                    move || t!("catalog.price_currency", currency = currency.clone()),
                    move || e.below_cost(i, |v| &v.price),
                    move || e.says(Place::Price(i)),
                    typed(
                        e,
                        e.till.amounts(),
                        move || t!("catalog.price_for_name", name = called()),
                        get(|v| &v.price),
                        set(|v| &mut v.price),
                    )
                    .on_focus(choose),
                ))
                .children((!e.fixed).then(|| {
                    ui::field(
                        move || t!("catalog.wholesale_price_currency", currency = wholesale.clone()),
                        move || e.below_cost(i, |v| &v.wholesale),
                        move || e.says(Place::Wholesale(i)),
                        typed(
                            e,
                            e.till.amounts(),
                            move || t!("catalog.wholesale_price_for_name", name = called()),
                            get(|v| &v.wholesale),
                            set(|v| &mut v.wholesale),
                        )
                        .placeholder(|| t!("catalog.same_price"))
                        .on_focus(choose),
                    )
                }))
                .children((!e.fixed).then(|| {
                    ui::field(
                        move || t!("catalog.cost_currency", currency = cost.clone()),
                        ui::none,
                        move || e.says(Place::Cost(i)),
                        typed(
                            e,
                            e.till.amounts(),
                            move || t!("catalog.cost_for_name", name = called()),
                            get(|v| &v.cost),
                            set(|v| &mut v.cost),
                        )
                        .placeholder(|| t!("catalog.optional"))
                        .on_focus(choose),
                    )
                }))
                .child(ui::field(
                    || "SKU".to_owned(),
                    ui::none,
                    move || e.says(Place::Sku(i)),
                    typed(
                        e,
                        Holds::Code(40),
                        move || t!("catalog.sku_for_name", name = called()),
                        get(|v| &v.sku),
                        set(|v| &mut v.sku),
                    )
                    .on_focus(choose),
                ))
                .child(when(
                    move || e.read(|d| d.kind == ProductType::Stock),
                    move || {
                        ui::field(
                            || t!("catalog.low_stock_alert"),
                            ui::none,
                            move || e.says(Place::Low(i)),
                            typed(
                                e,
                                Holds::Quantity,
                                move || t!("catalog.low_stock_alert_for_name", name = called()),
                                get(|v| &v.low),
                                set(|v| &mut v.low),
                            )
                            .placeholder(|| t!("catalog.optional"))
                            .on_focus(choose),
                        )
                    },
                ))
                .child(ui::field(
                    || t!("catalog.units_per_scan"),
                    ui::none,
                    move || e.says(Place::PerScan(i)),
                    typed(
                        e,
                        Holds::Quantity,
                        move || t!("catalog.units_per_scan_for_name", name = called()),
                        get(|v| &v.per_scan),
                        set(|v| &mut v.per_scan),
                    )
                    .on_focus(choose),
                ))
                .child(ui::field(
                    || t!("catalog.shelf"),
                    ui::none,
                    ui::none,
                    typed(
                        e,
                        Holds::Words(40),
                        move || t!("catalog.shelf_for_name", name = called()),
                        get(|v| &v.place),
                        set(|v| &mut v.place),
                    )
                    .placeholder(|| t!("catalog.such_as_a3"))
                    .on_focus(choose),
                )),
        )
        .child(codes(e, i))
}

/// A variant's barcodes, and the field that takes another one. A scanner's Enter adds it too.
fn codes(e: Editor, i: usize) -> impl IntoElement {
    let typed = signal(String::new());
    let called = move || e.read(|d| d.called(i));
    let list = move || e.read(|d| d.variants.get(i).map(|v| v.codes.clone()).unwrap_or_default());
    ui::field(
        || t!("catalog.barcodes"),
        ui::none,
        move || e.says(Place::Codes(i)),
        ui::row()
            .flex_wrap()
            .gap_2()
            .role(AccessibilityRole::List)
            .label(move || SharedString::from(t!("catalog.barcodes_for_name", name = called())))
            .child(each(
                list,
                |c| c.raw.clone(),
                move |c, _| {
                    let code = c.with_untracked(|c| c.raw.clone());
                    let (gone, called) = (code.clone(), code.clone());
                    ui::row()
                        .gap_1()
                        .pl_3()
                        .min_h(ui::control_height())
                        .rounded(move || theme().radius)
                        .bg(move || theme().secondary)
                        .child(ui::figure(move || {
                            c.with(|c| {
                                if c.qualifier == BarcodeQualifier::Pack {
                                    format!("{} ×{}", c.raw, c.pack)
                                } else {
                                    c.raw.clone()
                                }
                            })
                        }))
                        .child(if e.fixed {
                            view().w(px(12.0)).into_element()
                        } else {
                            ui::tool_button(
                                icons::X,
                                move || t!("catalog.remove_barcode_code", code = called.clone()),
                                move || {
                                    e.edit(|d| {
                                        if let Some(v) = d.variants.get_mut(i) {
                                            v.codes.retain(|c| c.raw != gone);
                                        }
                                    });
                                },
                            )
                            .into_element()
                        })
                },
            ))
            .children((!e.fixed).then(|| {
                ui::text_input(
                    move || t!("catalog.add_barcode_for_name", name = called()),
                    Holds::Barcode,
                    typed,
                )
                .placeholder(|| t!("catalog.scan_or_type_enter"))
                .w(px(200.0))
                .on_focus(move || e.chosen.set(i))
                .on_submit(move |code: &str| {
                    e.edit(|d| d.add_code(i, code));
                    typed.set(String::new());
                })
            }))
            .children((!e.fixed).then(|| camera::button_for(move || e.chosen.set(i)))),
    )
}

/// What this kind of shop's products usually come in, one press each: "Size: S, M, L".
fn usual_choices(e: Editor) -> impl IntoElement {
    let all = untracked(|| e.till.shop()).options;
    ui::row()
        .flex_wrap()
        .gap_2()
        .children(all.iter().map(|(name, values)| {
            let (name, values) = (*name, *values);
            // One of a name is enough, and three are all there is room for.
            let offered = move || {
                e.read(|d| {
                    d.axes.len() < 3
                        && !d
                            .axes
                            .iter()
                            .any(|a| a.values == t!(values) || (!a.name.is_empty() && a.name == t!(name)))
                })
            };
            when(offered, move || {
                ui::icon_button(
                    Kind::Soft,
                    icons::PLUS,
                    move || format!("{}: {}", t!(name), t!(values)),
                    move || {
                        e.edit(|d| {
                            let mut axes = d.axes.clone();
                            axes.retain(|a| !a.name.is_empty() || !a.values.is_empty());
                            axes.push(Axis {
                                name: t!(name),
                                values: t!(values),
                            });
                            d.set_axes(axes);
                        });
                    },
                )
                .flex_shrink(1.0)
            })
        }))
}

fn options(e: Editor) -> impl IntoElement {
    let change = move |f: &dyn Fn(&mut Vec<Axis>)| {
        e.edit(|d| {
            let mut axes = d.axes.clone();
            f(&mut axes);
            d.set_axes(axes);
        });
    };
    ui::card()
        .p_5()
        .gap_4()
        .child(
            view()
                .gap_1()
                .child(ui::heading(|| t!("catalog.options")))
                .children((!e.fixed).then(|| ui::muted(|| t!("catalog.add_options_such_as_size_or")))),
        )
        .child(each(
            move || (0..e.read(|d| d.axes.len())).collect::<Vec<_>>(),
            |i| *i,
            move |i, _| {
                let i = i.get_untracked();
                ui::row()
                    .items_end()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        ui::field(
                            move || t!("catalog.option_n", n = i + 1),
                            ui::none,
                            ui::none,
                            typed(
                                e,
                                Holds::Name(40),
                                move || t!("catalog.option_n", n = i + 1),
                                move |d| d.axes.get(i).map(|a| a.name.clone()).unwrap_or_default(),
                                move |d, v| {
                                    let mut axes = d.axes.clone();
                                    if let Some(a) = axes.get_mut(i) {
                                        a.name = v;
                                    }
                                    d.set_axes(axes);
                                },
                            )
                            .placeholder(|| t!("catalog.e_g_size")),
                        )
                        .w(px(180.0)),
                    )
                    .child(
                        ui::field(
                            move || t!("catalog.option_n_values", n = i + 1),
                            ui::none,
                            ui::none,
                            typed(
                                e,
                                Holds::Words(400),
                                move || t!("catalog.option_n_values", n = i + 1),
                                move |d| d.axes.get(i).map(|a| a.values.clone()).unwrap_or_default(),
                                move |d, v| {
                                    let mut axes = d.axes.clone();
                                    if let Some(a) = axes.get_mut(i) {
                                        a.values = v;
                                    }
                                    d.set_axes(axes);
                                },
                            )
                            .placeholder(|| t!("catalog.e_g_s_m_l")),
                        )
                        .flex_1()
                        .min_w(px(180.0)),
                    )
                    .children((!e.fixed).then(|| {
                        ui::tool_button(
                            icons::TRASH_2,
                            || t!("catalog.remove_option"),
                            move || {
                                change(&|axes| {
                                    if i < axes.len() {
                                        axes.remove(i);
                                    }
                                });
                            },
                        )
                    }))
            },
        ))
        .children((!e.fixed).then(|| usual_choices(e)))
        .child(dynamic(move || {
            e.says(Place::Options)
                .map(|p| ui::toned(Tone::Danger, p).into_element())
        }))
        .child(when(
            move || !e.fixed && e.read(|d| d.axes.len()) < 3,
            move || {
                ui::row().child(ui::icon_button(
                    Kind::Secondary,
                    icons::PLUS,
                    || t!("catalog.add_option"),
                    move || change(&|axes| axes.push(Axis::default())),
                ))
            },
        ))
}
