use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::Rect;

use crate::backend::normalized::NormalizedImage;
use crate::backend::sanitize::song_stem;

pub const NO_PLAYLIST: &str = "No Playlist";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SongState {
    Idle,
    Queued,
    Downloading,
    Downloaded(PathBuf),
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SongInfo {
    pub title: String,
    pub artist: Option<String>,
    pub title_edited: bool,
    pub artist_edited: bool,
}

impl SongInfo {
    pub fn new(title: String, artist: Option<String>) -> Self {
        Self {
            title,
            artist,
            title_edited: false,
            artist_edited: false,
        }
    }

    pub fn edit_title(&mut self, text: &str) {
        let title = text.trim();
        if !title.is_empty() && title != self.title {
            self.title = title.to_string();
            self.title_edited = true;
        }
    }

    pub fn edit_artist(&mut self, text: &str) {
        let artist = Some(text.trim())
            .filter(|artist| !artist.is_empty())
            .map(String::from);
        if artist != self.artist {
            self.artist = artist;
            self.artist_edited = true;
        }
    }

    pub fn resolved(
        &self,
        downloaded_title: Option<String>,
        downloaded_artist: Option<String>,
    ) -> SongInfo {
        let title = match downloaded_title {
            Some(title) if !self.title_edited => title,
            _ => self.title.clone(),
        };
        let artist = if self.artist_edited {
            self.artist.clone()
        } else {
            downloaded_artist
        };
        SongInfo {
            title,
            artist,
            ..self.clone()
        }
    }

    pub fn file_stem(&self) -> String {
        song_stem(&self.title, self.artist.as_deref())
    }
}

#[derive(Debug, Clone)]
pub struct Song {
    pub video_id: String,
    pub info: SongInfo,
    pub playlist: String,
    pub crop_rect: Rect,
    pub custom_image: Option<Arc<NormalizedImage>>,
    pub state: SongState,
}

impl Song {
    pub fn is_editable(&self) -> bool {
        matches!(
            self.state,
            SongState::Idle | SongState::Queued | SongState::Failed
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub video_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub thumbnail_urls: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Fetched,
    Downloaded,
    Failed,
}

#[derive(Default)]
pub struct Library {
    pub songs: Vec<Song>,
    queue: VecDeque<usize>,
    current: Option<usize>,
}

impl Library {
    pub fn add(
        &mut self,
        playlist: &str,
        entries: Vec<Entry>,
        initial_crop: impl Fn(&str) -> Rect,
    ) -> usize {
        let mut added = 0;
        for entry in entries {
            let duplicate = self
                .songs
                .iter()
                .any(|song| song.video_id == entry.video_id && song.playlist == playlist);
            if duplicate {
                continue;
            }
            self.songs.push(Song {
                crop_rect: initial_crop(&entry.video_id),
                custom_image: None,
                video_id: entry.video_id,
                info: SongInfo::new(entry.title, entry.artist),
                playlist: playlist.to_string(),
                state: SongState::Idle,
            });
            added += 1;
        }
        added
    }

    pub fn can_download_all(&self) -> bool {
        self.songs.iter().any(|song| song.state == SongState::Idle)
    }

    pub fn can_retry_all(&self) -> bool {
        self.songs
            .iter()
            .any(|song| song.state == SongState::Failed)
    }

    pub fn download_all(&mut self) {
        for (index, song) in self.songs.iter_mut().enumerate() {
            if song.state == SongState::Idle {
                song.state = SongState::Queued;
                self.queue.push_back(index);
            }
        }
    }

    pub fn retry(&mut self, index: usize) {
        if let Some(song) = self.songs.get_mut(index) {
            if song.state == SongState::Failed {
                song.state = SongState::Queued;
                self.queue.push_front(index);
            }
        }
    }

    pub fn retry_all(&mut self) {
        let failed: Vec<usize> = (0..self.songs.len())
            .filter(|&index| self.songs[index].state == SongState::Failed)
            .collect();
        for &index in failed.iter().rev() {
            self.songs[index].state = SongState::Queued;
            self.queue.push_front(index);
        }
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    pub fn start_next(&mut self) -> Option<usize> {
        if self.current.is_some() {
            return None;
        }
        let index = self.queue.pop_front()?;
        self.songs[index].state = SongState::Downloading;
        self.current = Some(index);
        Some(index)
    }

    pub fn finish_current(&mut self, path: PathBuf) {
        if let Some(index) = self.current.take() {
            self.songs[index].state = SongState::Downloaded(path);
        }
    }

    pub fn fail_current(&mut self) {
        if let Some(index) = self.current.take() {
            self.songs[index].state = SongState::Failed;
        }
    }

    pub fn requeue_current(&mut self) {
        if let Some(index) = self.current.take() {
            self.songs[index].state = SongState::Queued;
            self.queue.push_front(index);
        }
    }

    pub fn queue_active(&self) -> bool {
        self.current.is_some() || !self.queue.is_empty()
    }

    pub fn queued_view(&self) -> Vec<usize> {
        self.current
            .iter()
            .copied()
            .chain(self.queue.iter().copied())
            .collect()
    }

    pub fn grouped(&self, filter: Filter) -> Vec<(String, Vec<usize>)> {
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for (index, song) in self.songs.iter().enumerate() {
            let keep = match filter {
                Filter::All => true,
                Filter::Fetched => song.state == SongState::Idle,
                Filter::Downloaded => matches!(song.state, SongState::Downloaded(_)),
                Filter::Failed => song.state == SongState::Failed,
            };
            if !keep {
                continue;
            }
            match groups.iter_mut().find(|(name, _)| *name == song.playlist) {
                Some((_, members)) => members.push(index),
                None => groups.push((song.playlist.clone(), vec![index])),
            }
        }
        groups
    }

    pub fn downloaded_count(&self) -> usize {
        self.songs
            .iter()
            .filter(|song| matches!(song.state, SongState::Downloaded(_)))
            .count()
    }
}

pub fn progress_text(done: usize, total: usize) -> String {
    let percent = if total == 0 { 0 } else { done * 100 / total };
    format!("{done} / {total} ({percent}%)")
}
