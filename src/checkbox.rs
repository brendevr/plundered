use eframe::egui::{
    self, Color32, CornerRadius, Sense, Stroke, TextStyle, TextWrapMode, WidgetText, pos2, vec2,
};

use crate::loading_dots::LOADING_BLUE;

const CHECK_POINTS: [(f32, f32); 3] = [(0.22, 0.52), (0.42, 0.72), (0.78, 0.30)];
const CHECK_THICKNESS_FRACTION: f32 = 0.14;
const BOX_CORNER_FRACTION: f32 = 0.2;
const CHECKED_FILL: Color32 = LOADING_BLUE;
const CHECKED_HOVER_FILL: Color32 = Color32::from_rgb(0x55, 0xa0, 0xf2);
const CHECKED_PRESSED_FILL: Color32 = Color32::from_rgb(0x2f, 0x78, 0xcc);
const CHECK_COLOR: Color32 = Color32::WHITE;

pub fn checkbox(ui: &mut egui::Ui, checked: &mut bool, text: &str) -> egui::Response {
    let box_side = ui.spacing().icon_width;
    let gap = ui.spacing().icon_spacing;
    let galley = WidgetText::from(text).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Button,
    );
    let height = box_side
        .max(galley.size().y)
        .max(ui.spacing().interact_size.y);
    let desired_size = vec2(box_side + gap + galley.size().x, height);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, Sense::click());
    if response.clicked() {
        *checked = !*checked;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *checked, text)
    });

    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);
        let box_rect = egui::Rect::from_center_size(
            pos2(rect.left() + box_side / 2.0, rect.center().y),
            egui::Vec2::splat(box_side),
        );
        let corner_radius = CornerRadius::same((box_side * BOX_CORNER_FRACTION).round() as u8);
        let painter = ui.painter();
        if *checked {
            let fill = if response.is_pointer_button_down_on() {
                CHECKED_PRESSED_FILL
            } else if response.hovered() {
                CHECKED_HOVER_FILL
            } else {
                CHECKED_FILL
            };
            painter.rect_filled(box_rect, corner_radius, fill);
            let thickness = box_side * CHECK_THICKNESS_FRACTION;
            let points: Vec<egui::Pos2> = CHECK_POINTS
                .iter()
                .map(|&(x, y)| box_rect.min + vec2(x, y) * box_side)
                .collect();
            for &point in &points {
                painter.circle_filled(point, thickness / 2.0, CHECK_COLOR);
            }
            painter.line(points, Stroke::new(thickness, CHECK_COLOR));
        } else {
            painter.rect(
                box_rect,
                corner_radius,
                visuals.bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        painter.galley(
            pos2(
                box_rect.right() + gap,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            visuals.text_color(),
        );
    }
    response
}
