//! The host side of [`eave_api::ui::span`]: a stretch of time written as digits with smaller,
//! lighter units after them (`1h33`, `42m`, `12h`), never with a colon, so it doesn't read as a
//! clock. Each piece is its own paragraph, drawn on one baseline.

use iced::advanced::text::{self, Paragraph as _};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Layout, Widget, layout, mouse, renderer};
use iced::{Color, Element, Font, Length, Pixels, Point, Rectangle, Size};

use crate::counter::shape;
use crate::theme;

type Paragraph = <iced::Renderer as text::Renderer>::Paragraph;

/// Where the baseline sits in a line of text, as a share of its size: what lets a smaller unit
/// share the baseline of the bigger digits before it.
pub(crate) const BASELINE: f32 = 0.95;

/// How `minutes` is written, in pieces: `(text, is_unit)`. Under an hour it's minutes (`42m`), up
/// to ten hours it's hours and two-digit minutes (`1h33`), and from ten hours on it's hours alone
/// (`12h`).
pub(crate) fn parts(minutes: u32) -> Vec<(String, bool)> {
    let piece = |text: String, unit: bool| (text, unit);
    let hours = minutes / 60;
    if hours == 0 {
        vec![piece(minutes.to_string(), false), piece("m".into(), true)]
    } else if hours >= 10 {
        vec![piece(hours.to_string(), false), piece("h".into(), true)]
    } else {
        vec![
            piece(hours.to_string(), false),
            piece("h".into(), true),
            piece(format!("{:02}", minutes % 60), false),
        ]
    }
}

pub struct Span {
    minutes: u32,
    color: Color,
    unit_color: Color,
    size: f32,
    font: Option<Font>,
}

impl Span {
    /// `color` for the digits and `unit_color` for the units.
    pub fn new(minutes: u32, color: Color, unit_color: Color) -> Self {
        Self {
            minutes,
            color,
            unit_color,
            size: theme::TEXT_SIZE,
            font: None,
        }
    }

    /// Text at `size` in `font`, instead of a label's.
    pub fn text(mut self, size: f32, font: Font) -> Self {
        self.size = size;
        self.font = Some(font);
        self
    }

    fn unit_size(&self) -> f32 {
        self.size * theme::SPAN_UNIT_SCALE
    }
}

struct State {
    minutes: u32,
    /// Each piece shaped, with whether it's a unit.
    pieces: Vec<(Paragraph, bool)>,
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Span {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Option<State>>()
    }

    fn state(&self) -> tree::State {
        // Shaped on layout, which has the renderer.
        tree::State::new(None::<State>)
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        _limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<Option<State>>();
        if state
            .as_ref()
            .is_none_or(|state| state.minutes != self.minutes)
        {
            let pieces = parts(self.minutes)
                .into_iter()
                .map(|(text, unit)| {
                    let size = if unit { self.unit_size() } else { self.size };
                    (shape(&text, renderer, size, self.font), unit)
                })
                .collect();
            *state = Some(State {
                minutes: self.minutes,
                pieces,
            });
        }
        let width: f32 = state
            .iter()
            .flat_map(|state| &state.pieces)
            .map(|(paragraph, _)| paragraph.min_bounds().width)
            .sum();
        let height = text::LineHeight::default().to_absolute(Pixels(self.size)).0;
        layout::Node::new(Size::new(width.ceil(), height))
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &iced::Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::text::Renderer as _;

        let Some(state) = tree.state.downcast_ref::<Option<State>>().as_ref() else {
            return;
        };
        let bounds = layout.bounds();
        let drop = (self.size - self.unit_size()) * BASELINE;
        let mut x = bounds.x;
        for (paragraph, unit) in &state.pieces {
            let (y, color) = if *unit {
                (bounds.y + drop, self.unit_color)
            } else {
                (bounds.y, self.color)
            };
            renderer.fill_paragraph(paragraph, Point::new(x, y), color, *viewport);
            x += paragraph.min_bounds().width;
        }
    }
}

impl<'a, M: 'a> From<Span> for Element<'a, M> {
    fn from(span: Span) -> Self {
        Element::new(span)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_hours_and_minutes_without_a_colon() {
        let text = |m| parts(m).into_iter().map(|(s, _)| s).collect::<String>();
        assert_eq!(text(0), "0m");
        assert_eq!(text(42), "42m");
        assert_eq!(text(60), "1h00");
        assert_eq!(text(93), "1h33");
        assert_eq!(text(599), "9h59");
        assert_eq!(text(600), "10h");
        assert_eq!(text(749), "12h");
        assert_eq!(
            parts(93),
            vec![
                ("1".into(), false),
                ("h".into(), true),
                ("33".into(), false)
            ]
        );
    }
}
