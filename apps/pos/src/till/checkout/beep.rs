//! A short, low tone with a refusal: it goes with the message on screen, never instead of it.

use nsh_core::prelude::*;

const TONE: &[u8; include_bytes!("../../../assets/sounds/refused.wav").len()] =
    include_bytes!("../../../assets/sounds/refused.wav");

/// Without a sound device this does nothing: the message is the cue.
pub fn play() {
    spawn(async {
        if !audio_available().await {
            return;
        }
        match load_sound(TONE).await {
            Ok(sound) => {
                sound.play(0.4, 1.0);
                // Dropping the sound would cut it off.
                timer(std::time::Duration::from_millis(400)).await;
            }
            Err(e) => tracing::debug!(error = %e, "no refusal tone"),
        }
    });
}
