//! The shop's deals: what the customer gets, on which products, and when. The till applies them by
//! itself.

use crate::clock;
use crate::till::errors::describe;
use crate::till::records::settled;
use crate::till::state::{Screen, Till, till};
use crate::ui::{self, Kind, Slot, Tone, Width, icons};
use chrono::NaiveDate;
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::catalog::Look;
use pos_domain::deals::{DealItem, LONGEST_NAME, Offer};
use pos_domain::{BusinessDate, ErrorCode, Money, ProductId};
use pos_runtime::api::{config, sale};
use pos_runtime::dto::{CatalogHitDto, DealDto, DealInputDto};

#[derive(Clone, Copy)]
struct Deals {
    till: Till,
    /// The screen: its work goes on when the dialog that started it closes.
    owner: Owner,
    all: Signal<Option<Vec<DealDto>>>,
    problem: Signal<Option<String>>,
    /// The deal being edited: `Some(None)` is a new one.
    open: Signal<Option<Option<DealDto>>>,
}

impl Deals {
    fn start(self, work: impl Future<Output = ()> + 'static) {
        self.owner.run(|| {
            spawn(work);
        });
    }

    fn read(self) {
        self.start(async move {
            match self
                .till
                .ask(|s| async move { config::deals_list(&s).await })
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

pub fn deals() -> impl IntoElement {
    let store = till();
    let d = Deals {
        till: store,
        owner: Owner::current(),
        all: signal(None),
        problem: signal(None),
        open: signal(None),
    };
    d.read();
    ui::page_under(
        || t!("common.deals"),
        || t!("catalog.back_to_products"),
        move || store.go(Screen::Products),
        ui::icon_button(
            Kind::Primary,
            icons::PLUS,
            || t!("deals.new_deal"),
            move || d.open.set(Some(None)),
        ),
        view()
            .flex_1()
            .min_h(px(0.0))
            .child(dynamic(move || {
                d.problem
                    .get()
                    .map(|p| view().p_4().child(ui::banner(Tone::Danger, p)).into_element())
            }))
            .child(
                when(
                    move || d.all.with(Option::is_none),
                    move || when(move || d.problem.with(Option::is_none), ui::loading),
                )
                .otherwise(move || {
                    when(
                        move || d.all.with(|a| a.as_ref().is_some_and(Vec::is_empty)),
                        || {
                            ui::empty(
                                icons::BADGE_PERCENT,
                                || t!("deals.no_deals_yet"),
                                || t!("deals.such_as_3_for_the_price"),
                            )
                        },
                    )
                    .otherwise(move || {
                        ui::scroller().flex_1().child(
                            view()
                                .role(AccessibilityRole::List)
                                .label(|| SharedString::from(t!("common.deals")))
                                .px(ui::edge)
                                .py_3()
                                .gap_2()
                                .w_full()
                                .max_w(px(860.0))
                                .child(each(
                                    move || d.all.get().unwrap_or_default(),
                                    |deal| deal.deal_id,
                                    move |deal, _| line(d, deal),
                                )),
                        )
                    })
                }),
            )
            .child(dynamic(move || {
                d.open
                    .get()
                    .map(|which| untracked(|| edit(d, which)).into_element())
            })),
    )
}

fn line(d: Deals, deal: ReadSignal<DealDto>) -> impl IntoElement {
    let state = move || deal.with(state);
    ui::card().p_3().child(
        nsh_base::button()
            .on_press(move || d.open.set(Some(Some(deal.get_untracked()))))
            .accessibility_label(move || Some(SharedString::from(deal.with(|x| x.name.clone()))))
            .flex_row()
            .items_center()
            .gap_4()
            .rounded(px(12.0))
            .focus_visible(|s| s.bg(move || theme().accent))
            .child(ui::picture(move || deal.with(face), Slot::Medium))
            .child(
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(ui::strong(move || deal.with(|x| x.name.clone())).number_of_lines(2))
                    .child(
                        ui::caption(move || {
                            deal.with(|x| {
                                let names = names(x.items.iter().map(|i| (i.name.as_str(), i.quantity)));
                                format!("{} · {names}", what(d.till, x.offer))
                            })
                        })
                        .number_of_lines(2),
                    )
                    .children(untracked(|| deal.with(days)).map(ui::caption)),
            )
            .child(when(
                move || d.till.manages() && deal.with(|x| x.below_cost),
                || ui::badge(Tone::Warning, || t!("checkout.below_cost")),
            ))
            .child(dynamic(move || {
                let (tone, says) = state();
                Some(ui::badge(tone, says).into_element())
            }))
            .child(ui::quiet_icon(icons::PENCIL)),
    )
}

/// The first product stands for it.
fn face(deal: &DealDto) -> Look {
    deal.items.first().map_or_else(|| Look::from_name(""), |i| i.look)
}

/// Whether the till applies it today, and if not, why.
fn state(deal: &DealDto) -> (Tone, String) {
    let today = BusinessDate::from_naive(clock::today());
    if !deal.active {
        (Tone::Neutral, t!("deals.off"))
    } else if deal.first_day.is_some_and(|first| today < first) {
        (Tone::Neutral, t!("deals.not_yet"))
    } else if deal.last_day.is_some_and(|last| last < today) {
        (Tone::Neutral, t!("deals.over"))
    } else {
        (Tone::Good, t!("deals.on"))
    }
}

fn days(deal: &DealDto) -> Option<String> {
    match (deal.first_day, deal.last_day) {
        (None, None) => None,
        (Some(from), None) => Some(t!("settings.from_day", day = from)),
        (None, Some(to)) => Some(t!("settings.until_day", day = to)),
        (Some(from), Some(to)) => Some(t!("settings.from_day_until_day", from = from, to = to)),
    }
}

fn what(store: Till, offer: Offer) -> String {
    match offer {
        Offer::ForPrice { quantity, price } => {
            t!("deals.any_n_for_price", n = quantity, price = store.money(price))
        }
        Offer::BuyGet { buy, free } => t!("deals.buy_n_get_m_free", n = buy, m = free),
        Offer::Set { price } => t!("deals.together_for_price", price = store.money(price)),
    }
}

/// "Soap, 2 × Rice".
fn names<'a>(items: impl Iterator<Item = (&'a str, u32)>) -> String {
    items
        .map(|(name, many)| match many {
            0 | 1 => name.to_owned(),
            n => format!("{n} × {name}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Gives {
    ForPrice,
    BuyGet,
    Set,
}

#[derive(Clone, PartialEq)]
struct Item {
    id: ProductId,
    name: String,
    look: Look,
    /// How many of it a set holds.
    many: u32,
}

/// A deal as it is typed.
#[derive(Clone, Copy)]
struct Form {
    d: Deals,
    gives: Signal<Gives>,
    quantity: Signal<String>,
    price: Signal<String>,
    buy: Signal<String>,
    free: Signal<String>,
    items: Signal<Vec<Item>>,
    from: Signal<Option<NaiveDate>>,
    to: Signal<Option<NaiveDate>>,
    active: Signal<bool>,
    name: Signal<String>,
    problem: Signal<Option<String>>,
    busy: Signal<bool>,
}

/// The most of one product in a set.
const MOST: u32 = 99;

impl Form {
    fn of(d: Deals, deal: Option<&DealDto>) -> Self {
        let mut form = (
            Gives::ForPrice,
            "3".to_owned(),
            String::new(),
            "2".to_owned(),
            "1".to_owned(),
        );
        let plain = |m: Money| d.till.money(m).replace(',', "");
        match deal.map(|x| x.offer) {
            Some(Offer::ForPrice { quantity, price }) => {
                form = (
                    Gives::ForPrice,
                    quantity.to_string(),
                    plain(price),
                    form.3,
                    form.4,
                );
            }
            Some(Offer::BuyGet { buy, free }) => {
                form = (Gives::BuyGet, form.1, form.2, buy.to_string(), free.to_string());
            }
            Some(Offer::Set { price }) => form = (Gives::Set, form.1, plain(price), form.3, form.4),
            None => {}
        }
        let items = deal.map_or_else(Vec::new, |x| {
            x.items
                .iter()
                .map(|i| Item {
                    id: i.product_id,
                    name: i.name.clone(),
                    look: i.look,
                    many: i.quantity,
                })
                .collect()
        });
        Self {
            d,
            gives: signal(form.0),
            quantity: signal(form.1),
            price: signal(form.2),
            buy: signal(form.3),
            free: signal(form.4),
            items: signal(items),
            from: signal(deal.and_then(|x| x.first_day).map(BusinessDate::as_naive)),
            to: signal(deal.and_then(|x| x.last_day).map(BusinessDate::as_naive)),
            active: signal(deal.is_none_or(|x| x.active)),
            name: signal(deal.map(|x| x.name.clone()).unwrap_or_default()),
            problem: signal(None),
            busy: signal(false),
        }
    }

    /// What the customer gets, or what is still wrong with it.
    fn offer(self) -> Result<Offer, String> {
        let count = |text: Signal<String>, least: u32| {
            text.with(|t| t.trim().parse::<u32>().ok())
                .filter(|n| (least..=MOST).contains(n))
                .ok_or_else(|| t!("deals.enter_how_many_from_min_to", min = least, max = MOST))
        };
        let price = || {
            self.price
                .with(|p| self.d.till.typed_money(p))
                .ok_or_else(|| t!("common.enter_a_price_like_1_20"))
        };
        Ok(match self.gives.get() {
            Gives::ForPrice => Offer::ForPrice {
                quantity: count(self.quantity, 2)?,
                price: price()?,
            },
            Gives::BuyGet => Offer::BuyGet {
                buy: count(self.buy, 1)?,
                free: count(self.free, 1)?,
            },
            Gives::Set => Offer::Set { price: price()? },
        })
    }

    /// What it is called when nobody says otherwise: short, because the receipt prints it.
    fn suggested(self) -> Option<String> {
        let offer = self.offer().ok()?;
        let money = |m: Money| self.d.till.money(m);
        let name = match offer {
            Offer::ForPrice { quantity, price } => {
                t!("deals.n_for_price", n = quantity, price = money(price))
            }
            Offer::BuyGet { buy, free } => t!("deals.buy_n_get_m_free", n = buy, m = free),
            Offer::Set { price } => {
                let of = self
                    .items
                    .with(|all| all.iter().map(|i| i.name.clone()).collect::<Vec<_>>().join(" + "));
                if of.is_empty() {
                    return None;
                }
                t!("deals.name_for_price", name = of, price = money(price))
            }
        };
        Some(if name.chars().count() > LONGEST_NAME {
            t!("deals.together_for_price", price = self.price.get())
        } else {
            name
        })
    }

    fn add(self, hit: &CatalogHitDto) {
        batch(|| {
            self.problem.set(None);
            self.items.update(|all| {
                match all.iter_mut().find(|i| i.id == hit.product_id) {
                    // Once more: a set holds one more of it.
                    Some(item) => item.many = (item.many + 1).min(MOST),
                    None => all.push(Item {
                        id: hit.product_id,
                        name: hit.name.clone(),
                        look: hit.look,
                        many: 1,
                    }),
                }
            });
        });
    }

    fn save(self, was: Option<DealDto>) {
        if self.busy.get_untracked() {
            return;
        }
        let input = untracked(|| {
            let offer = self.offer()?;
            let items: Vec<DealItem> = self.items.with(|all| {
                all.iter()
                    .map(|i| DealItem {
                        product_id: i.id,
                        quantity: i.many,
                    })
                    .collect()
            });
            if items.is_empty() {
                return Err(t!("deals.choose_its_products"));
            }
            let together: u32 = items.iter().map(|i| i.quantity).sum();
            if self.gives.get() == Gives::Set && together < 2 {
                return Err(t!("deals.a_set_has_at_least_two"));
            }
            let typed = self.name.with(|n| n.trim().to_owned());
            let (from, to) = (self.from.get(), self.to.get());
            if from.zip(to).is_some_and(|(from, to)| to < from) {
                return Err(t!("deals.it_ends_before_it_starts"));
            }
            Ok(DealInputDto {
                name: Some(typed)
                    .filter(|n| !n.is_empty())
                    .or_else(|| self.suggested())
                    .unwrap_or_default(),
                offer,
                items,
                first_day: from.map(BusinessDate::from_naive),
                last_day: to.map(BusinessDate::from_naive),
                active: self.active.get(),
            })
        });
        let input = match input {
            Ok(input) => input,
            Err(why) => {
                self.problem.set(Some(why));
                return;
            }
        };
        batch(|| {
            self.busy.set(true);
            self.problem.set(None);
        });
        let (id, version) = (was.as_ref().map(|x| x.deal_id), was.map(|x| x.version));
        let d = self.d;
        d.start(async move {
            let saved = d
                .till
                .ask(move |s| async move { config::deal_save(&s, id, input, version).await })
                .await;
            self.busy.try_set(false);
            match saved {
                Ok(_) => {
                    d.open.set(None);
                    d.read();
                }
                Err(e) => {
                    self.problem
                        .try_set(Some(if e.code == ErrorCode::ConflictVersion {
                            d.read();
                            t!("deals.it_was_changed_meanwhile")
                        } else {
                            describe(&e)
                        }));
                }
            }
        });
    }
}

fn edit(d: Deals, which: Option<DealDto>) -> impl IntoElement {
    let form = Form::of(d, which.as_ref());
    let was = which.is_some();
    let close = move || d.open.set(None);
    let kept = stored(which);
    let save = move || form.save(kept.with(|k| k.clone()));
    ui::modal(
        move || {
            if was {
                t!("deals.edit_deal")
            } else {
                t!("deals.new_deal")
            }
        },
        Width::Medium,
        close,
        view()
            .gap_4()
            .child(kinds(form))
            .child(terms(form))
            .child(products(form))
            .child(ui::field(
                || t!("deals.name_on_the_receipt"),
                ui::none,
                ui::none,
                ui::text_input(|| t!("deals.name_on_the_receipt"), form.name)
                    .placeholder(move || form.suggested().unwrap_or_default())
                    .max_length(60)
                    .on_submit(ui::entered(move |_| save())),
            ))
            .child(
                ui::row()
                    .items_start()
                    .gap_4()
                    .child(
                        ui::field(
                            || t!("deals.first_day"),
                            ui::none,
                            ui::none,
                            ui::day(|| t!("deals.first_day"), || t!("deals.at_once"), form.from),
                        )
                        .flex_1(),
                    )
                    .child(
                        ui::field(
                            || t!("deals.last_day"),
                            ui::none,
                            ui::none,
                            ui::day(|| t!("deals.last_day"), || t!("deals.no_end"), form.to),
                        )
                        .flex_1(),
                    ),
            )
            .child(ui::toggle_row(
                || t!("deals.switched_on"),
                || t!("deals.the_till_applies_it_by_itself"),
                move || form.active.get(),
                move |on| form.active.set(on),
            ))
            .child(dynamic(move || {
                form.problem
                    .get()
                    .map(|p| ui::banner(Tone::Danger, p).into_element())
            }))
            .child(ui::dialog_actions(
                close,
                ui::button(Kind::Primary, || t!("common.save"), save).disabled(move || form.busy.get()),
            )),
    )
}

impl Gives {
    const EVERY: [Gives; 3] = [Gives::ForPrice, Gives::BuyGet, Gives::Set];

    fn id(self) -> &'static str {
        match self {
            Gives::ForPrice => "for_price",
            Gives::BuyGet => "buy_get",
            Gives::Set => "set",
        }
    }

    fn name(self) -> String {
        match self {
            Gives::ForPrice => t!("deals.several_for_one_price"),
            Gives::BuyGet => t!("deals.some_free"),
            Gives::Set => t!("deals.a_set"),
        }
    }
}

/// What kind of deal: side by side, or on a phone in a list, where the words have no room.
fn kinds(form: Form) -> impl IntoElement {
    let choose = move |to| {
        batch(|| {
            form.gives.set(to);
            form.problem.set(None);
        });
    };
    when(ui::phone, move || {
        ui::choice(
            || t!("deals.what_the_customer_gets"),
            || {
                Gives::EVERY
                    .iter()
                    .map(|g| (g.id().to_owned(), g.name()))
                    .collect()
            },
            move || form.gives.get().id().to_owned(),
            move |v| {
                if let Some(g) = Gives::EVERY.into_iter().find(|g| g.id() == v) {
                    choose(g);
                }
            },
        )
    })
    .otherwise(move || {
        let all = Gives::EVERY
            .into_iter()
            .map(|g| (g, Box::new(move || g.name()) as Box<dyn Fn() -> String>))
            .collect();
        ui::segmented(move || form.gives.get(), all, choose)
    })
}

/// How many, and for what.
fn terms(form: Form) -> impl IntoElement {
    let currency = untracked(|| form.d.till.workspace().currency_code);
    let number = |name: fn() -> String, text: Signal<String>| {
        ui::field(
            name,
            ui::none,
            ui::none,
            ui::number_text(name, text).select_text_on_focus(true),
        )
        .flex_1()
        .min_w(px(120.0))
    };
    let price = move || {
        let (label, spoken) = (currency.clone(), currency.clone());
        ui::field(
            move || t!("deals.for_currency", currency = label.clone()),
            ui::none,
            ui::none,
            ui::number_text(
                move || t!("deals.for_currency", currency = spoken.clone()),
                form.price,
            )
            .auto_focus(true)
            .select_text_on_focus(true),
        )
        .flex_1()
        .min_w(px(120.0))
    };
    ui::row()
        .items_start()
        .flex_wrap()
        .gap_4()
        .child(dynamic(move || {
            let price = price.clone();
            Some(match form.gives.get() {
                Gives::ForPrice => ui::row()
                    .flex_1()
                    .items_start()
                    .gap_4()
                    .child(number(|| t!("deals.how_many"), form.quantity))
                    .child(price())
                    .into_element(),
                Gives::BuyGet => ui::row()
                    .flex_1()
                    .items_start()
                    .gap_4()
                    .child(number(|| t!("deals.buy"), form.buy))
                    .child(number(|| t!("deals.get_free"), form.free))
                    .into_element(),
                Gives::Set => ui::row()
                    .flex_1()
                    .items_start()
                    .gap_4()
                    .child(price())
                    .into_element(),
            })
        }))
}

/// The products: scanned, or found by a part of their name.
fn products(form: Form) -> impl IntoElement {
    let store = form.d.till;
    let typed = signal(String::new());
    let found = signal(Vec::<CatalogHitDto>::new());
    let field = element_ref();
    let calm = settled(typed);
    let take = move |hit: &CatalogHitDto| {
        form.add(hit);
        batch(|| {
            typed.set(String::new());
            found.set(Vec::new());
        });
        field.focus();
    };
    let look_up = move |code: String| {
        let words = code.trim().to_owned();
        if words.is_empty() {
            return;
        }
        spawn(async move {
            let code = words.clone();
            let hit = store
                .ask(move |s| async move { sale::catalog_lookup_code(&s, code).await })
                .await;
            match hit {
                Ok(Some(hit)) => take(&hit),
                // Enter takes the only one a name found.
                Ok(None) => {
                    let one = found.with_untracked(|f| (f.len() == 1).then(|| f[0].clone()));
                    match one {
                        Some(hit) => take(&hit),
                        None => form
                            .problem
                            .set(Some(t!("stock.no_item_has_the_code_code", code = words))),
                    }
                }
                Err(e) => form.problem.set(Some(describe(&e))),
            }
        });
    };
    store.take_scans(look_up);
    effect(move || {
        let words = calm.get();
        if words.trim().is_empty() {
            found.set(Vec::new());
            return;
        }
        spawn(async move {
            let asked = words.clone();
            let hits = store
                .ask(move |s| async move { sale::catalog_search(&s, words, 20).await })
                .await;
            if calm.get_untracked() != asked {
                return;
            }
            let mut hits = hits.unwrap_or_default();
            // One of each product, whatever variants it has.
            let mut seen: Vec<ProductId> = form
                .items
                .with_untracked(|all| all.iter().map(|i| i.id).collect());
            hits.retain(|h| {
                let new = !seen.contains(&h.product_id);
                seen.push(h.product_id);
                new
            });
            hits.truncate(5);
            found.set(hits);
        });
    });
    let title = move || match form.gives.get() {
        Gives::Set => t!("deals.what_the_set_holds"),
        _ => t!("deals.any_of_these_products"),
    };
    view()
        .gap_2()
        .child(ui::field(
            title,
            ui::none,
            ui::none,
            ui::text_input(title, typed)
                .placeholder(|| t!("deals.scan_or_type_a_name"))
                .element_ref(&field)
                .on_submit(move |text: &str| look_up(text.to_owned())),
        ))
        .child(dynamic(move || {
            let hits = found.get();
            (!hits.is_empty()).then(|| {
                ui::inset()
                    .p_2()
                    .gap_1()
                    .role(AccessibilityRole::List)
                    .label(|| SharedString::from(t!("deals.products_found")))
                    .children(hits.into_iter().map(|hit| {
                        let (look, name) = (hit.look, hit.name.clone());
                        ui::frameless(move || take(&hit))
                            .accessibility_label({
                                let name = name.clone();
                                move || Some(SharedString::from(name.clone()))
                            })
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .px_2()
                            .min_h(ui::control_height())
                            .rounded(px(10.0))
                            .hover(|s| s.bg(move || theme().accent))
                            .child(ui::picture(move || look, Slot::Small))
                            .child(ui::body(name).flex_1().number_of_lines(1))
                            .child(ui::quiet_icon(icons::PLUS))
                    }))
                    .into_element()
            })
        }))
        .child(
            // Many of them scroll here, and the rest of the dialog stays in sight.
            ui::scroller().flex_grow(0.0).max_h(px(220.0)).child(
                view()
                    .role(AccessibilityRole::List)
                    .label(move || SharedString::from(title()))
                    .child(each(
                        move || form.items.get(),
                        |i| i.id,
                        move |item, _| chosen(form, item),
                    )),
            ),
        )
}

fn chosen(form: Form, item: ReadSignal<Item>) -> impl IntoElement {
    let id = item.with_untracked(|i| i.id);
    let set = move || form.gives.get() == Gives::Set;
    let step = move |by: i32| {
        form.items.update(|all| {
            if let Some(i) = all.iter_mut().find(|i| i.id == id) {
                i.many = i.many.saturating_add_signed(by).clamp(1, MOST);
            }
        });
    };
    ui::row()
        .gap_3()
        .py_1()
        .min_h(ui::row_height())
        .child(ui::picture(move || item.with(|i| i.look), Slot::Small))
        .child(
            ui::body(move || item.with(|i| i.name.clone()))
                .flex_1()
                .number_of_lines(1),
        )
        .child(when(set, move || {
            ui::row()
                .gap_1()
                .child(ui::tool_button(
                    icons::MINUS,
                    || t!("checkout.one_fewer"),
                    move || step(-1),
                ))
                .child(
                    ui::figure(move || item.with(|i| i.many).to_string())
                        .min_w(px(28.0))
                        .text_center(),
                )
                .child(ui::tool_button(
                    icons::PLUS,
                    || t!("checkout.one_more"),
                    move || step(1),
                ))
        }))
        .child(ui::tool_button(
            icons::X,
            move || t!("deals.take_name_out", name = item.with(|i| i.name.clone())),
            move || form.items.update(|all| all.retain(|i| i.id != id)),
        ))
}
