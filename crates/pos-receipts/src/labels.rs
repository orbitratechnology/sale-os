//! Price labels for goods and shelves (CAT-014): the name, the size or colour, the price and the
//! barcode. As a PDF for sticker sheets and label printers, and as lines for the receipt printer.
//!
//! A retail number (EAN-13, UPC-A, EAN-8) prints as the bars the maker prints; anything else as
//! Code 128. On rolls a bar is a whole number of dots of a 203 dpi label printer, so that none
//! comes out thinner than its neighbour.

// Page geometry is in points, as in `pdf`. No money passes through it: prices arrive as text.
#![allow(clippy::disallowed_types)]

use crate::pdf::{A4, Align, FontId, Layout, MM, Op, PdfError, draw, width, wrap_width};
use crate::text::{Style, TextLine, center, text_columns, wrap_words};

/// What one label says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    /// Such as "Blue, M", or the name in the shop's second language.
    pub detail: String,
    /// As it is to be read, with the currency; empty to leave it out.
    pub price: String,
    /// "per kg", where it is not the price of one.
    pub per: String,
    pub barcode: Option<String>,
}

/// What the labels are printed on.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelPaper {
    /// Sticker sheets on A4: this many to a sheet.
    Sheet65,
    Sheet40,
    Sheet24,
    Sheet14,
    /// A label printer's roll, in millimetres.
    Roll30x20,
    Roll38x25,
    Roll40x30,
    Roll50x25,
    Roll58x40,
}

/// Labels on one page, in millimetres.
struct Shape {
    page: (f32, f32),
    label: (f32, f32),
    across: usize,
    down: usize,
    /// Between two columns.
    gap: f32,
}

impl LabelPaper {
    pub const ALL: [Self; 9] = [
        Self::Sheet65,
        Self::Sheet40,
        Self::Sheet24,
        Self::Sheet14,
        Self::Roll30x20,
        Self::Roll38x25,
        Self::Roll40x30,
        Self::Roll50x25,
        Self::Roll58x40,
    ];

    pub fn is_sheet(self) -> bool {
        matches!(
            self,
            Self::Sheet65 | Self::Sheet40 | Self::Sheet24 | Self::Sheet14
        )
    }

    /// How many labels one page holds.
    pub fn per_page(self) -> usize {
        let s = self.shape();
        s.across * s.down
    }

    /// Width and height of one label in tenths of a millimetre.
    pub const fn size(self) -> (u16, u16) {
        match self {
            Self::Sheet65 => (381, 212),
            Self::Sheet40 => (485, 254),
            Self::Sheet24 => (635, 339),
            Self::Sheet14 => (991, 381),
            Self::Roll30x20 => (300, 200),
            Self::Roll38x25 => (380, 250),
            Self::Roll40x30 => (400, 300),
            Self::Roll50x25 => (500, 250),
            Self::Roll58x40 => (580, 400),
        }
    }

    fn shape(self) -> Shape {
        let (w, h) = self.size();
        let label = (f32::from(w) / 10.0, f32::from(h) / 10.0);
        let a4 = (A4.0 / MM, A4.1 / MM);
        // The grids of the sheets sold everywhere (Avery L7651, L7159, L7163 and their copies): they
        // stand in the middle of the page.
        let (page, across, down, gap) = match self {
            Self::Sheet65 => (a4, 5, 13, 2.5),
            Self::Sheet40 => (a4, 4, 10, 0.0),
            Self::Sheet24 => (a4, 3, 8, 2.5),
            Self::Sheet14 => (a4, 2, 7, 2.5),
            _ => (label, 1, 1, 0.0),
        };
        Shape {
            page,
            label,
            across,
            down,
            gap,
        }
    }

    /// Whether `code` prints as bars a scanner can read. Where not, only its digits are printed.
    pub fn takes(self, code: &str) -> bool {
        let shape = self.shape();
        Bars::of(code).is_some_and(|b| b.module(shape.label.0, !self.is_sheet()).is_some())
    }
}

/// The labels as a PDF, one after another. `used` labels of the first sheet are gone already.
pub fn render_labels(labels: &[Label], paper: LabelPaper, used: usize) -> Result<Vec<u8>, PdfError> {
    draw(&layout(labels, paper, used), "Price labels".into(), None)
}

fn layout(labels: &[Label], paper: LabelPaper, used: usize) -> Layout {
    let s = paper.shape();
    let on_page = s.across * s.down;
    let used = used.min(on_page - 1);
    let left = (s.page.0 - s.label.0 * s.across as f32 - s.gap * (s.across - 1) as f32) / 2.0;
    let top = (s.page.1 - s.label.1 * s.down as f32) / 2.0;
    let mut pages = Vec::new();
    for (n, label) in labels.iter().enumerate() {
        let at = (n + used) % on_page;
        if pages.is_empty() || at == 0 {
            pages.push(Vec::new());
        }
        let x = left + (at % s.across) as f32 * (s.label.0 + s.gap);
        let y = top + (at / s.across) as f32 * s.label.1;
        if let Some(page) = pages.last_mut() {
            one(label, (x, y), s.label, !paper.is_sheet(), page);
        }
    }
    Layout {
        page: (s.page.0 * MM, s.page.1 * MM),
        pages,
    }
}

/// The bars of one code, guards apart from the others.
struct Bars {
    modules: usize,
    quiet: (usize, usize),
    bars: Vec<(usize, usize, bool)>,
    /// A retail number of so many digits; 0: Code 128.
    digits: usize,
}

/// A bar's width in millimetres: what scanners read well from a label.
const WIDEST: f32 = 0.38;
const NARROWEST: f32 = 0.25;
/// The dot of a 203 dpi label printer.
const DOT: f32 = 0.125;

impl Bars {
    fn of(code: &str) -> Option<Self> {
        if let Some(symbol) = crate::ean::Symbol::of(code) {
            return Some(Self {
                modules: symbol.modules.len(),
                quiet: crate::ean::quiet(code.len()),
                bars: symbol.bars(),
                digits: code.len(),
            });
        }
        let q = crate::code128::QUIET_ZONE;
        Some(Self {
            modules: crate::code128::modules(code)?.len(),
            quiet: (q, q),
            bars: crate::code128::bars(code)?
                .into_iter()
                .map(|(at, w)| (at, w, false))
                .collect(),
            digits: 0,
        })
    }

    /// The width of a bar on a label this wide, both in millimetres. The quiet zones may reach
    /// into the label's margins.
    fn module(&self, label: f32, whole_dots: bool) -> Option<f32> {
        let room = (label - 0.8) / (self.modules + self.quiet.0 + self.quiet.1) as f32;
        let module = room.min(WIDEST);
        let module = if whole_dots {
            (module / DOT + 0.001).floor() * DOT
        } else {
            module
        };
        (module >= NARROWEST).then_some(module)
    }
}

/// At most `most` lines of `text`; what does not fit ends in "…".
fn lines(text: &str, font: FontId, size: f32, room: f32, most: usize) -> Vec<String> {
    let mut lines = wrap_width(text, font, size, room);
    if lines.len() > most {
        lines.truncate(most);
        if let Some(last) = lines.last_mut() {
            while !last.is_empty() && width(&format!("{last}…"), font, size) > room {
                last.pop();
            }
            *last = format!("{}…", last.trim_end());
        }
    }
    lines
}

/// One label with its corner at `at`, in millimetres.
fn one(label: &Label, at: (f32, f32), size: (f32, f32), whole_dots: bool, ops: &mut Vec<Op>) {
    let margin = if whole_dots { 1.2 } else { 2.0 };
    let scale = (size.1 / 25.0).min(size.0 / 40.0).clamp(0.8, 1.7);
    let (x, y) = ((at.0 + margin) * MM, (at.1 + margin) * MM);
    let (w, h) = ((size.0 - 2.0 * margin) * MM, (size.1 - 2.0 * margin) * MM);
    let mid = (at.0 + size.0 / 2.0) * MM;
    let bars = label
        .barcode
        .as_deref()
        .and_then(Bars::of)
        .and_then(|b| b.module(size.0, whole_dots).map(|m| (b, m * MM)));
    let name_size = 7.2 * scale;
    let detail_size = 5.8 * scale;
    let digit_size = 6.0 * scale;
    const PITCH: f32 = 1.22;

    let per = if label.per.is_empty() {
        String::new()
    } else {
        format!(" {}", label.per)
    };
    // A shelf label without bars has room for a price that is read from the other side of the aisle.
    let price_size = if label.barcode.is_some() {
        12.0 * scale
    } else {
        let words = lines(&label.name, FontId::SansBold, name_size, w, 2).len() as f32 * name_size * PITCH;
        let detail = if label.detail.is_empty() {
            0.0
        } else {
            detail_size * PITCH
        };
        ((h - words - detail) * 0.9).clamp(12.0 * scale, 34.0 * scale)
    };
    // A long price is smaller rather than cut: half a price is a wrong one.
    let room = w - width(&per, FontId::Sans, detail_size);
    let price_size =
        price_size * (room / width(&label.price, FontId::SansBold, price_size).max(0.01)).min(1.0);
    let price_width =
        width(&label.price, FontId::SansBold, price_size) + width(&per, FontId::Sans, detail_size);
    // The size or colour stands beside the price where it fits.
    let beside = !label.detail.is_empty()
        && width(&label.detail, FontId::Sans, detail_size) + price_width + 2.0 * MM <= w;
    let price_h = if label.price.is_empty() {
        0.0
    } else {
        price_size * 1.02
    };
    let mut detail_lines = usize::from(!label.detail.is_empty() && !beside);
    let digits_h = if label.barcode.is_some() {
        digit_size * 1.15
    } else {
        0.0
    };
    let gap = if label.barcode.is_some() { 0.9 * MM } else { 0.0 };
    let left_for_bars = |names: usize, details: usize| {
        h - names as f32 * name_size * PITCH - details as f32 * detail_size * PITCH - price_h - gap - digits_h
    };
    // Bars lower than this are missed by a hand in a hurry: the name gives way first.
    let least = if bars.is_some() { 5.0 * MM } else { 0.0 };
    let mut name = lines(&label.name, FontId::SansBold, name_size, w, 2);
    if left_for_bars(name.len(), detail_lines) < least && detail_lines > 0 && name.len() > 1 {
        detail_lines = 0;
    }
    if left_for_bars(name.len(), detail_lines) < least {
        name = lines(&label.name, FontId::SansBold, name_size, w, 1);
    }

    let mut text = |x: f32, y: f32, text: &str, font: FontId, size: f32, align: Align| {
        ops.push(Op::Text {
            x,
            y,
            text: text.to_owned(),
            font,
            size,
            align,
        });
    };
    let mut line = y + name_size * 0.95;
    for part in &name {
        text(x, line, part, FontId::SansBold, name_size, Align::Left);
        line += name_size * PITCH;
    }
    let mut foot = y + name.len() as f32 * name_size * PITCH;
    if detail_lines > 0 {
        let detail = lines(&label.detail, FontId::Sans, detail_size, w, 1);
        text(
            x,
            foot + detail_size * 0.9,
            &detail[0],
            FontId::Sans,
            detail_size,
            Align::Left,
        );
        foot += detail_size * PITCH;
    }
    if !label.price.is_empty() {
        let base = foot + price_size * 0.86;
        let right = x + w;
        text(right, base, &per, FontId::Sans, detail_size, Align::Right);
        let end = right - width(&per, FontId::Sans, detail_size);
        text(
            end,
            base,
            &label.price,
            FontId::SansBold,
            price_size,
            Align::Right,
        );
        if beside {
            text(x, base, &label.detail, FontId::Sans, detail_size, Align::Left);
        }
        foot += price_h;
    }
    let Some(code) = &label.barcode else { return };
    let bottom = y + h - digit_size * 0.15;
    // A number longer than its label is set smaller.
    let digit_size = digit_size * (w / width(code, FontId::Sans, digit_size).max(0.01)).min(1.0);
    let Some((bars, module)) = bars else {
        text(mid, bottom, code, FontId::Sans, digit_size, Align::Center);
        return;
    };
    let height = (y + h - digits_h - foot - gap).clamp(3.0 * MM, 15.0 * MM);
    let top = y + h - digits_h - height;
    // The quiet zones differ, so the bars are not quite in the middle.
    let whole = (bars.modules + bars.quiet.0 + bars.quiet.1) as f32 * module;
    let start = mid - whole / 2.0 + bars.quiet.0 as f32 * module;
    let at_module = |n: f32| start + n * module;
    match bars.digits {
        13 => {
            text(
                at_module(-2.0),
                bottom,
                &code[..1],
                FontId::Sans,
                digit_size,
                Align::Right,
            );
            text(
                at_module(24.5),
                bottom,
                &code[1..7],
                FontId::Sans,
                digit_size,
                Align::Center,
            );
            text(
                at_module(70.5),
                bottom,
                &code[7..],
                FontId::Sans,
                digit_size,
                Align::Center,
            );
        }
        8 => {
            text(
                at_module(17.5),
                bottom,
                &code[..4],
                FontId::Sans,
                digit_size,
                Align::Center,
            );
            text(
                at_module(49.5),
                bottom,
                &code[4..],
                FontId::Sans,
                digit_size,
                Align::Center,
            );
        }
        _ => text(mid, bottom, code, FontId::Sans, digit_size, Align::Center),
    }
    for guards in [false, true] {
        let some: Vec<(usize, usize)> = bars
            .bars
            .iter()
            .filter(|b| b.2 == guards)
            .map(|b| (b.0, b.1))
            .collect();
        if !some.is_empty() {
            ops.push(Op::Bars {
                x: start,
                y: top,
                module,
                height: if guards { height + digits_h * 0.6 } else { height },
                bars: some,
            });
        }
    }
}

/// One label for a receipt printer `columns` wide: the name, the price twice as large, and the
/// barcode with its number.
pub fn label_lines(label: &Label, columns: usize) -> Vec<TextLine> {
    let line = |text: String, style| TextLine { text, style };
    let mut out: Vec<TextLine> = wrap_words(&label.name, columns)
        .into_iter()
        .take(3)
        .map(|l| line(center(&l, columns), Style::Bold))
        .collect();
    if !label.detail.is_empty() {
        out.extend(
            wrap_words(&label.detail, columns)
                .into_iter()
                .take(2)
                .map(|l| line(center(&l, columns), Style::Normal)),
        );
    }
    if !label.price.is_empty() {
        let half = columns / 2;
        out.push(if text_columns(&label.price) <= half {
            line(center(&label.price, half), Style::Large)
        } else {
            line(center(&label.price, columns), Style::Bold)
        });
        if !label.per.is_empty() {
            out.push(line(center(&label.per, columns), Style::Normal));
        }
    }
    if let Some(code) = &label.barcode {
        out.push(line(center(code, columns), Style::Barcode));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rxing::common::HybridBinarizer;
    use rxing::{BinaryBitmap, Luma8LuminanceSource, MultiFormatReader, Reader};

    fn rice(code: &str) -> Label {
        Label {
            name: "Samba rice, red, cleaned and washed twice, five kilograms".into(),
            detail: "සම්බා සහල්".into(),
            price: "Rs. 1,250.00".into(),
            per: "per kg".into(),
            barcode: Some(code.into()),
        }
    }

    /// The first label of a page as a picture, `dots` to a millimetre, read by a scanner's program.
    fn scanned(page: &[Op], paper: LabelPaper, dots: f32) -> Option<String> {
        let shape = paper.shape();
        let left =
            (shape.page.0 - shape.label.0 * shape.across as f32 - shape.gap * (shape.across - 1) as f32)
                / 2.0;
        let top = (shape.page.1 - shape.label.1 * shape.down as f32) / 2.0;
        let (w, h) = ((shape.label.0 * dots) as usize, (shape.label.1 * dots) as usize);
        let mut picture = vec![255_u8; w * h];
        for op in page {
            let Op::Bars {
                x,
                y,
                module,
                height,
                bars,
            } = op
            else {
                continue;
            };
            let row = |y: f32| ((y / MM - top) * dots).round() as usize;
            for (from, wide) in bars {
                let edge = |n: usize| (((x + n as f32 * module) / MM - left) * dots).round() as usize;
                for line in row(*y)..row(y + height) {
                    picture[line * w + edge(*from)..line * w + edge(from + wide)].fill(0);
                }
            }
        }
        let source = Luma8LuminanceSource::new(picture, w as u32, h as u32).unwrap();
        let mut image = BinaryBitmap::new(HybridBinarizer::new(source));
        let hints = rxing::DecodeHints {
            TryHarder: Some(true),
            ..Default::default()
        };
        MultiFormatReader::default()
            .decode_with_hints(&mut image, &hints)
            .ok()
            .map(|r| r.getText().to_owned())
    }

    #[test]
    fn a_scanner_reads_every_kind_of_label() {
        for paper in LabelPaper::ALL {
            for code in [
                "2901000000015",
                "4791234567891",
                "96385074",
                "0036000291452",
                "TS-104",
            ] {
                // Letters need more room than the smallest label has: it says them in print only.
                let too_long = paper == LabelPaper::Roll30x20 && code == "TS-104";
                assert_eq!(paper.takes(code), !too_long, "{paper:?} {code}");
                if too_long {
                    continue;
                }
                let layout = layout(&[rice(code)], paper, 0);
                let dots = if paper.is_sheet() { 12.0 } else { 8.0 };
                let read = scanned(&layout.pages[0], paper, dots);
                // A UPC-A code may come back without its first 0.
                let read = read.map(|r| if r.len() == 12 { format!("0{r}") } else { r });
                assert_eq!(read.as_deref(), Some(code), "{paper:?}");
            }
        }
    }

    #[test]
    fn nothing_leaves_its_label() {
        for paper in LabelPaper::ALL {
            let shape = paper.shape();
            for label in [
                rice("4791234567891"),
                Label {
                    barcode: None,
                    ..rice("")
                },
                Label {
                    price: String::new(),
                    detail: String::new(),
                    ..rice("LONG-NUMBER-OF-THE-SHOP-000123")
                },
            ] {
                let page = layout(std::slice::from_ref(&label), paper, 0).pages.remove(0);
                let left = (shape.page.0
                    - shape.label.0 * shape.across as f32
                    - shape.gap * (shape.across - 1) as f32)
                    / 2.0
                    * MM;
                let top = (shape.page.1 - shape.label.1 * shape.down as f32) / 2.0 * MM;
                let (right, bottom) = (left + shape.label.0 * MM, top + shape.label.1 * MM);
                let mut low = top;
                for op in &page {
                    let (x1, x2, y1, y2) = match op {
                        Op::Text {
                            x,
                            y,
                            text,
                            font,
                            size,
                            align,
                        } => {
                            let w = width(text, *font, *size);
                            let x = match align {
                                Align::Left => *x,
                                Align::Right => x - w,
                                Align::Center => x - w / 2.0,
                            };
                            (x, x + w, y - 0.72 * size, y + 0.1 * size)
                        }
                        Op::Bars {
                            x,
                            y,
                            module,
                            height,
                            bars,
                        } => {
                            let (from, _) = bars[0];
                            let (to, wide) = bars[bars.len() - 1];
                            (
                                x + from as f32 * module,
                                x + (to + wide) as f32 * module,
                                *y,
                                y + height,
                            )
                        }
                        _ => continue,
                    };
                    assert!(
                        x1 >= left && x2 <= right && y1 >= top && y2 <= bottom,
                        "{paper:?} {op:?}: {x1}–{x2} × {y1}–{y2} in {left}–{right} × {top}–{bottom}"
                    );
                    // The bars stand under the words.
                    if let Op::Bars { .. } = op {
                        assert!(
                            y1 >= low - 0.01 || bars_after(&page, op),
                            "{paper:?}: bars over words"
                        );
                    } else if y2 < bottom - 8.0 {
                        low = low.max(y2);
                    }
                }
            }
        }
        fn bars_after(page: &[Op], op: &Op) -> bool {
            page.iter()
                .filter(|o| matches!(o, Op::Bars { .. }))
                .any(|o| std::ptr::eq(o, op))
                && page.iter().all(|o| match (o, op) {
                    (Op::Text { y, size, .. }, Op::Bars { y: top, height, .. }) => {
                        y + 0.1 * size <= *top + 0.1 || *y - 0.72 * size >= top + height * 0.8
                    }
                    _ => true,
                })
        }
    }

    #[test]
    fn labels_go_on_where_the_used_sheet_ends() {
        let labels = vec![rice("4791234567891"); 30];
        assert_eq!(layout(&labels, LabelPaper::Sheet24, 0).pages.len(), 2);
        let from_ten = layout(&labels, LabelPaper::Sheet24, 20);
        let bars = |page: &[Op]| page.iter().filter(|o| matches!(o, Op::Bars { .. })).count() / 2;
        let counts: Vec<usize> = from_ten.pages.iter().map(|p| bars(p)).collect();
        assert_eq!(counts, [4, 24, 2]);
        assert_eq!(layout(&labels, LabelPaper::Roll50x25, 0).pages.len(), 30);
    }

    #[test]
    fn a_number_too_long_for_its_label_prints_as_digits_only() {
        let long = "THIS-IS-A-VERY-LONG-NUMBER-OF-A-MAKER-0001";
        assert!(!LabelPaper::Roll30x20.takes(long));
        let page = layout(&[rice(long)], LabelPaper::Roll30x20, 0).pages.remove(0);
        assert!(!page.iter().any(|o| matches!(o, Op::Bars { .. })));
        assert!(
            page.iter()
                .any(|o| matches!(o, Op::Text { text, .. } if text == long))
        );
    }

    #[test]
    fn a_receipt_printer_prints_the_price_large() {
        for columns in [32, 48] {
            let lines = label_lines(&rice("4791234567891"), columns);
            assert!(lines.iter().all(|l| {
                let room = if l.style == Style::Large {
                    columns / 2
                } else {
                    columns
                };
                text_columns(&l.text) <= room
            }));
            let large: Vec<&str> = lines
                .iter()
                .filter(|l| l.style == Style::Large)
                .map(|l| l.text.trim())
                .collect();
            assert_eq!(large, ["Rs. 1,250.00"]);
            assert_eq!(
                lines.last().map(|l| (l.text.trim(), l.style)),
                Some(("4791234567891", Style::Barcode))
            );
        }
    }
}
