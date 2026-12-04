use std::ffi::OsString;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;

use crate::files;
use crate::process::{self, ProcessSlot};
use crate::thumbnails::{crop_square, decode_source};

const JPEG_QUALITY: u8 = 92;
const FRONT_COVER: u32 = 3;
const JPEG_MIME: &str = "image/jpeg";
const COLOR_DEPTH: u32 = 24;

pub struct Cover {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub fn prepare(source: &[u8], crop: bool) -> Result<Cover, String> {
    let image = decode_source(source).ok_or("Could not decode the thumbnail")?;
    let image = if crop { crop_square(&image) } else { image };
    let rgb = image.to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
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

pub fn embed_arguments(opus: &Path, tags: &Path, output: &Path) -> Vec<OsString> {
    let words = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
    [
        words(&["-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-i"]),
        vec![opus.as_os_str().to_os_string()],
        words(&["-f", "ffmetadata", "-i"]),
        vec![tags.as_os_str().to_os_string()],
        words(&[
            "-map",
            "0:a",
            "-map_metadata:s:a",
            "0:s:a",
            "-map_metadata:s:a",
            "1:g",
            "-c",
            "copy",
            "-f",
            "opus",
        ]),
        vec![output.as_os_str().to_os_string()],
    ]
    .concat()
}

pub fn embed(
    ffmpeg: &Path,
    opus: &Path,
    source: &[u8],
    crop: bool,
    process_slot: &ProcessSlot,
) -> Result<(), String> {
    let cover = prepare(source, crop)?;
    let picture = BASE64.encode(picture_block(&cover));
    let tags_path = opus.with_extension("ffmetadata");
    let output_path = opus.with_extension("cover.opus");
    files::write(
        &tags_path,
        ffmetadata(&[("METADATA_BLOCK_PICTURE", &picture)]).as_bytes(),
    )?;
    let result = process_slot
        .run(process::command(ffmpeg).args(embed_arguments(opus, &tags_path, &output_path)))
        .map_err(|error| format!("ffmpeg could not embed the cover: {error}"))
        .and_then(|()| files::rename(&output_path, opus));
    let _ = files::remove_file(&tags_path);
    if result.is_err() {
        let _ = files::remove_file(&output_path);
    }
    result
}
