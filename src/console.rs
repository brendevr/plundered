use eframe::egui::{self, Color32, RichText};

use crate::style::spaced;
use crate::tools::LogKind;

const MAX_LINES: usize = 1000;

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
        if self.lines.len() > MAX_LINES {
            let excess = self.lines.len() - MAX_LINES;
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
        .fill(Color32::from_rgb(0x1e, 0x1f, 0x29))
        .corner_radius(6.0)
        .inner_margin(spaced(8.0))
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
                                .color(Color32::from_rgb(0x9a, 0xa0, 0xb0)),
                        );
                    }
                    for (kind, line) in lines {
                        let color = match kind {
                            LogKind::Info => Color32::from_rgb(0xe6, 0xe6, 0xf0),
                            LogKind::Ok => Color32::from_rgb(0x7e, 0xe7, 0x87),
                            LogKind::Dim => Color32::from_rgb(0x8b, 0xc8, 0xf5),
                            LogKind::Error => Color32::from_rgb(0xff, 0x7a, 0x7a),
                        };
                        ui.label(RichText::new(line).monospace().color(color));
                    }
                });
        });
}
