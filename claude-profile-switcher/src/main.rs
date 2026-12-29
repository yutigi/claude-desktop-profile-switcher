//! Claude Desktop profile switcher.
//!
//! Each named profile uses its own Electron user-data folder.
//! `--launch <name>` opens a named profile and `--launch` opens the default.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;

use eframe::egui;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use sysinfo::{Pid, System};

use platform::{create_shortcut, launch, profiles_root, scan};

const REFRESH_EVERY: Duration = Duration::from_secs(2);

// ---------------------------------------------------------------- core logic

fn profile_dir(name: &str) -> PathBuf {
    profiles_root().join(name)
}

/// Any Unicode is allowed (Thai, CJK, emoji, `!@#$%&'` …); only what Windows
/// forbids in a folder name is rejected.
fn valid_name(name: &str) -> Result<(), &'static str> {
    const FORBIDDEN: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
        "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if name.is_empty() {
        return Err("Enter a profile name");
    }
    if name.chars().count() > 64 {
        return Err("Name is too long (max 64 characters)");
    }
    if name.chars().any(|c| c.is_control() || FORBIDDEN.contains(&c)) {
        return Err("Name cannot contain < > : \" / \\ | ? * or control characters");
    }
    if name.starts_with(char::is_whitespace) || name.ends_with(char::is_whitespace) || name.ends_with('.') {
        return Err("Name cannot start/end with a space or end with a dot");
    }
    if name.chars().all(|c| c == '.') {
        return Err("Name cannot be only dots");
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        return Err("That name is reserved by Windows");
    }
    Ok(())
}

fn list_profiles() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(profiles_root())
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|s| s.to_lowercase());
    v
}

#[derive(Default)]
struct RunState {
    default: Vec<Pid>,
    named: HashMap<String, Vec<Pid>>,
}

impl RunState {
    fn record(&mut self, pid: Pid, name: Option<&str>) {
        match name {
            Some(name) => self.named.entry(platform::profile_key(name)).or_default().push(pid),
            None => self.default.push(pid),
        }
    }

    fn pids(&self, name: Option<&str>) -> &[Pid] {
        match name {
            None => &self.default,
            Some(n) => self.named.get(&platform::profile_key(n)).map(|v| v.as_slice()).unwrap_or(&[]),
        }
    }
}

fn dir_size(p: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                match e.file_type() {
                    Ok(t) if t.is_dir() => stack.push(e.path()),
                    Ok(t) if t.is_file() => total += e.metadata().map(|m| m.len()).unwrap_or(0),
                    _ => {}
                }
            }
        }
    }
    total
}

fn human(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} KB", b / 1e3)
    }
}

// ---------------------------------------------------------------------- GUI

/// Add system fonts so egui can display profile names across scripts.
fn install_fallback_fonts(ctx: &egui::Context) {
    let (dir, candidates) = platform::fallback_fonts();
    let mut fonts = egui::FontDefinitions::default();
    for file in candidates {
        let Ok(bytes) = std::fs::read(dir.join(file)) else { continue };
        fonts.font_data.insert(file.to_string(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(file.to_string());
        }
    }
    ctx.set_fonts(fonts);
}

enum Msg {
    Status(String),
    Size(String, u64),
}

enum Dialog {
    None,
    Delete(String),
    Rename { from: String, to: String },
}

struct App {
    sys: System,
    run: RunState,
    profiles: Vec<String>,
    sizes: HashMap<String, u64>,
    last_scan: Instant,
    new_name: String,
    status: String,
    dialog: Dialog,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
}

impl App {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            sys: System::new(),
            run: RunState::default(),
            profiles: vec![],
            sizes: HashMap::new(),
            last_scan: Instant::now(),
            new_name: String::new(),
            status: format!("Profiles folder: {}", profiles_root().display()),
            dialog: Dialog::None,
            tx,
            rx,
        };
        app.refresh(true);
        app
    }

    fn refresh(&mut self, sizes: bool) {
        self.profiles = list_profiles();
        self.run = scan(&mut self.sys);
        self.last_scan = Instant::now();
        if sizes {
            for p in self.profiles.clone() {
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let s = dir_size(&profile_dir(&p));
                    let _ = tx.send(Msg::Size(p, s));
                });
            }
        }
    }

    fn stop(&mut self, name: Option<&str>) {
        let mut killed = 0;
        for pid in self.run.pids(name).to_vec() {
            if self.sys.process(pid).is_some_and(|p| p.kill()) {
                killed += 1;
            }
        }
        self.status = format!("Stopped {} ({killed} processes)", name.unwrap_or("Default"));
        self.refresh(false);
    }

    fn do_launch(&mut self, name: Option<&str>) {
        self.status = match launch(name) {
            Ok(()) => format!("Launching {}…", name.unwrap_or("Default")),
            Err(e) => e,
        };
    }

    fn row(&mut self, ui: &mut egui::Ui, name: Option<String>) {
        let n = name.as_deref();
        let running = !self.run.pids(n).is_empty();
        ui.horizontal(|ui| {
            let col = if running { egui::Color32::from_rgb(60, 180, 90) } else { ui.visuals().weak_text_color() };
            ui.colored_label(col, if running { "●" } else { "○" });
            let label = n.map(str::to_string).unwrap_or_else(|| "Default (main)".into());
            ui.add_sized([170.0, 20.0], egui::Label::new(egui::RichText::new(label).strong()).truncate());
            let size = n.and_then(|x| self.sizes.get(x)).map(|s| human(*s)).unwrap_or_default();
            ui.add_sized([70.0, 20.0], egui::Label::new(egui::RichText::new(size).weak()));

            if ui.button(if running { "Focus" } else { "Launch" }).clicked() {
                self.do_launch(n);
            }
            if ui.add_enabled(running, egui::Button::new("Stop")).clicked() {
                self.stop(n);
            }
            ui.menu_button("More", |ui| {
                if ui.button("Desktop shortcut").clicked() {
                    self.status = match create_shortcut(n) {
                        Ok(p) => format!("Created {}", p.display()),
                        Err(e) => format!("Shortcut failed: {e}"),
                    };
                    ui.close_menu();
                }
                if let Some(x) = n {
                    if ui.button("Open folder").clicked() {
                        if let Err(e) = platform::open_folder(&profile_dir(x)) {
                            self.status = format!("Could not open profile folder: {e}");
                        }
                        ui.close_menu();
                    }
                    if ui.add_enabled(!running, egui::Button::new("Rename…")).clicked() {
                        self.dialog = Dialog::Rename { from: x.into(), to: x.into() };
                        ui.close_menu();
                    }
                    if ui.add_enabled(!running, egui::Button::new("Delete…")).clicked() {
                        self.dialog = Dialog::Delete(x.into());
                        ui.close_menu();
                    }
                }
            });
        });
    }

    fn delete_dialog(&mut self, ctx: &egui::Context, name: String) -> bool {
        let mut close = false;
        egui::Window::new("Delete profile")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(format!("Delete profile \"{name}\"?"));
                ui.label("Its sign-in, settings and Cowork data are removed permanently.");
                ui.horizontal(|ui| {
                    if ui.button("Delete").clicked() {
                        if !self.run.pids(Some(&name)).is_empty() {
                            self.status = "Stop the profile first".into();
                        } else {
                            let tx = self.tx.clone();
                            let n = name.clone();
                            std::thread::spawn(move || {
                                let msg = match std::fs::remove_dir_all(profile_dir(&n)) {
                                    Ok(()) => format!("Deleted {n}"),
                                    Err(e) => format!("Delete {n} failed: {e}"),
                                };
                                let _ = tx.send(Msg::Status(msg));
                            });
                            self.status = format!("Deleting {name}…");
                        }
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        close
    }

    fn rename_dialog(&mut self, ctx: &egui::Context, from: String, mut to: String) -> (bool, String) {
        let mut close = false;
        let mut submit = false;
        egui::Window::new("Rename profile")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let r = ui.text_edit_singleline(&mut to);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.horizontal(|ui| {
                    submit = ui.button("Rename").clicked() || enter;
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        if submit {
            let new = to.trim().to_string();
            self.status = match valid_name(&new) {
                Err(e) => e.to_string(),
                Ok(()) if profile_dir(&new).exists() && !platform::same_profile(&new, &from) => "A profile with that name exists".into(),
                Ok(()) if !self.run.pids(Some(&from)).is_empty() => "Stop the profile first".into(),
                Ok(()) => match std::fs::rename(profile_dir(&from), profile_dir(&new)) {
                    Ok(()) => {
                        close = true;
                        format!("Renamed {from} → {new} (re-create its desktop shortcut)")
                    }
                    Err(e) => format!("Rename failed: {e}"),
                },
            };
        }
        (close, to)
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let close = match std::mem::replace(&mut self.dialog, Dialog::None) {
            Dialog::None => false,
            Dialog::Delete(name) => {
                let close = self.delete_dialog(ctx, name.clone());
                if !close {
                    self.dialog = Dialog::Delete(name);
                }
                close
            }
            Dialog::Rename { from, to } => {
                let (close, to) = self.rename_dialog(ctx, from.clone(), to);
                if !close {
                    self.dialog = Dialog::Rename { from, to };
                }
                close
            }
        };
        if close {
            self.refresh(true);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Status(s) => {
                    self.status = s;
                    self.refresh(false);
                }
                Msg::Size(n, s) => {
                    self.sizes.insert(n, s);
                }
            }
        }
        if self.last_scan.elapsed() >= REFRESH_EVERY {
            self.refresh(false);
        }
        ctx.request_repaint_after(REFRESH_EVERY);

        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.add(egui::Label::new(egui::RichText::new(&self.status).small()).truncate());
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Claude Desktop profiles");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Refresh").clicked() {
                        self.refresh(true);
                    }
                });
            });
            ui.label(egui::RichText::new("Each profile has its own sign-in. Profiles can run side by side.").weak());
            ui.separator();

            let list_h = (ui.available_height() - 50.0).max(60.0);
            egui::ScrollArea::vertical().max_height(list_h).show(ui, |ui| {
                self.row(ui, None);
                for p in self.profiles.clone() {
                    self.row(ui, Some(p));
                }
            });

            ui.separator();
            ui.horizontal(|ui| {
                ui.label("New profile:");
                let r = ui.add(egui::TextEdit::singleline(&mut self.new_name).hint_text("e.g. personal").desired_width(180.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button("Create & launch").clicked() || enter {
                    let name = self.new_name.trim().to_string();
                    match valid_name(&name) {
                        Err(e) => self.status = e.into(),
                        Ok(()) if profile_dir(&name).exists() => self.status = "A profile with that name exists".into(),
                        Ok(()) => {
                            self.do_launch(Some(&name));
                            self.new_name.clear();
                            self.refresh(false);
                        }
                    }
                }
            });
        });

        self.dialogs(ctx);
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--launch") {
        let name = args.get(1).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if let Err(e) = launch(name.as_deref()) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([560.0, 400.0])
            .with_min_inner_size([480.0, 280.0])
            .with_title("Claude Profile Switcher"),
        ..Default::default()
    };
    eframe::run_native("Claude Profile Switcher", options, Box::new(|cc| {
        install_fallback_fonts(&cc.egui_ctx);
        Ok(Box::new(App::new()))
    }))
}

#[cfg(test)]
mod tests {
    use super::valid_name;

    #[test]
    fn accepts_unicode_and_punctuation() {
        for n in ["personal", "งาน", "仕事 アカウント", "회사", "work 🚀", "a!@#$%^&()_+-=[]{};',.~`b", "Lumin8 (Team)"] {
            assert!(valid_name(n).is_ok(), "{n} should be valid: {:?}", valid_name(n));
        }
    }

    #[test]
    fn rejects_windows_invalid() {
        for n in ["", "a/b", "a\\b", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b", "tab\tx", " lead", "trail ", "dot.", "..", "CON", "nul", "com1.txt", &"x".repeat(65)] {
            assert!(valid_name(n).is_err(), "{n:?} should be invalid");
        }
    }
}
