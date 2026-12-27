//! Finds a barcode in a photo.

use rxing::{BarcodeFormat, DecodeHints};
use std::collections::HashSet;

/// Enough to tell the narrowest bars of a code that fills half the photo, and quick to search.
pub const LONGEST_SIDE: i32 = 1600;

/// What shops put on goods and on their own labels and receipts.
const KINDS: [BarcodeFormat; 8] = [
    BarcodeFormat::EAN_13,
    BarcodeFormat::EAN_8,
    BarcodeFormat::UPC_A,
    BarcodeFormat::UPC_E,
    BarcodeFormat::CODE_128,
    BarcodeFormat::CODE_39,
    BarcodeFormat::ITF,
    BarcodeFormat::QR_CODE,
];

/// The code in a JPEG or PNG, in any of its four directions.
pub fn read(photo: &[u8]) -> Option<String> {
    let grey = image::load_from_memory(photo)
        .map_err(|e| log::warn!("the photo could not be read: {e}"))
        .ok()?
        .into_luma8();
    let (width, height) = grey.dimensions();
    let mut hints = DecodeHints {
        PossibleFormats: Some(HashSet::from(KINDS)),
        TryHarder: Some(true),
        ..DecodeHints::default()
    };
    let found =
        rxing::helpers::detect_in_luma_with_hints(grey.into_raw(), width, height, None, &mut hints).ok()?;
    let code = found.getText().trim();
    (!code.is_empty()).then(|| code.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GrayImage, ImageFormat, Luma, imageops};
    use rxing::{BarcodeFormat, MultiFormatWriter, Writer};
    use std::io::Cursor;

    /// A label on a grey counter, a little uneven, as a camera sees it.
    fn photo(code: &str, kind: &BarcodeFormat, turn: fn(&GrayImage) -> GrayImage) -> Vec<u8> {
        let label = MultiFormatWriter.encode(code, kind, 380, 200).expect("a code");
        let mut shot = GrayImage::from_fn(1000, 700, |x, y| {
            Luma([150 + u8::try_from((x + y) % 23).expect("small")])
        });
        for x in 0..label.width() {
            for y in 0..label.height() {
                let ink = if label.get(x, y) { 40 } else { 225 };
                shot.put_pixel(x + 300, y + 240, Luma([ink]));
            }
        }
        let shot = imageops::blur(&turn(&shot), 0.8);
        let mut bytes = Vec::new();
        shot.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Jpeg)
            .expect("a JPEG");
        bytes
    }

    #[test]
    fn finds_the_codes_shops_use_whichever_way_they_are_held() {
        for (code, kind) in [
            ("4791234567891", BarcodeFormat::EAN_13),
            ("40170725", BarcodeFormat::EAN_8),
            ("SHELF-0042", BarcodeFormat::CODE_128),
            ("R01-000123", BarcodeFormat::QR_CODE),
        ] {
            for turn in [
                Clone::clone,
                imageops::rotate90,
                imageops::rotate180,
                imageops::rotate270,
            ] {
                assert_eq!(read(&photo(code, &kind, turn)).as_deref(), Some(code), "{kind}");
            }
        }
    }

    #[test]
    fn a_photo_without_a_code_or_that_is_no_photo_gives_nothing() {
        let mut bytes = Vec::new();
        GrayImage::from_pixel(400, 300, Luma([128]))
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .expect("a PNG");
        assert_eq!(read(&bytes), None);
        assert_eq!(read(b"not a photo"), None);
    }
}
