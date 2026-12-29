//! The settings window. It runs on its own thread, and exists only while it's open.

use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Button, CentralPanel, Checkbox, Color32, ColorImage, ComboBox, Frame, Layout,
    ProgressBar, Rect, RichText, ScrollArea, Sense, Shape, Slider, Stroke, TextureFilter,
    TextureHandle, TextureOptions, Ui, Vec2, layers::ShapeIdx, pos2, style::HandleShape, vec2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, IsIconic, MB_ICONERROR, MB_OK, MessageBoxW, SW_RESTORE,
    SetForegroundWindow, ShowWindow,
};
use windows::core::{HSTRING, PCWSTR, w};
use winit::platform::windows::EventLoopBuilderExtWindows;

use crate::app::{Message, Notifier};
use crate::detector::{Calibration, HIGHEST_LIMIT_DB, LOWEST_LIMIT_DB, SILENCE_DB};
use crate::monitors::{self, Monitor};
use crate::settings::{LINGER_SECONDS, Limit, Settings};
use crate::state::{MicStatus, Shared};
use crate::update::{self, UpdateStatus};
use crate::{autostart, background, chime, icon, mic, sounds};

const TITLE: &str = "STFU settings";
const SIZE: [f32; 2] = [440.0, 660.0];
const BUILT_IN_SOUND: &str = "Falling notes";
const SAMPLE_TEXT: &str = "\u{201c}I think we should go around the left side this time. Last round \
    they were waiting for us by the door, so follow me and stay close.\u{201d}";

const OUTLINE: f32 = 1.2;

const GREEN: Color32 = Color32::from_rgb(62, 166, 96);
const RED: Color32 = Color32::from_rgb(214, 48, 58);
const AMBER: Color32 = Color32::from_rgb(222, 150, 40);

/// Opens the window from the main thread.
pub struct SettingsWindow {
    open: Sender<()>,
    /// Set from the request to open until the window has closed again.
    busy: Arc<AtomicBool>,
}

impl SettingsWindow {
    pub fn new(
        shared: Shared,
        microphone: Option<Sender<mic::Command>>,
        updates: Sender<()>,
        notifier: Notifier,
    ) -> Self {
        let (open, requests) = mpsc::channel();
        let busy = Arc::new(AtomicBool::new(false));
        let done = busy.clone();
        // The window library only allows one thread to ever own windows, so this one stays.
        thread::spawn(move || {
            while requests.recv().is_ok() {
                shared.lock().settings_open = true;
                let screen = Screen::new(
                    shared.clone(),
                    microphone.clone(),
                    updates.clone(),
                    notifier,
                );
                screen.microphone_changed();
                let result = show(screen);
                {
                    let mut state = shared.lock();
                    state.settings_open = false;
                    state.calibration = None;
                }
                done.store(false, Ordering::Release);
                if let Err(problem) = result {
                    let text = HSTRING::from(format!("Couldn't open the settings.\n\n{problem}"));
                    unsafe { MessageBoxW(None, &text, w!("STFU"), MB_OK | MB_ICONERROR) };
                }
            }
        });
        Self { open, busy }
    }

    /// Opens the window, or brings it to the front if it's already open.
    pub fn open(&self) {
        if self.busy.swap(true, Ordering::AcqRel) {
            bring_to_front();
        } else {
            let _ = self.open.send(());
        }
    }
}

fn bring_to_front() {
    unsafe {
        let Ok(window) = FindWindowW(PCWSTR::null(), &HSTRING::from(TITLE)) else {
            return; // Still opening.
        };
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        if process != std::process::id() {
            return;
        }
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
}

fn show(mut screen: Screen) -> eframe::Result {
    const ICON: u32 = 64;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(SIZE)
            .with_resizable(false)
            .with_maximize_button(false)
            .with_icon(egui::IconData {
                rgba: icon::rgba(ICON, false),
                width: ICON,
                height: ICON,
            }),
        centered: true,
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    let start = |context: &eframe::CreationContext<'_>| {
        // The usual grey for hints is hard to read.
        context
            .egui_ctx
            .all_styles_mut(|style| style.visuals.weak_text_alpha = 0.75);
        screen.background = background::load(&screen.background_file)
            .map(|picture| texture(&context.egui_ctx, picture));
        let screen: Box<dyn eframe::App> = Box::new(screen);
        Ok(screen)
    };
    eframe::run_native(TITLE, options, Box::new(start))
}

struct Screen {
    shared: Shared,
    microphone: Option<Sender<mic::Command>>,
    updates: Sender<()>,
    notifier: Notifier,
    /// The settings as last written to the file.
    saved: Settings,
    save_problem: Option<String>,
    meter_db: f32,
    monitors: Vec<Monitor>,
    monitors_checked: Instant,
    sounds_folder: PathBuf,
    sounds: Vec<String>,
    adding_sound: Option<Picking<String>>,
    sound_problem: Option<String>,
    background_file: PathBuf,
    background: Option<TextureHandle>,
    adding_background: Option<Picking<ColorImage>>,
    background_problem: Option<String>,
    autostart: bool,
    autostart_problem: Option<String>,
    calibrating_since: Option<Instant>,
    mic_too_hot: bool,
}

/// A file being picked and then copied in. The answer is `None` if no file was picked.
type Picking<T> = Receiver<Result<Option<T>, String>>;

impl Screen {
    fn new(
        shared: Shared,
        microphone: Option<Sender<mic::Command>>,
        updates: Sender<()>,
        notifier: Notifier,
    ) -> Self {
        let (saved, sounds_folder, background_file) = {
            let state = shared.lock();
            (
                state.settings.clone(),
                sounds::folder(&state.file),
                background::file(&state.file),
            )
        };
        Self {
            shared,
            microphone,
            updates,
            notifier,
            saved,
            save_problem: None,
            meter_db: SILENCE_DB,
            monitors: monitors::list(),
            monitors_checked: Instant::now(),
            sounds: sounds::list(&sounds_folder),
            sounds_folder,
            adding_sound: None,
            sound_problem: None,
            background_file,
            background: None,
            adding_background: None,
            background_problem: None,
            autostart: autostart::is_on(),
            autostart_problem: None,
            calibrating_since: None,
            mic_too_hot: false,
        }
    }

    fn microphone_changed(&self) {
        if let Some(microphone) = &self.microphone {
            let _ = microphone.send(mic::Command::Changed);
        }
    }

    /// Writes changes to the file, but not on every step of dragging a slider.
    fn save_changes(&mut self) {
        let (settings, file) = {
            let state = self.shared.lock();
            if state.settings == self.saved {
                return;
            }
            (state.settings.clone(), state.file.clone())
        };
        self.save_problem = settings.save(&file).err().map(|e| e.to_string());
        self.saved = settings;
        self.notifier.send(Message::Changed);
    }

    fn status(&mut self, ui: &mut Ui) {
        let (paused, status, mic, ready) = {
            let state = self.shared.lock();
            let mic = state.settings.mic.as_ref().map(|m| m.name.clone());
            let ready = state.settings.limit().is_some();
            (
                state.paused,
                state.status.clone(),
                mic.unwrap_or_default(),
                ready,
            )
        };
        let (color, text) = match status {
            _ if paused => (AMBER, "Paused. You won't get any warnings.".into()),
            MicStatus::NotChosen => (AMBER, "Choose your microphone to get started.".into()),
            MicStatus::Listening if ready => (GREEN, "Listening.".into()),
            MicStatus::Listening => (AMBER, "Almost ready. Set your limit below.".into()),
            MicStatus::Paused => (AMBER, "Starting...".into()),
            MicStatus::Missing => (
                RED,
                format!("Can't find {mic}. Plug it in, or choose another microphone."),
            ),
            MicStatus::Blocked => (
                RED,
                "Windows is blocking the microphone. In Windows Settings, open Privacy & \
                 security > Microphone and let desktop apps use it."
                    .into(),
            ),
            MicStatus::Busy => (
                RED,
                format!("Another app has taken over {mic}. Close it and this will reconnect."),
            ),
            MicStatus::Failed(why) => (RED, format!("{mic} isn't working. {why}")),
        };
        ui.horizontal_top(|ui| {
            let label = if paused { "Resume" } else { "Pause" };
            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                if ui.button(label).clicked() {
                    self.notifier.send(Message::TogglePause);
                }
                ui.with_layout(Layout::left_to_right(Align::TOP), |ui| {
                    let (dot, _) = ui.allocate_exact_size(vec2(12.0, 20.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 5.0, color);
                    ui.add(egui::Label::new(RichText::new(text).strong()).wrap());
                });
            });
        });
    }

    fn choose_microphone(&mut self, ui: &mut Ui) {
        let (chosen, mics) = {
            let state = self.shared.lock();
            (state.settings.mic.clone(), state.mics.clone())
        };
        let shown = chosen.as_ref().map_or("Choose...", |m| m.name.as_str());
        let mut picked = None;
        ComboBox::from_id_salt("microphone")
            .width(ui.available_width())
            .selected_text(shown)
            .show_ui(ui, |ui| {
                if mics.is_empty() {
                    ui.weak("No microphones found");
                }
                for mic in mics {
                    let selected = chosen.as_ref().is_some_and(|c| c.id == mic.id);
                    if ui.selectable_label(selected, &mic.name).clicked() && !selected {
                        picked = Some(mic);
                    }
                }
            });
        if picked.is_some() {
            let mut state = self.shared.lock();
            state.settings.mic = picked;
            state.calibration = None;
            drop(state);
            self.calibrating_since = None;
            self.mic_too_hot = false;
            self.microphone_changed();
        }
    }

    fn choose_limit(&mut self, ui: &mut Ui) {
        let (level_db, too_loud_at, limit, listening) = {
            let state = self.shared.lock();
            (
                state.level_db,
                state.too_loud_at,
                state.settings.limit(),
                state.status == MicStatus::Listening && !state.paused,
            )
        };
        // Jumps up at once and falls gently, so it's readable.
        let fall = 40.0 * ui.input(|i| i.stable_dt).min(0.1);
        self.meter_db = level_db.max(self.meter_db - fall);
        let too_loud = too_loud_at.is_some_and(|at| at.elapsed() < Duration::from_millis(400));

        let width = ui.available_width();
        let (meter, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
        let mut limit_db = limit.map_or(-15.0, |l| l.limit_db);
        ui.spacing_mut().slider_width = width;
        let slider = ui
            .add_enabled(
                listening || limit.is_some(),
                Slider::new(&mut limit_db, LOWEST_LIMIT_DB..=0.0)
                    .handle_shape(HandleShape::Circle)
                    .show_value(false),
            )
            .on_hover_text("Drag to change the limit");
        slider.widget_info(|| {
            egui::WidgetInfo::slider(true, f64::from(limit_db), "Limit in decibels")
        });
        if slider.changed() {
            self.shared.lock().settings.set_limit(Limit {
                limit_db: limit_db.min(HIGHEST_LIMIT_DB),
                usual_db: limit.and_then(|l| l.usual_db),
            });
        }

        // Lines the meter up with the slider's handle, which stops short of the ends.
        let track = slider.rect.x_range().shrink(slider.rect.height() / 2.5);
        let at = |db: f32| {
            let part = ((db - LOWEST_LIMIT_DB) / -LOWEST_LIMIT_DB).clamp(0.0, 1.0);
            egui::lerp(track.min..=track.max, part)
        };
        let painter = ui.painter();
        let mut bar = meter;
        bar.set_left(track.min);
        bar.set_right(track.max);
        painter.rect_filled(bar, 4.0, ui.visuals().extreme_bg_color);
        let mut filled = bar;
        filled.set_right(at(self.meter_db));
        if filled.width() > 1.0 {
            painter.rect_filled(filled, 4.0, if too_loud { RED } else { GREEN });
        }
        if limit.is_some() {
            let x = at(limit_db.min(HIGHEST_LIMIT_DB));
            let line = [pos2(x, meter.top() - 2.0), pos2(x, slider.rect.center().y)];
            painter.line_segment(line, (2.0, ui.visuals().strong_text_color()));
        }

        ui.horizontal(|ui| {
            let label = if limit.is_some() {
                "Set again"
            } else {
                "Set by talking"
            };
            if ui.add_enabled(listening, Button::new(label)).clicked() {
                self.shared.lock().calibration = Some(Calibration::default());
                self.calibrating_since = Some(Instant::now());
                self.mic_too_hot = false;
            }
            match limit {
                _ if too_loud => {
                    message(ui, RED, "Too loud");
                }
                Some(Limit {
                    limit_db,
                    usual_db: Some(usual),
                }) => {
                    let above = (limit_db - usual).round() as i32;
                    ui.weak(match above {
                        1.. => format!("{above} dB louder than your normal voice"),
                        _ => "At or below your normal voice".into(),
                    });
                }
                Some(_) => {}
                None => {
                    ui.weak("Takes about 10 seconds");
                }
            }
        });
        if self.mic_too_hot {
            message(
                ui,
                AMBER,
                "Your microphone is turned up so high that shouting barely measures louder \
                 than talking. Turn its volume down, then set the limit again.",
            );
        }
    }

    fn calibrate(&mut self, ui: &mut Ui, since: Instant) {
        let (progress, result, listening) = {
            let state = self.shared.lock();
            let calibration = state.calibration.as_ref();
            (
                calibration.map_or(0.0, Calibration::progress),
                calibration.and_then(Calibration::finish),
                state.status == MicStatus::Listening && !state.paused,
            )
        };
        if let Some(result) = result {
            let mut state = self.shared.lock();
            state.settings.set_limit(result.into());
            state.calibration = None;
            drop(state);
            self.mic_too_hot = result.mic_too_hot;
            self.calibrating_since = None;
            return;
        }
        ui.label("Talk at your normal volume until the bar fills. You could read this out:");
        ui.label(RichText::new(SAMPLE_TEXT).italics());
        ui.add(ProgressBar::new(progress).fill(GREEN));
        ui.horizontal(|ui| {
            if ui.button("Cancel").clicked() || !listening {
                self.shared.lock().calibration = None;
                self.calibrating_since = None;
            }
            if since.elapsed() > Duration::from_secs(5) && progress < 0.1 {
                message(
                    ui,
                    AMBER,
                    "Can't hear you. Is it muted, or the wrong microphone?",
                );
            }
        });
    }

    fn choose_warning(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        if self.monitors_checked.elapsed() > Duration::from_secs(2) {
            self.monitors = monitors::list();
            self.monitors_checked = Instant::now();
        }
        let (mut settings, hidden_from_streams) = {
            let state = self.shared.lock();
            (state.settings.clone(), state.hidden_from_streams)
        };

        let name = |m: &Monitor| {
            // Two of the same model are told apart by where they are.
            let same = self.monitors.iter().filter(|o| o.name == m.name).count() > 1;
            let place = match (m.primary, same) {
                (true, _) => " (main)".to_owned(),
                (false, true) => format!(" (at {}, {})", m.x, m.y),
                (false, false) => String::new(),
            };
            format!("{}{place}", m.name)
        };
        let shown = match &settings.monitor {
            None => "Main monitor".into(),
            Some(id) => match self.monitors.iter().find(|m| m.id == *id) {
                Some(monitor) => name(monitor),
                None => "Not connected, using main monitor".into(),
            },
        };
        egui::Grid::new("warning")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label("Show on");
                ComboBox::from_id_salt("monitor")
                    .width(270.0)
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut settings.monitor, None, "Main monitor");
                        for monitor in &self.monitors {
                            let id = Some(monitor.id.clone());
                            ui.selectable_value(&mut settings.monitor, id, name(monitor));
                        }
                    });
                ui.end_row();

                ui.label("Stay for");
                ui.horizontal(|ui| {
                    ui.spacing_mut().slider_width = 130.0;
                    ui.add(
                        Slider::new(&mut settings.linger_seconds, LINGER_SECONDS)
                            .step_by(0.5)
                            .fixed_decimals(1)
                            .suffix(" s"),
                    );
                    ui.weak("after you quiet down");
                });
                ui.end_row();
            });
        ui.horizontal(|ui| {
            ui.add(Checkbox::new(&mut settings.chime, "Play a sound too"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Show me").clicked() {
                    self.notifier.send(Message::Preview);
                }
            });
        });
        self.choose_sound(ui, frame, &mut settings);
        if !hidden_from_streams {
            ui.weak("This version of Windows can't hide the warning from streams.");
        }

        let mut state = self.shared.lock();
        state.settings.monitor = settings.monitor;
        state.settings.linger_seconds = settings.linger_seconds;
        state.settings.chime = settings.chime;
        state.settings.chime_sound = settings.chime_sound;
        state.settings.chime_volume = settings.chime_volume;
    }

    fn choose_sound(&mut self, ui: &mut Ui, frame: &eframe::Frame, settings: &mut Settings) {
        match picked(&mut self.adding_sound, sounds::UNREADABLE) {
            None => {}
            Some(Ok(name)) => {
                settings.chime = true;
                settings.chime_sound = Some(name);
                self.sounds = sounds::list(&self.sounds_folder);
                chime::play(settings, &self.sounds_folder);
            }
            Some(Err(problem)) => self.sound_problem = Some(problem),
        }

        ui.horizontal(|ui| {
            ui.add_enabled_ui(settings.chime, |ui| {
                let shown = settings.chime_sound.as_deref().unwrap_or(BUILT_IN_SOUND);
                ComboBox::from_id_salt("sound")
                    .width(190.0)
                    .truncate()
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut settings.chime_sound, None, BUILT_IN_SOUND);
                        for name in &self.sounds {
                            let sound = Some(name.clone());
                            ui.selectable_value(&mut settings.chime_sound, sound, name);
                        }
                    });
            });
            let hint = format!(
                "Pick an MP3, WAV or other sound file. Only its first {} seconds are used.",
                sounds::LONGEST_SECONDS
            );
            let ready = self.adding_sound.is_none();
            if ui
                .add_enabled(ready, Button::new("Add your own..."))
                .on_hover_text(hint)
                .clicked()
            {
                self.add_sound(frame);
            }
            if let Some(name) = settings.chime_sound.clone()
                && ui
                    .button("Remove")
                    .on_hover_text("Takes it out of STFU. Your own file stays where it is.")
                    .clicked()
            {
                self.sound_problem = sounds::remove(&self.sounds_folder, &name).err();
                self.sounds = sounds::list(&self.sounds_folder);
                settings.chime_sound = None;
            }
        });
        ui.add_enabled_ui(settings.chime, |ui| {
            ui.horizontal(|ui| {
                ui.label("Volume");
                ui.spacing_mut().slider_width = 130.0;
                let mut percent = settings.chime_volume * 100.0;
                let slider = Slider::new(&mut percent, 0.0..=100.0)
                    .step_by(5.0)
                    .fixed_decimals(0)
                    .suffix("%");
                if ui.add(slider).changed() {
                    settings.chime_volume = percent / 100.0;
                }
                if ui.button("Play").clicked() {
                    chime::play(settings, &self.sounds_folder);
                }
            });
        });
        if let Some(problem) = &self.sound_problem {
            message(ui, RED, problem);
        }
    }

    fn add_sound(&mut self, frame: &eframe::Frame) {
        self.sound_problem = None;
        let dialog = rfd::FileDialog::new()
            .set_title("Choose a sound")
            .add_filter("Sounds", &sounds::EXTENSIONS)
            .set_parent(frame);
        let folder = self.sounds_folder.clone();
        self.adding_sound = Some(pick(dialog, move |file| sounds::add(&folder, file)));
    }

    fn choose_background(&mut self, ui: &mut Ui, frame: &eframe::Frame) {
        match picked(&mut self.adding_background, background::UNREADABLE) {
            None => {}
            Some(Ok(picture)) => self.background = Some(texture(ui.ctx(), picture)),
            Some(Err(problem)) => self.background_problem = Some(problem),
        }

        ui.horizontal(|ui| {
            let label = match self.background {
                None => "Choose a background picture...",
                Some(_) => "Change background...",
            };
            let ready = self.adding_background.is_none();
            if ui
                .add_enabled(ready, Button::new(label))
                .on_hover_text("The middle of the picture fills this window.")
                .clicked()
            {
                self.add_background(frame);
            }
            if self.background.is_none() {
                return;
            }
            if ui
                .button("Remove")
                .on_hover_text("Takes it out of STFU. Your own file stays where it is.")
                .clicked()
            {
                self.background_problem = background::remove(&self.background_file).err();
                if self.background_problem.is_none() {
                    self.background = None;
                }
            }
            ui.label("Visibility");
            ui.spacing_mut().slider_width = 70.0;
            let mut percent = self.shared.lock().settings.background_visibility * 100.0;
            let slider = Slider::new(&mut percent, 0.0..=100.0)
                .step_by(5.0)
                .fixed_decimals(0)
                .suffix("%");
            if ui
                .add(slider)
                .on_hover_text("Lower makes the text easier to read.")
                .changed()
            {
                self.shared.lock().settings.background_visibility = percent / 100.0;
            }
        });
        if let Some(problem) = &self.background_problem {
            message(ui, RED, problem);
        }
    }

    fn add_background(&mut self, frame: &eframe::Frame) {
        self.background_problem = None;
        let dialog = rfd::FileDialog::new()
            .set_title("Choose a picture")
            .add_filter("Pictures", &background::EXTENSIONS)
            .add_filter("All files", &["*"])
            .set_parent(frame);
        let kept = self.background_file.clone();
        self.adding_background = Some(pick(dialog, move |file| background::set(&kept, file)));
    }

    /// Draws the picture, and makes everything on top of it easier to read.
    fn paint_background(&self, ui: &mut Ui) {
        let window = ui.max_rect();
        ui.painter()
            .rect_filled(window, 0.0, ui.visuals().panel_fill);
        let Some(picture) = &self.background else {
            return;
        };
        let part = middle(picture.resolution_vec2(), window.size());
        let visibility = self.shared.lock().settings.background_visibility;
        let tint = Color32::WHITE.gamma_multiply(visibility);
        ui.painter().image(picture.id(), window, part, tint);

        let visuals = ui.visuals_mut();
        let text = visuals.strong_text_color();
        visuals.override_text_color = Some(text);
        visuals.weak_text_alpha = 0.9;
        let edge = Stroke::new(1.0, text.gamma_multiply(0.3));
        visuals.widgets.noninteractive.bg_stroke = edge;
        visuals.widgets.inactive.bg_stroke = edge;
        // Its bands of plain colour would cover the picture.
        ui.spacing_mut().scroll.fade.strength = 0.0;
    }

    fn choose_autostart(&mut self, ui: &mut Ui) {
        if ui
            .checkbox(&mut self.autostart, "Start with Windows")
            .changed()
        {
            self.autostart_problem = autostart::set(self.autostart).err();
            self.autostart = autostart::is_on();
        }
        if let Some(problem) = &self.autostart_problem {
            message(ui, RED, format!("Windows didn't allow that. {problem}"));
        }
    }

    fn choose_updates(&mut self, ui: &mut Ui) {
        let (mut automatic, status) = {
            let state = self.shared.lock();
            (state.settings.update_automatically, state.update.clone())
        };
        if ui
            .checkbox(&mut automatic, "Update automatically")
            .changed()
        {
            self.shared.lock().settings.update_automatically = automatic;
            if automatic {
                let _ = self.updates.send(());
            }
        }
        let current = update::CURRENT;
        ui.horizontal_wrapped(|ui| {
            match &status {
                UpdateStatus::NotChecked => ui.weak(format!("Version {current}.")),
                UpdateStatus::Checking => {
                    ui.weak(format!("Version {current}. Looking for a newer one..."))
                }
                UpdateStatus::Downloading(new) => ui.weak(format!("Downloading version {new}...")),
                UpdateStatus::UpToDate => {
                    ui.weak(format!("Version {current}. You have the latest."))
                }
                UpdateStatus::Installed(new) => {
                    ui.label(format!("Version {new} starts when you close this window."))
                }
                UpdateStatus::Restarting => ui.weak("Restarting..."),
                UpdateStatus::Failed(why) => message(ui, AMBER, format!("Couldn't update. {why}")),
            };
            match status {
                UpdateStatus::NotChecked | UpdateStatus::UpToDate | UpdateStatus::Failed(_) => {
                    if ui.button("Check now").clicked() {
                        let _ = self.updates.send(());
                    }
                }
                UpdateStatus::Installed(_) => {
                    if ui.button("Restart now").clicked() {
                        self.notifier.send(Message::Restart);
                    }
                }
                _ => {}
            }
        });
    }
}

impl eframe::App for Screen {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        self.paint_background(ui);
        let clear = Frame::central_panel(ui.style()).fill(Color32::TRANSPARENT);
        CentralPanel::default().frame(clear).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                let below_text = ui.painter().add(Shape::Noop);
                self.status(ui);

                section(ui, "Microphone");
                self.choose_microphone(ui);

                section(ui, "How loud is too loud?");
                match self.calibrating_since {
                    Some(since) => self.calibrate(ui, since),
                    None => self.choose_limit(ui),
                }

                section(ui, "Warning");
                self.choose_warning(ui, frame);

                section(ui, "General");
                self.choose_autostart(ui);
                self.choose_updates(ui);
                self.choose_background(ui, frame);
                if let Some(problem) = &self.save_problem {
                    message(
                        ui,
                        RED,
                        format!("Your settings couldn't be saved. {problem}"),
                    );
                }
                ui.add_space(4.0);
                ui.weak(
                    "Closing this window leaves STFU running by the clock. Right-click its icon \
                     there to pause or quit. Your voice is only measured, never recorded.",
                );
                if self.background.is_some() {
                    outline_text(ui, below_text);
                }
            });
        });
        if !ui.input(|i| i.pointer.any_down()) {
            self.save_changes();
        }
        // Keeps the meter moving.
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.save_changes();
    }
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(6.0);
    ui.separator();
    ui.heading(title);
}

/// Coloured text on a plain backing, so it stands out from any picture behind it.
fn message(ui: &mut Ui, color: Color32, text: impl Into<String>) -> egui::Response {
    let backing = ui.visuals().panel_fill;
    ui.label(RichText::new(text).color(color).background_color(backing))
}

/// Outlines all the text like subtitles, so it can be read even over a picture at full strength.
/// The outlines go in at `below`, which must have been drawn before the text.
fn outline_text(ui: &Ui, below: ShapeIdx) {
    let color = ui.visuals().panel_fill;
    let mut outlines = Vec::new();
    ui.painter().for_each_shape(|drawn| {
        if let Shape::Text(text) = &drawn.shape {
            for step in 0..8 {
                let mut outline = text.clone();
                outline.pos += Vec2::angled(step as f32 * TAU / 8.0) * OUTLINE;
                outline.override_text_color = Some(color);
                outlines.push(Shape::Text(outline));
            }
        }
    });
    ui.painter().set(below, Shape::Vec(outlines));
}

/// Asks for a file and does something with it, without freezing the window meanwhile.
fn pick<T: Send + 'static>(
    dialog: rfd::FileDialog,
    add: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
) -> Picking<T> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let added = dialog.pick_file().map(|file| add(&file));
        let _ = sender.send(added.transpose());
    });
    receiver
}

/// What came of picking a file, once it's done.
fn picked<T>(picking: &mut Option<Picking<T>>, unreadable: &str) -> Option<Result<T, String>> {
    let answer = match picking.as_ref()?.try_recv() {
        Err(TryRecvError::Empty) => return None,
        // No answer at all means the file was too broken to survive reading.
        Err(TryRecvError::Disconnected) => Err(unreadable.into()),
        Ok(answer) => answer,
    };
    *picking = None;
    answer.transpose()
}

fn texture(context: &egui::Context, picture: ColorImage) -> TextureHandle {
    let smooth = TextureOptions {
        mipmap_mode: Some(TextureFilter::Linear),
        ..TextureOptions::LINEAR
    };
    context.load_texture("background", picture, smooth)
}

/// The middle of a picture that fills the window without stretching it out of shape.
fn middle(picture: Vec2, window: Vec2) -> Rect {
    let shown = window * (picture / window).min_elem() / picture;
    Rect::from_center_size(pos2(0.5, 0.5), shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_fill_the_window_from_their_middle() {
        let window = vec2(400.0, 600.0);
        let part = |x, y| middle(vec2(x, y), window);
        assert_eq!(
            part(200.0, 300.0),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
        );
        assert_eq!(
            part(800.0, 600.0),
            Rect::from_min_max(pos2(0.25, 0.0), pos2(0.75, 1.0))
        );
        assert_eq!(
            part(400.0, 1200.0),
            Rect::from_min_max(pos2(0.0, 0.25), pos2(1.0, 0.75))
        );
    }
}
