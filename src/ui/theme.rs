use eframe::egui::{self, Color32, CornerRadius, Margin, TextStyle, Vec2, vec2};

pub const GAP_TINY: f32 = 2.0;
pub const GAP_SMALL: f32 = 4.0;
pub const GAP_MEDIUM: f32 = 6.0;
pub const GAP_REGULAR: f32 = 9.0;
pub const GAP_LARGE: f32 = 12.0;
pub const GAP_HUGE: f32 = 16.0;
pub const GAP_SCREEN: f32 = 32.0;

pub const RADIUS_SMALL: f32 = 3.0;
pub const RADIUS_MEDIUM: f32 = 4.0;
pub const RADIUS_LARGE: f32 = 6.0;
pub const RADIUS_FLOATING: f32 = 14.0;

pub const MODAL_TITLE_SIZE: f32 = 22.0;

pub const SUCCESS_GREEN: Color32 = Color32::from_rgb(0x2e, 0xb8, 0x4b);
pub const ERROR_RED: Color32 = Color32::from_rgb(0xe0, 0x40, 0x40);
pub const ACCENT_BLUE: Color32 = Color32::from_rgb(0x3b, 0x8e, 0xea);
pub const ACCENT_BLUE_HOVERED: Color32 = Color32::from_rgb(0x55, 0xa0, 0xf2);
pub const ACCENT_BLUE_PRESSED: Color32 = Color32::from_rgb(0x2f, 0x78, 0xcc);
pub const BACKDROP: Color32 = Color32::from_black_alpha(200);

pub const CONSOLE_BACKGROUND: Color32 = Color32::from_rgb(0x23, 0x26, 0x27);
pub const CONSOLE_PROMPT: Color32 = Color32::from_rgb(0x7f, 0x8c, 0x8d);
pub const CONSOLE_INFO: Color32 = Color32::from_rgb(0xfc, 0xfc, 0xfc);
pub const CONSOLE_OK: Color32 = Color32::from_rgb(0x1c, 0xdc, 0x9a);
pub const CONSOLE_DIM: Color32 = Color32::from_rgb(0x3d, 0xae, 0xe9);
pub const CONSOLE_ERROR: Color32 = Color32::from_rgb(0xed, 0x15, 0x15);

const ITEM_SPACING: Vec2 = vec2(GAP_REGULAR, GAP_SMALL);
const WINDOW_MARGIN: f32 = GAP_MEDIUM;
const INDENT: f32 = 20.0;
const MENU_ITEM_PADDING: Vec2 = vec2(GAP_MEDIUM, GAP_SMALL);

pub struct ControlSize {
    pub text: f32,
    pub padding: Vec2,
    pub minimum: Vec2,
    pub icon: f32,
    pub icon_inner: f32,
    pub icon_spacing: f32,
    pub combo_width: f32,
}

pub const REGULAR_CONTROLS: ControlSize = ControlSize {
    text: 13.0,
    padding: vec2(9.0, 2.0),
    minimum: vec2(40.0, 20.0),
    icon: 14.0,
    icon_inner: 8.0,
    icon_spacing: 4.0,
    combo_width: 100.0,
};

pub const LARGE_CONTROLS: ControlSize = ControlSize {
    text: 16.0,
    padding: vec2(11.0, 3.0),
    minimum: vec2(50.0, 25.0),
    icon: 17.0,
    icon_inner: 10.0,
    icon_spacing: 5.0,
    combo_width: 120.0,
};

pub const EXTRA_LARGE_CONTROLS: ControlSize = ControlSize {
    text: 20.0,
    padding: vec2(14.0, 3.0),
    minimum: vec2(60.0, 30.0),
    icon: 21.0,
    icon_inner: 12.0,
    icon_spacing: 6.0,
    combo_width: 150.0,
};

pub fn margin(points: f32) -> Margin {
    Margin::same(points as i8)
}

pub fn symmetric_margin(horizontal: f32, vertical: f32) -> Margin {
    Margin::symmetric(horizontal as i8, vertical as i8)
}

pub fn base_style(style: &mut egui::Style) {
    let spacing = &mut style.spacing;
    spacing.item_spacing = ITEM_SPACING;
    spacing.indent = INDENT;
    spacing.menu_spacing = GAP_TINY;
    spacing.window_margin = margin(WINDOW_MARGIN);
    spacing.menu_margin = margin(WINDOW_MARGIN);
    use_controls(style, &REGULAR_CONTROLS);
}

pub fn use_controls(style: &mut egui::Style, size: &ControlSize) {
    for text_style in [TextStyle::Body, TextStyle::Button, TextStyle::Monospace] {
        if let Some(font) = style.text_styles.get_mut(&text_style) {
            font.size = size.text;
        }
    }
    let spacing = &mut style.spacing;
    spacing.button_padding = size.padding;
    spacing.interact_size = size.minimum;
    spacing.icon_width = size.icon;
    spacing.icon_width_inner = size.icon_inner;
    spacing.icon_spacing = size.icon_spacing;
    spacing.combo_width = size.combo_width;
}

pub fn menu_bar_style(style: &mut egui::Style) {
    egui::containers::menu::menu_style(style);
    menu_item_style(style);
}

pub fn menu_item_style(style: &mut egui::Style) {
    style.spacing.button_padding = MENU_ITEM_PADDING;
    let radius = CornerRadius::same(RADIUS_MEDIUM as u8);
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
