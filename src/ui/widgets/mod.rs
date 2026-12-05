pub mod checkbox;
pub mod console;
pub mod loading_dots;

use eframe::egui;

const SPINNER_SIZE: f32 = 32.0;

pub(super) fn paint_spinner(ui: &egui::Ui, center: egui::Pos2) {
    let spinner_rect = egui::Rect::from_center_size(center, egui::Vec2::splat(SPINNER_SIZE));
    egui::Spinner::new()
        .size(SPINNER_SIZE)
        .paint_at(ui, spinner_rect);
}

pub(super) fn square_icon_button(
    ui: &mut egui::Ui,
    icon: egui::Image<'static>,
    side: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);
        ui.painter().rect(
            rect,
            visuals.corner_radius,
            visuals.weak_bg_fill,
            visuals.bg_stroke,
            egui::StrokeKind::Inside,
        );
        let icon_size = icon.size().unwrap_or(egui::Vec2::splat(side));
        icon.tint(visuals.text_color())
            .paint_at(ui, egui::Rect::from_center_size(rect.center(), icon_size));
    }
    response
}
