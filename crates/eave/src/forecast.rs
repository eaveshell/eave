//! The host side of [`eave_api::ui::forecast`]: a charge over time. From an hour ago to two and
//! a half hours ahead, 0 to 100 % up the side: the past as a line in its tone, filled faintly
//! under it and broken where the samples stop (a suspend), now as a hairline and a dot, and
//! where it's heading as a fan from now to where the soonest and latest estimates reach their
//! target, the likeliest dashed. Emptying, the fan's foot on the 0 % line is lit from the soonest
//! to the latest: that's the range. The hours are written under it.
//!
//! Pressing and dragging on it lights that minute with a column of light, puts a dot on the line
//! and reads it out above (`15:20 · 16%`, and the range ahead while emptying: `9–21%`); let go,
//! the light fades. The host does it alone, with no message to the plugin.
//!
//! Everything is drawn in the frame's own coordinates and cut to the chart by working out where
//! the lines cross its ends, not with a frame's clip, which tiny-skia drops. Still, the chart is
//! drawn once and cached; only the light is drawn afresh, while it shows.

use std::cell::Cell;
use std::hash::{Hash, Hasher};

use eave_api::ui::Ahead;
use iced::advanced::text::{self, Paragraph as _};
use iced::alignment;
use iced::widget::canvas::{self, Cache, Frame, Geometry, LineDash, Path, Program, Stroke};
use iced::{
    Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, mouse,
    touch, window,
};

use crate::ease::Ease;
use crate::theme::{self, FORECAST_AHEAD, FORECAST_GAP, FORECAST_PAST, FORECAST_SMOOTH, Palette};

type Paragraph = <Renderer as text::Renderer>::Paragraph;

/// The room above the chart for the readout, and under it for the hours.
const TOP: f32 = 16.0;
const BOTTOM: f32 = 18.0;
/// The hours' and the grid's labels, and the readout.
const LABEL_TEXT: f32 = theme::SMALL_SIZE - 1.0;
const READOUT_TEXT: f32 = theme::SMALL_SIZE;
/// How far an hour's label keeps from "now", in pixels: closer, the two would overlap.
const NOW_ROOM: f32 = 26.0;
/// How far an hour's label keeps from either end of the chart, in minutes: closer, it would be
/// cut off.
const EDGE_MINUTES: f32 = 10.0;
/// The past's line, the likeliest estimate's dashes, and the grid's.
const LINE: f32 = 2.0;
const MEDIAN: f32 = 1.5;
const MEDIAN_DASH: [f32; 2] = [4.0, 4.0];
const GRID_DASH: [f32; 2] = [2.0, 4.0];
/// The fan's foot: how thick, and its ticks at each end, how tall and wide.
const FOOT: f32 = 2.0;
const FOOT_TICK: f32 = 8.0;
const FOOT_TICK_WIDTH: f32 = 1.5;
/// Now's dot and the dot the hand puts on the line.
const DOT: f32 = 4.0;
/// The column of light under the hand: three nested columns, widest first, and how much of the
/// ink each one is.
const BEAM: [(f32, f32); 3] = [(40.0, 0.06), (24.0, 0.08), (8.0, 0.14)];

/// The charge `minutes` from now along the straight lines from `charge` to `ahead.to`, reached
/// at the likeliest, soonest and latest estimates, held at `to` after: `(likeliest, soonest's,
/// latest's)`. Emptying, the soonest's line is the lower one; charging, the higher.
fn expected_at(charge: f32, ahead: &Ahead, minutes: f32) -> (f32, f32, f32) {
    let minutes = minutes.max(0.0);
    let along = |reach: u32| {
        let reach = reach as f32;
        if minutes >= reach {
            ahead.to
        } else {
            charge + (ahead.to - charge) * minutes / reach
        }
    };
    (along(ahead.median), along(ahead.low), along(ahead.high))
}

/// The past, `(minutes ago, charge)` oldest first, in runs broken where two samples are more than
/// [`FORECAST_GAP`] apart.
fn runs(past: &[(f32, f32)]) -> Vec<&[(f32, f32)]> {
    past.chunk_by(|a, b| (a.0 - b.0).abs() <= FORECAST_GAP)
        .collect()
}

/// `past` (oldest first) with each point the average of its run over [`FORECAST_SMOOTH`] minutes
/// either side, so whole-percent steps read as the slope they make. The window shrinks near a
/// run's ends to stay even on both sides, so a run's ends stay put and a steady slope keeps its
/// line; runs are averaged apart, never across a gap.
fn smooth(past: &[(f32, f32)]) -> Vec<(f32, f32)> {
    runs(past)
        .into_iter()
        .flat_map(|run| {
            let (oldest, newest) = (run[0].0, run[run.len() - 1].0);
            run.iter().map(move |&(ago, _)| {
                let reach = FORECAST_SMOOTH.min(oldest - ago).min(ago - newest);
                let near = run.iter().filter(|point| (point.0 - ago).abs() <= reach);
                let (sum, count) = near.fold((0.0, 0), |(sum, n), point| (sum + point.1, n + 1));
                (ago, sum / count as f32)
            })
        })
        .collect()
}

/// The whole hours on the chart, as `(minutes from now, "15:00")`, for `clock` minutes past
/// midnight now; not those so close to either end that their label would be cut off.
fn hours(clock: u16) -> Vec<(f32, String)> {
    let now = i32::from(clock);
    let first = (now - FORECAST_PAST as i32).div_euclid(60) * 60;
    (0..)
        .map(|hour| first + 60 * hour)
        .map(|at| (at - now) as f32)
        .take_while(|&minutes| minutes <= FORECAST_AHEAD - EDGE_MINUTES)
        .filter(|&minutes| minutes >= EDGE_MINUTES - FORECAST_PAST)
        .map(|minutes| (minutes, clock_text(clock, minutes)))
        .collect()
}

/// The time `minutes` from `clock` (minutes past midnight now), as a clock shows it: `15:20`.
fn clock_text(clock: u16, minutes: f32) -> String {
    let at = (i32::from(clock) + minutes.round() as i32).rem_euclid(24 * 60);
    format!("{}:{:02}", at / 60, at % 60)
}

/// The part of a line, its points in order of `x`, between `from` and `to`, cut where it crosses
/// them.
fn clip(points: &[(f32, f32)], from: f32, to: f32) -> Vec<(f32, f32)> {
    let cross =
        |a: (f32, f32), b: (f32, f32), x: f32| (x, a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0));
    let mut out = Vec::with_capacity(points.len() + 2);
    for (i, &point) in points.iter().enumerate() {
        if let Some(&last) = i.checked_sub(1).and_then(|i| points.get(i)) {
            if last.0 < from && point.0 > from {
                out.push(cross(last, point, from));
            }
            if last.0 < to && point.0 > to {
                out.push(cross(last, point, to));
            }
        }
        if (from..=to).contains(&point.0) {
            out.push(point);
        }
    }
    out
}

/// The fan's outline, `(minutes from now, charge)`: from now along the soonest estimate's line to
/// the target, along the target to the latest's, and back along its line to now, cut at the
/// chart's end. Charging, it's the band between the two lines, which meet once both are there.
fn fan(charge: f32, ahead: &Ahead) -> Vec<(f32, f32)> {
    let now = (0.0, charge);
    let soon = ahead.low.min(ahead.high) as f32;
    let late = ahead.low.max(ahead.high) as f32;
    let mut outline = clip(
        &[now, (soon, ahead.to), (late, ahead.to)],
        0.0,
        FORECAST_AHEAD,
    );
    outline.extend(
        clip(&[now, (late, ahead.to)], 0.0, FORECAST_AHEAD)
            .into_iter()
            .rev(),
    );
    outline
}

/// The charge `ago` minutes ago along `past` (oldest first), if a run of it was there then.
fn past_at(past: &[(f32, f32)], ago: f32) -> Option<f32> {
    runs(past).into_iter().find_map(|run| {
        let (first, last) = (run.first()?, run.last()?);
        if !(last.0..=first.0).contains(&ago) {
            return None;
        }
        let after = run.iter().position(|point| point.0 <= ago)?;
        let b = run[after];
        let Some(&a) = after.checked_sub(1).and_then(|i| run.get(i)) else {
            return Some(b.1);
        };
        Some(a.1 + (b.1 - a.1) * (a.0 - ago) / (a.0 - b.0))
    })
}

/// How wide `content` is, set at `size`.
fn width(content: &str, size: f32) -> f32 {
    Paragraph::with_text(text::Text {
        content,
        bounds: Size::INFINITE,
        size: Pixels(size),
        line_height: text::LineHeight::default(),
        font: Font::DEFAULT,
        align_x: text::Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: text::Shaping::Basic,
        wrapping: text::Wrapping::None,
    })
    .min_bounds()
    .width
}

fn dashed(color: Color, width: f32, dash: &[f32]) -> Stroke<'_> {
    Stroke {
        line_dash: LineDash {
            segments: dash,
            offset: 0,
        },
        ..Stroke::default().with_color(color).with_width(width)
    }
}

fn label(content: String, at: Point, size: f32, color: Color) -> canvas::Text {
    canvas::Text {
        content,
        position: at,
        color,
        size: Pixels(size),
        shaping: text::Shaping::Basic,
        ..canvas::Text::default()
    }
}

pub struct Forecast {
    charge: f32,
    clock: u16,
    /// The past, oldest first, carried on to now when its last sample is recent.
    past: Vec<(f32, f32)>,
    ahead: Option<Ahead>,
    color: Color,
    /// A hash of all of it, to tell when the cached drawing is out of date.
    key: u64,
}

impl Forecast {
    pub fn new(
        charge: f32,
        clock: u16,
        past: Vec<(f32, f32)>,
        ahead: Option<Ahead>,
        color: Color,
    ) -> Self {
        let fraction = |value: f32| {
            if value.is_nan() {
                0.0
            } else {
                value.clamp(0.0, 1.0)
            }
        };
        let charge = fraction(charge);
        let mut past: Vec<_> = past
            .into_iter()
            .filter(|(ago, _)| ago.is_finite())
            .map(|(ago, value)| (ago.max(0.0), fraction(value)))
            .collect();
        past.sort_by(|a, b| b.0.total_cmp(&a.0));
        // The line runs on to now's dot, unless the samples stopped a while ago.
        if past
            .last()
            .is_some_and(|last| last.0 > 0.0 && last.0 <= FORECAST_GAP)
        {
            past.push((0.0, charge));
        }
        let past = smooth(&past);
        let ahead = ahead.map(|ahead| Ahead {
            to: fraction(ahead.to),
            ..ahead
        });
        let mut hasher = std::hash::DefaultHasher::new();
        (charge.to_bits(), clock).hash(&mut hasher);
        for (ago, value) in &past {
            (ago.to_bits(), value.to_bits()).hash(&mut hasher);
        }
        ahead
            .map(|a| (a.to.to_bits(), a.median, a.low, a.high))
            .hash(&mut hasher);
        color.into_rgba8().hash(&mut hasher);
        Self {
            charge,
            clock,
            past,
            ahead,
            color,
            key: hasher.finish(),
        }
    }

    /// The minutes the hand can light: from the oldest of the past to the last minute ahead, if
    /// there's anything ahead.
    fn reach(&self) -> (f32, f32) {
        let oldest = self.past.first().map_or(0.0, |first| first.0);
        let ahead = if self.ahead.is_some() {
            FORECAST_AHEAD
        } else {
            0.0
        };
        (-oldest.min(FORECAST_PAST), ahead)
    }

    /// Whether it's heading down to its target.
    fn emptying(&self) -> bool {
        self.ahead.is_some_and(|ahead| ahead.to < self.charge)
    }

    /// What the chart reads `minutes` from now: the charge, and the range ahead while emptying.
    fn reading(&self, minutes: f32) -> Option<(f32, Option<(f32, f32)>)> {
        if minutes.abs() < 0.5 {
            return Some((self.charge, None));
        }
        if minutes < 0.0 {
            return past_at(&self.past, -minutes).map(|value| (value, None));
        }
        let ahead = self.ahead?;
        let (median, a, b) = expected_at(self.charge, &ahead, minutes);
        let range = self.emptying().then(|| (a.min(b), a.max(b)));
        Some((median, range))
    }
}

/// Where things go on a chart `size` big.
struct Scale {
    width: f32,
    top: f32,
    axis: f32,
}

impl Scale {
    fn new(size: Size) -> Self {
        Self {
            width: size.width,
            top: TOP,
            axis: (size.height - BOTTOM).max(TOP),
        }
    }

    fn x(&self, minutes: f32) -> f32 {
        (minutes + FORECAST_PAST) / (FORECAST_PAST + FORECAST_AHEAD) * self.width
    }

    fn minutes(&self, x: f32) -> f32 {
        x / self.width.max(1.0) * (FORECAST_PAST + FORECAST_AHEAD) - FORECAST_PAST
    }

    fn y(&self, charge: f32) -> f32 {
        self.axis - charge * (self.axis - self.top)
    }

    fn point(&self, (minutes, charge): (f32, f32)) -> Point {
        Point::new(self.x(minutes), self.y(charge))
    }

    /// A line through `points`, `(minutes from now, charge)`.
    fn line(&self, points: &[(f32, f32)]) -> Path {
        Path::new(|path| {
            for (i, &point) in points.iter().enumerate() {
                if i == 0 {
                    path.move_to(self.point(point));
                } else {
                    path.line_to(self.point(point));
                }
            }
        })
    }

    /// The grid's labels, `(text, where)`: just above their lines, at the start.
    fn grid_labels(&self) -> [(String, Point); 2] {
        let line = text::LineHeight::default()
            .to_absolute(Pixels(LABEL_TEXT))
            .0;
        [0.5, 1.0].map(|charge| {
            let content = format!("{:.0}%", charge * 100.0);
            (content, Point::new(0.0, self.y(charge) - line - 1.0))
        })
    }
}

impl Forecast {
    /// Everything but the light, in the frame's own coordinates.
    fn paint(&self, frame: &mut Frame, p: &Palette) {
        let scale = Scale::new(frame.size());
        let right = scale.width;
        let faded = |alpha: f32| Color {
            a: self.color.a * alpha,
            ..self.color
        };

        // The grid, faint and dashed, and the 0 % line.
        for charge in [0.5, 1.0] {
            let y = scale.y(charge);
            let line = Path::line(Point::new(0.0, y), Point::new(right, y));
            frame.stroke(&line, dashed(p.separator, 1.0, &GRID_DASH));
        }
        frame.fill_rectangle(
            Point::new(0.0, scale.axis - 0.5),
            Size::new(right, 1.0),
            p.track,
        );

        // The past: each run a line, filled under it from faint to nothing.
        let fill =
            canvas::gradient::Linear::new(Point::new(0.0, scale.top), Point::new(0.0, scale.axis))
                .add_stop(0.0, faded(p.track.a))
                .add_stop(1.0, faded(0.0));
        for run in runs(&self.past) {
            let points: Vec<_> = run.iter().map(|&(ago, charge)| (-ago, charge)).collect();
            let points = clip(&points, -FORECAST_PAST, 0.0);
            match points.as_slice() {
                [] => {}
                [point] => frame.fill(&Path::circle(scale.point(*point), LINE / 2.0), self.color),
                [first, .., last] => {
                    let under = Path::new(|path| {
                        path.move_to(Point::new(scale.x(first.0), scale.axis));
                        for &point in &points {
                            path.line_to(scale.point(point));
                        }
                        path.line_to(Point::new(scale.x(last.0), scale.axis));
                        path.close();
                    });
                    frame.fill(&under, fill);
                    frame.stroke(
                        &scale.line(&points),
                        Stroke::default()
                            .with_color(self.color)
                            .with_width(LINE)
                            .with_line_join(canvas::LineJoin::Round)
                            .with_line_cap(canvas::LineCap::Round),
                    );
                }
            }
        }

        // Ahead: the fan, the likeliest dashed, and while emptying the foot.
        if let Some(ahead) = self.ahead {
            let now = (0.0, self.charge);
            let (soon, late) = (
                ahead.low.min(ahead.high) as f32,
                ahead.low.max(ahead.high) as f32,
            );
            let outline = Path::new(|path| {
                for (i, point) in fan(self.charge, &ahead).into_iter().enumerate() {
                    if i == 0 {
                        path.move_to(scale.point(point));
                    } else {
                        path.line_to(scale.point(point));
                    }
                }
                path.close();
            });
            frame.fill(&outline, faded(p.track.a));

            let median = ahead.median as f32;
            let mut likeliest = vec![now, (median, ahead.to)];
            // Charging, it stays at the limit once it's there.
            if !self.emptying() && median < FORECAST_AHEAD {
                likeliest.push((FORECAST_AHEAD, ahead.to));
            }
            frame.stroke(
                &scale.line(&clip(&likeliest, 0.0, FORECAST_AHEAD)),
                dashed(self.color, MEDIAN, &MEDIAN_DASH),
            );

            if self.emptying() && soon <= FORECAST_AHEAD {
                let y = scale.y(ahead.to);
                let (start, end) = (scale.x(soon), scale.x(late.min(FORECAST_AHEAD)));
                frame.fill_rectangle(
                    Point::new(start, y - FOOT / 2.0),
                    Size::new(end - start, FOOT),
                    self.color,
                );
                let ends = [Some(start), (late <= FORECAST_AHEAD).then_some(end)];
                for x in ends.into_iter().flatten() {
                    frame.fill_rectangle(
                        Point::new(x - FOOT_TICK_WIDTH / 2.0, y - FOOT_TICK / 2.0),
                        Size::new(FOOT_TICK_WIDTH, FOOT_TICK),
                        self.color,
                    );
                }
            }
        }

        // Now: a hairline and a dot.
        let x = scale.x(0.0);
        frame.fill_rectangle(
            Point::new(x - 0.5, scale.top),
            Size::new(1.0, scale.axis - scale.top),
            p.divider,
        );
        frame.fill(
            &Path::circle(scale.point((0.0, self.charge)), DOT),
            self.color,
        );

        // The hours under the line, and now, clear of each other and of the ends.
        let under = scale.axis + 3.0;
        let dim = p.tone(eave_api::ui::Tone::Dim);
        let now = "now";
        let wide = width(now, LABEL_TEXT);
        let start = (x - wide / 2.0).clamp(0.0, (right - wide).max(0.0));
        frame.fill_text(label(now.into(), Point::new(start, under), LABEL_TEXT, dim));
        for (minutes, content) in hours(self.clock) {
            let at = scale.x(minutes);
            let wide = width(&content, LABEL_TEXT);
            let start = at - wide / 2.0;
            if (at - x).abs() < NOW_ROOM || start < 0.0 || start + wide > right {
                continue;
            }
            frame.fill_text(label(content, Point::new(start, under), LABEL_TEXT, dim));
        }
    }

    /// The light at `minutes`, `light` of it (0 to 1): the column, the dot on the line and the
    /// readout. Returns where the readout is.
    fn light(&self, frame: &mut Frame, p: &Palette, minutes: f32, light: f32) -> Rectangle {
        let scale = Scale::new(frame.size());
        let x = scale.x(minutes);
        let ink = |alpha: f32| Color {
            a: p.accent_fill.a * alpha * light,
            ..p.accent_fill
        };
        let chart = Rectangle::new(
            Point::new(0.0, scale.top),
            Size::new(scale.width, scale.axis - scale.top),
        );
        for (wide, alpha) in BEAM {
            let column = Rectangle::new(
                Point::new(x - wide / 2.0, scale.top),
                Size::new(wide, scale.axis - scale.top),
            );
            if let Some(column) = column.intersection(&chart) {
                frame.fill_rectangle(column.position(), column.size(), ink(alpha));
            }
        }

        let reading = self.reading(minutes);
        let time = clock_text(self.clock, minutes);
        let (main, range) = match reading {
            Some((charge, range)) => {
                let dot = Path::circle(scale.point((minutes, charge)), DOT);
                frame.fill(&dot, ink(1.0));
                let percent = |value: f32| (value * 100.0).round();
                (
                    format!("{time} · {:.0}%", percent(charge)),
                    range.map(|(a, b)| format!("{:.0}–{:.0}%", percent(a), percent(b))),
                )
            }
            None => (time, None),
        };

        // Above the light, kept inside the chart's width.
        let gap = width(" ", READOUT_TEXT);
        let main_width = width(&main, READOUT_TEXT);
        let range_width = range
            .as_deref()
            .map_or(0.0, |range| gap + width(range, READOUT_TEXT));
        let total = main_width + range_width;
        let start = (x - total / 2.0).clamp(0.0, (scale.width - total).max(0.0));
        let normal = p.tone(eave_api::ui::Tone::Normal);
        let dim = p.tone(eave_api::ui::Tone::Dim);
        let fade = |color: Color| Color {
            a: color.a * light,
            ..color
        };
        frame.fill_text(label(
            main,
            Point::new(start, 0.0),
            READOUT_TEXT,
            fade(normal),
        ));
        if let Some(range) = range {
            let at = Point::new(start + main_width + gap, 0.0);
            frame.fill_text(label(range, at, READOUT_TEXT, fade(dim)));
        }
        let line = text::LineHeight::default()
            .to_absolute(Pixels(READOUT_TEXT))
            .0;
        Rectangle::new(Point::new(start, 0.0), Size::new(total, line))
    }
}

#[derive(Default)]
pub struct State {
    /// The minute under the hand while it's held.
    scrub: Option<f32>,
    /// The finger holding it, or none for the pointer.
    finger: Option<touch::Finger>,
    /// The minute last lit, and how much light is on it: all of it while held, fading after.
    lit: f32,
    light: Ease,
    still: Cache,
    /// What `still` holds a drawing of.
    drawn: Cell<Option<(u64, Size, bool)>>,
}

impl State {
    /// Whether `finger` (none for the pointer) is the one holding the chart.
    fn held_by(&self, finger: Option<touch::Finger>) -> bool {
        self.scrub.is_some() && self.finger == finger
    }

    /// The hand lets go: the light fades.
    fn release(&mut self) {
        self.scrub = None;
        self.finger = None;
        self.light.set(0.0);
    }

    fn hold(&mut self, forecast: &Forecast, bounds: Rectangle, x: f32) {
        let (from, to) = forecast.reach();
        let minutes = Scale::new(bounds.size())
            .minutes(x - bounds.x)
            .clamp(from, to);
        self.scrub = Some(minutes);
        self.lit = minutes;
        self.light.snap(1.0);
    }
}

impl<M> Program<M> for Forecast {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<M>> {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let position = cursor.position_over(bounds)?;
                state.finger = None;
                state.hold(self, bounds, position.x);
                Some(canvas::Action::request_redraw().and_capture())
            }
            Event::Touch(touch::Event::FingerPressed { id, position })
                if bounds.contains(*position) =>
            {
                state.finger = Some(*id);
                state.hold(self, bounds, position.x);
                Some(canvas::Action::request_redraw().and_capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if state.held_by(None) => {
                let position = cursor.land().position()?;
                state.hold(self, bounds, position.x);
                Some(canvas::Action::request_redraw().and_capture())
            }
            Event::Touch(touch::Event::FingerMoved { id, position })
                if state.held_by(Some(*id)) =>
            {
                state.hold(self, bounds, position.x);
                Some(canvas::Action::request_redraw().and_capture())
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.held_by(None) =>
            {
                state.release();
                Some(canvas::Action::request_redraw())
            }
            Event::Touch(
                touch::Event::FingerLifted { id, .. } | touch::Event::FingerLost { id, .. },
            ) if state.held_by(Some(*id)) => {
                state.release();
                Some(canvas::Action::request_redraw())
            }
            Event::Window(window::Event::RedrawRequested(now)) => state
                .light
                .step(*now, theme::ALTERNATE_FADE)
                .then(canvas::Action::request_redraw),
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let p = Palette::of(theme);
        let size = bounds.size();
        // Cached on the screen's renderer, it can't go into a picture's (`snapshot::taking`).
        let still = if crate::snapshot::taking() {
            let mut frame = Frame::new(renderer, size);
            self.paint(&mut frame, p);
            frame.into_geometry()
        } else {
            let drawn = Some((self.key, size, p.scheme == theme::Scheme::Light));
            if state.drawn.replace(drawn) != drawn {
                state.still.clear();
            }
            state
                .still
                .draw(renderer, size, |frame| self.paint(frame, p))
        };

        // The light, and the grid's labels, which give way to the readout.
        let mut frame = Frame::new(renderer, size);
        let light = state.light.value();
        let readout = (light > 0.0).then(|| self.light(&mut frame, p, state.lit, light));
        let dim = p.tone(eave_api::ui::Tone::Dim);
        let line = text::LineHeight::default()
            .to_absolute(Pixels(LABEL_TEXT))
            .0;
        for (content, at) in Scale::new(size).grid_labels() {
            let covered = |readout: &Rectangle| {
                let rect = Rectangle::new(at, Size::new(width(&content, LABEL_TEXT), line));
                readout.intersection(&rect).is_some()
            };
            let hidden = readout.filter(covered).map_or(0.0, |_| light);
            let color = Color {
                a: dim.a * (1.0 - hidden),
                ..dim
            };
            frame.fill_text(label(content, at, LABEL_TEXT, color));
        }
        vec![still, frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.scrub.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }
}

impl<'a, M: 'a> From<Forecast> for Element<'a, M> {
    fn from(forecast: Forecast) -> Self {
        canvas::Canvas::new(forecast)
            .width(Length::Fill)
            .height(theme::FORECAST_HEIGHT)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fan_runs_straight_to_the_target() {
        let empty = Ahead {
            to: 0.0,
            median: 93,
            low: 74,
            high: 118,
        };
        let (m, a, b) = expected_at(0.39, &empty, 46.5);
        assert!((m - 0.195).abs() < 1e-3);
        assert!((a - 0.39 * (1.0 - 46.5 / 74.0)).abs() < 1e-3);
        assert!((b - 0.39 * (1.0 - 46.5 / 118.0)).abs() < 1e-3);
        assert_eq!(expected_at(0.39, &empty, 150.0), (0.0, 0.0, 0.0));
        let charging = Ahead {
            to: 0.8,
            median: 52,
            low: 45,
            high: 60,
        };
        assert!((expected_at(0.39, &charging, 26.0).0 - 0.595).abs() < 1e-3);
        assert_eq!(expected_at(0.39, &charging, 150.0).0, 0.8);
    }

    #[test]
    fn a_finger_scrubs_where_it_is_and_only_it_lets_go() {
        let chart = Forecast::new(
            0.5,
            14 * 60,
            Vec::new(),
            Some(Ahead {
                to: 0.0,
                median: 93,
                low: 74,
                high: 118,
            }),
            Color::WHITE,
        );
        let bounds = Rectangle::new(Point::new(100.0, 50.0), Size::new(300.0, 80.0));
        let mut state = State::default();
        let (one, two) = (touch::Finger(1), touch::Finger(2));
        // The pointer is elsewhere: the finger's own position counts.
        let send = |state: &mut State, event: touch::Event| {
            Program::<()>::update(
                &chart,
                state,
                &Event::Touch(event),
                bounds,
                mouse::Cursor::Unavailable,
            )
        };
        let at = |x: f32| Point::new(x, 90.0);
        assert!(
            send(
                &mut state,
                touch::Event::FingerPressed {
                    id: one,
                    position: at(20.0)
                }
            )
            .is_none(),
            "outside"
        );
        assert!(
            send(
                &mut state,
                touch::Event::FingerPressed {
                    id: one,
                    position: at(250.0)
                }
            )
            .is_some()
        );
        let pressed = state.scrub.unwrap();
        assert!(
            send(
                &mut state,
                touch::Event::FingerMoved {
                    id: two,
                    position: at(390.0)
                }
            )
            .is_none()
        );
        assert!(
            send(
                &mut state,
                touch::Event::FingerMoved {
                    id: one,
                    position: at(390.0)
                }
            )
            .is_some()
        );
        assert!(state.scrub.unwrap() > pressed);
        assert!(
            send(
                &mut state,
                touch::Event::FingerLifted {
                    id: two,
                    position: at(390.0)
                }
            )
            .is_none()
        );
        assert!(state.scrub.is_some(), "another finger doesn't let go");
        assert!(
            send(
                &mut state,
                touch::Event::FingerLifted {
                    id: one,
                    position: at(390.0)
                }
            )
            .is_some()
        );
        assert!(state.scrub.is_none());
    }

    #[test]
    fn whole_percent_steps_smooth_into_their_slope() {
        // A percent every 3 minutes over half an hour, sampled each minute, as the kernel counts.
        let slope = |ago: f32| 0.80 + ago / 300.0;
        let past: Vec<_> = (0..=30)
            .rev()
            .map(|ago| (ago as f32, (slope(ago as f32) * 100.0).floor() / 100.0))
            .collect();
        let smoothed = smooth(&past);
        assert_eq!(smoothed.first(), past.first());
        assert_eq!(smoothed.last(), past.last());
        let worst = smoothed[5..smoothed.len() - 5]
            .iter()
            .map(|&(ago, value)| (value - (slope(ago) - 0.005)).abs())
            .fold(0.0, f32::max);
        assert!(worst < 0.002, "{worst}");
    }

    #[test]
    fn smoothing_keeps_a_steady_slope_and_never_crosses_a_gap() {
        let line: Vec<_> = (0..=20)
            .rev()
            .map(|ago| (ago as f32, 0.5 + ago as f32 / 100.0))
            .collect();
        for (a, b) in smooth(&line).iter().zip(&line) {
            assert!((a.1 - b.1).abs() < 1e-5);
        }
        let past = [
            (40.0, 0.9),
            (39.0, 0.9),
            (38.0, 0.9),
            (10.0, 0.1),
            (9.0, 0.1),
            (8.0, 0.1),
        ];
        for (a, b) in smooth(&past).iter().zip(&past) {
            assert!(a.0 == b.0 && (a.1 - b.1).abs() < 1e-5);
        }
    }

    #[test]
    fn a_gap_breaks_the_past() {
        let past = [(60.0, 0.6), (59.0, 0.6), (40.0, 0.5), (39.0, 0.49)];
        assert_eq!(runs(&past).len(), 2);
        assert!(runs(&[]).is_empty());
    }

    #[test]
    fn hours_wrap_at_midnight() {
        let labels: Vec<_> = hours(23 * 60 + 32).into_iter().map(|(_, t)| t).collect();
        assert_eq!(labels, ["23:00", "0:00", "1:00"]);
        assert_eq!(hours(14 * 60 + 32)[0], (-32.0, "14:00".into()));
        assert_eq!(clock_text(23 * 60 + 50, 20.0), "0:10");
    }

    #[test]
    fn a_line_off_the_chart_is_cut_where_it_leaves() {
        // Emptying in three hours: the line leaves the chart at 150 minutes, halfway down.
        let cut = clip(&[(0.0, 0.8), (300.0, 0.0)], 0.0, 150.0);
        assert_eq!(cut, [(0.0, 0.8), (150.0, 0.4)]);
        let past = clip(&[(-90.0, 0.9), (-30.0, 0.6), (0.0, 0.5)], -60.0, 0.0);
        assert_eq!(past, [(-60.0, 0.75), (-30.0, 0.6), (0.0, 0.5)]);
        assert!(clip(&[(160.0, 0.2), (200.0, 0.1)], 0.0, 150.0).is_empty());
    }

    #[test]
    fn a_fan_off_the_chart_is_cut_at_its_end() {
        let ahead = Ahead {
            to: 0.0,
            median: 200,
            low: 100,
            high: 300,
        };
        let outline = fan(0.8, &ahead);
        assert_eq!(
            outline,
            [
                (0.0, 0.8),
                (100.0, 0.0),
                (150.0, 0.0),
                (150.0, 0.4),
                (0.0, 0.8)
            ]
        );
        // All on the chart: the triangle from now to the target's range.
        let near = Ahead {
            to: 0.0,
            median: 93,
            low: 74,
            high: 118,
        };
        let outline = fan(0.39, &near);
        assert_eq!(outline.first(), Some(&(0.0, 0.39)));
        assert!(outline.contains(&(74.0, 0.0)) && outline.contains(&(118.0, 0.0)));
        assert!(outline.iter().all(|point| point.0 <= FORECAST_AHEAD));
    }

    #[test]
    fn the_hand_reads_the_line_under_it() {
        let ahead = Ahead {
            to: 0.0,
            median: 300,
            low: 200,
            high: 400,
        };
        let past = vec![
            (30.0, 0.6),
            (29.0, 0.59),
            // A steady slope on to now, which smoothing leaves as it is.
            (6.0, 0.46),
            (4.0, 0.44),
            (2.0, 0.42),
        ];
        let forecast = Forecast::new(0.4, 14 * 60, past, Some(ahead), Color::WHITE);
        assert_eq!(forecast.reach(), (-30.0, FORECAST_AHEAD));
        // In a run of the past, between two samples; in a gap, nothing.
        let (value, range) = forecast.reading(-5.0).unwrap();
        assert!((value - 0.45).abs() < 1e-4 && range.is_none());
        assert!(forecast.reading(-20.0).is_none(), "in the gap");
        // The samples' last run carries on to now.
        assert!((forecast.reading(-1.0).unwrap().0 - 0.41).abs() < 1e-4);
        // At the chart's right edge, still a reading, and the range sorted.
        let (median, range) = forecast.reading(FORECAST_AHEAD).unwrap();
        assert!((median - 0.2).abs() < 1e-4);
        let (low, high) = range.unwrap();
        assert!(low < high && (low - 0.1).abs() < 1e-4 && (high - 0.25).abs() < 1e-4);

        let still = Forecast::new(0.4, 0, Vec::new(), None, Color::WHITE);
        assert_eq!(still.reach(), (0.0, 0.0), "nothing to light but now");
        let charging = Ahead {
            to: 0.8,
            median: 52,
            low: 45,
            high: 60,
        };
        let charging = Forecast::new(0.39, 0, Vec::new(), Some(charging), Color::WHITE);
        assert!(
            charging.reading(26.0).unwrap().1.is_none(),
            "no range charging"
        );
    }
}
