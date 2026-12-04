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

pub fn menu_bar_style(style: &mut egui::Style) {
    egui::containers::menu::menu_style(style);
    style.spacing.button_padding *= SPACING_SCALE;
    style.spacing.button_padding.x *= 3.0;
}

pub fn enlarge_widgets(style: &mut egui::Style, factor: f32) {
    style.spacing.button_padding *= factor;
    style.spacing.interact_size *= factor;
    for font in style.text_styles.values_mut() {
        font.size *= factor;
    }
}
