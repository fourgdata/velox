//! Velox launcher: set up the PC and the game folder, choose settings, and
//! start the game. It lives in the Velox folder, beside `bin\`.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod builds;
mod config;
mod controls;
mod launch;
mod logs;
mod setup;

use config::{Console, Cores, DENSITIES, Overlay, RESOLUTIONS, Settings};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Play,
    Settings,
    Setup,
    Builds,
    About,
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
    session: Option<logs::Session>,
    builds: Vec<builds::Build>,
    installed: Option<String>,
    gpu_pref: bool,
    custom_budget: u32,
    job: Arc<Mutex<Job>>,
}

impl App {
    fn new(root: PathBuf) -> App {
        let settings = config::load(&root);
        let mut app = App {
            tab: Tab::Play,
            saved: settings.clone(),
            custom_budget: settings.stream_budget_mb.unwrap_or(3000),
            settings,
            game_dir: config::game_dir(&root),
            note: String::new(),
            game: None,
            session: logs::last_session(&root),
            builds: Vec::new(),
            installed: None,
            gpu_pref: false,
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
                self.note = "The game is starting. The first start after an update compiles shaders (30 to 60 minutes).".to_owned();
            }
            Err(e) => self.note = e,
        }
    }

    fn play_tab(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label("Console:");
            ui.selectable_value(
                &mut self.settings.console,
                Console::SeriesS,
                "Xbox Series S (8 to 12 GB cards)",
            );
            ui.selectable_value(
                &mut self.settings.console,
                Console::SeriesX,
                "Xbox Series X (16 GB and up)",
            );
        });
        ui.checkbox(&mut self.settings.intro, "Play the intro video");
        ui.add_space(12.0);

        let ready = self.game_dir.is_some() && launch::engine(&self.root).is_some();
        let running = self.game.is_some();
        let label = if running { "Running..." } else { "PLAY" };
        let button = egui::Button::new(egui::RichText::new(label).size(28.0).strong())
            .min_size(egui::vec2(220.0, 64.0));
        if ui.add_enabled(ready && !running, button).clicked() {
            self.play();
        }
        if !ready {
            ui.colored_label(
                egui::Color32::from_rgb(230, 160, 60),
                "Finish the Setup tab first (game folder and an installed build).",
            );
        }
        if running
            && ui.button("Stop the game").clicked()
            && let Some(run) = &mut self.game
        {
            let _ = run.child.kill();
        }

        ui.add_space(16.0);
        ui.separator();
        ui.heading("Last session");
        match &self.session {
            Some(s) if s.average().is_some() => {
                ui.label(format!(
                    "{:.1} fps on average in the world over {} minutes (lowest minute {:.1}, best {:.1}).",
                    s.average().unwrap_or_default(),
                    s.minutes.len(),
                    s.lowest().unwrap_or_default(),
                    s.highest().unwrap_or_default()
                ));
                if let Some(b) = &s.build {
                    ui.small(format!("Engine: {b}"));
                }
            }
            Some(_) => {
                ui.label("No minute in the world was recorded yet.");
            }
            None => {
                ui.label("No session yet.");
            }
        }
        ui.horizontal(|ui| {
            if ui.button("Open the logs folder").clicked() {
                let _ = launch::open(&self.root.join("logs"));
            }
            if ui.button("Open the Velox folder").clicked() {
                let _ = launch::open(&self.root);
            }
        });
    }

    fn settings_tab(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        egui::Grid::new("settings")
            .num_columns(2)
            .spacing([16.0, 10.0])
            .show(ui, |ui| {
                ui.label("Frame rate cap");
                ui.horizontal(|ui| {
                    for fps in [30, 40, 60] {
                        ui.selectable_value(&mut s.frame_rate, fps, format!("{fps}"));
                    }
                });
                ui.end_row();

                ui.label("Streaming budget");
                ui.horizontal(|ui| {
                    let mut auto = s.stream_budget_mb.is_none();
                    if ui
                        .radio_value(&mut auto, true, "Automatic (best for most cards)")
                        .clicked()
                    {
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
                });
                ui.end_row();

                ui.label("Performance panel");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut s.overlay, Overlay::Off, "Off");
                    ui.selectable_value(&mut s.overlay, Overlay::Small, "Small");
                    ui.selectable_value(&mut s.overlay, Overlay::Medium, "Detailed");
                    ui.weak("(F9 in game)");
                });
                ui.end_row();

                ui.label("Render scale");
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

                ui.label("Output resolution");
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
                            ui.selectable_value(&mut s.resolution, Some(value.to_owned()), label);
                        }
                    });
                ui.end_row();

                ui.label("CPU cores for the game");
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

                for (label, id, value) in [
                    ("Crowd density", "crowd", &mut s.crowd),
                    ("Traffic density", "traffic", &mut s.traffic),
                ] {
                    ui.label(label);
                    ui.horizontal(|ui| {
                        let shown = value
                            .map_or_else(|| "Game setting (F10)".to_owned(), |n| format!("{n}%"));
                        egui::ComboBox::from_id_salt(id)
                            .selected_text(shown)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(value, None, "Game setting (F10)");
                                for n in DENSITIES {
                                    ui.selectable_value(value, Some(n), format!("{n}%"));
                                }
                            });
                        ui.weak("Lower is easier on the CPU in busy streets");
                    });
                    ui.end_row();
                }

                ui.label("HDR output");
                ui.checkbox(&mut s.hdr, "HDR10");
                ui.end_row();

                ui.label("Discord");
                ui.checkbox(&mut s.discord, "Show \"Playing Velox\" on my profile")
                    .on_hover_text("Discord must be open on this PC. Shows the console, the frame rate and the time played.");
                ui.end_row();
            });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let changed = self.settings != self.saved;
            if ui.add_enabled(changed, egui::Button::new("Save")).clicked() {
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
        });
        ui.add_space(8.0);
        ui.weak("Upscaler, frame generation and Reflex are set in the game's own menu (F10).");
    }

    fn setup_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let busy = self.busy();
        ui.heading("1. Game folder");
        ui.horizontal(|ui| {
            match &self.game_dir {
                Some(d) if Path::new(d).join(config::GAME_EXE).is_file() => {
                    ui.colored_label(egui::Color32::from_rgb(90, 200, 120), "Found:");
                    ui.label(d);
                }
                Some(d) => {
                    ui.colored_label(egui::Color32::from_rgb(230, 90, 80), "Missing:");
                    ui.label(d);
                }
                None => {
                    ui.label("Not chosen yet.");
                }
            }
            if ui.button("Choose...").clicked()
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
        ui.add_space(10.0);
        ui.heading("2. Graphics card");
        ui.horizontal(|ui| {
            if self.gpu_pref {
                ui.colored_label(
                    egui::Color32::from_rgb(90, 200, 120),
                    "Velox runs on the high-performance GPU.",
                );
            } else {
                ui.label("Laptops: make Windows run Velox on the NVIDIA card.");
                if ui
                    .add_enabled(engine.is_some(), egui::Button::new("Set high performance"))
                    .clicked()
                    && let Some(e) = &engine
                {
                    self.note = match setup::set_gpu_preference(e) {
                        Ok(()) => "Windows now runs Velox on the high-performance GPU.".to_owned(),
                        Err(err) => err,
                    };
                    self.gpu_pref = setup::gpu_preference_set(e);
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("NVIDIA shader heap (prevents a common crash; asks for administrator):");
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

        ui.add_space(10.0);
        ui.heading("3. Optional");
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
            ui.weak("(saves a few percent of CPU while shaders compile)");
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
    }

    fn builds_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let busy = self.busy();
        let running = self.game.is_some();
        ui.label(format!(
            "Installed engine: {}",
            self.installed.as_deref().unwrap_or("none")
        ));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new("Check for updates"))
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
        ui.add_space(8.0);
        ui.heading("Builds on this PC");
        if self.builds.is_empty() {
            ui.label("None yet. Use Check for updates.");
        }
        let mut install: Option<builds::Build> = None;
        egui::Grid::new("builds")
            .num_columns(3)
            .spacing([16.0, 6.0])
            .show(ui, |ui| {
                for b in &self.builds {
                    ui.label(&b.name);
                    ui.weak(if b.profiling() {
                        "profiling (for measuring, slower)"
                    } else {
                        "normal"
                    });
                    let current = self.installed.as_deref() == Some(b.name.as_str());
                    if current {
                        ui.colored_label(egui::Color32::from_rgb(90, 200, 120), "installed");
                    } else if ui
                        .add_enabled(!busy && !running, egui::Button::new("Use this one"))
                        .clicked()
                    {
                        install = Some(b.clone());
                    }
                    ui.end_row();
                }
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
            ui.add_space(8.0);
            ui.label("Profiling build installed: start the game, get into the world, then record 90 seconds.");
            if ui.button("Record a profile").clicked() {
                let _ = launch::hidden(
                    std::process::Command::new("cmd.exe")
                        .args(["/c", "start", ""])
                        .arg(&profile),
                )
                .spawn();
            }
        }

        let older = builds::older_files(&self.root);
        if !older.is_empty() {
            ui.add_space(12.0);
            ui.separator();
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
        }
    }

    fn about_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("Velox {VERSION}"));
        ui.label("Runs your own copy of an Xbox Series game on Windows.");
        ui.label(
            "Made for NVIDIA GeForce RTX cards, tuned for Intel CPUs first (AMD CPUs work too).",
        );
        ui.add_space(8.0);
        ui.label("Velox is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License, version 3 or later. It comes with ABSOLUTELY NO WARRANTY.");
        ui.hyperlink_to(
            "Source code and credits: github.com/fourgdata/velox",
            "https://github.com/fourgdata/velox",
        );
        ui.add_space(8.0);
        ui.small(format!("Velox folder: {}", self.root.display()));
    }
}

impl eframe::App for App {
    fn ui(&mut self, root_ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root_ui.ctx().clone();
        let ctx = &ctx;
        if let Some(code) = self.game.as_mut().and_then(launch::Running::poll) {
            self.game = None;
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
        egui::Panel::top("tabs").show(root_ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading(egui::RichText::new("VELOX").strong());
                ui.add_space(16.0);
                for (tab, name) in [
                    (Tab::Play, "Play"),
                    (Tab::Settings, "Settings"),
                    (Tab::Setup, "Setup"),
                    (Tab::Builds, "Builds"),
                    (Tab::About, "About"),
                ] {
                    ui.selectable_value(&mut self.tab, tab, name);
                }
            });
            ui.add_space(4.0);
        });
        egui::Panel::bottom("status").show(root_ui, |ui| {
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
                } else {
                    ui.label(job.1);
                }
            });
        });
        egui::CentralPanel::default().show(root_ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                Tab::Play => self.play_tab(ui),
                Tab::Settings => self.settings_tab(ui),
                Tab::Setup => self.setup_tab(ui, ctx),
                Tab::Builds => self.builds_tab(ui, ctx),
                Tab::About => self.about_tab(ui),
            });
        });
    }
}

fn main() -> eframe::Result {
    let root = find_root();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Velox")
            .with_inner_size([760.0, 600.0])
            .with_min_inner_size([620.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Velox",
        options,
        Box::new(move |_cc| Ok(Box::new(App::new(root)))),
    )
}
