//! Rows of records: a table with columns where there is room for them, two-line rows on a phone.
//! Only what is in view is made, whatever the number of rows.

use super::icons::{self, quiet_icon};
use super::picture::{Slot, mark, picture};
use super::surface::{banner, loading, row, state};
use super::tokens::{self, Tone};
use super::touch::touch;
use super::typography::{caption, figure, strong, toned};
use nsh_base::data_table::DataTableAlign;
use nsh_base::{
    DataTableCell, DataTableClasses, DataTablePress, DataTableRange, DataTableRows, DataTableSelection,
    data_table, theme,
};
use nsh_core::element::Renderer;
use nsh_core::prelude::*;
use pos_domain::catalog::{Look, Tint};
use std::rc::Rc;

/// What stands before a row's name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mark {
    Product(Look),
    Icon(ImageAsset, Tint),
}

impl Mark {
    pub fn show(self, slot: Slot) -> View {
        match self {
            Mark::Product(look) => picture(move || look, slot),
            Mark::Icon(src, tint) => mark(src, tint, slot),
        }
    }
}

type OnMark<T> = Rc<(Box<dyn Fn(&T)>, Box<dyn Fn(&T) -> String>)>;
type Stand<T> = Rc<dyn Fn(&T) -> Mark>;
type Say<T> = Rc<dyn Fn(&T) -> String>;
type Mean<T> = Rc<dyn Fn(&T) -> Tone>;
type Open<T> = Rc<dyn Fn(&T)>;

/// One column of a table: its title and what it says of a row.
pub struct Column<T> {
    title: Rc<dyn Fn() -> String>,
    text: Say<T>,
    tone: Option<Mean<T>>,
    signed: bool,
    leads: bool,
    person: bool,
    mark: Option<Stand<T>>,
    /// What a press on the mark does, and its name.
    on_mark: Option<OnMark<T>>,
    width: f32,
    grow: f32,
    end: bool,
    shown: Rc<dyn Fn() -> bool>,
}

impl<T> Clone for Column<T> {
    fn clone(&self) -> Self {
        Self {
            title: self.title.clone(),
            text: self.text.clone(),
            tone: self.tone.clone(),
            signed: self.signed,
            leads: self.leads,
            person: self.person,
            mark: self.mark.clone(),
            on_mark: self.on_mark.clone(),
            width: self.width,
            grow: self.grow,
            end: self.end,
            shown: self.shown.clone(),
        }
    }
}

pub fn column<T>(
    title: impl Fn() -> String + 'static,
    width: f32,
    text: impl Fn(&T) -> String + 'static,
) -> Column<T> {
    Column {
        title: Rc::new(title),
        text: Rc::new(text),
        tone: None,
        signed: false,
        leads: false,
        person: false,
        mark: None,
        on_mark: None,
        width,
        grow: 0.0,
        end: false,
        shown: Rc::new(|| true),
    }
}

impl<T> Column<T> {
    /// Takes a share of the width that is left.
    #[must_use]
    pub fn grow(mut self) -> Self {
        self.grow = 1.0;
        self
    }

    /// A column of figures: they line up at the right.
    #[must_use]
    pub fn figures(mut self) -> Self {
        self.end = true;
        self
    }

    /// What the row's text means.
    #[must_use]
    pub fn tone(mut self, tone: impl Fn(&T) -> Tone + 'static) -> Self {
        self.tone = Some(Rc::new(tone));
        self
    }

    /// The text is a state: its sign stands before it. What is as it should be is said quietly.
    #[must_use]
    pub fn state(mut self, tone: impl Fn(&T) -> Tone + 'static) -> Self {
        self.signed = true;
        self.tone(tone)
    }

    /// What the eye looks for in a row: its name, or what it comes to.
    #[must_use]
    pub fn leads(mut self) -> Self {
        self.leads = true;
        self
    }

    /// The text is someone's name: their initials stand before it.
    #[must_use]
    pub fn person(mut self) -> Self {
        self.person = true;
        self
    }

    /// What stands before the text: a product's picture, or an icon.
    #[must_use]
    pub fn marked(mut self, mark: impl Fn(&T) -> Mark + 'static) -> Self {
        self.mark = Some(Rc::new(mark));
        self
    }

    /// A press on the mark does something of its own; `name` says what.
    #[must_use]
    pub fn on_mark(mut self, act: impl Fn(&T) + 'static, name: impl Fn(&T) -> String + 'static) -> Self {
        self.on_mark = Some(Rc::new((Box::new(act), Box::new(name))));
        self
    }

    #[must_use]
    pub fn only_when(mut self, shown: impl Fn() -> bool + 'static) -> Self {
        self.shown = Rc::new(shown);
        self
    }
}

/// A row on a phone.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Brief {
    pub mark: Option<Mark>,
    pub title: String,
    pub detail: String,
    pub value: String,
    /// A word about its state, in its tone.
    pub state: Option<(Tone, String)>,
}

/// What a table needs next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Rows around this one, which are not held.
    Around(usize),
    /// The rows after the last one held.
    More,
}

/// The rows a table holds, of all there are. Who fills it answers its [`Need`]s.
pub struct Rows<T: 'static> {
    held: Signal<Vec<T>>,
    start: Signal<usize>,
    /// `None` before the first answer.
    total: Signal<Option<usize>>,
    more: Signal<bool>,
    busy: Signal<bool>,
    problem: Signal<Option<String>>,
    needs: Stored<Rc<dyn Fn(Need)>>,
}

impl<T> Clone for Rows<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Rows<T> {}

impl<T: Clone + PartialEq + 'static> Default for Rows<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone + PartialEq + 'static> Rows<T> {
    pub fn new() -> Self {
        Self {
            held: signal(Vec::new()),
            start: signal(0),
            total: signal(None),
            more: signal(false),
            busy: signal(false),
            problem: signal(None),
            needs: stored(Rc::new(|_| {})),
        }
    }

    pub fn on_need(self, needs: impl Fn(Need) + 'static) {
        self.needs.with(|n| *n = Rc::new(needs));
    }

    /// All rows there are.
    pub fn all(self, rows: Vec<T>) {
        let total = rows.len();
        self.window(0, rows, total);
    }

    /// The rows from `start` on, of `total`.
    pub fn window(self, start: usize, rows: Vec<T>, total: usize) {
        batch(|| {
            self.held.set(rows);
            self.start.set(start);
            self.total.set(Some(total));
            self.more.set(false);
            self.busy.set(false);
            self.problem.set(None);
        });
    }

    /// One page more, or the first with `first`; `more` when there are rows after it.
    pub fn page(self, first: bool, rows: Vec<T>, more: bool) {
        batch(|| {
            self.held.update(|held| {
                if first {
                    held.clear();
                }
                held.extend(rows);
            });
            self.start.set(0);
            self.total.set(Some(self.held.with_untracked(Vec::len)));
            self.more.set(more);
            self.busy.set(false);
            self.problem.set(None);
        });
    }

    pub fn asking(self) {
        self.busy.set(true);
    }

    pub fn failed(self, why: String) {
        batch(|| {
            self.busy.set(false);
            self.problem.set(Some(why));
        });
    }

    /// How many there are: those counted, or those read so far.
    pub fn total(self) -> Option<usize> {
        self.total.get()
    }

    /// Whether one of the rows at hand is such a one.
    pub fn any(self, such: impl Fn(&T) -> bool) -> bool {
        self.held.with(|rows| rows.iter().any(such))
    }

    /// Why the last question had no answer.
    pub fn problem(self) -> Option<String> {
        self.problem.get()
    }

    pub fn has_more(self) -> bool {
        self.more.get()
    }

    pub fn at<R>(self, index: usize, f: impl FnOnce(&T) -> R) -> Option<R> {
        let start = self.start.get();
        self.held
            .with(|rows| index.checked_sub(start).and_then(|i| rows.get(i)).map(f))
    }

    /// Asks for the rows after the last one held, once.
    pub(super) fn next(self) {
        if untracked(|| self.more.get() && !self.busy.get()) {
            self.need(Need::More);
        }
    }

    fn need(self, need: Need) {
        let needs = self.needs.with(|n| n.clone());
        needs(need);
    }

    /// Asks for rows when `first..end` are not all held.
    fn seen(self, first: usize, end: usize) {
        let (start, held, total) = untracked(|| {
            (
                self.start.get(),
                self.held.with(Vec::len),
                self.total.get().unwrap_or(0),
            )
        });
        if first < start || end.min(total) > start + held {
            self.need(Need::Around(first));
        }
    }
}

/// How a table looks at `rows`.
pub struct Table<T: 'static> {
    name: Rc<dyn Fn() -> String>,
    rows: Rows<T>,
    columns: Vec<Column<T>>,
    brief: Rc<dyn Fn(&T) -> Brief>,
    empty: Rc<dyn Fn() -> AnyElement>,
    open: Option<Open<T>>,
    escape: Rc<dyn Fn()>,
    /// The width there is, once it is laid out.
    room: Signal<Option<Points>>,
}

/// A table of `rows`; `name` is what a screen reader calls it.
pub fn table<T: Clone + PartialEq + 'static>(
    name: impl Fn() -> String + 'static,
    rows: Rows<T>,
    columns: Vec<Column<T>>,
    brief: impl Fn(&T) -> Brief + 'static,
) -> Table<T> {
    Table {
        name: Rc::new(name),
        rows,
        columns,
        brief: Rc::new(brief),
        empty: Rc::new(|| view().into_element()),
        open: None,
        escape: Rc::new(|| {}),
        room: signal(None),
    }
}

impl<T: Clone + PartialEq + 'static> Table<T> {
    /// What shows when there are no rows.
    #[must_use]
    pub fn empty<E: IntoElement>(mut self, empty: impl Fn() -> E + 'static) -> Self {
        self.empty = Rc::new(move || empty().into_element());
        self
    }

    /// A press or Enter opens a row.
    #[must_use]
    pub fn on_open(mut self, open: impl Fn(&T) + 'static) -> Self {
        self.open = Some(Rc::new(open));
        self
    }

    /// Escape lets go of the chosen row, which the table keeps to itself; this follows it.
    #[must_use]
    pub fn on_escape(mut self, back: impl Fn() + 'static) -> Self {
        self.escape = Rc::new(back);
        self
    }

    /// Not all columns fit: two lines a row instead, as on a phone.
    fn narrow(&self) -> bool {
        let wanted: f32 = self.columns.iter().filter(|c| (c.shown)()).map(|c| c.width).sum();
        // The table stands 8 points in at both sides.
        tokens::phone() || self.room.get().is_some_and(|room| room.0 < wanted + 16.0)
    }

    pub fn show(self) -> View {
        let (rows, room) = (self.rows, self.room);
        let this = Rc::new(self);
        let (wide, tight) = (this.clone(), this.clone());
        super::surface::card()
            .flex_1()
            .min_h(px(0.0))
            .mx(super::surface::edge)
            .mb(super::surface::edge)
            .overflow_hidden()
            .on_layout(move |at: &Bounds<Points>| room.set(Some(at.size.width)))
            .child(dynamic(move || {
                rows.problem
                    .get()
                    .map(|p| view().p_4().child(banner(Tone::Danger, p)).into_element())
            }))
            .child(
                when(
                    move || rows.total.with(Option::is_none),
                    move || when(move || rows.problem.with(Option::is_none), loading),
                )
                .otherwise(move || {
                    let (wide, tight, empty) = (wide.clone(), tight.clone(), wide.empty.clone());
                    when(move || rows.total.get() == Some(0), move || empty()).otherwise(move || {
                        let (wide, tight, fits) = (wide.clone(), tight.clone(), wide.clone());
                        when(move || fits.narrow(), move || tight.lines()).otherwise(move || wide.columns())
                    })
                }),
            )
    }

    fn columns(&self) -> impl IntoElement + use<T> {
        let (rows, columns) = (self.rows, self.columns.clone());
        let name = self.name.clone();
        let opens = self.open.is_some();
        let open = self.open.clone();
        let press = move |row: usize| {
            if let Some(open) = &open
                && let Some(item) = untracked(|| rows.at(row, T::clone))
            {
                open(&item);
            }
        };
        let activate = press.clone();
        let escape = self.escape.clone();
        let heads = columns.clone();
        let mut classes = DataTableClasses::default();
        classes.header = Some("border-b border-border".into());
        classes.header_cell = Some("px-3 text-xs font-semibold text-muted-foreground".into());
        classes.cell = Some("px-3 text-foreground tabular-nums".into());
        classes.row = Some("border-b border-border/60".into());
        classes.row_hover = Some("bg-accent".into());
        classes.row_selected = Some("bg-selected".into());
        classes.resize_handle = Some("bg-transparent group-hover:bg-border".into());
        // The cells' own padding brings their text in line with the page's.
        let table = data_table()
            .flex_1()
            .accessibility_label(move || Some(SharedString::from(name())))
            .columns(move || {
                heads
                    .iter()
                    .enumerate()
                    .map(|(i, c)| head(rows, i, c))
                    .collect::<Vec<_>>()
            })
            .data(move || {
                rows.held.with(|held| {
                    let mut data = DataTableRows::new(held.len());
                    for (i, c) in columns.iter().enumerate() {
                        data = data.texts(&i.to_string(), held.iter().map(|r| (c.text)(r)));
                    }
                    data
                })
            })
            .data_start(move || count(rows.start.get()))
            .row_count(move || rows.total.get().map(count))
            .row_height(untracked(|| px(if touch() { 64.0 } else { 56.0 })))
            .header_height(Some(px(44.0)))
            .column_selectable(false)
            .row_selectable(true)
            .movable_columns(false)
            .loop_selection(false)
            .has_more(move || rows.more.get())
            .loading(move || rows.busy.get())
            .classes(classes)
            .on_load_more(move || rows.need(Need::More))
            .on_visible_rows_change(move |r: &DataTableRange| rows.seen(r.start as usize, r.end as usize))
            .on_row_press(move |e: &DataTablePress| press(e.row as usize))
            .on_row_activate(move |row: &u32| activate(*row as usize))
            .on_selection_change(move |chosen: &Option<DataTableSelection>| {
                if chosen.is_none() {
                    escape();
                }
            })
            .style_when(opens, |s| s.cursor(Cursor::Pointer));
        view().flex_1().min_h(px(0.0)).px_2().child(table)
    }

    fn lines(&self) -> impl IntoElement + use<T> {
        let (rows, brief, open, name) = (
            self.rows,
            self.brief.clone(),
            self.open.clone(),
            self.name.clone(),
        );
        list(
            move || rows.total.get().unwrap_or(0),
            move |at| {
                let brief = brief.clone();
                let shown = computed(move || rows.at(at.index(), |r| brief(r)).unwrap_or_default());
                let open = open.clone();
                let act = open.clone();
                nsh_base::button()
                    .on_press(move || {
                        if let Some(open) = &act
                            && let Some(item) = untracked(|| rows.at(at.index(), T::clone))
                        {
                            open(&item);
                        }
                    })
                    .disabled(open.is_none())
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .min_h(px(68.0))
                    .border_b_1()
                    .border_color(move || theme().border)
                    .active(|s| s.bg(tokens::selected))
                    .focus_visible(|s| s.bg(tokens::selected))
                    .child(dynamic(move || {
                        shown.with(|b| b.mark).map(|m| untracked(|| m.show(Slot::Medium)))
                    }))
                    .child(brief_text(shown))
                    .child(brief_value(shown))
                    .children(open.is_some().then(|| quiet_icon(icons::CHEVRON_RIGHT)))
            },
        )
        .estimated_item_size(px(68.0))
        .on_viewable_items_change(move |items: &nsh_core::element::ViewableItems| {
            let seen = items.indices();
            rows.seen(*seen.start(), *seen.end() + 1);
        })
        .on_load_more(move || rows.next())
        .label(move || SharedString::from(name()))
        .flex_1()
    }
}

/// A mark in a table's row, which may be a button of its own.
fn pressed<T: Clone + PartialEq + 'static>(
    rows: Rows<T>,
    at: usize,
    m: Mark,
    acts: Option<OnMark<T>>,
) -> AnyElement {
    let shown = m.show(Slot::Small);
    let Some(acts) = acts else {
        return shown.into_element();
    };
    let name = acts.clone();
    super::button::frameless(move || {
        if let Some(row) = untracked(|| rows.at(at, T::clone)) {
            (acts.0)(&row);
        }
    })
    .accessibility_label(move || rows.at(at, |r| SharedString::from((name.1)(r))))
    .min_w(tokens::snug_height)
    .min_h(tokens::snug_height)
    .items_center()
    .justify_center()
    .child(shown)
    .into_element()
}

fn brief_text(of: Memo<Brief>) -> View {
    view()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(2.0))
        .child(strong(move || of.with(|b| b.title.clone())).number_of_lines(1))
        .child(when(
            move || of.with(|b| !b.detail.is_empty()),
            move || caption(move || of.with(|b| b.detail.clone())).number_of_lines(1),
        ))
}

fn brief_value(of: Memo<Brief>) -> View {
    view()
        .items_end()
        .gap(px(2.0))
        .child(figure(move || of.with(|b| b.value.clone())))
        .child(dynamic(move || {
            of.with(|b| b.state.clone()).map(|(tone, says)| state(tone, says))
        }))
}

/// Few rows, all of them, as a card in a page that scrolls: columns where there is room, two lines
/// on a phone. `last` is set apart as the total.
pub fn short_table<T: 'static>(
    name: impl Fn() -> String + 'static,
    items: Vec<T>,
    columns: Vec<Column<T>>,
    brief: impl Fn(&T) -> Brief + 'static,
    total: bool,
) -> View {
    let items = Rc::new(items);
    let columns = Rc::new(columns);
    let brief = Rc::new(brief);
    let last = items.len().saturating_sub(1);
    let cell = |c: &Column<T>, stands: Option<View>, words: Text| {
        let words = words.number_of_lines(1).flex_1();
        let words = if c.end { words.text_right() } else { words };
        let cell = row().gap_3().px_2().children(stands).child(words);
        if c.grow > 0.0 {
            cell.flex_1().min_w(px(c.width))
        } else {
            cell.w(px(c.width))
        }
    };
    let tight = items.clone();
    // The width there is, once it is laid out.
    let room = signal(None::<Points>);
    let wanted = {
        let columns = columns.clone();
        // With the card's own padding.
        move || -> f32 {
            let widths = columns.iter().filter(|c| (c.shown)()).map(|c| c.width);
            widths.sum::<f32>() + 24.0
        }
    };
    let narrow = computed(move || tokens::phone() || room.get().is_some_and(|r| r.0 < wanted()));
    super::surface::card()
        .px_3()
        .py_2()
        .role(AccessibilityRole::Group)
        .label(move || SharedString::from(name()))
        .on_layout(move |at: &Bounds<Points>| room.set(Some(at.size.width)))
        .child(
            when(narrow, move || {
                lines(String::new, tight.iter().map(|r| brief(r)).collect())
            })
            .otherwise(move || {
                let shown: Vec<_> = columns.iter().filter(|c| (c.shown)()).cloned().collect();
                let heads = shown.clone();
                view()
                    .child(
                        row()
                            .min_h(px(40.0))
                            .border_b_1()
                            .border_color(move || theme().border)
                            .children(heads.iter().map(|c| cell(c, None, caption((c.title)())))),
                    )
                    .children(items.iter().enumerate().map(|(i, r)| {
                        let sum = total && i == last;
                        row()
                            .min_h(px(52.0))
                            .style_when(i < last, |s| {
                                s.border_b_1().border_color(move || theme().border.opacity(0.6))
                            })
                            .children(shown.iter().map(|c| {
                                let says = (c.text)(r);
                                let words = if c.end {
                                    figure(says)
                                } else {
                                    super::typography::body(says)
                                };
                                let stands = c.mark.as_ref().map(|m| m(r).show(Slot::Small));
                                let words = match &c.tone {
                                    Some(tone) => {
                                        let tone = tone(r);
                                        words.text_color(move || tone.ink())
                                    }
                                    None => words,
                                };
                                cell(
                                    c,
                                    stands,
                                    if sum || c.leads {
                                        words.font_weight(FontWeight::SEMIBOLD)
                                    } else {
                                        words
                                    },
                                )
                            }))
                    }))
            }),
        )
}

/// A few rows inside something else, such as a sale's items. Their details may take more lines.
pub fn lines(name: impl Fn() -> String + 'static, items: Vec<Brief>) -> View {
    let last = items.len().saturating_sub(1);
    view()
        .role(AccessibilityRole::Group)
        .label(move || SharedString::from(name()))
        .children(items.into_iter().enumerate().map(move |(i, b)| {
            row()
                .items_start()
                .gap_3()
                .py_2()
                .style_when(i < last, |s| s.border_b_1().border_color(move || theme().border))
                .children(b.mark.map(|m| m.show(Slot::Medium)))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(strong(b.title))
                        .children((!b.detail.is_empty()).then(|| caption(b.detail))),
                )
                .child(
                    view()
                        .items_end()
                        .gap(px(2.0))
                        .children((!b.value.is_empty()).then(|| figure(b.value)))
                        .children(b.state.map(|(tone, says)| state(tone, says))),
                )
        }))
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn head<T: Clone + PartialEq + 'static>(rows: Rows<T>, i: usize, c: &Column<T>) -> nsh_base::DataTableColumn {
    let mut column = nsh_base::DataTableColumn::default();
    column.key = i.to_string().into();
    column.title = Some((c.title)().into());
    column.width = Some(px(c.width));
    column.min_width = Some(px(56.0));
    column.grow = (c.grow > 0.0).then_some(c.grow);
    column.hidden = !(c.shown)();
    column.resizable = Some(!untracked(touch));
    if c.end {
        column.align = DataTableAlign::End;
    }
    let (tone, stands, acts) = (c.tone.clone(), c.mark.clone(), c.on_mark.clone());
    let (end, signed, leads, person) = (c.end, c.signed, c.leads, c.person);
    if tone.is_some() || stands.is_some() || leads || person {
        column.render_cell = Some(Renderer::new(move |cell: &DataTableCell| {
            let at = cell.row as usize;
            let meant = tone
                .as_ref()
                .and_then(|t| untracked(|| rows.at(at, |r| t(r))))
                .unwrap_or_default();
            let words = if meant == Tone::Neutral && leads {
                strong(cell.text.clone())
            } else if meant == Tone::Neutral {
                super::body(cell.text.clone())
            } else {
                toned(meant, cell.text.clone())
            };
            let stands = stands.clone();
            // A photo that was just added shows although the row's words stay the same.
            let mark = computed(move || stands.as_ref().and_then(|m| rows.at(at, |r| m(r))));
            let acts = acts.clone();
            let who = cell.text.clone();
            row()
                .flex_1()
                .gap_3()
                .style_when(end, |s| s.justify_end())
                .children(
                    (person && !who.is_empty())
                        .then(|| super::initials(move || who.to_string(), Slot::Small)),
                )
                .child(dynamic(move || {
                    mark.get()
                        .map(|m| untracked(|| pressed(rows, at, m, acts.clone())))
                }))
                .child(if signed && meant != Tone::Neutral {
                    super::state(meant, cell.text.clone()).into_element()
                } else {
                    words
                        .number_of_lines(1)
                        .tabular_nums()
                        .flex_shrink(1.0)
                        .into_element()
                })
        }));
    }
    column
}
