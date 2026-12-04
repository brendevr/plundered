use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use eframe::egui;

const DOWNLOAD_WORKER_COUNT: usize = 4;
const DECODE_WORKER_COUNT: usize = 2;
const ROW_THUMBNAIL_HEIGHT: u32 = 96;
const SOURCE_NAMES: [&str; 4] = ["maxresdefault", "sddefault", "hqdefault", "mqdefault"];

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

enum Slot {
    Waiting,
    Decoding,
    Ready(egui::TextureHandle),
    Failed,
}

enum WorkerResult {
    Downloaded {
        video_id: String,
        bytes: Option<Vec<u8>>,
    },
    Decoded {
        video_id: String,
        variant: Variant,
        image: Option<egui::ColorImage>,
    },
}

type DecodeJob = (String, Variant, Arc<Vec<u8>>);

pub struct Thumbnails {
    sources: HashMap<String, Source>,
    rows: HashMap<(String, bool), Slot>,
    full: Option<(String, Slot)>,
    download_sender: Sender<String>,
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
            move |video_id: String| WorkerResult::Downloaded {
                bytes: download_best(&agent, &video_id),
                video_id,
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

    pub fn prefetch(&mut self, video_id: &str) {
        if !self.sources.contains_key(video_id) {
            self.sources
                .insert(video_id.to_string(), Source::Downloading);
            let _ = self.download_sender.send(video_id.to_string());
        }
    }

    pub fn poll(&mut self, context: &egui::Context) {
        while let Ok(result) = self.result_receiver.try_recv() {
            match result {
                WorkerResult::Downloaded { video_id, bytes } => {
                    let source = match bytes {
                        Some(bytes) => Source::Ready(Arc::new(bytes)),
                        None => Source::Failed,
                    };
                    self.sources.insert(video_id.clone(), source);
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
        self.prefetch(video_id);
        match &self.sources[video_id] {
            Source::Downloading => Slot::Waiting,
            Source::Failed => Slot::Failed,
            Source::Ready(bytes) => {
                let job = (video_id.to_string(), variant, Arc::clone(bytes));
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

fn download_best(agent: &ureq::Agent, video_id: &str) -> Option<Vec<u8>> {
    SOURCE_NAMES.iter().find_map(|name| {
        let url = format!("https://i.ytimg.com/vi/{video_id}/{name}.jpg");
        crate::net::get_bytes(agent, &url, |_| {})
            .ok()
            .filter(|bytes| !bytes.is_empty())
    })
}

fn decode(bytes: &[u8], variant: Variant) -> Option<egui::ColorImage> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg).ok()?;
    let image = trim_letterbox(image);
    let image = match variant {
        Variant::Full => image,
        Variant::Row { crop } => row_image(image, crop),
    };
    Some(to_color_image(&image))
}

fn row_image(image: image::DynamicImage, crop: bool) -> image::DynamicImage {
    let image = if crop {
        let (offset, side) = center_square(image.width(), image.height());
        image.crop_imm(offset, 0, side, side)
    } else {
        image
    };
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

pub fn center_square(width: u32, height: u32) -> (u32, u32) {
    let side = height.min(width);
    ((width - side) / 2, side)
}

pub fn center_square_uv(width: f32, height: f32) -> egui::Rect {
    if width <= height || width <= 0.0 {
        return egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    }
    let side_fraction = height / width;
    let left = (1.0 - side_fraction) / 2.0;
    egui::Rect::from_min_max(egui::pos2(left, 0.0), egui::pos2(left + side_fraction, 1.0))
}
