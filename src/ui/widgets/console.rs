use eframe::egui::{self, RichText};

use crate::backend::tools::LogKind;
use crate::ui::theme::{
    CONSOLE_BACKGROUND, CONSOLE_DIM, CONSOLE_ERROR, CONSOLE_INFO, CONSOLE_OK, CONSOLE_PROMPT,
    GAP_REGULAR, RADIUS_LARGE,
};

pub const INNER_MARGIN: f32 = GAP_REGULAR;

#[derive(Default)]
pub struct ConsoleLog {
    lines: Vec<(LogKind, String)>,
}

impl ConsoleLog {
    pub fn push(&mut self, kind: LogKind, text: String) {
        let replaces_previous = is_progress_line(&text)
            && self
                .lines
                .last()
                .is_some_and(|(_, previous)| is_progress_line(previous));
        if replaces_previous {
            self.lines.pop();
        }
        self.lines.push((kind, text));
    }

    pub fn lines(&self) -> &[(LogKind, String)] {
        &self.lines
    }
}

fn is_progress_line(text: &str) -> bool {
    text.starts_with("[download]") && text.contains('%')
}

pub fn show(ui: &mut egui::Ui, lines: &[(LogKind, String)], height: f32) {
    egui::Frame::new()
        .fill(CONSOLE_BACKGROUND)
        .corner_radius(RADIUS_LARGE)
        .inner_margin(INNER_MARGIN)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(height)
                .auto_shrink(false)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if lines.is_empty() {
                        ui.label(RichText::new("$").monospace().color(CONSOLE_PROMPT));
                    }
                    for (kind, line) in lines {
                        let color = match kind {
                            LogKind::Info => CONSOLE_INFO,
                            LogKind::Ok => CONSOLE_OK,
                            LogKind::Dim => CONSOLE_DIM,
                            LogKind::Error => CONSOLE_ERROR,
                        };
                        ui.label(RichText::new(line).monospace().color(color));
                    }
                });
        });
}
