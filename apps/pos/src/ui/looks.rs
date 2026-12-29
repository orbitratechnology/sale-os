//! Choosing how the app looks and what it speaks, on the till and in the back office.

use super::field::{choice, segmented};
use super::surface::setting;
use super::touch::{Targets, set_targets, targets};
use crate::{look, text};
use nsh_core::prelude::*;

/// Light, dark, or as the system.
pub fn appearance() -> AnyElement {
    let looks = signal(look::kept());
    let choices = look::LOOKS.map(|(tag, _)| {
        let say: Box<dyn Fn() -> String> = Box::new(move || match tag {
            "light" => t!("settings.light"),
            "dark" => t!("settings.dark"),
            _ => t!("settings.automatic"),
        });
        (tag, say)
    });
    setting(
        || t!("settings.appearance"),
        || t!("settings.light_and_dark_follow_this_device"),
        segmented(
            move || looks.get(),
            choices.into(),
            move |tag| {
                looks.set(tag);
                look::choose(tag);
            },
        ),
    )
    .into_element()
}

/// How large what is pressed is.
pub fn control_sizes() -> AnyElement {
    setting(
        || t!("settings.buttons_and_rows"),
        || t!("settings.buttons_and_rows_help"),
        segmented(
            targets,
            vec![
                (Targets::Automatic, Box::new(|| t!("settings.automatic")) as _),
                (Targets::Large, Box::new(|| t!("layout.large")) as _),
                (Targets::Small, Box::new(|| t!("layout.small")) as _),
            ],
            set_targets,
        ),
    )
    .into_element()
}

pub fn language() -> AnyElement {
    setting(
        || t!("settings.language"),
        || t!("settings.on_this_device_only"),
        choice(
            || t!("settings.language"),
            || {
                text::LANGUAGES
                    .into_iter()
                    .map(|(tag, name)| (tag.to_owned(), name.to_owned()))
                    .collect()
            },
            || text::current().to_owned(),
            |tag| {
                if let Some((tag, _)) = text::LANGUAGES.into_iter().find(|(t, _)| *t == tag) {
                    text::choose(tag);
                }
            },
        )
        .w(px(220.0)),
    )
    .into_element()
}

/// The language, each name in its own script: someone who cannot read the current one can
/// still find theirs.
pub fn language_picker() -> impl IntoElement {
    segmented(
        text::current,
        text::LANGUAGES
            .iter()
            .map(|(tag, name)| {
                let name = (*name).to_owned();
                (*tag, Box::new(move || name.clone()) as Box<dyn Fn() -> String>)
            })
            .collect(),
        text::choose,
    )
    .accessibility_label(|| Some(SharedString::from(t!("auth.language"))))
}
