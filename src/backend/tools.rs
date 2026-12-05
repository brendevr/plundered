use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::backend::{files, net};

pub struct PinnedAsset {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

const DENO_VERSION: &str = "v2.9.8";
const FFMPEG_VERSION: &str = "b6.1.1";

#[cfg(windows)]
mod platform {
    use super::PinnedAsset;

    pub const EXECUTABLE_SUFFIX: &str = ".exe";
    pub const YTDLP_ASSET: &str = "yt-dlp.exe";
    pub const DENO_ASSET: PinnedAsset = PinnedAsset {
        name: "deno-x86_64-pc-windows-msvc.zip",
        size: 42_917_472,
        sha256: "cba84b26e0df5ae7f74fc66b86a95b866872a86292ebd84fa1e959927edd93bf",
    };
    pub const FFMPEG_ASSET: PinnedAsset = PinnedAsset {
        name: "ffmpeg-win32-x64.gz",
        size: 29_581_307,
        sha256: "8883a3dffbd0a16cf4ef95206ea05283f78908dbfb118f73c83f4951dcc06d77",
    };
    pub const FFPROBE_ASSET: PinnedAsset = PinnedAsset {
        name: "ffprobe-win32-x64.gz",
        size: 29_521_644,
        sha256: "f309e6223ad89d2fe54bccd420a7709b66fd27540674e92309578ed491a43c8d",
    };
}
#[cfg(not(windows))]
mod platform {
    use super::PinnedAsset;

    pub const EXECUTABLE_SUFFIX: &str = "";
    pub const YTDLP_ASSET: &str = "yt-dlp_linux";
    pub const DENO_ASSET: PinnedAsset = PinnedAsset {
        name: "deno-x86_64-unknown-linux-gnu.zip",
        size: 41_963_064,
        sha256: "e890975bc2549807bbcc0b584ffafda72cc7c93349dd99c80483dd784f6c4609",
    };
    pub const FFMPEG_ASSET: PinnedAsset = PinnedAsset {
        name: "ffmpeg-linux-x64.gz",
        size: 29_354_986,
        sha256: "bfe8a8fc511530457b528c48d77b5737527b504a3797a9bc4866aeca69c2dffa",
    };
    pub const FFPROBE_ASSET: PinnedAsset = PinnedAsset {
        name: "ffprobe-linux-x64.gz",
        size: 29_276_839,
        sha256: "25d9b6ccb05e3d9de9e04e31e2506d8dd7f9f0418981965ac6df12e8d3afd067",
    };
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
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl ToolPaths {
    pub fn all_exist(&self) -> bool {
        [&self.yt_dlp, &self.deno, &self.ffmpeg, &self.ffprobe]
            .iter()
            .all(|path| path.is_file())
    }
}

pub fn tool_paths() -> ToolPaths {
    let bin = bin_directory();
    ToolPaths {
        yt_dlp: bin.join(executable_name("yt-dlp")),
        deno: bin.join(executable_name("deno")),
        ffmpeg: bin.join(executable_name("ffmpeg")),
        ffprobe: bin.join(executable_name("ffprobe")),
    }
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
    sha256: Option<String>,
}

fn pinned_assets(repository: &str, version: &str, assets: &[PinnedAsset]) -> Vec<Asset> {
    assets
        .iter()
        .map(|asset| Asset {
            name: asset.name.to_string(),
            url: format!(
                "https://github.com/{repository}/releases/download/{version}/{}",
                asset.name
            ),
            size: asset.size,
            sha256: Some(asset.sha256.to_string()),
        })
        .collect()
}

fn latest_yt_dlp(agent: &ureq::Agent) -> Result<(String, Vec<Asset>), String> {
    let url = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
    let text = net::get_string(agent, url)?;
    let release: Value = serde_json::from_str(&text).map_err(|error| format!("{url}: {error}"))?;
    let tag = release["tag_name"]
        .as_str()
        .ok_or_else(|| format!("{url}: no tag_name"))?
        .to_string();
    let asset = release["assets"]
        .as_array()
        .ok_or("release has no assets")?
        .iter()
        .find(|asset| asset["name"].as_str() == Some(platform::YTDLP_ASSET))
        .ok_or_else(|| format!("release asset {} not found", platform::YTDLP_ASSET))?;
    let asset = Asset {
        name: platform::YTDLP_ASSET.to_string(),
        url: asset["browser_download_url"]
            .as_str()
            .ok_or("asset has no download URL")?
            .to_string(),
        size: asset["size"].as_u64().unwrap_or(0),
        sha256: None,
    };
    Ok((tag, vec![asset]))
}

fn wanted_release(agent: &ureq::Agent, tool: Tool) -> Result<(String, Vec<Asset>), String> {
    match tool {
        Tool::YtDlp => latest_yt_dlp(agent),
        Tool::Deno => Ok((
            DENO_VERSION.to_string(),
            pinned_assets("denoland/deno", DENO_VERSION, &[platform::DENO_ASSET]),
        )),
        Tool::Ffmpeg => Ok((
            FFMPEG_VERSION.to_string(),
            pinned_assets(
                "eugeneware/ffmpeg-static",
                FFMPEG_VERSION,
                &[platform::FFMPEG_ASSET, platform::FFPROBE_ASSET],
            ),
        )),
    }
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

    let mut plans: Vec<(Tool, String, Vec<Asset>)> = Vec::new();
    for tool in [Tool::YtDlp, Tool::Deno, Tool::Ffmpeg] {
        if tool == Tool::YtDlp {
            log(LogKind::Info, "Checking for the latest yt-dlp...".into());
        }
        let (tag, assets) = wanted_release(&agent, tool)?;
        let installed = manifest[tool.name()].as_str() == Some(tag.as_str())
            && tool.files().iter().all(|file| bin.join(file).is_file());
        if installed {
            log(
                LogKind::Dim,
                format!("{} {tag} is up to date.", tool.name()),
            );
            continue;
        }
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

            let expected = match &asset.sha256 {
                Some(sha256) => sha256.clone(),
                None => published_sha256(&agent, asset)?,
            };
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

fn published_sha256(agent: &ureq::Agent, asset: &Asset) -> Result<String, String> {
    let url = asset.url.replace(&asset.name, "SHA2-256SUMS");
    let text = String::from_utf8_lossy(&net::get_bytes(agent, &url, |_| {})?).to_string();
    parse_sums_file(&text, &asset.name)
        .ok_or_else(|| format!("No checksum found for {}", asset.name))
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
    let result = write_temporary_executable(&temporary_path, bytes)
        .and_then(|()| files::rename(&temporary_path, path));
    if result.is_err() {
        let _ = files::remove_file(&temporary_path);
    }
    result
}

fn write_temporary_executable(temporary_path: &Path, bytes: &[u8]) -> Result<(), String> {
    files::write(temporary_path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        files::retry(|| {
            std::fs::set_permissions(temporary_path, std::fs::Permissions::from_mode(0o755))
        })
        .map_err(|error| format!("{}: {error}", temporary_path.display()))?;
    }
    Ok(())
}

fn load_manifest(bin: &Path) -> Value {
    std::fs::read_to_string(bin.join(MANIFEST))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default()))
}

fn save_manifest(bin: &Path, manifest: &Value) -> Result<(), String> {
    files::write(&bin.join(MANIFEST), manifest.to_string().as_bytes())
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
