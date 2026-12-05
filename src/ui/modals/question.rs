use eframe::egui;

use crate::backend::urlclean::CleanUrl;
use crate::ui::PlunderedApp;
use crate::ui::layout::centered_row;
use crate::ui::modals::{AddPrompt, show_modal};
use crate::ui::theme::GAP_REGULAR;

impl PlunderedApp {
    pub(in crate::ui) fn question_modal(&mut self, context: &egui::Context) {
        let Some((url, crop)) = self.question.clone() else {
            return;
        };
        let mut choice: Option<Option<CleanUrl>> = None;
        show_modal(context, "question", |ui| {
            ui.set_width(464.0);
            ui.label("This link is a song inside a playlist. What would you like to add?");
            ui.add_space(GAP_REGULAR);
            centered_row(ui, "question_buttons", |ui| {
                if ui.button("Whole Playlist").clicked() {
                    choice = Some(url.just_list());
                }
                if ui.button("Just This Song").clicked() {
                    choice = Some(url.just_video());
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(None);
                }
            });
        });
        match choice {
            Some(Some(clean)) => {
                self.question = None;
                self.add_prompt = Some(AddPrompt::submitted(clean.to_url(), crop));
            }
            Some(None) => self.question = None,
            None => {}
        }
    }
}
