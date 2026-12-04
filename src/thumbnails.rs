use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use eframe::egui;

const WORKER_COUNT: usize = 4;

type ThumbnailKey = (String, bool);

enum Slot {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

pub struct Thumbnails {
    slots: HashMap<ThumbnailKey, Slot>,
    request_sender: Sender<ThumbnailKey>,
    result_receiver: Receiver<(ThumbnailKey, Option<egui::ColorImage>)>,
}

impl Thumbnails {
    pub fn new(context: &egui::Context) -> Self {
        let (request_sender, request_receiver) = channel::<ThumbnailKey>();
        let (result_sender, result_receiver) = channel();
        let request_receiver = Arc::new(Mutex::new(request_receiver));
        for _ in 0..WORKER_COUNT {
            let request_receiver = Arc::clone(&request_receiver);
            let result_sender = result_sender.clone();
            let context = context.clone();
            std::thread::spawn(move || {
                let agent = crate::net::agent();
                loop {
                    let key = match request_receiver.lock().unwrap().recv() {
                        Ok(key) => key,
                        Err(_) => return,
                    };
                    let image = load(&agent, &key.0, key.1);
                    if result_sender.send((key, image)).is_err() {
                        return;
                    }
                    context.request_repaint();
                }
            });
        }
        Self {
            slots: HashMap::new(),
            request_sender,
            result_receiver,
        }
    }

    pub fn poll(&mut self, context: &egui::Context) {
        while let Ok((key, image)) = self.result_receiver.try_recv() {
            let slot = match image {
                Some(image) => Slot::Ready(context.load_texture(
                    format!("thumbnail-{}-{}", key.0, key.1),
                    image,
                    egui::TextureOptions::LINEAR,
                )),
                None => Slot::Failed,
            };
            self.slots.insert(key, slot);
        }
    }

    pub fn get(&mut self, video_id: &str, crop: bool) -> Option<&egui::TextureHandle> {
        let key = (video_id.to_string(), crop);
        if !self.slots.contains_key(&key) {
            self.slots.insert(key.clone(), Slot::Loading);
            let _ = self.request_sender.send(key.clone());
        }
        match self.slots.get(&key) {
            Some(Slot::Ready(texture)) => Some(texture),
            _ => None,
        }
    }
}

fn load(agent: &ureq::Agent, video_id: &str, crop: bool) -> Option<egui::ColorImage> {
    let url = format!("https://i.ytimg.com/vi/{video_id}/mqdefault.jpg");
    let bytes = crate::net::get_bytes(agent, &url, |_| {}).ok()?;
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).ok()?;
    let image = if crop {
        let (offset, side) = center_square(image.width(), image.height());
        image.crop_imm(offset, 0, side, side)
    } else {
        image
    };
    let rgba = image.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(
        size,
        rgba.as_raw(),
    ))
}

pub fn center_square(width: u32, height: u32) -> (u32, u32) {
    let side = height.min(width);
    ((width - side) / 2, side)
}
