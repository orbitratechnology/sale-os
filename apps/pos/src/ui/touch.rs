//! Whether fingers press this screen: phones and tablets always, a computer from the first time
//! its screen is touched, or as its user says.

use nsh_core::PointerType;
use nsh_core::element::global;
use nsh_core::prelude::*;
use nsh_core::storage::Storage;

/// How large the things to press are on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Targets {
    /// For fingers where there are any.
    #[default]
    Automatic,
    Large,
    Small,
}

const CHOICE: &str = "touch-targets";
const SEEN: &str = "touch-seen";

#[derive(Clone, Copy)]
struct Fingers {
    choice: Targets,
    /// A finger pressed this screen before.
    seen: bool,
}

impl Default for Fingers {
    fn default() -> Self {
        Self {
            choice: match Storage::get_item(CHOICE).as_deref() {
                Some("large") => Targets::Large,
                Some("small") => Targets::Small,
                _ => Targets::Automatic,
            },
            seen: !is_desktop() || pretend() || Storage::get_item(SEEN).is_some(),
        }
    }
}

/// Fingers need larger targets than a mouse.
pub fn touch() -> bool {
    global::<Fingers>().with(|f| match f.choice {
        Targets::Automatic => f.seen,
        Targets::Large => true,
        Targets::Small => false,
    })
}

pub fn targets() -> Targets {
    global::<Fingers>().with(|f| f.choice)
}

pub fn set_targets(choice: Targets) {
    global::<Fingers>().update(|f| f.choice = choice);
    match choice {
        Targets::Automatic => Storage::remove_item(CHOICE),
        Targets::Large => keep(CHOICE, "large"),
        Targets::Small => keep(CHOICE, "small"),
    }
}

/// Something was pressed with `pointer`.
pub fn pressed_with(pointer: PointerType) {
    let fingers = global::<Fingers>();
    if pointer == PointerType::Touch && !fingers.with_untracked(|f| f.seen) {
        fingers.update(|f| f.seen = true);
        keep(SEEN, "yes");
    }
}

fn keep(name: &str, value: &str) {
    if Storage::set_item(name, value).is_err() {
        log::warn!("the size of the controls was not kept");
    }
}

/// `SALE_OS_TOUCH=1 cargo run`: the touch sizes on a desktop, to look at them while working.
fn pretend() -> bool {
    cfg!(debug_assertions) && std::env::var_os("SALE_OS_TOUCH").is_some()
}
