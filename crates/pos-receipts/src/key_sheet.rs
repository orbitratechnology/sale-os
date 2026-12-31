//! The recovery key on paper, from the receipt printer: in groups to type, and as a QR code that a
//! scanner or a camera reads. It is never made into a file: whoever has this and a backup can read
//! the shop's data.

use crate::text::{Style, TextLine, center, wrap_words};

/// What the sheet says, in the words of the person who prints it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeySheet {
    /// "Recovery key".
    pub title: String,
    pub shop: String,
    /// "Till 1 (R01)".
    pub till: String,
    /// "Key 7C41 · 31 December 2026".
    pub about: String,
    /// The key as it is typed, a group a line.
    pub groups: Vec<String>,
    /// The key as a scanner types it.
    pub code: String,
    /// How to use it, and how to keep it.
    pub steps: Vec<String>,
}

/// For the receipt printer, `width` characters wide.
pub fn lines(sheet: &KeySheet, width: usize) -> Vec<TextLine> {
    let mut out = Vec::new();
    let mut put = |text: String, style: Style| out.push(TextLine { text, style });
    for l in wrap_words(&sheet.title, width / 2) {
        put(center(&l, width / 2), Style::Large);
    }
    for part in [&sheet.shop, &sheet.till, &sheet.about] {
        for l in wrap_words(part, width) {
            put(center(&l, width), Style::Normal);
        }
    }
    let rule = "-".repeat(width);
    put(rule.clone(), Style::Normal);
    // Numbered: the till says which one was typed wrong.
    for (n, group) in (1..).zip(&sheet.groups) {
        put(center(&format!("{n}  {group}"), width), Style::Bold);
    }
    put(rule.clone(), Style::Normal);
    put(sheet.code.clone(), Style::Qr);
    put(rule, Style::Normal);
    for step in &sheet.steps {
        for l in wrap_words(step, width) {
            put(l, Style::Normal);
        }
        put(String::new(), Style::Normal);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::render_qr;

    /// What a printer puts on paper, read back as a camera reads it.
    #[test]
    fn the_code_on_the_sheet_reads_back() {
        let code = format!("SALEOS:KEY:{}", "3F2A90BC7".repeat(8));
        for columns in [32, 42, 48] {
            let picture = render_qr(&code, columns).unwrap();
            assert_eq!(picture.width, columns as u32 * crate::raster::CELL_DOTS);
            let dots: Vec<u8> = (0..picture.height)
                .flat_map(|y| (0..picture.width).map(move |x| (x, y)))
                .map(|(x, y)| if picture.get(x, y) { 0 } else { 255 })
                .collect();
            let read = rxing::helpers::detect_in_luma(
                dots,
                picture.width,
                picture.height,
                Some(rxing::BarcodeFormat::QR_CODE),
            );
            assert_eq!(read.unwrap().getText(), code, "{columns} columns");
        }
        assert!(
            render_qr(&"x".repeat(3000), 48).is_none(),
            "too much for the paper"
        );
    }

    #[test]
    fn the_groups_stand_numbered_and_one_a_line() {
        let sheet = KeySheet {
            title: "Recovery key".into(),
            shop: "Nuwan Stores".into(),
            till: "Till 1 (R01)".into(),
            about: "Key 7C41 · 31 December 2026".into(),
            groups: (0..8).map(|n| format!("3F2A 90B{n} 7")).collect(),
            code: "SALEOS:KEY:0".into(),
            steps: vec![
                "Keep it away from the till. Whoever has it and a backup can read everything.".into(),
            ],
        };
        let out = lines(&sheet, 32);
        let groups: Vec<&str> = out
            .iter()
            .filter(|l| l.style == Style::Bold)
            .map(|l| l.text.trim())
            .collect();
        assert_eq!(groups.len(), 8);
        assert_eq!((groups[0], groups[7]), ("1  3F2A 90B0 7", "8  3F2A 90B7 7"));
        assert!(
            out.iter()
                .all(|l| l.style == Style::Qr || l.text.chars().count() <= 32)
        );
        assert_eq!(out.iter().filter(|l| l.style == Style::Qr).count(), 1);
    }
}
