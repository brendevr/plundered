use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::backend::normalized::{NormalizedImage, normalize_fetched};
use crate::backend::tools::ToolPaths;

const MINIMUM_REASONABLE_WIDTH: u32 = 640;
const SOURCE_WAIT_LIMIT: Duration = Duration::from_secs(300);
const KNOWN_THUMBNAIL_PATHS: [&str; 4] = [
    "vi_webp/{id}/maxresdefault.webp",
    "vi/{id}/maxresdefault.jpg",
    "vi/{id}/hq720.jpg",
    "vi/{id}/sddefault.jpg",
];

pub enum Source {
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
    pub fn finish(&self, image: Option<Arc<NormalizedImage>>) {
        *self.result.lock().unwrap() = Some(image);
        self.finished.notify_all();
    }

    pub fn state(&self) -> Source {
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

pub fn known_thumbnail_urls(video_id: &str) -> Vec<String> {
    KNOWN_THUMBNAIL_PATHS
        .iter()
        .map(|path| format!("https://i.ytimg.com/{}", path.replace("{id}", video_id)))
        .collect()
}

pub fn download_best(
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
    if let Ok(fetched) = crate::backend::ytdlp::fetch(tools, &video_url, |_, _| {}) {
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
        let Some(image) = crate::backend::net::get_bytes(agent, url, |_| {})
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
