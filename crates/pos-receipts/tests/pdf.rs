//! E13-T04 PDF goldens: each golden receipt rendered as a PDF, its text read back out of
//! the PDF (pdf-extract parses it; characters are grouped into lines by their position),
//! compared with the expected lines, and the page size and embedded fonts checked.
//! Regenerate the A4 goldens with `UPDATE_GOLDEN=1 cargo test -p pos-receipts --test pdf`.

// Page coordinates in points, as the PDF reader reports them; no money is involved.
#![allow(clippy::disallowed_types)]

use pos_receipts::ReceiptDocument;
use pos_receipts::pdf::{A4, MM, PdfFormat, missing_glyphs, render_pdf};
use pos_receipts::text::{COLUMNS_58MM, COLUMNS_80MM, render, text_columns};
use std::collections::BTreeSet;
use std::path::PathBuf;

const GOLDEN: [&str; 7] = [
    "sale",
    "discounts",
    "multi_rate",
    "split",
    "sandbox_reprint",
    "return",
    "z_summary",
];

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn doc(name: &str) -> ReceiptDocument {
    serde_json::from_str(&std::fs::read_to_string(golden_dir().join(format!("{name}.json"))).unwrap())
        .unwrap()
}

/// A page's size, and its characters as (baseline y, x, text) in drawing order.
type Page = ((f64, f64), Vec<(f64, f64, String)>);

/// Characters with their position, per page.
#[derive(Default)]
struct Lines {
    pages: Vec<Page>,
}

impl pdf_extract::OutputDev for Lines {
    fn begin_page(
        &mut self,
        _: u32,
        mb: &pdf_extract::MediaBox,
        _: Option<(f64, f64, f64, f64)>,
    ) -> Result<(), pdf_extract::OutputError> {
        self.pages.push(((mb.urx - mb.llx, mb.ury - mb.lly), Vec::new()));
        Ok(())
    }
    fn end_page(&mut self) -> Result<(), pdf_extract::OutputError> {
        Ok(())
    }
    fn output_character(
        &mut self,
        trm: &pdf_extract::Transform,
        _: f64,
        _: f64,
        _: f64,
        c: &str,
    ) -> Result<(), pdf_extract::OutputError> {
        if let Some(p) = self.pages.last_mut() {
            p.1.push((trm.m32, trm.m31, c.to_owned()));
        }
        Ok(())
    }
    fn begin_word(&mut self) -> Result<(), pdf_extract::OutputError> {
        Ok(())
    }
    fn end_word(&mut self) -> Result<(), pdf_extract::OutputError> {
        Ok(())
    }
    fn end_line(&mut self) -> Result<(), pdf_extract::OutputError> {
        Ok(())
    }
}

/// The PDF's pages: size in points and the text lines, top to bottom, with each line's
/// characters left to right and gaps wider than a space turned into one space.
fn read(pdf: &[u8]) -> Vec<((f64, f64), Vec<String>)> {
    let doc = lopdf::Document::load_mem(pdf).expect("a valid PDF");
    let mut out = Lines::default();
    pdf_extract::output_doc(&doc, &mut out).expect("text extracts");
    out.pages
        .into_iter()
        .map(|(size, mut chars)| {
            // Top to bottom by baseline; within a line, the order it was drawn in (the
            // layout draws left to right). pdf-extract's x is unreliable after kerning
            // adjustments, so it is used only to see gaps between separately drawn texts.
            chars.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut lines: Vec<(f64, Vec<(f64, String)>)> = Vec::new();
            for (y, x, c) in chars {
                match lines.last_mut() {
                    Some((ly, l)) if (*ly - y).abs() < 1.0 => l.push((x, c)),
                    _ => lines.push((y, vec![(x, c)])),
                }
            }
            let text = lines
                .into_iter()
                .map(|(_, l)| {
                    let mut s = String::new();
                    let mut last_x: Option<f64> = None;
                    for (x, c) in l {
                        if last_x.is_some_and(|lx| x - lx > 9.0) && !s.ends_with(' ') {
                            s.push(' ');
                        }
                        s.push_str(&c);
                        last_x = Some(x);
                    }
                    norm(&s)
                })
                .filter(|l| !l.is_empty())
                .collect();
            (size, text)
        })
        .collect()
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn expected_roll(doc: &ReceiptDocument, columns: usize) -> Vec<String> {
    render(doc, columns)
        .iter()
        .map(|l| norm(&l.text))
        .filter(|l| !l.is_empty())
        .collect()
}

fn close(a: f64, b: f32) -> bool {
    (a - f64::from(b)).abs() < 0.05
}

#[test]
fn receipt_width_pdfs_say_what_the_printed_receipt_says() {
    for name in GOLDEN {
        let d = doc(name);
        for (format, columns, width_mm) in [
            (PdfFormat::Receipt58, COLUMNS_58MM, 58.0),
            (PdfFormat::Receipt80, COLUMNS_80MM, 80.0),
        ] {
            let pdf = render_pdf(&d, format).unwrap();
            let pages = read(&pdf);
            assert_eq!(pages.len(), 1, "{name} {format:?}: one continuous page");
            let ((w, h), lines) = &pages[0];
            assert!(close(*w, width_mm * MM), "{name} {format:?}: page width {w}");
            assert!(*h > 50.0 && *h < 14_400.0, "{name} {format:?}: page height {h}");
            assert_eq!(lines, &expected_roll(&d, columns), "{name} {format:?}");
        }
    }
}

#[test]
fn a4_pdfs_match_their_goldens() {
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    for name in GOLDEN {
        let pdf = render_pdf(&doc(name), PdfFormat::A4).unwrap();
        let pages = read(&pdf);
        for ((w, h), _) in &pages {
            assert!(
                close(*w, A4.0) && close(*h, A4.1),
                "{name}: A4 page, got {w} x {h}"
            );
        }
        let text: String = pages
            .iter()
            .enumerate()
            .flat_map(|(i, (_, lines))| {
                std::iter::once(format!("--- page {}", i + 1)).chain(lines.iter().cloned())
            })
            .map(|l| l + "\n")
            .collect();
        let path = golden_dir().join(format!("{name}.a4.txt"));
        if update {
            std::fs::write(&path, &text).unwrap();
        }
        assert_eq!(
            text,
            std::fs::read_to_string(&path).unwrap_or_default(),
            "{name}.a4.txt (UPDATE_GOLDEN=1 to regenerate, then review)"
        );
    }
}

/// The fonts in the PDF: every one embedded (a font file in its descriptor) and a Noto font.
fn fonts(pdf: &[u8]) -> BTreeSet<String> {
    let doc = lopdf::Document::load_mem(pdf).unwrap();
    let mut names = BTreeSet::new();
    for obj in doc.objects.values() {
        let Ok(dict) = obj.as_dict() else { continue };
        if dict.get(b"Type").and_then(|t| t.as_name()).ok() != Some(b"FontDescriptor".as_slice()) {
            continue;
        }
        let name = String::from_utf8_lossy(dict.get(b"FontName").unwrap().as_name().unwrap()).into_owned();
        assert!(
            dict.has(b"FontFile2") || dict.has(b"FontFile3"),
            "{name} is not embedded"
        );
        // Subsets are named "ABCDEF+Font".
        names.insert(name.split_once('+').map_or(name.clone(), |(_, n)| n.to_owned()));
    }
    names
}

#[test]
fn fonts_are_embedded_noto_subsets() {
    let pdf = render_pdf(&doc("sale"), PdfFormat::Receipt80).unwrap();
    let f = fonts(&pdf);
    assert!(f.iter().all(|n| n.starts_with("NotoSans")), "{f:?}");
    assert!(
        f.contains("NotoSansMono-Regular") && f.contains("NotoSansMono-Bold"),
        "{f:?}"
    );
    // Subset: far smaller than the 389 KB font file.
    assert!(pdf.len() < 60_000, "{} bytes", pdf.len());
    let pdf = render_pdf(&doc("sale"), PdfFormat::A4).unwrap();
    let f = fonts(&pdf);
    assert!(
        f.contains("NotoSans-Regular") && f.contains("NotoSans-Bold"),
        "{f:?}"
    );
}

const NAMES: [&str; 8] = [
    "සීනි 1kg",
    "தேங்காய் எண்ணெய்",
    "كولا غازية",
    "मसाला चाय",
    "可口可乐 330ml",
    "緑茶 コーラ",
    "콜라 제로",
    "Café Crème",
];

fn world_doc() -> ReceiptDocument {
    let mut d = doc("sale");
    let template = d.lines[0].clone();
    d.lines = NAMES
        .iter()
        .map(|n| pos_receipts::document::Line {
            name: (*n).into(),
            ..template.clone()
        })
        .collect();
    d
}

#[test]
fn non_latin_names_have_glyphs_and_come_back_out() {
    for n in NAMES {
        assert_eq!(missing_glyphs(n), Vec::<char>::new(), "{n}");
    }
    assert_eq!(missing_glyphs("Cola 😀 ok 𓀀"), vec!['😀', '𓀀']);
    let d = world_doc();
    for format in [PdfFormat::Receipt58, PdfFormat::Receipt80, PdfFormat::A4] {
        let pdf = render_pdf(&d, format).unwrap();
        let f = fonts(&pdf);
        for want in [
            "NotoSansSinhala",
            "NotoSansTamil",
            "NotoSansArabic",
            "NotoSansDevanagari",
            "NotoSansSC",
            "NotoSansKR",
        ] {
            assert!(
                f.iter().any(|n| n.starts_with(want)),
                "{format:?}: {want} in {f:?}"
            );
        }
        let text = read(&pdf)
            .into_iter()
            .flat_map(|(_, l)| l)
            .collect::<Vec<_>>()
            .join("\n");
        // Left-to-right scripts read back as typed (the ToUnicode map is complete).
        for n in ["可口可乐 330ml", "緑茶 コーラ", "콜라 제로", "Café Crème"] {
            assert!(text.contains(n), "{format:?}: {n} not in\n{text}");
        }
        // Devanagari is shaped (conjuncts, reordered vowel signs), so glyphs and characters
        // differ; every letter is still mapped back. Arabic is shaped and drawn right to
        // left; pdf-extract does not reassemble right-to-left runs (MuPDF reads
        // "كولا غازية" back in order), so here it is checked by its font and coverage above.
        // Sinhala and Tamil are shaped the same way (vowel signs reordered and joined).
        for n in ["मसाला चाय", "සීනි 1kg", "தேங்காய் எண்ணெய்"]
        {
            for c in n.chars().filter(|c| !c.is_whitespace()) {
                assert!(text.contains(c), "{format:?}: {c} of {n} not in\n{text}");
            }
        }
    }
}

#[test]
fn wide_characters_take_two_columns_so_amounts_stay_aligned() {
    let d = world_doc();
    for columns in [COLUMNS_58MM, COLUMNS_80MM] {
        for l in render(&d, columns) {
            assert!(
                text_columns(&l.text) <= columns,
                "{:?} is wider than {columns}",
                l.text
            );
        }
        let amounts: Vec<String> = render(&d, columns)
            .into_iter()
            .filter(|l| l.text.contains(" x "))
            .map(|l| l.text)
            .collect();
        assert_eq!(amounts.len(), NAMES.len());
        for a in amounts {
            assert_eq!(text_columns(&a), columns, "{a:?}");
        }
    }
}

#[test]
fn long_receipts_page_on_a4_and_stay_one_roll() {
    let mut d = doc("sale");
    let line = d.lines[0].clone();
    d.lines = (0..120)
        .map(|i| pos_receipts::document::Line {
            name: format!("Item {i:03}"),
            ..line.clone()
        })
        .collect();
    let a4 = read(&render_pdf(&d, PdfFormat::A4).unwrap());
    assert!(a4.len() >= 2, "{} pages", a4.len());
    // The table header repeats on every page, and every item is there once.
    for (_, lines) in &a4 {
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Item Qty Unit price Discount Amount")),
            "{lines:?}"
        );
    }
    let items: Vec<&String> = a4
        .iter()
        .flat_map(|(_, l)| l)
        .filter(|l| l.starts_with("Item 0") || l.starts_with("Item 1"))
        .collect();
    assert_eq!(items.len(), 120);
    let roll = read(&render_pdf(&d, PdfFormat::Receipt80).unwrap());
    assert_eq!(roll.len(), 1);
    assert_eq!(roll[0].1, expected_roll(&d, COLUMNS_80MM));
}

/// Image XObjects in the PDF, with their pixel size.
fn images(pdf: &[u8]) -> Vec<(i64, i64)> {
    let doc = lopdf::Document::load_mem(pdf).unwrap();
    doc.objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .filter(|s| s.dict.get(b"Subtype").and_then(|t| t.as_name()).ok() == Some(b"Image".as_slice()))
        .map(|s| {
            (
                s.dict.get(b"Width").unwrap().as_i64().unwrap(),
                s.dict.get(b"Height").unwrap().as_i64().unwrap(),
            )
        })
        .collect()
}

/// SET-001: the logo sits at the top of sale and refund receipts on both papers; the text
/// is unchanged, the roll is taller by the logo, and a Z summary has none.
#[test]
fn the_logo_is_drawn_above_the_receipt_and_the_text_is_unchanged() {
    use pos_receipts::pdf::render_pdf_with_logo;
    let logo = pos_receipts::logo::prepare(include_bytes!("fixtures/logo-800x600.jpg")).unwrap();
    let d = doc("sale");
    let plain = render_pdf(&d, PdfFormat::Receipt80).unwrap();
    let with = render_pdf_with_logo(&d, PdfFormat::Receipt80, Some(&logo)).unwrap();
    assert!(images(&plain).is_empty());
    assert_eq!(
        images(&with),
        vec![(512, 384)],
        "embedded once, at the stored size"
    );
    let (a, b) = (read(&plain), read(&with));
    assert_eq!(a[0].1, b[0].1, "the same lines");
    let grew = b[0].0.1 - a[0].0.1;
    assert!(
        grew > f64::from(20.0 * MM) && grew < f64::from(30.0 * MM),
        "taller by the logo: {grew}"
    );

    let a4 = render_pdf_with_logo(&d, PdfFormat::A4, Some(&logo)).unwrap();
    assert_eq!(images(&a4).len(), 1);
    assert_eq!(read(&a4)[0].1, read(&render_pdf(&d, PdfFormat::A4).unwrap())[0].1);

    let z = render_pdf_with_logo(&doc("z_summary"), PdfFormat::Receipt80, Some(&logo)).unwrap();
    assert!(images(&z).is_empty(), "no logo on a Z summary");
}

/// A Z summary on A4 is laid out from its section, not as receipt lines: each figure sits
/// on one line with its label (its count in its own column), the tables are in the printed
/// summary's order, and the copy, sandbox, over/short and empty cases read as they should.
#[test]
fn a_z_summary_on_a4_is_laid_out_from_its_section() {
    let d = doc("z_summary");
    let pdf = render_pdf(&d, PdfFormat::A4).unwrap();
    let f = fonts(&pdf);
    assert!(
        f.contains("NotoSans-Regular")
            && f.contains("NotoSans-Bold")
            && !f.iter().any(|n| n.contains("Mono")),
        "proportional fonts, not the receipt grid: {f:?}"
    );
    let pages = read(&pdf);
    assert_eq!(pages.len(), 1);
    let lines = &pages[0].1;
    let at = |want: &str| {
        lines
            .iter()
            .position(|l| l == want)
            .unwrap_or_else(|| panic!("{want:?} not in {lines:#?}"))
    };
    // Every figure of the printed summary, by its label, in the same order.
    let order: Vec<usize> = [
        "Corner Shop Z summary",
        "1 High Street No. R01-Z-0007",
        "Opened 2026-01-01 08:58 by Olu",
        "Closed 2026-01-01 17:30 by Mia",
        "Takings Count Amount",
        "Sales 12 123.45",
        "incl. tax 20.57",
        "Discounts given -3.00",
        "Cash rounding 0.02",
        "Returns 2 -6.50",
        "Payments taken Count Amount",
        "Card (external) 3 38.45",
        "Cash 9 80.00",
        "QR payment 1 5.00",
        "Refunds paid Count Amount",
        "Card (external) 1 -4.00",
        "Cash 1 -2.50",
        "Cash in the drawer Amount",
        "Opening float 100.00",
        "+ Cash from sales 80.00",
        "- Cash refunds -2.50",
        "Expected cash 177.50",
        "Counted cash 177.00",
        "Variance (short) -0.50",
        "Card machine and bank app Amount",
        "Card (external) 36.95",
        "more than the till +2.50",
        "QR payment not checked",
        "50p coin found under the drawer after the count",
        "R01-Z-0007",
    ]
    .iter()
    .map(|w| at(w))
    .collect();
    assert!(order.is_sorted(), "out of order: {order:?}\n{lines:#?}");
    // The receipt-width lines are not what is drawn.
    assert!(
        !lines
            .iter()
            .any(|l| l.contains("Z SUMMARY") || l.contains("EXPECTED CASH"))
    );

    // A reprint from a sandbox till, nothing taken, counted over, with a long note.
    let mut quiet = d.clone();
    quiet.copy = pos_receipts::document::CopyKind::Reprint;
    quiet.sandbox = true;
    let z = quiet.z.as_mut().unwrap();
    z.totals.tenders.clear();
    z.totals.refunds.clear();
    z.totals.discount_total = pos_domain::Money::ZERO;
    z.totals.rounding_total = pos_domain::Money::ZERO;
    z.variance = pos_domain::Money::from_minor(25);
    z.note = Some("word ".repeat(60).trim_end().to_owned());
    let lines = read(&render_pdf(&quiet, PdfFormat::A4).unwrap())
        .into_iter()
        .flat_map(|(_, l)| l)
        .collect::<Vec<_>>();
    // (The right-hand header column reads back on the same line as the shop's details.)
    for want in ["REPRINT", "PRACTICE, NOT REAL", "None", "Variance (over) +0.25"] {
        assert!(
            lines
                .iter()
                .any(|l| l == want || l.ends_with(&format!(" {want}"))),
            "{want:?} not in {lines:#?}"
        );
    }
    assert!(
        !lines
            .iter()
            .any(|l| l.starts_with("Refunds paid") || l.starts_with("Discounts given"))
    );
    // The note wraps inside the margins and loses no word.
    let words: usize = lines
        .iter()
        .filter(|l| l.starts_with("word"))
        .map(|l| l.split(' ').count())
        .sum();
    assert_eq!(words, 60);
    assert!(lines.iter().filter(|l| l.starts_with("word")).count() >= 2);

    // Even: "Variance 0.00".
    let mut even = d;
    even.z.as_mut().unwrap().variance = pos_domain::Money::ZERO;
    let lines = read(&render_pdf(&even, PdfFormat::A4).unwrap()).remove(0).1;
    assert!(lines.iter().any(|l| l == "Variance 0.00"), "{lines:#?}");
}

/// The filled rectangles on each page, as (left, width) in points, grouped by the path
/// they were filled in (one group per barcode). Read from the page content streams.
fn filled_rects(pdf: &[u8]) -> Vec<Vec<Vec<(f64, f64)>>> {
    let doc = lopdf::Document::load_mem(pdf).unwrap();
    let num = |o: &lopdf::Object| match o {
        lopdf::Object::Integer(i) => *i as f64,
        lopdf::Object::Real(r) => f64::from(*r),
        other => panic!("not a number: {other:?}"),
    };
    doc.get_pages()
        .into_values()
        .map(|page| {
            let content = doc.get_page_content(page).unwrap();
            let ops = lopdf::content::Content::decode(&content).unwrap().operations;
            let mut groups = Vec::new();
            let mut subpaths: Vec<Vec<f64>> = Vec::new();
            for op in ops {
                match op.operator.as_str() {
                    "m" => subpaths.push(vec![num(&op.operands[0])]),
                    "l" => {
                        if let Some(p) = subpaths.last_mut() {
                            p.push(num(&op.operands[0]));
                        }
                    }
                    "re" => {
                        let (x, w) = (num(&op.operands[0]), num(&op.operands[2]));
                        subpaths.push(vec![x, x + w]);
                    }
                    "f" | "f*" => {
                        let rects: Vec<(f64, f64)> = std::mem::take(&mut subpaths)
                            .into_iter()
                            .map(|xs| {
                                let lo = xs.iter().copied().fold(f64::INFINITY, f64::min);
                                let hi = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                                (lo, hi - lo)
                            })
                            .collect();
                        groups.push(rects);
                    }
                    "S" | "s" | "n" | "B" | "B*" | "b" | "b*" => subpaths.clear(),
                    _ => {}
                }
            }
            groups
        })
        .collect()
}

/// Turns bars back into Code 128 modules: the narrowest bar is one module.
fn modules_of(rects: &[(f64, f64)]) -> Vec<bool> {
    let mut rects = rects.to_vec();
    rects.sort_by(|a, b| a.0.total_cmp(&b.0));
    let module = rects.iter().map(|r| r.1).fold(f64::INFINITY, f64::min);
    let x0 = rects[0].0;
    let mut out = Vec::new();
    for (x, w) in rects {
        let start = ((x - x0) / module).round() as usize;
        let width = (w / module).round() as usize;
        assert!(
            (w / module - width as f64).abs() < 0.01,
            "bar of {w} is not whole modules of {module}"
        );
        out.resize(start, false);
        out.extend(std::iter::repeat_n(true, width));
    }
    out
}

/// E13-T04: the receipt number is drawn as a Code 128 barcode (vector bars, start, check
/// and stop symbols) with the number in text below it, on both rolls and on A4, for sales,
/// refunds and Z summaries.
#[test]
fn the_receipt_number_is_drawn_as_code128_bars() {
    for name in ["sale", "return", "z_summary"] {
        let d = doc(name);
        let want = pos_receipts::code128::modules(&d.barcode).unwrap();
        let bars = pos_receipts::code128::bars(&d.barcode).unwrap();
        for format in [PdfFormat::Receipt58, PdfFormat::Receipt80, PdfFormat::A4] {
            let pdf = render_pdf(&d, format).unwrap();
            let pages = filled_rects(&pdf);
            let groups: Vec<&Vec<(f64, f64)>> = pages.iter().flatten().collect();
            assert_eq!(groups.len(), 1, "{name} {format:?}: one barcode");
            let rects = groups[0];
            assert_eq!(
                rects.len(),
                bars.len(),
                "{name} {format:?}: one rectangle per bar"
            );
            assert_eq!(modules_of(rects), want, "{name} {format:?}: {}", d.barcode);
            // At least 0.25 mm a module, and inside the page with its quiet zones.
            let module = rects.iter().map(|r| r.1).fold(f64::INFINITY, f64::min);
            assert!(
                module >= f64::from(0.25 * MM) - 1e-3,
                "{name} {format:?}: {module}"
            );
            let left = rects.iter().map(|r| r.0).fold(f64::INFINITY, f64::min);
            let right = rects.iter().map(|r| r.0 + r.1).fold(0.0, f64::max);
            let page_w = read(&pdf)[0].0.0;
            assert!(
                left >= 10.0 * module && right <= page_w - 10.0 * module,
                "{name} {format:?}"
            );
            // The number is still there in text, under the bars.
            let text: Vec<String> = read(&pdf).into_iter().flat_map(|(_, l)| l).collect();
            assert!(text.contains(&d.barcode), "{name} {format:?}: {text:?}");
        }
    }
    // A number too long for the paper, or not ASCII, is printed as text only.
    let mut d = doc("sale");
    d.barcode = "R01-ABCDEFGHIJKLMNOPQRST".into();
    let pdf = render_pdf(&d, PdfFormat::Receipt58).unwrap();
    assert!(filled_rects(&pdf).iter().all(Vec::is_empty));
    assert!(read(&pdf)[0].1.contains(&d.barcode));
    d.barcode = "R01-Ž".into();
    let pdf = render_pdf(&d, PdfFormat::A4).unwrap();
    assert!(filled_rects(&pdf).iter().all(Vec::is_empty));
}

/// The characters on the first page with their position (baseline y, x).
fn placed_chars(pdf: &[u8]) -> Vec<(f64, f64, String)> {
    let doc = lopdf::Document::load_mem(pdf).unwrap();
    let mut out = Lines::default();
    pdf_extract::output_doc(&doc, &mut out).unwrap();
    out.pages.swap_remove(0).1
}

/// D-02: a line mixing Arabic with a Latin brand and digits is drawn in display order: the
/// Arabic name reads right to left (its first word rightmost), "Rani 250" stays left to
/// right in the middle, and the amounts stay in their column. (pdf-extract reports each
/// character at the start of the run it was drawn in, which is enough to see the order.)
#[test]
fn mixed_arabic_and_latin_lines_are_drawn_right_to_left() {
    let mut d = doc("sale");
    d.lines[0].name = "عصير Rani 250 مل".into();
    for format in [PdfFormat::Receipt58, PdfFormat::Receipt80, PdfFormat::A4] {
        let pdf = render_pdf(&d, format).unwrap();
        let chars = placed_chars(&pdf);
        // The name's line: the baseline the Arabic letters are on.
        let y = chars
            .iter()
            .find(|(_, _, s)| s == "م")
            .expect("the name is drawn")
            .0;
        let x_of = |c: &str| {
            let xs: Vec<f64> = chars
                .iter()
                .filter(|(cy, _, s)| s == c && (cy - y).abs() < 1.0)
                .map(|(_, x, _)| *x)
                .collect();
            assert_eq!(xs.len(), 1, "{format:?}: {c} once");
            xs[0]
        };
        let (rani, n) = (x_of("R"), x_of("n"));
        // "Rani 250" is one left-to-right run (the run starts at its R).
        assert!((rani - n).abs() < 0.01, "{format:?}");
        // "مل" (ml), last in the text, is drawn left of it; "عصير" (juice), first, right.
        for c in ["م", "ل"] {
            assert!(x_of(c) < rani, "{format:?}: {c} left of Rani");
        }
        for c in ["ع", "ص", "ي"] {
            assert!(x_of(c) > rani, "{format:?}: {c} right of Rani");
        }
        if format != PdfFormat::A4 {
            assert!(
                read(&pdf)[0].1.iter().any(|l| l == "2 x 2.50 5.00"),
                "{format:?}: the amount line is unchanged"
            );
        }
    }
}
