//! What stands for a product wherever it is named: its photo, or its icon on its colour. Also the
//! same square for other kinds of things, such as a way to pay.

use super::icons::{glyph, icon};
use super::tokens::{tint_ink, tint_soft};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use pos_domain::catalog::{Look, Photo, Tint};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

/// One of four sizes, so that names line up wherever pictures stand before them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// In a table's row.
    Small,
    /// In the cart and in search results.
    Medium,
    /// On a tile.
    Large,
    /// Where the picture itself is changed.
    Huge,
}

impl Slot {
    fn side(self) -> f32 {
        match self {
            Slot::Small => 28.0,
            Slot::Medium => 40.0,
            Slot::Large => 56.0,
            Slot::Huge => 112.0,
        }
    }

    fn icon(self) -> f32 {
        match self {
            Slot::Small => 16.0,
            Slot::Medium => 20.0,
            Slot::Large => 28.0,
            Slot::Huge => 48.0,
        }
    }

    fn radius(self) -> f32 {
        match self {
            Slot::Small => 6.0,
            Slot::Medium => 8.0,
            Slot::Large | Slot::Huge => 10.0,
        }
    }
}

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
    fn follow(self, wanted: Memo<Option<Photo>>) -> Signal<Option<ImageSrc>> {
        let shown = signal(None);
        effect(move || {
            let Some(photo) = wanted.get() else {
                shown.set(None);
                return;
            };
            if let Some(src) = self.kept.with(|k| k.get(photo)) {
                shown.set(Some(src));
                return;
            }
            shown.set(None);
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
    let wanted = computed(move || look.with(|l| l.photo));
    let photo = use_context::<Photos>().map(|p| p.follow(wanted));
    portrait(look, move || photo.and_then(|p| p.get()), slot)
}

/// The same where the photo is at hand, such as one that was just taken.
pub fn portrait(look: Memo<Look>, photo: impl Fn() -> Option<ImageSrc> + 'static, slot: Slot) -> View {
    let photo = computed(photo);
    let tint = move || look.with(|l| l.colour);
    square(slot, tint).child(
        when(
            move || photo.with(Option::is_some),
            move || {
                image(move || photo.get().unwrap_or_else(|| glyph(look.with(|l| l.icon)).into()))
                    .size(px(slot.side()))
            },
        )
        .otherwise(move || {
            image(move || ImageSrc::from(glyph(look.with(|l| l.icon))))
                .size(px(slot.icon()))
                .tint_color(move || tint_ink(tint()))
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
        super::strong(move || name.with(|n| letters(n)))
            .text_size(px(slot.icon() * 0.75))
            .line_height(px(slot.icon()))
            .text_color(move || tint_ink(tint.get())),
    )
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
