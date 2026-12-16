//! The launcher's look: carbon greys with the red of Fervor's in-game menu
//! (F10) and frame counter, Segoe UI where Windows has it, and the Fervor
//! logo for the window icon and the side bar.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, IconData, Margin,
    Pos2, Rect, RichText, Shape, Stroke, TextStyle, Vec2, pos2, vec2,
};
use std::sync::Arc;
use std::time::Duration;

pub const RED: Color32 = Color32::from_rgb(0xe8, 0x26, 0x33);
pub const RED_LIGHT: Color32 = Color32::from_rgb(0xff, 0x5a, 0x64);
pub const RED_DEEP: Color32 = Color32::from_rgb(0x8c, 0x14, 0x1d);
pub const BG: Color32 = Color32::from_rgb(0x0f, 0x10, 0x13);
pub const SIDE: Color32 = Color32::from_rgb(0x14, 0x0d, 0x10);
pub const CARD: Color32 = Color32::from_rgb(0x18, 0x19, 0x1d);
pub const RAISED: Color32 = Color32::from_rgb(0x24, 0x26, 0x2c);
pub const HOVER: Color32 = Color32::from_rgb(0x30, 0x32, 0x39);
pub const LINE: Color32 = Color32::from_rgb(0x2c, 0x2e, 0x35);
pub const TEXT: Color32 = Color32::from_rgb(0xec, 0xec, 0xef);
pub const WEAK: Color32 = Color32::from_rgb(0x9a, 0x9d, 0xa6);
pub const GOOD: Color32 = Color32::from_rgb(0x5c, 0xc9, 0x7c);
pub const WARN: Color32 = Color32::from_rgb(0xe8, 0xa4, 0x40);
pub const BAD: Color32 = Color32::from_rgb(0xec, 0x5f, 0x56);

/// The family of the bold face (Segoe UI Semibold, else the default font).
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// The Fervor logo, 1024 px square.
const LOGO_PNG: &[u8] = include_bytes!("../../../packaging/discord/fervor.png");

/// The logo at a quarter of its size (256 px), for the window icon and the
/// side bar.
pub fn logo() -> Option<IconData> {
    let full = eframe::icon_data::from_png_bytes(LOGO_PNG).ok()?;
    Some(shrink(&full, 4))
}

/// `icon` made `factor` times smaller, each pixel the mean of a square of
/// `factor` x `factor`.
fn shrink(icon: &IconData, factor: u32) -> IconData {
    let (w, h) = (icon.width / factor, icon.height / factor);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for dy in 0..factor {
                for dx in 0..factor {
                    let i = (((y * factor + dy) * icon.width + x * factor + dx) * 4) as usize;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u32::from(icon.rgba.get(i + c).copied().unwrap_or(0));
                    }
                }
            }
            let n = factor * factor;
            rgba.extend(sum.iter().map(|s| (s / n) as u8));
        }
    }
    IconData {
        rgba,
        width: w,
        height: h,
    }
}

/// Segoe UI and Segoe UI Semibold from Windows' fonts folder, when there.
fn system_fonts(fonts: &mut FontDefinitions) {
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    if let Ok(regular) = std::fs::read(dir.join("segoeui.ttf")) {
        fonts
            .font_data
            .insert("segoe".into(), Arc::new(FontData::from_owned(regular)));
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            list.insert(0, "segoe".into());
        }
    }
    let semibold =
        std::fs::read(dir.join("seguisb.ttf")).or_else(|_| std::fs::read(dir.join("segoeuib.ttf")));
    if let Ok(bytes) = semibold {
        fonts
            .font_data
            .insert("segoe-bold".into(), Arc::new(FontData::from_owned(bytes)));
    }
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    system_fonts(&mut fonts);
    let mut bold_list = Vec::new();
    if fonts.font_data.contains_key("segoe-bold") {
        bold_list.push("segoe-bold".to_owned());
    }
    bold_list.extend(
        fonts
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default(),
    );
    fonts.families.insert(bold(), bold_list);
    ctx.set_fonts(fonts);

    let radius = CornerRadius::same(3);
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.window_stroke = Stroke::new(1.0, LINE);
    v.window_corner_radius = CornerRadius::same(4);
    v.menu_corner_radius = radius;
    v.extreme_bg_color = Color32::from_rgb(0x0a, 0x0b, 0x0d);
    v.faint_bg_color = Color32::from_rgb(0x1c, 0x1d, 0x22);
    v.hyperlink_color = RED_LIGHT;
    v.warn_fg_color = WARN;
    v.error_fg_color = BAD;
    v.selection.bg_fill = RED_DEEP;
    v.selection.stroke = Stroke::new(1.0, TEXT);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = CARD;
    w.noninteractive.weak_bg_fill = CARD;
    w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = radius;
    for (state, fill, stroke) in [
        (&mut w.inactive, RAISED, LINE),
        (&mut w.hovered, HOVER, RED),
        (&mut w.active, RED_DEEP, RED),
        (&mut w.open, RAISED, RED),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, stroke);
        state.fg_stroke = Stroke::new(1.0, TEXT);
        state.corner_radius = radius;
        state.expansion = 0.0;
    }
    w.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x36, 0x38, 0x40));
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = Vec2::new(10.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 5.0);
        style.spacing.interact_size.y = 26.0;
        style.spacing.combo_width = 160.0;
        style.spacing.slider_width = 180.0;
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(14.5)),
            (TextStyle::Button, FontId::proportional(14.5)),
            (TextStyle::Heading, FontId::new(22.0, bold())),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
    });
}

/// A page's title and what it is for.
pub fn title(ui: &mut egui::Ui, text: &str, about: &str) {
    ui.add_space(4.0);
    ui.label(
        RichText::new(text)
            .font(FontId::new(26.0, bold()))
            .color(TEXT),
    );
    if !about.is_empty() {
        ui.label(RichText::new(about).color(WEAK));
    }
    ui.add_space(10.0);
}

/// A block of the page: a framed card the width of the page.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let inner = egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner;
    ui.add_space(10.0);
    inner
}

/// A card's heading, in red capitals as in the in-game menu.
pub fn section(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text.to_uppercase())
            .font(FontId::new(13.0, bold()))
            .color(RED_LIGHT),
    );
    ui.add_space(2.0);
}

/// A red button, for the one main action of a page.
pub fn primary(text: &str, size: f32) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(text)
            .font(FontId::new(size, bold()))
            .color(Color32::WHITE),
    )
    .fill(RED)
    .stroke(Stroke::new(1.0, RED))
    .corner_radius(CornerRadius::same(3))
}

/// A label of a setting, in the left column of a settings grid.
pub fn key(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).color(WEAK));
}

/// A small coloured dot and a word, for states.
pub fn chip(ui: &mut egui::Ui, color: Color32, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(9.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.5, color);
        ui.label(RichText::new(text).color(color));
    });
}

/// An on/off switch, red when on. Clicking it flips `on`.
pub fn switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let size = Vec2::new(40.0, 22.0);
    let (rect, mut response) = ui.allocate_exact_size(size, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *on, ""));
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_responsive(response.id, *on);
        let enabled = ui.is_enabled();
        let fill = match (*on, enabled) {
            (true, true) => RED,
            (true, false) => RED_DEEP,
            (false, _) => RAISED,
        };
        let stroke = if response.hovered() && enabled {
            RED_LIGHT
        } else {
            Color32::from_rgb(0x36, 0x38, 0x40)
        };
        let radius = CornerRadius::same(11);
        let painter = ui.painter();
        painter.rect_filled(rect, radius, fill);
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, stroke),
            egui::StrokeKind::Inside,
        );
        let x = egui::lerp((rect.left() + 11.0)..=(rect.right() - 11.0), t);
        let knob = if enabled { Color32::WHITE } else { WEAK };
        painter.circle_filled(egui::pos2(x, rect.center().y), 7.5, knob);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The width of a row's control column.
const CONTROL: f32 = 360.0;

/// A heading over a group of rows: red capitals with room above.
pub fn group(ui: &mut egui::Ui, text: &str) {
    ui.add_space(14.0);
    section(ui, text);
    ui.add_space(4.0);
}

/// A setting's row: its name, what it does in a grey line under it, and
/// its control on the right; a thin line under the row, and a faint
/// highlight that fades in under the pointer. The control column lays out
/// from the right edge, so `control` adds its widgets right to left.
pub fn row<R>(
    ui: &mut egui::Ui,
    title: &str,
    about: &str,
    control: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    const PAD: f32 = 10.0;
    let width = ui.available_width();
    let control_w = CONTROL.min(width * 0.45);
    let text_w = (width - control_w - 16.0 - 2.0 * PAD).max(160.0);
    let left = ui.cursor().left();
    let top = ui.cursor().top();
    let highlight = ui.painter().add(Shape::Noop);
    let inner = ui
        .horizontal(|ui| {
            ui.add_space(PAD);
            ui.vertical(|ui| {
                ui.set_width(text_w);
                ui.add_space(6.0);
                ui.label(
                    RichText::new(title)
                        .font(FontId::new(14.5, bold()))
                        .color(TEXT),
                );
                if !about.is_empty() {
                    ui.add(egui::Label::new(RichText::new(about).small().color(WEAK)).wrap());
                }
                ui.add_space(6.0);
            });
            ui.add_space(16.0);
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), 30.0),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    ui.add_space(PAD);
                    control(ui)
                },
            )
            .inner
        })
        .inner;
    let y = ui.cursor().top() + 2.0;
    let rect = Rect::from_min_max(pos2(left, top), pos2(left + width, y));
    let hovered = ui.is_enabled() && ui.rect_contains_pointer(rect);
    let t = ui
        .ctx()
        .animate_bool_with_time(ui.scope_id().with(("row", title)), hovered, 0.16);
    if t > 0.0 {
        let fill = Color32::from_rgba_unmultiplied(255, 255, 255, (7.0 * t) as u8);
        let mut shapes = vec![Shape::rect_filled(rect, CornerRadius::same(4), fill)];
        let bar = Rect::from_min_size(
            pos2(rect.left(), rect.top() + 8.0),
            vec2(2.5, (rect.height() - 16.0).max(0.0)),
        );
        shapes.push(Shape::rect_filled(
            bar,
            CornerRadius::same(1),
            RED.gamma_multiply(t),
        ));
        ui.painter().set(highlight, Shape::Vec(shapes));
    }
    ui.add_space(2.0);
    ui.painter()
        .hline(left..=left + width, y, Stroke::new(1.0, LINE));
    ui.add_space(4.0);
    inner
}

/// `t` from 0 to 1 eased out: fast at first, settling at the end.
pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Where a moving rectangle is: it eases from where it was to `target`
/// over `secs` whenever `target` changes.
fn slide(ctx: &egui::Context, id: egui::Id, target: Rect, secs: f32) -> Rect {
    #[derive(Clone, Copy)]
    struct Slide {
        from: Rect,
        to: Rect,
        start: f64,
    }
    let now = ctx.input(|i| i.time);
    let at = |s: &Slide| {
        let t = ease_out(((now - s.start) as f32) / secs);
        Rect::from_min_max(s.from.min.lerp(s.to.min, t), s.from.max.lerp(s.to.max, t))
    };
    let mut state = ctx.data(|d| d.get_temp::<Slide>(id)).unwrap_or(Slide {
        from: target,
        to: target,
        start: now,
    });
    if state.to != target {
        state = Slide {
            from: at(&state),
            to: target,
            start: now,
        };
    }
    ctx.data_mut(|d| d.insert_temp(id, state));
    if now - state.start < f64::from(secs) {
        ctx.request_repaint();
    }
    at(&state)
}

/// A row of tabs with a red pill that slides to the picked one. Returns
/// the tab clicked.
pub fn tabs(ui: &mut egui::Ui, id: &str, labels: &[String], picked: usize) -> Option<usize> {
    let pill = ui.painter().add(Shape::Noop);
    let mut clicked = None;
    let mut target = None;
    for (i, label) in labels.iter().enumerate() {
        let response = tab(ui, label, i == picked);
        if i == picked {
            target = Some(response.rect);
        }
        if response.clicked() {
            clicked = Some(i);
        }
    }
    if let Some(target) = target {
        let rect = slide(ui.ctx(), ui.scope_id().with(("tabs", id)), target, 0.22);
        let glow = egui::Shadow {
            offset: [0, 2],
            blur: 12,
            spread: 0,
            color: RED.gamma_multiply(0.35),
        };
        ui.painter().set(
            pill,
            Shape::Vec(vec![
                glow.as_shape(rect, CornerRadius::same(4)).into(),
                Shape::rect_filled(rect, CornerRadius::same(4), RED),
            ]),
        );
    }
    clicked
}

/// A tab: its text, with a grey fill that fades in under the pointer.
/// The picked tab's red pill is painted by [`tabs`].
pub fn tab(ui: &mut egui::Ui, text: &str, selected: bool) -> egui::Response {
    let font = if selected {
        FontId::new(14.5, bold())
    } else {
        FontId::proportional(14.5)
    };
    let width = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), TEXT)
        .size()
        .x;
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width + 26.0, 32.0), egui::Sense::click());
    let hover = ui.ctx().animate_bool_with_time(
        response.id.with("hover"),
        response.hovered() && !selected,
        0.14,
    );
    let painter = ui.painter();
    if hover > 0.0 {
        painter.rect_filled(rect, CornerRadius::same(4), RAISED.gamma_multiply(hover));
    }
    let color = if selected {
        Color32::WHITE
    } else {
        WEAK.lerp_to_gamma(TEXT, hover)
    };
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        font,
        color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A soft red glow that a light sweeps across now and then: for the main
/// button. `add` adds the button; the glow goes under it and the sweep
/// over it. Repaints only while a sweep runs.
pub fn glowing(
    ui: &mut egui::Ui,
    add: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    const EVERY: f64 = 5.0;
    const SWEEP: f64 = 1.1;
    let under = ui.painter().add(Shape::Noop);
    let response = add(ui);
    if !response.enabled() || !ui.is_rect_visible(response.rect) {
        return response;
    }
    let rect = response.rect;
    let ctx = ui.ctx().clone();
    let hover = ctx.animate_bool_with_time(response.id.with("glow"), response.hovered(), 0.18);
    let time = ui.input(|i| i.time);
    let phase = time % EVERY;
    let sweeping = phase < SWEEP;
    let p = (phase / SWEEP) as f32;
    // The glow swells a little while the light passes.
    let swell = if sweeping {
        (p * std::f32::consts::PI).sin()
    } else {
        0.0
    };
    let glow = egui::Shadow {
        offset: [0, 3],
        blur: (14.0 + 8.0 * hover + 6.0 * swell) as u8,
        spread: (2.0 * hover) as u8,
        color: RED.gamma_multiply(0.30 + 0.25 * hover + 0.15 * swell),
    };
    ui.painter()
        .set(under, glow.as_shape(rect, CornerRadius::same(4)));
    if sweeping {
        sweep(&ui.painter().with_clip_rect(rect), rect, p, 0.35);
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(Duration::from_secs_f64(EVERY - phase));
    }
    response
}

/// A slanted band of light across `rect`, `p` of the way (0 to 1).
fn sweep(painter: &egui::Painter, rect: Rect, p: f32, strength: f32) {
    let band = (rect.height() * 1.4).max(28.0);
    let slant = rect.height() * 0.5;
    let x = egui::lerp(
        (rect.left() - band - slant)..=(rect.right() + slant),
        ease_out(p),
    );
    let clear = Color32::TRANSPARENT;
    let light = Color32::from_white_alpha((255.0 * strength) as u8);
    let mut mesh = egui::Mesh::default();
    // Three columns: clear, light, clear; the top leans right.
    for (i, (dx, color)) in [(0.0, clear), (band / 2.0, light), (band, clear)]
        .into_iter()
        .enumerate()
    {
        mesh.colored_vertex(pos2(x + dx + slant, rect.top()), color);
        mesh.colored_vertex(pos2(x + dx, rect.bottom()), color);
        if i > 0 {
            let k = (i as u32) * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// A progress bar in Fervor's red: a gradient fill that glides to its
/// value, a light that runs along it and a beating head. Repaints while
/// shown.
pub fn progress(ui: &mut egui::Ui, fraction: f32, height: f32) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    let fraction =
        ui.ctx()
            .animate_value_with_time(response.id.with("fill"), fraction.clamp(0.0, 1.0), 0.45);
    progress_in(ui.painter(), rect, fraction, ui.input(|i| i.time));
    ui.ctx().request_repaint_after(Duration::from_millis(33));
    response
}

/// Paints [`progress`] into `rect`.
pub fn progress_in(painter: &egui::Painter, rect: Rect, fraction: f32, time: f64) {
    let radius = CornerRadius::same((rect.height() / 2.0).min(6.0) as u8);
    painter.rect_filled(rect, radius, Color32::from_rgb(0x0a, 0x0b, 0x0d));
    if fraction <= 0.0 {
        return;
    }
    let filled = Rect::from_min_max(
        rect.min,
        pos2(rect.left() + rect.width() * fraction, rect.bottom()),
    );
    // Left to right, deep red to Fervor red to a light head.
    let mut mesh = egui::Mesh::default();
    for (i, (x, color)) in [
        (filled.left(), RED_DEEP),
        (egui::lerp(filled.left()..=filled.right(), 0.7), RED),
        (filled.right(), RED_LIGHT),
    ]
    .into_iter()
    .enumerate()
    {
        mesh.colored_vertex(pos2(x, filled.top()), color);
        mesh.colored_vertex(pos2(x, filled.bottom()), color);
        if i > 0 {
            let k = (i as u32) * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    let clip = painter.with_clip_rect(filled.intersect(painter.clip_rect()));
    clip.add(Shape::mesh(mesh));
    // A light runs along the filled part every 1.6 s.
    let p = ((time % 1.6) / 1.6) as f32;
    sweep(&clip, filled, p, 0.28);
    // The head beats every 0.9 s.
    if fraction < 1.0 {
        let beat = (((time % 0.9) / 0.9) as f32 * std::f32::consts::TAU).sin() * 0.5 + 0.5;
        let head = Pos2::new(filled.right(), filled.center().y);
        painter.circle_filled(
            head,
            rect.height() * (0.55 + 0.25 * beat),
            RED_LIGHT.gamma_multiply(0.25 + 0.35 * beat),
        );
    }
}

/// A coloured dot and a word, the dot sending out a fading ring when
/// `pulse` (repaints while it does).
pub fn chip_pulsing(ui: &mut egui::Ui, color: Color32, text: &str, pulse: bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let size = if pulse {
            vec2(17.0, 9.0)
        } else {
            Vec2::splat(9.0)
        };
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let painter = ui.painter();
        if pulse {
            let p = ((ui.input(|i| i.time) % 1.4) / 1.4) as f32;
            painter.circle_stroke(
                rect.center(),
                4.5 + 3.5 * ease_out(p),
                Stroke::new(1.5, color.gamma_multiply(1.0 - p)),
            );
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        painter.circle_filled(rect.center(), 4.5, color);
        ui.label(RichText::new(text).color(color));
    });
}

/// A thin line that fades from red on the left to nothing on the right.
pub fn accent_line(painter: &egui::Painter, left: f32, right: f32, y: f32) {
    let mut mesh = egui::Mesh::default();
    for (x, color) in [
        (left, RED.gamma_multiply(0.9)),
        (
            egui::lerp(left..=right, 0.45),
            RED_DEEP.gamma_multiply(0.35),
        ),
        (right, Color32::TRANSPARENT),
    ] {
        mesh.colored_vertex(pos2(x, y - 0.5), color);
        mesh.colored_vertex(pos2(x, y + 0.5), color);
    }
    for k in [0u32, 2] {
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 2, k + 3);
    }
    painter.add(Shape::mesh(mesh));
}

/// A button outlined in red on the page's colour, for stopping things.
pub fn outlined(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(RED_LIGHT))
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::new(1.0, RED))
        .corner_radius(CornerRadius::same(4))
}

/// A row of buttons of which one is picked, for a few values.
pub fn segmented<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    value: &mut T,
    choices: &[(T, &str)],
) -> egui::Response {
    let before = value.clone();
    let mut response = ui
        .scope(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.spacing_mut().button_padding = Vec2::new(10.0, 4.0);
            // Added right to left in a row's control column: the last
            // choice first, so they read left to right.
            for (choice, label) in choices.iter().rev() {
                let picked = *value == *choice;
                let text = RichText::new(*label).color(if picked { Color32::WHITE } else { WEAK });
                let button = egui::Button::new(text)
                    .fill(if picked { RED_DEEP } else { RAISED })
                    .stroke(Stroke::new(1.0, if picked { RED } else { LINE }))
                    .corner_radius(CornerRadius::same(3));
                if ui.add(button).clicked() {
                    *value = choice.clone();
                }
            }
        })
        .response;
    if *value != before {
        response.mark_changed();
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinking_averages_each_square() {
        // 4 x 2 pixels, made 2 times smaller: two pixels, each the mean of
        // its 2 x 2 square.
        let px = |v: u8| [v, v, v, 255];
        let rows = [
            px(0),
            px(10),
            px(100),
            px(200),
            px(20),
            px(30),
            px(100),
            px(0),
        ];
        let icon = IconData {
            rgba: rows.concat(),
            width: 4,
            height: 2,
        };
        let small = shrink(&icon, 2);
        assert_eq!((small.width, small.height), (2, 1));
        assert_eq!(small.rgba, vec![15, 15, 15, 255, 100, 100, 100, 255]);
    }

    #[test]
    fn the_logo_decodes_to_a_256_pixel_icon() {
        let icon = logo().expect("the embedded logo is a PNG");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }
}
