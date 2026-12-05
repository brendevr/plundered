use eframe::egui::{self, Color32, RichText};

use crate::ui::PlunderedApp;
use crate::ui::layout::vertically_centered;
use crate::ui::modals::AddPrompt;
use crate::ui::theme::{EXTRA_LARGE_CONTROLS, GAP_HUGE, GAP_SMALL, use_controls};

const HOME_LOGO_SIZE: f32 = 256.0;

impl PlunderedApp {
    pub(super) fn home_page(&mut self, ui: &mut egui::Ui) {
        vertically_centered(ui, "home_content", |ui| {
            let (logo_rect, _) =
                ui.allocate_exact_size(egui::Vec2::splat(HOME_LOGO_SIZE), egui::Sense::hover());
            let shadow = self.icons.logo_shadow(ui.ctx(), HOME_LOGO_SIZE);
            let shadow_alpha = if ui.visuals().dark_mode { 190 } else { 60 };
            let shadow_rect = egui::Rect::from_center_size(
                logo_rect.center() + egui::vec2(0.0, HOME_LOGO_SIZE * 0.025),
                shadow.size().unwrap_or(logo_rect.size()),
            );
            shadow
                .tint(Color32::from_black_alpha(shadow_alpha))
                .paint_at(ui, shadow_rect);
            self.icons
                .logo(ui.ctx(), HOME_LOGO_SIZE)
                .paint_at(ui, logo_rect);
            ui.add_space(GAP_HUGE);
            ui.label(RichText::new("Download Music").size(28.0).strong());
            ui.add_space(GAP_SMALL);
            ui.label(
                RichText::new("Add some music to get started.")
                    .size(15.0)
                    .weak(),
            );
            ui.add_space(GAP_HUGE);
            let clicked = ui
                .scope(|ui| {
                    use_controls(ui.style_mut(), &EXTRA_LARGE_CONTROLS);
                    ui.button("Add Music").clicked()
                })
                .inner;
            if clicked {
                self.add_prompt = Some(AddPrompt::new());
            }
        });
    }
}
