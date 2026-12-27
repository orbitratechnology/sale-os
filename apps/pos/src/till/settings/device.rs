//! How Sale OS looks on this device. Kept here, not in the shop's data.

use super::{part, setting, stack};
use crate::ui;
use crate::{look, text};
use nsh_core::prelude::*;

pub(super) fn device() -> impl IntoElement {
    let looks = signal(look::kept());
    view().gap_5().child(part(
        || t!("settings.look_and_language"),
        stack([
            setting(
                || t!("settings.appearance"),
                || t!("settings.light_and_dark_follow_this_device"),
                ui::segmented(
                    move || looks.get(),
                    look::LOOKS
                        .into_iter()
                        .map(|(tag, _)| {
                            let say: Box<dyn Fn() -> String> = Box::new(move || match tag {
                                "light" => t!("settings.light"),
                                "dark" => t!("settings.dark"),
                                _ => t!("settings.automatic"),
                            });
                            (tag, say)
                        })
                        .collect(),
                    move |tag| {
                        looks.set(tag);
                        look::choose(tag);
                    },
                ),
            )
            .into_element(),
            setting(
                || t!("settings.language"),
                || t!("settings.on_this_device_only"),
                ui::choice(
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
            .into_element(),
        ]),
    ))
}
