use std::f32::consts::TAU;

use eframe::egui::{self, Color32, Sense, Vec2};

const DOT_COUNT: usize = 5;
const LOOP_SECONDS: f64 = 1.6;
const DOT_DELAY_SECONDS: f64 = 0.09;
const DOT_RADIUS_FRACTION: f32 = 0.11;

pub const LOADING_BLUE: Color32 = Color32::from_rgb(0x3b, 0x8e, 0xea);

fn eased(progress: f32) -> f32 {
    let progress = progress.clamp(0.0, 1.0);
    if progress < 0.5 {
        4.0 * progress * progress * progress
    } else {
        1.0 - (-2.0 * progress + 2.0).powi(3) / 2.0
    }
}

pub fn dot_angle(seconds: f64, dot_index: usize) -> f32 {
    let delayed = seconds - dot_index as f64 * DOT_DELAY_SECONDS;
    let progress = delayed.rem_euclid(LOOP_SECONDS) / LOOP_SECONDS;
    eased(progress as f32) * TAU
}

pub fn show(ui: &mut egui::Ui, size: Vec2, diameter: f32, color: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let seconds = ui.input(|input| input.time);
        let dot_radius = diameter * DOT_RADIUS_FRACTION;
        let orbit_radius = diameter / 2.0 - dot_radius;
        let center = rect.center();
        for dot_index in 0..DOT_COUNT {
            let angle = dot_angle(seconds, dot_index);
            let offset = egui::vec2(angle.sin(), -angle.cos()) * orbit_radius;
            ui.painter()
                .circle_filled(center + offset, dot_radius, color);
        }
        ui.ctx().request_repaint();
    }
    response
}
