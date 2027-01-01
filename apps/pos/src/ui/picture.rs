//! What stands for a product wherever it is named: its photo, or the picture of its kind on its
//! colour. Also the same square for other kinds of things, such as a way to pay.

use super::icons::{glyph, icon};
use super::tokens;
use super::tokens::{tint_ink, tint_soft};
use nsh_core::element::{ImageSrc, ResizeMode};
use nsh_core::prelude::*;
use pos_domain::catalog::{Look, Photo, Tint};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

/// One of a few sizes, so that names line up wherever pictures stand before them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Beside a word: in a menu, on a button.
    Tiny,
    /// In a table's row.
    Small,
    /// In lists, and in a small item's tile.
    Medium,
    /// On the bill.
    Large,
    /// On the customer's screen.
    Broad,
    /// Where the picture itself is changed.
    Huge,
}

impl Slot {
    pub(super) fn side(self) -> f32 {
        match self {
            Slot::Tiny => 28.0,
            Slot::Small => 40.0,
            Slot::Medium => 48.0,
            Slot::Large => 60.0,
            Slot::Broad => 76.0,
            Slot::Huge => 132.0,
        }
    }

    /// Of an icon; a picture is larger.
    pub(super) fn icon(self) -> f32 {
        match self {
            Slot::Tiny => 16.0,
            Slot::Small => 20.0,
            Slot::Medium => 22.0,
            Slot::Large => 28.0,
            Slot::Broad => 34.0,
            Slot::Huge => 56.0,
        }
    }

    fn radius(self) -> f32 {
        match self {
            Slot::Tiny => 8.0,
            Slot::Small => 10.0,
            Slot::Medium => 12.0,
            Slot::Large | Slot::Broad => 14.0,
            Slot::Huge => 20.0,
        }
    }
}

/// How much of the height of its place a picture takes.
const FILLS: f32 = 0.7;

type Loading = Pin<Box<dyn Future<Output = Option<ImageSrc>>>>;

/// Photos kept in memory while the shop is open. Where nobody provides them, as on the web,
/// products show their icons.
#[derive(Clone, Copy)]
pub struct Photos {
    load: Stored<Rc<dyn Fn(Photo) -> Loading>>,
    kept: Stored<Kept>,
}

#[derive(Default)]
struct Kept {
    photos: HashMap<Photo, (u64, ImageSrc)>,
    clock: u64,
}

/// About 25 KB each: more than any screen shows at once, and few megabytes.
const MOST: usize = 400;

impl Kept {
    fn get(&mut self, photo: Photo) -> Option<ImageSrc> {
        self.clock += 1;
        let now = self.clock;
        self.photos.get_mut(&photo).map(|(used, src)| {
            *used = now;
            src.clone()
        })
    }

    fn put(&mut self, photo: Photo, src: ImageSrc) {
        self.clock += 1;
        // An older photo of the same product is not shown again.
        self.photos.retain(|p, _| p.product_id != photo.product_id);
        if self.photos.len() >= MOST
            && let Some(oldest) = self
                .photos
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(p, _)| *p)
        {
            self.photos.remove(&oldest);
        }
        self.photos.insert(photo, (self.clock, src));
    }
}

impl Photos {
    pub fn provide<F>(load: impl Fn(Photo) -> F + 'static)
    where
        F: Future<Output = Option<ImageSrc>> + 'static,
    {
        provide_context(Self {
            load: stored(Rc::new(move |photo| -> Loading { Box::pin(load(photo)) })),
            kept: stored(Kept::default()),
        });
    }

    /// The photo that `wanted` names, once it is here.
    fn follow(self, wanted: Memo<Option<Photo>>) -> nsh_core::element::LinkedSignal<Option<ImageSrc>> {
        let shown = nsh_core::element::linked_signal(move || self.kept.with(|k| k.get(wanted.get()?)));
        effect(move || {
            let Some(photo) = wanted.get().filter(|_| shown.get_untracked().is_none()) else {
                return;
            };
            let coming = self.load.with(|l| l.clone())(photo);
            spawn(async move {
                let Some(src) = coming.await else { return };
                self.kept.with(|k| k.put(photo, src.clone()));
                if wanted.get_untracked() == Some(photo) {
                    shown.set(Some(src));
                }
            });
        });
        shown
    }
}

/// The empty square. It is decoration: the name stands beside it.
fn square(slot: Slot, tint: impl Fn() -> Tint + Copy + 'static) -> View {
    view()
        .size(px(slot.side()))
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(slot.radius()))
        .bg(move || tint_soft(tint()))
        .accessibility_elements_hidden(true)
}

/// The picture of a product.
pub fn picture(look: impl Fn() -> Look + 'static, slot: Slot) -> View {
    let look = computed(look);
    portrait(look, photo_of(look), slot)
}

/// Follows the photo of what `look` names, where there is one.
fn photo_of(look: Memo<Look>) -> impl Fn() -> Option<ImageSrc> + Copy + 'static {
    let wanted = computed(move || look.with(|l| l.photo));
    let photo = use_context::<Photos>().map(|p| p.follow(wanted));
    move || photo.and_then(|p| p.get())
}

/// The same where the photo is at hand, such as one that was just taken.
pub fn portrait(look: Memo<Look>, photo: impl Fn() -> Option<ImageSrc> + 'static, slot: Slot) -> View {
    let side = slot.side();
    shown(
        square(slot, move || look.with(|l| l.colour)),
        look,
        photo,
        move || side * FILLS,
    )
}

/// The picture of a product as large as its place: `tall` high and as wide as there is room.
pub fn poster(look: impl Fn() -> Look + 'static, tall: impl Fn() -> f32 + Copy + 'static) -> View {
    let look = computed(look);
    let place = view()
        .h(move || px(tall()))
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(14.0))
        .bg(move || tint_soft(look.with(|l| l.colour)))
        .accessibility_elements_hidden(true);
    shown(place, look, photo_of(look), move || tall() * FILLS)
}

/// The photo over the whole of `place`, or the picture of its kind in the middle, `art` large.
fn shown(
    place: View,
    look: Memo<Look>,
    photo: impl Fn() -> Option<ImageSrc> + 'static,
    art: impl Fn() -> f32 + Copy + 'static,
) -> View {
    let photo = computed(photo);
    let of_its_kind = move || ImageSrc::from(glyph(look.with(|l| l.icon)));
    place.child(
        when(
            move || photo.with(Option::is_some),
            move || {
                image(move || photo.get().unwrap_or_else(of_its_kind))
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ResizeMode::Cover)
            },
        )
        .otherwise(move || {
            image(of_its_kind)
                .size(move || px(art()))
                .object_fit(ResizeMode::Contain)
        }),
    )
}

/// An icon on a colour of its own, for a kind of thing that is not a product.
pub fn mark(src: ImageAsset, tint: Tint, slot: Slot) -> View {
    square(slot, move || tint).child(icon(src, move || tint_ink(tint)).size(px(slot.icon())))
}

/// A person: the letters their name begins with, on a colour that stays theirs.
pub fn initials(name: impl Fn() -> String + 'static, slot: Slot) -> View {
    let name = computed(name);
    let tint = computed(move || name.with(|n| tint_of(n)));
    square(slot, move || tint.get()).rounded_full().child(
        super::sized(
            super::strong(move || name.with(|n| letters(n))),
            slot.icon() * 0.75,
        )
        .text_color(move || tint_ink(tint.get())),
    )
}

/// The shop: its letters on the colour of what matters most.
pub fn monogram(name: impl Fn() -> String + 'static) -> View {
    letters_on(name, tokens::primary, tokens::on_primary)
}

fn letters_on(
    name: impl Fn() -> String + 'static,
    ground: fn() -> AdaptiveColor,
    ink: fn() -> AdaptiveColor,
) -> View {
    view()
        .size(px(44.0))
        .items_center()
        .justify_center()
        .rounded(px(14.0))
        .bg(ground)
        .accessibility_elements_hidden(true)
        .child(
            super::sized(super::strong(move || letters(&name())), 17.0)
                .font_weight(FontWeight::BOLD)
                .text_color(ink),
        )
}

/// The shop's logo on white, which is what a logo is drawn for, as wide as it needs to be; its letters
/// while it has none. `high` is asked for again when it follows something. `on_colour`: it stands on the
/// shop's colour, where letters on that colour would not be seen.
pub fn shop_mark(
    logo: impl Fn() -> Option<String> + 'static,
    name: impl Fn() -> String + Copy + 'static,
    high: impl Fn() -> f32 + Copy + 'static,
    on_colour: bool,
) -> View {
    view().flex_row().flex_shrink(0.0).child(dynamic(move || {
        Some(match logo() {
            Some(logo) => view()
                .h(move || px(high()))
                .min_w(move || px(high()))
                .max_w(move || px(high() * 3.4))
                .p(move || px(high() * 0.1))
                .rounded(move || px(high() * 0.28))
                .items_center()
                .justify_center()
                .bg(super::tokens::paper)
                .role(AccessibilityRole::Image)
                .label(move || SharedString::from(name()))
                .child(
                    image(logo)
                        .h(move || px(high() * 0.8))
                        .max_w_full()
                        .object_fit(ResizeMode::Contain),
                )
                .into_element(),
            None if on_colour => letters_on(name, tokens::on_primary, tokens::primary)
                .size(move || px(high()))
                .rounded(move || px(high() * 0.32))
                .into_element(),
            None => monogram(name)
                .size(move || px(high()))
                .rounded(move || px(high() * 0.32))
                .into_element(),
        })
    }))
}

/// "KP" for Kamala Perera. A Sinhala or a Tamil letter is wide enough alone.
fn letters(name: &str) -> String {
    let mut first = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()));
    let mut all = String::new();
    if let Some(c) = first.next() {
        all.extend(c.to_uppercase());
        if c.is_ascii()
            && let Some(last) = first.next_back().filter(char::is_ascii)
        {
            all.extend(last.to_uppercase());
        }
    }
    all
}

fn tint_of(name: &str) -> Tint {
    let sum = name
        .bytes()
        .fold(0_usize, |s, b| s.wrapping_mul(31).wrapping_add(b.into()));
    Tint::ALL[sum % Tint::ALL.len()]
}

#[cfg(test)]
mod tests {
    use super::letters;

    #[test]
    fn a_name_is_known_by_its_first_letters() {
        assert_eq!(letters("Kamala Perera"), "KP");
        assert_eq!(letters("nuwan"), "N");
        assert_eq!(letters("K. A. (Saman) de Silva"), "KS");
        assert_eq!(letters("නුවන් පෙරේරා"), "න");
        assert_eq!(letters(""), "");
    }
}
