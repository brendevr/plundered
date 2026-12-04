use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use eframe::egui::{self, Align, Align2, Color32, Id, Layout, RichText};

use crate::console::{self, ConsoleHeight, ConsoleLog};
use crate::files;
use crate::icons::{Icon, Icons};
use crate::library::{Filter, Library, SongState, progress_text};
use crate::opener;
use crate::process::ProcessSlot;
use crate::sanitize::{sanitize_name, song_stem, unique_path};
use crate::settings::Settings;
use crate::style::{
    apply_spacing_scale, enlarge_everything, enlarge_widgets, menu_bar_style,
    scale_corner_radius_by, scale_margin_by, spaced, spaced_margin, spaced_symmetric_margin,
};
use crate::thumbnails::{Thumbnails, center_square_uv};
use crate::tools::{self, DependencyMessage, LogKind, ToolPaths};
use crate::urlclean::{CleanUrl, clean_url};
use crate::ytdlp::{self, DownloadJob, Downloaded, Fetched};

const SUCCESS_GREEN: Color32 = Color32::from_rgb(0x2e, 0xb8, 0x4b);
const ERROR_RED: Color32 = Color32::from_rgb(0xe0, 0x40, 0x40);
const DOWNLOAD_CONSOLE_HEIGHT: f32 = 220.0;
const LARGE_CONTROL_SCALE: f32 = 1.25;
const THUMBNAIL_HOVER_GROWTH: f32 = 0.1;
const VIEWER_HEIGHT_FRACTION: f32 = 0.6;
const HOME_LOGO_SIZE: f32 = 256.0;
const CONTENT_WIDTH_FRACTION: f32 = 0.865;
const MODAL_SCALE: f32 = 1.0625;
const FETCH_PROGRESS_HEIGHT: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Queue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Fetched,
    Queued,
    Downloaded,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterOnline {
    Nothing,
    RunDependencies,
}

struct NoInternet {
    checking: Option<Receiver<bool>>,
    after: AfterOnline,
}

struct DependencyJob {
    receiver: Option<Receiver<DependencyMessage>>,
    visible: bool,
    forced: bool,
    progress: f32,
    log: Vec<(LogKind, String)>,
    failed: Option<String>,
    failure_check: Option<Receiver<bool>>,
    waiting_logged: bool,
}

impl DependencyJob {
    fn new(visible: bool, forced: bool) -> Self {
        Self {
            receiver: None,
            visible,
            forced,
            progress: 0.0,
            log: Vec::new(),
            failed: None,
            failure_check: None,
            waiting_logged: false,
        }
    }
}

struct AddPrompt {
    url: String,
    crop: bool,
    error: Option<String>,
    pending: Option<String>,
    fetching: Option<Receiver<Result<Fetched, String>>>,
    awaiting_thumbnails: Option<Fetched>,
}

impl AddPrompt {
    fn new() -> Self {
        Self {
            url: String::new(),
            crop: true,
            error: None,
            pending: None,
            fetching: None,
            awaiting_thumbnails: None,
        }
    }
    fn busy(&self) -> bool {
        self.pending.is_some() || self.fetching.is_some() || self.awaiting_thumbnails.is_some()
    }
}

struct PreferencesForm {
    folder: String,
    error: Option<String>,
}

struct ActiveDownload {
    receiver: Receiver<Result<Downloaded, String>>,
    process_slot: Arc<ProcessSlot>,
    work_directory: PathBuf,
    destination_directory: PathBuf,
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
    download_log: ConsoleLog,
    download_log_sender: Sender<(LogKind, String)>,
    download_log_receiver: Receiver<(LogKind, String)>,
    download_console_open: bool,
    bulk_actions_height: f32,
    page_switcher_width: f32,
    viewer: Option<usize>,
    system_theme_receiver: Option<Receiver<egui::Theme>>,
    system_theme: Option<egui::Theme>,
}

#[cfg(target_os = "linux")]
fn watch_system_theme(context: &egui::Context) -> Option<Receiver<egui::Theme>> {
    let (sender, receiver) = channel();
    let context = context.clone();
    crate::color_scheme::watch(move |theme| {
        let _ = sender.send(theme);
        context.request_repaint();
    });
    Some(receiver)
}

#[cfg(not(target_os = "linux"))]
fn watch_system_theme(_context: &egui::Context) -> Option<Receiver<egui::Theme>> {
    None
}

fn inset_content(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let window_width = ui.ctx().content_rect().width();
    let side_inset = window_width * (1.0 - CONTENT_WIDTH_FRACTION) / 2.0;
    let available = ui.max_rect();
    let inset = side_inset.min((available.width() - 1.0).max(0.0) / 2.0);
    let content_rect = available.shrink2(egui::vec2(inset, 0.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), add_contents);
}

fn modal_points(points: f32) -> f32 {
    points * MODAL_SCALE
}

fn show_modal(context: &egui::Context, name: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    let style = context.global_style();
    let mut frame = egui::Frame::popup(&style);
    frame.inner_margin = scale_margin_by(frame.inner_margin, MODAL_SCALE);
    frame.corner_radius = scale_corner_radius_by(frame.corner_radius, MODAL_SCALE);
    egui::Modal::new(Id::unique(name))
        .frame(frame)
        .show(context, |ui| {
            enlarge_everything(ui.style_mut(), MODAL_SCALE);
            add_contents(ui);
        });
}

fn spawn_online_check() -> Receiver<bool> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let _ = sender.send(crate::net::is_online());
    });
    receiver
}

impl PlunderedApp {
    pub fn new(creation_context: &eframe::CreationContext<'_>) -> Self {
        crate::fonts::install(&creation_context.egui_ctx);
        creation_context
            .egui_ctx
            .set_theme(egui::ThemePreference::System);
        creation_context
            .egui_ctx
            .all_styles_mut(apply_spacing_scale);
        let (download_log_sender, download_log_receiver) = channel();
        Self {
            settings: Settings::load(),
            tools: tools::tool_paths(),
            tools_ready: false,
            page: Page::Home,
            tab: Tab::Fetched,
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
            download_log: ConsoleLog::default(),
            download_log_sender,
            download_log_receiver,
            download_console_open: false,
            bulk_actions_height: 0.0,
            page_switcher_width: 0.0,
            viewer: None,
            system_theme_receiver: watch_system_theme(&creation_context.egui_ctx),
            system_theme: None,
        }
    }

    fn tools_exist(&self) -> bool {
        self.tools.all_exist()
    }

    fn show_no_internet(&mut self, after: AfterOnline) {
        self.no_internet = Some(NoInternet {
            checking: None,
            after,
        });
    }

    fn fetch_progress(&self) -> f32 {
        let Some(fetched) = self
            .add_prompt
            .as_ref()
            .and_then(|prompt| prompt.awaiting_thumbnails.as_ref())
        else {
            return 0.0;
        };
        if fetched.entries.is_empty() {
            return 1.0;
        }
        let finished = fetched
            .entries
            .iter()
            .filter(|entry| self.thumbnails.is_finished(&entry.video_id))
            .count();
        finished as f32 / fetched.entries.len() as f32
    }

    fn fetch_running(&self) -> bool {
        self.add_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.fetching.is_some() || prompt.awaiting_thumbnails.is_some())
    }

    fn stop_download(&mut self) {
        if let Some(download) = self.download.take() {
            download.process_slot.stop();
            if let Err(error) = files::remove_directory(&download.work_directory) {
                self.download_log.push(LogKind::Error, error);
            }
        }
    }

    fn poll_background(&mut self, context: &egui::Context) {
        if let Some(receiver) = &self.startup_check {
            if let Ok(online) = receiver.try_recv() {
                self.startup_check = None;
                if online {
                    self.dependency_job = Some(DependencyJob::new(false, false));
                } else {
                    self.show_no_internet(AfterOnline::RunDependencies);
                }
            }
        }

        if let Some(no_internet) = &mut self.no_internet {
            if let Some(Ok(online)) = no_internet
                .checking
                .as_ref()
                .map(|receiver| receiver.try_recv())
            {
                no_internet.checking = None;
                if online {
                    let after = no_internet.after;
                    self.no_internet = None;
                    if after == AfterOnline::RunDependencies {
                        self.dependency_job = Some(DependencyJob::new(false, false));
                    }
                }
            }
        }

        self.poll_dependencies();
        self.poll_fetch();
        self.poll_download();

        if self.tools_ready
            && self.dependency_job.is_none()
            && self.no_internet.is_none()
            && self.download.is_none()
            && self.download_failure_check.is_none()
        {
            if let Some(index) = self.library.start_next() {
                self.start_download(index);
            }
        }

        let busy = self.startup_check.is_some()
            || self
                .no_internet
                .as_ref()
                .is_some_and(|no_internet| no_internet.checking.is_some())
            || self.dependency_job.is_some()
            || self.add_prompt.as_ref().is_some_and(AddPrompt::busy)
            || self.download.is_some()
            || self.download_failure_check.is_some();
        if busy {
            context.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn poll_dependencies(&mut self) {
        let children_running = self.download.is_some() || self.fetch_running();
        let tools_exist = self.tools_exist();
        let Some(job) = &mut self.dependency_job else {
            return;
        };

        if job.receiver.is_none() && job.failed.is_none() && job.failure_check.is_none() {
            if children_running {
                if !job.waiting_logged {
                    job.waiting_logged = true;
                    job.log.push((
                        LogKind::Dim,
                        "Waiting for the current download to finish...".into(),
                    ));
                }
                return;
            }
            let (sender, receiver) = channel();
            std::thread::spawn(move || {
                let result = tools::run_update(&sender);
                let _ = sender.send(DependencyMessage::Done(result));
            });
            job.receiver = Some(receiver);
        }

        let mut done: Option<Result<(), String>> = None;
        if let Some(receiver) = &job.receiver {
            while let Ok(message) = receiver.try_recv() {
                match message {
                    DependencyMessage::Show => job.visible = true,
                    DependencyMessage::Log(kind, text) => job.log.push((kind, text)),
                    DependencyMessage::Progress(progress) => job.progress = progress,
                    DependencyMessage::Done(result) => done = Some(result),
                }
            }
        }
        match done {
            Some(Ok(())) => {
                self.dependency_job = None;
                self.tools = tools::tool_paths();
                self.tools_ready = true;
                return;
            }
            Some(Err(error)) => {
                job.receiver = None;
                job.log.push((LogKind::Error, error.clone()));
                job.failed = Some(error);
                job.failure_check = Some(spawn_online_check());
            }
            None => {}
        }

        if let Some(Ok(online)) = job
            .failure_check
            .as_ref()
            .map(|receiver| receiver.try_recv())
        {
            job.failure_check = None;
            if !online {
                self.dependency_job = None;
                self.show_no_internet(AfterOnline::RunDependencies);
            } else if !job.forced && !job.visible && tools_exist {
                self.dependency_job = None;
                self.tools = tools::tool_paths();
                self.tools_ready = true;
            } else {
                job.visible = true;
            }
        }
    }

    fn poll_fetch(&mut self) {
        let can_start = self.tools_ready && self.dependency_job.is_none();
        let tools = self.tools.clone();
        let Some(prompt) = &mut self.add_prompt else {
            return;
        };

        if let Some(fetched) = &prompt.awaiting_thumbnails {
            let thumbnails = &self.thumbnails;
            let all_finished = fetched
                .entries
                .iter()
                .all(|entry| thumbnails.is_finished(&entry.video_id));
            if all_finished {
                let crop = prompt.crop;
                if let Some(fetched) = prompt.awaiting_thumbnails.take() {
                    self.library.add(&fetched.playlist, fetched.entries, crop);
                }
                self.add_prompt = None;
                self.page = Page::Queue;
            }
            return;
        }

        if can_start && prompt.fetching.is_none() {
            if let Some(url) = prompt.pending.take() {
                let (sender, receiver) = channel();
                std::thread::spawn(move || {
                    let _ = sender.send(ytdlp::fetch(&tools, &url));
                });
                prompt.fetching = Some(receiver);
            }
        }

        let Some(Ok(result)) = prompt.fetching.as_ref().map(|receiver| receiver.try_recv()) else {
            return;
        };
        prompt.fetching = None;
        match result {
            Ok(fetched) => {
                for entry in &fetched.entries {
                    self.thumbnails
                        .prefetch(&entry.video_id, &entry.thumbnail_urls, &self.tools);
                }
                prompt.awaiting_thumbnails = Some(fetched);
            }
            Err(error) => prompt.error = Some(format!("Couldn't fetch this URL. {error}")),
        }
    }

    fn start_download(&mut self, index: usize) {
        let song = &self.library.songs[index];
        let destination_directory = self
            .settings
            .download_folder
            .join(sanitize_name(&song.playlist));
        let work_directory = destination_directory.join(format!(".plundered-{}", song.video_id));
        let process_slot = Arc::new(ProcessSlot::default());
        let (sender, receiver) = channel();
        self.download_log
            .push(LogKind::Ok, format!("Downloading \"{}\"...", song.title));
        let job = DownloadJob {
            video_id: song.video_id.clone(),
            work_directory: work_directory.clone(),
            crop: song.crop,
            thumbnail: self.thumbnails.source(&song.video_id),
        };
        {
            let tools = self.tools.clone();
            let process_slot = Arc::clone(&process_slot);
            let log = self.download_log_sender.clone();
            std::thread::spawn(move || {
                let _ = sender.send(ytdlp::download(&tools, &job, &process_slot, log));
            });
        }
        self.download = Some(ActiveDownload {
            receiver,
            process_slot,
            work_directory,
            destination_directory,
        });
    }

    fn poll_download(&mut self) {
        while let Ok((kind, line)) = self.download_log_receiver.try_recv() {
            self.download_log.push(kind, line);
        }
        if let Some(download) = &self.download {
            if let Ok(result) = download.receiver.try_recv() {
                let download = self.download.take().unwrap();
                let finished = result.and_then(|downloaded| {
                    self.place_file(&download.destination_directory, downloaded)
                });
                if let Err(error) = files::remove_directory(&download.work_directory) {
                    self.download_log.push(LogKind::Error, error);
                }
                match finished {
                    Ok(path) => {
                        self.download_log
                            .push(LogKind::Ok, format!("Saved {}", path.display()));
                        self.library.finish_current(path);
                    }
                    Err(error) => {
                        self.download_log.push(LogKind::Error, error);
                        self.download_failure_check = Some(spawn_online_check());
                    }
                }
            }
        }

        if let Some(Ok(online)) = self
            .download_failure_check
            .as_ref()
            .map(|receiver| receiver.try_recv())
        {
            self.download_failure_check = None;
            if online {
                self.library.fail_current();
            } else {
                self.library.requeue_current();
                self.show_no_internet(AfterOnline::Nothing);
            }
        }
    }

    fn place_file(
        &mut self,
        destination_directory: &Path,
        downloaded: Downloaded,
    ) -> Result<PathBuf, String> {
        let index = self.library.current().ok_or("no current song")?;
        let song = &mut self.library.songs[index];
        song.artist = downloaded.artist();
        if let Some(title) = downloaded.title {
            song.title = title;
        }
        let source = downloaded.filepath.ok_or("no file")?;
        let stem = song_stem(&song.title, song.artist.as_deref());
        let target = unique_path(destination_directory, &stem, "opus");
        files::rename(&source, &target)?;
        Ok(target)
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().style(menu_bar_style).ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("Preferences").clicked() {
                    self.preferences = Some(PreferencesForm {
                        folder: self.settings.download_folder.display().to_string(),
                        error: None,
                    });
                }
                if ui.button("Update").clicked() && self.dependency_job.is_none() {
                    self.dependency_job = Some(DependencyJob::new(true, true));
                }
            });
        });
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        enlarge_widgets(ui.style_mut(), LARGE_CONTROL_SCALE);
        let full_width = ui.available_rect_before_wrap().x_range();
        let add_music = ui.horizontal(|ui| {
            if ui.button("Add Music").clicked() {
                self.add_prompt = Some(AddPrompt::new());
            }
        });
        let row = egui::Rect::from_x_y_ranges(full_width, add_music.response.rect.y_range());
        let switcher_rect = egui::Rect::from_center_size(
            row.center(),
            egui::vec2(self.page_switcher_width, row.height()),
        );
        let switcher = ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(switcher_rect)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.selectable_value(&mut self.page, Page::Home, "Home");
                ui.selectable_value(&mut self.page, Page::Queue, "Queue");
            },
        );
        let measured_width = switcher.response.rect.width();
        if (measured_width - self.page_switcher_width).abs() > 0.5 {
            self.page_switcher_width = measured_width;
            ui.ctx().request_discard("center the page switcher");
        }
    }

    fn home_page(&mut self, ui: &mut egui::Ui) {
        let content_height = 400.0;
        ui.add_space(((ui.available_height() - content_height) / 2.0).max(0.0));
        ui.vertical_centered(|ui| {
            let (logo_rect, _) =
                ui.allocate_exact_size(egui::Vec2::splat(HOME_LOGO_SIZE), egui::Sense::hover());
            let shadow = self.icons.logo_shadow(ui.ctx(), HOME_LOGO_SIZE);
            let shadow_alpha = if ui.visuals().dark_mode { 190 } else { 60 };
            let shadow_rect = egui::Rect::from_center_size(
                logo_rect.center() + egui::vec2(0.0, HOME_LOGO_SIZE * 0.025),
                shadow.size().unwrap_or(logo_rect.size()),
            );
            shadow
                .tint(Color32::from_black_alpha(shadow_alpha))
                .paint_at(ui, shadow_rect);
            self.icons
                .logo(ui.ctx(), HOME_LOGO_SIZE)
                .paint_at(ui, logo_rect);
            ui.add_space(spaced(16.0));
            ui.label(RichText::new("Download Music").size(28.0).strong());
            ui.add_space(spaced(4.0));
            ui.label(
                RichText::new("Add some music to get started.")
                    .size(15.0)
                    .weak(),
            );
            ui.add_space(spaced(16.0));
            let clicked = ui
                .scope(|ui| {
                    enlarge_widgets(ui.style_mut(), LARGE_CONTROL_SCALE);
                    ui.button("Add Music").clicked()
                })
                .inner;
            if clicked {
                self.add_prompt = Some(AddPrompt::new());
            }
        });
    }

    fn queue_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            enlarge_widgets(ui.style_mut(), LARGE_CONTROL_SCALE);
            ui.selectable_value(&mut self.tab, Tab::Fetched, "Fetched");
            ui.selectable_value(&mut self.tab, Tab::Queued, "Queued");
            ui.selectable_value(&mut self.tab, Tab::Downloaded, "Downloaded");
            ui.selectable_value(&mut self.tab, Tab::Failed, "Failed");
        });
        ui.separator();

        let groups: Vec<(Option<String>, Vec<usize>)> = match self.tab {
            Tab::Fetched => to_groups(self.library.grouped(Filter::All)),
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
                            ui.add_space(spaced(10.0));
                        }
                        ui.label(RichText::new(name).strong().size(16.0));
                        ui.add_space(spaced(2.0));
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
        let (icon, color) = match song.state {
            SongState::Idle | SongState::Queued => {
                (Icon::Hourglass, ui.visuals().weak_text_color())
            }
            SongState::Downloading => (Icon::Downloading, SUCCESS_GREEN),
            SongState::Downloaded(_) => (Icon::Check, ui.visuals().text_color()),
            SongState::Failed => (Icon::Failed, ERROR_RED),
        };
        let context = ui.ctx().clone();
        let title = song.title.clone();
        let artist = song.artist.clone();
        let state = song.state.clone();
        let (video_id, crop) = (song.video_id.clone(), song.crop);

        let mut retry = false;
        egui::Frame::group(ui.style())
            .inner_margin(spaced_margin(6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let status_icon = self.icons.tinted(&context, icon, 22.0, color);
                    ui.add_sized([24.0, 45.0], status_icon);

                    self.row_thumbnail(ui, index, &video_id, crop);

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        match &state {
                            SongState::Downloaded(path) => {
                                let play_icon = self.icons.image(&context, Icon::Play, 20.0);
                                let play_button = egui::Button::image(play_icon)
                                    .image_tint_follows_text_color(true);
                                if ui.add(play_button).on_hover_text("Play").clicked() {
                                    opener::open_with_default_app(path);
                                }
                            }
                            SongState::Failed => {
                                let text = RichText::new(
                                    "Error: Failed to download song. Click to retry.",
                                )
                                .color(ERROR_RED);
                                let retry_icon =
                                    self.icons.tinted(&context, Icon::Retry, 16.0, ERROR_RED);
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
                            ui.add_space(spaced(4.0));
                            ui.add(egui::Label::new(RichText::new(&title).strong()).truncate());
                            match &artist {
                                Some(artist) => {
                                    ui.add(egui::Label::new(artist.as_str()).truncate())
                                }
                                None => ui.label(RichText::new("Unknown Artist").weak()),
                            };
                        });
                    });
                });
            });
        retry
    }

    fn row_thumbnail(&mut self, ui: &mut egui::Ui, index: usize, video_id: &str, crop: bool) {
        let size = if crop {
            egui::vec2(45.0, 45.0)
        } else {
            egui::vec2(80.0, 45.0)
        };
        let texture_id = self
            .thumbnails
            .get(video_id, crop)
            .map(|texture| texture.id());
        let Some(texture_id) = texture_id else {
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter()
                .rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
            return;
        };
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        let growth = ui.ctx().animate_bool_with_time(
            Id::unique(("thumbnail_hover", index)),
            response.hovered(),
            0.12,
        );
        let painted_rect = egui::Rect::from_center_size(
            rect.center(),
            size * (1.0 + THUMBNAIL_HOVER_GROWTH * growth),
        );
        egui::Image::from_texture(egui::load::SizedTexture::new(texture_id, size))
            .corner_radius(3.0)
            .paint_at(ui, painted_rect);
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.viewer = Some(index);
        }
    }

    fn thumbnail_viewer(&mut self, context: &egui::Context) {
        let Some(index) = self.viewer else { return };
        let song = &self.library.songs[index];
        let (video_id, crop) = (song.video_id.clone(), song.crop);
        let full = self
            .thumbnails
            .full(&video_id)
            .map(|texture| (texture.id(), texture.resolution_vec2()));
        let shown = match full {
            Some((texture_id, size)) => {
                let uv = if crop {
                    center_square_uv(size.x, size.y)
                } else {
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))
                };
                let aspect = if crop { 1.0 } else { size.x / size.y };
                Some((texture_id, uv, aspect))
            }
            None => self.thumbnails.get(&video_id, crop).map(|texture| {
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                (texture.id(), uv, texture.aspect_ratio())
            }),
        };

        let screen = context.content_rect();
        let mut close = context.input(|input| input.key_pressed(egui::Key::Escape));
        egui::Area::new(Id::unique("thumbnail_viewer"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(context, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(200));
                match shown {
                    Some((texture_id, uv, aspect)) => {
                        let mut height = rect.height() * VIEWER_HEIGHT_FRACTION;
                        let max_width = rect.width() - spaced(32.0);
                        if height * aspect > max_width {
                            height = max_width / aspect;
                        }
                        let image_rect = egui::Rect::from_center_size(
                            rect.center(),
                            egui::vec2(height * aspect, height),
                        );
                        egui::Image::from_texture(egui::load::SizedTexture::new(
                            texture_id,
                            image_rect.size(),
                        ))
                        .uv(uv)
                        .corner_radius(6.0)
                        .paint_at(ui, image_rect);
                        if full.is_none() {
                            let spinner_rect = egui::Rect::from_center_size(
                                image_rect.center(),
                                egui::Vec2::splat(32.0),
                            );
                            egui::Spinner::new().size(32.0).paint_at(ui, spinner_rect);
                        }
                    }
                    None => {
                        let spinner_rect =
                            egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(32.0));
                        egui::Spinner::new().size(32.0).paint_at(ui, spinner_rect);
                    }
                }
                if response.clicked() {
                    close = true;
                }
            });
        if close {
            self.viewer = None;
        }
    }

    fn bulk_actions_visible(&self) -> bool {
        self.page == Page::Queue && self.tab == Tab::Fetched
    }

    fn bulk_actions(&mut self, context: &egui::Context, center_x: f32, bottom: f32) {
        let response = egui::Area::new(Id::unique("bulk_actions"))
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(center_x, bottom - spaced(12.0)))
            .show(context, |ui| {
                let visuals = ui.visuals();
                let shadow_alpha = if visuals.dark_mode { 110 } else { 45 };
                egui::Frame::new()
                    .fill(visuals.window_fill)
                    .stroke(visuals.window_stroke)
                    .corner_radius(14.0)
                    .inner_margin(spaced_symmetric_margin(14, 10))
                    .shadow(egui::Shadow {
                        offset: [0, 4],
                        blur: 18,
                        spread: 0,
                        color: Color32::from_black_alpha(shadow_alpha),
                    })
                    .show(ui, |ui| {
                        enlarge_widgets(ui.style_mut(), LARGE_CONTROL_SCALE);
                        ui.horizontal(|ui| {
                            let retry_all = egui::Button::new("Retry Failed");
                            if ui
                                .add_enabled(self.library.can_retry_all(), retry_all)
                                .clicked()
                            {
                                self.library.retry_all();
                            }
                            let download_all = egui::Button::new("Download All");
                            if ui
                                .add_enabled(self.library.can_download_all(), download_all)
                                .clicked()
                            {
                                self.library.download_all();
                            }
                        });
                    });
            });
        self.bulk_actions_height = response.response.rect.height() + spaced(12.0);
    }

    fn download_status(&mut self, ui: &mut egui::Ui) {
        let openness = ui.ctx().animate_bool_with_time(
            Id::unique("download_console"),
            self.download_console_open,
            0.2,
        );
        if openness > 0.0 {
            ui.add_space(spaced(6.0));
            console::show(
                ui,
                self.download_log.lines(),
                ConsoleHeight::Exactly(DOWNLOAD_CONSOLE_HEIGHT * openness),
            );
        }
        ui.add_space(spaced(4.0));
        if self.progress_bar(ui).clicked() {
            self.download_console_open = !self.download_console_open;
        }
        ui.add_space(spaced(4.0));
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
        let hint = if self.download_console_open {
            "Hide download output"
        } else {
            "Show download output"
        };
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hint)
    }

    fn modals(&mut self, context: &egui::Context) {
        if self.no_internet.is_some() {
            self.no_internet_modal(context);
        } else if self.dependency_job.as_ref().is_some_and(|job| job.visible) {
            self.dependency_modal(context);
        } else if self.quit_confirm {
            self.quit_modal(context);
        } else if self.question.is_some() {
            self.question_modal(context);
        } else if self.add_prompt.is_some() {
            self.add_modal(context);
        } else if self.preferences.is_some() {
            self.preferences_modal(context);
        }
    }

    fn no_internet_modal(&mut self, context: &egui::Context) {
        let Some(no_internet) = &mut self.no_internet else {
            return;
        };
        show_modal(context, "no_internet", |ui| {
            ui.set_width(modal_points(340.0));
            ui.vertical_centered(|ui| {
                ui.add_space(modal_points(spaced(6.0)));
                ui.label(
                    RichText::new("You'll need internet access to use this app.")
                        .size(modal_points(15.0)),
                );
                ui.add_space(modal_points(spaced(10.0)));
                if no_internet.checking.is_some() {
                    ui.add_enabled(false, egui::Button::new("Retry"));
                    ui.spinner();
                } else if ui.button("Retry").clicked() {
                    no_internet.checking = Some(spawn_online_check());
                }
            });
        });
    }

    fn dependency_modal(&mut self, context: &egui::Context) {
        let tools_exist = self.tools_exist();
        let Some(job) = &mut self.dependency_job else {
            return;
        };
        let mut retry = false;
        let mut close = false;
        show_modal(context, "deps", |ui| {
            ui.set_width(modal_points(520.0));
            ui.label(
                RichText::new("Downloading App Dependencies...")
                    .size(modal_points(16.0))
                    .strong(),
            );
            ui.add_space(modal_points(spaced(6.0)));
            ui.add(egui::ProgressBar::new(job.progress).show_percentage());
            ui.add_space(modal_points(spaced(6.0)));
            egui::CollapsingHeader::new("Console output")
                .default_open(false)
                .show(ui, |ui| {
                    console::show(ui, &job.log, ConsoleHeight::UpTo(modal_points(200.0)))
                });
            if let Some(error) = &job.failed {
                ui.add_space(modal_points(spaced(6.0)));
                ui.colored_label(ERROR_RED, format!("Error: {error}"));
                if job.failure_check.is_none() {
                    ui.horizontal(|ui| {
                        if ui.button("Retry").clicked() {
                            retry = true;
                        }
                        if tools_exist && ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                }
            }
        });
        if retry {
            job.failed = None;
            job.progress = 0.0;
            job.log.push((LogKind::Info, "Retrying...".into()));
        }
        if close {
            self.dependency_job = None;
            self.tools = tools::tool_paths();
            self.tools_ready = true;
        }
    }

    fn quit_modal(&mut self, context: &egui::Context) {
        let mut quit = false;
        let mut cancel = false;
        show_modal(context, "quit", |ui| {
            ui.set_width(modal_points(340.0));
            ui.label("Downloads are still in progress. Quit anyway?");
            ui.add_space(modal_points(spaced(8.0)));
            ui.horizontal(|ui| {
                quit = ui.button("Quit").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel {
            self.quit_confirm = false;
        }
        if quit {
            self.quit_confirm = false;
            self.allow_close = true;
            self.stop_download();
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn question_modal(&mut self, context: &egui::Context) {
        let Some((url, crop)) = self.question.clone() else {
            return;
        };
        let mut choice: Option<Option<CleanUrl>> = None;
        show_modal(context, "question", |ui| {
            ui.set_width(modal_points(380.0));
            ui.label("This link is a song inside a playlist. What would you like to add?");
            ui.add_space(modal_points(spaced(8.0)));
            ui.horizontal(|ui| {
                if ui.button("Whole Playlist").clicked() {
                    choice = Some(url.just_list());
                }
                if ui.button("Just This Song").clicked() {
                    choice = Some(url.just_video());
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(None);
                }
            });
        });
        match choice {
            Some(Some(clean)) => {
                self.question = None;
                let url = clean.to_url();
                self.add_prompt = Some(AddPrompt {
                    url: url.clone(),
                    crop,
                    error: None,
                    pending: Some(url),
                    fetching: None,
                    awaiting_thumbnails: None,
                });
            }
            Some(None) => self.question = None,
            None => {}
        }
    }

    fn add_modal(&mut self, context: &egui::Context) {
        let fetch_progress = self.fetch_progress();
        let Some(prompt) = &mut self.add_prompt else {
            return;
        };
        let busy = prompt.busy();
        let mut submit = false;
        let mut cancel = false;
        show_modal(context, "add_music", |ui| {
            ui.set_width(modal_points(440.0));
            ui.label(RichText::new("Add Music").size(modal_points(18.0)).strong());
            ui.add_space(modal_points(spaced(6.0)));
            let edit = ui.add_enabled(
                !busy,
                egui::TextEdit::singleline(&mut prompt.url)
                    .hint_text("YouTube URL (playlist or video)")
                    .desired_width(f32::INFINITY),
            );
            if edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            ui.add_space(modal_points(spaced(4.0)));
            ui.add_enabled(
                !busy,
                egui::Checkbox::new(&mut prompt.crop, "Crop Album Art"),
            );
            if let Some(error) = &prompt.error {
                ui.colored_label(ERROR_RED, error);
            }
            ui.add_space(modal_points(spaced(8.0)));
            if busy {
                ui.add(
                    egui::ProgressBar::new(fetch_progress)
                        .desired_height(modal_points(FETCH_PROGRESS_HEIGHT)),
                );
                ui.add_space(modal_points(spaced(6.0)));
            }
            ui.horizontal(|ui| {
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
                                    egui::Vec2::splat(modal_points(14.0)),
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
                        .size(modal_points(14.0))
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
                    prompt.pending = Some(clean.to_url());
                }
            }
        }
    }

    fn preferences_modal(&mut self, context: &egui::Context) {
        let Some(preferences) = &mut self.preferences else {
            return;
        };
        let mut save = false;
        let mut cancel = false;
        show_modal(context, "preferences", |ui| {
            ui.set_width(modal_points(460.0));
            ui.label(
                RichText::new("Preferences")
                    .size(modal_points(18.0))
                    .strong(),
            );
            ui.add_space(modal_points(spaced(6.0)));
            ui.label("Download folder");
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut preferences.folder)
                        .desired_width(modal_points(340.0)),
                );
                if ui.button("Browse...").clicked() {
                    let mut dialog = rfd::FileDialog::new();
                    let current = PathBuf::from(&preferences.folder);
                    if current.is_dir() {
                        dialog = dialog.set_directory(current);
                    }
                    if let Some(folder) = dialog.pick_folder() {
                        preferences.folder = folder.display().to_string();
                    }
                }
            });
            if let Some(error) = &preferences.error {
                ui.colored_label(ERROR_RED, error);
            }
            ui.add_space(modal_points(spaced(8.0)));
            ui.horizontal(|ui| {
                save = ui.button("Save").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel {
            self.preferences = None;
        } else if save {
            let folder = preferences.folder.trim();
            if folder.is_empty() {
                preferences.error = Some("Please choose a download folder.".into());
                return;
            }
            self.settings.download_folder = PathBuf::from(folder);
            match self.settings.save() {
                Ok(()) => self.preferences = None,
                Err(error) => {
                    preferences.error = Some(format!("Could not save preferences: {error}"))
                }
            }
        }
    }
}

fn to_groups(groups: Vec<(String, Vec<usize>)>) -> Vec<(Option<String>, Vec<usize>)> {
    groups
        .into_iter()
        .map(|(name, members)| (Some(name), members))
        .collect()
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
        let edge_frame =
            egui::Frame::side_top_panel(&style).inner_margin(spaced_symmetric_margin(8, 2));
        let central_frame = egui::Frame::central_panel(&style).inner_margin(spaced_margin(8));

        egui::Panel::top("menu_bar")
            .frame(edge_frame)
            .show(ui, |ui| self.menu_bar(ui));
        egui::Panel::top("top_bar")
            .frame(edge_frame)
            .show(ui, |ui| {
                ui.add_space(spaced(4.0));
                self.top_bar(ui);
                ui.add_space(spaced(4.0));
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
