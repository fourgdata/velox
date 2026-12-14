//! Velox launcher: set up the PC and the game folder, choose settings, add
//! mods, and start the game. It lives in the Velox folder, beside `bin\`.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod builds;
mod config;
mod controls;
mod launch;
mod logs;
mod look;
mod mods;
mod setup;

use config::{Console, Cores, DENSITIES, Overlay, RESOLUTIONS, Settings};
use eframe::egui::{self, RichText};
use look::{GOOD, RED, TEXT, WARN, WEAK};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The Velox folder: the launcher's own, or its parent when the launcher
/// was put in `bin\`.
fn find_root() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    if exe_dir
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("bin"))
        && let Some(parent) = exe_dir.parent()
    {
        return parent.to_path_buf();
    }
    exe_dir
}

#[cfg(windows)]
fn pick_folder(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_folder()
}

#[cfg(not(windows))]
fn pick_folder(_title: &str) -> Option<PathBuf> {
    None
}

#[cfg(windows)]
fn pick_mod_files() -> Option<Vec<PathBuf>> {
    rfd::FileDialog::new()
        .set_title("A mod's files, or its .zip")
        .add_filter(
            "Mods (.asi, .dll, .zip, .ini)",
            &["asi", "dll", "zip", "ini"],
        )
        .add_filter("All files", &["*"])
        .pick_files()
}

#[cfg(not(windows))]
fn pick_mod_files() -> Option<Vec<PathBuf>> {
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Play,
    Settings,
    Mods,
    Setup,
    Builds,
    About,
}

const TABS: [(Tab, &str); 6] = [
    (Tab::Play, "Play"),
    (Tab::Settings, "Settings"),
    (Tab::Mods, "Mods"),
    (Tab::Setup, "Setup"),
    (Tab::Builds, "Builds"),
    (Tab::About, "About"),
];

/// Work done off the window's thread (downloads, administrator prompts).
#[derive(Default)]
struct Job {
    running: bool,
    status: String,
    release: Option<builds::Release>,
    refresh: bool,
}

struct App {
    root: PathBuf,
    tab: Tab,
    settings: Settings,
    saved: Settings,
    game_dir: Option<String>,
    note: String,
    game: Option<launch::Running>,
    started: Option<Instant>,
    session: Option<logs::Session>,
    builds: Vec<builds::Build>,
    installed: Option<String>,
    gpu_pref: bool,
    custom_budget: u32,
    mods: Vec<mods::Mod>,
    mod_files: usize,
    logo: Option<egui::TextureHandle>,
    job: Arc<Mutex<Job>>,
}

impl App {
    fn new(root: PathBuf, ctx: &egui::Context) -> App {
        look::apply(ctx);
        let logo = look::logo().map(|icon| {
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            ctx.load_texture("velox-logo", image, egui::TextureOptions::LINEAR)
        });
        let settings = config::load(&root);
        let mut app = App {
            tab: Tab::Play,
            saved: settings.clone(),
            custom_budget: settings.stream_budget_mb.unwrap_or(4000),
            settings,
            game_dir: config::game_dir(&root),
            note: String::new(),
            game: None,
            started: None,
            session: logs::last_session(&root),
            builds: Vec::new(),
            installed: None,
            gpu_pref: false,
            mods: Vec::new(),
            mod_files: 0,
            logo,
            job: Arc::new(Mutex::new(Job::default())),
            root,
        };
        if !app.root.join("velox.ini").is_file() {
            // Keep what an older folder's options.ini and user.env said.
            app.save();
            if app.root.join("options.ini").is_file() {
                app.note =
                    "Your settings were brought over from options.ini and user.env.".to_owned();
            }
        }
        app.refresh();
        app
    }

    fn refresh(&mut self) {
        self.builds = builds::local(&self.root);
        self.installed = builds::installed(&self.root, &self.builds);
        self.gpu_pref = launch::engine(&self.root).is_some_and(|e| setup::gpu_preference_set(&e));
        self.game_dir = config::game_dir(&self.root);
        self.refresh_mods();
    }

    fn refresh_mods(&mut self) {
        self.mods = mods::list(&self.root);
        self.mod_files = mods::other_files(&self.root);
    }

    fn save(&mut self) {
        match config::save(&self.root, &self.settings) {
            Ok(()) => {
                self.saved = self.settings.clone();
                self.note = "Settings saved.".to_owned();
            }
            Err(e) => self.note = format!("Could not save velox.ini: {e}"),
        }
    }

    fn busy(&self) -> bool {
        self.job.lock().is_ok_and(|j| j.running)
    }

    fn ready(&self) -> bool {
        self.game_dir.is_some() && launch::engine(&self.root).is_some()
    }

    /// Runs `work` on its own thread; its result becomes the status line.
    fn spawn(
        &mut self,
        ctx: &egui::Context,
        start: &str,
        work: impl FnOnce(&dyn Fn(String)) -> Result<String, String> + Send + 'static,
    ) {
        self.note.clear();
        let job = Arc::clone(&self.job);
        if let Ok(mut j) = job.lock() {
            if j.running {
                return;
            }
            j.running = true;
            j.status = start.to_owned();
        }
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let report = {
                let job = Arc::clone(&job);
                let ctx = ctx.clone();
                move |text: String| {
                    if let Ok(mut j) = job.lock() {
                        j.status = text;
                    }
                    ctx.request_repaint();
                }
            };
            let result = work(&report);
            if let Ok(mut j) = job.lock() {
                j.running = false;
                j.refresh = true;
                j.status = match result {
                    Ok(t) => t,
                    Err(e) => format!("Failed: {e}"),
                };
            }
            ctx.request_repaint();
        });
    }

    fn play(&mut self) {
        if self.settings != self.saved {
            self.save();
        }
        match launch::start(&self.root, &self.settings) {
            Ok(run) => {
                self.game = Some(run);
                self.started = Some(Instant::now());
                self.note = "The game is starting. The first start after an update compiles shaders (30 to 60 minutes).".to_owned();
            }
            Err(e) => self.note = e,
        }
    }

    fn add_mods(&mut self, files: &[PathBuf]) {
        self.tab = Tab::Mods;
        self.note = match mods::add(&self.root, files) {
            Ok(added) => added.summary(),
            Err(e) => format!("Could not add the mod: {e}"),
        };
        self.refresh_mods();
    }

    fn mods_on(&self) -> usize {
        self.mods
            .iter()
            .filter(|m| matches!(m.status, mods::Status::Loads | mods::Status::ByHost(_)))
            .count()
    }

    /// Two lines of what the next start uses.
    fn summary(&self) -> String {
        let s = &self.settings;
        let console = match s.console {
            Console::SeriesS => "Series S",
            Console::SeriesX => "Series X",
        };
        let output = s
            .resolution
            .as_deref()
            .and_then(|r| RESOLUTIONS.iter().find(|(v, _)| *v == r).map(|(_, l)| *l))
            .unwrap_or("game's resolution");
        let stream = s
            .stream_budget_mb
            .map_or_else(|| "auto".to_owned(), |mb| format!("{mb} MB"));
        let mods = if s.mods {
            match self.mods_on() {
                0 => "no mods".to_owned(),
                1 => "1 mod".to_owned(),
                n => format!("{n} mods"),
            }
        } else {
            "mods off".to_owned()
        };
        format!(
            "{console}  ·  {output}  ·  {} fps cap\nStreaming {stream}  ·  {mods}",
            s.frame_rate
        )
    }

    fn side_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            if let Some(logo) = &self.logo {
                ui.image((logo.id(), egui::vec2(40.0, 40.0)));
            }
            ui.vertical(|ui| {
                ui.add_space(2.0);
                ui.label(
                    RichText::new("VELOX")
                        .font(egui::FontId::new(22.0, look::bold()))
                        .color(TEXT),
                );
                ui.label(
                    RichText::new(format!("Launcher {VERSION}"))
                        .small()
                        .color(WEAK),
                );
            });
        });
        ui.add_space(22.0);
        for (tab, name) in TABS {
            let selected = self.tab == tab;
            let (rect, response) = ui
                .allocate_exact_size(egui::vec2(ui.available_width(), 40.0), egui::Sense::click());
            let painter = ui.painter();
            if selected {
                painter.rect_filled(rect, 0.0, look::RAISED);
                painter.rect_filled(
                    egui::Rect::from_min_size(rect.min, egui::vec2(4.0, rect.height())),
                    0.0,
                    RED,
                );
            } else if response.hovered() {
                painter.rect_filled(rect, 0.0, look::CARD);
            }
            let color = if selected || response.hovered() {
                TEXT
            } else {
                WEAK
            };
            let font = if selected {
                egui::FontId::new(15.5, look::bold())
            } else {
                egui::FontId::proportional(15.5)
            };
            painter.text(
                rect.left_center() + egui::vec2(24.0, 0.0),
                egui::Align2::LEFT_CENTER,
                name,
                font,
                color,
            );
            if tab == Tab::Mods && self.mods_on() > 0 && self.settings.mods {
                painter.text(
                    rect.right_center() - egui::vec2(18.0, 0.0),
                    egui::Align2::RIGHT_CENTER,
                    self.mods_on().to_string(),
                    egui::FontId::proportional(12.5),
                    WEAK,
                );
            }
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.tab = tab;
                if tab == Tab::Mods {
                    self.refresh_mods();
                }
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                if self.game.is_some() {
                    look::chip(ui, GOOD, "Game running");
                } else if self.ready() {
                    look::chip(ui, GOOD, "Ready to play");
                } else {
                    look::chip(ui, WARN, "Setup needed");
                }
            });
            if let Some(engine) = &self.installed {
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(format!(
                            "Engine: {}",
                            engine.split(" (").next().unwrap_or(engine)
                        ))
                        .small()
                        .color(WEAK),
                    );
                });
            }
        });
    }

    fn play_tab(&mut self, ui: &mut egui::Ui) {
        look::title(ui, "Play", "");
        let ready = self.ready();
        let running = self.game.is_some();
        look::card(ui, |ui| {
            look::section(ui, "Console");
            ui.horizontal(|ui| {
                for (console, name, about) in [
                    (Console::SeriesS, "Xbox Series S", "8 to 12 GB cards"),
                    (Console::SeriesX, "Xbox Series X", "16 GB and up"),
                ] {
                    let selected = self.settings.console == console;
                    let text = RichText::new(format!("{name}\n{about}")).color(if selected {
                        TEXT
                    } else {
                        WEAK
                    });
                    let button = egui::Button::new(text)
                        .min_size(egui::vec2(190.0, 52.0))
                        .selected(selected);
                    if ui.add_enabled(!running, button).clicked() {
                        self.settings.console = console;
                    }
                }
            });
            ui.add_space(4.0);
            ui.add_enabled(
                !running,
                egui::Checkbox::new(&mut self.settings.intro, "Play the intro video"),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let label = if running { "RUNNING" } else { "PLAY" };
                let button = look::primary(label, 26.0).min_size(egui::vec2(220.0, 62.0));
                if ui.add_enabled(ready && !running, button).clicked() {
                    self.play();
                }
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.add_space(6.0);
                    if running {
                        let secs = self.started.map_or(0, |t| t.elapsed().as_secs());
                        ui.label(
                            RichText::new(format!("Running for {}:{:02}", secs / 60, secs % 60))
                                .color(GOOD),
                        );
                        if ui.button("Stop the game").clicked()
                            && let Some(run) = &mut self.game
                        {
                            let _ = run.child.kill();
                        }
                    } else {
                        ui.label(RichText::new("Next start").small().color(WEAK));
                        ui.label(self.summary());
                    }
                });
            });
            if !ready {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.colored_label(
                        WARN,
                        "Finish the Setup tab first: the game folder and an installed build.",
                    );
                    if ui.button("Go to Setup").clicked() {
                        self.tab = Tab::Setup;
                    }
                });
            }
        });

        look::card(ui, |ui| {
            look::section(ui, "Last session");
            match &self.session {
                Some(s) if s.average().is_some() => {
                    ui.horizontal(|ui| {
                        for (value, label) in [
                            (s.average(), "fps on average"),
                            (s.lowest(), "lowest minute"),
                            (s.highest(), "best minute"),
                        ] {
                            ui.vertical(|ui| {
                                ui.set_min_width(120.0);
                                ui.label(
                                    RichText::new(format!("{:.1}", value.unwrap_or_default()))
                                        .font(egui::FontId::new(30.0, look::bold()))
                                        .color(RED),
                                );
                                ui.label(RichText::new(label).small().color(WEAK));
                            });
                        }
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(s.minutes.len().to_string())
                                    .font(egui::FontId::new(30.0, look::bold()))
                                    .color(TEXT),
                            );
                            ui.label(RichText::new("minutes in the world").small().color(WEAK));
                        });
                    });
                    if let Some(b) = &s.build {
                        ui.label(RichText::new(format!("Engine {b}")).small().color(WEAK));
                    }
                }
                Some(_) => {
                    ui.label("No minute in the world was recorded yet.");
                }
                None => {
                    ui.label("No session yet.");
                }
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Open the logs folder").clicked() {
                    let _ = launch::open(&self.root.join("logs"));
                }
                if ui.button("Open the Velox folder").clicked() {
                    let _ = launch::open(&self.root);
                }
            });
        });
    }

    fn settings_tab(&mut self, ui: &mut egui::Ui) {
        look::title(
            ui,
            "Settings",
            "Used at the next start. Upscaler, frame generation and Reflex are in the game's own menu (F10).",
        );
        let s = &mut self.settings;
        look::card(ui, |ui| {
            look::section(ui, "Display");
            egui::Grid::new("display")
                .num_columns(2)
                .spacing([24.0, 10.0])
                .min_col_width(150.0)
                .show(ui, |ui| {
                    look::key(ui, "Output resolution");
                    let shown = s
                        .resolution
                        .as_deref()
                        .and_then(|r| RESOLUTIONS.iter().find(|(v, _)| *v == r).map(|(_, l)| *l))
                        .unwrap_or("Game setting");
                    egui::ComboBox::from_id_salt("resolution")
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut s.resolution, None, "Game setting");
                            for (value, label) in RESOLUTIONS {
                                ui.selectable_value(
                                    &mut s.resolution,
                                    Some(value.to_owned()),
                                    label,
                                );
                            }
                        });
                    ui.end_row();

                    look::key(ui, "Render scale");
                    ui.horizontal(|ui| {
                        let mut custom = s.render_scale.is_some();
                        if ui
                            .radio_value(&mut custom, false, "Game setting (F10)")
                            .clicked()
                        {
                            s.render_scale = None;
                        }
                        if ui.radio_value(&mut custom, true, "Override").clicked()
                            && s.render_scale.is_none()
                        {
                            s.render_scale = Some(0.5);
                        }
                        if let Some(f) = &mut s.render_scale {
                            ui.add(egui::Slider::new(f, 0.33..=1.0).fixed_decimals(2));
                        }
                    });
                    ui.end_row();

                    look::key(ui, "Performance panel");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut s.overlay, Overlay::Off, "Off");
                        ui.selectable_value(&mut s.overlay, Overlay::Small, "Small");
                        ui.selectable_value(&mut s.overlay, Overlay::Medium, "Detailed");
                        ui.label(RichText::new("F9 in game").small().color(WEAK));
                    });
                    ui.end_row();

                    look::key(ui, "HDR output");
                    ui.checkbox(&mut s.hdr, "HDR10");
                    ui.end_row();
                });
        });

        look::card(ui, |ui| {
            look::section(ui, "Performance");
            egui::Grid::new("performance")
                .num_columns(2)
                .spacing([24.0, 10.0])
                .min_col_width(150.0)
                .show(ui, |ui| {
                    look::key(ui, "Frame rate cap");
                    ui.horizontal(|ui| {
                        for fps in [30, 40, 60] {
                            ui.selectable_value(&mut s.frame_rate, fps, format!("{fps} fps"));
                        }
                    });
                    ui.end_row();

                    look::key(ui, "Streaming budget");
                    ui.horizontal(|ui| {
                        let mut auto = s.stream_budget_mb.is_none();
                        if ui.radio_value(&mut auto, true, "Automatic").clicked() {
                            s.stream_budget_mb = None;
                        }
                        if ui.radio_value(&mut auto, false, "Fixed").clicked() {
                            s.stream_budget_mb = Some(self.custom_budget);
                        }
                        if let Some(mb) = &mut s.stream_budget_mb {
                            ui.add(
                                egui::DragValue::new(mb)
                                    .range(1000..=8000)
                                    .speed(50)
                                    .suffix(" MB"),
                            );
                            self.custom_budget = *mb;
                        }
                    })
                    .response
                    .on_hover_text(
                        "Card memory for the game's textures. On Series S, 4000 MB keeps every texture sharp.",
                    );
                    ui.end_row();

                    look::key(ui, "CPU cores");
                    ui.vertical(|ui| {
                        ui.radio_value(
                            &mut s.cores,
                            Cores::Performance,
                            "Performance cores only (default)",
                        );
                        ui.radio_value(
                            &mut s.cores,
                            Cores::All,
                            "All cores, efficiency cores too (slower on Intel CPUs with E-cores)",
                        );
                        ui.radio_value(
                            &mut s.cores,
                            Cores::Console,
                            "Console layout (one core per console core)",
                        );
                    });
                    ui.end_row();
                });
        });

        look::card(ui, |ui| {
            look::section(ui, "World");
            egui::Grid::new("world")
                .num_columns(2)
                .spacing([24.0, 10.0])
                .min_col_width(150.0)
                .show(ui, |ui| {
                    for (label, id, value) in [
                        ("Crowd density", "crowd", &mut s.crowd),
                        ("Traffic density", "traffic", &mut s.traffic),
                    ] {
                        look::key(ui, label);
                        ui.horizontal(|ui| {
                            let shown = value.map_or_else(
                                || "Game setting (F10)".to_owned(),
                                |n| format!("{n}%"),
                            );
                            egui::ComboBox::from_id_salt(id)
                                .selected_text(shown)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(value, None, "Game setting (F10)");
                                    for n in DENSITIES {
                                        ui.selectable_value(value, Some(n), format!("{n}%"));
                                    }
                                });
                            ui.label(
                                RichText::new("Lower is easier on the CPU in busy streets")
                                    .small()
                                    .color(WEAK),
                            );
                        });
                        ui.end_row();
                    }
                });
        });

        look::card(ui, |ui| {
            look::section(ui, "Extras");
            ui.checkbox(&mut s.discord, "Show \"Playing Velox\" on my Discord profile")
                .on_hover_text(
                    "Discord must be open on this PC. Shows the console, the frame rate and the time played.",
                );
            ui.checkbox(&mut s.mods, "Load the mods in the mods folder (Mods tab)");
        });

        ui.horizontal(|ui| {
            let changed = self.settings != self.saved;
            if ui
                .add_enabled(changed, look::primary("Save", 15.0))
                .clicked()
            {
                self.save();
            }
            if ui
                .add_enabled(changed, egui::Button::new("Undo changes"))
                .clicked()
            {
                self.settings = self.saved.clone();
            }
            if ui.button("Reset to defaults").clicked() {
                self.settings = Settings {
                    console: self.settings.console,
                    ..Settings::default()
                };
            }
            if changed {
                ui.label(RichText::new("Unsaved changes").color(WARN));
            }
        });
    }

    fn mods_tab(&mut self, ui: &mut egui::Ui) {
        look::title(
            ui,
            "Mods",
            "Velox comes without mods. Download the mods you want yourself, then add them here.",
        );
        let running = self.game.is_some();
        look::card(ui, |ui| {
            look::section(ui, "Mods folder");
            let mut load = self.settings.mods;
            if ui
                .checkbox(&mut load, "Load these mods when the game starts")
                .changed()
            {
                self.settings.mods = load;
                self.saved.mods = load;
                if let Err(e) = config::save(&self.root, &self.saved) {
                    self.note = format!("Could not save velox.ini: {e}");
                } else {
                    self.note = if load {
                        "Mods load at the next start.".to_owned()
                    } else {
                        "Mods stay off at the next start.".to_owned()
                    };
                }
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add(look::primary("Add mod files or a .zip...", 15.0))
                    .clicked()
                    && let Some(files) = pick_mod_files()
                {
                    self.add_mods(&files);
                }
                if ui.button("Open the mods folder").clicked() {
                    let dir = mods::folder(&self.root);
                    self.note = match std::fs::create_dir_all(&dir) {
                        Ok(()) => {
                            let _ = launch::open(&dir);
                            String::new()
                        }
                        Err(e) => format!("{}: {e}", dir.display()),
                    };
                }
                if ui.button("Refresh").clicked() {
                    self.refresh_mods();
                }
            });
            ui.label(
                RichText::new(
                    "You can also drop the files on this window. A .zip is unpacked into the mods folder.",
                )
                .small()
                .color(WEAK),
            );
        });

        let mut change: Option<(mods::Mod, Option<bool>)> = None;
        look::card(ui, |ui| {
            look::section(ui, "Installed");
            if self.mods.is_empty() {
                ui.label("No mods yet. Every .asi and .dll in the mods folder loads when the game starts.");
                return;
            }
            for (i, m) in self.mods.iter().enumerate() {
                let fill = if i % 2 == 0 {
                    look::RAISED.gamma_multiply(0.5)
                } else {
                    egui::Color32::TRANSPARENT
                };
                egui::Frame::new()
                    .fill(fill)
                    .corner_radius(3)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let mut on = m.on();
                            let toggle = ui
                                .push_id(i, |ui| {
                                    ui.add_enabled(!running, egui::Checkbox::new(&mut on, ""))
                                })
                                .inner
                                .on_hover_text("On or off at the next start");
                            if toggle.changed() {
                                change = Some((m.clone(), Some(on)));
                            }
                            ui.vertical(|ui| {
                                ui.set_width(250.0);
                                ui.label(RichText::new(&m.name).color(if m.on() {
                                    TEXT
                                } else {
                                    WEAK
                                }));
                                ui.label(
                                    RichText::new(format!(
                                        "{}  ·  {}  ·  {} KB",
                                        m.kind(),
                                        m.place.label(),
                                        m.bytes.div_ceil(1024)
                                    ))
                                    .small()
                                    .color(WEAK),
                                );
                            });
                            let (color, text) = match &m.status {
                                mods::Status::Off => (WEAK, "Off".to_owned()),
                                _ if !self.settings.mods => (WEAK, "Mods are off".to_owned()),
                                mods::Status::Loads => (GOOD, "Loads at start".to_owned()),
                                mods::Status::ByHost(host) => {
                                    (GOOD, format!("Loaded by {host}"))
                                }
                                mods::Status::Hidden(place) => (
                                    WARN,
                                    format!("Not loaded: the copy in {} loads", place.label()),
                                ),
                            };
                            ui.label(RichText::new(text).color(color));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .push_id(("remove", i), |ui| {
                                            ui.add_enabled(
                                                !running,
                                                egui::Button::new("Remove").small(),
                                            )
                                        })
                                        .inner
                                        .on_hover_text(
                                            "Moves it to _removed in its folder. Nothing is deleted.",
                                        )
                                        .clicked()
                                    {
                                        change = Some((m.clone(), None));
                                    }
                                },
                            );
                        });
                    });
            }
            if running {
                ui.add_space(4.0);
                ui.colored_label(WARN, "Close the game to turn mods on or off.");
            }
        });
        if let Some((m, what)) = change {
            let result = match what {
                Some(on) => mods::set_on(&m, on).map(|()| {
                    format!(
                        "{} {}.",
                        m.name,
                        if on { "turned on" } else { "turned off" }
                    )
                }),
                None => mods::remove(&m).map(|()| format!("{} moved to _removed.", m.name)),
            };
            self.note = result.unwrap_or_else(|e| e);
            self.refresh_mods();
        }

        look::card(ui, |ui| {
            look::section(ui, "How mods load");
            for line in [
                "The game loads every .asi and .dll directly in the mods folder, in name order. Files in subfolders are not loaded.",
                "Put a mod's settings files (.ini) beside it, as its instructions say.",
                "With ViceHook in the folder, ViceHook loads the .asi plugins itself.",
                "After a crash, the next start is in Safe Mode, without mods.",
            ] {
                ui.label(RichText::new(format!("•  {line}")).color(WEAK));
            }
            if self.mod_files > 0 {
                ui.label(
                    RichText::new(format!(
                        "•  {} other files in the mods folder (settings and data the mods read).",
                        self.mod_files
                    ))
                    .color(WEAK),
                );
            }
        });
    }

    fn setup_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        look::title(ui, "Setup", "Once per PC, then after moving the game.");
        let busy = self.busy();
        look::card(ui, |ui| {
            look::section(ui, "1. Game folder");
            ui.horizontal(|ui| match &self.game_dir {
                Some(d) if Path::new(d).join(config::GAME_EXE).is_file() => {
                    look::chip(ui, GOOD, "Found");
                    ui.label(d);
                }
                Some(d) => {
                    look::chip(ui, look::BAD, "Missing");
                    ui.label(d);
                }
                None => {
                    look::chip(ui, WARN, "Not chosen yet");
                }
            });
            if ui.button("Choose the game folder...").clicked()
                && let Some(dir) = pick_folder("The folder with game_scarlett_master.exe")
            {
                self.note = match config::set_game_dir(&self.root, &dir) {
                    Ok(()) => "Game folder saved.".to_owned(),
                    Err(e) => e,
                };
                self.game_dir = config::game_dir(&self.root);
            }
        });

        let engine = launch::engine(&self.root);
        look::card(ui, |ui| {
            look::section(ui, "2. Graphics card");
            ui.horizontal(|ui| {
                if self.gpu_pref {
                    look::chip(ui, GOOD, "Velox runs on the high-performance GPU");
                } else {
                    ui.label("Laptops: make Windows run Velox on the NVIDIA card.");
                    if ui
                        .add_enabled(engine.is_some(), egui::Button::new("Set high performance"))
                        .clicked()
                        && let Some(e) = &engine
                    {
                        self.note = match setup::set_gpu_preference(e) {
                            Ok(()) => {
                                "Windows now runs Velox on the high-performance GPU.".to_owned()
                            }
                            Err(err) => err,
                        };
                        self.gpu_pref = setup::gpu_preference_set(e);
                    }
                }
            });
            ui.add_space(4.0);
            ui.label("NVIDIA shader heap (prevents a common crash; asks for administrator):");
            ui.horizontal(|ui| {
                for (mb, label) in [(1024, "8 to 10 GB card"), (2048, "12 GB or more")] {
                    if ui
                        .add_enabled(engine.is_some() && !busy, egui::Button::new(label))
                        .clicked()
                        && let Some(e) = engine.clone()
                    {
                        self.spawn(ctx, "Waiting for the administrator prompt...", move |_| {
                            setup::set_shader_heap(&e, mb)
                                .map(|()| format!("Shader heap set to {mb} MB."))
                        });
                    }
                }
            });
        });

        look::card(ui, |ui| {
            look::section(ui, "3. Optional");
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::new("Exclude the shader cache from Defender scans"),
                    )
                    .clicked()
                {
                    let root = self.root.clone();
                    self.spawn(ctx, "Waiting for the administrator prompt...", move |_| {
                        setup::add_defender_exclusion(&root)
                            .map(|()| "Defender no longer scans the pipeline cache.".to_owned())
                    });
                }
                ui.label(
                    RichText::new("saves a few percent of CPU while shaders compile")
                        .small()
                        .color(WEAK),
                );
            });
            if ui.button("Put a Velox shortcut on the desktop").clicked() {
                self.note = match std::env::current_exe()
                    .map_err(|e| e.to_string())
                    .and_then(|exe| setup::desktop_shortcut(&exe, &self.root))
                {
                    Ok(()) => "Shortcut created on the desktop.".to_owned(),
                    Err(e) => e,
                };
            }
        });
    }

    fn builds_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        look::title(
            ui,
            "Builds",
            "Updates from GitHub, and the builds kept on this PC.",
        );
        let busy = self.busy();
        let running = self.game.is_some();
        look::card(ui, |ui| {
            look::section(ui, "Updates");
            ui.label(format!(
                "Installed engine: {}",
                self.installed.as_deref().unwrap_or("none")
            ));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!busy, look::primary("Check for updates", 15.0))
                    .clicked()
                {
                    let job = Arc::clone(&self.job);
                    self.spawn(ctx, "Asking GitHub for the newest release...", move |_| {
                        let release = builds::latest_release()?;
                        let text = format!("Newest release: {}", release.tag);
                        if let Ok(mut j) = job.lock() {
                            j.release = Some(release);
                        }
                        Ok(text)
                    });
                }
                let release = self.job.lock().ok().and_then(|j| j.release.clone());
                if let Some(release) = release {
                    let have = self.builds.iter().any(|b| b.name == release.tag);
                    let label = if have {
                        format!("Download {} again", release.tag)
                    } else {
                        format!("Download {}", release.tag)
                    };
                    if ui
                        .add_enabled(!busy && !running, egui::Button::new(label))
                        .clicked()
                    {
                        let root = self.root.clone();
                        self.spawn(ctx, "Downloading...", move |status| {
                            let got = builds::download(&root, &release, status)?;
                            let main = got
                                .iter()
                                .find(|b| !b.profiling())
                                .ok_or("the release has no playable build")?;
                            status(format!("Installing {}...", main.name));
                            let done = builds::install(&root, main)?;
                            Ok(format!(
                                "{} installed.{}",
                                main.name,
                                if done.launcher_updated {
                                    " The launcher was updated too: close it and open it again."
                                } else {
                                    ""
                                }
                            ))
                        });
                    }
                }
            });
        });

        let mut install: Option<builds::Build> = None;
        look::card(ui, |ui| {
            look::section(ui, "Builds on this PC");
            if self.builds.is_empty() {
                ui.label("None yet. Use Check for updates.");
            }
            egui::Grid::new("builds")
                .num_columns(3)
                .spacing([16.0, 6.0])
                .show(ui, |ui| {
                    for b in &self.builds {
                        ui.label(&b.name);
                        ui.label(
                            RichText::new(if b.profiling() {
                                "profiling (for measuring, slower)"
                            } else {
                                "normal"
                            })
                            .color(WEAK),
                        );
                        let current = self.installed.as_deref() == Some(b.name.as_str());
                        if current {
                            look::chip(ui, GOOD, "installed");
                        } else if ui
                            .add_enabled(!busy && !running, egui::Button::new("Use this one"))
                            .clicked()
                        {
                            install = Some(b.clone());
                        }
                        ui.end_row();
                    }
                });
        });
        if let Some(b) = install {
            self.note = match builds::install(&self.root, &b) {
                Ok(done) => format!(
                    "{} installed.{}",
                    b.name,
                    if done.launcher_updated {
                        " The launcher was updated too: close it and open it again."
                    } else {
                        ""
                    }
                ),
                Err(e) => e,
            };
            self.refresh();
        }

        let profile = self.root.join("tools").join("profile.cmd");
        if self
            .installed
            .as_deref()
            .is_some_and(|n| n.contains("tracy"))
            && profile.is_file()
        {
            look::card(ui, |ui| {
                look::section(ui, "Profiling");
                ui.label("Profiling build installed: start the game, get into the world, then record 90 seconds.");
                if ui.button("Record a profile").clicked() {
                    let _ = launch::hidden(
                        std::process::Command::new("cmd.exe")
                            .args(["/c", "start", ""])
                            .arg(&profile),
                    )
                    .spawn();
                }
            });
        }

        let older = builds::older_files(&self.root);
        if !older.is_empty() {
            look::card(ui, |ui| {
                look::section(ui, "Older files");
                ui.label(format!(
                    "{} files from the package Velox started from are still here (old start scripts, the old engine name). \
                     The launcher replaces them.",
                    older.len()
                ));
                if ui
                    .add_enabled(!running, egui::Button::new("Move them to the _old folder"))
                    .clicked()
                {
                    self.save();
                    self.note = match builds::tidy(&self.root) {
                        Ok(n) => format!("Moved {n} files to _old. Nothing was deleted."),
                        Err(e) => e,
                    };
                    self.refresh();
                }
            });
        }
    }

    fn about_tab(&mut self, ui: &mut egui::Ui) {
        look::title(ui, &format!("Velox {VERSION}"), "");
        look::card(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(logo) = &self.logo {
                    ui.image((logo.id(), egui::vec2(96.0, 96.0)));
                }
                ui.vertical(|ui| {
                    ui.label("Runs your own copy of an Xbox Series game on Windows.");
                    ui.label(
                        "Made for NVIDIA GeForce RTX cards, tuned for Intel CPUs first (AMD CPUs work too).",
                    );
                    ui.add_space(6.0);
                    ui.hyperlink_to(
                        "Source code and credits: github.com/fourgdata/velox",
                        "https://github.com/fourgdata/velox",
                    );
                });
            });
        });
        look::card(ui, |ui| {
            look::section(ui, "License");
            ui.label("Velox is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License, version 3 or later. It comes with ABSOLUTELY NO WARRANTY.");
        });
        ui.label(
            RichText::new(format!("Velox folder: {}", self.root.display()))
                .small()
                .color(WEAK),
        );
    }
}

impl eframe::App for App {
    fn ui(&mut self, root_ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root_ui.ctx().clone();
        let ctx = &ctx;
        if let Some(code) = self.game.as_mut().and_then(launch::Running::poll) {
            self.game = None;
            self.started = None;
            self.session = logs::last_session(&self.root);
            self.note = if code == 0 {
                "The game closed.".to_owned()
            } else {
                format!("The game ended with code {code}. See logs\\play.log.")
            };
        }
        if self.game.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        let finished = self
            .job
            .lock()
            .is_ok_and(|mut j| std::mem::take(&mut j.refresh));
        if finished {
            self.refresh();
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() {
            self.add_mods(&dropped);
        }

        egui::Panel::left("nav")
            .exact_size(200.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(look::SIDE))
            .show(root_ui, |ui| self.side_bar(ui));
        egui::Panel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(look::CARD)
                    .inner_margin(egui::Margin::symmetric(16, 7)),
            )
            .show_separator_line(false)
            .show(root_ui, |ui| {
                let job = self
                    .job
                    .lock()
                    .map(|j| (j.running, j.status.clone()))
                    .unwrap_or_default();
                ui.horizontal(|ui| {
                    if job.0 {
                        ui.spinner();
                        ui.label(job.1);
                    } else if !self.note.is_empty() {
                        ui.label(&self.note);
                    } else if !job.1.is_empty() {
                        ui.label(job.1);
                    } else {
                        ui.label(RichText::new(self.root.display().to_string()).color(WEAK));
                    }
                });
            });
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(look::BG)
                    .inner_margin(egui::Margin::symmetric(26, 18)),
            )
            .show(root_ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.tab {
                        Tab::Play => self.play_tab(ui),
                        Tab::Settings => self.settings_tab(ui),
                        Tab::Mods => self.mods_tab(ui),
                        Tab::Setup => self.setup_tab(ui, ctx),
                        Tab::Builds => self.builds_tab(ui, ctx),
                        Tab::About => self.about_tab(ui),
                    });
            });

        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if hovering {
            let screen = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("velox-drop"),
            ));
            painter.rect_filled(screen, 0.0, egui::Color32::from_black_alpha(200));
            painter.text(
                screen.center(),
                egui::Align2::CENTER_CENTER,
                "Drop to add to the mods folder",
                egui::FontId::new(24.0, look::bold()),
                TEXT,
            );
        }
    }
}

fn main() -> eframe::Result {
    let root = find_root();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Velox")
        .with_inner_size([960.0, 680.0])
        .with_min_inner_size([780.0, 520.0])
        .with_drag_and_drop(true);
    if let Some(icon) = look::logo() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Velox",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(root, &cc.egui_ctx)))),
    )
}
