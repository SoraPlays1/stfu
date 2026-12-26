#![windows_subsystem = "windows"]

use stfu::app::{self, Options};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::{HSTRING, w};

fn main() {
    let mut options = Options::default();
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some(stfu::autostart::QUIET_ARGUMENT) => options.quiet = true,
            Some(stfu::update::TAKE_OVER_ARGUMENT) => options.take_over = true,
            Some(stfu::update::PAUSED_ARGUMENT) => options.paused = true,
            Some("--capturable") => options.capturable = true,
            Some("--settings-file") => options.file = arguments.next().map(Into::into),
            Some("--simulate") => options.simulate = arguments.next().map(Into::into),
            Some("--updates-from") => {
                options.updates_from = arguments.next().and_then(|a| a.into_string().ok());
            }
            _ => {}
        }
    }
    if let Err(problem) = app::run(options) {
        let text = HSTRING::from(format!("STFU couldn't start.\n\n{problem}"));
        unsafe { MessageBoxW(None, &text, w!("STFU"), MB_OK | MB_ICONERROR) };
    }
}
