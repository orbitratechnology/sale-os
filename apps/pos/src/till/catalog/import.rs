//! Products from a CSV file: choose it, check which column is what, see what will happen, then
//! import. Nothing changes before "Import"; leaving before that forgets the file.

use crate::till::errors::describe;
use crate::till::state::{Screen, Till, till};
use crate::ui::{self, Kind, Tone, icons};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::ImportJobId;
use pos_domain::catalog::import::{Column, ErrorKind, RowError};
use pos_runtime::api::imports;
use pos_runtime::dto::{
    ImportCommitDto, ImportPreviewDto, ImportProgressDto, ImportSummaryDto, MappingEntryDto, OnDuplicateDto,
};
use std::collections::BTreeMap;
use std::time::Duration;

const COLUMNS: [Column; 18] = [
    Column::Name,
    Column::Price,
    Column::Variant,
    Column::ParentSku,
    Column::Sku,
    Column::Barcode,
    Column::Cost,
    Column::Unit,
    Column::TaxCategory,
    Column::Category,
    Column::OnHand,
    Column::Shelf,
    Column::TrackStock,
    Column::LowStockThreshold,
    Column::ScanQuantity,
    Column::Status,
    Column::OtherName,
    Column::WholesalePrice,
];

fn needed(c: Column) -> bool {
    matches!(c, Column::Name | Column::Price)
}

fn column_name(c: Column) -> String {
    match c {
        Column::Name => t!("catalog.product_name"),
        Column::Price => t!("common.price"),
        Column::OtherName => t!("catalog.second_name"),
        Column::WholesalePrice => t!("catalog.wholesale_price"),
        Column::Variant => t!("catalog.variant"),
        Column::ParentSku => t!("catalog.parent_sku"),
        Column::Sku => t!("common.sku"),
        Column::Barcode => t!("common.barcode"),
        Column::Cost => t!("catalog.cost"),
        Column::Unit => t!("catalog.unit"),
        Column::TaxCategory => t!("catalog.tax_category"),
        Column::Category => t!("catalog.category"),
        Column::TrackStock => t!("catalog.track_stock"),
        Column::LowStockThreshold => t!("catalog.low_stock_alert"),
        Column::ScanQuantity => t!("catalog.units_per_scan"),
        Column::Status => t!("common.status"),
        Column::OnHand => t!("catalog.quantity_in_stock"),
        Column::Shelf => t!("catalog.shelf"),
    }
}

/// What is wrong with a row, and how to put it right.
fn fault(of: &RowError) -> String {
    use ErrorKind as E;
    let says = match &of.kind {
        E::UnterminatedQuote => t!("import.a_quote_is_left_open"),
        E::ColumnCount { expected, found } => {
            t!(
                "import.other_number_of_columns",
                found = found,
                expected = expected
            )
        }
        E::Required => t!("import.it_is_empty"),
        E::InvalidNumber { value } => t!("import.not_a_number", value = value),
        E::Negative => t!("import.below_zero"),
        E::TooManyDecimals { max } => t!("import.too_many_decimals", max = max),
        E::NotPositive => t!("import.more_than_zero"),
        E::FractionNotAllowed { unit } => t!("import.only_whole", unit = unit),
        E::UnknownUnit { value } => t!("import.no_such_unit", value = value),
        E::UnknownTaxCategory { value } | E::UnknownCategory { value } => {
            t!("import.none_called", value = value)
        }
        E::InvalidBoolean { value } => t!("import.yes_or_no", value = value),
        E::InvalidStatus { value } => t!("import.active_or_archived", value = value),
        E::TooLong { max } => t!("import.too_long", max = max),
        E::InvalidBarcode { value, .. } => t!("import.no_barcode", value = value),
        E::DuplicateBarcodeInFile { value, line } | E::DuplicateSkuInFile { value, line } => {
            t!("import.also_on_row", value = value, line = line)
        }
        E::BarcodeTaken { value, product } | E::SkuTaken { value, product } => {
            t!("import.belongs_to", value = value, product = product)
        }
        E::ProductExists { product } => t!("import.exists_already", product = product),
        E::AmbiguousMatch { products } => t!("import.fits_several", products = products),
        E::DiffersInGroup { line } => t!("import.differs_from_row", line = line),
        E::VariantRequired => t!("import.name_each_variant"),
        E::DuplicateVariant { value, line } => t!("import.also_on_row", value = value, line = line),
        E::GroupHasErrors => t!("import.another_row_is_wrong"),
        E::Product { .. } => t!("import.does_not_fit_together"),
    };
    match of.column {
        Some(c) => format!("{}: {says}", column_name(c)),
        None => says,
    }
}

fn column_help(c: Column) -> Option<String> {
    Some(match c {
        Column::Variant => t!("catalog.rows_with_the_same_name_or"),
        Column::ParentSku => t!("catalog.groups_rows_into_one_product_when"),
        Column::Barcode => t!("catalog.several_barcodes_may_be_separated_by"),
        Column::Unit => t!("catalog.ea_kg_g_l_ml_m"),
        Column::TaxCategory => t!("catalog.by_name_blank_the_default"),
        Column::Category => t!("catalog.by_name_a_new_one_is_made"),
        Column::TrackStock => t!("catalog.yes_or_no_blank_yes"),
        Column::Status => t!("catalog.rows_marked_archived_are_skipped"),
        Column::OnHand => t!("catalog.becomes_the_opening_stock"),
        Column::Shelf => t!("catalog.where_it_stands_in_the_shop"),
        _ => return None,
    })
}

const POLICIES: [(&str, OnDuplicateDto); 3] = [
    ("skip", OnDuplicateDto::Skip),
    ("update", OnDuplicateDto::Update),
    ("error", OnDuplicateDto::Error),
];

fn policy_name(id: &str) -> String {
    match id {
        "update" => t!("catalog.update_them"),
        "error" => t!("catalog.report_them_as_errors"),
        _ => t!("catalog.skip_them"),
    }
}

fn policy_help(id: &str) -> String {
    match id {
        "update" => t!("catalog.only_the_columns_in_the_file"),
        "error" => t!("catalog.nothing_that_already_exists_is_touched"),
        _ => t!("catalog.products_that_already_exist_are_left"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Choose,
    Columns,
    Check,
    Importing,
    Done,
}

#[derive(Clone, Copy)]
struct Import {
    till: Till,
    owner: Owner,
    step: Signal<Step>,
    file: Signal<Option<ImportPreviewDto>>,
    columns: Signal<BTreeMap<Column, u32>>,
    policy: Signal<String>,
    summary: Signal<Option<ImportSummaryDto>>,
    progress: Signal<Option<ImportProgressDto>>,
    result: Signal<Option<ImportCommitDto>>,
    problem: Signal<Option<String>>,
    busy: Signal<bool>,
}

impl Import {
    fn start(self, work: impl Future<Output = ()> + 'static) {
        self.owner.run(|| {
            spawn(work);
        });
    }

    fn job(self) -> Option<ImportJobId> {
        self.file.with_untracked(|f| f.as_ref().map(|f| f.job_id))
    }

    fn sum(self, f: impl Fn(&ImportSummaryDto) -> u32) -> u32 {
        self.summary.with(|s| s.as_ref().map_or(0, f))
    }

    fn left_out(self) -> u32 {
        self.sum(|s| s.error_rows + s.duplicate_rows + s.skipped_rows)
    }

    fn products(self) -> u32 {
        self.sum(|s| s.products_to_create + s.products_to_update)
    }

    fn choose(self) {
        self.asking();
        self.start(async move {
            let chosen = self
                .till
                .ask(|s| async move { imports::import_products_open(&s).await })
                .await;
            self.busy.set(false);
            match chosen {
                Ok(Some(file)) => batch(|| {
                    self.columns
                        .set(file.mapping.iter().map(|m| (m.column, m.index)).collect());
                    self.file.set(Some(file));
                    self.step.set(Step::Columns);
                }),
                Ok(None) => {}
                Err(e) => self.problem.set(Some(describe(&e))),
            }
        });
    }

    fn check(self) {
        let Some(job) = self.job() else { return };
        let columns = self.columns.with_untracked(|c| {
            c.iter()
                .map(|(column, index)| MappingEntryDto {
                    column: *column,
                    index: *index,
                })
                .collect::<Vec<_>>()
        });
        let policy = self.policy.with_untracked(|id| {
            POLICIES
                .into_iter()
                .find(|(known, _)| known == id)
                .map_or(OnDuplicateDto::Skip, |(_, p)| p)
        });
        self.asking();
        self.start(async move {
            let checked = self
                .till
                .ask(
                    move |s| async move { imports::import_products_validate(&s, job, columns, policy).await },
                )
                .await;
            self.busy.set(false);
            match checked {
                Ok(summary) => batch(|| {
                    self.summary.set(Some(summary));
                    self.step.set(Step::Check);
                }),
                Err(e) => self.problem.set(Some(describe(&e))),
            }
        });
    }

    fn import(self) {
        let Some(job) = self.job() else { return };
        batch(|| {
            self.problem.set(None);
            self.progress.set(None);
            self.step.set(Step::Importing);
        });
        // It goes on, and says how it went, when someone opens another screen meanwhile.
        self.till.start(async move {
            let outcome = self
                .till
                .ask(move |s| async move { imports::import_products_commit(&s, job).await })
                .await;
            let here = untracked(|| self.step.try_get()).is_some();
            match outcome {
                Ok(done) => {
                    self.till.notices.done(t!(
                        "catalog.imported_created_new_updated_updated",
                        created = done.products_created,
                        updated = done.products_updated
                    ));
                    if here {
                        self.result.set(Some(done));
                        self.step.set(Step::Done);
                    }
                }
                // Whole batches may be in; importing again finishes the rest.
                Err(e) if here => {
                    self.problem.set(Some(describe(&e)));
                    self.step.set(Step::Check);
                }
                Err(e) => self.till.report(&e),
            }
        });
    }

    fn report(self) {
        let Some(job) = self.job() else { return };
        self.start(async move {
            match self
                .till
                .ask(move |s| async move { imports::import_products_error_report(&s, job).await })
                .await
            {
                Ok(Some(file)) => self
                    .till
                    .notices
                    .done(t!("common.saved_file", file = file.file_name)),
                Ok(None) => {}
                Err(e) => self.till.report(&e),
            }
        });
    }

    fn asking(self) {
        batch(|| {
            self.busy.set(true);
            self.problem.set(None);
        });
    }
}

pub fn import() -> impl IntoElement {
    let store = till();
    let i = Import {
        till: store,
        owner: Owner::current(),
        step: signal(Step::Choose),
        file: signal(None),
        columns: signal(BTreeMap::new()),
        policy: signal("skip".to_owned()),
        summary: signal(None),
        progress: signal(None),
        result: signal(None),
        problem: signal(None),
        busy: signal(false),
    };
    // Which file is open, and whether it was imported, as the screen goes.
    let last = stored(None::<ImportJobId>);
    effect(move || {
        let open = matches!(i.step.get(), Step::Columns | Step::Check);
        let job = i.file.with(|f| f.as_ref().map(|f| f.job_id));
        last.with(|l| *l = job.filter(|_| open));
    });
    cleanup(move || {
        if let Some(job) = last.with(Option::take) {
            store.start(async move {
                if let Err(e) = store
                    .ask(move |s| async move { imports::import_products_cancel(&s, job).await })
                    .await
                {
                    tracing::warn!(code = e.code.as_str(), "an import was not closed");
                }
            });
        }
    });
    effect(move || {
        if i.step.get() != Step::Importing {
            return;
        }
        let Some(job) = i.job() else { return };
        set_interval(Duration::from_millis(400), move || {
            i.start(async move {
                if let Ok(p) = store
                    .ask(move |s| async move { imports::import_products_progress(&s, job).await })
                    .await
                {
                    i.progress.set(Some(p));
                }
            });
        });
    });
    ui::page_under(
        || t!("common.import_products"),
        || t!("catalog.back_to_products"),
        move || store.go(Screen::Products),
        view(),
        ui::scroller().flex_1().child(
            view()
                .w_full()
                .max_w(px(960.0))
                .px(ui::edge)
                .pt_4()
                .pb_8()
                .gap_4()
                .child(dynamic(move || {
                    i.problem
                        .get()
                        .map(|p| ui::banner(Tone::Danger, p).into_element())
                }))
                .child(dynamic(move || {
                    let step = i.step.get();
                    Some(untracked(|| match step {
                        Step::Choose => choose(i).into_element(),
                        Step::Columns => columns(i).into_element(),
                        Step::Check | Step::Importing => check(i, step == Step::Importing).into_element(),
                        Step::Done => done(i).into_element(),
                    }))
                })),
        ),
    )
}

fn choose(i: Import) -> impl IntoElement {
    ui::card()
        .p_5()
        .gap_4()
        .child(
            ui::row()
                .gap_3()
                .child(ui::logo(ui::Brand::Excel, 32.0))
                .child(ui::logo(ui::Brand::GoogleSheets, 32.0)),
        )
        .child(ui::body(|| t!("catalog.choose_a_spreadsheet_saved_as_a")))
        .child(ui::muted(|| t!("catalog.tip_export_your_products_first_reports")))
        .child(
            ui::row().child(
                ui::icon_button(
                    Kind::Primary,
                    icons::FILE_SPREADSHEET,
                    || t!("catalog.choose_file"),
                    move || i.choose(),
                )
                .disabled(move || i.busy.get()),
            ),
        )
}

/// What the file has in a column: its first few values.
fn sample(i: Import, at: usize) -> String {
    i.file.with(|f| {
        f.as_ref()
            .map(|f| {
                f.sample
                    .iter()
                    .filter_map(|r| r.get(at))
                    .map(|v| v.trim())
                    .filter(|v| !v.is_empty())
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    })
}

/// The file's columns that go nowhere, by their headings.
fn unused(i: Import) -> Vec<String> {
    i.file.with(|f| {
        let head = f.as_ref().map(|f| f.header.as_slice()).unwrap_or_default();
        i.columns.with(|used| {
            head.iter()
                .enumerate()
                .filter(|(n, h)| {
                    !h.trim().is_empty() && !used.values().any(|u| usize::try_from(*u) == Ok(*n))
                })
                .map(|(_, h)| h.trim().to_owned())
                .collect()
        })
    })
}

fn columns(i: Import) -> impl IntoElement {
    let (file, rows) = i.file.with_untracked(|f| {
        f.as_ref()
            .map(|f| (f.file_name.clone(), f.total_rows))
            .unwrap_or_default()
    });
    let missing = move || {
        COLUMNS
            .into_iter()
            .filter(|c| needed(*c) && i.columns.with(|m| !m.contains_key(c)))
            .map(|c| column_name(c).to_lowercase())
            .reduce(|a, b| t!("catalog.a_and_b", a = a, b = b))
    };
    let heads = move || {
        let mut out = vec![(String::new(), t!("catalog.not_in_the_file"))];
        i.file.with(|f| {
            let head = f.as_ref().map(|f| f.header.clone()).unwrap_or_default();
            out.extend(head.into_iter().enumerate().map(|(n, h)| {
                let name = if h.trim().is_empty() {
                    t!("catalog.column_n", n = n + 1)
                } else {
                    h
                };
                (n.to_string(), name)
            }));
        });
        out
    };
    view()
        .gap_4()
        .child(
            ui::card()
                .child(
                    view()
                        .p_4()
                        .gap_1()
                        .child(ui::heading(move || {
                            format!("{file} · {}", t!("catalog.n_rows", n = rows))
                        }))
                        .child(ui::muted(|| t!("catalog.matched_by_their_headings_choose_a"))),
                )
                .children(COLUMNS.map(move |c| {
                    let index = move || i.columns.with(|m| m.get(&c).copied());
                    ui::row()
                        .flex_wrap()
                        .gap_x_4()
                        .gap_y_2()
                        .px_4()
                        .py_2()
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(220.0))
                                .child(ui::strong(move || {
                                    if needed(c) {
                                        format!("{} {}", column_name(c), t!("catalog.required"))
                                    } else {
                                        column_name(c)
                                    }
                                }))
                                .child(dynamic(move || {
                                    column_help(c).map(|h| ui::caption(h).into_element())
                                })),
                        )
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(220.0))
                                .gap_1()
                                .child(ui::choice(
                                    move || column_name(c),
                                    heads,
                                    move || index().map(|n| n.to_string()).unwrap_or_default(),
                                    move |v| {
                                        i.columns.update(|m| match v.parse() {
                                            Ok(n) => {
                                                m.insert(c, n);
                                            }
                                            Err(_) => {
                                                m.remove(&c);
                                            }
                                        });
                                    },
                                ))
                                .child(
                                    ui::caption(move || {
                                        index().map(|n| sample(i, n as usize)).unwrap_or_default()
                                    })
                                    .number_of_lines(1),
                                ),
                        )
                })),
        )
        .child(dynamic(move || {
            let left = unused(i);
            (!left.is_empty()).then(|| {
                ui::banner(
                    Tone::Neutral,
                    t!("catalog.not_brought_in_columns", columns = left.join(", ")),
                )
                .into_element()
            })
        }))
        .child(ui::card().p_4().child(ui::field(
            || t!("catalog.products_that_already_exist_same_name"),
            move || Some(i.policy.with(|p| policy_help(p))),
            ui::none,
            ui::choice(
                || t!("catalog.products_that_already_exist_same_name"),
                || {
                    POLICIES
                        .iter()
                        .map(|(id, _)| ((*id).to_owned(), policy_name(id)))
                        .collect()
                },
                move || i.policy.get(),
                move |v| i.policy.set(v),
            ),
        )))
        .child(
            ui::row()
                .gap_3()
                .child(
                    ui::button(Kind::Primary, || t!("catalog.check_the_file"), move || i.check())
                        .disabled(move || i.busy.get() || missing().is_some()),
                )
                .child(dynamic(move || {
                    missing().map(|m| {
                        ui::muted(t!("catalog.choose_the_column_for_columns", columns = m)).into_element()
                    })
                })),
        )
}

fn count(name: fn() -> String, n: impl Fn() -> u32 + 'static) -> impl IntoElement {
    view()
        .gap(px(2.0))
        .child(ui::caption(name))
        .child(ui::sized(ui::figure(move || n().to_string()), 22.0).font_weight(FontWeight::BOLD))
}

fn check(i: Import, running: bool) -> impl IntoElement {
    let problems = i
        .summary
        .with_untracked(|s| s.as_ref().map(|s| s.problems.clone()).unwrap_or_default());
    let shown = problems.len();
    let left_out = untracked(|| i.left_out());
    view()
        .gap_4()
        .child(
            ui::card()
                .p_4()
                .gap_4()
                .child(ui::heading(|| t!("catalog.what_will_happen")))
                .child(
                    view()
                        .grid()
                        .grid_template_columns("repeat(auto-fill, minmax(140px, 1fr))")
                        .gap_4()
                        .child(count(
                            || t!("catalog.new_products"),
                            move || i.sum(|s| s.products_to_create),
                        ))
                        .child(count(
                            || t!("catalog.products_updated"),
                            move || i.sum(|s| s.products_to_update),
                        ))
                        .child(count(
                            || t!("catalog.rows_ready"),
                            move || i.sum(|s| s.valid_rows),
                        ))
                        .child(count(
                            || t!("catalog.rows_with_errors"),
                            move || i.sum(|s| s.error_rows),
                        ))
                        .child(count(
                            || t!("catalog.duplicates"),
                            move || i.sum(|s| s.duplicate_rows),
                        ))
                        .child(count(|| t!("catalog.skipped"), move || i.sum(|s| s.skipped_rows)))
                        .children((untracked(|| i.sum(|s| s.stock_rows)) > 0).then(|| {
                            count(|| t!("catalog.items_with_stock"), move || i.sum(|s| s.stock_rows))
                        })),
                )
                .children(also(i).into_iter().map(ui::muted))
                .child(if running {
                    working(i).into_element()
                } else {
                    ui::row()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            ui::button(
                                Kind::Primary,
                                move || t!("catalog.import_n_products", n = i.products()),
                                move || i.import(),
                            )
                            .disabled(move || i.sum(|s| s.valid_rows) == 0),
                        )
                        .child(ui::button(
                            Kind::Secondary,
                            || t!("catalog.change_columns"),
                            move || i.step.set(Step::Columns),
                        ))
                        .children((left_out > 0).then(|| save_report(i)))
                        .into_element()
                }),
        )
        .children((shown > 0).then(move || {
            ui::card()
                .child(
                    view()
                        .p_4()
                        .child(ui::heading(|| t!("catalog.rows_that_will_not_be_imported"))),
                )
                .children(problems.into_iter().map(|p| {
                    ui::row()
                        .items_start()
                        .gap_4()
                        .px_4()
                        .py_2()
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(ui::figure(p.line.to_string()).w(px(48.0)))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .children(p.errors.iter().map(|e| ui::body(fault(e)))),
                        )
                }))
                .children((left_out as usize > shown).then(|| {
                    view().p_4().child(ui::muted(move || {
                        t!("catalog.the_first_n_are_shown_the", n = shown)
                    }))
                }))
        }))
}

/// What an import does besides, in words: categories it makes, stock it leaves alone.
fn also(i: Import) -> Vec<String> {
    i.summary.with_untracked(|s| {
        let Some(s) = s else { return Vec::new() };
        let mut out = Vec::new();
        if !s.new_categories.is_empty() {
            out.push(t!(
                "catalog.new_categories_names",
                names = s.new_categories.join(", ")
            ));
        }
        if s.stock_kept > 0 {
            out.push(t!("catalog.stock_of_n_items_stays", n = s.stock_kept));
        }
        out
    })
}

fn save_report(i: Import) -> impl IntoElement {
    ui::icon_button(
        Kind::Ghost,
        icons::FILE_DOWN,
        || t!("catalog.save_error_report"),
        move || i.report(),
    )
}

/// The bar of a long import: rows done of all.
fn working(i: Import) -> impl IntoElement {
    let share = move || {
        i.progress.with(|p| {
            p.as_ref()
                .filter(|p| p.rows_total > 0)
                .map(|p| (p.rows_done, p.rows_total, p.rows_done * 100 / p.rows_total))
        })
    };
    view()
        .gap_2()
        .child(ui::progress(
            || t!("catalog.import_progress"),
            move || share().map_or(0, |s| s.2),
        ))
        .child(ui::body(move || match share() {
            Some((done, total, pct)) => {
                t!(
                    "catalog.done_of_total_rows_pct_percent",
                    done = done,
                    total = total,
                    pct = pct
                )
            }
            None => t!("catalog.starting"),
        }))
        .child(ui::muted(move || {
            t!("catalog.importing_n_products_500_at_a", n = i.products())
        }))
}

fn done(i: Import) -> impl IntoElement {
    ui::card()
        .p_5()
        .gap_4()
        .child(ui::heading(move || {
            let (created, updated) = i.result.with(|r| {
                r.as_ref()
                    .map(|r| (r.products_created, r.products_updated))
                    .unwrap_or_default()
            });
            t!(
                "catalog.imported_created_new_updated_updated",
                created = created,
                updated = updated
            )
        }))
        .children(
            i.result
                .with_untracked(|r| r.as_ref().map_or(0, |r| r.stock_set))
                .gt(&0)
                .then(|| {
                    ui::body(move || {
                        let n = i.result.with(|r| r.as_ref().map_or(0, |r| r.stock_set));
                        t!("catalog.stock_set_for_n_items", n = n)
                    })
                }),
        )
        .child(when(
            move || i.left_out() > 0,
            move || {
                ui::row()
                    .flex_wrap()
                    .gap_3()
                    .child(ui::body(move || {
                        t!("catalog.n_rows_were_not_imported", n = i.left_out())
                    }))
                    .child(save_report(i))
            },
        ))
        .child(ui::row().child(ui::button(
            Kind::Primary,
            || t!("catalog.back_to_products"),
            move || i.till.go(Screen::Products),
        )))
}
