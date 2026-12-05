use eframe::egui;

use crate::ui::PlunderedApp;
use crate::ui::jobs::spawn_online_check;
use crate::ui::modals::{modal_title, show_modal};
use crate::ui::theme::{GAP_LARGE, GAP_MEDIUM};

impl PlunderedApp {
    pub(in crate::ui) fn no_internet_modal(&mut self, context: &egui::Context) {
        let Some(no_internet) = &mut self.no_internet else {
            return;
        };
        show_modal(context, "no_internet", |ui| {
            ui.set_width(416.0);
            ui.vertical_centered(|ui| {
                ui.add_space(GAP_MEDIUM);
                modal_title(ui, "You'll need internet access to use this app.");
                ui.add_space(GAP_LARGE);
                if no_internet.checking.is_some() {
                    ui.add_enabled(false, egui::Button::new("Retry"));
                    ui.spinner();
                } else if ui.button("Retry").clicked() {
                    no_internet.checking = Some(spawn_online_check());
                }
            });
        });
    }
}
