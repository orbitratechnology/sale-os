//! QR codes as pictures, for a customer's phone to read from a screen.

use base64::Engine;
use image::{GrayImage, ImageFormat, Luma};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use qrcodegen::{QrCode, QrCodeEcc};

/// Around the code, in its own squares: without it cameras do not find it.
const EDGE: i32 = 4;
/// How many dots a square has: sharp also where the picture is shown large.
const DOTS: i32 = 10;

/// `text` as a code, in a PNG. `None`: too long for one.
fn png(text: &str) -> Option<Vec<u8>> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let side = u32::try_from((code.size() + 2 * EDGE) * DOTS).ok()?;
    let at = |dot: u32| i32::try_from(dot).unwrap_or(i32::MAX) / DOTS - EDGE;
    let dots = GrayImage::from_fn(side, side, |x, y| {
        Luma([if code.get_module(at(x), at(y)) { 0 } else { 255 }])
    });
    let mut png = std::io::Cursor::new(Vec::new());
    dots.write_to(&mut png, ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

fn picture(text: &str) -> Option<ImageSrc> {
    let bytes = base64::engine::general_purpose::STANDARD.encode(png(text)?);
    Some(format!("data:image/png;base64,{bytes}").into())
}

/// The code of `text`, `side` wide. Always dark on white, in the dark theme too: many bank apps read
/// nothing else.
pub fn qr(
    name: impl Fn() -> String + 'static,
    text: impl Fn() -> Option<String> + 'static,
    side: impl Fn() -> f32 + Copy + 'static,
) -> View {
    let text = computed(text);
    let shown = computed(move || text.with(|t| t.as_deref().and_then(picture)));
    view()
        .size(move || px(side()))
        .flex_shrink(0.0)
        .overflow_hidden()
        .rounded(px(16.0))
        .accessible(true)
        .role(AccessibilityRole::Image)
        .label(move || SharedString::from(name()))
        .child(dynamic(move || {
            shown
                .get()
                .map(|src| image(src).size(move || px(side())).into_element())
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera reads back what the picture was made of.
    #[test]
    fn what_is_drawn_reads_back() {
        let text = "00020101021226300012lk.lankaqr.0011060010020015204541153031445406394.635802LK5912NUWAN STORES\
                    6007COLOMBO62140110R01-7F3A2C6304ABCD";
        let dots = image::load_from_memory(&png(text).unwrap()).unwrap().to_luma8();
        let (w, h) = dots.dimensions();
        let read = rxing::helpers::detect_in_luma(dots.into_raw(), w, h, Some(rxing::BarcodeFormat::QR_CODE));
        assert_eq!(read.unwrap().getText(), text);
    }
}
