use eframe::egui::{self, Align, Id, Layout};

const CONTENT_WIDTH_FRACTION: f32 = 0.865;

pub(super) fn inset_content(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let window_width = ui.ctx().content_rect().width();
    let side_inset = window_width * (1.0 - CONTENT_WIDTH_FRACTION) / 2.0;
    let available = ui.max_rect();
    let inset = side_inset.min((available.width() - 1.0).max(0.0) / 2.0);
    let content_rect = available.shrink2(egui::vec2(inset, 0.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), add_contents);
}

pub(super) fn remembered_length(ui: &egui::Ui, id: Id) -> f32 {
    ui.data(|data| data.get_temp::<f32>(id)).unwrap_or(0.0)
}

pub(super) fn remember_length(ui: &egui::Ui, id: Id, measured: f32) {
    if (measured - remembered_length(ui, id)).abs() > 0.5 {
        ui.data_mut(|data| data.insert_temp(id, measured));
        ui.ctx().request_discard("measured content size changed");
    }
}

pub(super) fn centered_row<R>(
    ui: &mut egui::Ui,
    id_salt: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let width_id = Id::unique(id_salt);
    let row_height = ui.spacing().interact_size.y;
    let row = ui
        .vertical_centered(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(remembered_length(ui, width_id), row_height),
                Layout::left_to_right(Align::Center),
                add_contents,
            )
        })
        .inner;
    remember_length(ui, width_id, row.response.rect.width());
    row.inner
}

pub(super) fn centered_row_width(ui: &egui::Ui, id_salt: &str) -> f32 {
    remembered_length(ui, Id::unique(id_salt))
}

pub(super) fn vertically_centered(
    ui: &mut egui::Ui,
    id_salt: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let height_id = Id::unique(id_salt);
    let free_height = ui.available_height() - remembered_length(ui, height_id);
    ui.add_space((free_height / 2.0).max(0.0));
    let content = ui.vertical_centered(add_contents);
    remember_length(ui, height_id, content.response.rect.height());
}

pub(super) fn fit_inside(area: egui::Rect, aspect: f32) -> egui::Rect {
    let size = if aspect >= area.aspect_ratio() {
        egui::vec2(area.width(), area.width() / aspect)
    } else {
        egui::vec2(area.height() * aspect, area.height())
    };
    egui::Rect::from_center_size(area.center(), size)
}
