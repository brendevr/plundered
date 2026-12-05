mod editor;
mod fonts;
mod home;
mod icons;
mod jobs;
mod layout;
mod modals;
mod queue;
mod theme;
mod thumbnails;
mod top_bar;
mod viewer;
mod widgets;

pub use icons::window_icon;

use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui;

use crate::backend::library::Library;
use crate::backend::settings::Settings;
use crate::backend::tools::{self, LogKind, ToolPaths};
use crate::backend::urlclean::CleanUrl;
use crate::ui::icons::Icons;
use crate::ui::jobs::{ActiveDownload, DependencyJob, NoInternet, spawn_online_check};
use crate::ui::layout::inset_content;
use crate::ui::modals::{AddPrompt, PreferencesForm};
use crate::ui::queue::{InlineEdit, Tab};
use crate::ui::theme::{GAP_REGULAR, GAP_SMALL, GAP_TINY, base_style, margin, symmetric_margin};
use crate::ui::thumbnails::Thumbnails;
use crate::ui::viewer::Viewer;
use crate::ui::widgets::console::{self, ConsoleLog};

const CONSOLE_WIDTH: f32 = 380.0;
const CONSOLE_MINIMUM_WIDTH: f32 = 220.0;
const PLACEHOLDER_ASPECT: f32 = 16.0 / 9.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Queue,
}

pub struct PlunderedApp {
    settings: Settings,
    tools: ToolPaths,
    tools_ready: bool,
    page: Page,
    tab: Tab,
    library: Library,
    thumbnails: Thumbnails,
    icons: Icons,

    startup_check: Option<Receiver<bool>>,
    no_internet: Option<NoInternet>,
    dependency_job: Option<DependencyJob>,
    add_prompt: Option<AddPrompt>,
    question: Option<(CleanUrl, bool)>,
    preferences: Option<PreferencesForm>,
    quit_confirm: bool,
    allow_close: bool,

    download: Option<ActiveDownload>,
    download_failure_check: Option<Receiver<bool>>,
    log: ConsoleLog,
    log_sender: Sender<(LogKind, String)>,
    log_receiver: Receiver<(LogKind, String)>,
    console_open: bool,
    bulk_actions_height: f32,
    viewer: Option<Viewer>,
    inline_edit: Option<InlineEdit>,
    system_theme_receiver: Option<Receiver<egui::Theme>>,
    system_theme: Option<egui::Theme>,
}

#[cfg(target_os = "linux")]
fn watch_system_theme(context: &egui::Context) -> Option<Receiver<egui::Theme>> {
    let (sender, receiver) = channel();
    let context = context.clone();
    crate::backend::color_scheme::watch(move |theme| {
        let _ = sender.send(theme);
        context.request_repaint();
    });
    Some(receiver)
}

#[cfg(not(target_os = "linux"))]
fn watch_system_theme(_context: &egui::Context) -> Option<Receiver<egui::Theme>> {
    None
}

impl PlunderedApp {
    pub fn new(creation_context: &eframe::CreationContext<'_>) -> Self {
        fonts::install(&creation_context.egui_ctx);
        let settings = Settings::load();
        creation_context
            .egui_ctx
            .set_theme(settings.color_scheme.theme_preference());
        creation_context.egui_ctx.all_styles_mut(base_style);
        let (log_sender, log_receiver) = channel();
        Self {
            settings,
            tools: tools::tool_paths(),
            tools_ready: false,
            page: Page::Home,
            tab: Tab::All,
            library: Library::default(),
            thumbnails: Thumbnails::new(&creation_context.egui_ctx),
            icons: Icons::default(),
            startup_check: Some(spawn_online_check()),
            no_internet: None,
            dependency_job: None,
            add_prompt: None,
            question: None,
            preferences: None,
            quit_confirm: false,
            allow_close: false,
            download: None,
            download_failure_check: None,
            log: ConsoleLog::default(),
            log_sender,
            log_receiver,
            console_open: false,
            bulk_actions_height: 0.0,
            viewer: None,
            inline_edit: None,
            system_theme_receiver: watch_system_theme(&creation_context.egui_ctx),
            system_theme: None,
        }
    }
}

impl eframe::App for PlunderedApp {
    fn logic(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        if context.input(|input| input.viewport().close_requested())
            && self.download.is_some()
            && !self.allow_close
        {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.quit_confirm = true;
        }

        self.thumbnails.poll(context);
        self.poll_background(context);
    }

    fn raw_input_hook(&mut self, _context: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(receiver) = &self.system_theme_receiver {
            while let Ok(theme) = receiver.try_recv() {
                self.system_theme = Some(theme);
            }
        }
        if let Some(theme) = self.system_theme {
            raw_input.system_theme = Some(theme);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let context = ui.ctx().clone();
        let style = context.global_style();
        let edge_frame = egui::Frame::side_top_panel(&style)
            .inner_margin(symmetric_margin(GAP_REGULAR, GAP_TINY));
        let central_frame = egui::Frame::central_panel(&style).inner_margin(margin(GAP_REGULAR));

        egui::Panel::top("menu_bar")
            .frame(edge_frame)
            .show(ui, |ui| self.menu_bar(ui));
        if self.console_open {
            egui::Panel::left("console")
                .frame(egui::Frame::side_top_panel(&style).inner_margin(margin(GAP_REGULAR)))
                .resizable(true)
                .default_size(CONSOLE_WIDTH)
                .min_size(CONSOLE_MINIMUM_WIDTH)
                .show(ui, |ui| {
                    let height = ui.available_height() - 2.0 * console::INNER_MARGIN;
                    console::show(ui, self.log.lines(), height);
                });
        }
        egui::Panel::top("top_bar")
            .frame(edge_frame)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let gap = GAP_SMALL;
                ui.add_space(gap);
                self.top_bar(ui);
                ui.add_space(gap);
            });
        let content_bottom = if self.library.queue_active() {
            egui::Panel::bottom("download_status")
                .frame(edge_frame)
                .show(ui, |ui| inset_content(ui, |ui| self.download_status(ui)))
                .response
                .rect
                .top()
        } else {
            context.content_rect().bottom()
        };
        let central = egui::CentralPanel::default()
            .frame(central_frame)
            .show(ui, |ui| {
                inset_content(ui, |ui| match self.page {
                    Page::Home => self.home_page(ui),
                    Page::Queue => self.queue_page(ui),
                });
            });
        if self.bulk_actions_visible() {
            self.bulk_actions(&context, central.response.rect.center().x, content_bottom);
        }
        self.thumbnail_viewer(&context);

        self.modals(&context);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop_download();
    }
}
