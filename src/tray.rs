//! The icon by the clock and its menu.

use std::sync::Arc;

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::icon;
use crate::state::{MicStatus, State};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    OpenSettings,
    TogglePause,
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    pause: MenuItem,
    /// What's on display now, so Windows is only bothered when it changes.
    shown: Option<(bool, String)>,
}

impl Tray {
    pub fn new(on_action: impl Fn(Action) + Send + Sync + 'static) -> Result<Self, String> {
        let settings = MenuItem::with_id("settings", "Settings", true, None);
        let pause = MenuItem::with_id("pause", "Pause", true, None);
        let quit = MenuItem::with_id("quit", "Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[&settings, &pause, &PredefinedMenuItem::separator(), &quit])
            .map_err(|e| e.to_string())?;

        let on_action = Arc::new(on_action);
        let from_icon = on_action.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                from_icon(Action::OpenSettings);
            }
        }));
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            match event.id().0.as_str() {
                "settings" => on_action(Action::OpenSettings),
                "pause" => on_action(Action::TogglePause),
                "quit" => on_action(Action::Quit),
                _ => {}
            }
        })));

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_icon(picture(false)?)
            .with_tooltip("STFU")
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            icon,
            pause,
            shown: None,
        })
    }

    pub fn show(&mut self, state: &State) {
        let paused = state.paused;
        let tooltip = match &state.status {
            _ if paused => "STFU: paused",
            MicStatus::Listening if state.settings.limit().is_some() => "STFU: listening",
            MicStatus::Listening | MicStatus::NotChosen => "STFU: click to finish setting up",
            _ => "STFU: can't hear your microphone",
        };
        let wanted = (paused, tooltip.to_owned());
        if self.shown.as_ref() == Some(&wanted) {
            return;
        }
        self.pause.set_text(if paused { "Resume" } else { "Pause" });
        let _ = self.icon.set_icon(picture(paused).ok());
        let _ = self.icon.set_tooltip(Some(tooltip));
        self.shown = Some(wanted);
    }
}

fn picture(paused: bool) -> Result<Icon, String> {
    const SIZE: u32 = 32;
    Icon::from_rgba(icon::rgba(SIZE, paused), SIZE, SIZE).map_err(|e| e.to_string())
}
