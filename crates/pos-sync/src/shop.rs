//! Joining the shop's main till over the shop's own network (ADR-041): what the two tills say to each
//! other, and how each knows that the other one knows the code.
//!
//! The main till shows a code of 12 characters. It is random (60 bits), good once and for ten minutes,
//! and never sent. The till that joins proves that it knows the code, and proves it for the certificate it
//! sees: whoever sits between the two has another certificate, so what they hear is worth nothing at the
//! main till, and they cannot answer as it would.

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Where the main till listens; the next three when that one is taken.
pub const PORT: u16 = 47_811;
pub const PORTS: u16 = 4;
/// Minutes a code is good for.
pub const CODE_MINUTES: u32 = 10;

/// No I, L, O or U: nobody has to guess what was meant.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const LENGTH: usize = 12;
const SCANNED: &str = "SALEOS:JOIN:";

/// A code to join with. Never logged.
#[derive(Clone, PartialEq, Eq)]
pub struct JoinCode([u8; LENGTH]);

impl std::fmt::Debug for JoinCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JoinCode([REDACTED])")
    }
}

impl JoinCode {
    /// Out of random bytes; five bits of each count.
    pub fn new(random: [u8; LENGTH]) -> Self {
        Self(random.map(|b| LETTERS[usize::from(b % 32)]))
    }

    /// "K7MP-4QXR-9TWH".
    pub fn text(&self) -> String {
        let all = String::from_utf8_lossy(&self.0);
        format!("{}-{}-{}", &all[..4], &all[4..8], &all[8..])
    }

    /// As a person types it: capitals or not, with or without dashes, O for 0 and I or L for 1.
    pub fn parse(text: &str) -> Option<Self> {
        let typed: Option<Vec<u8>> = text
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| {
                let c = match c.to_ascii_uppercase() {
                    'O' => '0',
                    'I' | 'L' => '1',
                    c => c,
                };
                u8::try_from(c).ok().filter(|c| LETTERS.contains(c))
            })
            .collect();
        typed?.try_into().ok().map(Self)
    }

    fn mac(&self, says: &[u8], certificate: &[u8; 32], nonce: &[u8], about: &[u8]) -> Hmac<Sha256> {
        // Any length is a key of an HMAC.
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.0).unwrap_or_else(|e| unreachable!("{e}"));
        for part in [says, certificate, nonce, about] {
            mac.update(&(part.len() as u64).to_be_bytes());
            mac.update(part);
        }
        mac
    }

    /// The till that joins knows the code. `certificate`: the SHA-256 of the one it sees.
    pub fn joins(&self, certificate: &[u8; 32], nonce: &str, till: &JoiningTill) -> String {
        hex(&self.joins_mac(certificate, nonce, till).finalize().into_bytes())
    }

    fn joins_mac(&self, certificate: &[u8; 32], nonce: &str, till: &JoiningTill) -> Hmac<Sha256> {
        let about = Sha256::digest(serde_json::to_vec(till).unwrap_or_default());
        self.mac(b"a till joins", certificate, nonce.as_bytes(), &about)
    }

    /// Whether a proof is right, in the same time whatever is wrong with it.
    pub fn joins_is(&self, certificate: &[u8; 32], request: &JoinRequest) -> bool {
        unhex(&request.proof).is_some_and(|proof| {
            self.joins_mac(certificate, &request.nonce, &request.till)
                .verify_slice(&proof)
                .is_ok()
        })
    }

    /// The main till knows it too.
    pub fn answers(&self, certificate: &[u8; 32], nonce: &str) -> String {
        hex(&self
            .mac(b"the main till answers", certificate, nonce.as_bytes(), b"")
            .finalize()
            .into_bytes())
    }

    pub fn answers_is(&self, certificate: &[u8; 32], nonce: &str, proof: &str) -> bool {
        unhex(proof).is_some_and(|proof| {
            self.mac(b"the main till answers", certificate, nonce.as_bytes(), b"")
                .verify_slice(&proof)
                .is_ok()
        })
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// What the main till's QR code says: the code, and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invitation {
    pub code: JoinCode,
    /// Empty when the code was typed: the network is searched then.
    pub addresses: Vec<String>,
    pub port: u16,
}

impl Invitation {
    pub fn text(&self) -> String {
        let code = self.code.text().replace('-', "");
        format!("{SCANNED}{code}:{}:{}", self.port, self.addresses.join("/"))
    }

    /// What was scanned or typed.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let Some(scanned) = text.to_ascii_uppercase().strip_prefix(SCANNED).map(str::to_owned) else {
            return Some(Self {
                code: JoinCode::parse(text)?,
                addresses: Vec::new(),
                port: PORT,
            });
        };
        let mut parts = scanned.splitn(3, ':');
        Some(Self {
            code: JoinCode::parse(parts.next()?)?,
            port: parts.next()?.parse().ok()?,
            addresses: parts
                .next()?
                .split('/')
                .filter(|a| a.parse::<std::net::Ipv4Addr>().is_ok())
                .map(str::to_owned)
                .collect(),
        })
    }
}

/// The till that wants to join.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoiningTill {
    /// The shop it is of now. The main till's own: it was of this shop before, and keeps what it has.
    pub business_id: Uuid,
    pub register_id: Uuid,
    /// Empty: the main till gives it one.
    pub register_name: String,
    pub register_code: String,
    pub installation_id: Uuid,
    pub app_version: String,
    /// "windows", "android": for the list of tills.
    pub os: String,
}

/// `POST /shop/join`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRequest {
    /// Drawn anew each time.
    pub nonce: String,
    pub proof: String,
    pub till: JoiningTill,
}

/// The main till let it in. Never logged; never derive Debug.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Joined {
    /// Shows that it is the main till that answers.
    pub proof: String,
    pub business_id: Uuid,
    pub business_name: String,
    /// It was of this shop before.
    pub again: bool,
    pub device_id: Uuid,
    pub register_id: Uuid,
    pub register_name: String,
    pub register_code: String,
    pub location_id: Uuid,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    /// Another one once the main till came back from a backup.
    pub epoch: String,
    /// The shop sells for real, so a till that is new to it does too.
    pub live: bool,
}

/// `GET /shop/hello`: there is a main till here. Whose, it does not say.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub sale_os: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(n: u8) -> JoinCode {
        JoinCode::new(std::array::from_fn(|i| {
            n.wrapping_mul(31).wrapping_add(u8::try_from(i).unwrap() * 7)
        }))
    }

    fn till() -> JoiningTill {
        JoiningTill {
            business_id: Uuid::from_u128(1),
            register_id: Uuid::from_u128(2),
            register_name: "Till 2".into(),
            register_code: "R01".into(),
            installation_id: Uuid::from_u128(3),
            app_version: "0.1.0".into(),
            os: "android".into(),
        }
    }

    #[test]
    fn a_code_is_read_as_people_type_it() {
        let c = code(5);
        let text = c.text();
        assert_eq!((text.len(), text.matches('-').count()), (14, 2));
        for typed in [text.clone(), text.to_lowercase(), text.replace('-', " ")] {
            assert_eq!(JoinCode::parse(&typed), Some(c.clone()));
        }
        assert_eq!(
            JoinCode::parse("OIL0-1110-0000"),
            JoinCode::parse("0110-1110-0000")
        );
        for wrong in ["", "K7MP", "K7MP-4QXR-9TWHX", "K7MP-4QXR-9TWU", "K7MP-4QXR-9TW!"] {
            assert_eq!(JoinCode::parse(wrong), None, "{wrong}");
        }
        assert_eq!(format!("{c:?}"), "JoinCode([REDACTED])");
    }

    #[test]
    fn an_invitation_says_where_the_main_till_is() {
        let there = Invitation {
            code: code(9),
            addresses: vec!["192.168.1.20".into(), "10.0.0.4".into()],
            port: PORT,
        };
        assert_eq!(Invitation::parse(&there.text()), Some(there.clone()));
        assert_eq!(
            Invitation::parse(&there.text().to_lowercase()),
            Some(there.clone())
        );
        let typed = Invitation::parse(&there.code.text()).unwrap();
        assert_eq!((typed.code, typed.addresses.len()), (there.code, 0));
        assert!(Invitation::parse("SALEOS:KEY:0000").is_none());
    }

    #[test]
    fn a_proof_is_for_one_code_one_certificate_and_one_till() {
        let (c, here, between) = (code(1), [7; 32], [8; 32]);
        let request = JoinRequest {
            nonce: "abc".into(),
            proof: c.joins(&here, "abc", &till()),
            till: till(),
        };
        assert!(c.joins_is(&here, &request));
        assert!(
            !c.joins_is(&between, &request),
            "heard by someone between the two"
        );
        assert!(!code(2).joins_is(&here, &request), "another code");
        let mut other = request.clone();
        other.till.register_id = Uuid::from_u128(9);
        assert!(!c.joins_is(&here, &other), "another till");
        other = request.clone();
        other.nonce = "abd".into();
        assert!(!c.joins_is(&here, &other), "another time");
        for bad in ["", "zz", "ab"] {
            other = request.clone();
            other.proof = bad.into();
            assert!(!c.joins_is(&here, &other));
        }
        let answer = c.answers(&here, "abc");
        assert!(c.answers_is(&here, "abc", &answer));
        assert!(!c.answers_is(&between, "abc", &answer) && !c.answers_is(&here, "abd", &answer));
        assert_ne!(answer, request.proof, "one is not good for the other");
    }
}
