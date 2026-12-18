//! A selection the host draws: the plugin hands in frozen frames of the outputs, the host shows
//! them full-screen for the person to pick an area, a window or a screen, and the answer comes
//! back as a message.

use std::fmt;
use std::sync::Arc;

use crate::ui::Pixels;

/// What the person is picking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Area,
    Window,
    Screen,
}

/// A rectangle in an output's own logical coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// A frozen picture of one output. Upright RGBA of any size: the host stretches it to the output.
#[derive(Debug, Clone)]
pub struct Frame {
    output: String,
    pixels: Pixels,
}

impl Frame {
    pub fn new(output: impl Into<String>, pixels: Pixels) -> Self {
        Self {
            output: output.into(),
            pixels,
        }
    }

    pub fn output(&self) -> &str {
        &self.output
    }

    pub fn pixels(&self) -> &Pixels {
        &self.pixels
    }
}

/// What was picked.
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    Area { output: String, rect: Rect },
    Window { address: String },
    Screen { output: String },
}

/// The answer to a [`Pick`]: the choice, and the options the person left on.
#[derive(Debug, Clone, PartialEq)]
pub struct Picked {
    pub choice: Choice,
    pub video: bool,
    pub pointer: bool,
}

/// A request for the host to draw a selection over `frames`. The widget gets `on_pick`'s message
/// when it ends: `None` if the person cancelled.
pub struct Pick<M> {
    mode: Mode,
    video: bool,
    pointer: bool,
    frames: Vec<Frame>,
    on_pick: Arc<dyn Fn(Option<Picked>) -> M + Send + Sync>,
}

impl<M> Pick<M> {
    pub fn new(mode: Mode, on_pick: impl Fn(Option<Picked>) -> M + Send + Sync + 'static) -> Self {
        Self {
            mode,
            video: false,
            pointer: false,
            frames: Vec::new(),
            on_pick: Arc::new(on_pick),
        }
    }

    /// Whether the video option starts on.
    pub fn video(mut self, video: bool) -> Self {
        self.video = video;
        self
    }

    /// Whether the pointer option starts on.
    pub fn pointer(mut self, pointer: bool) -> Self {
        self.pointer = pointer;
        self
    }

    pub fn frames(mut self, frames: Vec<Frame>) -> Self {
        self.frames = frames;
        self
    }

    pub fn map<N>(self, f: impl Fn(M) -> N + Send + Sync + 'static) -> Pick<N>
    where
        M: 'static,
    {
        let on_pick = self.on_pick;
        Pick {
            mode: self.mode,
            video: self.video,
            pointer: self.pointer,
            frames: self.frames,
            on_pick: Arc::new(move |picked| f(on_pick(picked))),
        }
    }

    #[doc(hidden)]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    #[doc(hidden)]
    pub fn is_video(&self) -> bool {
        self.video
    }

    #[doc(hidden)]
    pub fn is_pointer(&self) -> bool {
        self.pointer
    }

    #[doc(hidden)]
    pub fn frames_ref(&self) -> &[Frame] {
        &self.frames
    }

    #[doc(hidden)]
    pub fn answer(&self, picked: Option<Picked>) -> M {
        (self.on_pick)(picked)
    }
}

impl<M> fmt::Debug for Pick<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pick")
            .field("mode", &self.mode)
            .field("video", &self.video)
            .field("pointer", &self.pointer)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pick_maps_its_answer() {
        let pick = Pick::new(Mode::Area, |p| p.is_some()).map(|b| if b { 1 } else { 0 });
        assert_eq!(pick.mode(), Mode::Area);
        assert_eq!(pick.answer(None), 0);
        let picked = Picked {
            choice: Choice::Screen {
                output: "eDP-1".into(),
            },
            video: false,
            pointer: false,
        };
        assert_eq!(pick.answer(Some(picked)), 1);
    }
}
