//! When the frame being drawn will be on the screen, the time every animation steps to (D-138).
//! Frames start at uneven times: right after the compositor calls back, or right after the last
//! frame when two are in flight. The screen shows them a refresh apart all the same, so stepping
//! by when each started moved things unevenly. The patched layershellev knows the screen's beat
//! from presentation times, and which refresh a frame will take.

use std::time::Instant;

use iced::{Event, window};

/// When the frame started at `drawn` will be shown, or `drawn` without presentation times.
pub fn at(drawn: Instant) -> Instant {
    layershellev::frame_shown().unwrap_or(drawn)
}

/// When the frame `event` starts will be shown, if it starts one.
pub fn frame(event: &Event) -> Option<Instant> {
    match event {
        Event::Window(window::Event::RedrawRequested(drawn)) => Some(at(*drawn)),
        _ => None,
    }
}
