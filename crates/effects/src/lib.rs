//! Deterministic motion for polished recordings: springs, the auto-zoom camera, cursor smoothing,
//! click ripples, keystroke chips and canvas geometry. No GPU and no I/O: everything here is
//! plain math over the recording's input log, so it's fast to rebuild on every edit and fully
//! unit-tested.

pub mod camera;
pub mod composition;
pub mod cursor;
pub mod geometry;
pub mod keys;
pub mod spring;

pub use camera::{AutoZoomParams, CameraTrack, View, auto_segments, regenerate_auto};
pub use composition::{Composition, CursorFrame, FrameState, RippleFrame, WebcamFrame};
pub use cursor::CursorTrack;
pub use geometry::{Canvas, Rect};
pub use keys::Platform;
pub use spring::{FixedStepSpring, Spring, SpringState};
