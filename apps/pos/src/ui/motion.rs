//! The few movements that show the eye what changed. They only follow what has already happened,
//! and stand still when the user asked their system for less motion.

use super::tokens::Pace;
use nsh_core::animation::{Easing, KeyframeTiming, MotionChannel, MotionSpec};

/// Strong deceleration, the same curve as `tokens::eased`.
const ARRIVE: Easing = Easing::Bezier(0.22, 1.0, 0.36, 1.0);

fn over(pace: Pace) -> MotionSpec {
    let mut timing = KeyframeTiming::default();
    timing.duration_ms = pace.ms();
    timing.easing = ARRIVE;
    MotionSpec::new(timing)
}

/// Something new finds its place: a line on the bill, the change to give back.
pub fn arrives() -> MotionSpec {
    over(Pace::Base)
        .values(MotionChannel::Opacity, [0.0, 1.0])
        .values(MotionChannel::TranslateY, [10.0, 0.0])
}

/// A figure that has just changed.
pub fn pulses() -> MotionSpec {
    over(Pace::Base).values(MotionChannel::Scale, [1.0, 1.035, 1.0])
}

/// "No": what was read or typed is not known.
pub fn refuses() -> MotionSpec {
    over(Pace::Base).values(MotionChannel::TranslateX, [0.0, -6.0, 5.0, -3.0, 0.0])
}
