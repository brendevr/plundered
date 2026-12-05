use std::ffi::OsString;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;

use eframe::egui::Rect;

use crate::backend::crop;
use crate::backend::files;
use crate::backend::normalized::{self, NormalizedImage};
use crate::backend::process::{self, ProcessSlot};

const FRONT_COVER: u32 = 3;
const JPEG_MIME: &str = "image/jpeg";
const COLOR_DEPTH: u32 = 24;

pub struct Cover {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub fn prepare(source: &NormalizedImage, crop: Rect) -> Result<Cover, String> {
    let (left, top, width, height) = crop::pixel_bounds(crop, source.width, source.height);
    if (left, top, width, height) == (0, 0, source.width, source.height) {
        return Ok(Cover {
            jpeg: source.jpeg.clone(),
            width: source.width,
            height: source.height,
        });
    }
    let image =
        image::DynamicImage::ImageRgb8(source.decode().ok_or("Could not decode the thumbnail")?);
    let rgb = image.crop_imm(left, top, width, height).to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, normalized::JPEG_QUALITY)
        .encode_image(&rgb)
        .map_err(|error| format!("Could not encode the cover: {error}"))?;
    Ok(Cover {
        jpeg,
        width: rgb.width(),
        height: rgb.height(),
    })
}

pub fn picture_block(cover: &Cover) -> Vec<u8> {
    let mut block = Vec::with_capacity(cover.jpeg.len() + 64);
    let fields_before_mime = [FRONT_COVER, JPEG_MIME.len() as u32];
    let fields_after_mime = [
        0,
        cover.width,
        cover.height,
        COLOR_DEPTH,
        0,
        cover.jpeg.len() as u32,
    ];
    for field in fields_before_mime {
        block.extend_from_slice(&field.to_be_bytes());
    }
    block.extend_from_slice(JPEG_MIME.as_bytes());
    for field in fields_after_mime {
        block.extend_from_slice(&field.to_be_bytes());
    }
    block.extend_from_slice(&cover.jpeg);
    block
}

pub fn escape_ffmetadata(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, '=' | ';' | '#' | '\\' | '\n') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

pub fn ffmetadata(tags: &[(&str, &str)]) -> String {
    let mut text = String::from(";FFMETADATA1\n");
    for (key, value) in tags {
        text.push_str(&escape_ffmetadata(key));
        text.push('=');
        text.push_str(&escape_ffmetadata(value));
        text.push('\n');
    }
    text
}

pub fn metadata_tags<'a>(
    title: &'a str,
    artist: Option<&'a str>,
    picture: Option<&'a str>,
) -> Vec<(&'static str, &'a str)> {
    let mut tags = vec![("TITLE", title)];
    tags.extend(artist.map(|artist| ("ARTIST", artist)));
    tags.extend(picture.map(|picture| ("METADATA_BLOCK_PICTURE", picture)));
    tags
}

pub fn embed_arguments(
    opus: &Path,
    tags: &Path,
    output: &Path,
    clear_artist: bool,
) -> Vec<OsString> {
    let words = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
    let clear = if clear_artist {
        words(&["-metadata", "ARTIST=", "-metadata:s:a", "ARTIST="])
    } else {
        Vec::new()
    };
    [
        words(&["-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-i"]),
        vec![opus.as_os_str().to_os_string()],
        words(&["-f", "ffmetadata", "-i"]),
        vec![tags.as_os_str().to_os_string()],
        words(&[
            "-map",
            "0:a",
            "-map_metadata:s:a",
            "1:g",
            "-map_metadata:s:a",
            "0:s:a",
        ]),
        clear,
        words(&["-c", "copy", "-f", "opus"]),
        vec![output.as_os_str().to_os_string()],
    ]
    .concat()
}

pub fn embed(
    ffmpeg: &Path,
    opus: &Path,
    title: &str,
    artist: Option<&str>,
    cover: Option<&Cover>,
    process_slot: &ProcessSlot,
) -> Result<(), String> {
    let picture = cover.map(|cover| BASE64.encode(picture_block(cover)));
    let tags_path = opus.with_extension("ffmetadata");
    let output_path = opus.with_extension("tagged.opus");
    files::write(
        &tags_path,
        ffmetadata(&metadata_tags(title, artist, picture.as_deref())).as_bytes(),
    )?;
    let arguments = embed_arguments(opus, &tags_path, &output_path, artist.is_none());
    let result = process_slot
        .run(process::command(ffmpeg).args(arguments))
        .map_err(|error| format!("ffmpeg could not write the tags: {error}"))
        .and_then(|()| files::rename(&output_path, opus));
    let _ = files::remove_file(&tags_path);
    if result.is_err() {
        let _ = files::remove_file(&output_path);
    }
    result
}
