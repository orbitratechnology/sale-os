//! The lock on the entries of a ZIP, as 7-Zip, WinRAR and WinZip open it ("AE-2"): AES-256 in
//! counter mode, sealed with HMAC-SHA1. Windows' own viewer lists the names and opens nothing.
//!
//! The format stretches a password 1,000 times and no more, which is little today. So the till
//! suggests one drawn at random, and takes none that is short.

use aes::Aes256;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockEncrypt, KeyInit};
use hmac::{Hmac, Mac};
use sha1::Sha1;

const SALT: usize = 16;
const ROUNDS: u32 = 1_000;
const BLOCK: usize = 16;
/// What stands before the sealed bytes of an entry: its salt, and two bytes that tell a wrong
/// password at once.
pub(crate) const HEAD: usize = SALT + 2;
/// What stands after them.
pub(crate) const SEAL: usize = 10;

/// The fewest characters of a password someone made up.
pub const SHORTEST: usize = 12;

/// The extra field that says so: version 2, "AE", AES-256, and deflate inside.
pub(crate) const EXTRA: [u8; 11] = [0x01, 0x99, 7, 0, 2, 0, b'A', b'E', 3, 8, 0];
/// "See the extra field", in place of the way an entry is packed.
pub(crate) const METHOD: u16 = 99;

/// PBKDF2 with HMAC-SHA1: the key of the cipher, the key of the seal and the two bytes.
fn stretched(password: &[u8], salt: &[u8]) -> [u8; 66] {
    let mut out = [0; 66];
    // An HMAC takes a key of any length.
    let Ok(keyed) = <Hmac<Sha1> as Mac>::new_from_slice(password) else {
        return out;
    };
    for (n, part) in (1_u32..).zip(out.chunks_mut(20)) {
        let mut first = keyed.clone();
        first.update(salt);
        first.update(&n.to_be_bytes());
        let mut round = first.finalize().into_bytes();
        let mut sum = round;
        for _ in 1..ROUNDS {
            let mut next = keyed.clone();
            next.update(&round);
            round = next.finalize().into_bytes();
            sum.iter_mut().zip(round).for_each(|(s, r)| *s ^= r);
        }
        part.copy_from_slice(&sum[..part.len()]);
    }
    out
}

/// One entry being locked.
pub(crate) struct Lock {
    cipher: Aes256,
    counter: u128,
    pad: [u8; BLOCK],
    used: usize,
    seal: Hmac<Sha1>,
}

impl Lock {
    /// With a salt of its own; the bytes stand before the entry's.
    pub(crate) fn new(password: &str) -> std::io::Result<(Self, [u8; HEAD])> {
        let mut salt = [0; SALT];
        getrandom::fill(&mut salt).map_err(|e| std::io::Error::other(e.to_string()))?;
        Self::with_salt(password, salt)
    }

    fn with_salt(password: &str, salt: [u8; SALT]) -> std::io::Result<(Self, [u8; HEAD])> {
        let keys = stretched(password.as_bytes(), &salt);
        let mut head = [0; HEAD];
        head[..SALT].copy_from_slice(&salt);
        head[SALT..].copy_from_slice(&keys[64..]);
        let lock = Self {
            cipher: Aes256::new(GenericArray::from_slice(&keys[..32])),
            counter: 0,
            pad: [0; BLOCK],
            used: BLOCK,
            seal: <Hmac<Sha1> as Mac>::new_from_slice(&keys[32..64]).map_err(std::io::Error::other)?,
        };
        Ok((lock, head))
    }

    pub(crate) fn apply(&mut self, bytes: &mut [u8]) {
        for b in bytes.iter_mut() {
            if self.used == BLOCK {
                // The counter begins at 1 and grows from its first byte on.
                self.counter += 1;
                let mut block = GenericArray::from(self.counter.to_le_bytes());
                self.cipher.encrypt_block(&mut block);
                self.pad = block.into();
                self.used = 0;
            }
            *b ^= self.pad[self.used];
            self.used += 1;
        }
        self.seal.update(bytes);
    }

    pub(crate) fn finish(self) -> [u8; SEAL] {
        let whole = self.seal.finalize().into_bytes();
        let mut out = [0; SEAL];
        out.copy_from_slice(&whole[..SEAL]);
        out
    }
}

/// A password nobody has to think of: four groups of four, 80 bits, without letters and digits that
/// are taken for one another.
pub fn suggested_password() -> std::io::Result<String> {
    const LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    let mut drawn = [0_u8; 16];
    getrandom::fill(&mut drawn).map_err(|e| std::io::Error::other(e.to_string()))?;
    let mut out = String::with_capacity(19);
    for (n, b) in drawn.iter().enumerate() {
        if n > 0 && n % 4 == 0 {
            out.push('-');
        }
        out.push(char::from(LETTERS[usize::from(b % 32)]));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6070 has no case of 1,000 rounds; this one was worked out with OpenSSL.
    #[test]
    fn the_password_is_stretched_as_others_do_it() {
        let got = stretched(b"correct horse", b"0123456789abcdef");
        let hex: String = got[..20].iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "6947c4dafc7943bce06dbd23c78f4068da575104");
    }

    #[test]
    fn suggested_passwords_differ_and_are_long_enough() {
        let (a, b) = (suggested_password().unwrap(), suggested_password().unwrap());
        assert_ne!(a, b);
        assert_eq!(a.len(), 19);
        assert!(a.len() >= SHORTEST && !a.contains(['0', 'O', '1', 'I']));
    }
}
