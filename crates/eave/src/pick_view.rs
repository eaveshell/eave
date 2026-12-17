//! The picker on screen (D-138): the output's frozen frame filling the bar's surface, a veil over
//! it with the selection, or the window under the pointer, left clear, a line round that and its
//! size, and an island at the bottom with the modes and the options. It fades in as it opens.

use std::time::Instant;

use eave_api::erased::AnyMessage;
use eave_api::pick::{Mode, Rect};
use eave_api::ui::{self as ui};
use iced::advanced::image::{self as image_renderer, FilterMethod};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::widget::{container, image, opaque, stack, text};
use iced::{
    Background, Border, Color, Element, Event, Length, Point, Rectangle, Size, Vector, keyboard,
    window,
};

use crate::apps::Icons;
use crate::pick::{self, Key, Picker};
use crate::spring::{FADE, MAX_FRAME, Spring};
use crate::theme::{self, Palette};
use crate::{glass, kit};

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
        .map(|rect| (readout(rect, place.scale, palette), rect - place.origin));
    let chrome = Chrome {
        toolbar: opaque(toolbar(picker, icons, palette, radius, on_event)),
        readout,
        bottom: place.bottom,
    };
    Element::new(Atop {
        content: stack![Element::new(backdrop), Element::new(chrome)].into(),
    })
}

/// How big what's picked is, in the screen's own pixels, in a badge.
fn readout<'a, M: 'a>(rect: Rectangle, scale: f32, palette: &'static Palette) -> Element<'a, M> {
    let physical = |logical: f32| (logical * scale).round() as u32;
    let label = text(format!(
        "{} × {}",
        physical(rect.width),
        physical(rect.height)
    ))
    .size(theme::SMALL_SIZE)
    .font(theme::STRONG_FONT)
    .color(palette.normal);
    container(label)
        .padding(theme::KEYCAP_PADDING.map(|padding| padding + 2))
        .style(move |_| container::Style {
            background: Some(Background::Color(palette.island_bg)),
            border: Border::default().rounded(theme::BADGE_RADIUS),
            ..container::Style::default()
        })
        .into()
}

/// Where the readout goes for what's picked, `around`: just under its bottom left corner, or
/// above it where there's no room below, or inside its top where there's none above either.
/// Always on what shows of the screen, `room`, and clear of the toolbar.
fn readout_at(around: Rectangle, badge: Size, room: Rectangle, toolbar: Rectangle) -> Point {
    let gap = f32::from(theme::EDGE_GAP);
    let x = around
        .x
        .min(room.x + room.width - gap - badge.width)
        .max(room.x + gap);
    let fits = |y: f32| {
        y >= room.y + gap
            && y + badge.height <= room.y + room.height - gap
            && !Rectangle::new(Point::new(x, y), badge).intersects(&toolbar.expand(gap))
    };
    let below = around.y + around.height + gap;
    let above = around.y - gap - badge.height;
    let inside = around.y + gap;
    let y = [below, above, inside]
        .into_iter()
        .find(|y| fits(*y))
        .unwrap_or(room.y + gap);
    Point::new(x, y)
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
                (named("Area", 's'), key('s')),
                (named("Window", 'w'), key('w')),
                (named("Screen", 'c'), key('c')),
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

/// The toolbar at the bottom, lifted off what the bezel hides, and the readout beside what's
/// picked, kept clear of it: placed once both are measured.
struct Chrome<'a, M> {
    toolbar: Element<'a, M>,
    /// The readout, and what's picked in the surface's coordinates.
    readout: Option<(Element<'a, M>, Rectangle)>,
    /// How far the bezel hides the bottom of the surface.
    bottom: f32,
}

impl<'a, M> Chrome<'a, M> {
    fn children(&self) -> impl Iterator<Item = &Element<'a, M>> {
        std::iter::once(&self.toolbar).chain(self.readout.as_ref().map(|(badge, _)| badge))
    }

    fn children_mut(&mut self) -> impl Iterator<Item = &mut Element<'a, M>> {
        std::iter::once(&mut self.toolbar).chain(self.readout.as_mut().map(|(badge, _)| badge))
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Chrome<'_, M> {
    fn children(&self) -> Vec<Tree> {
        self.children().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children().collect::<Vec<_>>());
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let max = limits.max();
        let loose = layout::Limits::new(Size::ZERO, max);
        let room = Rectangle::new(
            Point::ORIGIN,
            Size::new(max.width, (max.height - self.bottom).max(0.0)),
        );
        let toolbar = self
            .toolbar
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, &loose);
        let size = toolbar.size();
        let toolbar = toolbar.move_to(Point::new(
            (room.width - size.width) / 2.0,
            room.height - theme::PICK_TOOLBAR_LIFT - size.height,
        ));
        let mut children = vec![toolbar];
        if let Some((badge, around)) = &mut self.readout {
            let badge = badge
                .as_widget_mut()
                .layout(&mut tree.children[1], renderer, &loose);
            let at = readout_at(*around, badge.size(), room, children[0].bounds());
            children.push(badge.move_to(at));
        }
        layout::Node::with_children(max, children)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        for ((child, tree), layout) in self
            .children_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        for ((child, tree), layout) in self.children().zip(&tree.children).zip(layout.children()) {
            child
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.children()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((child, tree), layout)| {
                child
                    .as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        for ((child, tree), layout) in self
            .children_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child
                .as_widget_mut()
                .operate(tree, layout, renderer, operation);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        let children: Vec<_> = self
            .children_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .filter_map(|((child, tree), layout)| {
                child
                    .as_widget_mut()
                    .overlay(tree, layout, renderer, viewport, translation)
            })
            .collect();
        (!children.is_empty()).then(|| overlay::Group::with_children(children).overlay())
    }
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

/// The picker above everything else on the surface, popovers included: islands draw those in
/// overlays, and a later overlay of the same level still gets events after them, so the picker
/// is an overlay's own overlay, a level up. iced draws it last and hands it events first: what
/// it takes, nothing under it sees, and nothing under it has the pointer.
struct Atop<'a, M> {
    content: Element<'a, M>,
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Atop<'_, M> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        _limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(Size::ZERO)
    }

    fn draw(
        &self,
        _tree: &Tree,
        _renderer: &mut iced::Renderer,
        _theme: &iced::Theme,
        _style: &renderer::Style,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        _layout: Layout<'b>,
        _renderer: &iced::Renderer,
        _viewport: &Rectangle,
        _translation: Vector,
    ) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        Some(overlay::Element::new(Box::new(Level {
            content: &mut self.content,
            tree: &mut tree.children[0],
        })))
    }
}

/// The level of the other overlays: nothing on it, just the picker a level up.
struct Level<'b, 'a, M> {
    content: &'b mut Element<'a, M>,
    tree: &'b mut Tree,
}

impl<M> overlay::Overlay<M, iced::Theme, iced::Renderer> for Level<'_, '_, M> {
    fn layout(&mut self, _renderer: &iced::Renderer, _bounds: Size) -> layout::Node {
        layout::Node::new(Size::ZERO)
    }

    fn draw(
        &self,
        _renderer: &mut iced::Renderer,
        _theme: &iced::Theme,
        _style: &renderer::Style,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
    ) {
    }

    fn overlay<'c>(
        &'c mut self,
        _layout: Layout<'c>,
        _renderer: &iced::Renderer,
    ) -> Option<overlay::Element<'c, M, iced::Theme, iced::Renderer>> {
        Some(overlay::Element::new(Box::new(Top {
            content: &mut *self.content,
            tree: &mut *self.tree,
        })))
    }
}

/// The picker itself, over the whole surface.
struct Top<'c, 'a, M> {
    content: &'c mut Element<'a, M>,
    tree: &'c mut Tree,
}

impl<M> overlay::Overlay<M, iced::Theme, iced::Renderer> for Top<'_, '_, M> {
    fn layout(&mut self, renderer: &iced::Renderer, bounds: Size) -> layout::Node {
        self.content.as_widget_mut().layout(
            self.tree,
            renderer,
            &layout::Limits::new(Size::ZERO, bounds),
        )
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        // Over the glass, not of it: the islands it covers aren't, and its own aren't either.
        glass::frame::hushed(|| {
            self.content.as_widget().draw(
                self.tree,
                renderer,
                theme,
                style,
                layout,
                cursor,
                &layout.bounds(),
            );
        });
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
    ) {
        self.content.as_widget_mut().update(
            self.tree,
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            &layout.bounds(),
        );
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            self.tree,
            layout,
            cursor,
            &layout.bounds(),
            renderer,
        )
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(self.tree, layout, renderer, operation);
    }

    fn overlay<'d>(
        &'d mut self,
        layout: Layout<'d>,
        renderer: &iced::Renderer,
    ) -> Option<overlay::Element<'d, M, iced::Theme, iced::Renderer>> {
        let viewport = layout.bounds();
        self.content
            .as_widget_mut()
            .overlay(self.tree, layout, renderer, &viewport, Vector::ZERO)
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
    #[test]
    fn the_picker_takes_a_click_before_a_popover_under_it() {
        use iced::widget::{Space, float, mouse_area};
        use iced_runtime::user_interface::{Cache, UserInterface};

        #[derive(Debug, Clone, PartialEq)]
        enum Took {
            Popover,
            Picker,
        }
        let everywhere = || Space::new().width(Length::Fill).height(Length::Fill);
        // Drawn in an overlay, as an island draws its popover, and earlier in the stack.
        let popover = float(mouse_area(everywhere()).on_press(Took::Popover))
            .translate(|_, _| Vector::new(0.0, 1.0));
        let picker = Atop {
            content: mouse_area(everywhere()).on_press(Took::Picker).into(),
        };
        let root: Element<'_, Took> = stack![popover, Element::new(picker)].into();
        let mut renderer = crate::snapshot::made().expect("a headless renderer");
        let mut ui = UserInterface::build(
            root,
            Size::new(200.0, 100.0),
            Cache::default(),
            &mut renderer,
        );
        let mut took = Vec::new();
        ui.update(
            &[Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left,
            ))],
            mouse::Cursor::Available(Point::new(100.0, 50.0)),
            &mut renderer,
            &mut iced::advanced::clipboard::Null,
            &mut took,
        );
        assert_eq!(took, [Took::Picker]);
    }

    #[test]
    fn the_readout_stays_on_screen_and_clear_of_the_toolbar() {
        let rect = |x, y, w, h| Rectangle::new(Point::new(x, y), Size::new(w, h));
        let gap = f32::from(theme::EDGE_GAP);
        let badge = Size::new(80.0, 20.0);
        // What shows of a 1000 × 600 surface, the bezel hiding its bottom 40.
        let room = rect(0.0, 0.0, 1000.0, 560.0);
        let toolbar = rect(350.0, 480.0, 300.0, 56.0);
        let at = |around| readout_at(around, badge, room, toolbar);

        // Under its bottom left corner.
        assert_eq!(
            at(rect(100.0, 100.0, 200.0, 100.0)),
            Point::new(100.0, 200.0 + gap)
        );
        // Above it, when below is past what shows, even with room on the surface.
        assert_eq!(
            at(rect(100.0, 300.0, 200.0, 240.0)),
            Point::new(100.0, 300.0 - gap - 20.0)
        );
        // Above it, when below is the toolbar.
        assert_eq!(
            at(rect(400.0, 300.0, 200.0, 160.0)),
            Point::new(400.0, 300.0 - gap - 20.0)
        );
        // Inside its top, with no room either way.
        assert_eq!(at(rect(100.0, 0.0, 200.0, 560.0)), Point::new(100.0, gap));
        // Kept from running off the right, and the left.
        assert_eq!(at(rect(980.0, 100.0, 20.0, 20.0)).x, 1000.0 - gap - 80.0);
        assert_eq!(at(rect(0.0, 100.0, 20.0, 20.0)).x, gap);
    }
}
