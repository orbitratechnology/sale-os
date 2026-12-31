//! Both drives on this computer, to look at Sale OS's screens without being registered (docs/drives.md).
//! It says yes to every code after some seconds.

use drive_stand_in::{CLIENT_ID, CLIENT_SECRET, Of, StandIn};
use std::time::Duration;

#[tokio::main]
async fn main() {
    let (google, microsoft) = (
        StandIn::start(Of::Google).await,
        StandIn::start(Of::Microsoft).await,
    );
    println!("export POS_GOOGLE_CLIENT_ID={CLIENT_ID} POS_GOOGLE_CLIENT_SECRET={CLIENT_SECRET}");
    println!("export POS_ONEDRIVE_CLIENT_ID={CLIENT_ID}");
    println!(
        "export POS_GOOGLE_AT={} POS_ONEDRIVE_AT={}",
        google.url(),
        microsoft.url()
    );
    let wait = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(10);
    loop {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        google.approve();
        microsoft.approve();
    }
}
