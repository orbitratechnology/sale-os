//! The NUL character: JSON can say `\u0000`, but text that holds one is cut short or refused by
//! much of what may read it later, so the cloud accepts none.

const ESCAPED: &str = "\\u0000";

/// Where the text of a JSON document has one.
fn places(json: &str) -> impl Iterator<Item = usize> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        while let Some(found) = json[at..].find('\\') {
            let here = at + found;
            if json[here..].starts_with(ESCAPED) {
                at = here + ESCAPED.len();
                return Some(here);
            }
            // `\\u0000` is a backslash and then plain text. What is escaped may be any character
            // where the document is not JSON after all.
            at = here + 1 + json[here + 1..].chars().next().map_or(0, char::len_utf8);
        }
        None
    })
}

pub fn in_json(json: &str) -> bool {
    places(json).next().is_some()
}

/// The document with the replacement character in place of each.
pub fn replaced(json: &str) -> String {
    let (mut out, mut from) = (String::with_capacity(json.len()), 0);
    for at in places(json) {
        out.push_str(&json[from..at]);
        out.push('\u{fffd}');
        from = at + ESCAPED.len();
    }
    out + &json[from..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_nul_is_found() {
        for (json, clean) in [
            (r#""a\u0000b""#, r#""a�b""#),
            (r#""\\\u0000\u0000""#, r#""\\��""#),
            (r#""\\u0000""#, r#""\\u0000""#),
            (r#""\n\u0001""#, r#""\n\u0001""#),
            (r"\", r"\"),
            (r"\é\u0000", r"\é�"),
        ] {
            assert_eq!(replaced(json), clean);
            assert_eq!(in_json(json), json != clean, "{json}");
        }
    }
}
