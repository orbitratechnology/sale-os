//! The app's own tokens beside the theme's (`theme.json`), and its size scale. Screens never name
//! a colour: they pick a component, a text style or a [`Tone`].

use nsh_base::theme;
use nsh_core::prelude::*;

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

/// Fingers need larger targets than a mouse.
pub fn touch() -> bool {
    !os().is_desktop() || pretend_touch()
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

/// A control inside a line of small text: low with a mouse, still wide enough for a finger.
pub fn snug_height() -> Points {
    if touch() { px(44.0) } else { px(28.0) }
}

/// The least height of a list row.
pub fn row_height() -> Points {
    if touch() { px(52.0) } else { px(36.0) }
}
