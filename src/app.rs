use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Align, Color32, Id, Layout, RichText};

use crate::icons::{Icon, Icons};
use crate::library::{Filter, Library, SongState, progress_text};
use crate::sanitize::{sanitize_name, song_stem, unique_path};
use crate::settings::Settings;
use crate::thumbnails::Thumbnails;
use crate::tools::{self, DependencyMessage, LogKind, ToolPaths};
use crate::urlclean::{CleanUrl, clean_url};
use crate::ytdlp::{self, Downloaded, Fetched};

const SUCCESS_GREEN: Color32 = Color32::from_rgb(0x2e, 0xb8, 0x4b);
const ERROR_RED: Color32 = Color32::from_rgb(0xe0, 0x40, 0x40);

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
}

impl AddPrompt {
    fn new() -> Self {
        Self {
            url: String::new(),
            crop: true,
            error: None,
            pending: None,
            fetching: None,
        }
    }
    fn busy(&self) -> bool {
        self.pending.is_some() || self.fetching.is_some()
    }
}

struct PreferencesForm {
    folder: String,
    error: Option<String>,
}

struct ActiveDownload {
    receiver: Receiver<Result<Downloaded, String>>,
    child: Arc<Mutex<Option<Child>>>,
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

    minimized: bool,
    restore_minimized: bool,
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
        let restore_minimized = creation_context
            .storage
            .and_then(|storage| storage.get_string("minimized"))
            .is_some_and(|value| value == "true");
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
            minimized: false,
            restore_minimized,
        }
    }

    fn tools_exist(&self) -> bool {
        self.tools.yt_dlp.is_file()
            && self.tools.deno.is_file()
            && self
                .tools
                .ffmpeg_directory
                .as_ref()
                .is_none_or(|directory| {
                    directory.join(tools::executable_name("ffmpeg")).is_file()
                        && directory.join(tools::executable_name("ffprobe")).is_file()
                })
    }

    fn show_no_internet(&mut self, after: AfterOnline) {
        self.no_internet = Some(NoInternet {
            checking: None,
            after,
        });
    }

    fn fetch_running(&self) -> bool {
        self.add_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.fetching.is_some())
    }

    fn stop_download(&mut self) {
        if let Some(download) = self.download.take() {
            if let Some(mut child) = download.child.lock().unwrap().take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            remove_directory_retrying(&download.work_directory);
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
                let crop = prompt.crop;
                self.library.add(&fetched.playlist, fetched.entries, crop);
                self.add_prompt = None;
                self.page = Page::Queue;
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
        let child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let (sender, receiver) = channel();
        {
            let tools = self.tools.clone();
            let video_id = song.video_id.clone();
            let crop = song.crop;
            let work_directory = work_directory.clone();
            let child = Arc::clone(&child);
            std::thread::spawn(move || {
                let _ = sender.send(ytdlp::download(
                    &tools,
                    &video_id,
                    &work_directory,
                    crop,
                    &child,
                ));
            });
        }
        self.download = Some(ActiveDownload {
            receiver,
            child,
            work_directory,
            destination_directory,
        });
    }

    fn poll_download(&mut self) {
        if let Some(download) = &self.download {
            if let Ok(result) = download.receiver.try_recv() {
                let download = self.download.take().unwrap();
                let finished = result.and_then(|downloaded| {
                    self.place_file(&download.destination_directory, downloaded)
                });
                remove_directory_retrying(&download.work_directory);
                match finished {
                    Ok(path) => self.library.finish_current(path),
                    Err(_) => self.download_failure_check = Some(spawn_online_check()),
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
        if let Some(title) = downloaded.title {
            song.title = title;
        }
        song.artist = downloaded.artist;
        let source = downloaded.filepath.ok_or("no file")?;
        let stem = song_stem(&song.title, song.artist.as_deref());
        let target = unique_path(destination_directory, &stem, "opus");
        std::fs::rename(&source, &target).map_err(|error| error.to_string())?;
        Ok(target)
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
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
        ui.horizontal(|ui| {
            if ui.button("Add Music").clicked() {
                self.add_prompt = Some(AddPrompt::new());
            }
            ui.separator();
            ui.selectable_value(&mut self.page, Page::Home, "Home");
            ui.selectable_value(&mut self.page, Page::Queue, "Queue");
        });
    }

    fn home_page(&mut self, ui: &mut egui::Ui) {
        let content_height = 272.0;
        ui.add_space(((ui.available_height() - content_height) / 2.0).max(0.0));
        ui.vertical_centered(|ui| {
            let logo = self.icons.logo(ui.ctx(), 128.0);
            ui.add(logo);
            ui.add_space(16.0);
            ui.label(RichText::new("Download Music").size(28.0).strong());
            ui.add_space(4.0);
            ui.label(
                RichText::new("Add some music to get started.")
                    .size(15.0)
                    .weak(),
            );
            ui.add_space(16.0);
            if ui.button(RichText::new("Add Music").size(16.0)).clicked() {
                self.add_prompt = Some(AddPrompt::new());
            }
        });
    }

    fn queue_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Fetched, "Fetched");
            ui.selectable_value(&mut self.tab, Tab::Queued, "Queued");
            ui.selectable_value(&mut self.tab, Tab::Downloaded, "Downloaded");
            ui.selectable_value(&mut self.tab, Tab::Failed, "Failed");
        });
        if self.tab == Tab::Fetched {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.library.can_retry_all(), egui::Button::new("Retry All"))
                    .clicked()
                {
                    self.library.retry_all();
                }
                if ui
                    .add_enabled(
                        self.library.can_download_all(),
                        egui::Button::new("Download All"),
                    )
                    .clicked()
                {
                    self.library.download_all();
                }
            });
        }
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
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (group_index, (name, items)) in groups.iter().enumerate() {
                    if let Some(name) = name {
                        if group_index > 0 {
                            ui.add_space(10.0);
                        }
                        ui.label(RichText::new(name).strong().size(16.0));
                        ui.add_space(2.0);
                    }
                    for &index in items {
                        if self.song_row(ui, index) {
                            retry = Some(index);
                        }
                    }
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
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let status_icon = self.icons.tinted(&context, icon, 22.0, color);
                ui.add_sized([24.0, 45.0], status_icon);

                let size = if crop {
                    egui::vec2(45.0, 45.0)
                } else {
                    egui::vec2(80.0, 45.0)
                };
                match self.thumbnails.get(&video_id, crop) {
                    Some(texture) => {
                        ui.add(egui::Image::new(egui::load::SizedTexture::new(
                            texture.id(),
                            size,
                        )));
                    }
                    None => {
                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        ui.painter()
                            .rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match &state {
                        SongState::Downloaded(path) => {
                            let play_icon = self.icons.image(&context, Icon::Play, 20.0);
                            let play_button =
                                egui::Button::image(play_icon).image_tint_follows_text_color(true);
                            if ui.add(play_button).on_hover_text("Play").clicked() {
                                open_file(path);
                            }
                        }
                        SongState::Failed => {
                            let text =
                                RichText::new("Error: Failed to download song. Click to retry.")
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
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(RichText::new(&title).strong()).truncate());
                        match &artist {
                            Some(artist) => ui.add(egui::Label::new(artist.as_str()).truncate()),
                            None => ui.label(RichText::new("Unknown Artist").weak()),
                        };
                    });
                });
            });
        });
        retry
    }

    fn progress_bar(&self, ui: &mut egui::Ui) {
        let total = self.library.songs.len();
        let done = self.library.downloaded_count();
        let fraction = if total == 0 {
            0.0
        } else {
            done as f32 / total as f32
        };
        ui.add_space(4.0);
        ui.add(egui::ProgressBar::new(fraction).text(progress_text(done, total)));
        ui.add_space(4.0);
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
        egui::Modal::new(Id::unique("no_internet")).show(context, |ui| {
            ui.set_width(340.0);
            ui.vertical_centered(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new("You'll need internet access to use this app.").size(15.0));
                ui.add_space(10.0);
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
        egui::Modal::new(Id::unique("deps")).show(context, |ui| {
            ui.set_width(520.0);
            ui.label(
                RichText::new("Downloading App Dependencies...")
                    .size(16.0)
                    .strong(),
            );
            ui.add_space(6.0);
            ui.add(egui::ProgressBar::new(job.progress).show_percentage());
            ui.add_space(6.0);
            egui::CollapsingHeader::new("Console output")
                .default_open(false)
                .show(ui, |ui| console(ui, &job.log));
            if let Some(error) = &job.failed {
                ui.add_space(6.0);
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
        egui::Modal::new(Id::unique("quit")).show(context, |ui| {
            ui.set_width(340.0);
            ui.label("Downloads are still in progress. Quit anyway?");
            ui.add_space(8.0);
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
        egui::Modal::new(Id::unique("question")).show(context, |ui| {
            ui.set_width(380.0);
            ui.label("This link is a song inside a playlist. What would you like to add?");
            ui.add_space(8.0);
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
                });
            }
            Some(None) => self.question = None,
            None => {}
        }
    }

    fn add_modal(&mut self, context: &egui::Context) {
        let Some(prompt) = &mut self.add_prompt else {
            return;
        };
        let busy = prompt.busy();
        let mut submit = false;
        let mut cancel = false;
        egui::Modal::new(Id::unique("add_music")).show(context, |ui| {
            ui.set_width(440.0);
            ui.label(RichText::new("Add Music").size(18.0).strong());
            ui.add_space(6.0);
            let edit = ui.add_enabled(
                !busy,
                egui::TextEdit::singleline(&mut prompt.url)
                    .hint_text("YouTube URL (playlist or video)")
                    .desired_width(f32::INFINITY),
            );
            if edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            ui.add_space(4.0);
            ui.add_enabled(
                !busy,
                egui::Checkbox::new(&mut prompt.crop, "Crop Album Art"),
            );
            if let Some(error) = &prompt.error {
                ui.colored_label(ERROR_RED, error);
            }
            ui.add_space(8.0);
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
                                egui::Atom::custom(spinner_id, egui::Vec2::splat(14.0)),
                            ))
                            .atom_ui(ui)
                        } else {
                            egui::Button::new("Add").atom_ui(ui)
                        }
                    })
                    .inner;
                if let Some(rect) = response.rect(spinner_id) {
                    egui::Spinner::new().size(14.0).paint_at(ui, rect);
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
        egui::Modal::new(Id::unique("preferences")).show(context, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new("Preferences").size(18.0).strong());
            ui.add_space(6.0);
            ui.label("Download folder");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut preferences.folder).desired_width(340.0));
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
            ui.add_space(8.0);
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

fn console(ui: &mut egui::Ui, log: &[(LogKind, String)]) {
    egui::Frame::new()
        .fill(Color32::from_rgb(0x1e, 0x1f, 0x29))
        .corner_radius(6.0)
        .inner_margin(8.0)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(200.0)
                .auto_shrink([false, true])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if log.is_empty() {
                        ui.label(
                            RichText::new("$")
                                .monospace()
                                .color(Color32::from_rgb(0x9a, 0xa0, 0xb0)),
                        );
                    }
                    for (kind, line) in log {
                        let color = match kind {
                            LogKind::Info => Color32::from_rgb(0xe6, 0xe6, 0xf0),
                            LogKind::Ok => Color32::from_rgb(0x7e, 0xe7, 0x87),
                            LogKind::Dim => Color32::from_rgb(0x8b, 0xc8, 0xf5),
                            LogKind::Error => Color32::from_rgb(0xff, 0x7a, 0x7a),
                        };
                        ui.label(RichText::new(line).monospace().color(color));
                    }
                });
        });
}

fn open_file(path: &Path) {
    #[cfg(windows)]
    let spawned = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(not(windows))]
    let spawned = std::process::Command::new("xdg-open").arg(path).spawn();
    if let Ok(mut child) = spawned {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn remove_directory_retrying(directory: &Path) {
    for _ in 0..10 {
        if !directory.exists() || std::fs::remove_dir_all(directory).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

impl eframe::App for PlunderedApp {
    fn logic(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        if self.restore_minimized {
            self.restore_minimized = false;
            context.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        if let Some(minimized) = context.input(|input| input.viewport().minimized) {
            self.minimized = minimized;
        }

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

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let context = ui.ctx().clone();

        egui::Panel::top("menu_bar").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.add_space(4.0);
            self.top_bar(ui);
            ui.add_space(4.0);
        });
        egui::Panel::bottom("progress").show(ui, |ui| self.progress_bar(ui));
        egui::CentralPanel::default().show(ui, |ui| match self.page {
            Page::Home => self.home_page(ui),
            Page::Queue => self.queue_page(ui),
        });

        self.modals(&context);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string("minimized", self.minimized.to_string());
    }

    fn on_exit(&mut self) {
        self.stop_download();
    }
}
