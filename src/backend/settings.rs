use std::path::PathBuf;

use eframe::egui;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorScheme {
    Dark,
    Light,
    System,
}

impl ColorScheme {
    pub const ALL: [Self; 3] = [Self::Dark, Self::Light, Self::System];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::System => "System",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::System => "system",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scheme| scheme.key() == key)
    }

    pub fn theme_preference(self) -> egui::ThemePreference {
        match self {
            Self::Dark => egui::ThemePreference::Dark,
            Self::Light => egui::ThemePreference::Light,
            Self::System => egui::ThemePreference::System,
        }
    }
}

pub struct Settings {
    pub download_folder: PathBuf,
    pub color_scheme: ColorScheme,
}

fn settings_path() -> PathBuf {
    crate::backend::tools::data_directory().join("settings.json")
}

fn default_folder() -> PathBuf {
    dirs::audio_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Music")))
        .unwrap_or_else(|| PathBuf::from("Music"))
}

impl Settings {
    pub fn load() -> Self {
        let stored = std::fs::read_to_string(settings_path())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or(Value::Null);
        Self::from_value(&stored)
    }

    fn from_value(value: &Value) -> Self {
        let download_folder = value["download_folder"]
            .as_str()
            .map(PathBuf::from)
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(default_folder);
        let color_scheme = value["color_scheme"]
            .as_str()
            .and_then(ColorScheme::from_key)
            .unwrap_or(ColorScheme::System);
        Self {
            download_folder,
            color_scheme,
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = settings_path();
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        let value = json!({
            "download_folder": self.download_folder.to_string_lossy(),
            "color_scheme": self.color_scheme.key(),
        });
        crate::backend::files::write(&path, value.to_string().as_bytes())
    }
}
