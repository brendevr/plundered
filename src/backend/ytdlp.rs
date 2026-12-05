use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

use eframe::egui::Rect;
use serde_json::Value;

use crate::backend::cover;
use crate::backend::library::{Entry, NO_PLAYLIST, SongInfo};
use crate::backend::lines::LineSplitter;
use crate::backend::process::{self, ProcessSlot, TrackedChild};
use crate::backend::thumbnail_sources::{CoverSource, ranked_thumbnail_urls};
use crate::backend::tools::{LogKind, ToolPaths};

fn base_command(tools: &ToolPaths) -> Command {
    let mut command = process::command(&tools.yt_dlp);
    command
        .arg("--ignore-config")
        .arg("--no-warnings")
        .arg("--js-runtimes")
        .arg(format!("deno:{}", tools.deno.display()));
    if let Some(directory) = tools.ffmpeg.parent() {
        command.arg("--ffmpeg-location").arg(directory);
    }
    command
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8");
    command
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub playlist: String,
    pub entries: Vec<Entry>,
}

pub fn fetch(
    tools: &ToolPaths,
    url: &str,
    on_line: impl FnMut(LogKind, String) + Send,
) -> Result<Fetched, String> {
    let mut command = base_command(tools);
    command
        .arg("--verbose")
        .arg("--flat-playlist")
        .arg("-J")
        .arg("--")
        .arg(url)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = TrackedChild::spawn(&mut command)
        .map_err(|error| format!("Could not run yt-dlp: {error}"))?;
    let stdout = child.child_mut().stdout.take();
    let stderr = child.child_mut().stderr.take();
    let (stdout_bytes, stderr_text) = std::thread::scope(|scope| {
        let stderr_thread = scope.spawn(move || {
            let mut on_line = on_line;
            let mut text = String::new();
            if let Some(stderr) = stderr {
                read_lines(stderr, |line| {
                    text.push_str(&line);
                    text.push('\n');
                    if let Some(kind) = fetch_line_kind(&line) {
                        on_line(kind, line);
                    }
                });
            }
            text
        });
        let mut bytes = Vec::new();
        if let Some(mut stdout) = stdout {
            let _ = stdout.read_to_end(&mut bytes);
        }
        (bytes, stderr_thread.join().unwrap_or_default())
    });
    let status = child
        .wait()
        .map_err(|error| format!("Could not run yt-dlp: {error}"))?;
    match serde_json::from_slice::<Value>(&stdout_bytes) {
        Ok(json) => Ok(parse_info(&json)),
        Err(_) if !status.success() => Err(last_error_line(&stderr_text)),
        Err(error) => Err(format!("Could not read yt-dlp output: {error}")),
    }
}

fn fetch_line_kind(line: &str) -> Option<LogKind> {
    if line.starts_with("ERROR") {
        Some(LogKind::Error)
    } else if line.starts_with("[debug]") || line.starts_with(char::is_whitespace) {
        None
    } else {
        Some(LogKind::Dim)
    }
}

pub fn parse_info(json: &Value) -> Fetched {
    if json["_type"].as_str() == Some("playlist") {
        let playlist = json["title"]
            .as_str()
            .or_else(|| json["id"].as_str())
            .unwrap_or("Playlist")
            .to_string();
        let entries = json["entries"]
            .as_array()
            .map(|items| items.iter().filter_map(parse_entry).collect())
            .unwrap_or_default();
        Fetched { playlist, entries }
    } else {
        Fetched {
            playlist: NO_PLAYLIST.to_string(),
            entries: parse_entry(json).into_iter().collect(),
        }
    }
}

fn parse_entry(value: &Value) -> Option<Entry> {
    let id = value["id"].as_str().filter(|id| !id.is_empty())?;
    let title = value["title"].as_str().unwrap_or(id);
    let unavailable_title = matches!(
        title,
        "[Private video]" | "[Deleted video]" | "[Unavailable video]"
    );
    let unavailable = matches!(
        value["availability"].as_str(),
        Some("private" | "needs_auth" | "premium_only" | "subscriber_only")
    );
    if unavailable_title || unavailable {
        return None;
    }
    Some(Entry {
        video_id: id.to_string(),
        title: title.to_string(),
        artist: artist_from(&value["artists"], &value["artist"]),
        thumbnail_urls: ranked_thumbnail_urls(value),
    })
}

pub fn artist_from(artists: &Value, artist: &Value) -> Option<String> {
    let joined = artists
        .as_array()
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|joined| !joined.is_empty());
    joined.or_else(|| {
        artist
            .as_str()
            .map(str::trim)
            .filter(|artist| !artist.is_empty())
            .map(String::from)
    })
}

fn last_error_line(stderr: &str) -> String {
    stderr
        .lines()
        .rev()
        .find(|line| line.starts_with("ERROR"))
        .or_else(|| stderr.lines().rev().find(|line| !line.trim().is_empty()))
        .unwrap_or("yt-dlp failed")
        .trim()
        .to_string()
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Downloaded {
    pub filepath: Option<PathBuf>,
    pub title: Option<String>,
    pub artists: Value,
    pub artist: Value,
}

impl Downloaded {
    pub fn artist(&self) -> Option<String> {
        artist_from(&self.artists, &self.artist)
    }
}

const PRINT_PREFIX: &str = "PLUNDERED_";
const PATH_PREFIX: &str = "PLUNDERED_PATH ";
const TITLE_PREFIX: &str = "PLUNDERED_TITLE ";
const ARTISTS_PREFIX: &str = "PLUNDERED_ARTISTS ";
const ARTIST_PREFIX: &str = "PLUNDERED_ARTIST ";

pub fn parse_print_line(line: &str, downloaded: &mut Downloaded) {
    let json_string = |text: &str| -> Option<String> {
        serde_json::from_str::<Value>(text.trim())
            .ok()?
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(String::from)
    };
    let json_value = |text: &str| serde_json::from_str::<Value>(text.trim()).unwrap_or_default();
    let line = line.trim_end_matches(['\r', '\n']);
    if let Some(path) = line.strip_prefix(PATH_PREFIX) {
        downloaded.filepath = Some(PathBuf::from(path));
    } else if let Some(title) = line.strip_prefix(TITLE_PREFIX) {
        downloaded.title = json_string(title);
    } else if let Some(artists) = line.strip_prefix(ARTISTS_PREFIX) {
        downloaded.artists = json_value(artists);
    } else if let Some(artist) = line.strip_prefix(ARTIST_PREFIX) {
        downloaded.artist = json_value(artist);
    }
}

pub fn download_arguments(video_id: &str, work_directory: &Path) -> Vec<String> {
    let mut arguments: Vec<String> = [
        "--no-playlist",
        "-f",
        "bestaudio/best",
        "-x",
        "--audio-format",
        "opus",
    ]
    .iter()
    .map(|argument| argument.to_string())
    .collect();
    arguments.extend([
        "-P".into(),
        work_directory.display().to_string(),
        "-o".into(),
        "%(id)s.%(ext)s".into(),
        "--print".into(),
        format!("after_move:{PATH_PREFIX}%(filepath)s"),
        "--print".into(),
        format!("after_move:{TITLE_PREFIX}%(title)j"),
        "--print".into(),
        format!("after_move:{ARTISTS_PREFIX}%(artists)j"),
        "--print".into(),
        format!("after_move:{ARTIST_PREFIX}%(artist)j"),
        "--".into(),
        format!("https://www.youtube.com/watch?v={video_id}"),
    ]);
    arguments
}

pub struct DownloadJob {
    pub video_id: String,
    pub work_directory: PathBuf,
    pub info: SongInfo,
    pub crop: Rect,
    pub thumbnail: CoverSource,
}

pub struct Saved {
    pub filepath: PathBuf,
    pub info: SongInfo,
}

pub fn download(
    tools: &ToolPaths,
    job: &DownloadJob,
    process_slot: &ProcessSlot,
    log: Sender<(LogKind, String)>,
) -> Result<Saved, String> {
    let downloaded = download_audio(tools, job, process_slot, &log)?;
    let Some(path) = downloaded.filepath.clone() else {
        return Err("yt-dlp did not report the downloaded file".into());
    };
    let info = job
        .info
        .resolved(downloaded.title.clone(), downloaded.artist());
    let thumbnail = job.thumbnail.wait();
    if process_slot.is_stopped() {
        return Err(process::STOPPED_MESSAGE.into());
    }
    let cover = match thumbnail {
        Some(source) => match cover::prepare(&source, job.crop) {
            Ok(cover) => Some(cover),
            Err(error) => {
                let _ = log.send((
                    LogKind::Error,
                    format!("{error}. Saving without cover art."),
                ));
                None
            }
        },
        None => {
            let _ = log.send((
                LogKind::Error,
                "Couldn't download the thumbnail. Saving without cover art.".into(),
            ));
            None
        }
    };
    let embedded = cover::embed(
        &tools.ffmpeg,
        &path,
        &info.title,
        info.artist.as_deref(),
        cover.as_ref(),
        process_slot,
    );
    match embedded {
        Ok(()) if cover.is_some() => {
            let _ = log.send((LogKind::Dim, "Embedded the cover art and tags.".into()));
        }
        Ok(()) => {
            let _ = log.send((LogKind::Dim, "Wrote the tags.".into()));
        }
        Err(error) if error == process::STOPPED_MESSAGE => return Err(error),
        Err(error) => {
            let _ = log.send((
                LogKind::Error,
                format!("{error}. Saving without tags or cover art."),
            ));
        }
    }
    Ok(Saved {
        filepath: path,
        info,
    })
}

fn download_audio(
    tools: &ToolPaths,
    job: &DownloadJob,
    process_slot: &ProcessSlot,
    log: &Sender<(LogKind, String)>,
) -> Result<Downloaded, String> {
    let work_directory = &job.work_directory;
    std::fs::create_dir_all(work_directory)
        .map_err(|error| format!("{}: {error}", work_directory.display()))?;
    let mut command = base_command(tools);
    command
        .args(download_arguments(&job.video_id, work_directory))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (stdout, stderr) = process_slot.spawn(&mut command)?;

    let stderr_log = log.clone();
    let stderr_thread = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(stderr) = stderr {
            read_lines(stderr, |line| {
                let kind = if line.starts_with("ERROR") {
                    LogKind::Error
                } else {
                    LogKind::Dim
                };
                text.push_str(&line);
                text.push('\n');
                let _ = stderr_log.send((kind, line));
            });
        }
        text
    });

    let mut result = Downloaded::default();
    if let Some(stdout) = stdout {
        read_lines(stdout, |line| {
            if line.starts_with(PRINT_PREFIX) {
                parse_print_line(&line, &mut result);
            } else {
                let _ = log.send((LogKind::Info, line));
            }
        });
    }
    let stderr_text = stderr_thread.join().unwrap_or_default();

    let status = process_slot.wait()?;
    if !status.success() {
        return Err(last_error_line(&stderr_text));
    }
    if result.filepath.as_ref().is_none_or(|path| !path.is_file()) {
        return Err("yt-dlp did not report the downloaded file".into());
    }
    Ok(result)
}

fn read_lines(mut reader: impl Read, mut on_line: impl FnMut(String)) {
    let mut splitter = LineSplitter::default();
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => splitter
                .push(&buffer[..count])
                .into_iter()
                .for_each(&mut on_line),
        }
    }
    splitter.finish().into_iter().for_each(on_line);
}
