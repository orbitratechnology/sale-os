//! Price labels (CAT-014): for new goods, goods without a barcode and changed prices. They go to
//! sticker sheets or a label printer as a PDF, or come out of the receipt printer.

use crate::till::errors::describe;
use crate::till::finder::finder;
use crate::till::receipts::failure;
use crate::till::state::{Return, Till, till};
use crate::till::words;
use crate::ui::{self, Kind, Slot, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::VariantId;
use pos_domain::catalog::Unit;
use pos_runtime::api::device::PrintedDto;
use pos_runtime::api::labels::{self, LabelItemDto, LabelOrderDto, LabelPaper};

/// As many as a delivery has of one thing.
const MOST_OF_ONE: u32 = 999;

/// What was chosen last, for the next labels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Kept {
    paper: Option<LabelPaper>,
    price: bool,
    other_name: bool,
    numbers: bool,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            paper: Some(LabelPaper::Sheet24),
            price: true,
            other_name: false,
            numbers: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Line {
    item: LabelItemDto,
    count: u32,
}

#[derive(Clone, Copy)]
struct Labels {
    till: Till,
    lines: Signal<Vec<Line>>,
    /// `None`: the receipt printer.
    paper: Signal<Option<LabelPaper>>,
    used: Signal<String>,
    price: Signal<bool>,
    other_name: Signal<bool>,
    numbers: Signal<bool>,
    busy: Signal<bool>,
    problem: Signal<Option<String>>,
    field: ElementRef,
}

impl Labels {
    /// Adds goods, or so many more labels for what is there already.
    fn add(self, of: Vec<(VariantId, u32)>) {
        if of.is_empty() {
            return;
        }
        let ids: Vec<VariantId> = of.iter().map(|(v, _)| *v).collect();
        self.till.start(async move {
            match self
                .till
                .ask(move |s| async move { labels::label_items(&s, ids).await })
                .await
            {
                Ok(items) => self.put(items, |id| {
                    of.iter().find(|(v, _)| *v == id).map_or(1, |(_, n)| *n)
                }),
                Err(e) => self.wrong(describe(&e)),
            }
        });
    }

    fn put(self, items: Vec<LabelItemDto>, count: impl Fn(VariantId) -> u32) {
        self.lines.update(|lines| {
            for item in items {
                let more = count(item.variant_id).clamp(1, MOST_OF_ONE);
                match lines.iter_mut().find(|l| l.item.variant_id == item.variant_id) {
                    Some(line) => {
                        line.count = (line.count + more).min(MOST_OF_ONE);
                        line.item = item;
                    }
                    None => lines.push(Line { item, count: more }),
                }
            }
        });
        self.problem.set(None);
    }

    fn without_barcode(self) {
        self.busy.set(true);
        spawn(async move {
            let found = self
                .till
                .ask(|s| async move { labels::label_items_without_barcode(&s).await })
                .await;
            self.busy.set(false);
            match found {
                Ok(items) if items.is_empty() => {
                    self.till.notices.done(t!("labels.everything_has_a_barcode"))
                }
                Ok(items) => {
                    let new: Vec<_> = self.lines.with_untracked(|lines| {
                        items
                            .into_iter()
                            .filter(|i| !lines.iter().any(|l| l.item.variant_id == i.variant_id))
                            .collect()
                    });
                    self.put(new, |_| 1);
                }
                Err(e) => self.wrong(describe(&e)),
            }
        });
    }

    fn wrong(self, says: String) {
        self.problem.set(Some(says));
    }

    fn all(self) -> u32 {
        self.lines.with(|l| l.iter().map(|l| l.count).sum())
    }

    fn order(self) -> LabelOrderDto {
        LabelOrderDto {
            items: self
                .lines
                .with(|l| l.iter().map(|l| (l.item.variant_id, l.count)).collect()),
            price: self.price.get(),
            other_name: self.other_name.get(),
            give_numbers: self.numbers.get() && self.till.manages(),
        }
    }

    /// Goods that would get no bars: their number is too long for these labels.
    fn too_long(self) -> usize {
        let Some(paper) = self.paper.get() else {
            return 0;
        };
        self.lines.with(|l| {
            l.iter()
                .filter(|l| l.item.barcode.as_deref().is_some_and(|b| !paper.takes(b)))
                .count()
        })
    }

    fn make(self) {
        if untracked(|| self.busy.get() || self.lines.with(Vec::is_empty)) {
            return;
        }
        let (order, paper) = untracked(|| (self.order(), self.paper.get()));
        let used = self.used.with_untracked(|u| u.trim().parse().unwrap_or(0));
        batch(|| {
            self.busy.set(true);
            self.problem.set(None);
        });
        self.till.start(async move {
            let done = match paper {
                Some(paper) => self
                    .till
                    .ask(move |s| async move { labels::labels_save(&s, order, paper, used).await })
                    .await
                    .map(|file| file.map(|f| t!("common.saved_file", file = f.file_name))),
                None => self
                    .till
                    .ask(move |s| async move { labels::labels_print(&s, order).await })
                    .await
                    .map(|how| match how {
                        PrintedDto::Printed => Some(t!("labels.printed")),
                        PrintedDto::Failed { why } => {
                            self.wrong(failure(Some(&why)));
                            None
                        }
                        PrintedDto::Uncertain => {
                            self.wrong(t!("labels.the_printer_did_not_say"));
                            None
                        }
                    }),
            };
            // The page may be closed by now.
            if untracked(|| self.busy.try_get()).is_none() {
                return;
            }
            self.busy.set(false);
            match done {
                Ok(Some(says)) => self.till.notices.done(says),
                Ok(None) => {}
                Err(e) => self.wrong(describe(&e)),
            }
            self.renew();
        });
    }

    /// What got a number shows it.
    fn renew(self) {
        let ids: Vec<VariantId> = self
            .lines
            .with_untracked(|l| l.iter().map(|l| l.item.variant_id).collect());
        spawn(async move {
            if let Ok(items) = self
                .till
                .ask(move |s| async move { labels::label_items(&s, ids).await })
                .await
            {
                self.lines.update(|lines| {
                    for item in items {
                        if let Some(line) = lines.iter_mut().find(|l| l.item.variant_id == item.variant_id) {
                            line.item = item;
                        }
                    }
                });
            }
        });
    }
}

pub fn labels(of: Vec<(VariantId, u32)>, back: Return) -> impl IntoElement {
    let store = till();
    let kept: Kept = store.recall();
    let l = Labels {
        till: store,
        lines: signal(Vec::new()),
        paper: signal(kept.paper),
        used: signal(String::new()),
        price: signal(kept.price),
        other_name: signal(kept.other_name),
        numbers: signal(kept.numbers),
        busy: signal(false),
        problem: signal(None),
        field: element_ref(),
    };
    effect(move || {
        store.remember(Kept {
            paper: l.paper.get(),
            price: l.price.get(),
            other_name: l.other_name.get(),
            numbers: l.numbers.get(),
        });
    });
    l.add(of);
    store.take_scans(move |code| {
        spawn(async move {
            let asked = code.clone();
            match store
                .ask(move |s| async move { pos_runtime::api::sale::catalog_lookup_code(&s, asked).await })
                .await
            {
                Ok(Some(hit)) => l.add(vec![(hit.variant_id, 1)]),
                Ok(None) => store.notices.problem(t!("catalog.no_products_match")),
                Err(e) => store.report(&e),
            }
        });
    });
    ui::page_under(
        || t!("labels.price_labels"),
        || t!("common.back"),
        move || store.go(back.screen()),
        view(),
        ui::scroller().flex_1().child(
            view()
                .w_full()
                .max_w(px(1180.0))
                .px(ui::edge)
                .pt_4()
                .pb_8()
                .gap_5()
                .style_when(ui::roomy, |s| s.flex_row().items_start())
                .child(goods(l))
                .child(paper(l)),
        ),
    )
}

/// What the labels are for, and how many of each.
fn goods(l: Labels) -> impl IntoElement {
    ui::card()
        .p_4()
        .gap_3()
        .style_when(ui::roomy, |s| s.flex_1().min_w(px(0.0)))
        .child(finder(
            l.till,
            || t!("labels.scan_or_find_what_to_label"),
            l.field,
            !ui::touch(),
            move |hit| {
                l.add(vec![(hit.variant_id, 1)]);
                l.field.focus();
            },
        ))
        .child(
            ui::row().child(
                ui::icon_button(
                    Kind::Soft,
                    icons::SCAN_BARCODE,
                    || t!("labels.add_everything_without_a_barcode"),
                    move || l.without_barcode(),
                )
                .disabled(move || l.busy.get()),
            ),
        )
        .child(
            when(
                move || l.lines.with(Vec::is_empty),
                || {
                    ui::empty(
                        icons::TAG,
                        || t!("labels.nothing_to_label_yet"),
                        || t!("labels.nothing_to_label_yet_help"),
                    )
                },
            )
            .otherwise(move || {
                view()
                    .role(AccessibilityRole::List)
                    .label(|| SharedString::from(t!("labels.price_labels")))
                    .child(each(
                        move || l.lines.get(),
                        |line| line.item.variant_id,
                        move |line, _| one(l, line),
                    ))
            }),
        )
}

fn one(l: Labels, line: ReadSignal<Line>) -> impl IntoElement {
    let id = line.with_untracked(|l| l.item.variant_id);
    let name = move || line.with(|l| words::item(&l.item.name, &l.item.label));
    let set = move |n: u32| {
        l.lines.update(|all| {
            if let Some(one) = all.iter_mut().find(|l| l.item.variant_id == id) {
                one.count = n.min(MOST_OF_ONE);
            }
        });
    };
    let count = move || line.with(|l| l.count);
    ui::row()
        .flex_wrap()
        .gap_x_3()
        .gap_y_2()
        .py_2()
        .min_h(px(60.0))
        .border_t_1()
        .border_color(move || theme().border)
        .child(ui::picture(move || line.with(|l| l.item.look), Slot::Small))
        .child(
            view()
                .flex_1()
                .min_w(px(150.0))
                .child(ui::strong(name).number_of_lines(1))
                .child(ui::caption(move || {
                    line.with(|line| match &line.item.barcode {
                        Some(code) => code.clone(),
                        None if l.numbers.get() && l.till.manages() => t!("labels.gets_a_barcode"),
                        None => t!("labels.no_barcode"),
                    })
                })),
        )
        .child(ui::figure(move || {
            line.with(|line| l.till.money(line.item.price))
        }))
        .child(
            ui::row()
                .gap_1()
                .child(
                    ui::tool_button(
                        icons::MINUS,
                        move || t!("labels.one_label_fewer_for_name", name = name()),
                        move || set(untracked(count).saturating_sub(1).max(1)),
                    )
                    .disabled(move || count() <= 1),
                )
                .child(
                    ui::told_box(
                        move || t!("labels.how_many_labels_for_name", name = name()),
                        true,
                        move || count().to_string(),
                        move |typed| {
                            if let Ok(n) = typed.trim().parse::<u32>() {
                                set(n);
                            } else if typed.trim().is_empty() {
                                set(0);
                            }
                        },
                    )
                    .keyboard_type(KeyboardType::Number)
                    .select_text_on_focus(true)
                    .text_right()
                    .tabular_nums()
                    .w(px(64.0)),
                )
                .child(ui::tool_button(
                    icons::PLUS,
                    move || t!("labels.one_label_more_for_name", name = name()),
                    move || set(untracked(count) + 1),
                ))
                .child(ui::tool_button(
                    icons::X,
                    move || t!("stock.remove_name", name = name()),
                    move || l.lines.update(|all| all.retain(|l| l.item.variant_id != id)),
                )),
        )
}

fn paper_name(paper: Option<LabelPaper>) -> String {
    let Some(paper) = paper else {
        return t!("labels.the_receipt_printer");
    };
    let (w, h) = paper.size();
    let mm = |tenths: u16| {
        if tenths.is_multiple_of(10) {
            (tenths / 10).to_string()
        } else {
            format!("{}.{}", tenths / 10, tenths % 10)
        }
    };
    let size = format!("{} × {} mm", mm(w), mm(h));
    if paper.is_sheet() {
        t!("labels.a4_sheet_of_n_size", n = paper.per_page(), size = size)
    } else {
        t!("labels.label_printer_size", size = size)
    }
}

/// What they look like, what they go on, and the button that makes them.
fn paper(l: Labels) -> impl IntoElement {
    let first = computed(move || l.lines.with(|all| all.first().map(|l| l.item.clone())));
    let sheet = computed(move || l.paper.get().filter(|p| p.is_sheet()));
    view()
        .gap_4()
        .style_when(ui::roomy, |s| s.w(px(400.0)).flex_shrink(0.0))
        .child(
            ui::card()
                .p_4()
                .gap_4()
                .child(when(
                    move || first.with(Option::is_some),
                    move || preview(l, first),
                ))
                .child(ui::field(
                    || t!("labels.printed_on"),
                    ui::none,
                    ui::none,
                    ui::choice(
                        || t!("labels.printed_on"),
                        || {
                            let mut all: Vec<(String, String)> = LabelPaper::ALL
                                .iter()
                                .map(|p| (format!("{p:?}"), paper_name(Some(*p))))
                                .collect();
                            all.push((String::new(), paper_name(None)));
                            all
                        },
                        move || l.paper.get().map(|p| format!("{p:?}")).unwrap_or_default(),
                        move |v| {
                            l.paper
                                .set(LabelPaper::ALL.into_iter().find(|p| format!("{p:?}") == v));
                        },
                    ),
                ))
                .child(when(
                    move || sheet.get().is_some(),
                    move || {
                        ui::field(
                            || t!("labels.labels_already_used"),
                            || Some(t!("labels.labels_already_used_help")),
                            ui::none,
                            ui::number_text(|| t!("labels.labels_already_used"), l.used)
                                .keyboard_type(KeyboardType::Number)
                                .placeholder(|| "0".to_owned())
                                .w(px(120.0)),
                        )
                    },
                ))
                .child(ui::toggle_row(
                    || t!("labels.with_the_price"),
                    || t!("labels.with_the_price_help"),
                    move || l.price.get(),
                    move |on| l.price.set(on),
                ))
                .child(when(
                    move || {
                        l.lines
                            .with(|all| all.iter().any(|l| l.item.other_name.is_some()))
                    },
                    move || {
                        ui::toggle_row(
                            || t!("labels.with_the_second_name"),
                            || t!("labels.with_the_second_name_help"),
                            move || l.other_name.get(),
                            move |on| l.other_name.set(on),
                        )
                    },
                ))
                .child(when(
                    move || {
                        l.till.manages() && l.lines.with(|all| all.iter().any(|l| l.item.barcode.is_none()))
                    },
                    move || {
                        ui::toggle_row(
                            || t!("labels.give_barcodes"),
                            || t!("labels.give_barcodes_help"),
                            move || l.numbers.get(),
                            move |on| l.numbers.set(on),
                        )
                    },
                )),
        )
        .child(dynamic(move || {
            let n = l.too_long();
            (n > 0).then(|| {
                ui::banner(Tone::Warning, t!("labels.too_long_for_these_labels", n = n)).into_element()
            })
        }))
        .child(dynamic(move || {
            l.problem
                .get()
                .map(|p| ui::banner(Tone::Danger, p).into_element())
        }))
        .child(
            ui::button(
                Kind::Primary,
                move || {
                    let n = l.all();
                    if l.paper.get().is_some() {
                        t!("labels.save_n_labels_as_pdf", n = n)
                    } else {
                        t!("labels.print_n_labels", n = n)
                    }
                },
                move || l.make(),
            )
            .min_h(ui::tall_height)
            .disabled(move || l.busy.get() || l.all() == 0),
        )
        .child(when(
            move || l.paper.get().is_some(),
            || ui::caption(|| t!("labels.print_at_full_size")),
        ))
}

/// The first label as it will look, large enough to read.
fn preview(l: Labels, first: Memo<Option<LabelItemDto>>) -> impl IntoElement {
    let read = move |f: fn(&LabelItemDto) -> String| {
        computed(move || first.with(|i| i.as_ref().map(f).unwrap_or_default()))
    };
    let name = read(|i| i.name.clone());
    let label = read(|i| i.label.clone());
    let other = read(|i| i.other_name.clone().unwrap_or_default());
    let per = read(|i| {
        if i.unit == Unit::Ea {
            String::new()
        } else {
            format!("/ {}", i.unit.code())
        }
    });
    let code = computed(move || first.with(|i| i.as_ref().and_then(|i| i.barcode.clone())));
    let bars = computed(move || {
        let numbers = l.numbers.get() && l.till.manages();
        // A number that is still to be given is shown as bars without digits.
        code.get()
            .map(|c| (c.clone(), c))
            .or_else(|| numbers.then(|| ("2900000000001".to_owned(), String::new())))
    });
    let ink = ui::ink;
    view()
        .accessible(true)
        .role(AccessibilityRole::Image)
        .label(|| SharedString::from(t!("labels.what_a_label_looks_like")))
        .p_4()
        .gap_1()
        .rounded(px(14.0))
        .bg(ui::paper)
        .border_1()
        .border_color(move || theme().border)
        .child(ui::strong(move || name.get()).text_color(ink).number_of_lines(2))
        .child(
            ui::row()
                .items_end()
                .gap_2()
                .child(
                    ui::caption(move || {
                        let other = if l.other_name.get() {
                            other.get()
                        } else {
                            String::new()
                        };
                        words::joined([label.get(), other])
                    })
                    .text_color(ink)
                    .flex_1()
                    .number_of_lines(1),
                )
                .child(when(
                    move || l.price.get(),
                    move || {
                        ui::row()
                            .items_end()
                            .gap_1()
                            .child(
                                ui::sized(
                                    ui::figure(move || {
                                        let price = first.with(|i| i.as_ref().map(|i| i.price));
                                        price
                                            .map(|p| format!("{} {}", l.till.price_mark(), l.till.money(p)))
                                            .unwrap_or_default()
                                    }),
                                    20.0,
                                )
                                .font_weight(FontWeight::BOLD)
                                .text_color(ink),
                            )
                            .child(ui::caption(move || per.get()).text_color(ink))
                    },
                )),
        )
        .child(dynamic(move || {
            let (drawn, says) = bars.get()?;
            Some(
                view()
                    .items_center()
                    .pt_1()
                    .gap_1()
                    .child(drawing(&drawn))
                    .child(ui::caption(says).text_color(ink))
                    .into_element(),
            )
        }))
}

/// The bars, one module two points wide.
fn drawing(code: &str) -> View {
    // Neighbours of one colour are one view.
    let mut runs: Vec<(bool, u16)> = Vec::new();
    for bar in labels::label_bars(code) {
        match runs.last_mut() {
            Some((same, n)) if *same == bar => *n += 1,
            _ => runs.push((bar, 1)),
        }
    }
    let wide = runs.iter().map(|(_, n)| f32::from(*n)).sum::<f32>();
    let module = if wide * 2.0 > 330.0 { 1.0 } else { 2.0 };
    view()
        .flex_row()
        .h(px(54.0))
        .overflow_hidden()
        .children(runs.into_iter().map(move |(bar, n)| {
            view()
                .w(px(f32::from(n) * module))
                .h_full()
                .style_when(move || bar, |s| s.bg(ui::ink))
        }))
}
