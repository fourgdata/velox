// Ported from the author's own panels for VIctory and Darner (their `hud.rs`): the palette.
//! What a painted panel is drawn from: the figures of the moment ([`Snapshot`]) and the palette.

/// The figures a painted panel is drawn from, taken every half second (the card's every quarter).
#[derive(Clone)]
pub(super) struct Snapshot {
    /// The title's frame rate, its frame time and the 1 % low's rate.
    pub(super) fps: f64,
    pub(super) frame_ms: f64,
    pub(super) low1_fps: f64,
    /// Frame generation: frames shown for each of the title's (0: off), and whether it is AMD's.
    pub(super) generation: (u32, bool),
    /// The frames a second the screen shows (generated ones included).
    pub(super) screen_fps: f64,
    /// Whether any frame counts yet (until then the figures show "--").
    pub(super) counted: bool,
    pub(super) height: u32,
    /// Whether it is for the Fervor card (F9's second size), and then the last minute's counted
    /// frames' times (ms), oldest first.
    pub(super) card: bool,
    pub(super) frames: Vec<f32>,
}

// Palette (sRGB 0..255), Fervor's: the frame rates in red, the words beside them silver.
pub(super) const O_WHITE: [u8; 3] = [255, 255, 255];
pub(super) const O_LABEL: [u8; 3] = [196, 198, 206];
/// The frame rates (the title's and, with frame generation, the screen's).
pub(super) const O_RED: [u8; 3] = crate::overlay::RATE_RED;
