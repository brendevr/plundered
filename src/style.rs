use eframe::egui::{self, Margin};

pub const SPACING_SCALE: f32 = 1.08;

pub fn spaced(points: f32) -> f32 {
    points * SPACING_SCALE
}

pub fn spaced_margin(points: i8) -> i8 {
    if points <= 0 {
        return points;
    }
    let scaled = (f32::from(points) * SPACING_SCALE).round();
    scaled.max(f32::from(points) + 1.0).min(f32::from(i8::MAX)) as i8
}

pub fn spaced_symmetric_margin(horizontal: i8, vertical: i8) -> Margin {
    Margin::symmetric(spaced_margin(horizontal), spaced_margin(vertical))
}

fn scale_margin(margin: &mut Margin) {
    margin.left = spaced_margin(margin.left);
    margin.right = spaced_margin(margin.right);
    margin.top = spaced_margin(margin.top);
    margin.bottom = spaced_margin(margin.bottom);
}

pub fn apply_spacing_scale(style: &mut egui::Style) {
    let spacing = &mut style.spacing;
    spacing.item_spacing *= SPACING_SCALE;
    spacing.button_padding *= SPACING_SCALE;
    spacing.indent *= SPACING_SCALE;
    spacing.icon_spacing *= SPACING_SCALE;
    spacing.menu_spacing *= SPACING_SCALE;
    scale_margin(&mut spacing.window_margin);
    scale_margin(&mut spacing.menu_margin);
}

const MENU_BUTTON_PADDING: egui::Vec2 = egui::vec2(6.0, 4.0);
const MENU_CORNER_RADIUS: u8 = 4;

pub fn menu_bar_style(style: &mut egui::Style) {
    egui::containers::menu::menu_style(style);
    menu_item_style(style);
}

pub fn menu_item_style(style: &mut egui::Style) {
    style.spacing.button_padding = MENU_BUTTON_PADDING * SPACING_SCALE;
    let radius = egui::CornerRadius::same(MENU_CORNER_RADIUS);
    let widgets = &mut style.visuals.widgets;
    for visuals in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        visuals.corner_radius = radius;
    }
}

pub fn enlarge_widgets(style: &mut egui::Style, factor: f32) {
    style.spacing.button_padding *= factor;
    style.spacing.interact_size *= factor;
    for font in style.text_styles.values_mut() {
        font.size *= factor;
    }
}

pub fn enlarge_everything(style: &mut egui::Style, factor: f32) {
    enlarge_widgets(style, factor);
    let spacing = &mut style.spacing;
    spacing.item_spacing *= factor;
    spacing.indent *= factor;
    spacing.icon_width *= factor;
    spacing.icon_width_inner *= factor;
    spacing.icon_spacing *= factor;
    spacing.text_edit_width *= factor;
    spacing.combo_width *= factor;
    spacing.slider_width *= factor;
}

pub fn scale_margin_by(margin: Margin, factor: f32) -> Margin {
    let scale = |points: i8| (f32::from(points) * factor).round().min(f32::from(i8::MAX)) as i8;
    Margin {
        left: scale(margin.left),
        right: scale(margin.right),
        top: scale(margin.top),
        bottom: scale(margin.bottom),
    }
}

pub fn scale_corner_radius_by(radius: egui::CornerRadius, factor: f32) -> egui::CornerRadius {
    let scale = |points: u8| (f32::from(points) * factor).round().min(f32::from(u8::MAX)) as u8;
    egui::CornerRadius {
        nw: scale(radius.nw),
        ne: scale(radius.ne),
        sw: scale(radius.sw),
        se: scale(radius.se),
    }
}
