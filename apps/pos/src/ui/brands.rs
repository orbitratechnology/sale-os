//! The logos of companies and services, where the app names them, as they publish them: only ever
//! resized, in their own colours, and smaller than the shop's own. Where they come from and whose
//! they are is in `assets/brands/README.md`. One that may not be used (Apple's) has an icon of ours.

use super::icons;
use nsh_core::prelude::*;

/// Something with a logo of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brand {
    GoogleDrive,
    OneDrive,
    Dropbox,
    LankaQr,
    Excel,
    GoogleSheets,
    SevenZip,
}

impl Brand {
    fn asset(self) -> ImageAsset {
        match self {
            Brand::GoogleDrive => asset!("brands/google-drive.webp"),
            Brand::OneDrive => asset!("brands/onedrive.svg"),
            Brand::Dropbox => asset!("brands/dropbox.svg"),
            Brand::LankaQr => asset!("brands/lankaqr.webp"),
            Brand::Excel => asset!("brands/excel.svg"),
            Brand::GoogleSheets => asset!("brands/google-sheets.webp"),
            Brand::SevenZip => asset!("brands/7zip.svg"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Brand::GoogleDrive => "Google Drive",
            Brand::OneDrive => "OneDrive",
            Brand::Dropbox => "Dropbox",
            Brand::LankaQr => "LankaQR",
            Brand::Excel => "Excel",
            Brand::GoogleSheets => "Google Sheets",
            Brand::SevenZip => "7-Zip",
        }
    }

    /// Whose folder it is, by the name it has on the computer: "OneDrive - Nuwan Stores".
    pub fn of_folder(name: &str) -> Option<Self> {
        [Brand::GoogleDrive, Brand::OneDrive, Brand::Dropbox]
            .into_iter()
            .find(|b| name.starts_with(b.name()))
    }

    /// Dark letters, or black on nothing: it needs the white it was drawn for in the dark look too.
    fn on_white(self) -> bool {
        matches!(self, Brand::LankaQr | Brand::SevenZip)
    }
}

/// The logo, `side` high and wide.
pub fn logo(of: Brand, side: f32) -> View {
    let picture = image(of.asset()).size_full().object_fit(ResizeMode::Contain);
    let v = view()
        .size(px(side))
        .flex_shrink(0.0)
        .role(AccessibilityRole::Image)
        .label(of.name())
        .child(picture);
    if of.on_white() {
        v.p(px(side * 0.08))
            .rounded(px(side * 0.2))
            .bg(super::tokens::paper)
    } else {
        v
    }
}

/// What stands for a place that backups go to: its company's logo, or an icon.
pub fn place_mark(name: &str, online: bool) -> View {
    match Brand::of_folder(name) {
        Some(brand) => logo(brand, 24.0),
        None => view().child(super::quiet_icon(if online {
            icons::CLOUD
        } else {
            icons::HARD_DRIVE
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_known_by_its_companys_name() {
        for (name, brand) in [
            ("OneDrive - Nuwan Stores", Some(Brand::OneDrive)),
            ("OneDrive", Some(Brand::OneDrive)),
            ("Google Drive", Some(Brand::GoogleDrive)),
            ("Dropbox", Some(Brand::Dropbox)),
            ("iCloud Drive", None),
            ("KINGSTON", None),
        ] {
            assert_eq!(Brand::of_folder(name), brand, "{name}");
        }
    }
}
