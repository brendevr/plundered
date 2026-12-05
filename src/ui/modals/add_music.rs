use std::sync::mpsc::Receiver;

use eframe::egui;

use crate::backend::urlclean::clean_url;
use crate::backend::ytdlp::Fetched;
use crate::ui::PlunderedApp;
use crate::ui::layout::centered_row;
use crate::ui::modals::{modal_title, show_modal};
use crate::ui::theme::{ERROR_RED, GAP_MEDIUM, GAP_REGULAR, GAP_SMALL};
use crate::ui::widgets::checkbox;

const FETCH_PROGRESS_HEIGHT: f32 = 6.0;

const BUTTON_SPINNER_SIZE: f32 = 16.0;

pub(in crate::ui) enum AddStage {
    Editing,
    Pending,
    Fetching(Receiver<Result<Fetched, String>>),
    AwaitingThumbnails(Fetched),
}

pub(in crate::ui) struct AddPrompt {
    pub(in crate::ui) url: String,
    pub(in crate::ui) crop: bool,
    pub(in crate::ui) error: Option<String>,
    pub(in crate::ui) stage: AddStage,
}

impl AddPrompt {
    pub(in crate::ui) fn new() -> Self {
        Self {
            url: String::new(),
            crop: true,
            error: None,
            stage: AddStage::Editing,
        }
    }

    pub(in crate::ui) fn submitted(url: String, crop: bool) -> Self {
        Self {
            url,
            crop,
            error: None,
            stage: AddStage::Pending,
        }
    }

    pub(in crate::ui) fn busy(&self) -> bool {
        !matches!(self.stage, AddStage::Editing)
    }

    pub(in crate::ui) fn fetching(&self) -> bool {
        matches!(
            self.stage,
            AddStage::Fetching(_) | AddStage::AwaitingThumbnails(_)
        )
    }
}

impl PlunderedApp {
    pub(in crate::ui) fn add_modal(&mut self, context: &egui::Context) {
        let fetch_progress = self.fetch_progress();
        let Some(prompt) = &mut self.add_prompt else {
            return;
        };
        let busy = prompt.busy();
        let mut submit = false;
        let mut cancel = false;
        show_modal(context, "add_music", |ui| {
            ui.set_width(540.0);
            modal_title(ui, "Add Music");
            ui.add_space(GAP_MEDIUM);
            let edit = ui.add_enabled(
                !busy,
                egui::TextEdit::singleline(&mut prompt.url)
                    .hint_text("YouTube URL (playlist or video)")
                    .desired_width(f32::INFINITY),
            );
            if edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            ui.add_space(GAP_SMALL);
            ui.add_enabled_ui(!busy, |ui| {
                checkbox::checkbox(ui, &mut prompt.crop, "Crop Album Art")
            });
            if let Some(error) = &prompt.error {
                ui.colored_label(ERROR_RED, error);
            }
            ui.add_space(GAP_REGULAR);
            if busy {
                ui.add(
                    egui::ProgressBar::new(fetch_progress).desired_height(FETCH_PROGRESS_HEIGHT),
                );
                ui.add_space(GAP_MEDIUM);
            }
            centered_row(ui, "add_music_buttons", |ui| {
                if ui.add_enabled(!busy, egui::Button::new("Cancel")).clicked() {
                    cancel = true;
                }
                let spinner_id = egui::IdSalt::new("add_spinner");
                let response = ui
                    .add_enabled_ui(!busy, |ui| {
                        if busy {
                            egui::Button::new((
                                "Add",
                                egui::Atom::custom(
                                    spinner_id,
                                    egui::Vec2::splat(BUTTON_SPINNER_SIZE),
                                ),
                            ))
                            .atom_ui(ui)
                        } else {
                            egui::Button::new("Add").atom_ui(ui)
                        }
                    })
                    .inner;
                if let Some(rect) = response.rect(spinner_id) {
                    egui::Spinner::new()
                        .size(BUTTON_SPINNER_SIZE)
                        .paint_at(ui, rect);
                }
                if response.response.clicked() {
                    submit = true;
                }
            });
        });

        if cancel {
            self.add_prompt = None;
            return;
        }
        if submit && !busy {
            match clean_url(&prompt.url) {
                Err(error) => prompt.error = Some(error.message().to_string()),
                Ok(clean) if clean.is_both() => {
                    let crop = prompt.crop;
                    self.add_prompt = None;
                    self.question = Some((clean, crop));
                }
                Ok(clean) => {
                    prompt.error = None;
                    prompt.url = clean.to_url();
                    prompt.stage = AddStage::Pending;
                }
            }
        }
    }
}
