//! Ties everything together on the main thread: the Overlay, the tray and the messages
//! that the microphone and settings threads send here.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW,
    GetMessageW, GetWindowThreadProcessId, KillTimer, MSG, PostMessageW, PostQuitMessage,
    RegisterClassW, SetPropW, SetTimer, SetWindowDisplayAffinity, TranslateMessage,
    WDA_EXCLUDEFROMCAPTURE, WM_APP, WM_DISPLAYCHANGE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::fade::Fade;
use crate::overlay::Overlay;
use crate::settings::Settings;
use crate::settings_window::SettingsWindow;
use crate::state::Shared;
use crate::tray::{Action, Tray};
use crate::update::{self, UpdateStatus};
use crate::{autostart, chime, mic, monitors, settings, sounds};

const CLASS: PCWSTR = w!("STFU.Overlay");
const FADE_TIMER: usize = 1;
const FADE_STEP_MS: u32 = 15;
const TICK_TIMER: usize = 2;
const TICK_MS: u32 = 1000;
/// How long a new version waits for the old one to close.
const TAKE_OVER_WITHIN: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Options {
    /// Don't open the settings window unless something still has to be set up.
    pub quiet: bool,
    /// Keep settings in this file instead of the usual place.
    pub file: Option<PathBuf>,
    /// Listen to this recording instead of a microphone.
    pub simulate: Option<PathBuf>,
    /// Let screenshots show the Warning.
    pub capturable: bool,
    /// Look for updates at this address instead of the usual one.
    pub updates_from: Option<String>,
    /// This is a new version, started by the old one.
    pub take_over: bool,
    pub paused: bool,
}

/// Sends messages to the main thread from any other.
#[derive(Clone, Copy)]
pub struct Notifier(isize);

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u32)]
pub enum Message {
    TooLoud = WM_APP + 1,
    /// Shows a Warning so the Talker can see what it looks like.
    Preview,
    /// Something the tray or Overlay depends on has changed.
    Changed,
    OpenSettings,
    TogglePause,
    /// Switches to the version that was just installed.
    Restart,
    Quit,
}

impl Message {
    const ALL: [Self; 7] = [
        Self::TooLoud,
        Self::Preview,
        Self::Changed,
        Self::OpenSettings,
        Self::TogglePause,
        Self::Restart,
        Self::Quit,
    ];
}

impl Notifier {
    pub fn send(self, message: Message) {
        unsafe {
            let window = HWND(self.0 as *mut _);
            let _ = PostMessageW(Some(window), message as u32, WPARAM(0), LPARAM(0));
        }
    }
}

struct App {
    window: HWND,
    shared: Shared,
    overlay: Overlay,
    fade: Fade,
    tray: Tray,
    settings_window: SettingsWindow,
    microphone: Option<Sender<mic::Command>>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs until the Talker quits.
pub fn run(options: Options) -> Result<(), String> {
    unsafe {
        // Without this, Windows would blur the Warning on scaled monitors.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let patience = if options.take_over {
        TAKE_OVER_WITHIN
    } else {
        Duration::ZERO
    };
    let Some(_only_one) = claim_only_instance(patience) else {
        open_settings_of_running_instance();
        return Ok(());
    };
    autostart::refresh();

    let file = options.file.unwrap_or_else(settings::default_file);
    let shared = Shared::new(Settings::load(&file), file);
    shared.lock().paused = options.paused;
    let window = create_window().map_err(|e| e.message())?;
    if !options.capturable {
        let hidden = unsafe { SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) };
        shared.lock().hidden_from_streams = hidden.is_ok();
    }

    let notifier = Notifier(window.0 as isize);
    let too_loud = move || notifier.send(Message::TooLoud);
    let microphone = match options.simulate {
        Some(recording) => {
            mic::simulate(shared.clone(), recording, too_loud);
            None
        }
        None => Some(mic::start(shared.clone(), too_loud)),
    };
    let tray = Tray::new(move |action| {
        notifier.send(match action {
            Action::OpenSettings => Message::OpenSettings,
            Action::TogglePause => Message::TogglePause,
            Action::Quit => Message::Quit,
        });
    })?;
    let mut app = App {
        window,
        overlay: Overlay::new(window),
        fade: Fade::new(Instant::now()),
        tray,
        settings_window: SettingsWindow::new(
            shared.clone(),
            microphone.clone(),
            update::start(shared.clone(), options.updates_from, options.take_over),
            notifier,
        ),
        microphone,
        shared,
    };
    app.refresh();
    if !options.quiet || app.shared.lock().settings.limit().is_none() {
        app.settings_window.open();
    }
    APP.set(Some(app));

    unsafe {
        SetTimer(Some(window), TICK_TIMER, TICK_MS, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    // Dropping the tray icon removes it. Otherwise it stays until the mouse passes over it.
    drop(APP.take());
    Ok(())
}

impl App {
    fn handle(&mut self, message: Message) {
        match message {
            Message::TooLoud => {
                // This may have been sent just before the pause.
                if !self.shared.lock().paused {
                    self.warn();
                }
            }
            Message::Preview => self.warn(),
            Message::Changed => self.refresh(),
            Message::OpenSettings => self.settings_window.open(),
            Message::TogglePause => {
                {
                    let mut state = self.shared.lock();
                    state.paused = !state.paused;
                }
                if let Some(microphone) = &self.microphone {
                    let _ = microphone.send(mic::Command::Changed);
                }
                self.refresh();
            }
            Message::Restart => self.restart(false),
            Message::Quit => unsafe { PostQuitMessage(0) },
        }
    }

    fn warn(&mut self) {
        let linger = self.shared.lock().settings.linger();
        if self.fade.show(Instant::now(), linger) {
            self.prepare_overlay();
            unsafe { SetTimer(Some(self.window), FADE_TIMER, FADE_STEP_MS, None) };
            let (settings, file) = {
                let state = self.shared.lock();
                (state.settings.clone(), state.file.clone())
            };
            if settings.chime {
                chime::play(&settings, &sounds::folder(&file));
            }
        }
    }

    /// Runs every second.
    fn tick(&mut self) {
        let settings_open = {
            let state = self.shared.lock();
            self.tray.show(&state);
            state.settings_open
        };
        if !settings_open && self.fade.is_hidden() {
            self.restart(true);
        }
    }

    /// Switches to the new version, if there is one.
    fn restart(&mut self, quiet: bool) {
        let mut state = self.shared.lock();
        if !matches!(state.update, UpdateStatus::Installed(_)) {
            return;
        }
        state.update = match update::start_new_version(quiet, state.paused) {
            Ok(()) => {
                unsafe { PostQuitMessage(0) };
                UpdateStatus::Restarting
            }
            Err(problem) => UpdateStatus::Failed(problem),
        };
    }

    fn step_fade(&mut self) {
        self.overlay.set_opacity(self.fade.step(Instant::now()));
        if self.fade.is_hidden() {
            unsafe {
                let _ = KillTimer(Some(self.window), FADE_TIMER);
            }
        }
    }

    /// Brings the tray and Overlay in line with the settings.
    fn refresh(&mut self) {
        self.tray.show(&self.shared.lock());
        if self.shared.lock().paused {
            self.fade.dismiss();
        }
        // Drawing ahead of time means the first Warning isn't late.
        self.prepare_overlay();
    }

    fn prepare_overlay(&mut self) {
        let chosen = self.shared.lock().settings.monitor.clone();
        let monitors = monitors::list();
        if let Some(monitor) = monitors::pick(&monitors, chosen.as_deref()) {
            let _ = self.overlay.prepare(monitor);
        }
    }
}

extern "system" fn on_message(window: HWND, id: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let message = Message::ALL.into_iter().find(|&m| m as u32 == id);
    if message.is_none() && id != WM_TIMER && id != WM_DISPLAYCHANGE {
        return unsafe { DefWindowProcW(window, id, w, l) };
    }
    if id == WM_DISPLAYCHANGE {
        // Handled once Windows has finished rearranging the monitors.
        Notifier(window.0 as isize).send(Message::Changed);
        return LRESULT(0);
    }
    APP.with(|app| {
        // Already borrowed means Windows called back in while handling another message.
        if let Ok(mut app) = app.try_borrow_mut()
            && let Some(app) = app.as_mut()
        {
            match message {
                Some(message) => app.handle(message),
                None if w.0 == FADE_TIMER => app.step_fade(),
                None => app.tick(),
            }
        }
    });
    LRESULT(0)
}

fn create_window() -> windows::core::Result<HWND> {
    unsafe {
        let module = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let window = CreateWindowExW(
            // Always on top, see-through, ignores clicks, never takes focus from the game,
            // and stays out of the taskbar and Alt+Tab.
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            CLASS,
            w!("STFU warning"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module),
            None,
        )?;
        // It covers the whole monitor, but isn't a fullscreen app that should hide the taskbar.
        let _ = SetPropW(
            window,
            w!("NonRudeHWND"),
            Some(HANDLE(std::ptr::dangling_mut())),
        );
        Ok(window)
    }
}

/// Holds the name that marks STFU as running, or `None` if another copy has it.
fn claim_only_instance(patience: Duration) -> Option<HANDLE> {
    let since = Instant::now();
    loop {
        unsafe {
            let mutex = CreateMutexW(None, false, w!("STFU.OnlyInstance"));
            let taken = GetLastError() == ERROR_ALREADY_EXISTS;
            let mutex = mutex.ok()?;
            if !taken {
                return Some(mutex);
            }
            // Holding on to it would keep the name taken after the other copy has gone.
            let _ = CloseHandle(mutex);
        }
        if since.elapsed() >= patience {
            return None;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn open_settings_of_running_instance() {
    unsafe {
        if let Ok(window) = FindWindowW(CLASS, None) {
            let mut process = 0;
            GetWindowThreadProcessId(window, Some(&mut process));
            // Lets the running copy bring its window to the front.
            let _ = AllowSetForegroundWindow(process);
            Notifier(window.0 as isize).send(Message::OpenSettings);
        }
    }
}
