//! Newer versions of Sale OS. `nsh.json` says where they are announced (`"updater"`); until it
//! does, the till neither asks nor offers to (docs/releasing.md).

use nsh_core::prelude::*;
use nsh_core::runtime::{UpdatePromptOptions, prompt_for_update};

/// Whether this build knows where newer versions are.
pub fn known() -> bool {
    is_desktop() && has_source(include_str!("../../../nsh.json"))
}

fn has_source(config: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(config).is_ok_and(|c| c.get("updater").is_some())
}

/// Looks once as the till starts. Nothing shows unless there is a newer version, and nothing is
/// installed before someone says so; a sale that is open comes back after the restart.
pub fn look() {
    if known() {
        spawn(prompt_for_update(UpdatePromptOptions::default().quiet(true)));
    }
}

/// Someone asked: they hear that there is none, too.
pub fn ask() {
    spawn(prompt_for_update(UpdatePromptOptions::default()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_without_a_source_does_not_offer_updates() {
        assert!(!has_source(r#"{ "name": "Sale OS" }"#));
        assert!(has_source(
            r#"{ "updater": { "url": "https://dl.example.com/latest.json" } }"#
        ));
    }

    /// Updates compare the package's version, the cloud and the reports the crate's.
    #[test]
    fn the_package_and_the_crate_are_one_version() {
        let config: serde_json::Value = serde_json::from_str(include_str!("../../../nsh.json")).unwrap();
        assert_eq!(config["version"], env!("CARGO_PKG_VERSION"));
    }
}
