//! The app's own tokens beside the theme's (`theme.json`), and its size scale. Screens never name
//! a colour: they pick a component, a text style or a [`Tone`].

use super::icons;
use nsh_base::theme;
use nsh_core::prelude::*;
use pos_domain::catalog::Tint;

/// Whether the window is as narrow as a phone: one column, and tabs at the bottom.
pub fn phone() -> bool {
    window().width.0 < 760.0
}

/// A token of `theme.json` that `nsh_base` has no field for.
fn token(name: &str) -> AdaptiveColor {
    let t = theme();
    t.color(name).unwrap_or(t.foreground)
}

pub fn pay() -> AdaptiveColor {
    token("pay")
}

pub fn pay_foreground() -> AdaptiveColor {
    token("pay-foreground")
}

pub fn destructive_foreground() -> AdaptiveColor {
    token("destructive-foreground")
}

/// The row that is chosen.
pub fn selected() -> AdaptiveColor {
    token("selected")
}

/// Words and icons on [`selected`] that say "this one".
pub fn selected_ink() -> AdaptiveColor {
    token("selected-foreground")
}

/// Behind a dialog.
pub fn scrim() -> AdaptiveColor {
    token("scrim")
}

/// What a message or a figure means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Neutral,
    Good,
    Warning,
    Danger,
}

impl Tone {
    /// For text and icons.
    pub fn ink(self) -> AdaptiveColor {
        match self {
            Tone::Neutral => theme().muted_foreground,
            Tone::Good => token("positive"),
            Tone::Warning => token("warning"),
            Tone::Danger => theme().destructive,
        }
    }

    /// What says it beside the words and the colour; nothing for a plain state.
    pub fn sign(self) -> Option<ImageAsset> {
        match self {
            Tone::Neutral => None,
            Tone::Good => Some(icons::CIRCLE_CHECK),
            Tone::Warning => Some(icons::TRIANGLE_ALERT),
            Tone::Danger => Some(icons::CIRCLE_ALERT),
        }
    }

    /// For the surface behind [`Tone::ink`].
    pub fn soft(self) -> AdaptiveColor {
        match self {
            Tone::Neutral => theme().muted,
            Tone::Good => token("positive-soft"),
            Tone::Warning => token("warning-soft"),
            Tone::Danger => token("danger-soft"),
        }
    }
}

/// For icons and words on [`tint_soft`]. A tint tells one kind of thing from another; it never
/// says how something is: that is a [`Tone`]'s.
pub fn tint_ink(tint: Tint) -> AdaptiveColor {
    token(match tint {
        Tint::Slate => "tint-slate-ink",
        Tint::Blue => "tint-blue-ink",
        Tint::Teal => "tint-teal-ink",
        Tint::Green => "tint-green-ink",
        Tint::Amber => "tint-amber-ink",
        Tint::Clay => "tint-clay-ink",
        Tint::Rose => "tint-rose-ink",
        Tint::Violet => "tint-violet-ink",
    })
}

pub fn tint_soft(tint: Tint) -> AdaptiveColor {
    token(match tint {
        Tint::Slate => "tint-slate",
        Tint::Blue => "tint-blue",
        Tint::Teal => "tint-teal",
        Tint::Green => "tint-green",
        Tint::Amber => "tint-amber",
        Tint::Clay => "tint-clay",
        Tint::Rose => "tint-rose",
        Tint::Violet => "tint-violet",
    })
}

/// How high something stands over what is behind it. What lies in the page has none: a border or
/// a change of background parts it from its neighbours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lift {
    /// Something to press that lies on the page: a product's tile, the bill.
    Resting,
    /// Over the page, from the control that opened it: a menu, the search results.
    Floating,
    /// Over everything: a dialog.
    Dialog,
}

/// The soft shadow of `lift`.
pub fn lifted<S: Styled>(s: S, lift: Lift) -> S {
    match lift {
        Lift::Resting => s.shadow_xs(),
        Lift::Floating => s.shadow_lg(),
        Lift::Dialog => s.shadow_2xl(),
    }
}

/// [`lifted`], where a chain of styles goes on.
pub trait Lifts: Styled + Sized {
    #[must_use]
    fn lift(self, lift: Lift) -> Self {
        lifted(self, lift)
    }
}

impl<S: Styled> Lifts for S {}

/// How long something moves. Nothing waits for it: what was pressed has already happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// The answer to a press or to the pointer.
    Instant,
    /// Something small comes or goes.
    Fast,
    /// Something finds its place.
    Base,
}

impl Pace {
    /// In milliseconds; none when the user asked their system for less motion.
    pub fn ms(self) -> f32 {
        if reduce_motion() {
            return 0.0;
        }
        match self {
            Pace::Instant => 120.0,
            Pace::Fast => 180.0,
            Pace::Base => 240.0,
        }
    }
}

/// Colours, opacity and position follow a change softly instead of jumping.
pub fn eased<S: Styled>(s: S, pace: Pace) -> S {
    s.transition()
        .duration(move || pace.ms())
        .ease_bezier(0.22, 1.0, 0.36, 1.0)
}

/// Where a popup starts from: a little smaller and unseen. With [`eased`] it grows out of the
/// control that opened it.
pub fn unborn<S: Styled>(s: S) -> S {
    s.opacity(0.0).scale(0.97)
}

/// Fingers need larger targets than a mouse.
pub fn touch() -> bool {
    !is_desktop() || pretend_touch()
}

/// `SALE_OS_TOUCH=1 cargo run`: the touch sizes on a desktop, to look at them while working.
fn pretend_touch() -> bool {
    cfg!(debug_assertions) && std::env::var_os("SALE_OS_TOUCH").is_some()
}

/// A control people aim at all day: the search field and what stands beside it.
pub fn tall_height() -> Points {
    if touch() { control_height() } else { px(40.0) }
}

/// The least height of a control: 32 with a mouse, 44 (Apple) or 48 (Android) with a finger.
pub fn control_height() -> Points {
    match os() {
        nsh_core::platform::Os::Ios => px(44.0),
        nsh_core::platform::Os::Android => px(48.0),
        _ if touch() => px(48.0),
        _ => px(32.0),
    }
}

/// One of several choices in a row that people press all day.
pub fn chip_height() -> Points {
    if touch() { control_height() } else { px(36.0) }
}

/// A control inside a line of small text: low with a mouse, still wide enough for a finger.
pub fn snug_height() -> Points {
    if touch() { px(44.0) } else { px(28.0) }
}

/// The least height of a list row.
pub fn row_height() -> Points {
    if touch() { px(52.0) } else { px(36.0) }
}
