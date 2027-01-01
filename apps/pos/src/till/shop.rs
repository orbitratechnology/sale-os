//! What suits each kind of shop: how its checkout is laid out, what a product's tile says, what is at
//! hand, its first categories, the sizes it sells in, and the colour it starts with. One profile per
//! kind, so that a kitchen and a pharmacy are not served the same screen. Everything in it can be
//! changed afterwards.

use super::checkout::layout::Layout;
use crate::ui::{Faces, Size};
use nsh_core::prelude::*;
use pos_domain::catalog::{Glyph, Look};

/// What a shop can be, in the order it is asked. The runtime keeps the same words.
pub const SHOPS: [&str; 13] = [
    "restaurant",
    "cafe",
    "bakery",
    "grocery",
    "supermarket",
    "fashion",
    "beauty",
    "pharmacy",
    "electronics",
    "hardware",
    "books",
    "services",
    "other",
];

/// Something that is done with the whole sale, kept in sight where this kind of shop needs it often.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    Discount,
    Park,
    /// The sales that wait, or the tables.
    Waiting,
    Split,
    /// What was sold comes back, or is changed for something else.
    Return,
    Wholesale,
    Drawer,
}

/// A kind of shop.
#[derive(Debug, Clone, Copy)]
pub struct Profile {
    pub icon: Glyph,
    /// What the shop's colour is until its owner picks one.
    pub colour: &'static str,
    pub layout: Layout,
    /// A tile says the product's code, and how many there are.
    pub codes: bool,
    pub stock: bool,
    pub hand: [Hand; 4],
    /// The first categories, by their text.
    pub categories: &'static [(&'static str, Glyph)],
    /// The choices its products come in: the text of the name, and of the values.
    pub options: &'static [(&'static str, &'static str)],
}

const SIZES: (&str, &str) = ("shops.size", "shops.sizes_letters");
const NUMBERS: (&str, &str) = ("shops.size", "shops.sizes_numbers");
const SHOES: (&str, &str) = ("shops.size", "shops.sizes_shoes");
const COLOUR: (&str, &str) = ("shops.colour", "shops.colours_common");
const CUPS: (&str, &str) = ("shops.size", "shops.sizes_cups");
const PORTIONS: (&str, &str) = ("shops.size", "shops.sizes_portions");

const fn laid(items: bool, faces: Faces, size: Size, side: bool) -> Layout {
    Layout {
        items,
        faces,
        size,
        side,
        left: false,
    }
}

/// The profile of a kind of shop; one that is not known has the plain one.
pub fn profile(kind: &str) -> Profile {
    use Hand::{Discount, Drawer, Park, Return, Split, Waiting, Wholesale};
    let plain = Profile {
        icon: Glyph::Goods,
        colour: "blue",
        layout: laid(true, Faces::Gallery, Size::Medium, false),
        codes: true,
        stock: true,
        hand: [Discount, Park, Waiting, Drawer],
        categories: &[],
        options: &[SIZES, COLOUR],
    };
    match kind {
        // Orders jump between starters, mains and drinks: the categories are always in sight, and a
        // dish is known by its picture.
        "restaurant" => Profile {
            icon: Glyph::Curry,
            colour: "orange",
            layout: laid(true, Faces::Gallery, Size::Medium, true),
            codes: false,
            stock: false,
            hand: [Waiting, Split, Discount, Park],
            categories: &[
                ("shops.starters", Glyph::GreenSalad),
                ("shops.rice_and_noodles", Glyph::Rice),
                ("shops.curries", Glyph::Curry),
                ("shops.grill", Glyph::Chicken),
                ("shops.desserts", Glyph::IceCream),
                ("shops.cold_drinks", Glyph::SoftDrink),
                ("shops.hot_drinks", Glyph::HotDrink),
            ],
            options: &[PORTIONS],
        },
        // Few things, sold all day, each in one press.
        "cafe" => Profile {
            icon: Glyph::HotDrink,
            colour: "amber",
            layout: laid(true, Faces::Tiles, Size::Large, false),
            codes: false,
            stock: false,
            hand: [Waiting, Split, Discount, Park],
            categories: &[
                ("shops.coffee", Glyph::HotDrink),
                ("shops.tea", Glyph::Tea),
                ("shops.cold_drinks", Glyph::SoftDrink),
                ("shops.cakes_and_pastries", Glyph::Cake),
                ("shops.sandwiches", Glyph::FastFood),
                ("shops.snacks", Glyph::Fries),
            ],
            options: &[CUPS],
        },
        "bakery" => Profile {
            icon: Glyph::Bread,
            colour: "amber",
            layout: laid(true, Faces::Gallery, Size::Large, false),
            codes: false,
            stock: true,
            hand: [Discount, Park, Waiting, Drawer],
            categories: &[
                ("shops.bread", Glyph::Bread),
                ("shops.buns_and_rolls", Glyph::Doughnut),
                ("shops.cakes", Glyph::Cake),
                ("shops.short_eats", Glyph::Pastry),
                ("shops.biscuits", Glyph::Biscuit),
                ("shops.cold_drinks", Glyph::SoftDrink),
            ],
            options: &[("shops.weight", "shops.weights_cakes")],
        },
        // A corner shop scans half of it and weighs or picks the rest.
        "grocery" => Profile {
            icon: Glyph::Vegetable,
            colour: "green",
            layout: laid(true, Faces::Tiles, Size::Medium, true),
            codes: false,
            stock: true,
            hand: [Park, Waiting, Discount, Drawer],
            categories: GROCERIES,
            options: &[("shops.pack", "shops.packs_weight")],
        },
        // All of it is scanned: the bill has the room, and what has no barcode stands over it.
        "supermarket" => Profile {
            icon: Glyph::Grocery,
            colour: "blue",
            layout: laid(false, Faces::Tiles, Size::Medium, true),
            codes: false,
            stock: true,
            hand: [Park, Waiting, Discount, Return],
            categories: GROCERIES,
            options: &[("shops.pack", "shops.packs_weight")],
        },
        "fashion" => Profile {
            icon: Glyph::Dress,
            colour: "graphite",
            layout: laid(true, Faces::Gallery, Size::Large, false),
            codes: false,
            stock: true,
            hand: [Return, Discount, Park, Waiting],
            categories: &[
                ("shops.women", Glyph::Dress),
                ("shops.men", Glyph::Shirt),
                ("shops.children", Glyph::Baby),
                ("shops.shoes", Glyph::Shoes),
                ("shops.bags", Glyph::Purse),
                ("shops.jewellery", Glyph::Jewellery),
            ],
            options: &[SIZES, NUMBERS, SHOES, COLOUR],
        },
        // Many small things that look alike: more at once, under their kind.
        "beauty" => Profile {
            icon: Glyph::Beauty,
            colour: "rose",
            layout: laid(true, Faces::Compact, Size::Medium, true),
            codes: false,
            stock: true,
            hand: [Discount, Return, Park, Waiting],
            categories: &[
                ("shops.make_up", Glyph::Beauty),
                ("shops.skin_care", Glyph::Lotion),
                ("shops.hair_care", Glyph::Hair),
                ("shops.perfume", Glyph::Gift),
                ("shops.soap_and_bath", Glyph::Soap),
                ("shops.nails", Glyph::NailPolish),
            ],
            options: &[
                ("shops.shade", "shops.shades"),
                ("shops.contents", "shops.contents_ml"),
            ],
        },
        // Names and strengths matter, and pictures do not.
        "pharmacy" => Profile {
            icon: Glyph::Medicine,
            colour: "teal",
            layout: laid(true, Faces::List, Size::Medium, true),
            codes: true,
            stock: true,
            hand: [Park, Waiting, Return, Discount],
            categories: &[
                ("shops.medicine", Glyph::Medicine),
                ("shops.vitamins", Glyph::Citrus),
                ("shops.first_aid", Glyph::FirstAid),
                ("shops.baby_care", Glyph::Baby),
                ("shops.skin_care", Glyph::Lotion),
            ],
            options: &[
                ("shops.strength", "shops.strengths"),
                ("shops.pack", "shops.packs_tablets"),
            ],
        },
        "electronics" => Profile {
            icon: Glyph::Phone,
            colour: "indigo",
            layout: laid(true, Faces::Gallery, Size::Medium, true),
            codes: true,
            stock: true,
            hand: [Discount, Return, Wholesale, Park],
            categories: &[
                ("shops.phones", Glyph::Phone),
                ("shops.computers", Glyph::Computer),
                ("shops.cables_and_chargers", Glyph::Power),
                ("shops.sound", Glyph::Audio),
                ("shops.batteries", Glyph::Battery),
            ],
            options: &[("shops.memory", "shops.memories"), COLOUR],
        },
        // Found by its name or its number, often a whole box of it.
        "hardware" => Profile {
            icon: Glyph::Tool,
            colour: "orange",
            layout: laid(true, Faces::List, Size::Medium, true),
            codes: true,
            stock: true,
            hand: [Wholesale, Discount, Park, Waiting],
            categories: &[
                ("shops.tools", Glyph::Tool),
                ("shops.screws_and_nails", Glyph::Bolt),
                ("shops.paint", Glyph::Paint),
                ("shops.electrical", Glyph::Light),
                ("shops.plumbing", Glyph::Bucket),
                ("shops.garden", Glyph::Plant),
            ],
            options: &[
                ("shops.length", "shops.lengths"),
                ("shops.size", "shops.sizes_pipes"),
            ],
        },
        "books" => Profile {
            icon: Glyph::Book,
            colour: "violet",
            layout: laid(true, Faces::Compact, Size::Medium, true),
            codes: false,
            stock: true,
            hand: [Discount, Wholesale, Return, Park],
            categories: &[
                ("shops.books", Glyph::Book),
                ("shops.exercise_books", Glyph::Paper),
                ("shops.pens_and_pencils", Glyph::Pen),
                ("shops.art", Glyph::Paint),
                ("shops.toys_and_games", Glyph::Toy),
                ("shops.gifts", Glyph::Gift),
            ],
            options: &[COLOUR],
        },
        // What is done, by its name, and the few things that are sold beside it.
        "services" => Profile {
            icon: Glyph::Service,
            colour: "plum",
            layout: laid(true, Faces::Compact, Size::Large, false),
            codes: false,
            stock: false,
            hand: [Discount, Park, Waiting, Return],
            categories: &[
                ("shops.hair", Glyph::Hair),
                ("shops.nails", Glyph::NailPolish),
                ("shops.face_and_skin", Glyph::Beauty),
                ("shops.repairs", Glyph::Repair),
                ("shops.products_to_take_home", Glyph::Lotion),
            ],
            options: &[("shops.duration", "shops.durations")],
        },
        _ => plain,
    }
}

const GROCERIES: &[(&str, Glyph)] = &[
    ("shops.vegetables", Glyph::Vegetable),
    ("shops.fruit", Glyph::Fruit),
    ("shops.rice_and_grains", Glyph::Rice),
    ("shops.spices", Glyph::Spice),
    ("shops.milk_and_eggs", Glyph::Milk),
    ("shops.meat_and_fish", Glyph::Meat),
    ("shops.bread", Glyph::Bread),
    ("shops.snacks", Glyph::Fries),
    ("shops.cold_drinks", Glyph::SoftDrink),
    ("shops.cleaning", Glyph::Cleaning),
    ("shops.soap_and_bath", Glyph::Soap),
];

pub fn shop_name(kind: &str) -> String {
    match kind {
        "restaurant" => t!("setup.shop_restaurant"),
        "cafe" => t!("setup.shop_cafe"),
        "bakery" => t!("setup.shop_bakery"),
        "grocery" => t!("setup.shop_grocery"),
        "supermarket" => t!("setup.shop_supermarket"),
        "fashion" => t!("setup.shop_fashion"),
        "beauty" => t!("setup.shop_beauty"),
        "pharmacy" => t!("setup.shop_pharmacy"),
        "electronics" => t!("setup.shop_electronics"),
        "hardware" => t!("setup.shop_hardware"),
        "books" => t!("setup.shop_books"),
        "services" => t!("setup.shop_services"),
        _ => t!("setup.shop_other"),
    }
}

/// The picture of a kind of shop.
pub fn shop_look(kind: &str) -> Look {
    let icon = profile(kind).icon;
    Look {
        icon,
        colour: icon.tint(),
        photo: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::till::usual;
    use std::collections::HashSet;

    /// These texts are asked for by name, so the compiler does not miss one.
    #[test]
    fn every_kind_of_shop_has_its_words_in_every_language() {
        for file in ["en", "si", "ta"] {
            let path = format!("{}/locales/{file}.json", env!("CARGO_MANIFEST_DIR"));
            let all: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            let says = |key: &str| {
                let (group, name) = key.split_once('.').unwrap();
                all[group][name]
                    .as_str()
                    .unwrap_or_else(|| panic!("{file}: {key}"))
                    .to_owned()
            };
            for kind in SHOPS {
                let of = profile(kind);
                let names: HashSet<String> = of.categories.iter().map(|(key, _)| says(key)).collect();
                assert_eq!(names.len(), of.categories.len(), "{file} {kind}: two of a name");
                for (name, values) in of.options {
                    assert!(!says(name).is_empty());
                    assert!(says(values).split(',').count() > 1, "{file} {values}");
                }
            }
            for key in [
                usual::GIVEN_UP,
                usual::NO_SALE,
                usual::DISCOUNT,
                usual::PRICE,
                usual::PAID_OUT,
                usual::PAID_IN,
            ]
            .concat()
            {
                says(key);
            }
        }
    }

    #[test]
    fn what_is_at_hand_is_there_once() {
        for kind in SHOPS {
            let hand = profile(kind).hand;
            for (i, one) in hand.iter().enumerate() {
                assert!(!hand[..i].contains(one), "{kind}: {one:?} twice");
            }
        }
    }
}
