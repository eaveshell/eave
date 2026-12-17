//! eave patch: a frame clock. Frames start at uneven times, right after a frame callback or,
//! with two in flight, right after the last frame, but the screen shows them on its beat.
//! From the presentation times the compositor reports, this says when a frame started now will
//! be shown, so what it draws moves by what the screen shows.
//!
//! The beat isn't always the refresh: Asahi's display controller shows frames on a finer tick,
//! so a compositor a little late for one refresh lands half a refresh later, and runs of frames
//! come 12.5 ms apart on a 120 Hz screen. The beat is how far apart the last two frames were
//! shown, unless that was a refresh or more skipped.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::FRAMES_AHEAD;

/// `CLOCK_MONOTONIC`, the clock `Instant` reads on Linux.
pub(crate) const MONOTONIC: u32 = 1;

/// When the frame being drawn will be shown, while one is.
static SHOWN: Mutex<Option<Instant>> = Mutex::new(None);

/// When the frame being drawn will be shown, on the screen's beat. `None` outside a frame, or
/// when the compositor gives no presentation times.
pub fn frame_shown() -> Option<Instant> {
    SHOWN.lock().ok().and_then(|shown| *shown)
}

pub(crate) fn set_shown(shown: Option<Instant>) {
    if let Ok(mut slot) = SHOWN.lock() {
        *slot = shown;
    }
}

/// A `CLOCK_MONOTONIC` time as an `Instant`.
pub(crate) fn instant(sec: u64, nsec: u32) -> Option<Instant> {
    let now = Instant::now();
    let mono = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    let now_ns = i128::from(mono.tv_sec) * 1_000_000_000 + i128::from(mono.tv_nsec);
    let then_ns = i128::from(sec) * 1_000_000_000 + i128::from(nsec);
    let ago = now_ns - then_ns;
    if ago >= 0 {
        now.checked_sub(Duration::from_nanos(u64::try_from(ago).ok()?))
    } else {
        now.checked_add(Duration::from_nanos(u64::try_from(-ago).ok()?))
    }
}

#[derive(Debug, Default)]
pub(crate) struct FrameClock {
    /// How long a refresh is.
    refresh: Option<Duration>,
    /// How far apart frames are shown now.
    beat: Option<Duration>,
    /// The last refresh a frame of this surface was shown on.
    vblank: Option<Instant>,
    /// The refresh the last frame drawn takes.
    shown: Option<Instant>,
}

impl FrameClock {
    /// A frame was shown `at`, on a screen that refreshes every `refresh` (zero if it doesn't say).
    pub(crate) fn presented(&mut self, at: Instant, refresh: Duration) {
        if !refresh.is_zero() {
            self.refresh = Some(refresh);
        }
        let (Some(refresh), Some(last)) = (self.refresh, self.vblank) else {
            self.vblank = Some(at);
            return;
        };
        // Frames are shown on half refreshes: how many since the last, and that exactly.
        let tick = refresh / 2;
        let gap = at.saturating_duration_since(last);
        let ticks = u32::try_from((gap.as_nanos() + tick.as_nanos() / 2) / tick.as_nanos())
            .unwrap_or(u32::MAX);
        let even = refresh.saturating_mul(ticks) / 2;
        // A refresh or one and a half after the last sets the beat; more is frames skipped.
        match ticks {
            2 | 3 => self.beat = Some(even),
            0 | 1 => {}
            _ => self.beat = Some(refresh),
        }
        // Presentation times wobble by a fraction of a millisecond: close to the beat, the
        // beat keeps its phase, so frames step by exactly what the screen shows.
        self.vblank = Some(if ticks > 0 && gap.abs_diff(even) < Duration::from_millis(1) {
            last + even
        } else {
            at
        });
    }

    /// When a frame started `now` will be shown: the next refresh, but never the one the last
    /// frame drawn takes, and never further ahead than the frames that may be in flight. Without
    /// presentation times, `now`.
    pub(crate) fn next(&mut self, now: Instant) -> Instant {
        let (Some(refresh), Some(vblank)) = (self.beat.or(self.refresh), self.vblank) else {
            return now;
        };
        let since = now.saturating_duration_since(vblank).as_nanos();
        let beats = since.div_ceil(refresh.as_nanos()).max(1);
        let Some(next) = u32::try_from(beats)
            .ok()
            .and_then(|beats| vblank.checked_add(refresh * beats))
        else {
            return now;
        };
        let shown = match self.shown {
            // Half a refresh's leeway: the beat read from the last presentation drifts a little.
            Some(last) if last + refresh / 2 > next => {
                (last + refresh).min(next + refresh * u32::from(FRAMES_AHEAD))
            }
            _ => next,
        };
        self.shown = Some(shown);
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFRESH: Duration = Duration::from_nanos(8_333_333);

    #[test]
    fn without_presentation_times_its_now() {
        let mut clock = FrameClock::default();
        let now = Instant::now();
        assert_eq!(clock.next(now), now);
    }

    #[test]
    fn frames_go_on_the_beat_however_unevenly_they_start() {
        let mut clock = FrameClock::default();
        let vblank = Instant::now();
        clock.presented(vblank, REFRESH);
        // Started 1.2, 9.9 and 18.0 ms after a refresh: each goes on the next one.
        let shown: Vec<_> = [1.2, 9.9, 18.0]
            .map(|ms| clock.next(vblank + Duration::from_secs_f64(ms / 1000.0)))
            .into();
        assert_eq!(shown, [vblank + REFRESH, vblank + REFRESH * 2, vblank + REFRESH * 3]);
    }

    #[test]
    fn a_second_frame_in_flight_takes_the_refresh_after() {
        let mut clock = FrameClock::default();
        let vblank = Instant::now();
        clock.presented(vblank, REFRESH);
        let first = clock.next(vblank + Duration::from_millis(1));
        let second = clock.next(vblank + Duration::from_millis(3));
        assert_eq!(second, first + REFRESH);
        // A third before either came back doesn't run further ahead.
        let third = clock.next(vblank + Duration::from_millis(4));
        assert_eq!(third, first + REFRESH * u32::from(FRAMES_AHEAD));
    }

    #[test]
    fn frames_shown_further_apart_set_the_beat() {
        let mut clock = FrameClock::default();
        let start = Instant::now();
        let beat = REFRESH * 3 / 2;
        clock.presented(start, REFRESH);
        clock.presented(start + beat, REFRESH);
        let vblank = start + beat;
        let first = clock.next(vblank + Duration::from_millis(1));
        let second = clock.next(vblank + beat + Duration::from_millis(2));
        assert_eq!(first, vblank + beat);
        assert_eq!(second, vblank + beat * 2);
        // A skipped refresh isn't a beat.
        clock.presented(vblank + REFRESH * 3, REFRESH);
        assert_eq!(clock.beat, Some(REFRESH));
    }

    #[test]
    fn the_beat_keeps_its_phase_through_wobbles() {
        let mut clock = FrameClock::default();
        let start = Instant::now();
        clock.presented(start, REFRESH);
        clock.presented(start + REFRESH + Duration::from_micros(300), REFRESH);
        assert_eq!(clock.vblank, Some(start + REFRESH));
        assert_eq!(clock.beat, Some(REFRESH));
    }

    #[test]
    fn after_a_pause_its_the_next_refresh() {
        let mut clock = FrameClock::default();
        let vblank = Instant::now();
        clock.presented(vblank, REFRESH);
        clock.next(vblank + Duration::from_millis(1));
        let later = clock.next(vblank + Duration::from_millis(101));
        assert_eq!(later, vblank + REFRESH * 13);
    }
}
