use std::path::{Path, PathBuf};

pub const MAX_NAME_CHARS: usize = 120;

const FALLBACK_NAME: &str = "Untitled";

const RESERVED_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

pub fn sanitize_name(input: &str) -> String {
    let mut replaced = String::with_capacity(input.len());
    for character in input.chars() {
        match character {
            '/' | '\\' | ':' => replaced.push('-'),
            '"' => replaced.push('\''),
            '<' | '>' | '|' | '?' | '*' => {}
            character if character.is_control() => {}
            character => replaced.push(character),
        }
    }

    let mut collapsed = String::with_capacity(replaced.len());
    let mut in_space = false;
    for character in replaced.chars() {
        if character.is_whitespace() {
            if !in_space {
                collapsed.push(' ');
            }
            in_space = true;
        } else {
            collapsed.push(character);
            in_space = false;
        }
    }

    let mut name = trim_name(&collapsed).to_string();

    if RESERVED_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(&name))
    {
        name.insert(0, '_');
    }

    if name.chars().count() > MAX_NAME_CHARS {
        let cut: String = name.chars().take(MAX_NAME_CHARS).collect();
        name = trim_name(&cut).to_string();
    }

    if name.is_empty() {
        FALLBACK_NAME.to_string()
    } else {
        name
    }
}

fn trim_name(text: &str) -> &str {
    let mut text = text.trim_matches(' ');
    loop {
        let next = text.trim_end_matches('.').trim_matches(' ');
        if next.len() == text.len() {
            return text;
        }
        text = next;
    }
}

pub fn song_stem(title: &str, artist: Option<&str>) -> String {
    match artist.map(str::trim).filter(|artist| !artist.is_empty()) {
        Some(artist) => sanitize_name(&format!("{title} - {artist}")),
        None => sanitize_name(title),
    }
}

pub fn unique_path(directory: &Path, stem: &str, extension: &str) -> PathBuf {
    let first = directory.join(format!("{stem}.{extension}"));
    if !first.exists() {
        return first;
    }
    let mut counter = 2u32;
    loop {
        let candidate = directory.join(format!("{stem} ({counter}).{extension}"));
        if !candidate.exists() {
            return candidate;
        }
        counter += 1;
    }
}
