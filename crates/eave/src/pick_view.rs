//! The picker on screen (D-138): the output's frozen frame filling the bar's surface, a veil over
//! it with the selection, or the window under the pointer, left clear, a line round that and its
//! size, and an island at the bottom with the modes and the options. It fades in as it opens.

use std::time::Instant;

use eave_api::erased::AnyMessage;
use eave_api::pick::{Mode, Rect};
use eave_api::ui::{self as ui};
use iced::advanced::image::{self as image_renderer, FilterMethod};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer};
use iced::widget::{container, image, opaque, pin, stack, text};
use iced::{
    Background, Border, Color, Element, Event, Length, Padding, Point, Rectangle, Size, Vector,
    keyboard, window,
};

use crate::apps::Icons;
use crate::kit;
use crate::pick::{self, Key, Picker};
use crate::spring::{FADE, MAX_FRAME, Spring};
use crate::theme::{self, Palette};

/// Where the picker is drawn: the surface's top left corner in the output, which the bezel's
/// insets move in from its own (D-71), and how what the bar is on scales.
#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub origin: Vector,
    pub scale: f32,
    /// How far the bezel hides the bottom of the screen.
    pub bottom: f32,
}

/// The picker over `image`, the frozen frame of its output (or just the veil without one).
pub fn view<'a, M: 'a>(
    picker: &Picker,
    image: Option<&image::Handle>,
    place: Place,
    icons: &Icons,
    palette: &'static Palette,
    radius: f32,
    on_event: fn(pick::Event) -> M,
) -> Element<'a, M> {
    let scene = picker.scene();
    // What's picked: the area, the window under the pointer, or the whole screen.
    let picked = match picker.mode() {
        Mode::Area => picker.selection(),
        Mode::Window => picker.hovered().map(|target| target.rect),
        Mode::Screen => Some(Rect {
            x: 0.0,
            y: 0.0,
            width: scene.size.width,
            height: scene.size.height,
        }),
    }
    .map(|rect| {
        Rectangle::new(
            Point::new(rect.x, rect.y),
            Size::new(rect.width, rect.height),
        )
    });

    let backdrop = Backdrop {
        image: image.cloned(),
        origin: place.origin,
        size: scene.size,
        clear: picked,
        outline: picker.mode() != Mode::Screen,
        palette,
        on_event,
    };
    let readout = picked
        .filter(|_| picker.mode() != Mode::Screen)
        .map(|rect| readout(rect - place.origin, place.scale, scene.size, palette));
    let toolbar = container(opaque(toolbar(picker, icons, palette, radius, on_event)))
        .center_x(Length::Fill)
        .align_bottom(Length::Fill)
        .padding(Padding {
            bottom: place.bottom + theme::PICK_TOOLBAR_LIFT,
            ..Padding::ZERO
        });
    let mut layers = stack![Element::new(backdrop)];
    if let Some(readout) = readout {
        layers = layers.push(readout);
    }
    layers.push(toolbar).into()
}

/// How big what's picked is, in the screen's own pixels, just under its bottom left corner, or
/// above it where there's no room below. `rect` is in the surface's coordinates.
fn readout<'a, M: 'a>(
    rect: Rectangle,
    scale: f32,
    screen: Size,
    palette: &'static Palette,
) -> Element<'a, M> {
    let physical = |logical: f32| (logical * scale).round() as u32;
    let label = text(format!(
        "{} × {}",
        physical(rect.width),
        physical(rect.height)
    ))
    .size(theme::SMALL_SIZE)
    .font(theme::STRONG_FONT)
    .color(palette.normal);
    let gap = f32::from(theme::EDGE_GAP);
    // About as tall as the label: room for it is all that's asked.
    let tall = theme::SMALL_SIZE + 2.0 * gap;
    let y = if rect.y + rect.height + gap + tall <= screen.height {
        rect.y + rect.height + gap
    } else {
        (rect.y - gap - tall).max(gap)
    };
    let badge = container(label)
        .padding(theme::KEYCAP_PADDING.map(|padding| padding + 2))
        .style(move |_| container::Style {
            background: Some(Background::Color(palette.island_bg)),
            border: Border::default().rounded(theme::BADGE_RADIUS),
            ..container::Style::default()
        });
    pin(badge).x(rect.x.max(gap)).y(y).into()
}

/// The island at the bottom: the modes, the options, and their keys.
fn toolbar<'a, M: 'a>(
    picker: &Picker,
    icons: &Icons,
    palette: &'static Palette,
    radius: f32,
    on_event: fn(pick::Event) -> M,
) -> Element<'a, M> {
    let key = |c: char| AnyMessage::new(pick::Event::Key(Key::Char(c)));
    let named = |name: &str, c: char| {
        ui::row([
            ui::label(name.to_string()),
            ui::keys(ui::shortcut(c.to_ascii_uppercase())),
        ])
    };
    let current = match picker.mode() {
        Mode::Area => 0,
        Mode::Window => 1,
        Mode::Screen => 2,
    };
    let node = ui::row([
        ui::switcher(
            [
                (named("Area", 'c'), key('c')),
                (named("Window", 'w'), key('w')),
                (named("Screen", 's'), key('s')),
            ],
            Some(current),
        ),
        named("Video", 'v'),
        ui::toggle(picker.video(), key('v')),
        named("Pointer", 'p'),
        ui::toggle(picker.pointer(), key('p')),
    ]);
    // Every message in it is the picker's own.
    let content = kit::panel(node, icons, palette, radius).map(move |message: AnyMessage| {
        on_event(message.downcast().unwrap_or(pick::Event::Key(Key::Other)))
    });
    container(content)
        .padding(theme::PANEL_PADDING)
        .style(move |_| container::Style {
            background: Some(Background::Color(palette.island_bg)),
            border: Border::default().rounded(theme::panel_corner(radius)),
            ..container::Style::default()
        })
        .into()
}

/// The frozen frame and the veil, which take the pointer and the keyboard for the picker.
struct Backdrop<M> {
    image: Option<image::Handle>,
    /// The surface's top left corner in the output.
    origin: Vector,
    /// The output's logical size, which the frame is stretched to.
    size: Size,
    /// What's left clear of the veil, in the output's coordinates.
    clear: Option<Rectangle>,
    /// Whether a line goes round it.
    outline: bool,
    palette: &'static Palette,
    on_event: fn(pick::Event) -> M,
}

/// The fade in, and where the pointer was last, so a drag let go of over the island ends where it
/// was let go.
struct State {
    fade: Spring,
    last: Option<Instant>,
    pointer: Option<Point>,
}

impl Default for State {
    fn default() -> Self {
        let mut fade = Spring::new(0.0, FADE);
        fade.target = 1.0;
        Self {
            fade,
            last: None,
            pointer: None,
        }
    }
}

impl<M> Backdrop<M> {
    /// Where `position` on the surface is in the output.
    fn in_output(&self, position: Point) -> Point {
        position + self.origin
    }
}

/// The key the picker hears for one iced reports. Held with Ctrl, Alt or Super, it's someone
/// else's shortcut, not the picker's.
fn key(key: &keyboard::Key, modifiers: keyboard::Modifiers) -> Key {
    use keyboard::key::Named;
    if modifiers.control() || modifiers.alt() || modifiers.logo() {
        return Key::Other;
    }
    match key {
        keyboard::Key::Named(Named::Enter) => Key::Enter,
        keyboard::Key::Named(Named::Escape) => Key::Escape,
        keyboard::Key::Character(c) => c.chars().next().map_or(Key::Other, Key::Char),
        _ => Key::Other,
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Backdrop<M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let origin = layout.bounds().position();
        // Over the island too, so a drag carries on under it.
        let at = cursor
            .land()
            .position()
            .map(|p| self.in_output(p - (origin - Point::ORIGIN)));
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(p) = cursor.position_over(layout.bounds()) {
                    let p = self.in_output(p - (origin - Point::ORIGIN));
                    state.pointer = Some(p);
                    shell.publish((self.on_event)(pick::Event::Pressed(p)));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(p) = at {
                    state.pointer = Some(p);
                    shell.publish((self.on_event)(pick::Event::Moved(p)));
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(p) = at.or(state.pointer) {
                    shell.publish((self.on_event)(pick::Event::Released(p)));
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: pressed,
                modifiers,
                ..
            }) => {
                shell.publish((self.on_event)(pick::Event::Key(key(pressed, *modifiers))));
                shell.capture_event();
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                let dt = state.last.map_or(0.0, |last| {
                    now.saturating_duration_since(last)
                        .min(MAX_FRAME)
                        .as_secs_f32()
                });
                state.last = Some(*now);
                state.fade.advance(dt);
                if state.fade.at_rest() {
                    state.fade.settle();
                } else {
                    shell.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &iced::Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        use image_renderer::Renderer as _;

        let fade = tree
            .state
            .downcast_ref::<State>()
            .fade
            .value
            .clamp(0.0, 1.0);
        let bounds = layout.bounds();
        // From the output's coordinates to the surface's.
        let shift = Vector::new(bounds.x, bounds.y) - self.origin;
        if let Some(handle) = &self.image {
            renderer.draw_image(
                image_renderer::Image {
                    filter_method: FilterMethod::Linear,
                    opacity: fade,
                    snap: false,
                    ..image_renderer::Image::new(handle.clone())
                },
                Rectangle::new(Point::ORIGIN + shift, self.size),
                bounds,
            );
        }
        let veil = Color {
            a: self.palette.veil.a * fade,
            ..self.palette.veil
        };
        let mut fill = |rect: Rectangle| {
            if let Some(rect) = rect.intersection(&bounds) {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: rect,
                        ..renderer::Quad::default()
                    },
                    veil,
                );
            }
        };
        let Some(clear) = self.clear.map(|clear| clear + shift) else {
            fill(bounds);
            return;
        };
        // Above, below, left and right of what's clear.
        let (right, bottom) = (bounds.x + bounds.width, bounds.y + bounds.height);
        let (clear_right, clear_bottom) = (clear.x + clear.width, clear.y + clear.height);
        fill(Rectangle::new(
            bounds.position(),
            Size::new(bounds.width, clear.y - bounds.y),
        ));
        fill(Rectangle::new(
            Point::new(bounds.x, clear_bottom),
            Size::new(bounds.width, bottom - clear_bottom),
        ));
        fill(Rectangle::new(
            Point::new(bounds.x, clear.y),
            Size::new(clear.x - bounds.x, clear.height),
        ));
        fill(Rectangle::new(
            Point::new(clear_right, clear.y),
            Size::new(right - clear_right, clear.height),
        ));
        if self.outline {
            let ink = Color {
                a: self.palette.normal.a * fade,
                ..self.palette.normal
            };
            renderer.fill_quad(
                renderer::Quad {
                    bounds: clear.expand(theme::PICK_OUTLINE),
                    border: Border {
                        color: ink,
                        width: theme::PICK_OUTLINE,
                        radius: 0.0.into(),
                    },
                    ..renderer::Quad::default()
                },
                Color::TRANSPARENT,
            );
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        mouse::Interaction::Crosshair
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_held_with_ctrl_alt_or_super_are_someone_elses() {
        use keyboard::Modifiers;
        let c = keyboard::Key::Character("c".into());
        assert_eq!(key(&c, Modifiers::empty()), Key::Char('c'));
        assert_eq!(key(&c, Modifiers::SHIFT), Key::Char('c'));
        for held in [Modifiers::CTRL, Modifiers::ALT, Modifiers::LOGO] {
            assert_eq!(key(&c, held), Key::Other);
        }
        let escape = keyboard::Key::Named(keyboard::key::Named::Escape);
        assert_eq!(key(&escape, Modifiers::empty()), Key::Escape);
    }
}
