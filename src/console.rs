use eframe::egui::{self, Color32, RichText};

use crate::style::spaced;
use crate::tools::LogKind;

const MAX_LINES: usize = 1000;
pub const INNER_MARGIN: f32 = 8.0;

pub struct ConsoleLog {
    lines: Vec<(LogKind, String)>,
    limit: Option<usize>,
}

impl Default for ConsoleLog {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            limit: Some(MAX_LINES),
        }
    }
}

impl ConsoleLog {
    pub fn unlimited() -> Self {
        Self {
            lines: Vec::new(),
            limit: None,
        }
    }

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
        if let Some(limit) = self.limit.filter(|limit| self.lines.len() > *limit) {
            let excess = self.lines.len() - limit;
            self.lines.drain(..excess);
        }
    }

    pub fn lines(&self) -> &[(LogKind, String)] {
        &self.lines
    }
}

fn is_progress_line(text: &str) -> bool {
    text.starts_with("[download]") && text.contains('%')
}

#[derive(Default)]
pub struct LineSplitter {
    pending: Vec<u8>,
}

impl LineSplitter {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        for &byte in bytes {
            if byte == b'\n' || byte == b'\r' {
                self.take_line(&mut lines);
            } else {
                self.pending.push(byte);
            }
        }
        lines
    }

    pub fn finish(&mut self) -> Vec<String> {
        let mut lines = Vec::new();
        self.take_line(&mut lines);
        lines
    }

    fn take_line(&mut self, lines: &mut Vec<String>) {
        if !self.pending.is_empty() {
            let line = String::from_utf8_lossy(&self.pending)
                .trim_end()
                .to_string();
            if !line.is_empty() {
                lines.push(line);
            }
            self.pending.clear();
        }
    }
}

pub enum ConsoleHeight {
    UpTo(f32),
    Exactly(f32),
}

pub fn show(ui: &mut egui::Ui, lines: &[(LogKind, String)], height: ConsoleHeight) {
    let (max_height, shrink) = match height {
        ConsoleHeight::UpTo(height) => (height, true),
        ConsoleHeight::Exactly(height) => (height, false),
    };
    egui::Frame::new()
        .fill(Color32::from_rgb(0x23, 0x26, 0x27))
        .corner_radius(6.0)
        .inner_margin(spaced(INNER_MARGIN))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(max_height)
                .auto_shrink([false, shrink])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if lines.is_empty() {
                        ui.label(
                            RichText::new("$")
                                .monospace()
                                .color(Color32::from_rgb(0x7f, 0x8c, 0x8d)),
                        );
                    }
                    for (kind, line) in lines {
                        let color = match kind {
                            LogKind::Info => Color32::from_rgb(0xfc, 0xfc, 0xfc),
                            LogKind::Ok => Color32::from_rgb(0x1c, 0xdc, 0x9a),
                            LogKind::Dim => Color32::from_rgb(0x3d, 0xae, 0xe9),
                            LogKind::Error => Color32::from_rgb(0xed, 0x15, 0x15),
                        };
                        ui.label(RichText::new(line).monospace().color(color));
                    }
                });
        });
}
