use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::console::LineSplitter;
use crate::library::{Entry, NO_PLAYLIST};
use crate::tools::{LogKind, ToolPaths};

fn base_command(tools: &ToolPaths) -> Command {
    let mut command = Command::new(&tools.yt_dlp);
    command
        .arg("--ignore-config")
        .arg("--no-warnings")
        .arg("--js-runtimes")
        .arg(format!("deno:{}", tools.deno.display()));
    if let Some(directory) = &tools.ffmpeg_directory {
        command.arg("--ffmpeg-location").arg(directory);
    }
    command
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8");
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub playlist: String,
    pub entries: Vec<Entry>,
}

pub fn fetch(tools: &ToolPaths, url: &str) -> Result<Fetched, String> {
    let output = base_command(tools)
        .arg("--flat-playlist")
        .arg("-J")
        .arg("--")
        .arg(url)
        .output()
        .map_err(|error| format!("Could not run yt-dlp: {error}"))?;
    match serde_json::from_slice::<Value>(&output.stdout) {
        Ok(json) => Ok(parse_info(&json)),
        Err(_) if !output.status.success() => {
            Err(last_error_line(&String::from_utf8_lossy(&output.stderr)))
        }
        Err(error) => Err(format!("Could not read yt-dlp output: {error}")),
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
        artist: value["artist"]
            .as_str()
            .map(str::trim)
            .filter(|artist| !artist.is_empty())
            .map(String::from),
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
    pub artist: Option<String>,
}

const CROP_TO_PNG_POSTPROCESSOR: &str = "FFmpegThumbnailsConvertor:format=png;when=before_dl";
const CROP_THUMBNAIL_ARGUMENTS: &str =
    r"ThumbnailsConvertor+ffmpeg_o:-vf 'crop=min(iw\,ih):min(iw\,ih)' -qmin 1 -q:v 1";

const PRINT_PREFIX: &str = "PLUNDERED_";
const PATH_PREFIX: &str = "PLUNDERED_PATH ";
const TITLE_PREFIX: &str = "PLUNDERED_TITLE ";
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
    let line = line.trim_end_matches(['\r', '\n']);
    if let Some(path) = line.strip_prefix(PATH_PREFIX) {
        downloaded.filepath = Some(PathBuf::from(path));
    } else if let Some(title) = line.strip_prefix(TITLE_PREFIX) {
        downloaded.title = json_string(title);
    } else if let Some(artist) = line.strip_prefix(ARTIST_PREFIX) {
        downloaded.artist = json_string(artist);
    }
}

pub fn download_arguments(video_id: &str, work_directory: &Path, crop: bool) -> Vec<String> {
    let mut arguments: Vec<String> = [
        "--no-playlist",
        "-f",
        "bestaudio/best",
        "-x",
        "--audio-format",
        "opus",
        "--embed-thumbnail",
    ]
    .iter()
    .map(|argument| argument.to_string())
    .collect();
    if crop {
        arguments.extend(
            [
                "--use-postprocessor",
                CROP_TO_PNG_POSTPROCESSOR,
                "--convert-thumbnails",
                "jpg",
                "--ppa",
                CROP_THUMBNAIL_ARGUMENTS,
            ]
            .map(String::from),
        );
    } else {
        arguments.extend(["--convert-thumbnails", "jpg"].map(String::from));
    }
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
        format!("after_move:{ARTIST_PREFIX}%(artist)j"),
        "--".into(),
        format!("https://www.youtube.com/watch?v={video_id}"),
    ]);
    arguments
}

pub fn download(
    tools: &ToolPaths,
    video_id: &str,
    work_directory: &Path,
    crop: bool,
    child_slot: &Arc<Mutex<Option<Child>>>,
    log: Sender<(LogKind, String)>,
) -> Result<Downloaded, String> {
    std::fs::create_dir_all(work_directory)
        .map_err(|error| format!("{}: {error}", work_directory.display()))?;
    let mut child = base_command(tools)
        .args(download_arguments(video_id, work_directory, crop))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not run yt-dlp: {error}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    *child_slot.lock().unwrap() = Some(child);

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

    let status = {
        let mut guard = child_slot.lock().unwrap();
        match guard.take() {
            Some(mut child) => child.wait().map_err(|error| error.to_string())?,
            None => return Err("Download was stopped".into()),
        }
    };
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
