use std::path::PathBuf;

use serde_json::{Value, json};

pub struct Settings {
    pub download_folder: PathBuf,
}

fn settings_path() -> PathBuf {
    crate::tools::data_directory().join("settings.json")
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
            .and_then(|value| value["download_folder"].as_str().map(PathBuf::from))
            .filter(|path| !path.as_os_str().is_empty());
        Self {
            download_folder: stored.unwrap_or_else(default_folder),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = settings_path();
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        let value = json!({ "download_folder": self.download_folder.to_string_lossy() });
        std::fs::write(&path, value.to_string())
            .map_err(|error| format!("{}: {error}", path.display()))
    }
}
