//! What can be computed about the colours in `theme.json`: that words can be read on what they
//! stand on, and that the tints of products stay apart, also for colour-blind people.

#![allow(clippy::disallowed_types)] // Colours are measured in floating point.

use serde_json::Value;

const TINTS: [&str; 8] = [
    "slate", "blue", "teal", "green", "amber", "clay", "rose", "violet",
];

/// Linear light, 0 to 1.
type Rgb = [f32; 3];

fn theme(look: &str) -> impl Fn(&str) -> Rgb + use<> {
    theme_in("blue", look)
}

/// The theme of a shop with this colour.
fn theme_in(colour: &str, look: &str) -> impl Fn(&str) -> Rgb + use<> {
    let all: Value = serde_json::from_str(&pos_app::brand::theme_in(colour)).unwrap();
    let colours = all["cssVars"][look].clone();
    move |name| {
        let says = colours[name]
            .as_str()
            .unwrap_or_else(|| panic!("no colour {name}"));
        parse(says).unwrap_or_else(|| panic!("{name}: {says}"))
    }
}

/// Opaque colours only: `oklch(l c h)` and `#rrggbb`.
fn parse(says: &str) -> Option<Rgb> {
    if let Some(hex) = says.strip_prefix('#') {
        let part = |at: usize| {
            let v = f32::from(u8::from_str_radix(hex.get(at..at + 2)?, 16).ok()?) / 255.0;
            Some(if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            })
        };
        return Some([part(0)?, part(2)?, part(4)?]);
    }
    let parts: Vec<f32> = says
        .strip_prefix("oklch(")?
        .strip_suffix(')')?
        .split(' ')
        .map(|n| n.parse().ok())
        .collect::<Option<_>>()?;
    let [l, c, h] = parts.try_into().ok()?;
    let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
    let cube = |v: f32| v * v * v;
    let (l, m, s) = (
        cube(l + 0.396_337_78 * a + 0.215_803_76 * b),
        cube(l - 0.105_561_346 * a - 0.063_854_17 * b),
        cube(l - 0.089_484_18 * a - 1.291_485_5 * b),
    );
    Some(
        [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
        .map(|v| v.clamp(0.0, 1.0)),
    )
}

/// WCAG's contrast, 1 to 21.
fn contrast(a: Rgb, b: Rgb) -> f32 {
    let light = |[r, g, b]: Rgb| 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// How far apart two colours look, in OKLab × 100.
fn apart(a: Rgb, b: Rgb) -> f32 {
    let lab = |[r, g, b]: Rgb| {
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        ]
    };
    let (a, b) = (lab(a), lab(b));
    let square = |n: usize| (a[n] - b[n]) * (a[n] - b[n]);
    (square(0) + square(1) + square(2)).sqrt() * 100.0
}

/// As people without red or without green cones see it (Machado and others, 2009).
fn colour_blind(c: Rgb, without: &[[f32; 3]; 3]) -> Rgb {
    without.map(|row| (row[0] * c[0] + row[1] * c[1] + row[2] * c[2]).clamp(0.0, 1.0))
}

const NO_RED: [[f32; 3]; 3] = [
    [0.152_286, 1.052_583, -0.204_868],
    [0.114_503, 0.786_281, 0.099_216],
    [-0.003_882, -0.048_116, 1.051_998],
];
const NO_GREEN: [[f32; 3]; 3] = [
    [0.367_322, 0.860_646, -0.227_968],
    [0.280_085, 0.672_501, 0.047_413],
    [-0.011_82, 0.042_94, 0.968_881],
];

#[test]
fn words_can_be_read_on_what_they_stand_on() {
    for (name, _) in pos_app::brand::COLOURS {
        readable_in(name);
    }
}

/// Whatever colour an owner mixes, or a logo has: from white to black and through every hue.
#[test]
fn words_can_be_read_in_any_colour_a_shop_can_have() {
    let steps = ["00", "33", "66", "99", "cc", "ff"];
    for r in steps {
        for g in steps {
            for b in steps {
                readable_in(&format!("#{r}{g}{b}"));
            }
        }
    }
}

fn readable_in(shops: &str) {
    for look in ["light", "dark"] {
        let colour = theme_in(shops, look);
        let mut pairs: Vec<(String, String)> = Vec::new();
        for on in [
            "background",
            "card",
            "popover",
            "sidebar",
            "muted",
            "accent",
            "selected",
        ] {
            pairs.push(("foreground".into(), on.into()));
            pairs.push(("muted-foreground".into(), on.into()));
        }
        for ink in ["positive", "warning", "destructive", "selected-foreground"] {
            pairs.extend(["card", "background", "selected"].map(|on| (ink.into(), on.into())));
        }
        for (ink, on) in [
            ("primary-foreground", "primary"),
            ("destructive-foreground", "destructive"),
            ("positive", "positive-soft"),
            ("warning", "warning-soft"),
            ("destructive", "danger-soft"),
            ("foreground", "positive-soft"),
            ("foreground", "warning-soft"),
            ("foreground", "danger-soft"),
        ] {
            pairs.push((ink.into(), on.into()));
        }
        pairs.extend(TINTS.map(|t| (format!("tint-{t}-ink"), format!("tint-{t}"))));
        for (ink, on) in pairs {
            let ratio = contrast(colour(&ink), colour(&on));
            assert!(ratio >= 4.5, "{shops}, {look}: {ink} on {on} is {ratio:.2} to 1");
        }
        // What marks the thing to press, and the one that has the keyboard.
        for shape in ["primary", "ring"] {
            for on in ["background", "card", "muted"] {
                let ratio = contrast(colour(shape), colour(on));
                assert!(
                    ratio >= 3.0,
                    "{shops}, {look}: {shape} on {on} is {ratio:.2} to 1"
                );
            }
        }
    }
}

/// An icon and a name stand beside every tint, so it only has to help: enough that two of them
/// are not taken for one.
#[test]
fn the_tints_stay_apart() {
    for look in ["light", "dark"] {
        let colour = theme(look);
        let inks = TINTS.map(|t| colour(&format!("tint-{t}-ink")));
        for (eyes, least, see) in [
            ("all colours", 8.0, None),
            ("no red", 5.0, Some(&NO_RED)),
            ("no green", 5.0, Some(&NO_GREEN)),
        ] {
            for i in 0..inks.len() {
                for j in i + 1..inks.len() {
                    let [a, b] = [inks[i], inks[j]].map(|c| see.map_or(c, |see| colour_blind(c, see)));
                    let far = apart(a, b);
                    assert!(
                        far >= least,
                        "{look}, {eyes}: {} and {} are {far:.1} apart",
                        TINTS[i],
                        TINTS[j]
                    );
                }
            }
        }
    }
}
