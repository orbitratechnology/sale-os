//! Photos of products (CAT-010). They stay on the till that took them: small square JPEGs in
//! its own database, so its backups carry them.

use super::*;
use crate::{ApiError, AppServices};
use pos_domain::ProductId;
use pos_domain::catalog::Look;

/// A stored photo is this many pixels a side: sharp on the largest tile of a dense screen.
pub const PHOTO_SIDE: u32 = 320;
/// A picture larger than this is refused before anything reads it.
const MAX_BYTES: usize = 25 * 1024 * 1024;
/// A square of ours is smaller than this, whatever is on it.
const READY_BYTES: usize = 100_000;
/// Pictures with more pixels are refused: a small file can claim a huge one.
const MAX_PIXELS: u64 = 60_000_000;

/// Why a picture cannot be used: `details.field` is `photo` and `details.value` is the reason.
fn refused(why: &str, message: &str) -> ApiError {
    let mut e = ApiError::coded(pos_domain::ErrorCode::ValidationFailed, message);
    e.details = Some(Box::new(crate::error::ErrorDetails {
        field: Some("photo".into()),
        value: Some(why.into()),
        ..crate::error::ErrorDetails::default()
    }));
    e
}

/// A picture on the customer's screen is at most this many pixels a side.
const DISPLAY_SIDE: u32 = 1920;

/// Turns the picture the way it was held, cuts the middle square out of it, shrinks it and
/// writes a JPEG of about 20 KB. A see-through picture gets a white ground. One that is ready
/// already stays as it is.
pub fn photo_prepare(input: &[u8]) -> Result<Vec<u8>, ApiError> {
    use image::imageops::FilterType;
    let (picture, ready) = opened(input, |w, h| (w, h) == (PHOTO_SIDE, PHOTO_SIDE))?;
    if ready && input.len() <= READY_BYTES {
        return Ok(input.to_vec());
    }
    jpeg(
        &picture.resize_to_fill(PHOTO_SIDE, PHOTO_SIDE, FilterType::Triangle),
        82,
    )
}

/// The same for the customer's screen: the whole picture, as large as a screen shows it.
fn display_prepare(input: &[u8]) -> Result<Vec<u8>, ApiError> {
    use image::imageops::FilterType;
    let (picture, _) = opened(input, |_, _| false)?;
    if picture.width().max(picture.height()) <= DISPLAY_SIDE {
        return jpeg(&picture, 85);
    }
    jpeg(
        &picture.resize(DISPLAY_SIDE, DISPLAY_SIDE, FilterType::Triangle),
        85,
    )
}

/// A JPEG of it; a see-through picture gets a white ground.
fn jpeg(picture: &image::DynamicImage, quality: u8) -> Result<Vec<u8>, ApiError> {
    use image::{Rgb, RgbImage};
    let flat = if picture.color().has_alpha() {
        let on = picture.to_rgba8();
        RgbImage::from_fn(picture.width(), picture.height(), |x, y| {
            let [r, g, b, a] = on.get_pixel(x, y).0;
            let over = |c: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
            Rgb([over(r), over(g), over(b)])
        })
    } else {
        picture.to_rgb8()
    };
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&flat)
        .map_err(ApiError::internal)?;
    Ok(out)
}

/// The picture the way it was held, and whether it is one of ours by its format and `size`.
fn opened(input: &[u8], size: impl Fn(u32, u32) -> bool) -> Result<(image::DynamicImage, bool), ApiError> {
    use image::{DynamicImage, ImageDecoder, ImageReader};
    let unreadable = |_| refused("unreadable", "the picture could not be read");
    if input.len() > MAX_BYTES {
        return Err(refused("tooLarge", "the picture is larger than 25 MB"));
    }
    let reader = ImageReader::new(std::io::Cursor::new(input))
        .with_guessed_format()
        .map_err(|_| refused("notAnImage", "the file is not a picture"))?;
    if reader.format().is_none() {
        return Err(refused("notAnImage", "the file is not a picture"));
    }
    let ours = reader.format() == Some(image::ImageFormat::Jpeg);
    let mut decoder = reader.into_decoder().map_err(unreadable)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(refused("tooLarge", "the picture has too many pixels"));
    }
    let held = decoder.orientation().map_err(unreadable)?;
    let ready = ours && size(w, h) && held == image::metadata::Orientation::NoTransforms;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    picture.apply_orientation(held);
    Ok((picture, ready))
}

/// The shop's pictures for its customer's screen, in order. No one has to be signed in: the screen
/// shows them while nobody is.
pub async fn display_pictures_list(services: &AppServices) -> Result<Vec<uuid::Uuid>, ApiError> {
    services.app()?.config.display_pictures().await.map_err(err)
}

/// One of them, as JPEG bytes.
pub async fn display_picture_get(
    services: &AppServices,
    id: uuid::Uuid,
) -> Result<Option<Vec<u8>>, ApiError> {
    services.app()?.config.display_picture(id).await.map_err(err)
}

pub async fn display_picture_add(services: &AppServices, image: Vec<u8>) -> Result<(), ApiError> {
    let ctx = services.context().await?;
    ctx.authorize(pos_domain::Permission::SettingsEdit).map_err(err)?;
    let jpeg = tokio::task::spawn_blocking(move || display_prepare(&image))
        .await
        .map_err(ApiError::internal)??;
    services
        .app()?
        .config
        .set_display_picture(&ctx, None, Some(jpeg))
        .await
        .map_err(err)
}

pub async fn display_picture_remove(services: &AppServices, id: uuid::Uuid) -> Result<(), ApiError> {
    let ctx = services.context().await?;
    services
        .app()?
        .config
        .set_display_picture(&ctx, Some(id), None)
        .await
        .map_err(err)
}

/// Puts a picture (JPEG, PNG or WebP, any size) on a product, replacing the one it had.
pub async fn product_photo_set(
    services: &AppServices,
    product_id: ProductId,
    image: Vec<u8>,
) -> Result<(), ApiError> {
    let ctx = services.context().await?;
    ctx.authorize(pos_domain::Permission::CatalogEdit).map_err(err)?;
    let jpeg = tokio::task::spawn_blocking(move || photo_prepare(&image))
        .await
        .map_err(ApiError::internal)??;
    services
        .app()?
        .catalog
        .set_photo(&ctx, product_id, Some(jpeg))
        .await
        .map_err(err)
}

/// Takes the photo away; the product shows its icon again.
pub async fn product_photo_clear(services: &AppServices, product_id: ProductId) -> Result<(), ApiError> {
    let ctx = services.context().await?;
    services
        .app()?
        .catalog
        .set_photo(&ctx, product_id, None)
        .await
        .map_err(err)
}

/// The photo as JPEG bytes; `null` when it has none.
pub async fn product_photo_get(
    services: &AppServices,
    product_id: ProductId,
) -> Result<Option<Vec<u8>>, ApiError> {
    let ctx = services.context().await?;
    services.app()?.catalog.photo(&ctx, product_id).await.map_err(err)
}

/// The product a picture file is named after.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoMatchDto {
    pub product_id: ProductId,
    pub name: String,
    pub look: Look,
}

/// For each file name: the product whose barcode, SKU or name it carries, if exactly one does.
/// `4792210100101.jpg`, `TEA-200.png` and `ceylon tea 200g (2).jpg` all find theirs.
pub async fn product_photos_match(
    services: &AppServices,
    files: Vec<String>,
) -> Result<Vec<Option<PhotoMatchDto>>, ApiError> {
    crate::card_guard::check("product_photos_match", &serde_json::json!({"files": &files}))?;
    let ctx = services.context().await?;
    ctx.authorize(pos_domain::Permission::CatalogEdit).map_err(err)?;
    let catalog = &services.app()?.catalog;
    let mut found = Vec::with_capacity(files.len());
    for file in &files {
        let file = file.rsplit(['/', '\\']).next().unwrap_or_default();
        let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        // "tea (2)" is a second download of "tea".
        let stem = match stem.trim_end().strip_suffix(')').and_then(|s| s.rsplit_once('(')) {
            Some((name, n)) if !name.trim().is_empty() && n.chars().all(|c| c.is_ascii_digit()) => name,
            _ => stem,
        }
        .trim();
        let mut hit = catalog.lookup_code(&ctx, stem).await.map_err(err)?;
        if hit.is_none() {
            // Same letters and digits, whatever is between them.
            let bare = |s: &str| -> String {
                s.chars()
                    .filter(|c| c.is_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect()
            };
            // The search splits "200 g" where the file says "200g", so it looks for the words only.
            let words = stem
                .split(|c: char| c.is_ascii_punctuation() || c.is_whitespace())
                .filter(|w| !w.contains(|c: char| c.is_ascii_digit()))
                .collect::<Vec<_>>()
                .join(" ");
            let hits = catalog.search(&ctx, &words, 100).await.map_err(err)?;
            let mut same = hits.into_iter().filter(|h| bare(&h.name) == bare(stem));
            hit = same
                .next()
                .filter(|first| same.all(|h| h.product_id == first.product_id));
        }
        found.push(hit.map(|h| PhotoMatchDto {
            product_id: h.product_id,
            name: h.name,
            look: h.look,
        }));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};

    fn file(picture: DynamicImage, as_: ImageFormat) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut out, as_).unwrap();
        out.into_inner()
    }

    fn why(input: &[u8]) -> String {
        photo_prepare(input).unwrap_err().details.unwrap().value.unwrap()
    }

    #[test]
    fn a_picture_becomes_a_small_square() {
        // Left third red, middle green, right third blue: the middle is what stays.
        let wide = RgbImage::from_fn(1500, 500, |x, _| {
            Rgb(match x / 500 {
                0 => [255, 0, 0],
                1 => [0, 200, 0],
                _ => [0, 0, 255],
            })
        });
        for format in [ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::WebP] {
            let jpeg = photo_prepare(&file(wide.clone().into(), format)).unwrap();
            assert!(jpeg.len() < 60_000, "{} bytes", jpeg.len());
            let out = image::load_from_memory(&jpeg).unwrap().to_rgb8();
            assert_eq!(out.dimensions(), (PHOTO_SIDE, PHOTO_SIDE));
            for x in [10, 160, 310] {
                let [r, g, b] = out.get_pixel(x, 160).0;
                assert!(g > 150 && r < 60 && b < 60, "{format:?} at {x}: {r} {g} {b}");
            }
        }
    }

    #[test]
    fn see_through_becomes_white() {
        let clear = RgbaImage::from_pixel(400, 400, Rgba([0, 0, 0, 0]));
        let out =
            image::load_from_memory(&photo_prepare(&file(clear.into(), ImageFormat::Png)).unwrap()).unwrap();
        assert!(out.to_rgb8().get_pixel(100, 100).0.iter().all(|c| *c > 250));
    }

    #[test]
    fn what_is_not_a_usable_picture_is_refused() {
        assert_eq!(why(b"%PDF-1.7 not a picture at all"), "notAnImage");
        assert_eq!(why(b""), "notAnImage");
        assert_eq!(why(&vec![0; MAX_BYTES + 1]), "tooLarge");
        let mut cut = file(RgbImage::new(300, 300).into(), ImageFormat::Png);
        cut.truncate(60);
        assert_eq!(why(&cut), "unreadable");
        // A header that claims 100,000 × 100,000 pixels.
        let mut huge = file(RgbImage::new(10, 10).into(), ImageFormat::Png);
        huge[16..24].copy_from_slice(&[0, 1, 0x86, 0xA0, 0, 1, 0x86, 0xA0]);
        assert!(["tooLarge", "unreadable"].contains(&why(&huge).as_str()));
    }
}
