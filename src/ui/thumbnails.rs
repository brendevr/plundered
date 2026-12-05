use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use eframe::egui;

use crate::backend::crop;
use crate::backend::normalized::NormalizedImage;
use crate::backend::thumbnail_sources::{CoverSource, SharedSource, Source, download_best};
use crate::backend::tools::ToolPaths;

const DOWNLOAD_WORKER_COUNT: usize = 4;
const DECODE_WORKER_COUNT: usize = 2;
pub const ROW_THUMBNAIL_HEIGHT: f32 = 45.0;
const ROW_TEXTURE_HEIGHT: u32 = (ROW_THUMBNAIL_HEIGHT * 2.0) as u32;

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
        let agent = crate::backend::net::agent();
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
    if image.height() > ROW_TEXTURE_HEIGHT {
        image.resize(
            u32::MAX,
            ROW_TEXTURE_HEIGHT,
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
