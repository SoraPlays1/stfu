//! What the microphone, the Overlay and the settings window share.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use crate::detector::{Calibration, SILENCE_DB};
use crate::settings::{Mic, Settings};
use crate::update::UpdateStatus;

#[derive(Clone)]
pub struct Shared(Arc<Mutex<State>>);

pub struct State {
    pub settings: Settings,
    pub file: PathBuf,
    pub paused: bool,
    pub status: MicStatus,
    /// The microphones connected now. Only kept up to date while settings are open.
    pub mics: Vec<Mic>,
    pub level_db: f32,
    pub heard_at: Option<Instant>,
    pub too_loud_at: Option<Instant>,
    /// Set while the Talker is calibrating. There are no Warnings meanwhile.
    pub calibration: Option<Calibration>,
    pub settings_open: bool,
    pub hidden_from_streams: bool,
    pub update: UpdateStatus,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MicStatus {
    NotChosen,
    Paused,
    Listening,
    Missing,
    /// Windows' privacy settings don't allow it.
    Blocked,
    /// Another app has taken the microphone for itself.
    Busy,
    Failed(String),
}

impl Shared {
    pub fn new(settings: Settings, file: PathBuf) -> Self {
        Self(Arc::new(Mutex::new(State {
            settings,
            file,
            paused: false,
            status: MicStatus::NotChosen,
            mics: Vec::new(),
            level_db: SILENCE_DB,
            heard_at: None,
            too_loud_at: None,
            calibration: None,
            settings_open: false,
            hidden_from_streams: true,
            update: UpdateStatus::NotChecked,
        })))
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        // Every change is a simple assignment, so the state is fine even if a thread died.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    /// The microphone that should be open right now.
    pub fn wanted_mic(&self) -> Option<Mic> {
        self.settings.mic.clone().filter(|_| !self.paused)
    }
}
