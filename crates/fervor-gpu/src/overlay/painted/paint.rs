//! What F9's cards are drawn from: the figures of the moment ([`Snapshot`]).

/// The figures a card is drawn from, taken every quarter of a second.
#[derive(Clone)]
pub(super) struct Snapshot {
    /// The title's frame rate since the last snapshot.
    pub(super) fps: f64,
    /// Frame generation: frames shown for each of the title's (0: off), and whether it is AMD's.
    pub(super) generation: (u32, bool),
    /// The frames a second the screen shows (generated ones included).
    pub(super) screen_fps: f64,
    pub(super) height: u32,
    /// The panel's size it is for (the compact card or the full one).
    pub(super) size: crate::overlay::perf::Size,
    /// The last minute's counted frames' times (ms), oldest first.
    pub(super) frames: Vec<f32>,
}
