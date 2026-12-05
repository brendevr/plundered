mod add_music;
mod dependencies;
mod no_internet;
mod preferences;
mod question;
mod quit;

pub(super) use add_music::{AddPrompt, AddStage};
pub(super) use preferences::PreferencesForm;

use eframe::egui::{self, Id, RichText};

use crate::ui::PlunderedApp;
use crate::ui::theme::{LARGE_CONTROLS, MODAL_TITLE_SIZE, use_controls};

pub(super) fn modal_title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(MODAL_TITLE_SIZE).strong());
}

pub(super) fn show_modal(
    context: &egui::Context,
    name: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Modal::new(Id::unique(name))
        .frame(egui::Frame::popup(&context.global_style()))
        .show(context, |ui| {
            use_controls(ui.style_mut(), &LARGE_CONTROLS);
            add_contents(ui);
        });
}

impl PlunderedApp {
    pub(super) fn modals(&mut self, context: &egui::Context) {
        if self.no_internet.is_some() {
            self.no_internet_modal(context);
        } else if self.dependency_job.as_ref().is_some_and(|job| job.visible) {
            self.dependency_modal(context);
        } else if self.quit_confirm {
            self.quit_modal(context);
        } else if self.question.is_some() {
            self.question_modal(context);
        } else if self.add_prompt.is_some() {
            self.add_modal(context);
        } else if self.preferences.is_some() {
            self.preferences_modal(context);
        }
    }
}
