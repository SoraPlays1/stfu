//! What the Talker has chosen, kept in a file between runs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fs, io};

use serde::{Deserialize, Serialize};

use crate::detector::{Calibrated, HIGHEST_LIMIT_DB, LOWEST_LIMIT_DB};

pub const LINGER_SECONDS: std::ops::RangeInclusive<f32> = 0.5..=10.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mic: Option<Mic>,
    /// Kept per microphone, because the same Voice measures differently on another.
    pub limits: BTreeMap<String, Limit>,
    /// The primary monitor if not set.
    pub monitor: Option<String>,
    pub linger_seconds: f32,
    pub chime: bool,
    /// One the Talker added, or the built-in one if not set.
    pub chime_sound: Option<String>,
    /// From 0 to 1.
    pub chime_volume: f32,
    pub update_automatically: bool,
    /// How strongly the picture behind the settings shows, from 0 to 1.
    pub background_visibility: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mic {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    pub limit_db: f32,
    /// Known once the microphone has been calibrated.
    pub usual_db: Option<f32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mic: None,
            limits: BTreeMap::new(),
            monitor: None,
            linger_seconds: 1.5,
            chime: false,
            chime_sound: None,
            chime_volume: 0.5,
            update_automatically: true,
            background_visibility: 0.35,
        }
    }
}

impl From<Calibrated> for Limit {
    fn from(result: Calibrated) -> Self {
        Self {
            limit_db: result.limit_db,
            usual_db: Some(result.usual_db),
        }
    }
}

impl Settings {
    /// The Limit for the chosen microphone.
    pub fn limit(&self) -> Option<Limit> {
        self.limits.get(&self.mic.as_ref()?.id).copied()
    }

    /// Does nothing until a microphone is chosen.
    pub fn set_limit(&mut self, limit: Limit) {
        if let Some(mic) = &self.mic {
            self.limits.insert(mic.id.clone(), limit.in_range());
        }
    }

    pub fn linger(&self) -> Duration {
        Duration::from_secs_f32(self.linger_seconds)
    }

    /// Settings that can't be read are set aside, not overwritten.
    pub fn load(file: &Path) -> Self {
        let Ok(text) = fs::read_to_string(file) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&text) {
            Ok(settings) => settings.in_range(),
            Err(_) => {
                let _ = fs::rename(file, file.with_extension("unreadable.json"));
                Self::default()
            }
        }
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        // Swapping in a finished file means a crash can't leave half of one.
        let unfinished = file.with_extension("tmp");
        fs::write(&unfinished, serde_json::to_string_pretty(self)?)?;
        fs::rename(&unfinished, file)
    }

    /// Guards against a hand-edited file.
    fn in_range(mut self) -> Self {
        self.linger_seconds = self
            .linger_seconds
            .clamp(*LINGER_SECONDS.start(), *LINGER_SECONDS.end());
        self.chime_volume = self.chime_volume.clamp(0.0, 1.0);
        self.background_visibility = self.background_visibility.clamp(0.0, 1.0);
        for limit in self.limits.values_mut() {
            *limit = limit.in_range();
        }
        self
    }
}

impl Limit {
    fn in_range(self) -> Self {
        Self {
            limit_db: self.limit_db.clamp(LOWEST_LIMIT_DB, HIGHEST_LIMIT_DB),
            ..self
        }
    }
}

pub fn default_file() -> PathBuf {
    let folder = std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
    folder.join("STFU").join("settings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("stfu-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder.join("settings.json")
    }

    fn mic(id: &str) -> Option<Mic> {
        Some(Mic {
            id: id.into(),
            name: format!("Mic {id}"),
        })
    }

    #[test]
    fn come_back_the_same_after_saving() {
        let file = temp("roundtrip");
        let mut settings = Settings {
            mic: mic("a"),
            monitor: Some("screen".into()),
            linger_seconds: 3.0,
            chime: true,
            chime_sound: Some("Air horn".into()),
            chime_volume: 0.8,
            update_automatically: false,
            background_visibility: 0.6,
            ..Default::default()
        };
        settings.set_limit(Limit {
            limit_db: -22.5,
            usual_db: Some(-33.0),
        });
        settings.save(&file).unwrap();
        settings.save(&file).unwrap(); // Replacing an existing file works too.
        assert_eq!(Settings::load(&file), settings);
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn each_microphone_keeps_its_own_limit() {
        let mut settings = Settings {
            mic: mic("a"),
            ..Default::default()
        };
        let limit = |limit_db| Limit {
            limit_db,
            usual_db: None,
        };
        settings.set_limit(limit(-20.0));
        settings.mic = mic("b");
        assert_eq!(settings.limit(), None);
        settings.set_limit(limit(-30.0));
        settings.mic = mic("a");
        assert_eq!(settings.limit(), Some(limit(-20.0)));
    }

    #[test]
    fn unreadable_settings_are_set_aside() {
        let file = temp("unreadable");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "{ not json").unwrap();
        assert_eq!(Settings::load(&file), Settings::default());
        let kept = fs::read_to_string(file.with_extension("unreadable.json")).unwrap();
        assert_eq!(kept, "{ not json");
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn missing_and_silly_values_are_repaired() {
        let file = temp("silly");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            &file,
            r#"{"linger_seconds": -5, "chime_volume": 7, "background_visibility": -1,
                "limits": {"a": {"limit_db": 900}}}"#,
        )
        .unwrap();
        let settings = Settings::load(&file);
        assert_eq!(settings.linger_seconds, 0.5);
        assert_eq!(settings.limits["a"].limit_db, HIGHEST_LIMIT_DB);
        assert_eq!(settings.chime_volume, 1.0);
        assert_eq!(settings.background_visibility, 0.0);
        assert!(!settings.chime && settings.update_automatically);
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
