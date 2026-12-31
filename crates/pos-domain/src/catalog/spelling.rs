//! Words that somebody nearly typed: "biscit" for "biscuits" (CAT-012). Search asks for these only
//! when nothing holds what was typed, so a right spelling is never slowed down or changed.

/// How many slips a word of this length may have: a letter too many, too few, another one, or two
/// the wrong way round. Short words are too alike to guess at.
const fn slips_allowed(letters: usize) -> usize {
    match letters {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// The words nearest to what was typed, the nearest first and of those as near the ones given
/// first; at most `most`. Only the least number of slips that finds any counts. Typed is mostly
/// the beginning of a word, so a word's beginning is enough.
pub fn nearest<'a>(typed: &str, words: impl IntoIterator<Item = &'a str>, most: usize) -> Vec<&'a str> {
    let typed: Vec<char> = typed.chars().collect();
    let mut allowed = slips_allowed(typed.len());
    if allowed == 0 {
        return Vec::new();
    }
    let mut found: Vec<&str> = Vec::new();
    let (mut before, mut last, mut row) = (Vec::new(), Vec::new(), Vec::new());
    for word in words {
        let Some(slips) = slips(&typed, word, allowed, &mut before, &mut last, &mut row) else {
            continue;
        };
        if slips < allowed {
            allowed = slips;
            found.clear();
        }
        if found.len() < most && !found.contains(&word) {
            found.push(word);
        }
        if allowed == 0 && found.len() >= most {
            break;
        }
    }
    found
}

/// How many slips turn `typed` into the beginning of `word`, if no more than `most`. The three rows
/// are the caller's, so that a catalogue of words needs no memory of its own.
fn slips(
    typed: &[char],
    word: &str,
    most: usize,
    before: &mut Vec<usize>,
    last: &mut Vec<usize>,
    row: &mut Vec<usize>,
) -> Option<usize> {
    // One column per typed letter; a row for each letter of the word.
    last.clear();
    last.extend(0..=typed.len());
    let mut best = last[typed.len()];
    let mut previous = '\0';
    for (i, letter) in word.chars().enumerate() {
        // Longer than this, its beginning cannot get nearer.
        if i >= typed.len() + most {
            break;
        }
        row.clear();
        row.push(i + 1);
        for (j, &t) in typed.iter().enumerate() {
            let mut n = (last[j + 1] + 1)
                .min(row[j] + 1)
                .min(last[j] + usize::from(t != letter));
            if i > 0 && j > 0 && t == previous && typed[j - 1] == letter {
                n = n.min(before[j - 1] + 1);
            }
            row.push(n);
        }
        best = best.min(row[typed.len()]);
        if row.iter().all(|n| *n > most) {
            break;
        }
        previous = letter;
        std::mem::swap(before, last);
        std::mem::swap(last, row);
    }
    (best <= most).then_some(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const SHOP: [&str; 12] = [
        "biscuits",
        "black",
        "bread",
        "butter",
        "ceylon",
        "coconut",
        "milk",
        "panadol",
        "samba",
        "shampoo",
        "soap",
        "පාන්",
    ];

    fn near(typed: &str) -> Vec<&'static str> {
        nearest(typed, SHOP, 5)
    }

    #[test]
    fn what_people_type_in_a_hurry_finds_the_word() {
        for (typed, word) in [
            ("biscit", "biscuits"),
            ("biscuts", "biscuits"),
            ("buscuits", "biscuits"),
            ("bicsuits", "biscuits"),
            ("bred", "bread"),
            ("buter", "butter"),
            ("ceylan", "ceylon"),
            ("cocanut", "coconut"),
            ("coconutt", "coconut"),
            ("panadl", "panadol"),
            ("shampo", "shampoo"),
            ("shampooo", "shampoo"),
            ("mlik", "milk"),
        ] {
            assert_eq!(near(typed), [word], "{typed}");
        }
    }

    #[test]
    fn it_does_not_guess_wildly() {
        for typed in ["", "a", "so", "sop", "toothpaste", "xxxx", "4791234567891"] {
            assert!(near(typed).is_empty(), "{typed}: {:?}", near(typed));
        }
    }

    #[test]
    fn the_nearest_are_kept_and_the_farther_dropped() {
        // One slip to "soap", two to "samba".
        assert_eq!(
            nearest("soaps", ["samba", "soap", "soaped"], 5),
            ["soap", "soaped"]
        );
        assert_eq!(nearest("bread", ["breed", "bread", "bread"], 5), ["bread"]);
        assert_eq!(nearest("milks", ["milk", "milky", "mills"], 2), ["milk", "milky"]);
    }

    /// Slips as the definition says it, without any shortcut: over every beginning of the word.
    fn slowly(typed: &[char], word: &[char]) -> usize {
        fn whole(a: &[char], b: &[char]) -> usize {
            match (a, b) {
                ([], _) => b.len(),
                (_, []) => a.len(),
                ([x, a1 @ ..], [y, b1 @ ..]) => {
                    let mut n = (whole(a1, b) + 1)
                        .min(whole(a, b1) + 1)
                        .min(whole(a1, b1) + usize::from(x != y));
                    if let ([p, q, a2 @ ..], [r, s, b2 @ ..]) = (a, b)
                        && p == s
                        && q == r
                    {
                        n = n.min(whole(a2, b2) + 1);
                    }
                    n
                }
            }
        }
        (0..=word.len())
            .map(|n| whole(typed, &word[..n]))
            .min()
            .unwrap_or(0)
    }

    proptest! {
        #[test]
        fn slips_are_counted_as_defined(typed in "[abc]{0,6}", word in "[abc]{0,7}", most in 0usize..4) {
            let (t, w): (Vec<char>, Vec<char>) = (typed.chars().collect(), word.chars().collect());
            let n = slowly(&t, &w);
            let counted = slips(&t, &word, most, &mut Vec::new(), &mut Vec::new(), &mut Vec::new());
            prop_assert_eq!(counted, (n <= most).then_some(n));
        }
    }
}
