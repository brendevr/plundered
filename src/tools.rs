use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::net;

#[cfg(windows)]
mod platform {
    pub const EXECUTABLE_SUFFIX: &str = ".exe";
    pub const YTDLP_ASSET: &str = "yt-dlp.exe";
    pub const DENO_ASSET: &str = "deno-x86_64-pc-windows-msvc.zip";
    pub const FFMPEG_ASSET: &str = "ffmpeg-win32-x64.gz";
    pub const FFPROBE_ASSET: &str = "ffprobe-win32-x64.gz";
}
#[cfg(not(windows))]
mod platform {
    pub const EXECUTABLE_SUFFIX: &str = "";
    pub const YTDLP_ASSET: &str = "yt-dlp_linux";
    pub const DENO_ASSET: &str = "deno-x86_64-unknown-linux-gnu.zip";
    pub const FFMPEG_ASSET: &str = "ffmpeg-linux-x64.gz";
    pub const FFPROBE_ASSET: &str = "ffprobe-linux-x64.gz";
}

const MANIFEST: &str = "versions.json";

pub fn data_directory() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Plundered")
}

pub fn bin_directory() -> PathBuf {
    data_directory().join("bin")
}

pub fn executable_name(name: &str) -> String {
    format!("{name}{}", platform::EXECUTABLE_SUFFIX)
}

#[derive(Clone, Debug)]
pub struct ToolPaths {
    pub yt_dlp: PathBuf,
    pub deno: PathBuf,
    pub ffmpeg_directory: Option<PathBuf>,
}

pub fn tool_paths() -> ToolPaths {
    let bin = bin_directory();
    ToolPaths {
        yt_dlp: bin.join(executable_name("yt-dlp")),
        deno: bin.join(executable_name("deno")),
        ffmpeg_directory: if system_ffmpeg() { None } else { Some(bin) },
    }
}

pub fn system_ffmpeg() -> bool {
    if cfg!(windows) {
        return false;
    }
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    let found =
        |name: &str| std::env::split_paths(&path).any(|directory| directory.join(name).is_file());
    found("ffmpeg") && found("ffprobe")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogKind {
    Info,
    Ok,
    Dim,
    Error,
}

pub enum DependencyMessage {
    Show,
    Log(LogKind, String),
    Progress(f32),
    Done(Result<(), String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    YtDlp,
    Deno,
    Ffmpeg,
}

impl Tool {
    fn name(self) -> &'static str {
        match self {
            Tool::YtDlp => "yt-dlp",
            Tool::Deno => "Deno",
            Tool::Ffmpeg => "ffmpeg",
        }
    }
    fn repository(self) -> &'static str {
        match self {
            Tool::YtDlp => "yt-dlp/yt-dlp",
            Tool::Deno => "denoland/deno",
            Tool::Ffmpeg => "eugeneware/ffmpeg-static",
        }
    }
    fn assets(self) -> &'static [&'static str] {
        match self {
            Tool::YtDlp => &[platform::YTDLP_ASSET],
            Tool::Deno => &[platform::DENO_ASSET],
            Tool::Ffmpeg => &[platform::FFMPEG_ASSET, platform::FFPROBE_ASSET],
        }
    }
    fn files(self) -> Vec<String> {
        match self {
            Tool::YtDlp => vec![executable_name("yt-dlp")],
            Tool::Deno => vec![executable_name("deno")],
            Tool::Ffmpeg => vec![executable_name("ffmpeg"), executable_name("ffprobe")],
        }
    }
}

struct Asset {
    name: String,
    url: String,
    size: u64,
    digest: Option<String>,
}

fn find_asset(release: &Value, name: &str) -> Result<Asset, String> {
    let assets = release["assets"]
        .as_array()
        .ok_or("release has no assets")?;
    let asset = assets
        .iter()
        .find(|asset| asset["name"].as_str() == Some(name))
        .ok_or_else(|| format!("release asset {name} not found"))?;
    Ok(Asset {
        name: name.to_string(),
        url: asset["browser_download_url"]
            .as_str()
            .ok_or("asset has no download URL")?
            .to_string(),
        size: asset["size"].as_u64().unwrap_or(0),
        digest: asset["digest"].as_str().and_then(parse_digest),
    })
}

pub fn run_update(sender: &Sender<DependencyMessage>) -> Result<(), String> {
    let log = |kind: LogKind, text: String| {
        let _ = sender.send(DependencyMessage::Log(kind, text));
    };
    let agent = net::agent();
    let bin = bin_directory();
    std::fs::create_dir_all(&bin)
        .map_err(|error| format!("Cannot create {}: {error}", bin.display()))?;
    let mut manifest = load_manifest(&bin);

    let mut tools = vec![Tool::YtDlp, Tool::Deno];
    if system_ffmpeg() {
        log(
            LogKind::Dim,
            "Using the system's ffmpeg and ffprobe.".into(),
        );
    } else {
        tools.push(Tool::Ffmpeg);
    }

    let mut plans: Vec<(Tool, String, Vec<Asset>)> = Vec::new();
    for tool in tools {
        log(
            LogKind::Info,
            format!("Checking for the latest {}...", tool.name()),
        );
        let url = format!(
            "https://api.github.com/repos/{}/releases/latest",
            tool.repository()
        );
        let text = net::get_string(&agent, &url)?;
        let release: Value =
            serde_json::from_str(&text).map_err(|error| format!("{url}: {error}"))?;
        let tag = release["tag_name"]
            .as_str()
            .ok_or_else(|| format!("{url}: no tag_name"))?
            .to_string();
        let installed = manifest[tool.name()].as_str() == Some(tag.as_str())
            && tool.files().iter().all(|file| bin.join(file).is_file());
        if installed {
            log(
                LogKind::Dim,
                format!("{} {tag} is up to date.", tool.name()),
            );
            continue;
        }
        let assets = tool
            .assets()
            .iter()
            .map(|asset| find_asset(&release, asset))
            .collect::<Result<Vec<_>, _>>()?;
        log(
            LogKind::Info,
            format!("{} {tag} will be downloaded.", tool.name()),
        );
        plans.push((tool, tag, assets));
    }

    if plans.is_empty() {
        log(LogKind::Ok, "All tools are up to date.".into());
        return Ok(());
    }
    let _ = sender.send(DependencyMessage::Show);

    let total: u64 = plans
        .iter()
        .flat_map(|(_, _, assets)| assets.iter().map(|asset| asset.size))
        .sum::<u64>()
        .max(1);
    let mut done: u64 = 0;
    let mut last_percent = -1i64;

    for (tool, tag, assets) in plans {
        let mut contents: Vec<(String, Vec<u8>)> = Vec::new();
        for asset in &assets {
            log(
                LogKind::Info,
                format!(
                    "Downloading {} ({:.1} MB)...",
                    asset.name,
                    asset.size as f64 / 1e6
                ),
            );
            let base = done;
            let bytes = net::get_bytes(&agent, &asset.url, |received| {
                let fraction = ((base + received) as f64 / total as f64).min(1.0);
                let percent = (fraction * 100.0) as i64;
                if percent != last_percent {
                    last_percent = percent;
                    let _ = sender.send(DependencyMessage::Progress(fraction as f32));
                }
            })?;
            done += asset.size;

            let expected = expected_sha256(&agent, tool, asset)?;
            let actual = sha256_hex(&bytes);
            if actual != expected {
                return Err(format!(
                    "Checksum mismatch for {}: expected {expected}, got {actual}",
                    asset.name
                ));
            }
            log(LogKind::Ok, format!("Verified SHA-256 of {}.", asset.name));
            contents.push((asset.name.clone(), bytes));
        }

        install(tool, contents, &bin)?;
        manifest[tool.name()] = Value::String(tag.clone());
        save_manifest(&bin, &manifest)?;
        log(LogKind::Ok, format!("Installed {} {tag}.", tool.name()));
    }
    let _ = sender.send(DependencyMessage::Progress(1.0));
    log(LogKind::Ok, "All tools are ready.".into());
    Ok(())
}

fn expected_sha256(agent: &ureq::Agent, tool: Tool, asset: &Asset) -> Result<String, String> {
    let missing = || format!("No checksum found for {}", asset.name);
    match tool {
        Tool::YtDlp => {
            let url = asset.url.replace(&asset.name, "SHA2-256SUMS");
            let text = String::from_utf8_lossy(&net::get_bytes(agent, &url, |_| {})?).to_string();
            parse_sums_file(&text, &asset.name).ok_or_else(missing)
        }
        Tool::Deno => {
            let url = format!("{}.sha256sum", asset.url);
            let text = String::from_utf8_lossy(&net::get_bytes(agent, &url, |_| {})?).to_string();
            find_sha256_token(&text).ok_or_else(missing)
        }
        Tool::Ffmpeg => asset.digest.clone().ok_or_else(missing),
    }
}

fn install(tool: Tool, contents: Vec<(String, Vec<u8>)>, bin: &Path) -> Result<(), String> {
    match tool {
        Tool::YtDlp => {
            let (_, bytes) = &contents[0];
            write_executable(&bin.join(executable_name("yt-dlp")), bytes)
        }
        Tool::Deno => {
            let (name, bytes) = &contents[0];
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
                .map_err(|error| format!("{name}: {error}"))?;
            let entry_name = executable_name("deno");
            let mut entry = archive
                .by_name(&entry_name)
                .map_err(|error| format!("{name}: {entry_name}: {error}"))?;
            let mut output = Vec::new();
            entry
                .read_to_end(&mut output)
                .map_err(|error| format!("{name}: {error}"))?;
            write_executable(&bin.join(entry_name), &output)
        }
        Tool::Ffmpeg => {
            for (name, bytes) in &contents {
                let mut output = Vec::new();
                flate2::read::GzDecoder::new(bytes.as_slice())
                    .read_to_end(&mut output)
                    .map_err(|error| format!("{name}: {error}"))?;
                let target = if name.starts_with("ffprobe") {
                    "ffprobe"
                } else {
                    "ffmpeg"
                };
                write_executable(&bin.join(executable_name(target)), &output)?;
            }
            Ok(())
        }
    }
}

fn write_executable(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary_path = path.with_extension("download");
    std::fs::write(&temporary_path, bytes)
        .map_err(|error| format!("{}: {error}", temporary_path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temporary_path, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("{}: {error}", temporary_path.display()))?;
    }
    std::fs::rename(&temporary_path, path).map_err(|error| format!("{}: {error}", path.display()))
}

fn load_manifest(bin: &Path) -> Value {
    std::fs::read_to_string(bin.join(MANIFEST))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default()))
}

fn save_manifest(bin: &Path, manifest: &Value) -> Result<(), String> {
    let path = bin.join(MANIFEST);
    std::fs::write(&path, manifest.to_string())
        .map_err(|error| format!("{}: {error}", path.display()))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.chars().all(|character| character.is_ascii_hexdigit())
}

pub fn parse_sums_file(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        (file == name && is_sha256_hex(hash)).then(|| hash.to_ascii_lowercase())
    })
}

pub fn find_sha256_token(text: &str) -> Option<String> {
    text.split(|character: char| character.is_whitespace() || character == ':')
        .find(|token| is_sha256_hex(token))
        .map(str::to_ascii_lowercase)
}

pub fn parse_digest(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?;
    is_sha256_hex(hex).then(|| hex.to_ascii_lowercase())
}
