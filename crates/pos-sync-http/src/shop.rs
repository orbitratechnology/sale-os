//! A till's way to the shop's main till (ADR-041), over the shop's own network: finding it, joining it
//! with a code, and finding it again when its address has changed.
//!
//! The main till has a certificate that nobody else vouches for. The till that joins learns it then, by
//! the proof that both know the code ([`pos_sync::shop`]), and accepts no other from that day on.

use pos_sync::shop::{Hello, Invitation, JoinRequest, Joined, JoiningTill, PORT, PORTS};
use reqwest::StatusCode;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::task::JoinSet;

/// How long a computer in the same shop may take to answer at all.
const KNOCK: Duration = Duration::from_millis(700);
/// Knocking at so many doors at a time.
const AT_ONCE: usize = 100;

/// The main till on the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MainTill {
    pub address: String,
    pub port: u16,
    /// The SHA-256 of its certificate.
    pub certificate: [u8; 32],
}

impl MainTill {
    pub fn url(&self) -> String {
        format!("https://{}:{}", self.address, self.port)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum JoinError {
    /// No main till answers on this network.
    #[error("no main till was found on this network")]
    NotFound,
    #[error("the code is wrong, was used, or is too old")]
    Code,
    #[error("this till is a copy of the main till")]
    Copy,
    #[error("{0}")]
    Failed(String),
}

/// Accepts one certificate, whoever vouches for it; before the till knows which, it accepts any and
/// remembers it. That the other side has its key is checked either way.
#[derive(Debug)]
struct OneCertificate {
    wanted: Option<[u8; 32]>,
    seen: Arc<Mutex<Option<[u8; 32]>>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for OneCertificate {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let this: [u8; 32] = Sha256::digest(certificate).into();
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(this);
        if self.wanted.is_none_or(|wanted| wanted == this) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let known = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, certificate, signed, known)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let known = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, certificate, signed, known)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

type Seen = Arc<Mutex<Option<[u8; 32]>>>;

/// A web client for the main till alone.
fn client(wanted: Option<[u8; 32]>) -> Result<(reqwest::Client, Seen), String> {
    let provider = Arc::new(ring::default_provider());
    let seen = Seen::default();
    let tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(OneCertificate {
            wanted,
            seen: seen.clone(),
            provider,
        }))
        .with_no_client_auth();
    let http = reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        // The shop's own network: no way through anything else.
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    Ok((http, seen))
}

/// One that accepts this certificate only.
pub(crate) fn pinned(certificate: [u8; 32]) -> Result<reqwest::Client, String> {
    client(Some(certificate)).map(|(http, _)| http)
}

/// This device's own addresses in the networks it is in. Nothing is sent.
pub fn own_addresses() -> Vec<Ipv4Addr> {
    // Which of its addresses the system would use to get there; somewhere in each kind of network.
    const THERE: [[u8; 4]; 7] = [
        [192, 168, 1, 1],
        [192, 168, 0, 1],
        [10, 0, 0, 1],
        [172, 16, 0, 1],
        [192, 168, 43, 1],
        [169, 254, 1, 1],
        [1, 1, 1, 1],
    ];
    let mut all = BTreeSet::new();
    for there in THERE {
        let own = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            .and_then(|s| s.connect((Ipv4Addr::from(there), 9)).map(|()| s))
            .and_then(|s| s.local_addr());
        if let Ok(SocketAddr::V4(own)) = own
            && (own.ip().is_private() || own.ip().is_link_local())
        {
            all.insert(*own.ip());
        }
    }
    all.into_iter().collect()
}

/// Everybody who may be beside one of these addresses: a shop's network has 254 at most, as a rule.
fn neighbours(own: &[Ipv4Addr]) -> Vec<Ipv4Addr> {
    let nets: BTreeSet<[u8; 3]> = own
        .iter()
        .map(|a| {
            let [a, b, c, _] = a.octets();
            [a, b, c]
        })
        .collect();
    nets.into_iter()
        .flat_map(|[a, b, c]| (1..=254).map(move |d| Ipv4Addr::new(a, b, c, d)))
        .collect()
}

/// Those of `hosts` where something listens, and on which of the ports.
async fn knock(hosts: Vec<Ipv4Addr>, ports: Vec<u16>) -> Vec<SocketAddr> {
    let doors = hosts
        .into_iter()
        .flat_map(|h| ports.clone().into_iter().map(move |p| SocketAddr::from((h, p))));
    let (mut open, mut under_way) = (Vec::new(), JoinSet::new());
    for door in doors {
        if under_way.len() >= AT_ONCE
            && let Some(Ok(Some(there))) = under_way.join_next().await
        {
            open.push(there);
        }
        under_way.spawn(async move {
            let knocked = tokio::net::TcpStream::connect(door);
            let answer = tokio::time::timeout(KNOCK, knocked).await;
            matches!(answer, Ok(Ok(_))).then_some(door)
        });
    }
    while let Some(answer) = under_way.join_next().await {
        open.extend(answer.ok().flatten());
    }
    open
}

/// The main till at this address, if there is one; with `wanted`, that one only.
async fn ask(there: SocketAddr, wanted: Option<[u8; 32]>) -> Option<MainTill> {
    let (http, seen) = client(wanted).ok()?;
    let hello = http
        .get(format!("https://{there}/shop/hello"))
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .ok()?;
    let hello: Hello = hello.json().await.ok()?;
    let certificate = (*seen.lock().unwrap_or_else(PoisonError::into_inner))?;
    (hello.sale_os >= 1).then(|| MainTill {
        address: there.ip().to_string(),
        port: there.port(),
        certificate,
    })
}

async fn ask_all(doors: Vec<SocketAddr>, wanted: Option<[u8; 32]>) -> Vec<MainTill> {
    let mut asking = JoinSet::new();
    for door in doors {
        asking.spawn(ask(door, wanted));
    }
    let mut found = Vec::new();
    while let Some(answer) = asking.join_next().await {
        found.extend(answer.ok().flatten());
    }
    found
}

fn ports(first: u16) -> Vec<u16> {
    let mut all = vec![first];
    all.extend((0..PORTS).map(|n| PORT + n).filter(|p| *p != first));
    all
}

/// Whether the main till answers where it was.
pub async fn is_there(main: &MainTill) -> bool {
    let Ok(at) = format!("{}:{}", main.address, main.port).parse() else {
        return false;
    };
    ask(at, Some(main.certificate)).await.is_some()
}

/// Looks for the main till of this certificate on the networks this device is in: the router gave it
/// another address, or it is another computer now. `own`: this device's addresses.
pub async fn find_again(main: &MainTill, own: &[Ipv4Addr]) -> Option<MainTill> {
    let hosts = neighbours(own);
    // Where it was heard before first; the other ports only when it is nowhere there.
    for ports in [vec![main.port], ports(main.port)[1..].to_vec()] {
        let doors = knock(hosts.clone(), ports).await;
        if let Some(found) = ask_all(doors, Some(main.certificate)).await.into_iter().next() {
            return Some(found);
        }
    }
    None
}

/// Joins the main till that the code is of.
///
/// # Errors
/// [`JoinError`]. Nothing changed on this till.
pub async fn join(invited: &Invitation, till: JoiningTill) -> Result<(MainTill, Joined), JoinError> {
    // Where the scanned code says it is; else, or when it is not there any more, the whole network.
    let said: Vec<SocketAddr> = invited
        .addresses
        .iter()
        .filter_map(|a| format!("{a}:{}", invited.port).parse().ok())
        .collect();
    let mut found = ask_all(said, None).await;
    if found.is_empty() {
        let hosts = neighbours(&own_addresses());
        found = ask_all(knock(hosts, ports(invited.port)).await, None).await;
    }
    if found.is_empty() {
        return Err(JoinError::NotFound);
    }
    // Two shops can be in one network: the code is of one of them.
    let mut why = JoinError::NotFound;
    for main in found {
        match join_this(&main, invited, till.clone()).await {
            Ok(joined) => return Ok((main, joined)),
            Err(e) => why = e,
        }
    }
    Err(why)
}

async fn join_this(main: &MainTill, invited: &Invitation, till: JoiningTill) -> Result<Joined, JoinError> {
    let failed = |e: String| JoinError::Failed(e);
    let http = pinned(main.certificate).map_err(failed)?;
    // Another one each time; its end is random.
    let nonce = uuid::Uuid::now_v7().simple().to_string();
    let request = JoinRequest {
        proof: invited.code.joins(&main.certificate, &nonce, &till),
        nonce: nonce.clone(),
        till,
    };
    let answer = http
        .post(format!("{}/shop/join", main.url()))
        .json(&request)
        .send()
        .await
        .map_err(|_| JoinError::NotFound)?;
    match answer.status() {
        StatusCode::CREATED => {}
        StatusCode::FORBIDDEN => return Err(JoinError::Code),
        StatusCode::CONFLICT => return Err(JoinError::Copy),
        status => return Err(failed(format!("the main till answered {status}"))),
    }
    let joined: Joined = answer.json().await.map_err(|e| failed(e.to_string()))?;
    // Whoever does not know the code cannot say this: it is not the main till that answered.
    if !invited.code.answers_is(&main.certificate, &nonce, &joined.proof) {
        return Err(JoinError::Code);
    }
    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_neighbours_are_those_of_every_network() {
        let own = [
            Ipv4Addr::new(192, 168, 1, 20),
            Ipv4Addr::new(192, 168, 1, 21),
            Ipv4Addr::new(10, 0, 5, 7),
        ];
        let all = neighbours(&own);
        assert_eq!(all.len(), 2 * 254);
        assert!(all.contains(&Ipv4Addr::new(10, 0, 5, 254)) && all.contains(&own[0]));
        assert!(neighbours(&[]).is_empty());
        let ports = ports(PORT + 2);
        assert_eq!((ports[0], ports.len()), (PORT + 2, 4));
    }
}
