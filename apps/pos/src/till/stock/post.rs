//! Receives goods, enters opening stock, adjusts with a reason and writes damaged stock off
//! (E11-T02, E11-T03). A scan adds an item, and again adds to its line. Posting is one
//! transaction of the runtime; a posted document is only corrected by a new one.

use crate::till::camera;
use crate::till::errors::describe;
use crate::till::shell::Command;
use crate::till::state::{Return, Screen, Till};
use crate::till::{money, words};
use crate::ui::{self, Holds, Kind, Known, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::Quantity;
use pos_domain::VariantId;
use pos_domain::stock_docs::{AdjustReason, DocumentType};
use pos_runtime::api;
use pos_runtime::dto::{CatalogHitDto, DocumentDraftDto, DocumentLineInputDto};

#[derive(Debug, Clone, PartialEq)]
struct Line {
    id: VariantId,
    name: String,
    quantity: String,
    cost: String,
}

#[derive(Clone, Copy)]
struct Post {
    till: Till,
    owner: Owner,
    kind: Signal<DocumentType>,
    reason: Signal<AdjustReason>,
    lines: Signal<Vec<Line>>,
    code: Signal<String>,
    /// Items that match what was typed, when it is no code.
    found: Signal<Vec<CatalogHitDto>>,
    supplier: Signal<String>,
    /// Who goods came from before.
    suppliers: Signal<Vec<String>>,
    reference: Signal<String>,
    note: Signal<String>,
    problem: Signal<Option<String>>,
    posted: Signal<Option<String>>,
    /// What came in with the last document, for its price labels.
    came: Signal<Vec<(VariantId, u32)>>,
    busy: Signal<bool>,
    field: ElementRef,
}

fn kind_name(kind: DocumentType) -> String {
    match kind {
        DocumentType::Receipt => t!("stock.receive_goods"),
        DocumentType::Opening => t!("common.opening_stock"),
        DocumentType::Adjustment => t!("stock.adjust_stock"),
        DocumentType::WriteOff => t!("stock.write_off_damaged"),
    }
}

fn post_name(kind: DocumentType) -> String {
    match kind {
        DocumentType::Receipt => t!("stock.post_goods_received"),
        DocumentType::Opening => t!("stock.post_opening_stock"),
        DocumentType::Adjustment => t!("stock.post_adjustment"),
        DocumentType::WriteOff => t!("stock.post_write_off"),
    }
}

/// What the reason does to the figures.
fn effect_of(reason: AdjustReason) -> String {
    match reason {
        AdjustReason::Damage => t!("stock.moves_the_quantity_from_sellable_to"),
        AdjustReason::Loss | AdjustReason::Theft | AdjustReason::Expired => {
            t!("stock.removes_the_quantity_from_sellable_stock")
        }
        AdjustReason::CountCorrection => t!("stock.use_to_remove_counted_fewer_or"),
        AdjustReason::Other => t!("stock.use_to_remove_or_plus_to"),
    }
}

/// A typed quantity. Only where stock can go either way may it have a sign.
fn quantity(typed: &str, signed: bool) -> Option<Quantity> {
    let typed = typed.trim();
    let (less, digits) = match typed.strip_prefix(['-', '−']) {
        Some(rest) if signed => (true, rest),
        _ if signed => (false, typed.strip_prefix('+').unwrap_or(typed)),
        _ => (false, typed),
    };
    let size = money::typed_quantity(digits).filter(|q| !q.is_zero())?;
    if less { size.checked_neg().ok() } else { Some(size) }
}

impl Post {
    fn costs(self) -> bool {
        matches!(self.kind.get(), DocumentType::Receipt | DocumentType::Opening)
    }

    fn signed(self) -> bool {
        self.kind.get() == DocumentType::Adjustment
            && matches!(
                self.reason.get(),
                AdjustReason::CountCorrection | AdjustReason::Other
            )
    }

    fn wrong(self, says: String) {
        batch(|| {
            self.problem.set(Some(says));
            self.posted.set(None);
        });
    }

    /// Adds the item with this code; words that are no code look for it by name.
    fn look_up(self, typed: &str) {
        let text = typed.trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.owner.run(|| {
            spawn(async move {
                let code = text.clone();
                let hit = self
                    .till
                    .ask(move |s| async move { api::sale::catalog_lookup_code(&s, code).await })
                    .await;
                match hit {
                    Ok(Some(hit)) => self.add(&hit),
                    Ok(None) => self.search(text).await,
                    Err(e) => self.wrong(describe(&e)),
                }
            });
        });
    }

    async fn search(self, text: String) {
        let words = text.clone();
        let found = self
            .till
            .ask(move |s| async move { api::sale::catalog_search(&s, words, 20).await })
            .await;
        match found {
            Ok(mut hits) => {
                hits.retain(|h| h.track_stock);
                if hits.is_empty() {
                    self.wrong(t!("stock.no_item_has_the_code_code", code = text));
                } else {
                    self.found.set(hits);
                }
            }
            Err(e) => self.wrong(describe(&e)),
        }
    }

    fn add(self, hit: &CatalogHitDto) {
        if !hit.track_stock {
            self.wrong(t!("stock.name_does_not_track_stock", name = hit.name));
            return;
        }
        let by = hit.scan_qty;
        batch(|| {
            self.problem.set(None);
            self.posted.set(None);
            self.found.set(Vec::new());
            self.code.set(String::new());
            self.lines.update(|lines| {
                if let Some(line) = lines.iter_mut().find(|l| l.id == hit.variant_id) {
                    // Scanned again. A quantity that cannot be read stays as typed.
                    if let Some(sum) = quantity(&line.quantity, true).and_then(|now| now.checked_add(by).ok())
                    {
                        line.quantity = money::quantity(sum);
                    }
                } else {
                    lines.push(Line {
                        id: hit.variant_id,
                        name: words::item(&hit.name, &hit.label),
                        quantity: money::quantity(by),
                        cost: String::new(),
                    });
                }
            });
        });
        self.field.focus();
    }

    fn draft(self) -> Result<DocumentDraftDto, String> {
        let (kind, reason) = (self.kind.get(), self.reason.get());
        let (costs, signed) = (self.costs(), self.signed());
        let lines = self.lines.with(|lines| {
            lines
                .iter()
                .map(|l| {
                    let quantity = quantity(&l.quantity, signed)
                        .ok_or_else(|| t!("stock.check_the_quantity_for_name", name = l.name))?;
                    let cost = l.cost.trim();
                    let unit_cost = if costs && !cost.is_empty() {
                        Some(
                            self.till
                                .typed_money(cost)
                                .ok_or_else(|| t!("stock.check_the_unit_cost_for_name", name = l.name))?,
                        )
                    } else {
                        None
                    };
                    Ok(DocumentLineInputDto {
                        variant_id: l.id,
                        quantity,
                        unit_cost,
                    })
                })
                .collect::<Result<Vec<_>, String>>()
        })?;
        let filled = |t: Signal<String>| Some(t.get().trim().to_owned()).filter(|t| !t.is_empty());
        Ok(DocumentDraftDto {
            doc_type: kind,
            reason: (kind == DocumentType::Adjustment).then_some(reason),
            supplier_name: filled(self.supplier).filter(|_| costs),
            reference: filled(self.reference).filter(|_| costs),
            note: filled(self.note),
            lines,
        })
    }

    fn submit(self) {
        if untracked(|| self.busy.get() || self.lines.with(Vec::is_empty)) {
            return;
        }
        let draft = match untracked(|| self.draft()) {
            Ok(draft) => draft,
            Err(says) => {
                self.wrong(says);
                return;
            }
        };
        self.busy.set(true);
        // A label for each piece; one for what is weighed or measured.
        let came = if untracked(|| self.costs()) {
            draft
                .lines
                .iter()
                .map(|l| {
                    let whole = l.quantity.milli() / 1000;
                    let pieces = if l.quantity.milli() % 1000 == 0 { whole } else { 1 };
                    (l.variant_id, u32::try_from(pieces).unwrap_or(1).max(1))
                })
                .collect()
        } else {
            Vec::new()
        };
        spawn(async move {
            let answer = self
                .till
                .ask(move |s| async move { api::sale::inventory_post_document(&s, draft).await })
                .await;
            batch(|| {
                self.busy.set(false);
                match answer {
                    Ok(doc) => {
                        self.came.set(came);
                        self.posted.set(Some(doc.document_no));
                        self.problem.set(None);
                        self.lines.set(Vec::new());
                        for text in [self.supplier, self.reference, self.note] {
                            text.set(String::new());
                        }
                    }
                    Err(e) => self.wrong(describe(&e)),
                }
            });
            self.field.focus();
        });
    }
}

/// Room for the details beside the goods.
fn wide() -> bool {
    window().width.0 >= 1000.0
}

pub fn post(store: Till, tabs: impl IntoElement) -> impl IntoElement {
    let p = Post {
        till: store,
        owner: Owner::current(),
        kind: signal(DocumentType::Receipt),
        reason: signal(AdjustReason::Damage),
        lines: signal(Vec::new()),
        code: signal(String::new()),
        found: signal(Vec::new()),
        supplier: signal(String::new()),
        suppliers: signal(Vec::new()),
        reference: signal(String::new()),
        note: signal(String::new()),
        problem: signal(None),
        posted: signal(None),
        came: signal(Vec::new()),
        busy: signal(false),
        field: element_ref(),
    };
    spawn(async move {
        let known = store
            .ask(|s| async move { api::sale::stock_suppliers(&s).await })
            .await;
        p.suppliers.try_set(known.unwrap_or_default());
    });
    store.take_scans(move |code| p.look_up(&code));
    store.guard(move || p.lines.with(|l| !l.is_empty()));
    ui::page(
        Command::Stock.mark(),
        || t!("common.stock"),
        tabs,
        view()
            .flex_1()
            .min_h(px(0.0))
            .style_when(wide, |s| s.flex_row())
            .child(
                ui::scroller().flex_1().child(
                    view()
                        .gap_4()
                        .px(ui::edge)
                        .py_4()
                        .child(kinds(p))
                        .child(finder(p))
                        .child(goods(p))
                        .child(when(|| !wide(), move || about(p))),
                ),
            )
            .child(when(wide, move || {
                view().w(px(340.0)).flex_row().child(ui::upright_rule()).child(
                    ui::scroller()
                        .flex_1()
                        .child(view().px(ui::edge).py_5().child(about(p))),
                )
            })),
    )
}

fn kinds(p: Post) -> impl IntoElement {
    let name = || t!("stock.what_are_you_doing");
    let choose = move |k| {
        batch(|| {
            p.kind.set(k);
            p.posted.set(None);
            p.problem.set(None);
        });
    };
    when(crate::ui::phone, move || {
        ui::choice(
            name,
            || {
                words::DOCUMENTS
                    .iter()
                    .map(|k| (k.as_str().to_owned(), kind_name(*k)))
                    .collect()
            },
            move || p.kind.get().as_str().to_owned(),
            move |v| {
                if let Some(k) = words::DOCUMENTS.into_iter().find(|k| k.as_str() == v) {
                    choose(k);
                }
            },
        )
    })
    .otherwise(move || {
        let items = words::DOCUMENTS
            .into_iter()
            .map(|k| (k, Box::new(move || kind_name(k)) as Box<dyn Fn() -> String>))
            .collect();
        ui::segmented(move || p.kind.get(), items, choose)
    })
}

/// Scan, code or name, and what a name found.
fn finder(p: Post) -> impl IntoElement {
    view()
        .gap_2()
        .child(camera::beside(
            ui::text_input(|| t!("common.scan_or_type_a_code"), Holds::Search, p.code)
                .placeholder(|| t!("stock.scan_or_type_a_code_sku_or"))
                .auto_focus(!ui::touch())
                .known_as(&p.field)
                .flex_1()
                .on_submit(move |text: &str| p.look_up(text)),
        ))
        .child(dynamic(move || {
            let hits = p.found.get();
            (!hits.is_empty()).then(|| {
                ui::card()
                    .px_3()
                    .py_1()
                    .children(hits.into_iter().map(|hit| {
                        let says = words::joined([
                            words::item(&hit.name, &hit.label),
                            hit.sku.clone().unwrap_or_default(),
                        ]);
                        ui::link(says, move || p.add(&hit))
                    }))
                    .into_element()
            })
        }))
}

fn goods(p: Post) -> impl IntoElement {
    let some = computed(move || p.lines.with(|l| !l.is_empty()));
    let ids = computed(move || p.lines.with(|l| l.iter().map(|l| l.id).collect::<Vec<_>>()));
    when(
        move || some.get(),
        move || {
            view()
                .role(AccessibilityRole::Group)
                .label(|| SharedString::from(t!("common.lines")))
                .child(each(
                    move || ids.get(),
                    |id| *id,
                    move |id: ReadSignal<VariantId>, _| line(p, id.get_untracked()),
                ))
        },
    )
    .otherwise(|| {
        ui::empty(
            icons::SCAN_BARCODE,
            || t!("stock.scan_an_item_to_add_it"),
            || t!("stock.scan_it_again_to_count_one_more"),
        )
    })
}

fn line(p: Post, id: VariantId) -> impl IntoElement {
    let read = move |f: fn(&Line) -> &String| {
        p.lines.with(|l| {
            l.iter()
                .find(|l| l.id == id)
                .map(|l| f(l).clone())
                .unwrap_or_default()
        })
    };
    let write = move |f: &dyn Fn(&mut Line)| {
        p.lines.update(|l| {
            if let Some(line) = l.iter_mut().find(|l| l.id == id) {
                f(line);
            }
        });
    };
    let name = untracked(|| read(|l| &l.name));
    let signed = computed(move || p.signed());
    let (asks, costs, gone) = (name.clone(), name.clone(), name.clone());
    ui::row()
        .flex_wrap()
        .gap_3()
        .py_2()
        .border_b_1()
        .border_color(move || theme().border)
        .child(ui::strong(name).flex_1().min_w(px(160.0)))
        .child(dynamic(move || {
            // Only a correction takes away.
            let holds = if signed.get() {
                Holds::Change
            } else {
                Holds::Quantity
            };
            let asks = asks.clone();
            let field = ui::told_box(
                move || t!("stock.quantity_name", name = asks),
                holds,
                move || read(|l| &l.quantity),
                move |next| write(&|l| l.quantity.clone_from(&next)),
            );
            Some(field.w(px(100.0)).into_element())
        }))
        .child(when(
            move || p.costs(),
            move || {
                let costs = costs.clone();
                ui::told_box(
                    move || t!("stock.unit_cost_name", name = costs),
                    p.till.amounts(),
                    move || read(|l| &l.cost),
                    move |next| write(&|l| l.cost.clone_from(&next)),
                )
                .placeholder(|| t!("stock.unit_cost_optional"))
                .w(px(150.0))
            },
        ))
        .child(ui::tool_button(
            icons::X,
            move || t!("stock.remove_name", name = gone),
            move || p.lines.update(|l| l.retain(|l| l.id != id)),
        ))
}

/// Why, from whom, and the button that posts it.
fn about(p: Post) -> impl IntoElement {
    let needs_note =
        move || p.kind.get() == DocumentType::Adjustment && p.reason.get() == AdjustReason::Other;
    let note_name = move || {
        if needs_note() {
            t!("common.note")
        } else {
            t!("common.note_optional")
        }
    };
    view()
        .gap_4()
        .child(when(
            move || p.kind.get() == DocumentType::Adjustment,
            move || {
                view()
                    .gap_1()
                    .child(ui::field(
                        || t!("common.reason"),
                        ui::none,
                        ui::none,
                        ui::choice(
                            || t!("common.reason"),
                            || {
                                words::ADJUST_REASONS
                                    .iter()
                                    .map(|r| {
                                        let name = if *r == AdjustReason::Other {
                                            t!("stock.other_note_required")
                                        } else {
                                            words::stored_adjust_reason(r.as_str())
                                        };
                                        (r.as_str().to_owned(), name)
                                    })
                                    .collect()
                            },
                            move || p.reason.get().as_str().to_owned(),
                            move |v| {
                                if let Some(r) = words::ADJUST_REASONS.into_iter().find(|r| r.as_str() == v) {
                                    p.reason.set(r);
                                }
                            },
                        ),
                    ))
                    .child(ui::caption(move || effect_of(p.reason.get())))
            },
        ))
        .child(when(
            move || p.kind.get() == DocumentType::WriteOff,
            || ui::muted(|| t!("stock.takes_the_quantity_out_of_damaged")),
        ))
        .child(when(
            move || p.costs(),
            move || {
                view()
                    .gap_4()
                    .child(dynamic(move || {
                        let all = p.suppliers.get();
                        (!all.is_empty()).then(|| ui::usual(p.supplier, all).into_element())
                    }))
                    .child(ui::field(
                        || t!("stock.supplier_optional"),
                        ui::none,
                        ui::none,
                        ui::text_input(|| t!("stock.supplier_optional"), Holds::Name(200), p.supplier),
                    ))
                    .child(ui::field(
                        || t!("common.reference_optional"),
                        ui::none,
                        ui::none,
                        ui::text_input(|| t!("common.reference_optional"), Holds::Words(200), p.reference)
                            .placeholder(|| t!("stock.delivery_note_or_invoice")),
                    ))
            },
        ))
        .child(ui::field(
            note_name,
            ui::none,
            ui::none,
            ui::text_input(note_name, Holds::Words(200), p.note),
        ))
        .child(dynamic(move || {
            p.problem
                .get()
                .map(|says| ui::banner(Tone::Danger, says).into_element())
        }))
        .child(dynamic(move || {
            p.posted.get().map(|number| {
                ui::banner(
                    Tone::Good,
                    t!("stock.posted_number_stock_is_updated", number = number),
                )
                .into_element()
            })
        }))
        .child(when(
            move || p.posted.with(Option::is_some) && p.came.with(|c| !c.is_empty()),
            move || {
                ui::icon_button(
                    Kind::Secondary,
                    icons::TAG,
                    || t!("labels.labels_for_these_goods"),
                    move || {
                        p.till.go(Screen::Labels {
                            of: p.came.get_untracked(),
                            back: Return::Stock,
                        });
                    },
                )
            },
        ))
        .child(
            ui::button(Kind::Primary, move || post_name(p.kind.get()), move || p.submit())
                .min_h(ui::tall_height())
                .disabled(move || p.busy.get() || p.lines.with(Vec::is_empty)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_corrections_take_a_sign() {
        assert_eq!(quantity("2.5", false), Some(Quantity::from_milli(2500)));
        assert_eq!(quantity("-2", false), None);
        assert_eq!(quantity("0", false), None);
        assert_eq!(quantity("-2", true), Some(Quantity::from_milli(-2000)));
        assert_eq!(quantity("−0.5", true), Some(Quantity::from_milli(-500)));
        assert_eq!(quantity("+3", true), Some(Quantity::from_milli(3000)));
        assert_eq!(quantity("", true), None);
    }
}
