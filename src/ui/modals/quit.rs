use eframe::egui;

use crate::ui::PlunderedApp;
use crate::ui::layout::centered_row;
use crate::ui::modals::show_modal;
use crate::ui::theme::GAP_REGULAR;

impl PlunderedApp {
    pub(in crate::ui) fn quit_modal(&mut self, context: &egui::Context) {
        let mut quit = false;
        let mut cancel = false;
        show_modal(context, "quit", |ui| {
            ui.set_width(416.0);
            ui.label("Downloads are still in progress. Quit anyway?");
            ui.add_space(GAP_REGULAR);
            centered_row(ui, "quit_buttons", |ui| {
                quit = ui.button("Quit").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel {
            self.quit_confirm = false;
        }
        if quit {
            self.quit_confirm = false;
            self.allow_close = true;
            self.stop_download();
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}
