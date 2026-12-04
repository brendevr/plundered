use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use eframe::egui;

use crate::tools::ToolPaths;

const DOWNLOAD_WORKER_COUNT: usize = 4;
const DECODE_WORKER_COUNT: usize = 2;
const ROW_THUMBNAIL_HEIGHT: u32 = 96;
const MAX_DOWNLOAD_ATTEMPTS: usize = 4;
const SOURCE_WAIT_LIMIT: Duration = Duration::from_secs(300);
const MINIMUM_REASONABLE_WIDTH: u32 = 640;
const KNOWN_THUMBNAIL_PATHS: [&str; 4] = [
    "vi_webp/{id}/maxresdefault.webp",
    "vi/{id}/maxresdefault.jpg",
    "vi/{id}/hq720.jpg",
    "vi/{id}/sddefault.jpg",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Variant {
    Row { crop: bool },
    Full,
}

enum Source {
    Downloading,
    Ready(Arc<Vec<u8>>),
    Failed,
}

#[derive(Default)]
pub struct SharedSource {
    result: Mutex<Option<Option<Arc<Vec<u8>>>>>,
    finished: Condvar,
}

impl SharedSource {
    fn finish(&self, bytes: Option<Arc<Vec<u8>>>) {
        *self.result.lock().unwrap() = Some(bytes);
        self.finished.notify_all();
    }

    fn state(&self) -> Source {
        match &*self.result.lock().unwrap() {
            None => Source::Downloading,
            Some(Some(bytes)) => Source::Ready(Arc::clone(bytes)),
            Some(None) => Source::Failed,
        }
    }

    pub fn wait(&self) -> Option<Arc<Vec<u8>>> {
        let guard = self.result.lock().unwrap();
        let (guard, _) = self
            .finished
            .wait_timeout_while(guard, SOURCE_WAIT_LIMIT, |result| result.is_none())
            .unwrap();
        guard.clone().flatten()
    }
}

enum Slot {
    Waiting,
    Decoding,
    Ready(egui::TextureHandle),
    Failed,
}

enum WorkerResult {
    Downloaded {
        video_id: String,
    },
    Decoded {
        video_id: String,
        variant: Variant,
        image: Option<egui::ColorImage>,
    },
}

type DownloadJob = (String, Vec<String>, ToolPaths, Arc<SharedSource>);
type DecodeJob = (String, Variant, Arc<Vec<u8>>);

pub struct Thumbnails {
    sources: HashMap<String, Arc<SharedSource>>,
    rows: HashMap<(String, bool), Slot>,
    full: Option<(String, Slot)>,
    download_sender: Sender<DownloadJob>,
    decode_sender: Sender<DecodeJob>,
    result_receiver: Receiver<WorkerResult>,
}

impl Thumbnails {
    pub fn new(context: &egui::Context) -> Self {
        let (result_sender, result_receiver) = channel();
        let agent = crate::net::agent();
        let download_sender = spawn_pool(
            DOWNLOAD_WORKER_COUNT,
            context,
            &result_sender,
            move |(video_id, fetch_urls, tools, source): DownloadJob| {
                source.finish(download_best(&agent, &tools, &video_id, &fetch_urls).map(Arc::new));
                WorkerResult::Downloaded { video_id }
            },
        );
        let decode_sender = spawn_pool(
            DECODE_WORKER_COUNT,
            context,
            &result_sender,
            |(video_id, variant, bytes): DecodeJob| WorkerResult::Decoded {
                image: decode(&bytes, variant),
                video_id,
                variant,
            },
        );
        Self {
            sources: HashMap::new(),
            rows: HashMap::new(),
            full: None,
            download_sender,
            decode_sender,
            result_receiver,
        }
    }

    pub fn prefetch(&mut self, video_id: &str, urls: &[String], tools: &ToolPaths) {
        if !self.sources.contains_key(video_id) {
            let source = Arc::new(SharedSource::default());
            self.sources
                .insert(video_id.to_string(), Arc::clone(&source));
            let _ = self.download_sender.send((
                video_id.to_string(),
                urls.to_vec(),
                tools.clone(),
                source,
            ));
        }
    }

    pub fn is_finished(&self, video_id: &str) -> bool {
        self.sources
            .get(video_id)
            .is_none_or(|source| !matches!(source.state(), Source::Downloading))
    }

    pub fn source(&mut self, video_id: &str) -> Arc<SharedSource> {
        Arc::clone(self.sources.entry(video_id.to_string()).or_insert_with(|| {
            let source = SharedSource::default();
            source.finish(None);
            Arc::new(source)
        }))
    }

    pub fn poll(&mut self, context: &egui::Context) {
        while let Ok(result) = self.result_receiver.try_recv() {
            match result {
                WorkerResult::Downloaded { video_id } => {
                    self.start_waiting(&video_id);
                }
                WorkerResult::Decoded {
                    video_id,
                    variant,
                    image,
                } => {
                    let name = match variant {
                        Variant::Row { crop } => format!("thumbnail-{video_id}-{crop}"),
                        Variant::Full => format!("thumbnail-full-{video_id}"),
                    };
                    let slot = match image {
                        Some(image) => Slot::Ready(context.load_texture(
                            name,
                            image,
                            egui::TextureOptions::LINEAR,
                        )),
                        None => Slot::Failed,
                    };
                    match variant {
                        Variant::Row { crop } => {
                            self.rows.insert((video_id, crop), slot);
                        }
                        Variant::Full => {
                            if self
                                .full
                                .as_ref()
                                .is_some_and(|(current, _)| *current == video_id)
                            {
                                self.full = Some((video_id, slot));
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn get(&mut self, video_id: &str, crop: bool) -> Option<&egui::TextureHandle> {
        let key = (video_id.to_string(), crop);
        if !self.rows.contains_key(&key) {
            let slot = self.start(video_id, Variant::Row { crop });
            self.rows.insert(key.clone(), slot);
        }
        match self.rows.get(&key) {
            Some(Slot::Ready(texture)) => Some(texture),
            _ => None,
        }
    }

    pub fn full(&mut self, video_id: &str) -> Option<&egui::TextureHandle> {
        let requested = self
            .full
            .as_ref()
            .is_some_and(|(current, _)| current == video_id);
        if !requested {
            self.full = None;
            let slot = self.start(video_id, Variant::Full);
            self.full = Some((video_id.to_string(), slot));
        }
        match &self.full {
            Some((_, Slot::Ready(texture))) => Some(texture),
            _ => None,
        }
    }

    fn start(&mut self, video_id: &str, variant: Variant) -> Slot {
        match self.source(video_id).state() {
            Source::Downloading => Slot::Waiting,
            Source::Failed => Slot::Failed,
            Source::Ready(bytes) => {
                let job = (video_id.to_string(), variant, bytes);
                let _ = self.decode_sender.send(job);
                Slot::Decoding
            }
        }
    }

    fn start_waiting(&mut self, video_id: &str) {
        let waiting_rows: Vec<bool> = self
            .rows
            .iter()
            .filter(|((id, _), slot)| id == video_id && matches!(slot, Slot::Waiting))
            .map(|((_, crop), _)| *crop)
            .collect();
        for crop in waiting_rows {
            let slot = self.start(video_id, Variant::Row { crop });
            self.rows.insert((video_id.to_string(), crop), slot);
        }
        let full_waiting = self
            .full
            .as_ref()
            .is_some_and(|(id, slot)| id == video_id && matches!(slot, Slot::Waiting));
        if full_waiting {
            let slot = self.start(video_id, Variant::Full);
            self.full = Some((video_id.to_string(), slot));
        }
    }
}

fn spawn_pool<Job: Send + 'static>(
    count: usize,
    context: &egui::Context,
    result_sender: &Sender<WorkerResult>,
    work: impl Fn(Job) -> WorkerResult + Send + Sync + 'static,
) -> Sender<Job> {
    let (job_sender, job_receiver) = channel::<Job>();
    let job_receiver = Arc::new(Mutex::new(job_receiver));
    let work = Arc::new(work);
    for _ in 0..count {
        let job_receiver = Arc::clone(&job_receiver);
        let result_sender = result_sender.clone();
        let context = context.clone();
        let work = Arc::clone(&work);
        std::thread::spawn(move || {
            loop {
                let job = match job_receiver.lock().unwrap().recv() {
                    Ok(job) => job,
                    Err(_) => return,
                };
                if result_sender.send(work(job)).is_err() {
                    return;
                }
                context.request_repaint();
            }
        });
    }
    job_sender
}

pub fn known_thumbnail_urls(video_id: &str) -> Vec<String> {
    KNOWN_THUMBNAIL_PATHS
        .iter()
        .map(|path| format!("https://i.ytimg.com/{}", path.replace("{id}", video_id)))
        .collect()
}

fn download_best(
    agent: &ureq::Agent,
    tools: &ToolPaths,
    video_id: &str,
    fetch_urls: &[String],
) -> Option<Vec<u8>> {
    if let Some(bytes) = download_first(agent, &known_thumbnail_urls(video_id), true) {
        return Some(bytes);
    }
    let video_url = format!("https://www.youtube.com/watch?v={video_id}");
    if let Ok(fetched) = crate::ytdlp::fetch(tools, &video_url) {
        let video_urls = fetched
            .entries
            .into_iter()
            .next()
            .map(|entry| entry.thumbnail_urls)
            .unwrap_or_default();
        if let Some(bytes) = download_first(agent, &video_urls, true) {
            return Some(bytes);
        }
    }
    download_first(agent, fetch_urls, false)
}

fn download_first(
    agent: &ureq::Agent,
    urls: &[String],
    require_reasonable: bool,
) -> Option<Vec<u8>> {
    urls.iter().take(MAX_DOWNLOAD_ATTEMPTS).find_map(|url| {
        let bytes = crate::net::get_bytes(agent, url, |_| {}).ok()?;
        let image = image::load_from_memory(&bytes).ok()?;
        (!require_reasonable || is_reasonable_resolution(image.width())).then_some(bytes)
    })
}

fn is_reasonable_resolution(width: u32) -> bool {
    width >= MINIMUM_REASONABLE_WIDTH
}

pub fn decode_source(bytes: &[u8]) -> Option<image::DynamicImage> {
    image::load_from_memory(bytes).ok().map(trim_letterbox)
}

fn decode(bytes: &[u8], variant: Variant) -> Option<egui::ColorImage> {
    let image = decode_source(bytes)?;
    let image = match variant {
        Variant::Full => image,
        Variant::Row { crop } => row_image(image, crop),
    };
    Some(to_color_image(&image))
}

fn row_image(image: image::DynamicImage, crop: bool) -> image::DynamicImage {
    let image = if crop { crop_square(&image) } else { image };
    if image.height() > ROW_THUMBNAIL_HEIGHT {
        image.resize(
            u32::MAX,
            ROW_THUMBNAIL_HEIGHT,
            image::imageops::FilterType::Triangle,
        )
    } else {
        image
    }
}

fn to_color_image(image: &image::DynamicImage) -> egui::ColorImage {
    let rgba = image.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
}

pub fn trim_letterbox(image: image::DynamicImage) -> image::DynamicImage {
    let rgb = image.to_rgb8();
    let (width, height) = rgb.dimensions();
    let row_is_black = |y: u32| {
        (0..width).all(|x| {
            let pixel = rgb.get_pixel(x, y);
            pixel.0.iter().all(|&channel| channel < 24)
        })
    };
    let top = (0..height).take_while(|&y| row_is_black(y)).count() as u32;
    let bottom = (0..height).rev().take_while(|&y| row_is_black(y)).count() as u32;
    let remaining = height.saturating_sub(top + bottom);
    if (top == 0 && bottom == 0) || remaining < height / 2 {
        return image;
    }
    image.crop_imm(0, top, width, remaining)
}

pub fn center_square(width: u32, height: u32) -> (u32, u32, u32) {
    let side = height.min(width);
    ((width - side) / 2, (height - side) / 2, side)
}

pub fn crop_square(image: &image::DynamicImage) -> image::DynamicImage {
    let (left, top, side) = center_square(image.width(), image.height());
    image.crop_imm(left, top, side, side)
}

pub fn center_square_uv(width: f32, height: f32) -> egui::Rect {
    if width <= 0.0 || height <= 0.0 {
        return egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    }
    let side = width.min(height);
    let horizontal = side / width;
    let vertical = side / height;
    let left = (1.0 - horizontal) / 2.0;
    let top = (1.0 - vertical) / 2.0;
    egui::Rect::from_min_max(
        egui::pos2(left, top),
        egui::pos2(left + horizontal, top + vertical),
    )
}

pub fn ranked_thumbnail_urls(info: &serde_json::Value) -> Vec<String> {
    let mut candidates: Vec<(i64, u64, usize, &str)> = info["thumbnails"]
        .as_array()
        .map(|thumbnails| {
            thumbnails
                .iter()
                .enumerate()
                .filter_map(|(index, thumbnail)| {
                    let url = thumbnail["url"].as_str().filter(|url| !url.is_empty())?;
                    let area = thumbnail["width"].as_u64().unwrap_or(0)
                        * thumbnail["height"].as_u64().unwrap_or(0);
                    let preference = thumbnail["preference"].as_i64().unwrap_or(i64::MIN);
                    Some((preference, area, index, url))
                })
                .collect()
        })
        .unwrap_or_default();
    candidates.sort_by(|a, b| b.cmp(a));
    let mut urls: Vec<String> = candidates
        .into_iter()
        .map(|(_, _, _, url)| url.to_string())
        .collect();
    if let Some(url) = info["thumbnail"].as_str().filter(|url| !url.is_empty()) {
        if !urls.iter().any(|existing| existing == url) {
            urls.push(url.to_string());
        }
    }
    urls
}
