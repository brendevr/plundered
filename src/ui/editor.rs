use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::{self, Align, Align2, Color32, Id, Layout};

use crate::backend::crop::{self, AspectRatio, CropHandle};
use crate::backend::normalized::{self, NormalizedImage};
use crate::ui::layout::{centered_row, centered_row_width};
use crate::ui::theme::{
    BACKDROP, ERROR_RED, EXTRA_LARGE_CONTROLS, GAP_HUGE, GAP_REGULAR, GAP_SCREEN, RADIUS_LARGE,
    use_controls,
};
use crate::ui::viewer::{VIEWER_HEIGHT_FRACTION, Viewer};
use crate::ui::widgets::paint_spinner;
use crate::ui::{PLACEHOLDER_ASPECT, PlunderedApp};

const CROP_GRAB_DISTANCE: f32 = 10.0;

const CROP_HANDLE_SIZE: f32 = 9.0;

const CHANGE_IMAGE_BUTTON_WIDTH: f32 = 200.0;

const EDITOR_BUTTON_WIDTH: f32 = 128.0;

const EDITOR_ROW_GAP: f32 = GAP_HUGE;

const ASPECT_COMBO_WIDTH: f32 = 104.0;

const EDITOR_TOP_TOOLBAR: &str = "editor_top_toolbar";

const PICKABLE_IMAGE_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

pub(super) struct ImageEditor {
    pub(super) image: Option<Arc<NormalizedImage>>,
    pub(super) crop_rect: egui::Rect,
    pub(super) aspect: AspectRatio,
    pub(super) picked: bool,
    pub(super) drag: Option<(CropHandle, egui::Rect)>,
    pub(super) loading: Option<Receiver<Result<NormalizedImage, String>>>,
    pub(super) error: Option<String>,
}

impl ImageEditor {
    fn pick_image(&mut self, context: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Images", &PICKABLE_IMAGE_EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        let (sender, receiver) = channel();
        let context = context.clone();
        std::thread::spawn(move || {
            let _ = sender.send(normalized::load_file(&path));
            context.request_repaint();
        });
        self.loading = Some(receiver);
        self.error = None;
    }

    fn poll_loading(&mut self) {
        let Some(receiver) = &self.loading else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Could not load the image".into()),
        };
        self.loading = None;
        match result {
            Ok(image) => {
                self.crop_rect = crop::starting(self.aspect.ratio(), image.width, image.height);
                self.image = Some(Arc::new(image));
                self.picked = true;
                self.drag = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn reset_crop(&mut self) {
        self.drag = None;
        self.aspect = AspectRatio::Square;
        if let Some(image) = &self.image {
            self.crop_rect = crop::starting(self.aspect.ratio(), image.width, image.height);
        }
    }

    fn apply_aspect(&mut self) {
        self.drag = None;
        if let (Some(ratio), Some(image)) = (self.aspect.ratio(), &self.image) {
            self.crop_rect = crop::with_aspect(self.crop_rect, ratio, image.width, image.height);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorOutcome {
    Save,
    Cancel,
}

fn crop_canvas(
    ui: &mut egui::Ui,
    editor: &mut ImageEditor,
    image: &NormalizedImage,
    texture_id: egui::TextureId,
    image_rect: egui::Rect,
) {
    let scale = image_rect.width() / image.width.max(1) as f32;
    let to_screen = |crop_rect: egui::Rect| {
        egui::Rect::from_min_max(
            image_rect.min + crop_rect.min.to_vec2() * scale,
            image_rect.min + crop_rect.max.to_vec2() * scale,
        )
    };
    let response = ui.interact(
        image_rect.expand(CROP_GRAB_DISTANCE),
        Id::unique("crop_canvas"),
        egui::Sense::click_and_drag(),
    );
    let (press_origin, pointer) =
        ui.input(|input| (input.pointer.press_origin(), input.pointer.interact_pos()));
    if response.drag_started() {
        let crop_on_screen = to_screen(editor.crop_rect);
        editor.drag = press_origin
            .and_then(|origin| crop::handle_at(crop_on_screen, origin, CROP_GRAB_DISTANCE))
            .map(|handle| (handle, editor.crop_rect));
    }
    if let (Some((handle, start)), Some(origin), Some(pointer)) =
        (editor.drag, press_origin, pointer)
    {
        let delta = (pointer - origin) / scale;
        editor.crop_rect = match editor.aspect.ratio() {
            Some(ratio) => {
                crop::dragged_with_aspect(start, handle, delta, ratio, image.width, image.height)
            }
            None => crop::dragged(start, handle, delta, image.width, image.height),
        };
    }
    if response.drag_stopped() || !response.dragged() {
        editor.drag = None;
    }

    let crop_on_screen = to_screen(editor.crop_rect);
    let active = match editor.drag {
        Some((handle, _)) => Some((handle, true)),
        None => response
            .hover_pos()
            .and_then(|position| crop::handle_at(crop_on_screen, position, CROP_GRAB_DISTANCE))
            .map(|handle| (handle, false)),
    };
    if let Some((handle, dragging)) = active {
        ui.ctx().set_cursor_icon(handle.cursor(dragging));
    }

    egui::Image::from_texture(egui::load::SizedTexture::new(texture_id, image_rect.size()))
        .paint_at(ui, image_rect);
    let painter = ui.painter();
    let dim = Color32::from_black_alpha(160);
    let outside = [
        egui::Rect::from_min_max(
            image_rect.min,
            egui::pos2(image_rect.max.x, crop_on_screen.min.y),
        ),
        egui::Rect::from_min_max(
            egui::pos2(image_rect.min.x, crop_on_screen.max.y),
            image_rect.max,
        ),
        egui::Rect::from_min_max(
            egui::pos2(image_rect.min.x, crop_on_screen.min.y),
            egui::pos2(crop_on_screen.min.x, crop_on_screen.max.y),
        ),
        egui::Rect::from_min_max(
            egui::pos2(crop_on_screen.max.x, crop_on_screen.min.y),
            egui::pos2(image_rect.max.x, crop_on_screen.max.y),
        ),
    ];
    for area in outside {
        if area.is_positive() {
            painter.rect_filled(area, 0.0, dim);
        }
    }
    painter.rect_stroke(
        crop_on_screen,
        0.0,
        egui::Stroke::new(1.5, Color32::WHITE),
        egui::StrokeKind::Middle,
    );
    let (left, right, top, bottom) = (
        crop_on_screen.min.x,
        crop_on_screen.max.x,
        crop_on_screen.min.y,
        crop_on_screen.max.y,
    );
    let center = crop_on_screen.center();
    let handle_points = [
        egui::pos2(left, top),
        egui::pos2(center.x, top),
        egui::pos2(right, top),
        egui::pos2(right, center.y),
        egui::pos2(right, bottom),
        egui::pos2(center.x, bottom),
        egui::pos2(left, bottom),
        egui::pos2(left, center.y),
    ];
    for point in handle_points {
        painter.rect(
            egui::Rect::from_center_size(point, egui::Vec2::splat(CROP_HANDLE_SIZE)),
            1.5,
            Color32::WHITE,
            egui::Stroke::new(1.0, Color32::from_black_alpha(160)),
            egui::StrokeKind::Inside,
        );
    }
}

fn editor_image_size(screen: egui::Rect, aspect: f32, reserved: egui::Vec2) -> egui::Vec2 {
    let mut height = (screen.height() * VIEWER_HEIGHT_FRACTION)
        .min(screen.height() - reserved.y)
        .max(1.0);
    let max_width = (screen.width() - reserved.x).max(1.0);
    if height * aspect > max_width {
        height = max_width / aspect;
    }
    egui::vec2(height * aspect, height)
}

impl PlunderedApp {
    pub(super) fn image_editor(&mut self, context: &egui::Context) {
        let Some(editor) = self
            .viewer
            .as_mut()
            .and_then(|viewer| viewer.editor.as_mut())
        else {
            return;
        };
        editor.poll_loading();
        let texture_id = editor
            .image
            .as_ref()
            .and_then(|image| self.thumbnails.full(image).map(|texture| texture.id()));

        let style = context.global_style();
        let mut frame = egui::Frame::popup(&style);
        frame.inner_margin.top = EDITOR_ROW_GAP as i8;
        frame.inner_margin.bottom = EDITOR_ROW_GAP as i8;
        let button_height = EXTRA_LARGE_CONTROLS.minimum.y;
        let aspect = editor.image.as_ref().map_or(PLACEHOLDER_ASPECT, |image| {
            image.width as f32 / image.height as f32
        });
        let reserved = frame.inner_margin.sum()
            + egui::vec2(
                GAP_SCREEN,
                GAP_SCREEN + 2.0 * (button_height + EDITOR_ROW_GAP),
            );
        let image_size = editor_image_size(context.content_rect(), aspect, reserved);

        let mut outcome = None;
        let mut pick = false;
        let modal = egui::Modal::new(Id::unique("image_editor"))
            .frame(frame)
            .backdrop_color(BACKDROP)
            .show(context, |ui| {
                use_controls(ui.style_mut(), &EXTRA_LARGE_CONTROLS);
                let loading = editor.loading.is_some();
                let bottom_toolbar_width =
                    3.0 * EDITOR_BUTTON_WIDTH + 2.0 * ui.spacing().item_spacing.x;
                ui.set_width(
                    image_size
                        .x
                        .max(centered_row_width(ui, EDITOR_TOP_TOOLBAR))
                        .max(bottom_toolbar_width),
                );
                ui.spacing_mut().item_spacing.y = EDITOR_ROW_GAP;
                ui.vertical_centered(|ui| {
                    centered_row(ui, EDITOR_TOP_TOOLBAR, |ui| {
                        let change = ui.add_enabled(
                            !loading,
                            egui::Button::new("Change Image")
                                .min_size(egui::vec2(CHANGE_IMAGE_BUTTON_WIDTH, button_height)),
                        );
                        if change.clicked() {
                            pick = true;
                        }
                        ui.add_space(GAP_REGULAR);
                        ui.add(egui::Label::new("Enforce Aspect Ratio:").selectable(false));
                        let previous_aspect = editor.aspect;
                        egui::ComboBox::from_id_salt("crop_aspect_ratio")
                            .width(ASPECT_COMBO_WIDTH)
                            .selected_text(editor.aspect.label())
                            .show_ui(ui, |ui| {
                                for aspect in AspectRatio::ALL {
                                    ui.selectable_value(&mut editor.aspect, aspect, aspect.label());
                                }
                            });
                        if editor.aspect != previous_aspect {
                            editor.apply_aspect();
                        }
                    });

                    let (image_rect, _) = ui.allocate_exact_size(image_size, egui::Sense::hover());
                    match (editor.image.clone(), texture_id) {
                        (Some(image), Some(texture_id)) => {
                            crop_canvas(ui, editor, &image, texture_id, image_rect);
                        }
                        (Some(_), None) => paint_spinner(ui, image_rect.center()),
                        (None, _) => {
                            ui.painter().rect_filled(
                                image_rect,
                                RADIUS_LARGE,
                                ui.visuals().faint_bg_color,
                            );
                            if !loading {
                                ui.painter().text(
                                    image_rect.center(),
                                    Align2::CENTER_CENTER,
                                    "No Image",
                                    egui::TextStyle::Body.resolve(ui.style()),
                                    ui.visuals().weak_text_color(),
                                );
                            }
                        }
                    }
                    if loading {
                        paint_spinner(ui, image_rect.center());
                    }

                    ui.allocate_ui_with_layout(
                        egui::vec2(bottom_toolbar_width, button_height),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let button_size = egui::vec2(EDITOR_BUTTON_WIDTH, button_height);
                            let save = ui.add_enabled(
                                !loading,
                                egui::Button::new("Save").min_size(button_size),
                            );
                            if save.clicked() {
                                outcome = Some(EditorOutcome::Save);
                            }
                            let reset = ui.add_enabled(
                                !loading && editor.image.is_some(),
                                egui::Button::new("Reset").min_size(button_size),
                            );
                            if reset.clicked() {
                                editor.reset_crop();
                            }
                            if ui
                                .add(egui::Button::new("Cancel").min_size(button_size))
                                .clicked()
                            {
                                outcome = Some(EditorOutcome::Cancel);
                            }
                        },
                    );
                });
            });

        if let Some(error) = &editor.error {
            let panel = modal.response.rect;
            context.layer_painter(modal.response.layer_id).text(
                egui::pos2(panel.center().x, panel.top() - GAP_REGULAR),
                Align2::CENTER_BOTTOM,
                error,
                egui::TextStyle::Body.resolve(&style),
                ERROR_RED,
            );
        }
        if outcome.is_none() && !modal.any_popup_open && modal.should_close() {
            outcome = Some(EditorOutcome::Cancel);
        }
        if pick {
            editor.pick_image(context);
        }
        match outcome {
            Some(EditorOutcome::Save) => self.save_editor(),
            Some(EditorOutcome::Cancel) => self.viewer = None,
            None => {}
        }
    }

    fn save_editor(&mut self) {
        let Some(Viewer {
            song_index,
            editor: Some(editor),
        }) = self.viewer.take()
        else {
            return;
        };
        let song = &mut self.library.songs[song_index];
        if !song.is_editable() || editor.image.is_none() {
            return;
        }
        if editor.picked {
            song.custom_image = editor.image;
        }
        song.crop_rect = editor.crop_rect;
    }
}
