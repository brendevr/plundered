use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use eframe::egui;

use crate::crop;
use crate::normalized::{NormalizedImage, normalize_fetched};
use crate::tools::ToolPaths;

const DOWNLOAD_WORKER_COUNT: usize = 4;
const DECODE_WORKER_COUNT: usize = 2;
const ROW_THUMBNAIL_HEIGHT: u32 = 96;
const SOURCE_WAIT_LIMIT: Duration = Duration::from_secs(300);
const MINIMUM_REASONABLE_WIDTH: u32 = 640;
const KNOWN_THUMBNAIL_PATHS: [&str; 4] = [
    "vi_webp/{id}/maxresdefault.webp",
    "vi/{id}/maxresdefault.jpg",
    "vi/{id}/hq720.jpg",
    "vi/{id}/sddefault.jpg",
];

#[derive(Clone, Copy, PartialEq, Eq)]
struct RowKey {
    image_id: u64,
    bounds: (u32, u32, u32, u32),
}

#[derive(Clone, Copy)]
enum Variant {
    Row { song_index: usize, key: RowKey },
    Full { image_id: u64 },
}

enum Source {
    Downloading,
    Ready(Arc<NormalizedImage>),
    Failed,
}

#[derive(Default)]
pub struct SharedSource {
    result: Mutex<Option<Option<Arc<NormalizedImage>>>>,
    finished: Condvar,
}

impl SharedSource {
    fn finish(&self, image: Option<Arc<NormalizedImage>>) {
        *self.result.lock().unwrap() = Some(image);
        self.finished.notify_all();
    }

    fn state(&self) -> Source {
        match &*self.result.lock().unwrap() {
            None => Source::Downloading,
            Some(Some(image)) => Source::Ready(Arc::clone(image)),
            Some(None) => Source::Failed,
        }
    }

    pub fn wait(&self) -> Option<Arc<NormalizedImage>> {
        let guard = self.result.lock().unwrap();
        let (guard, _) = self
            .finished
            .wait_timeout_while(guard, SOURCE_WAIT_LIMIT, |result| result.is_none())
            .unwrap();
        guard.clone().flatten()
    }
}

pub enum CoverSource {
    Fetched(Arc<SharedSource>),
    Picked(Arc<NormalizedImage>),
}

impl CoverSource {
    pub fn wait(&self) -> Option<Arc<NormalizedImage>> {
        match self {
            Self::Fetched(source) => source.wait(),
            Self::Picked(image) => Some(Arc::clone(image)),
        }
    }
}

#[derive(Default)]
struct RowTexture {
    requested: Option<RowKey>,
    shown: Option<egui::TextureHandle>,
}

struct FullTexture {
    image_id: u64,
    texture: Option<egui::TextureHandle>,
}

enum WorkerResult {
    Downloaded,
    Decoded {
        variant: Variant,
        image: Option<egui::ColorImage>,
    },
}

type DownloadJob = (String, Vec<String>, ToolPaths, Arc<SharedSource>);
type DecodeJob = (Variant, Arc<NormalizedImage>);

pub struct Thumbnails {
    sources: HashMap<String, Arc<SharedSource>>,
    rows: HashMap<usize, RowTexture>,
    full: Option<FullTexture>,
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
                WorkerResult::Downloaded
            },
        );
        let decode_sender = spawn_pool(
            DECODE_WORKER_COUNT,
            context,
            &result_sender,
            |(variant, source): DecodeJob| WorkerResult::Decoded {
                image: decode(&source, variant),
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

    pub fn source_image(&self, video_id: &str) -> Option<Arc<NormalizedImage>> {
        match self.sources.get(video_id)?.state() {
            Source::Ready(image) => Some(image),
            Source::Downloading | Source::Failed => None,
        }
    }

    pub fn song_image(
        &self,
        video_id: &str,
        custom_image: Option<&Arc<NormalizedImage>>,
    ) -> Option<Arc<NormalizedImage>> {
        custom_image
            .cloned()
            .or_else(|| self.source_image(video_id))
    }

    pub fn cover_source(
        &mut self,
        video_id: &str,
        custom_image: Option<&Arc<NormalizedImage>>,
    ) -> CoverSource {
        match custom_image {
            Some(image) => CoverSource::Picked(Arc::clone(image)),
            None => CoverSource::Fetched(self.source(video_id)),
        }
    }

    pub fn poll(&mut self, context: &egui::Context) {
        while let Ok(result) = self.result_receiver.try_recv() {
            let WorkerResult::Decoded { variant, image } = result else {
                continue;
            };
            match variant {
                Variant::Row { song_index, key } => {
                    if let Some(row) = self
                        .rows
                        .get_mut(&song_index)
                        .filter(|row| row.requested == Some(key))
                    {
                        row.shown = image.map(|image| {
                            context.load_texture(
                                format!("thumbnail-row-{song_index}"),
                                image,
                                egui::TextureOptions::LINEAR,
                            )
                        });
                    }
                }
                Variant::Full { image_id } => {
                    if let Some(full) = self.full.as_mut().filter(|full| full.image_id == image_id)
                    {
                        full.texture = image.map(|image| {
                            context.load_texture(
                                format!("thumbnail-full-{image_id}"),
                                image,
                                egui::TextureOptions::LINEAR,
                            )
                        });
                    }
                }
            }
        }
    }

    pub fn row(
        &mut self,
        song_index: usize,
        image: &Arc<NormalizedImage>,
        crop: egui::Rect,
    ) -> Option<&egui::TextureHandle> {
        let key = RowKey {
            image_id: image.id,
            bounds: crop::pixel_bounds(crop, image.width, image.height),
        };
        let row = self.rows.entry(song_index).or_default();
        if row.requested != Some(key) {
            row.requested = Some(key);
            let _ = self
                .decode_sender
                .send((Variant::Row { song_index, key }, Arc::clone(image)));
        }
        row.shown.as_ref()
    }

    pub fn full(&mut self, image: &Arc<NormalizedImage>) -> Option<&egui::TextureHandle> {
        if self
            .full
            .as_ref()
            .is_none_or(|full| full.image_id != image.id)
        {
            self.full = Some(FullTexture {
                image_id: image.id,
                texture: None,
            });
            let variant = Variant::Full { image_id: image.id };
            let _ = self.decode_sender.send((variant, Arc::clone(image)));
        }
        self.full.as_ref().and_then(|full| full.texture.as_ref())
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
) -> Option<NormalizedImage> {
    let mut attempted = Vec::new();
    let mut fallback = None;
    let known_urls = known_thumbnail_urls(video_id);
    if let Some(image) = download_first(agent, &known_urls, &mut attempted, &mut fallback) {
        return Some(image);
    }
    let video_url = format!("https://www.youtube.com/watch?v={video_id}");
    if let Ok(fetched) = crate::ytdlp::fetch(tools, &video_url, |_, _| {}) {
        let video_urls = fetched
            .entries
            .into_iter()
            .next()
            .map(|entry| entry.thumbnail_urls)
            .unwrap_or_default();
        if let Some(image) = download_first(agent, &video_urls, &mut attempted, &mut fallback) {
            return Some(image);
        }
    }
    if let Some(image) = download_first(agent, fetch_urls, &mut attempted, &mut fallback) {
        return Some(image);
    }
    fallback.and_then(|image| normalize_fetched(image).ok())
}

fn download_first(
    agent: &ureq::Agent,
    urls: &[String],
    attempted: &mut Vec<String>,
    fallback: &mut Option<image::DynamicImage>,
) -> Option<NormalizedImage> {
    for url in urls {
        if attempted.contains(url) {
            continue;
        }
        attempted.push(url.clone());
        let Some(image) = crate::net::get_bytes(agent, url, |_| {})
            .ok()
            .and_then(|bytes| image::load_from_memory(&bytes).ok())
        else {
            continue;
        };
        if is_reasonable_resolution(image.width()) {
            if let Ok(normalized) = normalize_fetched(image) {
                return Some(normalized);
            }
        } else {
            if fallback
                .as_ref()
                .is_none_or(|existing| existing.width() < image.width())
            {
                *fallback = Some(image);
            }
            return None;
        }
    }
    None
}

fn is_reasonable_resolution(width: u32) -> bool {
    width >= MINIMUM_REASONABLE_WIDTH
}

fn decode(source: &NormalizedImage, variant: Variant) -> Option<egui::ColorImage> {
    let image = image::DynamicImage::ImageRgb8(source.decode()?);
    let image = match variant {
        Variant::Full { .. } => image,
        Variant::Row { key, .. } => row_image(&image, key.bounds),
    };
    Some(to_color_image(&image))
}

fn row_image(image: &image::DynamicImage, bounds: (u32, u32, u32, u32)) -> image::DynamicImage {
    let (left, top, width, height) = bounds;
    let image = image.crop_imm(left, top, width, height);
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
