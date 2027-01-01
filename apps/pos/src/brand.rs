//! The shop's own colour. The owner picks one; what says "press this" and "this one is chosen" is
//! made from it, light enough or dark enough to be read on, in the light and in the dark. Money,
//! warnings and the pictures keep their colours: what they say must not depend on the shop.

use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use serde_json::Value;

/// The colours that are offered, by the name they are kept under. The first is ours.
pub const COLOURS: [(&str, &str); 10] = [
    ("blue", "#2563eb"),
    ("indigo", "#5145e5"),
    ("violet", "#7c3aed"),
    ("plum", "#a21caf"),
    ("rose", "#d3245f"),
    ("orange", "#c2410c"),
    ("amber", "#a16207"),
    ("green", "#15803d"),
    ("teal", "#0f766e"),
    ("graphite", "#334155"),
];

/// Where this device keeps the colour it showed last: the window opens in it, before the shop's data
/// is read.
const KEPT: &str = "colour";

const THEME: &str = include_str!("../theme.json");

pub fn colour_name(colour: &str) -> String {
    match colour {
        "blue" => t!("colours.blue"),
        "indigo" => t!("colours.indigo"),
        "violet" => t!("colours.violet"),
        "plum" => t!("colours.plum"),
        "rose" => t!("colours.rose"),
        "orange" => t!("colours.orange"),
        "amber" => t!("colours.amber"),
        "green" => t!("colours.green"),
        "teal" => t!("colours.teal"),
        "graphite" => t!("colours.graphite"),
        _ => t!("colours.own"),
    }
}

/// `#rrggbb` of a colour by its name, or of one the shop mixed itself.
pub fn hex(colour: &str) -> &str {
    COLOURS
        .iter()
        .find(|(name, _)| *name == colour)
        .map_or(colour, |(_, hex)| hex)
}

/// The app's theme in the shop's colour. An unknown one is ours.
pub fn theme_in(colour: &str) -> String {
    let parsed = Oklch::parse(hex(colour));
    let (Some(own), Ok(mut theme)) = (
        parsed.filter(|_| hex(colour) != COLOURS[0].1),
        serde_json::from_str::<Value>(THEME),
    ) else {
        return THEME.to_owned();
    };
    for look in ["light", "dark"] {
        let Some(vars) = theme["cssVars"][look].as_object_mut() else {
            continue;
        };
        let dark = look == "dark";
        let on = |name: &str| vars.get(name).and_then(Value::as_str).and_then(Oklch::parse);
        let grounds: Vec<Oklch> = ["background", "card", "muted"]
            .into_iter()
            .filter_map(on)
            .collect();
        let made = Made::of(own, dark, &grounds);
        for (names, value) in [
            (&["primary", "sidebar-primary"][..], made.primary),
            (&["ring", "sidebar-ring", "chart-1"][..], made.ring),
            (&["selected", "sidebar-accent"][..], made.selected),
            (&["selected-foreground"][..], made.selected_ink),
        ] {
            for name in names {
                vars.insert((*name).to_owned(), Value::String(value.hex()));
            }
        }
    }
    theme.to_string()
}

/// Shows the shop's colour from now on, on every screen.
pub fn show(colour: &str) {
    if let Ok(tokens) = nsh_base::tokens_of(Some(&theme_in(colour))) {
        set_tokens(tokens);
    }
    let _ = Storage::set_item(KEPT, colour);
}

/// Shows what was shown here last, until the shop's data says what it is.
pub fn restore() {
    if let Some(colour) = Storage::get_item(KEPT) {
        show(&colour);
    }
}

/// The colours that are made from the shop's.
struct Made {
    /// Behind white words.
    primary: Oklch,
    /// Around what has the keyboard.
    ring: Oklch,
    /// Behind what is chosen, and the words on it that say so.
    selected: Oklch,
    selected_ink: Oklch,
}

impl Made {
    fn of(own: Oklch, dark: bool, grounds: &[Oklch]) -> Self {
        const WHITE: Oklch = Oklch {
            l: 1.0,
            c: 0.0,
            h: 0.0,
        };
        // White words stand on it, and it stands on the page: as near to what was picked as both
        // allow. Words come first.
        let primary = own.darker_until(|c| c.contrast(WHITE) >= 4.6);
        let primary = if grounds.iter().all(|g| primary.contrast(*g) >= 3.05) {
            primary
        } else {
            primary
                .lighter_until(|c| grounds.iter().all(|g| c.contrast(*g) >= 3.05) || c.contrast(WHITE) < 4.55)
        };
        if dark {
            let selected = Oklch {
                l: 0.3,
                c: own.c.min(0.06),
                ..own
            };
            let ink = Oklch {
                l: 0.8,
                c: own.c.min(0.1),
                ..own
            };
            Self {
                primary,
                ring: Oklch {
                    l: 0.68,
                    c: own.c.min(0.18),
                    ..own
                },
                selected,
                selected_ink: ink.lighter_until(|c| c.contrast(selected) >= 4.6),
            }
        } else {
            let selected = Oklch {
                l: 0.96,
                c: own.c.min(0.022),
                ..own
            };
            Self {
                primary,
                ring: primary,
                selected,
                selected_ink: primary.darker_until(|c| c.contrast(selected) >= 4.9),
            }
        }
    }
}

/// A colour by how light and how strong it looks, and its hue.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Oklch {
    l: f32,
    c: f32,
    h: f32,
}

impl Oklch {
    /// `#rrggbb`.
    fn parse(hex: &str) -> Option<Self> {
        let hex = hex.strip_prefix('#').filter(|h| h.len() == 6)?;
        let part = |at: usize| {
            let v = f32::from(u8::from_str_radix(hex.get(at..at + 2)?, 16).ok()?) / 255.0;
            Some(if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            })
        };
        let (r, g, b) = (part(0)?, part(2)?, part(4)?);
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let (light, a, b) = (
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        );
        Some(Self {
            l: light,
            c: a.hypot(b),
            h: b.atan2(a),
        })
    }

    /// Linear light; a colour no screen can show is made weaker until one can.
    fn rgb(self) -> [f32; 3] {
        let mut c = self.c;
        loop {
            let (a, b) = (c * self.h.cos(), c * self.h.sin());
            let cube = |v: f32| v * v * v;
            let (l, m, s) = (
                cube(self.l + 0.396_337_78 * a + 0.215_803_76 * b),
                cube(self.l - 0.105_561_346 * a - 0.063_854_17 * b),
                cube(self.l - 0.089_484_18 * a - 1.291_485_5 * b),
            );
            let rgb = [
                4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
                -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
                -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
            ];
            if c <= 0.0 || rgb.iter().all(|v| (-0.001..=1.001).contains(v)) {
                return rgb.map(|v| v.clamp(0.0, 1.0));
            }
            c = (c - 0.004).max(0.0);
        }
    }

    fn hex(self) -> String {
        let byte = |v: f32| {
            let v = if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            // Between 0 and 255 after this, whatever it was.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            {
                (v * 255.0).round().clamp(0.0, 255.0) as u8
            }
        };
        let [r, g, b] = self.rgb().map(byte);
        format!("#{r:02x}{g:02x}{b:02x}")
    }

    /// WCAG's contrast, 1 to 21.
    fn contrast(self, other: Self) -> f32 {
        let light = |c: Self| {
            let [r, g, b] = c.rgb();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (light(self), light(other));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn darker_until(self, fits: impl Fn(Self) -> bool) -> Self {
        self.stepped(-0.005, fits)
    }

    fn lighter_until(self, fits: impl Fn(Self) -> bool) -> Self {
        self.stepped(0.005, fits)
    }

    fn stepped(mut self, by: f32, fits: impl Fn(Self) -> bool) -> Self {
        while !fits(self) && (0.0..=1.0).contains(&(self.l + by)) {
            self.l += by;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_comes_back_as_it_was() {
        for (_, hex) in COLOURS {
            assert_eq!(Oklch::parse(hex).unwrap().hex(), hex);
        }
        assert_eq!(Oklch::parse("blue"), None);
        assert_eq!(Oklch::parse("#12345"), None);
    }

    #[test]
    fn what_is_offered_is_shown_as_it_is() {
        for (name, hex) in COLOURS {
            let theme: Value = serde_json::from_str(&theme_in(name)).unwrap();
            assert_eq!(theme["cssVars"]["light"]["primary"], hex, "{name}");
        }
        assert_eq!(theme_in("no such colour"), THEME);
    }
}
