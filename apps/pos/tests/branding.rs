//! The shop's own colour, logo and customer's screen.

mod support;

use pos_app::brand;
use pos_runtime::api;
use support::{At, TestTill};

fn picture(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(w, h, image::Rgb(rgb))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    png.into_inner()
}

fn open(till: &mut TestTill) {
    till.keys(&["mod+,"]);
    till.press("Branding");
    till.see("Your colour");
    till.settle();
}

fn kept(till: &TestTill) -> pos_runtime::dto::BrandDto {
    till.run(api::app::app_bootstrap_state(&till.services))
        .unwrap()
        .workspace
        .unwrap()
        .brand
}

#[test]
fn a_colour_is_picked_and_kept() {
    let mut till = TestTill::stocked(At::Till);
    open(&mut till);
    till.press("role:radio[Green]");
    till.until("the colour is kept", |t| kept(t).colour == "green");
    // The arrows go through them too.
    till.settle();
    till.press("role:radio[Plum]");
    till.until("the other one", |t| kept(t).colour == "plum");
}

#[test]
fn the_logos_colour_can_be_taken() {
    let mut till = TestTill::stocked(At::Till);
    let logo = till.dir.path().join("our-logo.png");
    std::fs::write(&logo, picture(120, 60, [200, 30, 40])).unwrap();
    open(&mut till);
    assert!(!till.app.shows("Take the logo's colour"));
    till.files.choose(logo);
    till.press("Choose a logo…");
    till.press("Take the logo's colour");
    till.until("its colour is the shop's", |t| kept(t).colour == "#c81e28");
    assert!(kept(&till).has_logo);
}

#[test]
fn the_customers_screen_greets_as_the_owner_wrote() {
    let mut till = TestTill::stocked(At::Till);
    till.run(async {
        for rgb in [[30, 120, 60], [30, 60, 120]] {
            api::display_picture_add(&till.services, picture(640, 360, rgb))
                .await
                .unwrap();
        }
    });
    open(&mut till);
    till.see("Welcome");
    till.fill("label:Your greeting", "Ayubowan!\nOpen until 9");
    till.press("Save");
    till.until("the greeting is kept", |t| {
        kept(t).greeting == ["Ayubowan!", "Open until 9"]
    });
    // At once in the small picture of it.
    till.see("Open until 9");
    assert!(!till.app.shows("Welcome"));
    till.press("label:Take picture 1 away");
    till.until("one is left", |t| {
        t.run(api::display_pictures_list(&t.services)).unwrap().len() == 1
    });
}

#[test]
fn every_kind_of_shop_starts_with_a_colour_that_is_offered() {
    use pos_app::till::shop::{SHOPS, profile};
    for kind in SHOPS {
        let colour = profile(kind).colour;
        assert!(brand::COLOURS.iter().any(|(name, _)| *name == colour), "{kind}");
    }
}
