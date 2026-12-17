//! Fervor launcher: set up the PC and the game folder, choose settings, add
//! mods, and start the game. It lives in the Fervor folder, beside `bin\`.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod builds;
mod config;
mod console;
mod controls;
mod fgpack;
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

/// The Fervor folder: the launcher's own, or its parent when the launcher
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Tab {
    Play,
    PcCheck,
    Graphics,
    Settings,
    Mods,
    Setup,
    Builds,
    Console,
    About,
}

const TABS: [(Tab, &str); 9] = [
    (Tab::Play, "Play"),
    (Tab::PcCheck, "PC check"),
    (Tab::Graphics, "Graphics"),
    (Tab::Settings, "Settings"),
    (Tab::Mods, "Mods"),
    (Tab::Setup, "Setup"),
    (Tab::Builds, "Builds"),
    (Tab::Console, "Console"),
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

/// The Console page's state: the log shown and how.
struct ConsoleView {
    filter: console::Filter,
    /// Keep the newest line in view.
    follow: bool,
    file: Option<PathBuf>,
    lines: Vec<console::Line>,
    read_at: Option<Instant>,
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
    console: ConsoleView,
    /// When the page shown was picked, for its fade-in.
    page_at: Instant,
}

impl App {
    fn new(root: PathBuf, ctx: &egui::Context) -> App {
        look::apply(ctx);
        let logo = look::logo().map(|icon| {
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            ctx.load_texture("fervor-logo", image, egui::TextureOptions::LINEAR)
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
            console: ConsoleView {
                filter: console::Filter::All,
                follow: true,
                file: None,
                lines: Vec::new(),
                read_at: None,
            },
            page_at: Instant::now(),
            root,
        };
        if !app.root.join("fervor.ini").is_file() {
            app.save();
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
                self.note = "Preparing shaders: the game runs hidden and stops by itself when they are done.".to_owned();
            }
            Err(e) => self.note = e,
        }
    }

    fn refresh_mods(&mut self) {
        self.mods = mods::list(&self.root);
        self.mod_files = mods::other_files(&self.root);
    }

    fn save(&mut self) {
        // Noted as saved either way, so a file that cannot be written is
        // not tried again on every frame; the next start still uses them.
        self.saved = self.settings.clone();
        self.note = match config::save(&self.root, &self.settings) {
            Ok(()) => "Settings saved.".to_owned(),
            Err(e) => format!("Could not save fervor.ini: {e}"),
        };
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
        let safe = if s.safe_mode || launch::safe_mode_next(&self.root) {
            "  ·  Safe Mode"
        } else {
            ""
        };
        format!(
            "{console}  ·  {output}  ·  {} fps cap\nStreaming {stream}  ·  {mods}{safe}",
            s.frame_rate
        )
    }

    /// The page of the tab shown (all but Console, which scrolls itself).
    fn page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        match self.tab {
            Tab::Play => self.play_tab(ui),
            Tab::PcCheck => self.pc_tab(ui, ctx),
            Tab::Graphics => self.graphics_tab(ui),
            Tab::Settings => self.settings_tab(ui),
            Tab::Mods => self.mods_tab(ui),
            Tab::Setup => self.setup_tab(ui, ctx),
            Tab::Builds => self.builds_tab(ui, ctx),
            Tab::Console => self.console_tab(ui),
            Tab::About => self.about_tab(ui),
        }
    }

    /// Shows `tab`, reading what it shows when it needs a fresh look.
    fn select(&mut self, tab: Tab) {
        if self.tab != tab {
            self.page_at = Instant::now();
        }
        self.tab = tab;
        match tab {
            Tab::Mods => self.refresh_mods(),
            Tab::Graphics if self.game_edits.is_empty() => self.load_game_settings(),
            Tab::Console => self.console.read_at = None,
            _ => {}
        }
    }

    /// The bar along the top: the logo, the pages as tabs, and the main
    /// actions (Prepare shaders and Play, or Stop while something runs).
    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            if let Some(logo) = &self.logo {
                ui.image((logo.id(), egui::vec2(30.0, 30.0)));
            }
            ui.label(
                RichText::new("FERVOR")
                    .font(egui::FontId::new(21.0, look::bold()))
                    .color(TEXT),
            );
            ui.label(
                RichText::new(format!("Launcher {VERSION}"))
                    .small()
                    .color(WEAK),
            );
        });
        ui.add_space(10.0);
        let ready = self.ready();
        let busy = self.engine_busy();
        let (shaders_ready, listed) = {
            let state = self.shader_state();
            (state.ready, state.listed)
        };
        let mut picked = None;
        let mut play = false;
        let mut prepare = false;
        let mut stop_game = false;
        let mut stop_prepare = false;
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            let labels: Vec<String> = TABS
                .iter()
                .map(|(tab, name)| {
                    if *tab == Tab::Mods && self.settings.mods && self.mods_on() > 0 {
                        format!("{name} {}", self.mods_on())
                    } else {
                        (*name).to_owned()
                    }
                })
                .collect();
            let shown = TABS.iter().position(|(t, _)| *t == self.tab).unwrap_or(0);
            if let Some(i) = look::tabs(ui, "pages", &labels, shown) {
                picked = Some(TABS[i].0);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(16.0);
                ui.spacing_mut().item_spacing.x = 8.0;
                if self.game.is_some() {
                    stop_game = ui
                        .add(look::outlined("Stop the game").min_size(egui::vec2(0.0, 32.0)))
                        .clicked();
                } else if self.preparing.is_some() {
                    stop_prepare = ui
                        .add(look::outlined("Stop preparing").min_size(egui::vec2(0.0, 32.0)))
                        .clicked();
                } else {
                    play = look::glowing(ui, |ui| {
                        ui.add_enabled(
                            ready && !busy,
                            look::primary("PLAY", 15.5).min_size(egui::vec2(104.0, 32.0)),
                        )
                    })
                    .on_disabled_hover_text("Finish the Setup tab first.")
                    .clicked();
                    if listed && !shaders_ready {
                        prepare = ui
                            .add_enabled(
                                ready && !busy,
                                egui::Button::new("Prepare shaders")
                                    .min_size(egui::vec2(0.0, 32.0)),
                            )
                            .on_hover_text(
                                "Builds the game's shaders now, so it starts straight away.",
                            )
                            .clicked();
                    }
                }
            });
        });
        ui.add_space(10.0);
        let bar = ui.max_rect();
        if self.preparing.is_some() {
            // A thin bar along the bottom edge while the shaders are made.
            let fraction = prepare::Progress::read(&self.root)
                .unwrap_or_default()
                .fraction();
            let fraction = ui.ctx().animate_value_with_time(
                ui.scope_id().with("prepare-strip"),
                fraction,
                0.45,
            );
            let strip = egui::Rect::from_min_max(
                egui::pos2(bar.left(), bar.bottom() - 3.0),
                bar.right_bottom(),
            );
            look::progress_in(ui.painter(), strip, fraction, ui.input(|i| i.time));
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        } else {
            look::accent_line(ui.painter(), bar.left(), bar.right(), bar.bottom() - 0.5);
        }
        if let Some(tab) = picked {
            self.select(tab);
        }
        if play {
            self.play();
        }
        if prepare {
            self.start_prepare();
        }
        if stop_game && let Some(run) = &mut self.game {
            run.stop(&self.root);
        }
        if stop_prepare && let Some(p) = &mut self.preparing {
            p.run.stop(&self.root);
        }
    }

    /// The bar along the bottom: what Fervor is doing, the last message,
    /// and the launcher's and engine's versions.
    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let job = self
            .job
            .lock()
            .map(|j| (j.running, j.status.clone()))
            .unwrap_or_default();
        let (color, state) = if let Some(started) = self.started
            && self.game.is_some()
        {
            let secs = started.elapsed().as_secs();
            (GOOD, format!("Game running {}:{:02}", secs / 60, secs % 60))
        } else if self.preparing.is_some() {
            let progress = prepare::Progress::read(&self.root).unwrap_or_default();
            (
                WARN,
                format!("Preparing shaders {:.0}%", progress.fraction() * 100.0),
            )
        } else if self.ready() {
            (GOOD, "Ready".to_owned())
        } else {
            (WARN, "Setup needed".to_owned())
        };
        let message = if !self.note.is_empty() && !job.0 {
            self.note.clone()
        } else {
            job.1
        };
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut versions = format!("Fervor {VERSION}");
                if let Some(engine) = &self.installed {
                    versions.push_str(&format!(
                        "  ·  engine {}",
                        engine.split(" (").next().unwrap_or(engine)
                    ));
                }
                ui.label(RichText::new(versions).small().color(WEAK));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    look::chip_pulsing(ui, color, &state, self.preparing.is_some());
                    if job.0 {
                        ui.spinner();
                    }
                    if !message.is_empty() {
                        ui.add(
                            egui::Label::new(RichText::new(message).small().color(WEAK)).truncate(),
                        );
                    }
                });
            });
        });
    }

    /// The engine's log as it is written, with filters.
    fn console_tab(&mut self, ui: &mut egui::Ui) {
        let running_log = self
            .game
            .as_ref()
            .or(self.preparing.as_ref().map(|p| &p.run))
            .map(|r| r.log().to_path_buf());
        let due = self
            .console
            .read_at
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        if due {
            self.console.file = console::log_file(&self.root, running_log.as_deref());
            self.console.lines = self
                .console
                .file
                .as_deref()
                .map(console::read)
                .unwrap_or_default();
            self.console.read_at = Some(Instant::now());
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        let about = match &self.console.file {
            Some(f) => format!(
                "{}  ·  {} lines{}",
                f.file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                self.console.lines.len(),
                if running_log.is_some() {
                    "  ·  live"
                } else {
                    ""
                }
            ),
            None => "No log yet: the game writes logs\\play.log when it starts.".to_owned(),
        };
        look::title(ui, "Console", &about);
        let filter = self.console.filter;
        let shown: Vec<&console::Line> = self
            .console
            .lines
            .iter()
            .filter(|l| l.shown(filter))
            .collect();
        let mut copy = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let labels: Vec<String> = console::FILTERS
                .iter()
                .map(|(f, name)| {
                    let count = self.console.lines.iter().filter(|l| l.shown(*f)).count();
                    format!("{name}  {count}")
                })
                .collect();
            let at = console::FILTERS
                .iter()
                .position(|(f, _)| *f == filter)
                .unwrap_or(0);
            if let Some(i) = look::tabs(ui, "console-filters", &labels, at) {
                self.console.filter = console::FILTERS[i].0;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if ui.button("Open logs folder").clicked() {
                    let _ = launch::open(&self.root.join("logs"));
                }
                copy = ui
                    .add_enabled(!shown.is_empty(), egui::Button::new("Copy"))
                    .on_hover_text("Copies the lines shown")
                    .clicked();
                look::switch(ui, &mut self.console.follow);
                ui.label(RichText::new("Auto-scroll").color(WEAK));
            });
        });
        if copy {
            let text: Vec<String> = shown
                .iter()
                .map(|l| {
                    if l.time.is_empty() {
                        l.text.clone()
                    } else {
                        format!("{} {:5} {}", l.time, level_word(l.level), l.text)
                    }
                })
                .collect();
            ui.ctx().copy_text(text.join("\n"));
            self.note = format!("Copied {} lines.", text.len());
        }
        ui.add_space(6.0);
        let row_h = 18.0;
        egui::Frame::new()
            .fill(look::CARD)
            .stroke(egui::Stroke::new(1.0, look::LINE))
            .corner_radius(4)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                let height = (ui.available_height() - 18.0).max(200.0);
                let mut area = egui::ScrollArea::both()
                    .id_salt("console-lines")
                    .auto_shrink([false, false])
                    .max_height(height);
                if self.console.follow {
                    area = area.stick_to_bottom(true);
                }
                area.show_rows(ui, row_h, shown.len(), |ui, range| {
                    for line in &shown[range] {
                        ui.horizontal(|ui| {
                            ui.set_height(row_h);
                            ui.spacing_mut().item_spacing.x = 12.0;
                            let mono = egui::FontId::monospace(12.5);
                            ui.label(
                                RichText::new(if line.time.is_empty() {
                                    "        "
                                } else {
                                    &line.time
                                })
                                .font(mono.clone())
                                .color(WEAK),
                            );
                            let (word, color) = match line.level {
                                console::Level::Plain => ("", WEAK),
                                console::Level::Info => ("INFO", look::WEAK),
                                console::Level::Warn => ("WARN", WARN),
                                console::Level::Error => ("ERROR", look::BAD),
                            };
                            ui.label(
                                RichText::new(format!("{word:5}"))
                                    .font(egui::FontId::new(12.5, look::bold()))
                                    .color(color),
                            );
                            let text_color = match line.level {
                                console::Level::Warn => WARN,
                                console::Level::Error => look::BAD,
                                _ => TEXT,
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&line.text).font(mono).color(text_color),
                                )
                                .extend(),
                            );
                        });
                    }
                });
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
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!running, |ui| look::switch(ui, &mut self.settings.intro));
                ui.label("Play the intro video");
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let label = if running { "RUNNING" } else { "PLAY" };
                let button = look::primary(label, 26.0).min_size(egui::vec2(220.0, 62.0));
                if look::glowing(ui, |ui| ui.add_enabled(ready && !busy && !running, button))
                    .clicked()
                {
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
                            run.stop(&self.root);
                        }
                    } else {
                        ui.label(RichText::new("Next start").small().color(WEAK));
                        ui.label(self.summary());
                    }
                });
            });
            self.safe_mode_box(ui, !running && !busy);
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
                if ui.button("Open the Fervor folder").clicked() {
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
                look::progress(ui, fraction, 12.0);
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
                RichText::new("Prepare them now so the game starts straight away: 20 to 30 minutes after an update, a minute or two when little changed. Nothing of the game shows while they are made: the progress is here.")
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
            p.run.stop(&self.root);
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
            "What this PC is, and the settings Fervor recommends for it before you start the game.",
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
            ui.add_space(8.0);
            for row in &rows {
                let key = row.pick.key;
                let place = match row.pick.place {
                    pc::Place::Launcher => "Settings tab",
                    pc::Place::Game => "Graphics tab, F10 in game",
                };
                ui.push_id(key, |ui| {
                    look::row(ui, row.pick.name, row.pick.why, |ui| {
                        if row.differs {
                            let mut on = !self.pc_skip.contains(key);
                            if look::switch(ui, &mut on)
                                .on_hover_text("Change it when you apply")
                                .changed()
                            {
                                if on {
                                    self.pc_skip.remove(key);
                                } else {
                                    self.pc_skip.insert(key);
                                }
                            }
                        } else {
                            let (rect, _) = ui
                                .allocate_exact_size(egui::vec2(40.0, 22.0), egui::Sense::hover());
                            ui.painter().circle_filled(rect.center(), 4.5, GOOD);
                        }
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(&row.pick.value)
                                .font(egui::FontId::new(14.0, look::bold()))
                                .color(if row.differs { TEXT } else { GOOD }),
                        )
                        .on_hover_text(place);
                        if row.differs {
                            ui.label(RichText::new(format!("{}  →", row.now)).color(WEAK));
                        }
                    });
                });
            }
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
                        RichText::new("Switch off what you want to keep as it is.")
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
    /// to `fervor.ini`, the game's to its `settings.ini`.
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
            problems.push(format!("fervor.ini: {e}"));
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
            ui.label(RichText::new("Find").color(WEAK));
            ui.add(
                egui::TextEdit::singleline(&mut self.graphics_filter)
                    .hint_text("shadow, water, fov...")
                    .desired_width(220.0),
            );
            if !self.graphics_filter.is_empty() && ui.button("Clear").clicked() {
                self.graphics_filter.clear();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
            });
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
            ui.add_space(10.0);
            let open = section.name != "layer" || !filter.is_empty();
            egui::CollapsingHeader::new(
                RichText::new(section.title().to_uppercase())
                    .font(egui::FontId::new(13.0, look::bold()))
                    .color(look::RED_LIGHT),
            )
            .id_salt(&section.name)
            .default_open(open)
            .open((!filter.is_empty()).then_some(true))
            .show_unindented(ui, |ui| {
                if !section.about.is_empty() {
                    ui.label(RichText::new(&section.about).small().color(WEAK));
                    ui.add_space(4.0);
                }
                for option in shown {
                    let when = if option.at_next_start() {
                        "Next start."
                    } else {
                        "Live in game."
                    };
                    let about = if option.about.is_empty() {
                        when.to_owned()
                    } else {
                        format!("{}  {when}", option.about)
                    };
                    let locked = option
                        .env
                        .as_deref()
                        .and_then(|name| launch::variable(&vars, name).map(|v| (name, v)));
                    ui.push_id(("opt", &option.key), |ui| {
                        look::row(ui, &option.title, &about, |ui| {
                            if let Some((name, value)) = locked {
                                ui.label(RichText::new(value).color(TEXT));
                                let from = if launcher_names.contains(&name) {
                                    "set on the Settings tab:"
                                } else {
                                    "set in extra.env:"
                                };
                                ui.label(RichText::new(from).small().color(WEAK))
                                    .on_hover_text(format!("{name} wins over this option."));
                                return;
                            }
                            let saved = option.value.clone();
                            let mut value = edits
                                .get(&option.key)
                                .cloned()
                                .unwrap_or_else(|| saved.clone());
                            let switchlike = option.values == ["default", "off", "on"]
                                && option.values.contains(&saved);
                            ui.add_enabled_ui(!busy, |ui| {
                                if switchlike {
                                    look::segmented(
                                        ui,
                                        &mut value,
                                        &[
                                            ("default".to_owned(), "Default"),
                                            ("off".to_owned(), "Off"),
                                            ("on".to_owned(), "On"),
                                        ],
                                    );
                                } else {
                                    egui::ComboBox::from_id_salt("value")
                                        .selected_text(RichText::new(&value).color(
                                            if value != saved {
                                                look::RED_LIGHT
                                            } else {
                                                TEXT
                                            },
                                        ))
                                        .width(190.0)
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
                                        });
                                }
                            });
                            if value == saved {
                                edits.remove(&option.key);
                            } else {
                                ui.label(RichText::new("changed").small().color(look::RED_LIGHT))
                                    .on_hover_text(format!("Saved now: {saved}"));
                                edits.insert(option.key.clone(), value);
                            }
                        });
                    });
                }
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
            "Saved as you change them and used at the next start. Upscaler, frame generation and the game's own options are on the Graphics tab.",
        );
        let s = &mut self.settings;
        look::group(ui, "Display");
        look::row(
            ui,
            "Output resolution",
            "The size of the picture sent to the screen. Game setting keeps the game's own.",
            |ui| {
                let shown = s
                    .resolution
                    .as_deref()
                    .and_then(|r| RESOLUTIONS.iter().find(|(v, _)| *v == r).map(|(_, l)| *l))
                    .unwrap_or("Game setting");
                egui::ComboBox::from_id_salt("resolution")
                    .selected_text(shown)
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut s.resolution, None, "Game setting");
                        for (value, label) in RESOLUTIONS {
                            ui.selectable_value(&mut s.resolution, Some(value.to_owned()), label);
                        }
                    });
            },
        );
        look::row(
            ui,
            "Render scale",
            "The share of the output the game draws before upscaling. Game setting follows its menu (F10).",
            |ui| {
                if let Some(f) = &mut s.render_scale {
                    ui.add(egui::Slider::new(f, 0.33..=1.0).fixed_decimals(2));
                }
                let mut custom = s.render_scale.is_some();
                if look::segmented(
                    ui,
                    &mut custom,
                    &[(false, "Game setting"), (true, "Override")],
                )
                .changed()
                {
                    s.render_scale = custom.then_some(0.5);
                }
            },
        );
        look::row(
            ui,
            "Performance panel",
            "The frame rate panel in game. F9 shows or hides it.",
            |ui| {
                look::segmented(
                    ui,
                    &mut s.overlay,
                    &[
                        (Overlay::Off, "Off"),
                        (Overlay::Small, "Small"),
                        (Overlay::Medium, "Detailed"),
                    ],
                );
            },
        );
        look::row(
            ui,
            "HDR output",
            "HDR10, for HDR screens with HDR turned on in Windows.",
            |ui| look::switch(ui, &mut s.hdr),
        );

        look::group(ui, "Performance");
        look::row(
            ui,
            "Frame rate cap",
            "The most frames a second the game runs at.",
            |ui| {
                look::segmented(
                    ui,
                    &mut s.frame_rate,
                    &[(30, "30 fps"), (40, "40 fps"), (60, "60 fps")],
                );
            },
        );
        let custom_budget = &mut self.custom_budget;
        look::row(
            ui,
            "Streaming budget",
            "Card memory for the game's textures. On Series S, 4000 MB keeps every texture sharp.",
            |ui| {
                if let Some(mb) = &mut s.stream_budget_mb {
                    ui.add(
                        egui::DragValue::new(mb)
                            .range(1000..=8000)
                            .speed(50)
                            .suffix(" MB"),
                    );
                    *custom_budget = *mb;
                }
                let mut fixed = s.stream_budget_mb.is_some();
                if look::segmented(ui, &mut fixed, &[(false, "Automatic"), (true, "Fixed")])
                    .changed()
                {
                    s.stream_budget_mb = fixed.then_some(*custom_budget);
                }
            },
        );
        look::row(
            ui,
            "CPU cores",
            match s.cores {
                Cores::Performance => {
                    "The game's threads stay on the performance cores. Best on Intel CPUs with E-cores."
                }
                Cores::All => {
                    "Windows may also use the efficiency cores: slower on Intel CPUs with E-cores."
                }
                Cores::Console => {
                    "One core for each of the console's cores, as the game places them."
                }
            },
            |ui| {
                let shown = match s.cores {
                    Cores::Performance => "Performance cores (default)",
                    Cores::All => "All cores",
                    Cores::Console => "Console layout",
                };
                egui::ComboBox::from_id_salt("cores")
                    .selected_text(shown)
                    .width(230.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut s.cores,
                            Cores::Performance,
                            "Performance cores (default)",
                        );
                        ui.selectable_value(&mut s.cores, Cores::All, "All cores");
                        ui.selectable_value(&mut s.cores, Cores::Console, "Console layout");
                    });
            },
        );

        look::group(ui, "World");
        for (label, id, value) in [
            ("Crowd density", "crowd", &mut s.crowd),
            ("Traffic density", "traffic", &mut s.traffic),
        ] {
            look::row(
                ui,
                label,
                "Lower is easier on the CPU in busy streets. Game setting follows its menu (F10).",
                |ui| {
                    let shown =
                        value.map_or_else(|| "Game setting".to_owned(), |n| format!("{n}%"));
                    egui::ComboBox::from_id_salt(id)
                        .selected_text(shown)
                        .width(190.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(value, None, "Game setting");
                            for n in DENSITIES {
                                ui.selectable_value(value, Some(n), format!("{n}%"));
                            }
                        });
                },
            );
        }

        look::group(ui, "Extras");
        look::row(
            ui,
            "Intro video",
            "Plays the game's intro films at the start.",
            |ui| look::switch(ui, &mut s.intro),
        );
        look::row(
            ui,
            "Discord status",
            "Shows \"Playing Fervor\" on your Discord profile, with the console, the frame rate and the time played. Discord must be open on this PC.",
            |ui| look::switch(ui, &mut s.discord),
        );
        look::row(
            ui,
            "Mods",
            "Loads the mods in the mods folder (Mods tab) when the game starts.",
            |ui| look::switch(ui, &mut s.mods),
        );
        ui.add_space(10.0);
        if ui.button("Reset to defaults").clicked() {
            self.settings = Settings {
                console: self.settings.console,
                ..Settings::default()
            };
        }
    }

    /// The Play page's "Start in Safe Mode" box. Ticked while the setting
    /// is on, and by itself when the last game did not close normally (the
    /// crash marker makes the next start a Safe Mode one); unticking it
    /// then also removes the marker. Saved at once, as the Mods switch is.
    fn safe_mode_box(&mut self, ui: &mut egui::Ui, enabled: bool) {
        let marker = launch::safe_mode_next(&self.root);
        let mut on = self.settings.safe_mode || marker;
        ui.add_space(8.0);
        let changed = ui
            .add_enabled(enabled, egui::Checkbox::new(&mut on, "Start in Safe Mode"))
            .changed();
        if changed {
            self.settings.safe_mode = on;
            self.saved.safe_mode = on;
            let removed = if on || !marker {
                Ok(())
            } else {
                launch::skip_safe_mode(&self.root)
            };
            self.note = match (config::save(&self.root, &self.saved), removed) {
                (Err(e), _) => format!("Could not save fervor.ini: {e}"),
                (_, Err(e)) => format!("Could not remove the crash marker: {e}"),
                _ if on => "Every start is in Safe Mode until you untick the box.".to_owned(),
                _ => "The next start is a normal one.".to_owned(),
            };
        }
        let marker = launch::safe_mode_next(&self.root);
        let (text, color) = if marker && !self.settings.safe_mode {
            (
                "Ticked by itself: the game did not close normally last time, so the next start is in Safe Mode. Untick it to start normally.",
                WARN,
            )
        } else if self.settings.safe_mode {
            (
                "Every start until you untick it: no mods, no frame generation, windowed. Shaders, budgets and console stay as they are.",
                WARN,
            )
        } else {
            (
                "For when the game will not start or keeps crashing: no mods, no frame generation, windowed.",
                WEAK,
            )
        };
        ui.label(RichText::new(text).small().color(color));
    }

    /// Says when the next start is in Safe Mode (the last game did not close
    /// normally, or the Play page's box is ticked), and lets the player
    /// start normally instead.
    fn safe_mode_note(&mut self, ui: &mut egui::Ui) {
        if self.settings.safe_mode {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    WARN,
                    "Start in Safe Mode is ticked on the Play page, so mods do not load.",
                );
                if ui.button("Untick it").clicked() {
                    self.settings.safe_mode = false;
                    self.saved.safe_mode = false;
                    self.note = match config::save(&self.root, &self.saved) {
                        Ok(()) => "Safe Mode is off for the next start.".to_owned(),
                        Err(e) => format!("Could not save fervor.ini: {e}"),
                    };
                }
            });
            return;
        }
        if !launch::safe_mode_next(&self.root) {
            return;
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                WARN,
                "The game did not close normally last time, so the next start is in Safe Mode: no mods, no frame generation, windowed.",
            );
            if ui.button("Start normally").clicked() {
                self.note = match launch::skip_safe_mode(&self.root) {
                    Ok(()) => "The next start is a normal one.".to_owned(),
                    Err(e) => format!("Could not remove the crash marker: {e}"),
                };
            }
        });
    }

    fn mods_tab(&mut self, ui: &mut egui::Ui) {
        look::title(
            ui,
            "Mods",
            "Fervor comes without mods. Download the mods you want yourself, then add them here.",
        );
        let running = self.engine_busy();
        look::card(ui, |ui| {
            look::section(ui, "Mods folder");
            if !running && self.settings.mods {
                self.safe_mode_note(ui);
                ui.add_space(4.0);
            }
            let mut load = self.settings.mods;
            if look::row(
                ui,
                "Load mods",
                "Loads the mods below when the game starts.",
                |ui| look::switch(ui, &mut load),
            )
            .changed()
            {
                self.settings.mods = load;
                self.saved.mods = load;
                if let Err(e) = config::save(&self.root, &self.saved) {
                    self.note = format!("Could not save fervor.ini: {e}");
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
                                    ui.add_enabled_ui(!running, |ui| look::switch(ui, &mut on))
                                        .inner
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
                "After a crash, the next start is in Safe Mode, without mods (stopping the game here is not a crash).",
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
                    look::chip(ui, GOOD, "Fervor runs on the high-performance GPU");
                } else {
                    ui.label("Laptops: make Windows run Fervor on the NVIDIA card.");
                    if ui
                        .add_enabled(engine.is_some(), egui::Button::new("Set high performance"))
                        .clicked()
                        && let Some(e) = &engine
                    {
                        self.note = match setup::set_gpu_preference(e) {
                            Ok(()) => {
                                "Windows now runs Fervor on the high-performance GPU.".to_owned()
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

        self.fgpack_card(ui, ctx, busy);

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
            if ui.button("Put a Fervor shortcut on the desktop").clicked() {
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

    /// MFG Unlocker and Streamline for RTX 20 and 30 cards (`fgpack`):
    /// downloaded from their authors on request, never shipped. RTX 40 and
    /// 50 cards see the card only when the files are there.
    fn fgpack_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, busy: bool) {
        let installed = fgpack::installed(&self.root);
        let partly = !installed && fgpack::any_installed(&self.root);
        let card = self.detected_pc().and_then(Result::ok);
        let newer = card.as_ref().is_some_and(pc::Pc::rtx_40_or_50);
        let older = card.as_ref().is_some_and(pc::Pc::rtx_20_or_30);
        if newer && !installed && !partly {
            return;
        }
        let running = self.engine_busy();
        look::card(ui, |ui| {
            look::section(ui, "Frame generation on RTX 20 and 30 cards");
            ui.label(
                "DLSS frame generation is made for RTX 40 and 50 cards. MFG Unlocker, with NVIDIA's Streamline, can bring it to RTX 20 and 30 cards (experimental). Fervor's own generator, MVFG (F10 > Frame generator), works on any card without it.",
            );
            if newer {
                ui.colored_label(
                    WARN,
                    "This card does not need it: frame generation is built in. Remove it if DLSS frame generation stopped working.",
                );
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if installed {
                    look::chip(ui, GOOD, "Installed");
                } else if partly {
                    look::chip(ui, WARN, "Partly installed");
                }
                if !installed {
                    let mb: u64 = fgpack::PARTS.iter().map(|p| p.mb).sum();
                    let label = format!("Download and install (about {mb} MB)");
                    if ui
                        .add_enabled(!busy && !running && !newer, look::primary(&label, 15.0))
                        .clicked()
                    {
                        let root = self.root.clone();
                        self.spawn(ctx, "Downloading...", move |status| {
                            fgpack::install(&root, status)
                        });
                    }
                }
                if (installed || partly)
                    && ui
                        .add_enabled(!busy && !running, egui::Button::new("Remove"))
                        .clicked()
                {
                    self.note = fgpack::remove(&self.root).unwrap_or_else(|e| e);
                }
            });
            if !older && !newer && !installed {
                ui.label(
                    RichText::new("For GeForce RTX 20 and 30 cards only.")
                        .small()
                        .color(WEAK),
                );
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Downloaded from:").small().color(WEAK));
                for part in &fgpack::PARTS {
                    ui.hyperlink_to(RichText::new(part.name).small(), part.home);
                }
            });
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
    }

    fn about_tab(&mut self, ui: &mut egui::Ui) {
        look::title(ui, &format!("Fervor {VERSION}"), "");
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
                        "Source code and credits: github.com/fervorlabs/fervor",
                        "https://github.com/fervorlabs/fervor",
                    );
                });
            });
        });
        look::card(ui, |ui| {
            look::section(ui, "License");
            ui.label("Fervor is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License, version 3 or later. It comes with ABSOLUTELY NO WARRANTY.");
        });
        ui.label(
            RichText::new(format!("Fervor folder: {}", self.root.display()))
                .small()
                .color(WEAK),
        );
    }
}

/// This PC in one line: card and memory, processor, system memory.
fn level_word(level: console::Level) -> &'static str {
    match level {
        console::Level::Plain => "",
        console::Level::Info => "INFO",
        console::Level::Warn => "WARN",
        console::Level::Error => "ERROR",
    }
}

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

        egui::Panel::top("tabs")
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(look::SIDE))
            .show(root_ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(look::SIDE)
                    .inner_margin(egui::Margin::symmetric(16, 6)),
            )
            .show_separator_line(false)
            .show(root_ui, |ui| self.status_bar(ui));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(look::BG)
                    .inner_margin(egui::Margin::symmetric(28, 16)),
            )
            .show(root_ui, |ui| {
                // A new page fades in and rises into place.
                let t = self.page_at.elapsed().as_secs_f32() / 0.24;
                if t < 1.0 {
                    let e = look::ease_out(t);
                    ui.multiply_opacity(e);
                    ui.add_space((1.0 - e) * 14.0);
                    ctx.request_repaint();
                }
                if self.tab == Tab::Console {
                    self.console_tab(ui);
                    return;
                }
                // Each page keeps its own place; the margin keeps the rows'
                // controls clear of the scroll bar.
                egui::ScrollArea::vertical()
                    .id_salt(self.tab)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin {
                                right: 14,
                                ..Default::default()
                            })
                            .show(ui, |ui| self.page(ui, ctx));
                    });
            });

        // Settings are saved as they change, once a drag has ended.
        if self.settings != self.saved && !ctx.input(|i| i.pointer.any_down()) {
            self.save();
        }

        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if hovering {
            let screen = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("fervor-drop"),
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
        .with_title("Fervor")
        .with_inner_size([1120.0, 720.0])
        .with_min_inner_size([1000.0, 540.0])
        .with_drag_and_drop(true);
    if let Some(icon) = look::logo() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Fervor",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(root, &cc.egui_ctx)))),
    )
}
