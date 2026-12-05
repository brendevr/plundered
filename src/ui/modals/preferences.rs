use std::path::PathBuf;

use eframe::egui;

use crate::backend::settings::ColorScheme;
use crate::ui::PlunderedApp;
use crate::ui::layout::centered_row;
use crate::ui::modals::{modal_title, show_modal};
use crate::ui::theme::{ERROR_RED, GAP_MEDIUM, GAP_REGULAR};

pub(in crate::ui) struct PreferencesForm {
    pub(in crate::ui) color_scheme: ColorScheme,
    pub(in crate::ui) folder: String,
    pub(in crate::ui) error: Option<String>,
}

impl PlunderedApp {
    pub(in crate::ui) fn preferences_modal(&mut self, context: &egui::Context) {
        let Some(preferences) = &mut self.preferences else {
            return;
        };
        let mut save = false;
        let mut cancel = false;
        show_modal(context, "preferences", |ui| {
            ui.set_width(560.0);
            modal_title(ui, "Preferences");
            ui.add_space(GAP_MEDIUM);
            ui.label("Color Scheme");
            egui::ComboBox::from_id_salt("color_scheme")
                .selected_text(preferences.color_scheme.label())
                .show_ui(ui, |ui| {
                    for scheme in ColorScheme::ALL {
                        ui.selectable_value(&mut preferences.color_scheme, scheme, scheme.label());
                    }
                });
            ui.add_space(GAP_MEDIUM);
            ui.label("Download folder");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut preferences.folder).desired_width(416.0));
                if ui.button("Browse...").clicked() {
                    let mut dialog = rfd::FileDialog::new();
                    let current = PathBuf::from(&preferences.folder);
                    if current.is_dir() {
                        dialog = dialog.set_directory(current);
                    }
                    if let Some(folder) = dialog.pick_folder() {
                        preferences.folder = folder.display().to_string();
                    }
                }
            });
            if let Some(error) = &preferences.error {
                ui.colored_label(ERROR_RED, error);
            }
            ui.add_space(GAP_REGULAR);
            centered_row(ui, "preferences_buttons", |ui| {
                save = ui.button("Save").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel {
            self.preferences = None;
        } else if save {
            let folder = preferences.folder.trim();
            if folder.is_empty() {
                preferences.error = Some("Please choose a download folder.".into());
                return;
            }
            self.settings.download_folder = PathBuf::from(folder);
            self.settings.color_scheme = preferences.color_scheme;
            context.set_theme(self.settings.color_scheme.theme_preference());
            match self.settings.save() {
                Ok(()) => self.preferences = None,
                Err(error) => {
                    preferences.error = Some(format!("Could not save preferences: {error}"))
                }
            }
        }
    }
}
