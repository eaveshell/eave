//! The battery's charge over the last hour, from ebb's recording ([D-141](https://github.com/eaveshell/eave/blob/main/docs/decisions.md)):
//! read once when the popover opens and again every minute, for as long as the stream is held.
//! Nothing is kept in eave; the recording already has it, and it survives a restart.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{Stream, StreamExt, stream};
use tokio::sync::mpsc;

/// How far back the chart looks.
const SPAN_S: f64 = 3600.0;
/// Between two readings: the recording grows by a point every few seconds, the chart draws minutes.
const EVERY: Duration = Duration::from_secs(60);

/// The last hour as (minutes ago, charge 0 to 1), oldest first, now and every minute after.
pub fn watch() -> impl Stream<Item = Vec<(f32, f32)>> {
    let (sender, receiver) = mpsc::channel(1);
    let spawned = std::thread::Builder::new()
        .name("eave-battery-history".into())
        .spawn(move || read(&sender));
    if let Err(error) = spawned {
        eprintln!("eave-battery: history: {error}");
    }
    stream::unfold(receiver, |mut receiver| async move {
        let past = receiver.recv().await?;
        Some((past, receiver))
    })
    .boxed()
}

fn read(sender: &mpsc::Sender<Vec<(f32, f32)>>) {
    let local = ::ebb::Local::open();
    loop {
        let now = wall_s();
        let points = local.history(now - SPAN_S).unwrap_or_else(|error| {
            eprintln!("eave-battery: ebb: {error}");
            Vec::new()
        });
        crate::learned::trim();
        if sender.blocking_send(thin(&points, now)).is_err() {
            return;
        }
        std::thread::sleep(EVERY);
    }
}

fn wall_s() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64())
}

/// At most a point a minute, the newest in each, as (minutes ago, charge 0 to 1), oldest first.
/// A hole in the recording stays a hole: the chart breaks its line there.
pub fn thin(points: &[::ebb::ChargePoint], now: f64) -> Vec<(f32, f32)> {
    let mut thinned: Vec<(u32, (f32, f32))> = Vec::new();
    for point in points {
        if !point.wall_s.is_finite() || !point.percent.is_finite() {
            continue;
        }
        let minutes = ((now - point.wall_s) / 60.0).max(0.0);
        let at = (
            minutes as f32,
            (point.percent / 100.0).clamp(0.0, 1.0) as f32,
        );
        let minute = minutes as u32;
        match thinned.last_mut() {
            Some(last) if last.0 == minute => last.1 = at,
            _ => thinned.push((minute, at)),
        }
    }
    thinned.into_iter().map(|(_, at)| at).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(wall_s: f64, percent: f64) -> ::ebb::ChargePoint {
        ::ebb::ChargePoint {
            wall_s,
            percent,
            plugged: None,
        }
    }

    const NOW: f64 = 1_800_000_000.0;

    #[test]
    fn thins_to_a_point_a_minute() {
        // 600 points 5 s apart, the last at now: 49 min 55 s, from 50 % down to 40 %.
        let points: Vec<_> = (0..600)
            .map(|i| {
                point(
                    NOW - 5.0 * f64::from(599 - i),
                    50.0 - 10.0 * f64::from(i) / 599.0,
                )
            })
            .collect();
        let thin = thin(&points, NOW);
        assert_eq!(thin.len(), 50);
        // The newest point of the oldest minute: 49 min back, a little under 50 %.
        assert!((thin[0].0 - 49.0).abs() < 0.01, "{:?}", thin[0]);
        assert!((thin[0].1 - 0.498).abs() < 0.001, "{:?}", thin[0]);
        assert_eq!(thin[49], (0.0, 0.40));
        assert!(thin.windows(2).all(|pair| pair[0].0 > pair[1].0));
    }

    #[test]
    fn nothing_recorded_is_nothing() {
        assert!(thin(&[], NOW).is_empty());
    }

    #[test]
    fn a_hole_stays_a_hole() {
        let mut points: Vec<_> = (0..10)
            .map(|i| point(NOW - 3000.0 + 60.0 * f64::from(i), 60.0))
            .collect();
        points.extend((0..10).map(|i| point(NOW - 600.0 + 60.0 * f64::from(i), 55.0)));
        let thin = thin(&points, NOW);
        assert_eq!(thin.len(), 20);
        // 3000 - 9 * 60 = 2460 s ago, then 600 s ago: a 31-minute step.
        let step = thin[9].0 - thin[10].0;
        assert!((step - 31.0).abs() < 0.01, "{step}");
    }
}
