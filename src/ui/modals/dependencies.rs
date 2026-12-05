use eframe::egui;

use crate::backend::tools::{self, LogKind};
use crate::ui::PlunderedApp;
use crate::ui::layout::centered_row;
use crate::ui::modals::{modal_title, show_modal};
use crate::ui::theme::{ERROR_RED, GAP_MEDIUM};

impl PlunderedApp {
    pub(in crate::ui) fn dependency_modal(&mut self, context: &egui::Context) {
        let tools_exist = self.tools_exist();
        let Some(job) = &mut self.dependency_job else {
            return;
        };
        let mut retry = false;
        let mut close = false;
        show_modal(context, "deps", |ui| {
            ui.set_width(640.0);
            modal_title(ui, "Downloading App Dependencies...");
            ui.add_space(GAP_MEDIUM);
            ui.add(egui::ProgressBar::new(job.progress).show_percentage());
            if let Some(error) = &job.failed {
                ui.add_space(GAP_MEDIUM);
                ui.colored_label(ERROR_RED, format!("Error: {error}"));
                if job.failure_check.is_none() {
                    centered_row(ui, "dependency_buttons", |ui| {
                        if ui.button("Retry").clicked() {
                            retry = true;
                        }
                        if tools_exist && ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                }
            }
        });
        if retry {
            job.failed = None;
            job.progress = 0.0;
            self.log.push(LogKind::Info, "Retrying...".into());
        }
        if close {
            self.dependency_job = None;
            self.tools = tools::tool_paths();
            self.tools_ready = true;
        }
    }
}
