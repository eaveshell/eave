//! The host side of [`eave_api::ui::capsule`]: a charge drawn as a capsule with no outline, filled
//! from the left in its tone, with what it says inside: the time left (`1h33`) or the percentage
//! (`39%`), digits bold and units smaller and lighter. Where the fill's edge crosses the text, the
//! text is dark on the fill and light on the empty track, so it reads on both.
//!
//! While charging it pours like the battery icon (`icon::Pour`): its edge ripples and every few
//! seconds it gulps, swelling, at the battery's 30 frames a second. Still, its shapes are drawn
//! once and cached, like a still icon's.
//!
//! It's a widget rather than a canvas program because the text is drawn twice, cut at the fill's
//! edge, and only the renderer's layers clip on both renderers: a canvas frame's clip is dropped
//! by tiny-skia.

use std::cell::Cell;
use std::f32::consts::PI;

use eave_api::ui::Readout;
use iced::advanced::text::{self, Paragraph as _};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer};
use iced::alignment;
use iced::widget::canvas::{self, Frame, Path};
use iced::{Color, Element, Event, Length, Pixels, Point, Rectangle, Size, Vector, window};

use crate::icon::{self, Gulp, Pour};
use crate::squish;
use crate::theme::{self, Palette};

type Paragraph = <iced::Renderer as text::Renderer>::Paragraph;

/// The digits' font: bold, like a popover's large number.
const FONT: iced::Font = theme::HEADING_FONT;

pub struct Capsule {
    fraction: f32,
    readout: Readout,
    charging: bool,
    /// The fill's color, the tone's.
    fill: Color,
    /// The ink around it: the track, and the text off the fill.
    ink: Color,
}

impl Capsule {
    pub fn new(fraction: f32, readout: Readout, charging: bool, fill: Color, ink: Color) -> Self {
        Self {
            // A NaN reads as empty.
            fraction: if fraction.is_nan() {
                0.0
            } else {
                fraction.clamp(0.0, 1.0)
            },
            readout,
            charging,
            fill,
            ink,
        }
    }
}

/// The text's colors on the fill and on the track: the island's color where the fill is under it
/// (black on a white fill, white on a black one in the light scheme), the ink where it isn't.
pub(crate) fn inks(_fill: Color, island: Color, ink: Color) -> (Color, Color) {
    (island, ink)
}

/// What `readout` says, in pieces: `(text, is_unit)`.
fn pieces(readout: Readout) -> Vec<(String, bool)> {
    match readout {
        Readout::Span(minutes) => crate::span::parts(minutes),
        Readout::Percent(percent) => vec![(percent.to_string(), false), ("%".into(), true)],
    }
}

/// A piece of the text, shaped, and where it goes from the capsule's top left.
struct Piece {
    text: String,
    unit: bool,
    paragraph: Paragraph,
    at: Vector,
}

impl Piece {
    fn size(&self) -> f32 {
        text_size(self.unit)
    }
}

/// The digits' size, or a unit's, smaller.
fn text_size(unit: bool) -> f32 {
    if unit {
        theme::CAPSULE_TEXT * theme::SPAN_UNIT_SCALE
    } else {
        theme::CAPSULE_TEXT
    }
}

/// Each piece of `readout` shaped, laid out from x 0, with the digits' top at y 0.
fn shaped(readout: Readout) -> Vec<Piece> {
    let mut x = 0.0;
    pieces(readout)
        .into_iter()
        .map(|(text, unit)| {
            let size = text_size(unit);
            let paragraph = Paragraph::with_text(text::Text {
                content: &text,
                bounds: Size::INFINITE,
                size: Pixels(size),
                line_height: text::LineHeight::default(),
                font: FONT,
                align_x: text::Alignment::Default,
                align_y: alignment::Vertical::Top,
                shaping: text::Shaping::Basic,
                wrapping: text::Wrapping::None,
            });
            // A smaller unit sits on the digits' baseline.
            let drop = if unit {
                (theme::CAPSULE_TEXT - size) * crate::span::BASELINE
            } else {
                0.0
            };
            let at = Vector::new(x, drop);
            x += paragraph.min_bounds().width;
            Piece {
                text,
                unit,
                paragraph,
                at,
            }
        })
        .collect()
}

/// How wide a capsule around `pieces` is: the text, and room to each end.
fn width_of(pieces: &[Piece]) -> f32 {
    let text: f32 = pieces
        .iter()
        .map(|piece| piece.paragraph.min_bounds().width)
        .sum();
    text + 2.0 * theme::CAPSULE_PAD
}

/// A charge `edge` pixels into a capsule of `size`, its end following the capsule's rounded ends.
/// `edge` is asked at each height, as a share of the way down, so it can ripple.
fn charge(size: Size, edge: impl Fn(f32) -> f32) -> Path {
    const STEPS: usize = 24;
    let radius = size.height / 2.0;
    // At even steps around the ends, so they're as round at the top as at the sides.
    let row = |step: usize| {
        let angle = PI * step as f32 / STEPS as f32;
        let y = radius * (1.0 - angle.cos());
        let bulge = radius * angle.sin();
        let left = radius - bulge;
        let right = (size.width - radius + bulge).max(left);
        (y, left, edge(y / size.height).clamp(left, right))
    };
    Path::new(|path| {
        for step in 0..=STEPS {
            let (y, _, x) = row(step);
            if step == 0 {
                path.move_to(Point::new(x, y));
            } else {
                path.line_to(Point::new(x, y));
            }
        }
        for step in (0..=STEPS).rev() {
            let (y, left, _) = row(step);
            path.line_to(Point::new(left, y));
        }
        path.close();
    })
}

#[derive(Default)]
struct State {
    /// The readout as last shaped, and its pieces.
    readout: Option<Readout>,
    pieces: Vec<Piece>,
    pour: Pour,
    still: canvas::Cache,
    /// What `still` holds a drawing of: its size, how far it's filled, and its colors.
    drawn: Cell<Option<(Size, f32, Color, Color)>>,
}

impl Capsule {
    /// The track and the charge, in the frame's own coordinates, `size` big.
    fn paint(&self, frame: &mut Frame, size: Size, gulp: Option<Gulp>, track: Color) {
        let pill = Path::rounded_rectangle(Point::ORIGIN, size, (size.height / 2.0).into());
        frame.fill(&pill, track);
        let level = size.width * self.fraction;
        if level > 0.5 {
            // The battery icon's ripple is in its grid's units, which are pixels at icon size.
            let edge = |across: f32| level + gulp.map_or(0.0, |gulp| gulp.ahead(across));
            frame.fill(&charge(size, edge), self.fill);
        }
    }

    /// The text in `ink`, at `bounds`, stretched about their middle by `stretch`.
    fn write(
        &self,
        pieces: &[Piece],
        renderer: &mut iced::Renderer,
        bounds: Rectangle,
        ink: Color,
        stretch: Option<Vector>,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        use iced::advanced::graphics::geometry::Renderer as _;
        use iced::advanced::text::Renderer as _;

        let unit_ink = Color {
            a: ink.a * theme::CAPSULE_UNIT_ALPHA,
            ..ink
        };
        let color = |piece: &Piece| if piece.unit { unit_ink } else { ink };
        let Some(stretch) = stretch else {
            for piece in pieces {
                let at = bounds.position() + piece.at;
                renderer.fill_paragraph(&piece.paragraph, at, color(piece), *viewport);
            }
            return;
        };
        let mut frame = self.frame(renderer, bounds.size(), stretch);
        for piece in pieces {
            frame.fill_text(canvas::Text {
                content: piece.text.clone(),
                position: Point::ORIGIN + piece.at,
                color: color(piece),
                size: Pixels(piece.size()),
                line_height: text::LineHeight::default(),
                font: FONT,
                shaping: text::Shaping::Basic,
                ..canvas::Text::default()
            });
        }
        let geometry = frame.into_geometry();
        renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
            renderer.draw_geometry(geometry);
        });
    }

    /// A frame `size` big with room to spill out, stretched about its middle.
    fn frame(&self, renderer: &iced::Renderer, size: Size, stretch: Vector) -> Frame {
        let room = Rectangle::with_size(size);
        let mut frame = Frame::with_bounds(renderer, room.expand(size.height));
        let middle = Vector::new(room.center_x(), room.center_y());
        frame.translate(middle);
        frame.scale_nonuniform(stretch);
        frame.translate(-middle);
        frame
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Capsule {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _renderer: &iced::Renderer,
        _limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        if state.readout != Some(self.readout) {
            state.pieces = shaped(self.readout);
            state.readout = Some(self.readout);
            // Centered, the digits' line in the middle of the capsule.
            let text = width_of(&state.pieces) - 2.0 * theme::CAPSULE_PAD;
            let width = width_of(&state.pieces).ceil();
            let line = text::LineHeight::default()
                .to_absolute(Pixels(theme::CAPSULE_TEXT))
                .0;
            let start = Vector::new((width - text) / 2.0, (theme::CAPSULE_HEIGHT - line) / 2.0);
            for piece in &mut state.pieces {
                piece.at += start;
            }
        }
        let width = width_of(&state.pieces).ceil();
        layout::Node::new(Size::new(width, theme::CAPSULE_HEIGHT))
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        use iced::advanced::graphics::geometry::Renderer as _;

        let state = tree.state.downcast_ref::<State>();
        let p = Palette::of(theme);
        let bounds = layout.bounds();
        let track = Color {
            a: self.ink.a * p.track.a,
            ..self.ink
        };
        let squish = squish::current();
        let gulp = self.charging.then(|| state.pour.gulp());
        let swell = gulp.map_or(0.0, |gulp| gulp.swell);
        // Squished by its island, and swelling with each gulp, about its middle.
        let stretch = Vector::new(
            squish.x * (1.0 - icon::SWELL_X * swell),
            squish.y * (1.0 + icon::SWELL_Y * swell),
        );
        let moving = !squish.is_none() || gulp.is_some();

        // Cached on the screen's renderer, it can't go into a picture's (`snapshot::taking`).
        let shapes = if !moving && !crate::snapshot::taking() {
            let drawn = Some((bounds.size(), self.fraction, self.fill, track));
            if state.drawn.replace(drawn) != drawn {
                state.still.clear();
            }
            state.still.draw(renderer, bounds.size(), |frame| {
                self.paint(frame, bounds.size(), None, track);
            })
        } else {
            let mut frame = self.frame(renderer, bounds.size(), stretch);
            self.paint(&mut frame, bounds.size(), gulp, track);
            frame.into_geometry()
        };
        renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
            renderer.draw_geometry(shapes);
        });

        // The text twice: cut at where the fill rests, the ripple being too small to matter.
        let (on_fill, on_track) = inks(self.fill, p.island_bg, self.ink);
        let edge = bounds.center_x() + (bounds.width * (self.fraction - 0.5)) * stretch.x;
        // Room past the capsule's ends and edges for a stretch to spill into.
        let room = bounds.height;
        let (top, height) = (bounds.y - room, bounds.height + 2.0 * room);
        let start = bounds.x - room;
        let end = bounds.x + bounds.width + room;
        let sides = [
            (
                Rectangle::new(Point::new(start, top), Size::new(edge - start, height)),
                on_fill,
            ),
            (
                Rectangle::new(Point::new(edge, top), Size::new(end - edge, height)),
                on_track,
            ),
        ];
        // As a path only while it's stretched: charging, the ripple moves all the time but leaves
        // the text alone, so between gulps it stays the shaped paragraphs.
        let stretched = !squish.is_none() || swell > 0.0;
        let stretch = stretched.then_some(stretch);
        for (clip, ink) in sides {
            if clip.width > 0.0 {
                renderer.with_layer(clip, |renderer| {
                    self.write(&state.pieces, renderer, bounds, ink, stretch, viewport);
                });
            }
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return;
        };
        let state = tree.state.downcast_mut::<State>();
        if let Some(next) = state.pour.step(self.charging, *now) {
            shell.request_redraw_at(next);
        }
    }
}

impl<'a, M: 'a> From<Capsule> for Element<'a, M> {
    fn from(capsule: Capsule) -> Self {
        Element::new(capsule)
    }
}

#[cfg(test)]
mod tests {
    use eave_api::ui::Readout;
    use iced::Color;

    use super::*;

    fn width(readout: Readout) -> f32 {
        width_of(&shaped(readout))
    }

    #[test]
    fn text_on_the_fill_takes_the_island_color() {
        let (white, black) = (Color::WHITE, Color::BLACK);
        assert_eq!(inks(white, black, white), (black, white));
        assert_eq!(
            inks(black, white, black),
            (white, black),
            "the light scheme"
        );
    }

    #[test]
    fn the_width_follows_the_readout() {
        assert!(width(Readout::Span(93)) > width(Readout::Span(42)));
        assert!(width(Readout::Percent(100)) > width(Readout::Percent(9)));
    }
}
