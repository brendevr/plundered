use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

use eframe::egui::{self, Align, Align2, Color32, Id, Layout, RichText};

use crate::checkbox;
use crate::console::{self, ConsoleHeight, ConsoleLog};
use crate::crop::{self, AspectRatio, CropHandle};
use crate::files;
use crate::icons::{Icon, Icons};
use crate::library::{Filter, Library, SongState, progress_text};
use crate::loading_dots;
use crate::normalized::{self, NormalizedImage};
use crate::opener;
use crate::process::ProcessSlot;
use crate::sanitize::{sanitize_name, unique_path};
use crate::settings::{ColorScheme, Settings};
use crate::style::{
    apply_spacing_scale, enlarge_everything, enlarge_widgets, menu_bar_style, menu_item_style,
    scale_corner_radius_by, scale_margin_by, spaced, spaced_margin, spaced_symmetric_margin,
};
use crate::thumbnails::Thumbnails;
use crate::tools::{self, DependencyMessage, LogKind, ToolPaths};
use crate::urlclean::{CleanUrl, clean_url};
use crate::ytdlp::{self, DownloadJob, Fetched, Saved};

const SUCCESS_GREEN: Color32 = Color32::from_rgb(0x2e, 0xb8, 0x4b);
const ERROR_RED: Color32 = Color32::from_rgb(0xe0, 0x40, 0x40);
const DOWNLOAD_CONSOLE_HEIGHT: f32 = 220.0;
const FULL_CONSOLE_WIDTH: f32 = 380.0;
const FULL_CONSOLE_MINIMUM_WIDTH: f32 = 220.0;
const FULL_CONSOLE_MARGIN: i8 = 8;
const LARGE_CONTROL_SCALE: f32 = 1.25;
const THUMBNAIL_HOVER_GROWTH: f32 = 0.1;
const ROW_THUMBNAIL_HEIGHT: f32 = 45.0;
const ROW_ACTION_BUTTON_SIZE: f32 = 38.25;
const ROW_PLAY_ICON_SIZE: f32 = 29.75;
const ROW_ACTION_BUTTON_INSET: f32 = (ROW_THUMBNAIL_HEIGHT - ROW_ACTION_BUTTON_SIZE) / 2.0;
const ROW_THUMBNAIL_ASPECT_RANGE: std::ops::RangeInclusive<f32> = 0.5..=2.0;
const PLACEHOLDER_ASPECT: f32 = 16.0 / 9.0;
const CROP_GRAB_DISTANCE: f32 = 10.0;
const CROP_HANDLE_SIZE: f32 = 9.0;
const CHANGE_IMAGE_BUTTON_WIDTH: f32 = 170.0 * MODAL_WIDGET_SCALE;
const EDITOR_BUTTON_WIDTH: f32 = 110.0 * MODAL_WIDGET_SCALE;
const EDITOR_ROW_GAP: f32 = 16.0;
const EDITOR_ASPECT_EXTRA_GAP: f32 = 8.0;
const ASPECT_COMBO_WIDTH: f32 = 90.0 * MODAL_WIDGET_SCALE;
const PICKABLE_IMAGE_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
const VIEWER_HEIGHT_FRACTION: f32 = 0.6;
const HOME_LOGO_SIZE: f32 = 256.0;
const CONTENT_WIDTH_FRACTION: f32 = 0.865;
const MODAL_SCALE: f32 = 1.0625;
const MODAL_WIDGET_SCALE: f32 = 1.15;
const EDITOR_CONTROL_SCALE: f32 = LARGE_CONTROL_SCALE * MODAL_WIDGET_SCALE;
const HOME_ADD_MUSIC_SCALE: f32 = 1.2;
const FETCH_PROGRESS_HEIGHT: f32 = 6.0;
const UNKNOWN_ARTIST: &str = "Unknown Artist";
const DOWNLOADED_ART_NOTICE: &str =
    "Album art for this song is no longer editable because the song has been downloaded.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Queue,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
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
enum AfterOnline {
    Nothing,
    RunDependencies,
}

struct NoInternet {
    checking: Option<Receiver<bool>>,
    after: AfterOnline,
}

fn log_dependency(
    job_log: &mut Vec<(LogKind, String)>,
    full_log: &mut ConsoleLog,
    kind: LogKind,
    text: String,
) {
    full_log.push(kind, text.clone());
    job_log.push((kind, text));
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum InfoField {
    Title,
    Artist,
}

struct InlineEdit {
    song_index: usize,
    field: InfoField,
    text: String,
    focused: bool,
}

struct Viewer {
    song_index: usize,
    editor: Option<ImageEditor>,
}

struct ImageEditor {
    image: Option<Arc<NormalizedImage>>,
    crop_rect: egui::Rect,
    aspect: AspectRatio,
    top_toolbar_width: f32,
    picked: bool,
    drag: Option<(CropHandle, egui::Rect)>,
    loading: Option<Receiver<Result<NormalizedImage, String>>>,
    error: Option<String>,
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
                self.crop_rect = match self.aspect.ratio() {
                    Some(ratio) => crop::largest_centered(ratio, image.width, image.height),
                    None => crop::center_square(image.width, image.height),
                };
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
            self.crop_rect = crop::center_square(image.width, image.height);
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

struct PreferencesForm {
    color_scheme: ColorScheme,
    folder: String,
    error: Option<String>,
}

struct ActiveDownload {
    receiver: Receiver<Result<Saved, String>>,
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
    full_log: ConsoleLog,
    fetch_log_sender: Sender<(LogKind, String)>,
    fetch_log_receiver: Receiver<(LogKind, String)>,
    full_console_open: bool,
    bulk_actions_height: f32,
    page_switcher_width: f32,
    viewer: Option<Viewer>,
    inline_edit: Option<InlineEdit>,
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

fn centered_row<R>(
    ui: &mut egui::Ui,
    id_salt: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let width_id = Id::unique(id_salt);
    let remembered_width = ui
        .data(|data| data.get_temp::<f32>(width_id))
        .unwrap_or(0.0);
    let row_height = ui.spacing().interact_size.y;
    let row = ui
        .vertical_centered(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(remembered_width, row_height),
                Layout::left_to_right(Align::Center),
                add_contents,
            )
        })
        .inner;
    let measured_width = row.response.rect.width();
    if (measured_width - remembered_width).abs() > 0.5 {
        ui.data_mut(|data| data.insert_temp(width_id, measured_width));
        ui.ctx().request_discard("centered row width changed");
    }
    row.inner
}

fn modal_frame(style: &egui::Style) -> egui::Frame {
    let mut frame = egui::Frame::popup(style);
    frame.inner_margin = scale_margin_by(frame.inner_margin, MODAL_SCALE);
    frame.corner_radius = scale_corner_radius_by(frame.corner_radius, MODAL_SCALE);
    frame
}

fn modal_widget_points(points: f32) -> f32 {
    modal_points(points) * MODAL_WIDGET_SCALE
}

fn enlarge_modal_widgets(style: &mut egui::Style) {
    enlarge_widgets(style, MODAL_WIDGET_SCALE);
    let spacing = &mut style.spacing;
    spacing.icon_width *= MODAL_WIDGET_SCALE;
    spacing.icon_width_inner *= MODAL_WIDGET_SCALE;
    spacing.icon_spacing *= MODAL_WIDGET_SCALE;
    spacing.combo_width *= MODAL_WIDGET_SCALE;
}

fn show_modal(context: &egui::Context, name: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Modal::new(Id::unique(name))
        .frame(modal_frame(&context.global_style()))
        .show(context, |ui| {
            enlarge_everything(ui.style_mut(), MODAL_SCALE);
            enlarge_modal_widgets(ui.style_mut());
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
        let settings = Settings::load();
        creation_context
            .egui_ctx
            .set_theme(settings.color_scheme.theme_preference());
        creation_context
            .egui_ctx
            .all_styles_mut(apply_spacing_scale);
        let (download_log_sender, download_log_receiver) = channel();
        let (fetch_log_sender, fetch_log_receiver) = channel();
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
            download_log: ConsoleLog::default(),
            download_log_sender,
            download_log_receiver,
            download_console_open: false,
            full_log: ConsoleLog::unlimited(),
            fetch_log_sender,
            fetch_log_receiver,
            full_console_open: false,
            bulk_actions_height: 0.0,
            page_switcher_width: 0.0,
            viewer: None,
            inline_edit: None,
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

    fn log_download(&mut self, kind: LogKind, text: String) {
        self.full_log.push(kind, text.clone());
        self.download_log.push(kind, text);
    }

    fn stop_download(&mut self) {
        if let Some(download) = self.download.take() {
            download.process_slot.stop();
            if let Err(error) = files::remove_directory(&download.work_directory) {
                self.log_download(LogKind::Error, error);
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
                    log_dependency(
                        &mut job.log,
                        &mut self.full_log,
                        LogKind::Dim,
                        "Waiting for the current download to finish...".into(),
                    );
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
                    DependencyMessage::Log(kind, text) => {
                        log_dependency(&mut job.log, &mut self.full_log, kind, text)
                    }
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
                log_dependency(
                    &mut job.log,
                    &mut self.full_log,
                    LogKind::Error,
                    error.clone(),
                );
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
        while let Ok((kind, line)) = self.fetch_log_receiver.try_recv() {
            self.full_log.push(kind, line);
        }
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
                let square = prompt.crop;
                if let Some(fetched) = prompt.awaiting_thumbnails.take() {
                    self.library
                        .add(&fetched.playlist, fetched.entries, |video_id| {
                            thumbnails
                                .source_image(video_id)
                                .map(|image| crop::initial(image.width, image.height, square))
                                .unwrap_or(egui::Rect::ZERO)
                        });
                }
                self.add_prompt = None;
                self.page = Page::Queue;
            }
            return;
        }

        if can_start && prompt.fetching.is_none() {
            if let Some(url) = prompt.pending.take() {
                self.full_log
                    .push(LogKind::Info, format!("Fetching {url}..."));
                let (sender, receiver) = channel();
                let log = self.fetch_log_sender.clone();
                std::thread::spawn(move || {
                    let result = ytdlp::fetch(&tools, &url, |kind, line| {
                        let _ = log.send((kind, line));
                    });
                    let _ = sender.send(result);
                });
                prompt.fetching = Some(receiver);
            }
        }

        let Some(Ok(result)) = prompt.fetching.as_ref().map(|receiver| receiver.try_recv()) else {
            return;
        };
        prompt.fetching = None;
        while let Ok((kind, line)) = self.fetch_log_receiver.try_recv() {
            self.full_log.push(kind, line);
        }
        match result {
            Ok(fetched) => {
                let count = fetched.entries.len();
                let songs = if count == 1 { "song" } else { "songs" };
                self.full_log
                    .push(LogKind::Ok, format!("Fetched {count} {songs}."));
                for entry in &fetched.entries {
                    self.thumbnails
                        .prefetch(&entry.video_id, &entry.thumbnail_urls, &self.tools);
                }
                prompt.awaiting_thumbnails = Some(fetched);
            }
            Err(error) => {
                self.full_log.push(LogKind::Error, error.clone());
                prompt.error = Some(format!("Couldn't fetch this URL. {error}"));
            }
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
        let job = DownloadJob {
            video_id: song.video_id.clone(),
            work_directory: work_directory.clone(),
            info: song.info.clone(),
            crop: song.crop_rect,
            thumbnail: self
                .thumbnails
                .cover_source(&song.video_id, song.custom_image.as_ref()),
        };
        {
            let tools = self.tools.clone();
            let process_slot = Arc::clone(&process_slot);
            let log = self.download_log_sender.clone();
            std::thread::spawn(move || {
                let _ = sender.send(ytdlp::download(&tools, &job, &process_slot, log));
            });
        }
        let title = self.library.songs[index].info.title.clone();
        self.log_download(LogKind::Ok, format!("Downloading \"{title}\"..."));
        self.download = Some(ActiveDownload {
            receiver,
            process_slot,
            work_directory,
            destination_directory,
        });
    }

    fn poll_download(&mut self) {
        while let Ok((kind, line)) = self.download_log_receiver.try_recv() {
            self.log_download(kind, line);
        }
        if let Some(download) = &self.download {
            if let Ok(result) = download.receiver.try_recv() {
                let download = self.download.take().unwrap();
                let finished = result
                    .and_then(|saved| self.place_file(&download.destination_directory, saved));
                if let Err(error) = files::remove_directory(&download.work_directory) {
                    self.log_download(LogKind::Error, error);
                }
                match finished {
                    Ok(path) => {
                        self.log_download(LogKind::Ok, format!("Saved {}", path.display()));
                        self.library.finish_current(path);
                    }
                    Err(error) => {
                        self.log_download(LogKind::Error, error);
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
        saved: Saved,
    ) -> Result<PathBuf, String> {
        let index = self.library.current().ok_or("no current song")?;
        let song = &mut self.library.songs[index];
        song.info = saved.info;
        let target = unique_path(destination_directory, &song.info.file_stem(), "opus");
        files::rename(&saved.filepath, &target)?;
        Ok(target)
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().style(menu_bar_style).ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                menu_item_style(ui.style_mut());
                if ui.button("Preferences").clicked() {
                    self.preferences = Some(PreferencesForm {
                        color_scheme: self.settings.color_scheme,
                        folder: self.settings.download_folder.display().to_string(),
                        error: None,
                    });
                }
                if ui.button("Update").clicked() && self.dependency_job.is_none() {
                    self.dependency_job = Some(DependencyJob::new(true, true));
                }
                let console_label = if self.full_console_open {
                    "Hide Console"
                } else {
                    "Show Console"
                };
                if ui.button(console_label).clicked() {
                    self.full_console_open = !self.full_console_open;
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
                    enlarge_widgets(ui.style_mut(), LARGE_CONTROL_SCALE * HOME_ADD_MUSIC_SCALE);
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
            .inner_margin(spaced_margin(6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add_space(ROW_ACTION_BUTTON_INSET);
                    let status_size = egui::vec2(24.0, ROW_THUMBNAIL_HEIGHT);
                    match status_icon {
                        Some((icon, color)) => {
                            let image = self.icons.tinted(&context, icon, 22.0, color);
                            ui.add_sized(status_size, image);
                        }
                        None => {
                            loading_dots::show(ui, status_size, 20.0, loading_dots::LOADING_BLUE);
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
            ui.painter()
                .set(highlight, egui::Shape::rect_filled(area, 3.0, fill));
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
                .rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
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
            .corner_radius(3.0)
            .paint_at(ui, painted_rect);
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            self.open_viewer(index);
        }
    }

    fn open_viewer(&mut self, song_index: usize) {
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
                top_toolbar_width: 0.0,
                picked: false,
                drag: None,
                loading: None,
                error: None,
            }
        });
        self.viewer = Some(Viewer { song_index, editor });
    }

    fn thumbnail_viewer(&mut self, context: &egui::Context) {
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
        egui::Area::new(Id::unique("thumbnail_viewer"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(context, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(200));
                match shown {
                    Some((texture_id, uv, aspect)) => {
                        let image_rect = viewer_image_rect(rect, aspect);
                        egui::Image::from_texture(egui::load::SizedTexture::new(
                            texture_id,
                            image_rect.size(),
                        ))
                        .uv(uv)
                        .corner_radius(6.0)
                        .paint_at(ui, image_rect);
                        if full.is_none() {
                            paint_spinner(ui, image_rect.center());
                        }
                        if downloaded {
                            ui.painter().text(
                                egui::pos2(
                                    image_rect.center().x,
                                    image_rect.bottom() + spaced(16.0),
                                ),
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

    fn image_editor(&mut self, context: &egui::Context) {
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
        let mut frame = modal_frame(&style);
        frame.inner_margin.top = EDITOR_ROW_GAP as i8;
        frame.inner_margin.bottom = EDITOR_ROW_GAP as i8;
        let button_height = style.spacing.interact_size.y * EDITOR_CONTROL_SCALE;
        let aspect = editor.image.as_ref().map_or(PLACEHOLDER_ASPECT, |image| {
            image.width as f32 / image.height as f32
        });
        let reserved = frame.inner_margin.sum()
            + egui::vec2(
                spaced(32.0),
                spaced(32.0) + 2.0 * (button_height + EDITOR_ROW_GAP),
            );
        let image_size = editor_image_size(context.content_rect(), aspect, reserved);

        let mut outcome = None;
        let mut pick = false;
        let modal = egui::Modal::new(Id::unique("thumbnail_viewer"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(200))
            .show(context, |ui| {
                enlarge_widgets(ui.style_mut(), EDITOR_CONTROL_SCALE);
                let loading = editor.loading.is_some();
                let bottom_toolbar_width =
                    3.0 * EDITOR_BUTTON_WIDTH + 2.0 * ui.spacing().item_spacing.x;
                ui.set_width(
                    image_size
                        .x
                        .max(editor.top_toolbar_width)
                        .max(bottom_toolbar_width),
                );
                ui.spacing_mut().item_spacing.y = EDITOR_ROW_GAP;
                ui.vertical_centered(|ui| {
                    let top_toolbar = ui.allocate_ui_with_layout(
                        egui::vec2(editor.top_toolbar_width, button_height),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let change = ui.add_enabled(
                                !loading,
                                egui::Button::new("Change Image")
                                    .min_size(egui::vec2(CHANGE_IMAGE_BUTTON_WIDTH, button_height)),
                            );
                            if change.clicked() {
                                pick = true;
                            }
                            ui.add_space(EDITOR_ASPECT_EXTRA_GAP);
                            ui.add(egui::Label::new("Enforce Aspect Ratio:").selectable(false));
                            let previous_aspect = editor.aspect;
                            egui::ComboBox::from_id_salt("crop_aspect_ratio")
                                .width(ASPECT_COMBO_WIDTH)
                                .selected_text(editor.aspect.label())
                                .show_ui(ui, |ui| {
                                    for aspect in AspectRatio::ALL {
                                        ui.selectable_value(
                                            &mut editor.aspect,
                                            aspect,
                                            aspect.label(),
                                        );
                                    }
                                });
                            if editor.aspect != previous_aspect {
                                editor.apply_aspect();
                            }
                        },
                    );
                    let measured_width = top_toolbar.response.rect.width();
                    if (measured_width - editor.top_toolbar_width).abs() > 0.5 {
                        editor.top_toolbar_width = measured_width;
                        ui.ctx().request_discard("crop toolbar width changed");
                    }

                    let (image_rect, _) = ui.allocate_exact_size(image_size, egui::Sense::hover());
                    match (editor.image.clone(), texture_id) {
                        (Some(image), Some(texture_id)) => {
                            crop_canvas(ui, editor, &image, texture_id, image_rect);
                        }
                        (Some(_), None) => paint_spinner(ui, image_rect.center()),
                        (None, _) => {
                            ui.painter()
                                .rect_filled(image_rect, 6.0, ui.visuals().faint_bg_color);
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
                egui::pos2(panel.center().x, panel.top() - spaced(8.0)),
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

    fn bulk_actions_visible(&self) -> bool {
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
            ui.set_width(modal_widget_points(340.0));
            ui.vertical_centered(|ui| {
                ui.add_space(modal_points(spaced(6.0)));
                ui.label(
                    RichText::new("You'll need internet access to use this app.")
                        .size(modal_widget_points(15.0)),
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
            ui.set_width(modal_widget_points(520.0));
            ui.label(
                RichText::new("Downloading App Dependencies...")
                    .size(modal_widget_points(16.0))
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
                    centered_row(ui, "dependency_buttons", |ui| {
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
            log_dependency(
                &mut job.log,
                &mut self.full_log,
                LogKind::Info,
                "Retrying...".into(),
            );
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
            ui.set_width(modal_widget_points(340.0));
            ui.label("Downloads are still in progress. Quit anyway?");
            ui.add_space(modal_points(spaced(8.0)));
            centered_row(ui, "quit_buttons", |ui| {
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
            ui.set_width(modal_widget_points(380.0));
            ui.label("This link is a song inside a playlist. What would you like to add?");
            ui.add_space(modal_points(spaced(8.0)));
            centered_row(ui, "question_buttons", |ui| {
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
            ui.set_width(modal_widget_points(440.0));
            ui.label(
                RichText::new("Add Music")
                    .size(modal_widget_points(18.0))
                    .strong(),
            );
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
            ui.add_enabled_ui(!busy, |ui| {
                checkbox::checkbox(ui, &mut prompt.crop, "Crop Album Art")
            });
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
                                    egui::Vec2::splat(modal_widget_points(14.0)),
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
                        .size(modal_widget_points(14.0))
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
            ui.set_width(modal_widget_points(460.0));
            ui.label(
                RichText::new("Preferences")
                    .size(modal_widget_points(18.0))
                    .strong(),
            );
            ui.add_space(modal_points(spaced(6.0)));
            ui.label("Color Scheme");
            egui::ComboBox::from_id_salt("color_scheme")
                .selected_text(preferences.color_scheme.label())
                .show_ui(ui, |ui| {
                    for scheme in ColorScheme::ALL {
                        ui.selectable_value(&mut preferences.color_scheme, scheme, scheme.label());
                    }
                });
            ui.add_space(modal_points(spaced(6.0)));
            ui.label("Download folder");
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut preferences.folder)
                        .desired_width(modal_widget_points(340.0)),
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
            centered_row(ui, "preferences_buttons", |ui| {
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
            self.settings.color_scheme = preferences.color_scheme;
            context.set_theme(self.settings.color_scheme.theme_preference());
            match self.settings.save() {
                Ok(()) => self.preferences = None,
                Err(error) => {
                    preferences.error = Some(format!("Could not save preferences: {error}"))
                }
            }
        }
    }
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

fn fit_inside(area: egui::Rect, aspect: f32) -> egui::Rect {
    let size = if aspect >= area.aspect_ratio() {
        egui::vec2(area.width(), area.width() / aspect)
    } else {
        egui::vec2(area.height() * aspect, area.height())
    };
    egui::Rect::from_center_size(area.center(), size)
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

fn viewer_image_rect(screen: egui::Rect, aspect: f32) -> egui::Rect {
    let mut height = screen.height() * VIEWER_HEIGHT_FRACTION;
    let max_width = screen.width() - spaced(32.0);
    if height * aspect > max_width {
        height = max_width / aspect;
    }
    egui::Rect::from_center_size(screen.center(), egui::vec2(height * aspect, height))
}

fn square_icon_button(ui: &mut egui::Ui, icon: egui::Image<'static>, side: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);
        ui.painter().rect(
            rect,
            visuals.corner_radius,
            visuals.weak_bg_fill,
            visuals.bg_stroke,
            egui::StrokeKind::Inside,
        );
        let icon_size = icon.size().unwrap_or(egui::Vec2::splat(side));
        icon.tint(visuals.text_color())
            .paint_at(ui, egui::Rect::from_center_size(rect.center(), icon_size));
    }
    response
}

fn paint_spinner(ui: &egui::Ui, center: egui::Pos2) {
    let spinner_rect = egui::Rect::from_center_size(center, egui::Vec2::splat(32.0));
    egui::Spinner::new().size(32.0).paint_at(ui, spinner_rect);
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
        if self.full_console_open {
            egui::Panel::left("full_console")
                .frame(
                    egui::Frame::side_top_panel(&style)
                        .inner_margin(spaced_margin(FULL_CONSOLE_MARGIN)),
                )
                .resizable(true)
                .default_size(FULL_CONSOLE_WIDTH)
                .min_size(FULL_CONSOLE_MINIMUM_WIDTH)
                .show(ui, |ui| {
                    let height = ui.available_height() - 2.0 * spaced(console::INNER_MARGIN);
                    console::show(ui, self.full_log.lines(), ConsoleHeight::Exactly(height));
                });
        }
        egui::Panel::top("top_bar")
            .frame(edge_frame)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let gap = spaced(4.0).round();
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
