use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use eframe::egui;

use crate::backend::crop::{self, AspectRatio};
use crate::backend::files;
use crate::backend::process::ProcessSlot;
use crate::backend::sanitize::{sanitize_name, unique_path};
use crate::backend::tools::{self, DependencyMessage, LogKind};
use crate::backend::ytdlp::{self, DownloadJob, Saved};
use crate::ui::modals::{AddPrompt, AddStage};
use crate::ui::{Page, PlunderedApp};

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterOnline {
    Nothing,
    RunDependencies,
}

pub(super) struct NoInternet {
    pub(super) checking: Option<Receiver<bool>>,
    after: AfterOnline,
}

pub(super) struct DependencyJob {
    pub(super) receiver: Option<Receiver<DependencyMessage>>,
    pub(super) visible: bool,
    forced: bool,
    pub(super) progress: f32,
    pub(super) failed: Option<String>,
    pub(super) failure_check: Option<Receiver<bool>>,
    waiting_logged: bool,
}

impl DependencyJob {
    pub(super) fn new(visible: bool, forced: bool) -> Self {
        Self {
            receiver: None,
            visible,
            forced,
            progress: 0.0,
            failed: None,
            failure_check: None,
            waiting_logged: false,
        }
    }
}

pub(super) struct ActiveDownload {
    pub(super) receiver: Receiver<Result<Saved, String>>,
    process_slot: Arc<ProcessSlot>,
    work_directory: PathBuf,
    destination_directory: PathBuf,
}

pub(super) fn spawn_online_check() -> Receiver<bool> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let _ = sender.send(crate::backend::net::is_online());
    });
    receiver
}

impl PlunderedApp {
    pub(super) fn tools_exist(&self) -> bool {
        self.tools.all_exist()
    }

    fn show_no_internet(&mut self, after: AfterOnline) {
        self.no_internet = Some(NoInternet {
            checking: None,
            after,
        });
    }

    pub(super) fn fetch_progress(&self) -> f32 {
        let Some(AddPrompt {
            stage: AddStage::AwaitingThumbnails(fetched),
            ..
        }) = &self.add_prompt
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
        self.add_prompt.as_ref().is_some_and(AddPrompt::fetching)
    }

    fn drain_log(&mut self) {
        while let Ok((kind, line)) = self.log_receiver.try_recv() {
            self.log.push(kind, line);
        }
    }

    pub(super) fn stop_download(&mut self) {
        if let Some(download) = self.download.take() {
            download.process_slot.stop();
            if let Err(error) = files::remove_directory(&download.work_directory) {
                self.log.push(LogKind::Error, error);
            }
        }
    }

    pub(super) fn poll_background(&mut self, context: &egui::Context) {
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

        self.drain_log();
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
                    self.log.push(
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
                    DependencyMessage::Log(kind, text) => self.log.push(kind, text),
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
                self.log.push(LogKind::Error, error.clone());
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
        let Some(prompt) = &mut self.add_prompt else {
            return;
        };
        match &prompt.stage {
            AddStage::Editing => {}
            AddStage::Pending => {
                if can_start {
                    self.log
                        .push(LogKind::Info, format!("Fetching {}...", prompt.url));
                    let (sender, receiver) = channel();
                    let log = self.log_sender.clone();
                    let tools = self.tools.clone();
                    let url = prompt.url.clone();
                    std::thread::spawn(move || {
                        let result = ytdlp::fetch(&tools, &url, |kind, line| {
                            let _ = log.send((kind, line));
                        });
                        let _ = sender.send(result);
                    });
                    prompt.stage = AddStage::Fetching(receiver);
                }
            }
            AddStage::Fetching(receiver) => {
                let Ok(result) = receiver.try_recv() else {
                    return;
                };
                while let Ok((kind, line)) = self.log_receiver.try_recv() {
                    self.log.push(kind, line);
                }
                match result {
                    Ok(fetched) => {
                        let count = fetched.entries.len();
                        let songs = if count == 1 { "song" } else { "songs" };
                        self.log
                            .push(LogKind::Ok, format!("Fetched {count} {songs}."));
                        for entry in &fetched.entries {
                            self.thumbnails.prefetch(
                                &entry.video_id,
                                &entry.thumbnail_urls,
                                &self.tools,
                            );
                        }
                        prompt.stage = AddStage::AwaitingThumbnails(fetched);
                    }
                    Err(error) => {
                        self.log.push(LogKind::Error, error.clone());
                        prompt.error = Some(format!("Couldn't fetch this URL. {error}"));
                        prompt.stage = AddStage::Editing;
                    }
                }
            }
            AddStage::AwaitingThumbnails(fetched) => {
                let thumbnails = &self.thumbnails;
                let all_finished = fetched
                    .entries
                    .iter()
                    .all(|entry| thumbnails.is_finished(&entry.video_id));
                if !all_finished {
                    return;
                }
                let ratio = prompt.crop.then(|| AspectRatio::Square.ratio()).flatten();
                if let Some(AddPrompt {
                    stage: AddStage::AwaitingThumbnails(fetched),
                    ..
                }) = self.add_prompt.take()
                {
                    self.library
                        .add(&fetched.playlist, fetched.entries, |video_id| {
                            thumbnails
                                .source_image(video_id)
                                .map(|image| crop::starting(ratio, image.width, image.height))
                                .unwrap_or(egui::Rect::ZERO)
                        });
                }
                self.page = Page::Queue;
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
            let log = self.log_sender.clone();
            std::thread::spawn(move || {
                let _ = sender.send(ytdlp::download(&tools, &job, &process_slot, log));
            });
        }
        let title = self.library.songs[index].info.title.clone();
        self.log
            .push(LogKind::Ok, format!("Downloading \"{title}\"..."));
        self.download = Some(ActiveDownload {
            receiver,
            process_slot,
            work_directory,
            destination_directory,
        });
    }

    fn poll_download(&mut self) {
        if let Some(download) = &self.download {
            if let Ok(result) = download.receiver.try_recv() {
                self.drain_log();
                let download = self.download.take().unwrap();
                let finished = result
                    .and_then(|saved| self.place_file(&download.destination_directory, saved));
                if let Err(error) = files::remove_directory(&download.work_directory) {
                    self.log.push(LogKind::Error, error);
                }
                match finished {
                    Ok(path) => {
                        self.log
                            .push(LogKind::Ok, format!("Saved {}", path.display()));
                        self.library.finish_current(path);
                    }
                    Err(error) => {
                        self.log.push(LogKind::Error, error);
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
}
