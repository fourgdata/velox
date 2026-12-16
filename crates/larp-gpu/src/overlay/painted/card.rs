//! The Fervor card, F9's second size: what the game runs at (the rate large, the frame time, the
//! last minute's average, lows and best second, a graph of the last frames' times), then the PC
//! that runs it (the card: its name, load, time a frame, draws and memory by the layer's pools; the
//! processor: its name, each core's load and the game's share; the memory: the game's and the
//! system's), with the upscaler and frame generation in its head. Our own drawing, in Fervor's red
//! on the background chosen in the menu.

use super::super::panels;
use super::canvas::{Align, Canvas, FIGURES};
use super::machine::Machine;
use super::paint::Snapshot;
use crate::hostmem::Pool;

/// The card's width, in reference units ([`super::small::scale`]), and its inner margin.
const W: f32 = 324.0;
const PAD: f32 = 14.0;
/// The frames the graph shows.
const GRAPH_FRAMES: usize = 120;
/// A frame of the 30 fps the game is made for, and of 60.
const MS_30: f32 = 1000.0 / 30.0;
const MS_60: f32 = 1000.0 / 60.0;

const RED: [u8; 3] = crate::overlay::RATE_RED;
/// Fervor's red, of the logo and the chips.
const BRAND: [u8; 3] = [232, 38, 51];
const BRAND_LIGHT: [u8; 3] = [255, 90, 99];
const WHITE: [u8; 3] = [255, 255, 255];
const TEXT: [u8; 3] = [214, 216, 224];
const DIM: [u8; 3] = [150, 154, 168];
const AMBER: [u8; 3] = [255, 176, 64];
const GREEN: [u8; 3] = [86, 204, 124];
const TRACK: [u8; 3] = [255, 255, 255];

/// What the card shows.
pub(super) struct Figures {
    /// The title's rate over the last second and its frame time.
    pub fps: f64,
    pub frame_ms: f64,
    /// The last minute's average rate, its 1 % and 0.1 % lows (ms) and its best second's rate.
    pub average: Option<f64>,
    pub lows: Option<[f32; 2]>,
    pub best: Option<f64>,
    /// The last frames' times (ms), oldest first.
    pub graph: Vec<f32>,
    /// Frame generation: frames shown for each of the title's (0 or 1: off), and the rate shown.
    pub shown_each: u32,
    pub screen_fps: f64,
    pub upscaler: Option<&'static str>,
    pub version: &'static str,
    /// The card's busy share (percent), the megabytes a frame copied and the draws a frame made.
    pub busy: Option<f32>,
    pub copied: Option<f32>,
    pub draws: Option<f32>,
    pub machine: Machine,
    /// Pipelines being made now and queued behind them, while any is.
    pub compiling: Option<(u64, u64)>,
    pub height: u32,
}

impl Figures {
    /// The card's figures from `s` (a snapshot with the minute's frames) and the PC's.
    pub fn gather(s: &Snapshot, machine: Machine) -> Figures {
        let [busy, copied, draws] = crate::overlay::perf::last_second();
        let [_, _, making, waiting] = crate::pipeline::host_counts();
        let fps = last_second_rate(&s.frames).unwrap_or(s.fps);
        Figures {
            fps,
            frame_ms: if fps > 0.0 { 1000.0 / fps } else { 0.0 },
            average: average_rate(&s.frames),
            lows: crate::overlay::perf::frame_lows(s.frames.iter().copied()).map(|[one, tenth, _]| [one, tenth]),
            best: best_second(&s.frames),
            graph: s.frames[s.frames.len().saturating_sub(GRAPH_FRAMES)..].to_vec(),
            shown_each: s.generation.0,
            screen_fps: s.screen_fps,
            upscaler: crate::dlss::upscaler_label(),
            version: crate::host::build_name(),
            busy,
            copied,
            draws,
            machine,
            compiling: (waiting > 0).then(|| (making, waiting.saturating_sub(making))),
            height: s.height,
        }
    }
}

/// The rate of the last second's frames (`frames` oldest first), none without a frame.
fn last_second_rate(frames: &[f32]) -> Option<f64> {
    let (mut n, mut sum) = (0u32, 0.0f64);
    for &ms in frames.iter().rev() {
        if sum >= 1000.0 {
            break;
        }
        (n, sum) = (n + 1, sum + f64::from(ms));
    }
    (n > 0 && sum > 0.0).then(|| f64::from(n) * 1000.0 / sum)
}

/// The average rate of `frames`, from half a second of them.
fn average_rate(frames: &[f32]) -> Option<f64> {
    let sum: f64 = frames.iter().map(|&ms| f64::from(ms)).sum();
    (sum >= 500.0).then(|| frames.len() as f64 * 1000.0 / sum)
}

/// The best rate over any second of `frames` (a run of frames that took a second or a little
/// less, from 0.9 s), none before there is such a run.
fn best_second(frames: &[f32]) -> Option<f64> {
    let mut best: Option<f64> = None;
    let (mut start, mut sum) = (0, 0.0f64);
    for (end, &ms) in frames.iter().enumerate() {
        sum += f64::from(ms);
        while sum > 1000.0 && start < end {
            sum -= f64::from(frames[start]);
            start += 1;
        }
        if (900.0..=1000.0).contains(&sum) {
            let rate = (end + 1 - start) as f64 * 1000.0 / sum;
            best = Some(best.map_or(rate, |b| b.max(rate)));
        }
    }
    best
}

/// A pool's colour, distinct from the others' on a dark ground, and its short name.
fn pool_look(pool: Pool) -> ([u8; 3], &'static str) {
    match pool {
        Pool::Streamed => ([86, 156, 255], "STREAM"),
        Pool::Textures => ([255, 146, 72], "TEX"),
        Pool::Copies => ([96, 206, 124], "COPY"),
        Pool::FedHeap => ([236, 206, 76], "HEAP"),
        Pool::Geometry => ([184, 124, 255], "GEO"),
        Pool::RayTracing => ([255, 98, 124], "RT"),
        Pool::Bind => ([80, 214, 214], "BIND"),
        Pool::FrameGen => ([244, 124, 206], "FG"),
        Pool::Sharpen => ([140, 232, 176], "SHARP"),
        Pool::Upload => ([168, 196, 92], "UP"),
        Pool::ReadBack => ([204, 164, 126], "READ"),
        Pool::Diagnostics => ([164, 164, 196], "DIAG"),
        Pool::AliasPool => ([226, 232, 120], "ALIAS"),
    }
}
/// The free room of the layer's heaps, and the card's memory no pool names.
const HEAPS_FREE: [u8; 3] = [112, 132, 162];
const UNNAMED: [u8; 3] = [84, 92, 110];

/// A load's colour: green, amber from 60 %, red from 85 %.
fn load_colour(load: f32) -> [u8; 3] {
    if load >= 0.85 {
        RED
    } else if load >= 0.6 {
        AMBER
    } else {
        GREEN
    }
}

/// A rate's colour: amber under the 30 fps the game is made for.
fn rate_colour(fps: f64) -> [u8; 3] {
    if fps < 29.5 { AMBER } else { WHITE }
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1u32 << 30)
}

/// A rate as the card writes it: "--" for none.
fn rate(fps: Option<f64>) -> String {
    fps.filter(|f| f.is_finite() && *f > 0.0).map_or_else(|| "--".into(), |f| format!("{f:.0}"))
}

/// Draws in reference units on a canvas `k` pixels a unit.
struct Pen {
    c: Canvas,
    k: f32,
}

impl Pen {
    /// `text` with its letters' middle at `mid`; returns its width.
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, x: f32, mid: f32, size: f32, weight: i32, color: [u8; 3], align: Align, text: &str) -> f32 {
        // (As the small panel places its texts: figures are drawn larger, `canvas::FIGURES`.)
        let drawn = if weight >= 600 && size <= 18.0 { size * FIGURES } else { size };
        let lift = if weight >= 600 { drawn * 0.07 } else { 0.0 };
        let k = self.k;
        self.c.text(x * k, (mid - drawn * 0.62 - lift) * k, size * k, weight, color, 1.0, align, text) / k
    }

    fn measure(&self, size: f32, weight: i32, text: &str) -> f32 {
        self.c.measure(size * self.k, weight, text) / self.k
    }

    #[allow(clippy::too_many_arguments)]
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, color: [u8; 3], alpha: f32) {
        let k = self.k;
        self.c.round_rect(x * k, y * k, w * k, h * k, r * k, color, alpha);
    }

    #[allow(clippy::too_many_arguments)]
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: [u8; 3], alpha: f32) {
        let k = self.k;
        self.c.line(x0 * k, y0 * k, x1 * k, y1 * k, (width * k).max(1.0), color, alpha);
    }

    /// A small label in capitals over a value, or beside it.
    fn label(&mut self, x: f32, mid: f32, align: Align, text: &str) -> f32 {
        self.text(x, mid, 9.0, 400, DIM, align, text)
    }

    /// A chip: `text` on a rounded ground of `ground`, its right end at `right`; returns its width.
    fn chip_left_of(&mut self, right: f32, mid: f32, text: &str, ground: [u8; 3], alpha: f32) -> f32 {
        let w = self.measure(9.0, 700, text) + 10.0;
        self.rect(right - w, mid - 7.5, w, 15.0, 4.0, ground, alpha);
        self.text(right - w / 2.0, mid, 9.0, 700, WHITE, Align::Middle, text);
        w
    }

    /// A chip at `x`: returns its width.
    fn chip(&mut self, x: f32, mid: f32, text: &str, ground: [u8; 3], alpha: f32) -> f32 {
        let w = self.measure(9.0, 700, text) + 10.0;
        self.chip_left_of(x + w, mid, text, ground, alpha)
    }

    /// `text` cut word by word (with an ellipsis) until it is at most `room` wide.
    fn fit(&self, size: f32, weight: i32, text: &str, room: f32) -> String {
        let mut words: Vec<&str> = text.split_whitespace().collect();
        let mut out = words.join(" ");
        while words.len() > 1 && self.measure(size, weight, &out) > room {
            words.pop();
            out = format!("{}\u{2026}", words.join(" "));
        }
        out
    }

    /// The Fervor mark: a slanted F, `h` high, its stem's foot at (`x`, `y` + `h`).
    fn mark(&mut self, x: f32, y: f32, h: f32) {
        let u = h / 14.0;
        let slant = 0.2745;
        let at = |px: f32, py: f32| ((x + (px + (14.0 - py) * slant) * u) * self.k, (y + py * u) * self.k);
        let quad = |x0: f32, y0: f32, x1: f32, y1: f32| [at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)];
        let stem = quad(0.0, 0.0, 3.2, 14.0);
        let top = quad(3.2, 0.0, 10.5, 3.0);
        let middle = quad(3.2, 5.6, 8.4, 8.4);
        self.c.polygon(&stem, BRAND_LIGHT, 1.0);
        self.c.polygon(&top, BRAND, 1.0);
        self.c.polygon(&middle, BRAND, 1.0);
    }
}

/// The card for a screen `height` high.
pub(super) fn paint(f: &Figures) -> Canvas {
    let k = super::small::scale(f.height) * panels::scale();
    // Drawn on a tall picture, then cut to what it took.
    let mut c = Canvas::new((W * k).ceil() as u32, (640.0 * k).ceil() as u32);
    c.k = k;
    let mut p = Pen { c, k };
    let right = W - PAD;
    let inner = W - 2.0 * PAD;
    let bottom = body(&mut p, f, right, inner);
    let h = ((bottom + PAD) * k).ceil() as u32;
    let mut out = Canvas::new(p.c.w, h.min(p.c.h));
    out.k = k;
    let used = (out.w * out.h * 4) as usize;
    // The card's ground under what was drawn: the menu's colour, darker at its bottom.
    let mut ground = Canvas::new(out.w, out.h);
    let colour = panels::background();
    let strength = (0.35 + 0.6 * panels::opacity()).min(0.97);
    ground.round_rect_with(0.0, 0.0, out.w as f32, out.h as f32, 10.0 * k, strength, |fx, fy| {
        let mix = |i: usize| {
            let top = colour[0][i] + (colour[1][i] - colour[0][i]) * fx;
            let bottom = colour[2][i] + (colour[3][i] - colour[2][i]) * fx;
            (top + (bottom - top) * fy).round().clamp(0.0, 255.0) as u8
        };
        [mix(0), mix(1), mix(2)]
    });
    over(&mut ground.px, &p.c.px[..used]);
    out.px = ground.px;
    out
}

/// Premultiplied `top` over `under`, in place.
fn over(under: &mut [u8], top: &[u8]) {
    for (u, t) in under.chunks_exact_mut(4).zip(top.chunks_exact(4)) {
        let keep = 255 - u32::from(t[3]);
        for i in 0..4 {
            u[i] = (u32::from(t[i]) + (u32::from(u[i]) * keep + 127) / 255).min(255) as u8;
        }
    }
}

/// The card's contents; returns where they end.
fn body(p: &mut Pen, f: &Figures, right: f32, inner: f32) -> f32 {
    // The head: the mark, the name and the version; the upscaler, frame generation and the key.
    let mid = 22.0;
    p.mark(PAD, mid - 8.0, 16.0);
    let x = PAD + 20.0;
    let x = x + p.text(x, mid, 15.0, 700, WHITE, Align::Left, "FERVOR");
    p.text(x + 6.0, mid + 1.0, 10.0, 400, DIM, Align::Left, f.version);
    let mut at = right;
    at -= p.chip_left_of(at, mid, "F9", TRACK, 0.14) + 5.0;
    if f.shown_each > 1 {
        let fg = format!("FG {}x \u{00b7} {}", f.shown_each, rate(Some(f.screen_fps)));
        at -= p.chip_left_of(at, mid, &fg, BRAND, 0.55) + 5.0;
    }
    if let Some(name) = f.upscaler {
        p.chip_left_of(at, mid, name, BRAND, 0.85);
    }
    p.line(PAD, 36.0, right, 36.0, 1.0, TRACK, 0.10);
    p.line(PAD, 36.0, PAD + 34.0, 36.0, 1.6, BRAND, 1.0);

    // The rate, large, and the frame time.
    let mid = 62.0;
    let w = p.text(PAD - 1.0, mid, 40.0, 700, RED, Align::Left, &rate(Some(f.fps)));
    p.text(PAD + w + 5.0, mid + 8.0, 12.0, 600, TEXT, Align::Left, "FPS");
    let ms = if f.frame_ms > 0.0 { format!("{:.1}", f.frame_ms) } else { "--".into() };
    let unit = p.measure(11.0, 400, "ms");
    p.text(right, mid - 4.0, 11.0, 400, DIM, Align::Right, "ms");
    p.text(right - unit - 4.0, mid - 4.0, 20.0, 600, WHITE, Align::Right, &ms);
    p.label(right, mid + 14.0, Align::Right, "FRAME TIME");

    // The last minute.
    let (top, low_mid) = (92.0, 108.0);
    let column = inner / 4.0;
    let [one, tenth] = f.lows.map_or([None, None], |l| l.map(|ms| Some(1000.0 / f64::from(ms))));
    for (i, (name, value)) in
        [("AVG", f.average), ("1% LOW", one), ("0.1% LOW", tenth), ("BEST 1s", f.best)].into_iter().enumerate()
    {
        let x = PAD + column * i as f32;
        p.label(x, top, Align::Left, name);
        let colour = value.map_or(DIM, rate_colour);
        p.text(x, low_mid, 15.0, 600, colour, Align::Left, &rate(value));
    }

    // The last frames' times.
    let y = 122.0;
    let gh = 52.0;
    graph(p, &f.graph, PAD, y, inner, gh);
    let mut y = y + gh + 14.0;

    // The card.
    y = gpu(p, f, y, right, inner);
    // The processor.
    y = cpu(p, &f.machine, y + 12.0, right, inner);
    // The memory.
    y = memory(p, &f.machine, y + 12.0, right, inner);
    if let Some((making, queued)) = f.compiling {
        let words = format!(
            "{}: {}",
            larp_core::i18n::text("perf.compiling"),
            larp_core::i18n::format("perf.compiling_detail", &[&making, &queued])
        );
        p.text(PAD, y + 12.0, 10.0, 400, AMBER, Align::Left, &words);
        y += 20.0;
    }
    y
}

/// The graph of the last frames' times in the box at (`x`, `y`), `w` by `h`: a line, the ground
/// under it shaded, frames half again as long as the median marked, and the 30 and 60 fps lines.
fn graph(p: &mut Pen, frames: &[f32], x: f32, y: f32, w: f32, h: f32) {
    p.rect(x, y, w, h, 6.0, [0, 0, 0], 0.35);
    let (left, top, gw, gh) = (x + 6.0, y + 6.0, w - 12.0, h - 12.0);
    let longest = frames.iter().copied().fold(0.0f32, f32::max);
    let scale = (longest * 1.1).max(MS_30 * 1.5);
    let y_of = |ms: f32| top + gh - (ms / scale).clamp(0.0, 1.0) * gh;
    for (ms, name) in [(MS_60, "60"), (MS_30, "30")] {
        let at = y_of(ms);
        let mut dx = 0.0;
        while dx < gw - 16.0 {
            p.line(left + dx, at, left + (dx + 3.0).min(gw - 16.0), at, 0.8, TRACK, 0.22);
            dx += 6.0;
        }
        p.text(left + gw, at, 8.0, 400, DIM, Align::Right, name);
    }
    if frames.len() < 2 {
        return;
    }
    let step = gw / (GRAPH_FRAMES - 1) as f32;
    let x0 = left + gw - step * (frames.len() - 1) as f32;
    let points: Vec<(f32, f32)> = frames.iter().enumerate().map(|(i, &ms)| (x0 + step * i as f32, y_of(ms))).collect();
    // The ground under the line, a pixel column at a time.
    let k = p.k;
    let floor = (top + gh) * k;
    for px in (x0 * k).floor() as i32..((left + gw) * k).ceil() as i32 {
        let ux = (px as f32 + 0.5) / k;
        let i = (((ux - x0) / step).floor().max(0.0) as usize).min(points.len() - 2);
        let t = ((ux - points[i].0) / step).clamp(0.0, 1.0);
        let at = (points[i].1 + (points[i + 1].1 - points[i].1) * t) * k;
        if at < floor {
            p.c.round_rect(px as f32, at, 1.0, floor - at, 0.0, BRAND, 0.22);
        }
    }
    for pair in points.windows(2) {
        p.line(pair[0].0, pair[0].1, pair[1].0, pair[1].1, 1.5, RED, 1.0);
    }
    let mut sorted = frames.to_vec();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2];
    for (&(px, py), &ms) in points.iter().zip(frames) {
        if ms > 1.5 * median && ms - median > 2.0 {
            p.rect(px - 2.2, py - 2.2, 4.4, 4.4, 2.2, AMBER, 1.0);
        }
    }
}

/// A head row: a chip naming the part, its name after it (cut to fit before `room_right`).
fn head(p: &mut Pen, y: f32, part: &str, name: Option<&str>, room_right: f32) -> f32 {
    let mid = y + 8.0;
    let w = p.chip(PAD, mid, part, BRAND, 0.9);
    if let Some(name) = name {
        let x = PAD + w + 7.0;
        let fitted = p.fit(12.0, 600, name, room_right - x - 8.0);
        p.text(x, mid, 12.0, 600, TEXT, Align::Left, &fitted);
    }
    mid
}

/// A bar's track and its filled part (`share`, 0 to 1).
#[allow(clippy::too_many_arguments)]
fn bar(p: &mut Pen, x: f32, y: f32, w: f32, h: f32, share: f32, colour: [u8; 3]) {
    p.rect(x, y, w, h, h / 2.0, TRACK, 0.10);
    if share > 0.0 {
        p.rect(x, y, (w * share.clamp(0.0, 1.0)).max(h), h, h / 2.0, colour, 0.95);
    }
}

/// Label-value pairs along a row from `x`, `gap` between pairs.
fn pairs(p: &mut Pen, mut x: f32, mid: f32, items: &[(&str, String)]) {
    for (name, value) in items {
        x += p.label(x, mid, Align::Left, name) + 4.0;
        x += p.text(x, mid, 11.0, 600, TEXT, Align::Left, value) + 12.0;
    }
}

fn gpu(p: &mut Pen, f: &Figures, y: f32, right: f32, inner: f32) -> f32 {
    let load = f.busy.map(|b| b / 100.0);
    let figure = f.busy.map_or_else(|| "--".into(), |b| format!("{b:.0}%"));
    let fw = p.measure(15.0, 600, &figure);
    let mid = head(p, y, "GPU", f.machine.gpu.as_deref(), right - fw);
    p.text(right, mid, 15.0, 600, load.map_or(DIM, |_| WHITE), Align::Right, &figure);
    bar(p, PAD, y + 22.0, inner, 4.0, load.unwrap_or(0.0), BRAND);
    // A frame's time on the card (its busy share of the frame), the draws and the copies.
    let mut items = Vec::new();
    if let Some(b) = f.busy.filter(|_| f.frame_ms > 0.0) {
        items.push(("TIME", format!("{:.1} ms", f64::from(b) / 100.0 * f.frame_ms)));
    }
    if let Some(d) = f.draws {
        let d = if d >= 1000.0 { format!("{:.1}k", d / 1000.0) } else { format!("{d:.0}") };
        items.push(("DRAWS", d));
    }
    if let Some(mb) = f.copied {
        items.push(("COPY", format!("{mb:.0} MB")));
    }
    pairs(p, PAD, y + 38.0, &items);
    let Some((budget, used)) = f.machine.vram else {
        return y + 46.0;
    };
    // The card's memory: in use of the system's budget, then by pool.
    let mid = y + 56.0;
    p.label(PAD, mid, Align::Left, "VRAM");
    let over = used > budget;
    p.text(right, mid, 11.0, 600, if over { AMBER } else { TEXT }, Align::Right, &format!("{:.1} / {:.1} GB", gb(used), gb(budget)));
    let (bx, by, bh) = (PAD, y + 65.0, 7.0);
    let named: u64 = f.machine.pools.iter().map(|pool| pool.1).sum::<u64>() + f.machine.heaps_free;
    let scale = budget.max(used).max(named).max(1) as f32;
    p.rect(bx, by, inner, bh, bh / 2.0, TRACK, 0.10);
    let mut x = bx;
    let mut parts: Vec<([u8; 3], u64)> = f.machine.pools.iter().map(|&(pool, b)| (pool_look(pool).0, b)).collect();
    parts.push((HEAPS_FREE, f.machine.heaps_free));
    parts.push((UNNAMED, used.saturating_sub(named)));
    for (colour, bytes) in parts {
        let w = inner * bytes as f32 / scale;
        if w >= 0.3 {
            p.rect(x, by, w, bh, 0.0, colour, 0.95);
            x += w;
        }
    }
    // The budget's mark.
    let at = bx + inner * budget as f32 / scale;
    p.line(at, by - 2.0, at, by + bh + 2.0, 1.2, WHITE, 0.9);
    // The largest pools, by name.
    let mut x = PAD;
    let mid = y + 84.0;
    for &(pool, bytes) in f.machine.pools.iter().take(4) {
        let (colour, name) = pool_look(pool);
        p.rect(x, mid - 3.0, 6.0, 6.0, 3.0, colour, 1.0);
        x += 9.0;
        x += p.label(x, mid, Align::Left, name) + 3.0;
        x += p.text(x, mid, 9.0, 600, TEXT, Align::Left, &format!("{:.1}", gb(bytes))) + 10.0;
        if x > W - PAD - 40.0 {
            break;
        }
    }
    y + 92.0
}

fn cpu(p: &mut Pen, m: &Machine, y: f32, right: f32, inner: f32) -> f32 {
    let figure = m.game_cpu.map_or_else(|| "--".into(), |c| format!("{c:.0}%"));
    let fw = p.measure(15.0, 600, &figure);
    let gw = p.measure(9.0, 400, "GAME");
    let mid = head(p, y, "CPU", m.cpu.as_deref(), right - fw - gw - 6.0);
    p.text(right, mid, 15.0, 600, if m.game_cpu.is_some() { WHITE } else { DIM }, Align::Right, &figure);
    p.label(right - fw - 5.0, mid + 1.0, Align::Right, "GAME");
    // A bar for each logical processor, filled from the bottom by its load.
    let n = m.cores.len();
    let (top, h) = (y + 22.0, 24.0);
    if n > 0 {
        let gap = if n > 48 { 1.0 } else { 2.0 };
        let w = (inner - gap * (n - 1) as f32) / n as f32;
        for (i, &load) in m.cores.iter().enumerate() {
            let x = PAD + i as f32 * (w + gap);
            p.rect(x, top, w, h, 1.5, TRACK, 0.08);
            let fill = (h * load.clamp(0.0, 1.0)).max(1.0);
            p.rect(x, top + h - fill, w, fill, 1.5, load_colour(load), 0.95);
        }
        let average = m.cores.iter().sum::<f32>() / n as f32;
        let busiest = m.cores.iter().copied().fold(0.0f32, f32::max);
        pairs(
            p,
            PAD,
            top + h + 10.0,
            &[
                ("THREADS", n.to_string()),
                ("AVG", format!("{:.0}%", average * 100.0)),
                ("BUSIEST", format!("{:.0}%", busiest * 100.0)),
            ],
        );
        top + h + 18.0
    } else {
        top
    }
}

fn memory(p: &mut Pen, m: &Machine, y: f32, right: f32, inner: f32) -> f32 {
    let mid = head(p, y, "RAM", None, right);
    let x = PAD + p.measure(9.0, 700, "RAM") + 17.0;
    pairs(p, x, mid, &[("GAME", format!("{:.1} GB", gb(m.game_ram)))]);
    let Some((used, total)) = m.ram else {
        return y + 16.0;
    };
    let text = format!("{:.1} / {:.1} GB", gb(used), gb(total));
    let w = p.text(right, mid, 11.0, 600, TEXT, Align::Right, &text);
    p.label(right - w - 4.0, mid, Align::Right, "SYSTEM");
    // The system's memory in use, the game's part of it in red.
    let by = y + 22.0;
    let total = total.max(1) as f32;
    bar(p, PAD, by, inner, 5.0, used as f32 / total, [120, 126, 140]);
    if m.game_ram > 0 {
        p.rect(PAD, by, (inner * (m.game_ram as f32 / total).min(1.0)).max(5.0), 5.0, 2.5, BRAND, 1.0);
    }
    by + 5.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_is_of_the_last_second_s_frames() {
        assert_eq!(last_second_rate(&[]), None);
        // 50 ms frames then 25 ms ones: the last second is forty 25 ms frames.
        let frames: Vec<f32> = [50.0; 40].into_iter().chain([25.0; 40]).collect();
        assert_eq!(last_second_rate(&frames), Some(40.0));
    }

    #[test]
    fn the_average_needs_half_a_second() {
        assert_eq!(average_rate(&[10.0; 49]), None);
        assert_eq!(average_rate(&[10.0; 50]), Some(100.0));
        assert_eq!(average_rate(&[20.0, 30.0, 25.0, 25.0].repeat(10)), Some(40.0));
    }

    #[test]
    fn the_best_second_is_the_fastest_run_of_a_second() {
        assert_eq!(best_second(&[10.0; 80]), None);
        assert_eq!(best_second(&[10.0; 100]), Some(100.0));
        // Two seconds at 20 ms, one at 10 ms, two at 40 ms.
        let frames: Vec<f32> = [20.0; 100].into_iter().chain([10.0; 100]).chain([40.0; 50]).collect();
        assert_eq!(best_second(&frames), Some(100.0));
        // One long frame does not make a second alone.
        assert_eq!(best_second(&[1500.0]), None);
    }

    #[test]
    fn loads_and_rates_have_their_colours() {
        assert_eq!(load_colour(0.2), GREEN);
        assert_eq!(load_colour(0.6), AMBER);
        assert_eq!(load_colour(0.9), RED);
        assert_eq!(rate_colour(29.0), AMBER);
        assert_eq!(rate_colour(30.0), WHITE);
        assert_eq!(rate(None), "--");
        assert_eq!(rate(Some(f64::NAN)), "--");
        assert_eq!(rate(Some(41.6)), "42");
    }

    #[test]
    fn over_puts_a_premultiplied_picture_over_another() {
        let mut under = vec![100, 100, 100, 255, 0, 0, 0, 0];
        over(&mut under, &[0, 0, 0, 0, 128, 0, 0, 128]);
        assert_eq!(under, vec![100, 100, 100, 255, 128, 0, 0, 128]);
        let mut under = vec![200, 200, 200, 255];
        over(&mut under, &[128, 0, 0, 128]);
        assert_eq!(under, vec![128 + 100, 100, 100, 255]);
    }
}
