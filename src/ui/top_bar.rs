use eframe::egui::{self, Align, Id, Layout};

use crate::ui::jobs::DependencyJob;
use crate::ui::layout::{remember_length, remembered_length};
use crate::ui::modals::{AddPrompt, PreferencesForm};
use crate::ui::theme::{LARGE_CONTROLS, menu_bar_style, menu_item_style, use_controls};
use crate::ui::{Page, PlunderedApp};

impl PlunderedApp {
    pub(super) fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().style(menu_bar_style).ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                menu_item_style(ui.style_mut());
                if ui.button("Preferences").clicked() {
                    self.preferences = Some(PreferencesForm {
                        color_scheme: self.settings.color_scheme,
                        folder: self.settings.download_folder.display().to_string(),
                        error: None,
                    });
                }
                if ui.button("Update").clicked() && self.dependency_job.is_none() {
                    self.dependency_job = Some(DependencyJob::new(true, true));
                }
                if ui.button(self.console_toggle_label()).clicked() {
                    self.console_open = !self.console_open;
                }
            });
        });
    }

    pub(super) fn console_toggle_label(&self) -> &'static str {
        if self.console_open {
            "Hide Console"
        } else {
            "Show Console"
        }
    }

    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui) {
        use_controls(ui.style_mut(), &LARGE_CONTROLS);
        let full_width = ui.available_rect_before_wrap().x_range();
        let add_music = ui.horizontal(|ui| {
            if ui.button("Add Music").clicked() {
                self.add_prompt = Some(AddPrompt::new());
            }
        });
        let row = egui::Rect::from_x_y_ranges(full_width, add_music.response.rect.y_range());
        let switcher_width_id = Id::unique("page_switcher");
        let switcher_rect = egui::Rect::from_center_size(
            row.center(),
            egui::vec2(remembered_length(ui, switcher_width_id), row.height()),
        );
        let switcher = ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(switcher_rect)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.selectable_value(&mut self.page, Page::Home, "Home");
                ui.selectable_value(&mut self.page, Page::Queue, "Queue");
            },
        );
        remember_length(ui, switcher_width_id, switcher.response.rect.width());
    }
}
