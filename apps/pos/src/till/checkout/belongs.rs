//! A barcode nobody knows, on something the shop has: another maker's code, a new design, or a
//! carton. Once the product is chosen, the barcode is kept with it and the item goes on the bill.

use super::cart::{cart, new_scan};
use crate::till::errors::describe;
use crate::till::finder::finder;
use crate::till::{money, words};
use crate::ui::{self, Kind, Slot, Tone, Width};
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::access::Permission;
use pos_domain::{ApprovalId, ApprovalScope};
use pos_runtime::api;
use pos_runtime::dto::{CatalogHitDto, ScanSourceDto};

pub fn dialog(code: String) -> impl IntoElement {
    let c = cart();
    let chosen = signal(None::<CatalogHitDto>);
    let many = signal("1".to_owned());
    let problem = signal(None::<String>);
    let busy = signal(false);
    let shown = code.clone();
    let field = element_ref();
    let save = move || {
        let Some(hit) = chosen.get_untracked() else {
            return;
        };
        let Some(pack) = many
            .with_untracked(|m| money::typed_quantity(m))
            .filter(|q| !q.is_zero())
        else {
            problem.set(Some(t!("checkout.type_how_many_are_in_it")));
            return;
        };
        let name = words::item(&hit.name, &hit.label);
        let raw = code.clone();
        let keep = move |approval: Option<ApprovalId>| {
            busy.set(true);
            let (product, variant) = (hit.product_id, hit.variant_id);
            let (name, code) = (name.clone(), raw.clone());
            c.till.start(async move {
                let barcode = code.clone();
                let kept = c
                    .till
                    .ask(move |s| async move {
                        api::sale::product_add_scanned_barcode(
                            &s,
                            product,
                            variant,
                            barcode,
                            Some(pack),
                            approval,
                        )
                        .await
                    })
                    .await;
                busy.set(false);
                match kept {
                    Ok(_) => {
                        c.close();
                        c.till
                            .notices
                            .done(t!("checkout.barcode_added_to_name", name = name));
                        // What was scanned is in somebody's hands: on the bill with it.
                        c.submit(code, new_scan(), ScanSourceDto::Manual);
                    }
                    Err(e) => problem.set(Some(describe(&e))),
                }
            });
        };
        if untracked(|| c.till.manages()) {
            keep(None);
            return;
        }
        let scope = ApprovalScope {
            permission: Permission::BarcodeCreateFromScan,
            entity_id: code.clone(),
            max_ppm: None,
        };
        c.till.request(scope, move |token| {
            if token.is_some() {
                keep(token);
            }
        });
    };
    ui::modal(
        || t!("checkout.which_product_is_it"),
        Width::Small,
        move || c.close(),
        view()
            .gap_4()
            .child(ui::body(move || {
                t!("checkout.barcode_code_will_find_it", code = shown.clone())
            }))
            .child(dynamic(move || {
                problem.get().map(|p| ui::banner(Tone::Danger, p).into_element())
            }))
            .child(
                when(
                    move || chosen.with(Option::is_none),
                    move || {
                        finder(
                            c.till,
                            || t!("checkout.find_the_product"),
                            field,
                            true,
                            move |hit| {
                                batch(|| {
                                    problem.set(None);
                                    chosen.set(Some(hit));
                                });
                            },
                        )
                    },
                )
                .otherwise(move || {
                    let hit = computed(move || chosen.get());
                    let read = move |f: fn(&CatalogHitDto) -> String| {
                        hit.with(|h| h.as_ref().map(f).unwrap_or_default())
                    };
                    view()
                        .gap_4()
                        .child(
                            ui::row()
                                .gap_3()
                                .p_3()
                                .rounded(px(16.0))
                                .bg(move || theme().secondary)
                                .children(
                                    untracked(|| hit.get())
                                        .map(|h| ui::picture(move || h.look, Slot::Medium)),
                                )
                                .child(
                                    ui::strong(move || read(|h| words::item(&h.name, &h.label)))
                                        .flex_1()
                                        .number_of_lines(2),
                                )
                                .child(ui::button(
                                    Kind::Ghost,
                                    || t!("checkout.another_one"),
                                    move || chosen.set(None),
                                )),
                        )
                        .child(ui::field(
                            || t!("checkout.how_many_are_in_it"),
                            || Some(t!("checkout.more_than_one_for_a_pack")),
                            ui::none,
                            ui::number_text(|| t!("checkout.how_many_are_in_it"), many)
                                .select_text_on_focus(true)
                                .auto_focus(true)
                                .w(px(140.0)),
                        ))
                }),
            )
            .child(ui::dialog_actions(
                move || c.close(),
                ui::button(
                    Kind::Primary,
                    move || {
                        if c.till.manages() {
                            t!("checkout.add_the_barcode")
                        } else {
                            t!("checkout.ask_a_manager")
                        }
                    },
                    save,
                )
                .disabled(move || busy.get() || chosen.with(Option::is_none)),
            )),
    )
}
