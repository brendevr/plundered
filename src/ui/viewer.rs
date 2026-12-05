use eframe::egui::{self, Align2, Color32, Id};

use crate::backend::crop::{self, AspectRatio};
use crate::backend::library::SongState;
use crate::ui::PlunderedApp;
use crate::ui::editor::ImageEditor;
use crate::ui::theme::{BACKDROP, GAP_HUGE, GAP_SCREEN, RADIUS_LARGE};
use crate::ui::widgets::paint_spinner;

pub(super) const VIEWER_HEIGHT_FRACTION: f32 = 0.6;

const DOWNLOADED_ART_NOTICE: &str =
    "Album art for this song is no longer editable because the song has been downloaded.";

pub(super) struct Viewer {
    pub(super) song_index: usize,
    pub(super) editor: Option<ImageEditor>,
}

fn viewer_image_rect(screen: egui::Rect, aspect: f32) -> egui::Rect {
    let mut height = screen.height() * VIEWER_HEIGHT_FRACTION;
    let max_width = screen.width() - GAP_SCREEN;
    if height * aspect > max_width {
        height = max_width / aspect;
    }
    egui::Rect::from_center_size(screen.center(), egui::vec2(height * aspect, height))
}

impl PlunderedApp {
    pub(super) fn open_viewer(&mut self, song_index: usize) {
        let song = &self.library.songs[song_index];
        let editor = song.is_editable().then(|| {
            let image = self
                .thumbnails
                .song_image(&song.video_id, song.custom_image.as_ref());
            let crop_rect = match &image {
                Some(image) => crop::fitted(song.crop_rect, image.width, image.height),
                None => song.crop_rect,
            };
            ImageEditor {
                image,
                crop_rect,
                aspect: AspectRatio::matching(crop_rect),
                picked: false,
                drag: None,
                loading: None,
                error: None,
            }
        });
        self.viewer = Some(Viewer { song_index, editor });
    }

    pub(super) fn thumbnail_viewer(&mut self, context: &egui::Context) {
        let Some(viewer) = &mut self.viewer else {
            return;
        };
        let song_index = viewer.song_index;
        if !self.library.songs[song_index].is_editable() {
            viewer.editor = None;
        }
        if viewer.editor.is_some() {
            self.image_editor(context);
        } else {
            self.read_only_viewer(context, song_index);
        }
    }

    fn read_only_viewer(&mut self, context: &egui::Context, index: usize) {
        let song = &self.library.songs[index];
        let crop_rect = song.crop_rect;
        let image = self
            .thumbnails
            .song_image(&song.video_id, song.custom_image.as_ref());
        let full = image.as_ref().and_then(|image| {
            let uv = crop::uv(crop_rect, image.width, image.height);
            let aspect = crop::fitted(crop_rect, image.width, image.height).aspect_ratio();
            self.thumbnails
                .full(image)
                .map(|texture| (texture.id(), uv, aspect))
        });
        let shown = full.or_else(|| {
            let image = image.as_ref()?;
            let full_uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            self.thumbnails
                .row(index, image, crop_rect)
                .map(|texture| (texture.id(), full_uv, texture.aspect_ratio()))
        });

        let downloaded = matches!(song.state, SongState::Downloaded(_));
        let screen = context.content_rect();
        let mut close = context.input(|input| input.key_pressed(egui::Key::Escape));
        egui::Area::new(Id::unique("read_only_viewer"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(context, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(rect, 0.0, BACKDROP);
                match shown {
                    Some((texture_id, uv, aspect)) => {
                        let image_rect = viewer_image_rect(rect, aspect);
                        egui::Image::from_texture(egui::load::SizedTexture::new(
                            texture_id,
                            image_rect.size(),
                        ))
                        .uv(uv)
                        .corner_radius(RADIUS_LARGE)
                        .paint_at(ui, image_rect);
                        if full.is_none() {
                            paint_spinner(ui, image_rect.center());
                        }
                        if downloaded {
                            ui.painter().text(
                                egui::pos2(image_rect.center().x, image_rect.bottom() + GAP_HUGE),
                                Align2::CENTER_TOP,
                                DOWNLOADED_ART_NOTICE,
                                egui::TextStyle::Body.resolve(ui.style()),
                                Color32::from_white_alpha(170),
                            );
                        }
                    }
                    None => paint_spinner(ui, rect.center()),
                }
                if response.clicked() {
                    close = true;
                }
            });
        if close {
            self.viewer = None;
        }
    }
}
