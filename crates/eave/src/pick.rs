//! The picker's state: which mode is on, the area being dragged, the window under the pointer.
//! Pure: the host feeds it keys and pointer events and draws what it reports.

use eave_api::pick::{Choice, Mode, Picked, Rect};
use eave_hyprland::types::{Client, Monitor};
use iced::{Point, Size};

/// The smallest side, in logical pixels, a dragged area may have to count.
const MIN_AREA: f32 = 4.0;

/// One output as the picker sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub output: String,
    /// The output's logical size.
    pub size: Size,
    /// Pickable windows in output-local logical coordinates, topmost first.
    pub windows: Vec<Target>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub address: String,
    pub rect: Rect,
}

/// The windows of `monitor` the person can pick, and its size, from Hyprland's `clients`.
pub fn scene(monitor: &Monitor, clients: &[Client]) -> Scene {
    let scale = if monitor.scale > 0.0 {
        monitor.scale
    } else {
        1.0
    };
    let (width, height) = (monitor.width as f32 / scale, monitor.height as f32 / scale);
    // Transforms 1, 3, 5 and 7 turn the output a quarter.
    let size = if monitor.transform % 2 == 1 {
        Size::new(height, width)
    } else {
        Size::new(width, height)
    };

    let special = monitor.special_workspace.id;
    let mut shown: Vec<&Client> = clients
        .iter()
        .filter(|c| c.mapped && !c.hidden)
        .filter(|c| {
            c.workspace.id == monitor.active_workspace.id
                || (special != 0 && c.workspace.id == special)
                || (c.pinned && c.monitor == monitor.id)
        })
        .collect();
    // Floating windows sit above tiled ones, then the most recently focused first.
    shown.sort_by_key(|c| (!c.floating, c.focus_history_id.unwrap_or(i64::MAX)));

    let windows = shown
        .into_iter()
        .map(|c| Target {
            address: c.address.clone(),
            rect: Rect {
                x: (c.at[0] - monitor.x) as f32,
                y: (c.at[1] - monitor.y) as f32,
                width: c.size[0] as f32,
                height: c.size[1] as f32,
            },
        })
        .collect();

    Scene {
        output: monitor.name.clone(),
        size,
        windows,
    }
}

/// A key, as the host maps it from iced's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Escape,
    Other,
}

/// What happens to the picker, as `Message::Pick`.
#[derive(Debug, Clone)]
pub enum Event {
    /// The output the bar is on, looked into: the picker can open over it.
    Ready(Scene),
    Key(Key),
    /// The pointer, in output-local logical pixels.
    Pressed(Point),
    Moved(Point),
    Released(Point),
    /// A bar surface drew a frame, at a new size or not: once the picker has ended, the first
    /// one drawn without it, on its own surface, says it's off the screen.
    Drawn {
        window: iced::window::Id,
        resized: bool,
    },
    /// The picker is off the screen, or couldn't open: the widget can have its answer.
    Gone,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Stay,
    Done(Option<Picked>),
}

#[derive(Debug)]
pub struct Picker {
    scene: Scene,
    mode: Mode,
    video: bool,
    pointer: bool,
    /// Where an area drag started and where it is now, while the button is down.
    drag: Option<(Point, Point)>,
    area: Option<Rect>,
    hovered: Option<usize>,
}

impl Picker {
    pub fn new(scene: Scene, mode: Mode, video: bool, pointer: bool) -> Self {
        Self {
            scene,
            mode,
            video,
            pointer,
            drag: None,
            area: None,
            hovered: None,
        }
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn video(&self) -> bool {
        self.video
    }

    pub fn pointer(&self) -> bool {
        self.pointer
    }

    /// The area being dragged, or the one kept after the drag.
    pub fn selection(&self) -> Option<Rect> {
        match self.drag {
            Some((from, to)) => Some(self.span(from, to)),
            None => self.area,
        }
    }

    /// The window under the pointer, in window mode.
    pub fn hovered(&self) -> Option<&Target> {
        self.hovered.and_then(|i| self.scene.windows.get(i))
    }

    pub fn key(&mut self, key: Key) -> Outcome {
        match key {
            Key::Escape => return Outcome::Done(None),
            Key::Enter => match self.mode {
                Mode::Screen => return self.done(self.screen()),
                Mode::Area => {
                    if let Some(rect) = self.area {
                        return self.done(Choice::Area {
                            output: self.scene.output.clone(),
                            rect,
                        });
                    }
                }
                Mode::Window => {}
            },
            Key::Char(c) => match c.to_ascii_lowercase() {
                's' => self.switch(Mode::Area),
                'w' => self.switch(Mode::Window),
                'c' => self.switch(Mode::Screen),
                'v' => self.video = !self.video,
                'p' => self.pointer = !self.pointer,
                _ => {}
            },
            Key::Other => {}
        }
        Outcome::Stay
    }

    pub fn press(&mut self, at: Point) -> Outcome {
        match self.mode {
            Mode::Area => {
                self.area = None;
                self.drag = Some((at, at));
                Outcome::Stay
            }
            Mode::Window => {
                self.moved(at);
                match self.hovered().map(|t| t.address.clone()) {
                    Some(address) => self.done(Choice::Window { address }),
                    None => Outcome::Stay,
                }
            }
            Mode::Screen => self.done(self.screen()),
        }
    }

    pub fn moved(&mut self, at: Point) {
        if let Some((_, to)) = &mut self.drag {
            *to = at;
        }
        if self.mode == Mode::Window {
            self.hovered = self.scene.windows.iter().position(|t| contains(t.rect, at));
        }
    }

    pub fn release(&mut self, at: Point) -> Outcome {
        if let Some((from, _)) = self.drag.take() {
            let rect = self.span(from, at);
            self.area = (rect.width >= MIN_AREA && rect.height >= MIN_AREA).then_some(rect);
        }
        Outcome::Stay
    }

    fn switch(&mut self, mode: Mode) {
        self.mode = mode;
        self.drag = None;
        self.area = None;
        self.hovered = None;
    }

    fn screen(&self) -> Choice {
        Choice::Screen {
            output: self.scene.output.clone(),
        }
    }

    fn done(&self, choice: Choice) -> Outcome {
        Outcome::Done(Some(Picked {
            choice,
            video: self.video,
            pointer: self.pointer,
        }))
    }

    /// The rectangle between two corners, whichever way it was dragged, kept on the screen.
    fn span(&self, a: Point, b: Point) -> Rect {
        let clamp = |v: f32, max: f32| v.clamp(0.0, max);
        let (w, h) = (self.scene.size.width, self.scene.size.height);
        let (x0, x1) = (clamp(a.x.min(b.x), w), clamp(a.x.max(b.x), w));
        let (y0, y1) = (clamp(a.y.min(b.y), h), clamp(a.y.max(b.y), h));
        Rect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        }
    }
}

fn contains(rect: Rect, at: Point) -> bool {
    at.x >= rect.x && at.x < rect.x + rect.width && at.y >= rect.y && at.y < rect.y + rect.height
}

#[cfg(test)]
mod tests {
    use super::*;
    use eave_hyprland::types::WorkspaceRef;

    fn ws(id: i64) -> WorkspaceRef {
        WorkspaceRef {
            id,
            name: id.to_string(),
        }
    }

    fn monitor() -> Monitor {
        Monitor {
            name: "eDP-1".into(),
            id: 0,
            width: 3024,
            height: 1964,
            scale: 2.0,
            active_workspace: ws(1),
            ..Default::default()
        }
    }

    fn client(address: &str, workspace: i64, at: [i32; 2]) -> Client {
        Client {
            address: address.into(),
            workspace: ws(workspace),
            at,
            size: [100, 100],
            mapped: true,
            ..Default::default()
        }
    }

    fn addresses(scene: &Scene) -> Vec<&str> {
        scene.windows.iter().map(|t| t.address.as_str()).collect()
    }

    fn at(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn picker(mode: Mode) -> Picker {
        let clients = [client("a", 1, [0, 0]), client("b", 1, [200, 0])];
        Picker::new(scene(&monitor(), &clients), mode, false, false)
    }

    #[test]
    fn a_drag_up_and_left_is_normalized_and_clamped() {
        let mut p = picker(Mode::Area);
        p.press(at(500.0, 400.0));
        p.release(at(-20.0, 100.0));
        assert_eq!(
            p.selection(),
            Some(Rect {
                x: 0.0,
                y: 100.0,
                width: 500.0,
                height: 300.0
            })
        );
    }

    #[test]
    fn a_drag_is_clamped_to_the_bottom_right_too() {
        let mut p = picker(Mode::Area);
        p.press(at(1500.0, 900.0));
        p.release(at(2000.0, 2000.0));
        let r = p.selection().unwrap();
        assert_eq!((r.x + r.width, r.y + r.height), (1512.0, 982.0));
    }

    #[test]
    fn a_click_without_a_drag_selects_nothing() {
        let mut p = picker(Mode::Area);
        p.press(at(50.0, 50.0));
        assert_eq!(p.release(at(52.0, 90.0)), Outcome::Stay);
        assert_eq!(p.selection(), None);
        assert_eq!(p.key(Key::Enter), Outcome::Stay);
    }

    #[test]
    fn a_drag_in_progress_shows_as_the_selection() {
        let mut p = picker(Mode::Area);
        p.press(at(10.0, 10.0));
        p.moved(at(60.0, 40.0));
        assert_eq!(
            p.selection().map(|r| (r.width, r.height)),
            Some((50.0, 30.0))
        );
    }

    #[test]
    fn floating_windows_win_over_tiled_ones_under_the_pointer() {
        let mut tiled = client("tiled", 1, [0, 0]);
        tiled.focus_history_id = Some(0);
        let mut floating = client("floating", 1, [0, 0]);
        floating.floating = true;
        floating.focus_history_id = Some(3);
        let mut never = client("never", 1, [0, 0]);
        never.focus_history_id = None;
        let s = scene(&monitor(), &[never, tiled, floating]);
        assert_eq!(addresses(&s), ["floating", "tiled", "never"]);

        let mut p = Picker::new(s, Mode::Window, false, false);
        p.moved(at(10.0, 10.0));
        assert_eq!(p.hovered().map(|t| t.address.as_str()), Some("floating"));
        p.moved(at(500.0, 500.0));
        assert!(p.hovered().is_none());
    }

    #[test]
    fn windows_elsewhere_hidden_or_unmapped_never_match() {
        let mut m = monitor();
        m.special_workspace = ws(-98);
        let mut hidden = client("hidden", 1, [0, 0]);
        hidden.hidden = true;
        let mut unmapped = client("unmapped", 1, [0, 0]);
        unmapped.mapped = false;
        let mut pinned_here = client("pinned", 5, [0, 0]);
        pinned_here.pinned = true;
        let mut pinned_there = client("pinned-there", 5, [0, 0]);
        pinned_there.pinned = true;
        pinned_there.monitor = 1;
        let clients = [
            client("shown", 1, [0, 0]),
            client("special", -98, [0, 0]),
            client("other", 2, [0, 0]),
            hidden,
            unmapped,
            pinned_here,
            pinned_there,
        ];
        let s = scene(&m, &clients);
        assert_eq!(addresses(&s), ["shown", "special", "pinned"]);

        // With no special workspace open, id 0 matches nothing.
        let s = scene(&monitor(), &[client("zero", 0, [0, 0])]);
        assert!(s.windows.is_empty());
    }

    #[test]
    fn windows_are_placed_relative_to_their_monitor() {
        let mut m = monitor();
        m.x = 1512;
        m.y = 30;
        let s = scene(&m, &[client("a", 1, [1612, 80])]);
        let r = s.windows[0].rect;
        assert_eq!((r.x, r.y, r.width, r.height), (100.0, 50.0, 100.0, 100.0));
    }

    #[test]
    fn a_rotated_output_swaps_its_size() {
        assert_eq!(scene(&monitor(), &[]).size, Size::new(1512.0, 982.0));
        for transform in [1, 3, 5, 7] {
            let mut m = monitor();
            m.transform = transform;
            assert_eq!(scene(&m, &[]).size, Size::new(982.0, 1512.0));
        }
        let mut m = monitor();
        m.transform = 2;
        assert_eq!(scene(&m, &[]).size, Size::new(1512.0, 982.0));
    }

    #[test]
    fn pressing_a_window_picks_it_and_pressing_nothing_stays() {
        let mut p = picker(Mode::Window);
        assert_eq!(p.press(at(900.0, 900.0)), Outcome::Stay);
        let Outcome::Done(Some(picked)) = p.press(at(250.0, 10.0)) else {
            panic!("expected a pick");
        };
        assert_eq!(
            picked.choice,
            Choice::Window {
                address: "b".into()
            }
        );
    }

    #[test]
    fn keys_switch_mode_and_toggle_video_and_pointer() {
        let mut p = picker(Mode::Area);
        p.press(at(0.0, 0.0));
        p.release(at(100.0, 100.0));
        assert!(p.selection().is_some());

        assert_eq!(p.key(Key::Char('w')), Outcome::Stay);
        assert_eq!(p.mode(), Mode::Window);
        assert_eq!(p.selection(), None);
        p.key(Key::Char('c'));
        assert_eq!(p.mode(), Mode::Screen);
        p.key(Key::Char('s'));
        assert_eq!(p.mode(), Mode::Area);

        p.key(Key::Char('v'));
        p.key(Key::Char('p'));
        assert!((p.video(), p.pointer()) == (true, true));
        p.key(Key::Char('v'));
        assert!((p.video(), p.pointer()) == (false, true));
        p.key(Key::Char('x'));
        p.key(Key::Other);
        assert_eq!(p.mode(), Mode::Area);
    }

    #[test]
    fn escape_cancels_in_every_mode() {
        for mode in [Mode::Area, Mode::Window, Mode::Screen] {
            assert_eq!(picker(mode).key(Key::Escape), Outcome::Done(None));
        }
    }

    #[test]
    fn enter_takes_the_screen_or_the_area() {
        let mut p = Picker::new(scene(&monitor(), &[]), Mode::Screen, true, false);
        let Outcome::Done(Some(picked)) = p.key(Key::Enter) else {
            panic!("expected a pick");
        };
        assert_eq!(
            picked,
            Picked {
                choice: Choice::Screen {
                    output: "eDP-1".into()
                },
                video: true,
                pointer: false
            }
        );
        assert!(matches!(p.press(at(1.0, 1.0)), Outcome::Done(Some(_))));

        let mut p = picker(Mode::Area);
        assert_eq!(p.key(Key::Enter), Outcome::Stay);
        p.press(at(10.0, 20.0));
        p.release(at(110.0, 70.0));
        let Outcome::Done(Some(picked)) = p.key(Key::Enter) else {
            panic!("expected a pick");
        };
        assert_eq!(
            picked.choice,
            Choice::Area {
                output: "eDP-1".into(),
                rect: Rect {
                    x: 10.0,
                    y: 20.0,
                    width: 100.0,
                    height: 50.0
                }
            }
        );
        assert_eq!(picker(Mode::Window).key(Key::Enter), Outcome::Stay);
    }
}
