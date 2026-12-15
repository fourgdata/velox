//! Velox launcher: set up the PC and the game folder, choose settings, add
//! mods, and start the game. It lives in the Velox folder, beside `bin\`.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod builds;
mod config;
mod controls;
mod game_settings;
mod launch;
mod logs;
mod look;
mod mods;
mod pc;
mod prepare;
mod setup;

use config::{Console, Cores, DENSITIES, Overlay, RESOLUTIONS, Settings};
use eframe::egui::{self, RichText};
use look::{GOOD, RED, TEXT, WARN, WEAK};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
    PcCheck,
    Graphics,
    Settings,
    Mods,
    Setup,
    Builds,
    About,
}

const TABS: [(Tab, &str); 8] = [
    (Tab::Play, "Play"),
    (Tab::PcCheck, "PC check"),
    (Tab::Graphics, "Graphics"),
    (Tab::Settings, "Settings"),
    (Tab::Mods, "Mods"),
    (Tab::Setup, "Setup"),
    (Tab::Builds, "Builds"),
    (Tab::About, "About"),
];

/// A preload run in progress (Prepare shaders).
struct Preparing {
    run: launch::Running,
    began: Instant,
    /// What the shaders are being built for.
    fingerprint: String,
}

/// The shaders' state, looked at every few seconds.
struct ShaderState {
    fingerprint: String,
    ready: bool,
    listed: bool,
    at: Instant,
}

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
    /// This PC as the engine read it; `None` while it is being read.
    pc: Arc<Mutex<Option<Result<pc::Pc, String>>>>,
    profile: pc::Profile,
    /// Keys of recommended settings the player unticked.
    pc_skip: BTreeSet<&'static str>,
    /// The game's `settings.ini`, its text, and the changes not saved yet.
    game_path: Option<PathBuf>,
    game_text: String,
    game_sections: Vec<game_settings::Section>,
    game_edits: BTreeMap<String, String>,
    graphics_filter: String,
    preparing: Option<Preparing>,
    /// What the shaders were built for when the game started, to note them
    /// ready if its start built them all.
    play_fingerprint: Option<String>,
    shaders: Option<ShaderState>,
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
            pc: Arc::new(Mutex::new(None)),
            profile: pc::Profile::Recommended,
            pc_skip: BTreeSet::new(),
            game_path: None,
            game_text: String::new(),
            game_sections: Vec::new(),
            game_edits: BTreeMap::new(),
            graphics_filter: String::new(),
            preparing: None,
            play_fingerprint: None,
            shaders: None,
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
        app.scan_pc(ctx);
        app
    }

    fn refresh(&mut self) {
        self.builds = builds::local(&self.root);
        self.installed = builds::installed(&self.root, &self.builds);
        self.gpu_pref = launch::engine(&self.root).is_some_and(|e| setup::gpu_preference_set(&e));
        self.game_dir = config::game_dir(&self.root);
        self.refresh_mods();
        self.load_game_settings();
        self.shaders = None;
    }

    /// Reads this PC with the engine, on a thread of its own.
    fn scan_pc(&mut self, ctx: &egui::Context) {
        let Some(engine) = launch::engine(&self.root) else {
            if let Ok(mut pc) = self.pc.lock() {
                *pc = Some(Err("install a build on the Builds tab first".to_owned()));
            }
            return;
        };
        if let Ok(mut pc) = self.pc.lock() {
            *pc = None;
        }
        let game = self
            .game_dir
            .as_ref()
            .map(|d| Path::new(d).join(config::GAME_EXE));
        let slot = Arc::clone(&self.pc);
        let ctx = ctx.clone();
        let vars = launch::variables(&self.root, &self.settings);
        std::thread::spawn(move || {
            let result = pc::detect(&engine, game.as_deref(), &vars);
            if let Ok(mut pc) = slot.lock() {
                *pc = Some(result);
            }
            ctx.request_repaint();
        });
    }

    fn detected_pc(&self) -> Option<Result<pc::Pc, String>> {
        self.pc.lock().ok().and_then(|p| p.clone())
    }

    /// Reads the game's `settings.ini` again; unsaved changes are dropped.
    fn load_game_settings(&mut self) {
        self.game_path = game_settings::path(&self.root, self.game_dir.as_deref());
        self.game_text = self
            .game_path
            .as_deref()
            .and_then(|p| game_settings::read(p).ok())
            .unwrap_or_default();
        self.game_sections = game_settings::parse(&self.game_text);
        self.game_edits.clear();
    }

    /// Whether the engine runs: the game, or a preload run.
    fn engine_busy(&self) -> bool {
        self.game.is_some() || self.preparing.is_some()
    }

    /// The shaders' state, looked at again every few seconds.
    fn shader_state(&mut self) -> &ShaderState {
        let stale = self
            .shaders
            .as_ref()
            .is_none_or(|s| s.at.elapsed() > Duration::from_secs(3));
        if stale {
            let fingerprint = prepare::fingerprint(&self.root, &self.settings);
            self.shaders = Some(ShaderState {
                ready: prepare::ready(&self.root, &fingerprint),
                listed: prepare::listed_bytes(&self.root).is_some(),
                fingerprint,
                at: Instant::now(),
            });
        }
        self.shaders.as_ref().expect("just set")
    }

    fn start_prepare(&mut self) {
        if self.settings != self.saved {
            self.save();
        }
        let fingerprint = prepare::fingerprint(&self.root, &self.settings);
        match launch::prepare(
            &self.root,
            &self.settings,
            &prepare::progress_file(&self.root),
        ) {
            Ok(run) => {
                self.preparing = Some(Preparing {
                    run,
                    began: Instant::now(),
                    fingerprint,
                });
                self.note = "Preparing shaders: the game's window opens at its menu and closes by itself when they are done.".to_owned();
            }
            Err(e) => self.note = e,
        }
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
        let state = self.shader_state();
        let (ready, fingerprint) = (state.ready, state.fingerprint.clone());
        match launch::start(&self.root, &self.settings) {
            Ok(run) => {
                self.game = Some(run);
                self.started = Some(Instant::now());
                self.play_fingerprint = Some(fingerprint);
                self.note = if ready {
                    "The game is starting.".to_owned()
                } else {
                    "The game is starting. Its shaders were not prepared: it builds them at its menu first (20 to 30 minutes after an update).".to_owned()
                };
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
                if tab == Tab::Graphics && self.game_edits.is_empty() {
                    self.load_game_settings();
                }
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                if self.game.is_some() {
                    look::chip(ui, GOOD, "Game running");
                } else if self.preparing.is_some() {
                    look::chip(ui, WARN, "Preparing shaders");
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
        let busy = self.engine_busy();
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
                if ui.add_enabled(ready && !busy, button).clicked() {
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

        self.shaders_card(ui);
        self.pc_card(ui);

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

    /// The Play page's card on the shaders: ready, to prepare, or the
    /// preload run's progress.
    fn shaders_card(&mut self, ui: &mut egui::Ui) {
        let ready_to_start = self.ready();
        let running = self.game.is_some();
        let state = self.shader_state();
        let (ready, listed) = (state.ready, state.listed);
        let mut start = false;
        let mut stop = false;
        look::card(ui, |ui| {
            look::section(ui, "Shaders");
            if let Some(p) = &self.preparing {
                let progress = prepare::Progress::read(&self.root).unwrap_or_default();
                let elapsed = p.began.elapsed();
                let fraction = progress.fraction();
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .fill(RED)
                        .desired_height(14.0)
                        .animate(true),
                );
                let line = if progress.saving {
                    "All made: writing the last of them to disk...".to_owned()
                } else if progress.of + progress.shaders_of == 0 {
                    "Starting the game's loader...".to_owned()
                } else {
                    format!(
                        "{:.0}%  ·  {} of {} pipelines  ·  {} of {} shaders",
                        fraction * 100.0,
                        progress.made,
                        progress.of,
                        progress.shaders_made,
                        progress.shaders_of
                    )
                };
                ui.label(line);
                let mut times = format!("Running for {}", prepare::minutes(elapsed));
                if let Some(left) = progress.left(elapsed) {
                    times.push_str(&format!("  ·  about {} left", prepare::minutes(left)));
                }
                ui.label(RichText::new(times).small().color(WEAK));
                ui.label(
                    RichText::new("The game's window shows its menu with the same bar meanwhile. Leave it: it closes by itself.")
                        .small()
                        .color(WEAK),
                );
                if ui.button("Stop preparing").clicked() {
                    stop = true;
                }
                return;
            }
            if !listed {
                look::chip(ui, WEAK, "Nothing to prepare yet");
                ui.label(
                    RichText::new("The game lists its shaders the first time it runs; its first start builds them at the menu. From then on they can be prepared here.")
                        .small()
                        .color(WEAK),
                );
                return;
            }
            if ready {
                look::chip(ui, GOOD, "Ready: the game starts without building shaders");
                return;
            }
            ui.horizontal(|ui| {
                look::chip(ui, WARN, "Not prepared for this engine and these settings");
            });
            ui.label(
                RichText::new("Prepare them now so the game starts straight away: 20 to 30 minutes after an update, a minute or two when little changed.")
                    .small()
                    .color(WEAK),
            );
            ui.add_space(4.0);
            if ui
                .add_enabled(
                    ready_to_start && !running,
                    look::primary("Prepare shaders", 15.0),
                )
                .clicked()
            {
                start = true;
            }
        });
        if start {
            self.start_prepare();
        }
        if stop && let Some(p) = &mut self.preparing {
            let _ = p.run.child.kill();
        }
    }

    /// The Play page's card on this PC and the recommended settings.
    fn pc_card(&mut self, ui: &mut egui::Ui) {
        let detected = self.detected_pc();
        let mut open = false;
        look::card(ui, |ui| {
            look::section(ui, "This PC");
            match &detected {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Reading this PC...");
                    });
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(format!("Could not read this PC: {e}")).color(WARN));
                }
                Some(Ok(pc)) => {
                    ui.label(pc_line(pc));
                    let rows =
                        pc::rows(pc::picks(pc, self.profile), &self.settings, &self.game_text);
                    let differ = rows.iter().filter(|r| r.differs).count();
                    ui.horizontal(|ui| {
                        if differ == 0 {
                            look::chip(ui, GOOD, "Your settings match the recommended config");
                        } else {
                            look::chip(
                                ui,
                                WARN,
                                &format!(
                                    "{differ} setting{} differ from the recommended config",
                                    if differ == 1 { "" } else { "s" }
                                ),
                            );
                        }
                        if ui.button("Open PC check").clicked() {
                            open = true;
                        }
                    });
                }
            }
        });
        if open {
            self.tab = Tab::PcCheck;
        }
    }

    fn pc_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        look::title(
            ui,
            "PC check",
            "What this PC is, and the settings Velox recommends for it before you start the game.",
        );
        let detected = self.detected_pc();
        let busy = self.engine_busy();
        look::card(ui, |ui| {
            look::section(ui, "This PC");
            match &detected {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Reading this PC...");
                    });
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(format!("Could not read this PC: {e}")).color(WARN));
                }
                Some(Ok(pc)) => {
                    egui::Grid::new("pc")
                        .num_columns(2)
                        .spacing([24.0, 8.0])
                        .min_col_width(150.0)
                        .show(ui, |ui| {
                            let display = pc.display.map_or_else(
                                || "not known".to_owned(),
                                |(w, h, hz)| {
                                    let mut d = format!("{w} x {h}");
                                    if hz > 0 {
                                        d.push_str(&format!(", {hz} Hz"));
                                    }
                                    if pc.hdr {
                                        d.push_str(", HDR on");
                                    }
                                    d
                                },
                            );
                            let card = if pc.vram_mb > 0 {
                                format!("{}  ({} GB)", pc.gpu, pc.vram_gb())
                            } else {
                                pc.gpu.clone()
                            };
                            let cpu = match (pc.cpu.is_empty(), pc.threads) {
                                (false, 0) => pc.cpu.clone(),
                                (false, n) => format!("{}  ({n} threads)", pc.cpu),
                                (true, n) => format!("{n} threads"),
                            };
                            for (key, value) in [
                                ("Graphics card", card),
                                ("Processor", cpu),
                                ("Memory", format!("{} GB", pc.ram_gb)),
                                ("Display", display),
                                ("System", pc.os.clone()),
                            ] {
                                look::key(ui, key);
                                ui.label(value);
                                ui.end_row();
                            }
                        });
                }
            }
            if ui
                .add_enabled(detected.is_some(), egui::Button::new("Scan again"))
                .clicked()
            {
                self.scan_pc(ctx);
            }
        });
        let Some(Ok(pc)) = detected else {
            return;
        };
        let rows = pc::rows(
            pc::picks(&pc, self.profile),
            &self.settings,
            &self.game_text,
        );
        let mut apply = false;
        look::card(ui, |ui| {
            look::section(ui, "Recommended config");
            ui.horizontal(|ui| {
                for (profile, name, about) in [
                    (
                        pc::Profile::Recommended,
                        "Recommended",
                        "sharp textures, every effect",
                    ),
                    (
                        pc::Profile::MoreFps,
                        "More FPS",
                        "costly effects turned down",
                    ),
                ] {
                    let selected = self.profile == profile;
                    let text = RichText::new(format!("{name}\n{about}")).color(if selected {
                        TEXT
                    } else {
                        WEAK
                    });
                    if ui
                        .add(
                            egui::Button::new(text)
                                .min_size(egui::vec2(220.0, 48.0))
                                .selected(selected),
                        )
                        .clicked()
                    {
                        self.profile = profile;
                    }
                }
            });
            ui.add_space(6.0);
            egui::Grid::new("picks")
                .num_columns(4)
                .striped(true)
                .spacing([16.0, 6.0])
                .show(ui, |ui| {
                    ui.label("");
                    look::key(ui, "Setting");
                    look::key(ui, "Now");
                    look::key(ui, "Recommended");
                    ui.end_row();
                    for row in &rows {
                        let key = row.pick.key;
                        if row.differs {
                            let mut on = !self.pc_skip.contains(key);
                            if ui
                                .push_id(key, |ui| ui.checkbox(&mut on, ""))
                                .inner
                                .changed()
                            {
                                if on {
                                    self.pc_skip.remove(key);
                                } else {
                                    self.pc_skip.insert(key);
                                }
                            }
                        } else {
                            // Already set: a green dot where the tick box would be.
                            let (rect, _) = ui
                                .allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                            ui.painter().circle_filled(rect.center(), 4.5, GOOD);
                        }
                        let place = match row.pick.place {
                            pc::Place::Launcher => "Settings tab",
                            pc::Place::Game => "Graphics tab, F10 in game",
                        };
                        ui.label(row.pick.name)
                            .on_hover_text(format!("{}\n\n({place})", row.pick.why));
                        ui.label(RichText::new(&row.now).color(if row.differs {
                            WEAK
                        } else {
                            GOOD
                        }));
                        ui.label(RichText::new(&row.pick.value).color(if row.differs {
                            TEXT
                        } else {
                            GOOD
                        }))
                        .on_hover_text(row.pick.why);
                        ui.end_row();
                    }
                });
            let chosen = rows
                .iter()
                .filter(|r| r.differs && !self.pc_skip.contains(r.pick.key))
                .count();
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let label = match chosen {
                    0 => "Nothing to change".to_owned(),
                    1 => "Apply 1 change".to_owned(),
                    n => format!("Apply {n} changes"),
                };
                if ui
                    .add_enabled(chosen > 0 && !busy, look::primary(&label, 15.0))
                    .clicked()
                {
                    apply = true;
                }
                if busy {
                    ui.label(RichText::new("Close the game first.").color(WARN));
                } else {
                    ui.label(
                        RichText::new("Hover a setting for why. Untick what you want to keep.")
                            .small()
                            .color(WEAK),
                    );
                }
            });
        });
        let advice = pc::advice(&pc, self.gpu_pref);
        if !advice.is_empty() {
            look::card(ui, |ui| {
                look::section(ui, "Also");
                for line in advice {
                    ui.label(RichText::new(format!("•  {line}")).color(WEAK));
                }
            });
        }
        if apply {
            self.apply_picks(&rows);
        }
    }

    /// Writes the ticked recommended settings that differ: the launcher's
    /// to `velox.ini`, the game's to its `settings.ini`.
    fn apply_picks(&mut self, rows: &[pc::Row]) {
        let chosen: Vec<&pc::Row> = rows
            .iter()
            .filter(|r| r.differs && !self.pc_skip.contains(r.pick.key))
            .collect();
        let mut game: Vec<(String, String)> = Vec::new();
        for row in &chosen {
            match row.pick.place {
                pc::Place::Launcher => {
                    pc::apply_launcher(&mut self.settings, row.pick.key, &row.pick.value);
                    if row.pick.key == "stream_budget"
                        && let Some(mb) = self.settings.stream_budget_mb
                    {
                        self.custom_budget = mb;
                    }
                }
                pc::Place::Game => game.push((row.pick.key.to_owned(), row.pick.value.clone())),
            }
        }
        let mut problems = Vec::new();
        if let Err(e) = config::save(&self.root, &self.settings) {
            problems.push(format!("velox.ini: {e}"));
        } else {
            self.saved = self.settings.clone();
        }
        if !game.is_empty() {
            match &self.game_path {
                Some(path) => {
                    if let Err(e) = game_settings::write(path, &game) {
                        problems.push(format!("{}: {e}", path.display()));
                    } else {
                        let _ = game_settings::mark_recommendation_done(path);
                    }
                }
                None => problems.push(
                    "the game's settings file: pick the game folder on the Setup tab first"
                        .to_owned(),
                ),
            }
        }
        self.load_game_settings();
        self.shaders = None;
        self.note = if problems.is_empty() {
            format!(
                "Applied {} recommended setting{}. They are used at the next start.",
                chosen.len(),
                if chosen.len() == 1 { "" } else { "s" }
            )
        } else {
            format!("Could not write {}", problems.join("; "))
        };
    }

    fn graphics_tab(&mut self, ui: &mut egui::Ui) {
        look::title(
            ui,
            "Graphics",
            "The game's own options, the same as F10 in game. Saved to its settings file and used at the next start.",
        );
        let busy = self.engine_busy();
        if self.game_sections.is_empty() {
            look::card(ui, |ui| {
                look::section(ui, "Not there yet");
                ui.label(match &self.game_path {
                    Some(p) => format!(
                        "The game makes its settings file at its first start ({}). Start it once, then come back. The PC check can still set the recommended ones now.",
                        p.display()
                    ),
                    None => "Pick the game folder on the Setup tab first.".to_owned(),
                });
                if ui.button("Look again").clicked() {
                    self.load_game_settings();
                }
            });
            return;
        }
        let vars = launch::variables(&self.root, &self.settings);
        let launcher_names: Vec<&str> = config::engine_env(&self.settings)
            .into_iter()
            .filter(|(_, v)| v.is_some())
            .map(|(n, _)| n)
            .collect();
        let mut save = false;
        ui.horizontal(|ui| {
            let changed = !self.game_edits.is_empty();
            if ui
                .add_enabled(changed && !busy, look::primary("Save", 15.0))
                .clicked()
            {
                save = true;
            }
            if ui
                .add_enabled(changed, egui::Button::new("Undo changes"))
                .clicked()
            {
                self.game_edits.clear();
            }
            ui.add_space(12.0);
            ui.label(RichText::new("Find").color(WEAK));
            ui.add(
                egui::TextEdit::singleline(&mut self.graphics_filter)
                    .hint_text("shadow, water, fov...")
                    .desired_width(220.0),
            );
            if !self.graphics_filter.is_empty() && ui.button("Clear").clicked() {
                self.graphics_filter.clear();
            }
        });
        if busy {
            ui.label(
                RichText::new("The game is running: change these in it with F10.").color(WARN),
            );
        } else if !self.game_edits.is_empty() {
            ui.label(
                RichText::new(format!(
                    "{} unsaved change{}",
                    self.game_edits.len(),
                    if self.game_edits.len() == 1 { "" } else { "s" }
                ))
                .color(WARN),
            );
        }
        if save {
            self.save_game_settings();
            return;
        }
        ui.add_space(6.0);
        let filter = self.graphics_filter.trim().to_lowercase();
        let mut edits = std::mem::take(&mut self.game_edits);
        for section in &self.game_sections {
            let shown: Vec<&game_settings::GameOption> = section
                .options
                .iter()
                .filter(|o| {
                    filter.is_empty()
                        || o.title.to_lowercase().contains(&filter)
                        || o.key.contains(&filter)
                        || o.about.to_lowercase().contains(&filter)
                })
                .collect();
            if shown.is_empty() {
                continue;
            }
            look::card(ui, |ui| {
                let open = section.name != "layer" || !filter.is_empty();
                egui::CollapsingHeader::new(
                    RichText::new(section.title().to_uppercase())
                        .font(egui::FontId::new(13.0, look::bold()))
                        .color(look::RED_LIGHT),
                )
                .id_salt(&section.name)
                .default_open(open)
                .open((!filter.is_empty()).then_some(true))
                .show(ui, |ui| {
                    if !section.about.is_empty() {
                        ui.label(RichText::new(&section.about).small().color(WEAK));
                    }
                    egui::Grid::new(("graphics", &section.name))
                        .num_columns(3)
                        .spacing([18.0, 7.0])
                        .min_col_width(150.0)
                        .show(ui, |ui| {
                            for option in shown {
                                let hover = if option.about.is_empty() {
                                    option.when.clone()
                                } else {
                                    format!("{}\n\n{}", option.about, option.when)
                                };
                                ui.label(RichText::new(&option.title).color(WEAK))
                                    .on_hover_text(&hover);
                                let locked = option.env.as_deref().and_then(|name| {
                                    launch::variable(&vars, name).map(|v| (name, v))
                                });
                                if let Some((name, value)) = locked {
                                    ui.label(value);
                                    let from = if launcher_names.contains(&name) {
                                        "set on the Settings tab"
                                    } else {
                                        "set in extra.env"
                                    };
                                    ui.label(RichText::new(from).small().color(WEAK))
                                        .on_hover_text(format!("{name} wins over this option."));
                                } else {
                                    let saved = option.value.clone();
                                    let mut value = edits
                                        .get(&option.key)
                                        .cloned()
                                        .unwrap_or_else(|| saved.clone());
                                    let changed = value != saved;
                                    ui.add_enabled_ui(!busy, |ui| {
                                        egui::ComboBox::from_id_salt(("opt", &option.key))
                                            .selected_text(RichText::new(&value).color(
                                                if changed { look::RED_LIGHT } else { TEXT },
                                            ))
                                            .width(170.0)
                                            .show_ui(ui, |ui| {
                                                for v in &option.values {
                                                    ui.selectable_value(&mut value, v.clone(), v);
                                                }
                                                if !option.values.contains(&saved) {
                                                    ui.selectable_value(
                                                        &mut value,
                                                        saved.clone(),
                                                        &saved,
                                                    );
                                                }
                                            })
                                            .response
                                            .on_hover_text(&hover);
                                    });
                                    if value == saved {
                                        edits.remove(&option.key);
                                    } else {
                                        edits.insert(option.key.clone(), value);
                                    }
                                    let when = if option.at_next_start() {
                                        "next start"
                                    } else {
                                        "live in game"
                                    };
                                    ui.label(RichText::new(when).small().color(WEAK));
                                }
                                ui.end_row();
                            }
                        });
                });
            });
        }
        self.game_edits = edits;
    }

    fn save_game_settings(&mut self) {
        let Some(path) = self.game_path.clone() else {
            return;
        };
        let changes: Vec<(String, String)> =
            std::mem::take(&mut self.game_edits).into_iter().collect();
        self.note = match game_settings::write(&path, &changes) {
            Ok(()) => format!(
                "Saved {} game setting{}.",
                changes.len(),
                if changes.len() == 1 { "" } else { "s" }
            ),
            Err(e) => format!("Could not write {}: {e}", path.display()),
        };
        self.load_game_settings();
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
        let running = self.engine_busy();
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
        let running = self.engine_busy();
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

/// This PC in one line: card and memory, processor, system memory.
fn pc_line(pc: &pc::Pc) -> String {
    let mut parts = Vec::new();
    if !pc.gpu.is_empty() {
        parts.push(if pc.vram_mb > 0 {
            format!("{} {} GB", pc.gpu, pc.vram_gb())
        } else {
            pc.gpu.clone()
        });
    }
    if !pc.cpu.is_empty() {
        parts.push(pc.cpu.clone());
    } else if pc.threads > 0 {
        parts.push(format!("{} threads", pc.threads));
    }
    if pc.ram_gb > 0 {
        parts.push(format!("{} GB RAM", pc.ram_gb));
    }
    parts.join("  ·  ")
}

impl eframe::App for App {
    fn ui(&mut self, root_ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root_ui.ctx().clone();
        let ctx = &ctx;
        if let Some(code) = self.game.as_mut().and_then(launch::Running::poll) {
            self.game = None;
            self.started = None;
            self.session = logs::last_session(&self.root);
            // A start that built every listed pipeline leaves them ready.
            if let Some(fingerprint) = self.play_fingerprint.take()
                && prepare::log_says_built(&self.root.join("logs").join("play.log"))
            {
                prepare::mark_ready(&self.root, &fingerprint);
            }
            self.load_game_settings();
            self.shaders = None;
            self.note = if code == 0 {
                "The game closed.".to_owned()
            } else {
                format!("The game ended with code {code}. See logs\\play.log.")
            };
        }
        if let Some(code) = self.preparing.as_mut().and_then(|p| {
            p.run
                .poll()
                .map(|code| (code, p.fingerprint.clone(), p.began.elapsed()))
        }) {
            let (code, fingerprint, took) = code;
            self.preparing = None;
            self.shaders = None;
            let _ = std::fs::remove_file(prepare::progress_file(&self.root));
            self.note = if code == 0 {
                prepare::mark_ready(&self.root, &fingerprint);
                format!(
                    "Shaders prepared in {}: the game starts without building them.",
                    prepare::minutes(took)
                )
            } else {
                format!(
                    "Preparing stopped (code {code}). The shaders made so far are kept. See logs\\prepare.log."
                )
            };
        }
        if self.game.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        if self.preparing.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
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
                        Tab::PcCheck => self.pc_tab(ui, ctx),
                        Tab::Graphics => self.graphics_tab(ui),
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
