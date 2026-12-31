//! How the checkout is laid out. The kind of shop decides, until someone chooses for this device:
//! a kitchen's tablet and a cash desk want different things from the same shop.

use super::cart::{Ask, Cart, cart};
use crate::ui::{self, Faces, Kind, Size, Width};
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use pos_domain::catalog::{Glyph, Look};

/// Where this device keeps the layout that was chosen for it.
const KEPT: &str = "checkout-layout";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// The items stand beside the bill. Without them everything is scanned, and the bill has the
    /// wide part of the window.
    pub items: bool,
    pub faces: Faces,
    pub size: Size,
    /// The categories stand in a column beside the items, not over them.
    pub side: bool,
    /// The bill is on the left, for a till that is used with the left hand or stands that way.
    pub left: bool,
}

/// What a shop can be, in the order it is asked. The runtime keeps the same words.
pub const SHOPS: [&str; 8] = [
    "restaurant",
    "cafe",
    "grocery",
    "fashion",
    "beauty",
    "hardware",
    "services",
    "other",
];

pub fn shop_name(kind: &str) -> String {
    match kind {
        "restaurant" => t!("setup.shop_restaurant"),
        "cafe" => t!("setup.shop_cafe"),
        "grocery" => t!("setup.shop_grocery"),
        "fashion" => t!("setup.shop_fashion"),
        "beauty" => t!("setup.shop_beauty"),
        "hardware" => t!("setup.shop_hardware"),
        "services" => t!("setup.shop_services"),
        _ => t!("setup.shop_other"),
    }
}

/// The picture of a kind of shop.
pub fn shop_look(kind: &str) -> Look {
    let icon = match kind {
        "restaurant" => Glyph::Curry,
        "cafe" => Glyph::HotDrink,
        "grocery" => Glyph::Vegetable,
        "fashion" => Glyph::Dress,
        "beauty" => Glyph::Beauty,
        "hardware" => Glyph::Tool,
        "services" => Glyph::Service,
        _ => Glyph::Goods,
    };
    Look {
        icon,
        colour: icon.tint(),
        photo: None,
    }
}

impl Layout {
    /// What suits a kind of shop.
    pub fn of_shop(kind: &str) -> Self {
        let gallery = Self {
            items: true,
            faces: Faces::Gallery,
            size: Size::Medium,
            side: false,
            left: false,
        };
        match kind {
            // Orders jump between starters, mains and drinks: the categories are always in sight.
            "restaurant" => Self {
                side: true,
                ..gallery
            },
            "cafe" => Self {
                faces: Faces::Tiles,
                size: Size::Large,
                ..gallery
            },
            // What is scanned needs no picture; Shift+F2 brings the fruit.
            "grocery" => Self {
                items: false,
                faces: Faces::Tiles,
                ..gallery
            },
            "fashion" => Self {
                size: Size::Large,
                ..gallery
            },
            "beauty" => Self {
                faces: Faces::Compact,
                ..gallery
            },
            "hardware" => Self {
                faces: Faces::List,
                side: true,
                ..gallery
            },
            "services" => Self {
                faces: Faces::Compact,
                size: Size::Large,
                ..gallery
            },
            _ => gallery,
        }
    }

    /// What this device kept.
    pub fn kept() -> Option<Self> {
        Self::read(&Storage::get_item(KEPT)?)
    }

    pub fn keep(layout: Option<Self>) {
        match layout {
            None => Storage::remove_item(KEPT),
            Some(layout) => {
                if let Err(e) = Storage::set_item(KEPT, layout.write()) {
                    tracing::warn!("the checkout's layout was not kept: {e}");
                }
            }
        }
    }

    fn write(self) -> String {
        let faces = match self.faces {
            Faces::Gallery => "gallery",
            Faces::Tiles => "tiles",
            Faces::Compact => "compact",
            Faces::List => "list",
        };
        let size = match self.size {
            Size::Small => "small",
            Size::Medium => "medium",
            Size::Large => "large",
        };
        format!(
            "{} {faces} {size} {} {}",
            if self.items { "items" } else { "scan" },
            if self.side { "side" } else { "top" },
            if self.left { "left" } else { "right" },
        )
    }

    /// Nothing when another version wrote something else.
    fn read(text: &str) -> Option<Self> {
        let mut words = text.split(' ');
        let layout = Self {
            items: match words.next()? {
                "items" => true,
                "scan" => false,
                _ => return None,
            },
            faces: match words.next()? {
                "gallery" => Faces::Gallery,
                "tiles" => Faces::Tiles,
                "compact" => Faces::Compact,
                "list" => Faces::List,
                _ => return None,
            },
            size: match words.next()? {
                "small" => Size::Small,
                "medium" => Size::Medium,
                "large" => Size::Large,
                _ => return None,
            },
            side: words.next()? == "side",
            left: words.next()? == "left",
        };
        Some(layout)
    }
}

/// The five layouts by name; the last one shows no items.
const LOOKS: [Option<Faces>; 5] = [
    Some(Faces::Gallery),
    Some(Faces::Tiles),
    Some(Faces::Compact),
    Some(Faces::List),
    None,
];

fn look_name(look: Option<Faces>) -> String {
    match look {
        Some(Faces::Gallery) => t!("layout.gallery"),
        Some(Faces::Tiles) => t!("layout.tiles"),
        Some(Faces::Compact) => t!("layout.compact"),
        Some(Faces::List) => t!("layout.list"),
        None => t!("layout.scan"),
    }
}

fn look_help(look: Option<Faces>) -> String {
    match look {
        Some(Faces::Gallery) => t!("layout.gallery_help"),
        Some(Faces::Tiles) => t!("layout.tiles_help"),
        Some(Faces::Compact) => t!("layout.compact_help"),
        Some(Faces::List) => t!("layout.list_help"),
        None => t!("layout.scan_help"),
    }
}

/// What kind of shop it is, by pictures. The checkout is laid out for it until a till is told
/// otherwise.
pub fn shops(
    kind: impl Fn() -> String + Copy + 'static,
    choose: impl Fn(&'static str) + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .gap_2()
        .role(AccessibilityRole::Radiogroup)
        .label(|| SharedString::from(t!("setup.kind_of_shop")))
        .children(SHOPS.map(|shop| {
            ui::look_card(
                shop_look(shop),
                move || shop_name(shop),
                computed(move || kind() == shop),
                move || choose(shop),
            )
        }))
}

/// Everything there is to choose. The checkout follows at once.
pub fn chooser(c: Cart) -> View {
    let now = computed(move || c.layout());
    let change = move |f: &dyn Fn(&mut Layout)| {
        let mut next = untracked(|| c.layout());
        f(&mut next);
        c.set_layout(Some(next));
    };
    let looks = view()
        .flex_row()
        .flex_wrap()
        .gap_3()
        .role(AccessibilityRole::Radiogroup)
        .label(|| SharedString::from(t!("layout.how_items_look")))
        .children(LOOKS.map(|look| {
            let on = computed(move || {
                let now = now.get();
                now.items.then_some(now.faces) == look
            });
            ui::picture_card(
                move || look_name(look),
                move || look_help(look),
                on,
                move || {
                    change(&|l| {
                        l.items = look.is_some();
                        l.faces = look.unwrap_or(l.faces);
                    });
                },
                dynamic(move || {
                    let now = now.get();
                    Some(ui::sketch(look, now.side, now.left).into_element())
                }),
            )
        }));
    view().gap_5().child(looks).child(ui::stack([
        ui::setting(
            || t!("layout.size"),
            || t!("layout.size_help"),
            ui::segmented(
                move || now.get().size,
                vec![
                    (Size::Small, Box::new(|| t!("layout.small"))),
                    (Size::Medium, Box::new(|| t!("layout.medium"))),
                    (Size::Large, Box::new(|| t!("layout.large"))),
                ],
                move |size| change(&|l| l.size = size),
            ),
        )
        .into_element(),
        ui::setting(
            || t!("common.categories"),
            || t!("layout.categories_help"),
            ui::segmented(
                move || now.get().side,
                vec![
                    (false, Box::new(|| t!("layout.on_top"))),
                    (true, Box::new(|| t!("layout.at_the_side"))),
                ],
                move |side| change(&|l| l.side = side),
            ),
        )
        .into_element(),
        ui::setting(
            || t!("layout.the_bill"),
            || t!("layout.the_bill_help"),
            ui::segmented(
                move || now.get().left,
                vec![
                    (true, Box::new(|| t!("layout.left"))),
                    (false, Box::new(|| t!("layout.right"))),
                ],
                move |left| change(&|l| l.left = left),
            ),
        )
        .into_element(),
    ]))
}

/// The same from the checkout itself, where the change can be seen behind it.
pub fn dialog() -> impl IntoElement {
    let c = cart();
    ui::modal(
        || t!("layout.checkout_layout"),
        Width::Large,
        move || c.close(),
        view()
            .gap_5()
            .child(ui::muted(|| t!("layout.this_device_only")))
            .child(chooser(c))
            .child(
                ui::row()
                    .justify_between()
                    .gap_2()
                    .child(as_the_shop(c))
                    .child(when(
                        move || c.till.manages(),
                        move || {
                            ui::button(
                                Kind::Secondary,
                                || t!("checkout.arrange_quick_items"),
                                move || c.ask(Ask::Arrange),
                            )
                        },
                    ))
                    .child(ui::spacer())
                    .child(ui::button(
                        Kind::Primary,
                        || t!("checkout.done"),
                        move || c.close(),
                    )),
            ),
    )
}

/// Back to what suits the kind of shop, while something else is chosen.
pub fn as_the_shop(c: Cart) -> impl IntoElement {
    when(
        move || c.own_layout(),
        move || {
            ui::button(
                Kind::Soft,
                move || {
                    t!(
                        "layout.back_to_the_shops",
                        shop = shop_name(&c.till.preferences().shop_kind)
                    )
                },
                move || c.set_layout(None),
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_is_kept_as_it_was_chosen() {
        for kind in SHOPS {
            for left in [false, true] {
                let layout = Layout {
                    left,
                    ..Layout::of_shop(kind)
                };
                assert_eq!(Layout::read(&layout.write()), Some(layout), "{kind}");
            }
        }
        assert_eq!(Layout::read("rows 3"), None);
        assert_eq!(Layout::read(""), None);
    }

    #[test]
    fn the_runtime_knows_every_kind_of_shop() {
        for kind in SHOPS {
            assert!(
                pos_application::settings::validate(
                    pos_application::settings::SHOP_KIND,
                    &serde_json::Value::from(kind)
                )
                .is_ok(),
                "{kind}"
            );
        }
    }
}
