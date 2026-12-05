use std::sync::Arc;

use eframe::egui::{self, Align, Align2, Color32, Id, Layout, RichText};

use crate::backend::library::{Filter, SongState, progress_text};
use crate::backend::normalized::NormalizedImage;
use crate::backend::opener;
use crate::ui::icons::Icon;
use crate::ui::layout::fit_inside;
use crate::ui::theme::{
    ACCENT_BLUE, ERROR_RED, GAP_HUGE, GAP_LARGE, GAP_MEDIUM, GAP_SMALL, GAP_TINY, LARGE_CONTROLS,
    RADIUS_FLOATING, RADIUS_MEDIUM, RADIUS_SMALL, SUCCESS_GREEN, margin, symmetric_margin,
    use_controls,
};
use crate::ui::thumbnails::ROW_THUMBNAIL_HEIGHT;
use crate::ui::widgets::loading_dots;
use crate::ui::widgets::square_icon_button;
use crate::ui::{PLACEHOLDER_ASPECT, Page, PlunderedApp};

const THUMBNAIL_HOVER_GROWTH: f32 = 0.1;

const ROW_ACTION_BUTTON_INSET: f32 = GAP_SMALL;

const ROW_ACTION_BUTTON_SIZE: f32 = ROW_THUMBNAIL_HEIGHT - 2.0 * ROW_ACTION_BUTTON_INSET;

const ROW_PLAY_ICON_SIZE: f32 = 29.0;

const ROW_STATUS_WIDTH: f32 = 24.0;

const ROW_STATUS_ICON_SIZE: f32 = 22.0;

const ROW_LOADING_DOTS_SIZE: f32 = 20.0;

const ROW_RETRY_ICON_SIZE: f32 = 16.0;

const ROW_TEXT_TOP_OFFSET: f32 = GAP_SMALL;

const ROW_THUMBNAIL_ASPECT_RANGE: std::ops::RangeInclusive<f32> = 0.5..=2.0;

const UNKNOWN_ARTIST: &str = "Unknown Artist";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    All,
    Fetched,
    Queued,
    Downloaded,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BulkAction {
    RetryFailed,
    DownloadFetched,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InfoField {
    Title,
    Artist,
}

pub(super) struct InlineEdit {
    pub(super) song_index: usize,
    field: InfoField,
    pub(super) text: String,
    focused: bool,
}

fn to_groups(groups: Vec<(String, Vec<usize>)>) -> Vec<(Option<String>, Vec<usize>)> {
    groups
        .into_iter()
        .map(|(name, members)| (Some(name), members))
        .collect()
}

impl PlunderedApp {
    pub(super) fn queue_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            use_controls(ui.style_mut(), &LARGE_CONTROLS);
            ui.selectable_value(&mut self.tab, Tab::All, "All");
            ui.selectable_value(&mut self.tab, Tab::Fetched, "Fetched");
            ui.selectable_value(&mut self.tab, Tab::Queued, "Queued");
            ui.selectable_value(&mut self.tab, Tab::Downloaded, "Downloaded");
            ui.selectable_value(&mut self.tab, Tab::Failed, "Failed");
        });
        ui.separator();

        let groups: Vec<(Option<String>, Vec<usize>)> = match self.tab {
            Tab::All => to_groups(self.library.grouped(Filter::All)),
            Tab::Fetched => to_groups(self.library.grouped(Filter::Fetched)),
            Tab::Downloaded => to_groups(self.library.grouped(Filter::Downloaded)),
            Tab::Failed => to_groups(self.library.grouped(Filter::Failed)),
            Tab::Queued => {
                let queued = self.library.queued_view();
                if queued.is_empty() {
                    vec![]
                } else {
                    vec![(None, queued)]
                }
            }
        };

        if groups.is_empty() {
            ui.centered_and_justified(|ui| ui.label(RichText::new("No Music").size(18.0).weak()));
            return;
        }

        let mut retry: Option<usize> = None;
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (group_index, (name, items)) in groups.iter().enumerate() {
                    if let Some(name) = name {
                        if group_index > 0 {
                            ui.add_space(GAP_LARGE);
                        }
                        ui.label(RichText::new(name).strong().size(16.0));
                        ui.add_space(GAP_TINY);
                    }
                    for &index in items {
                        if self.song_row(ui, index) {
                            retry = Some(index);
                        }
                    }
                }
                if self.bulk_actions_visible() {
                    ui.add_space(self.bulk_actions_height);
                }
            });
        if let Some(index) = retry {
            self.library.retry(index);
        }
    }

    fn song_row(&mut self, ui: &mut egui::Ui, index: usize) -> bool {
        let song = &self.library.songs[index];
        let status_icon = match song.state {
            SongState::Idle | SongState::Queued => {
                Some((Icon::Check, ui.visuals().weak_text_color()))
            }
            SongState::Downloading => None,
            SongState::Downloaded(_) => Some((Icon::Check, SUCCESS_GREEN)),
            SongState::Failed => Some((Icon::Failed, ERROR_RED)),
        };
        let context = ui.ctx().clone();
        let editable = song.is_editable();
        let state = song.state.clone();
        let image = self
            .thumbnails
            .song_image(&song.video_id, song.custom_image.as_ref());
        let crop_rect = song.crop_rect;

        let mut retry = false;
        egui::Frame::group(ui.style())
            .inner_margin(margin(GAP_MEDIUM))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add_space(ROW_ACTION_BUTTON_INSET);
                    let status_size = egui::vec2(ROW_STATUS_WIDTH, ROW_THUMBNAIL_HEIGHT);
                    match status_icon {
                        Some((icon, color)) => {
                            let image =
                                self.icons
                                    .tinted(&context, icon, ROW_STATUS_ICON_SIZE, color);
                            ui.add_sized(status_size, image);
                        }
                        None => {
                            loading_dots::show(ui, status_size, ROW_LOADING_DOTS_SIZE, ACCENT_BLUE);
                        }
                    }

                    self.row_thumbnail(ui, index, image.as_ref(), crop_rect);

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(ROW_ACTION_BUTTON_INSET);
                        match &state {
                            SongState::Downloaded(path) => {
                                let play_icon =
                                    self.icons.image(&context, Icon::Play, ROW_PLAY_ICON_SIZE);
                                if square_icon_button(ui, play_icon, ROW_ACTION_BUTTON_SIZE)
                                    .on_hover_text("Play")
                                    .clicked()
                                {
                                    opener::open_with_default_app(path);
                                }
                            }
                            SongState::Failed => {
                                let text = RichText::new(
                                    "Error: Failed to download song. Click to retry.",
                                )
                                .color(ERROR_RED);
                                let retry_icon = self.icons.tinted(
                                    &context,
                                    Icon::Retry,
                                    ROW_RETRY_ICON_SIZE,
                                    ERROR_RED,
                                );
                                if ui
                                    .add(egui::Button::image_and_text(retry_icon, text))
                                    .clicked()
                                {
                                    retry = true;
                                }
                            }
                            _ => {}
                        }
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.add_space(ROW_TEXT_TOP_OFFSET);
                            self.info_line(ui, index, InfoField::Title, editable);
                            self.info_line(ui, index, InfoField::Artist, editable);
                        });
                    });
                });
            });
        retry
    }

    fn info_line(&mut self, ui: &mut egui::Ui, index: usize, field: InfoField, editable: bool) {
        let editing = self
            .inline_edit
            .as_ref()
            .is_some_and(|edit| edit.song_index == index && edit.field == field);
        if editing && editable {
            self.inline_text_edit(ui, field);
            return;
        }
        if editing {
            self.inline_edit = None;
        }
        let info = &self.library.songs[index].info;
        let text = match (field, &info.artist) {
            (InfoField::Title, _) => RichText::new(&info.title).strong(),
            (InfoField::Artist, Some(artist)) => RichText::new(artist),
            (InfoField::Artist, None) => RichText::new(UNKNOWN_ARTIST).weak(),
        };
        if !editable {
            ui.add(egui::Label::new(text).truncate());
            return;
        }
        let highlight = ui.painter().add(egui::Shape::Noop);
        let response = ui.add(
            egui::Label::new(text)
                .truncate()
                .selectable(false)
                .sense(egui::Sense::click()),
        );
        if response.hovered() {
            let visuals = ui.visuals();
            let area = response.rect.expand2(egui::vec2(3.0, 1.0));
            let fill = visuals.widgets.hovered.weak_bg_fill;
            let underline = egui::Stroke::new(1.0, visuals.weak_text_color());
            ui.painter().set(
                highlight,
                egui::Shape::rect_filled(area, RADIUS_SMALL, fill),
            );
            ui.painter()
                .hline(response.rect.x_range(), response.rect.bottom(), underline);
        }
        if response.on_hover_cursor(egui::CursorIcon::Text).clicked() {
            let text = match field {
                InfoField::Title => info.title.clone(),
                InfoField::Artist => info.artist.clone().unwrap_or_default(),
            };
            self.commit_inline_edit();
            self.inline_edit = Some(InlineEdit {
                song_index: index,
                field,
                text,
                focused: false,
            });
        }
    }

    fn inline_text_edit(&mut self, ui: &mut egui::Ui, field: InfoField) {
        let Some(edit) = &mut self.inline_edit else {
            return;
        };
        let text_edit = egui::TextEdit::singleline(&mut edit.text)
            .desired_width(ui.available_width())
            .margin(egui::Margin::symmetric(3, 1));
        let text_edit = match field {
            InfoField::Title => text_edit.text_color(ui.visuals().strong_text_color()),
            InfoField::Artist => text_edit.hint_text(UNKNOWN_ARTIST),
        };
        let response = ui.add(text_edit);
        if !edit.focused {
            response.request_focus();
            edit.focused = true;
        } else if !response.has_focus() {
            if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.inline_edit = None;
            } else {
                self.commit_inline_edit();
            }
        }
    }

    fn commit_inline_edit(&mut self) {
        let Some(edit) = self.inline_edit.take() else {
            return;
        };
        let Some(song) = self
            .library
            .songs
            .get_mut(edit.song_index)
            .filter(|song| song.is_editable())
        else {
            return;
        };
        match edit.field {
            InfoField::Title => song.info.edit_title(&edit.text),
            InfoField::Artist => song.info.edit_artist(&edit.text),
        }
    }

    fn row_thumbnail(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        image: Option<&Arc<NormalizedImage>>,
        crop_rect: egui::Rect,
    ) {
        let aspect = if crop_rect.width() >= 1.0 && crop_rect.height() >= 1.0 {
            crop_rect.aspect_ratio()
        } else {
            PLACEHOLDER_ASPECT
        };
        let size = egui::vec2(
            ROW_THUMBNAIL_HEIGHT
                * aspect.clamp(
                    *ROW_THUMBNAIL_ASPECT_RANGE.start(),
                    *ROW_THUMBNAIL_ASPECT_RANGE.end(),
                ),
            ROW_THUMBNAIL_HEIGHT,
        );
        let texture = image
            .and_then(|image| self.thumbnails.row(index, image, crop_rect))
            .map(|texture| (texture.id(), texture.aspect_ratio()));
        let Some((texture_id, texture_aspect)) = texture else {
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter()
                .rect_filled(rect, RADIUS_MEDIUM, ui.visuals().faint_bg_color);
            return;
        };
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        let growth = ui.ctx().animate_bool_with_time(
            Id::unique(("thumbnail_hover", index)),
            response.hovered(),
            0.12,
        );
        let fitted = fit_inside(rect, texture_aspect);
        let painted_rect = egui::Rect::from_center_size(
            fitted.center(),
            fitted.size() * (1.0 + THUMBNAIL_HOVER_GROWTH * growth),
        );
        egui::Image::from_texture(egui::load::SizedTexture::new(texture_id, fitted.size()))
            .corner_radius(RADIUS_SMALL)
            .paint_at(ui, painted_rect);
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.open_viewer(index);
        }
    }

    pub(super) fn bulk_actions_visible(&self) -> bool {
        self.page == Page::Queue && !self.bulk_action_labels().is_empty()
    }

    fn bulk_action_labels(&self) -> Vec<(BulkAction, &'static str)> {
        match self.tab {
            Tab::All => vec![
                (BulkAction::RetryFailed, "Retry Failed"),
                (BulkAction::DownloadFetched, "Download Fetched"),
            ],
            Tab::Fetched => vec![(BulkAction::DownloadFetched, "Download All")],
            Tab::Failed => vec![(BulkAction::RetryFailed, "Retry All")],
            Tab::Queued | Tab::Downloaded => vec![],
        }
    }

    pub(super) fn bulk_actions(&mut self, context: &egui::Context, center_x: f32, bottom: f32) {
        let response = egui::Area::new(Id::unique("bulk_actions"))
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(center_x, bottom - GAP_LARGE))
            .show(context, |ui| {
                let visuals = ui.visuals();
                let shadow_alpha = if visuals.dark_mode { 110 } else { 45 };
                egui::Frame::new()
                    .fill(visuals.window_fill)
                    .stroke(visuals.window_stroke)
                    .corner_radius(RADIUS_FLOATING)
                    .inner_margin(symmetric_margin(GAP_HUGE, GAP_LARGE))
                    .shadow(egui::Shadow {
                        offset: [0, 4],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(shadow_alpha),
                    })
                    .show(ui, |ui| {
                        use_controls(ui.style_mut(), &LARGE_CONTROLS);
                        ui.horizontal(|ui| {
                            for (action, label) in self.bulk_action_labels() {
                                let enabled = match action {
                                    BulkAction::RetryFailed => self.library.can_retry_all(),
                                    BulkAction::DownloadFetched => self.library.can_download_all(),
                                };
                                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                                    match action {
                                        BulkAction::RetryFailed => self.library.retry_all(),
                                        BulkAction::DownloadFetched => self.library.download_all(),
                                    }
                                }
                            }
                        });
                    });
            });
        self.bulk_actions_height = response.response.rect.height() + GAP_LARGE;
    }

    pub(super) fn download_status(&mut self, ui: &mut egui::Ui) {
        ui.add_space(GAP_SMALL);
        if self.progress_bar(ui).clicked() {
            self.console_open = !self.console_open;
        }
        ui.add_space(GAP_SMALL);
    }

    fn progress_bar(&self, ui: &mut egui::Ui) -> egui::Response {
        let total = self.library.songs.len();
        let done = self.library.downloaded_count();
        let fraction = if total == 0 {
            0.0
        } else {
            done as f32 / total as f32
        };
        let height = ui.spacing().interact_size.y;
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::click(),
        );
        let visuals = ui.visuals();
        let corner_radius = height / 2.0;
        let painter = ui.painter();
        painter.rect_filled(rect, corner_radius, visuals.extreme_bg_color);
        if fraction > 0.0 {
            let mut filled = rect;
            filled.set_width(rect.width() * fraction);
            painter
                .with_clip_rect(filled.intersect(painter.clip_rect()))
                .rect_filled(rect, corner_radius, visuals.selection.bg_fill);
        }
        if response.hovered() {
            painter.rect_stroke(
                rect,
                corner_radius,
                visuals.widgets.hovered.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            progress_text(done, total),
            egui::TextStyle::Body.resolve(ui.style()),
            visuals.strong_text_color(),
        );
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(self.console_toggle_label())
    }
}
