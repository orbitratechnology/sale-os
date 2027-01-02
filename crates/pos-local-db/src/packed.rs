//! Events and receipts are kept packed (ADR-045). They are JSON that says the same words again and
//! again, a third of what a busy till holds, and every backup has all of them.
//!
//! What is packed is the text and nothing else: it comes back byte for byte. Each is packed by itself
//! against a sample of what such texts look like ([`SAMPLES`]), so one can be read without the others.
//!
//! In the database a packed text stands in the column `packed`, and [`GONE`] in the column where the text
//! was. A text that does not get smaller stays where it was.

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

/// What stands in the column of a text that is packed: JSON, as the column asks for, and nothing that
/// could be taken for an event or a receipt.
pub const GONE: &str = "null";

/// What texts are packed against. **A sample that was ever in a release must never change**, or what was
/// packed with it cannot be read: a better one is added after it. (A test holds on to them.)
const SAMPLES: [&[u8]; 1] = [include_bytes!("packed/sample-1.txt")];
/// The one new texts are packed with.
const NOW: u8 = 1;

/// The form, the sample, the check number of the text and its length.
const HEAD: usize = 1 + 1 + 4 + 4;
const FORM: u8 = 1;
/// Longer than any event may be (`pos_sync`), and than any receipt.
const LONGEST: usize = 64 * 1024 * 1024;
/// 32 KiB back is as far as the packing looks.
const WINDOW: u8 = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PackedError {
    #[error("it was packed by a newer version of the app")]
    Newer,
    #[error("a packed text is damaged")]
    Damaged,
}

fn sample(number: u8) -> Option<&'static [u8]> {
    SAMPLES.get(usize::from(number).checked_sub(1)?).copied()
}

/// The text packed, or `None` when it is no smaller so.
pub fn pack(text: &str) -> Option<Vec<u8>> {
    let length = u32::try_from(text.len()).ok()?;
    let mut out = Vec::with_capacity(text.len() / 4 + HEAD + 64);
    out.extend([FORM, NOW]);
    out.extend(crc32fast::hash(text.as_bytes()).to_le_bytes());
    out.extend(length.to_le_bytes());
    let mut c = Compress::new_with_window_bits(Compression::new(6), false, WINDOW);
    c.set_dictionary(sample(NOW)?).ok()?;
    loop {
        let read = usize::try_from(c.total_in()).ok()?;
        out.reserve(256);
        match c.compress_vec(text.as_bytes().get(read..)?, &mut out, FlushCompress::Finish) {
            Ok(Status::StreamEnd) => break,
            Ok(_) if out.len() < text.len() => {}
            _ => return None,
        }
    }
    // Nothing takes the place of a text that does not come back as it was.
    (out.len() < text.len() && unpack(&out).as_deref() == Ok(text)).then_some(out)
}

pub fn unpack(packed: &[u8]) -> Result<String, PackedError> {
    use PackedError::{Damaged, Newer};
    let (head, rest) = packed.split_at_checked(HEAD).ok_or(Damaged)?;
    if head[0] != FORM {
        return Err(Newer);
    }
    let sample = sample(head[1]).ok_or(Newer)?;
    let number = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let length = usize::try_from(number(6)).map_err(|_| Damaged)?;
    if length > LONGEST {
        return Err(Damaged);
    }
    let mut d = Decompress::new_with_window_bits(false, WINDOW);
    d.set_dictionary(sample).map_err(|_| Damaged)?;
    // One more than it says, to notice when there is more. A text of ours is packed to a twentieth at
    // the least: what says much more than that is damaged, and is given no room.
    let mut out = Vec::with_capacity(length.min(rest.len().saturating_mul(1_100)) + 1);
    let end = d.decompress_vec(rest, &mut out, FlushDecompress::Finish);
    if !matches!(end, Ok(Status::StreamEnd)) || out.len() != length || crc32fast::hash(&out) != number(2) {
        return Err(Damaged);
    }
    String::from_utf8(out).map_err(|_| Damaged)
}

/// What goes into the two columns.
pub fn columns(text: String) -> (String, Option<Vec<u8>>) {
    match pack(&text) {
        Some(packed) => (GONE.to_owned(), Some(packed)),
        None => (text, None),
    }
}

/// The text, from the two columns.
pub fn text(column: String, packed: Option<Vec<u8>>) -> Result<String, PackedError> {
    match packed {
        Some(packed) => unpack(&packed),
        None => Ok(column),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// If this fails, a sample was changed. Put it back, and add another one after it.
    #[test]
    fn a_sample_never_changes() {
        let now: Vec<_> = SAMPLES.iter().map(|s| (s.len(), crc32fast::hash(s))).collect();
        assert_eq!(now, [(30965, 0x8dcaf3ae)]);
    }

    /// Something packed against the first sample, by another program that knows zlib: it is read for ever.
    #[test]
    fn what_was_packed_before_is_read() {
        let old = include_bytes!("packed/first.bin");
        assert_eq!(unpack(old).unwrap(), include_str!("packed/first.json"));
    }

    #[test]
    fn a_sale_takes_a_quarter_of_its_room() {
        let sale = include_str!("packed/first.json");
        let packed = pack(sale).unwrap();
        assert!(
            packed.len() * 4 < sale.len(),
            "{} of {}",
            packed.len(),
            sale.len()
        );
        assert_eq!(columns(sale.to_owned()).0, GONE);
    }

    #[test]
    fn what_does_not_get_smaller_stays_as_it_is() {
        for short in ["{}", "", "null"] {
            assert_eq!(pack(short), None);
            let (column, packed) = columns(short.to_owned());
            assert_eq!(text(column, packed).unwrap(), short);
        }
    }

    #[test]
    fn what_is_damaged_is_never_read_as_something_else() {
        let sale = include_str!("packed/first.json");
        let whole = pack(sale).unwrap();
        for n in 0..whole.len() {
            assert!(unpack(&whole[..n]).is_err());
            let mut bytes = whole.clone();
            bytes[n] ^= 0x21;
            if let Ok(read) = unpack(&bytes) {
                assert_eq!(read, sale, "byte {n}");
            }
        }
        let mut newer = whole;
        newer[1] = 9;
        assert_eq!(unpack(&newer), Err(PackedError::Newer));
        newer[0] = 2;
        assert_eq!(unpack(&newer), Err(PackedError::Newer));
    }

    proptest! {
        #[test]
        fn every_text_comes_back(text in "\\PC{0,400}", times in 1..40_usize) {
            let text = text.repeat(times);
            if let Some(packed) = pack(&text) {
                prop_assert_eq!(unpack(&packed).unwrap(), text);
            }
        }
    }
}
